// Osthelia-Hub — hub/watch
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Wiring and scheduling of the tweet watch: a daily pass, and the delivery queue every minute.

use std::{
    error::Error,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use config::{LlmProvider, WatchConfig};
use db::Db;
use domain::{AccountKind, Health, Status, StoreError, kind_of};
use llm::HttpLlm;
use telemetry::{CheckIn, DailyMonitor};
use tokio::{
    sync::watch,
    task::{AbortHandle, JoinHandle},
    time,
};
use translation::DeepL;
use tweet_watch::{Catalog, Watch};
use webhook::{AppEndpoint, HttpApps};
use x::SocialData;

/// Time left to a stopping job to put back an interrupted pass.
const STOP_GRACE: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_secs(60);
/// Wait before trying again a pass that could not start, so the apps are not called every minute.
const PASS_RETRY_DELAY: Duration = Duration::from_secs(10 * 60);
/// Batches of deliveries sent in one tick.
const MAX_BATCHES: u32 = 20;
const DAY_SECONDS: u64 = 24 * 3600;

struct Job {
    catalog: Catalog,
    store: Db,
    source: SocialData,
    llm: HttpLlm,
    translator: Option<DeepL>,
    gateway: HttpApps,
    apps: Vec<String>,
    hour: u8,
    /// While a pass runs.
    running: Option<Running>,
    /// No pass is tried before then.
    retry_at: Option<Instant>,
    health: Health,
    /// The last pass run by this process failed or stopped early.
    pass_failed: bool,
}

struct Running {
    /// The pass recorded before it, put back if a shutdown stops it.
    previous: Option<SystemTime>,
    check_in: CheckIn,
}

fn monitor(hour: u8) -> DailyMonitor {
    DailyMonitor {
        slug: "osthelia-hub-tweet-watch",
        hour,
        margin_minutes: 15,
        max_runtime_minutes: 60,
    }
}

/// A watch running in the background.
pub(crate) struct JobHandle {
    stop: watch::Sender<bool>,
    job: AbortHandle,
    supervisor: JoinHandle<()>,
}

impl JobHandle {
    /// Returns once the job has ended, so another one can take its place.
    pub(crate) async fn stop(mut self) {
        // The job may already be gone.
        let _ = self.stop.send(true);
        if time::timeout(STOP_GRACE, &mut self.supervisor)
            .await
            .is_err()
        {
            tracing::warn!("tweet watch did not stop in time");
            self.job.abort();
            // Its failure is told by the supervisor itself.
            let _ = self.supervisor.await;
        }
    }
}

/// Checks the settings, then runs the watch in the background until stopped. The
/// database is only reached from there, so it being down does not stop the notifications.
pub(crate) fn start(config: WatchConfig, health: Health) -> Result<JobHandle, Box<dyn Error>> {
    let catalog = Catalog::embedded()?;
    let apps: Vec<String> = config.apps.keys().cloned().collect();
    if let Some(app) = apps.iter().find(|app| kind_of(app) == AccountKind::Player) {
        return Err(format!("WATCH_APPS names {app}, an id reserved for players").into());
    }
    if let Some(app) = apps.iter().find(|app| catalog.app(app).is_none()) {
        return Err(format!("WATCH_APPS names {app}, which has no rules file").into());
    }
    let endpoints = config
        .apps
        .iter()
        .map(|(id, app)| {
            let endpoint = AppEndpoint::new(&app.url, app.secret.expose())?;
            Ok((id.clone(), endpoint))
        })
        .collect::<Result<_, webhook::WebhookSetupError>>()?;
    let key = config.llm.api_key.expose();
    let model = &config.llm.model;
    let llm = match config.llm.provider {
        LlmProvider::Anthropic => HttpLlm::anthropic(key, model)?,
        LlmProvider::OpenAi => HttpLlm::openai(key, model)?,
        LlmProvider::Infomaniak { product_id } => HttpLlm::infomaniak(key, product_id, model)?,
    };
    let job = Job {
        catalog,
        store: Db::connect_lazy(config.database_url.expose())?,
        source: SocialData::new(config.socialdata_api_key.expose())?,
        llm,
        translator: config
            .deepl_api_key
            .map(|key| DeepL::new(key.expose()))
            .transpose()?,
        gateway: HttpApps::new(endpoints)?,
        apps,
        hour: config.hour,
        running: None,
        retry_at: None,
        health: health.clone(),
        pass_failed: false,
    };
    // Up once the database is migrated.
    health.set(Status::Down("starting"));
    let (stop, stopping) = watch::channel(false);
    let job = tokio::spawn(job.run(stopping));
    Ok(JobHandle {
        stop,
        job: job.abort_handle(),
        supervisor: supervise(job, health),
    })
}

/// The job only ends on a shutdown. A panic ends its task and nothing else, and is told here.
fn supervise(job: JoinHandle<()>, health: Health) -> JoinHandle<()> {
    tokio::spawn(async move {
        if let Err(error) = job.await {
            health.set(Status::Down("stopped"));
            tracing::error!(error = ?error, "tweet watch stopped unexpectedly");
        }
    })
}

/// Resolves once a shutdown is asked, or when nobody can ask for it any more.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|&stopped| stopped).await;
}

impl Job {
    async fn run(mut self, mut stop: watch::Receiver<bool>) {
        loop {
            let migrated = tokio::select! {
                result = self.store.migrate() => result,
                () = stopped(&mut stop) => return,
            };
            match migrated {
                Ok(()) => break,
                Err(error) => {
                    self.health.set(Status::Down("db_failed"));
                    tracing::error!(error = ?error, "failed to migrate the database");
                }
            }
            tokio::select! {
                () = tokio::time::sleep(TICK) => {}
                () = stopped(&mut stop) => return,
            }
        }
        self.health.set(Status::Up);
        loop {
            // The tick is dropped on a shutdown: transactions roll back, and a delivery sent but
            // not yet marked is sent again, which the apps take as an upsert.
            let interrupted = tokio::select! {
                result = self.tick() => {
                    self.health.set(match &result {
                        Err(_) => Status::Down("db_failed"),
                        Ok(()) if self.pass_failed => Status::Down("pass_failed"),
                        Ok(()) => Status::Up,
                    });
                    if let Err(error) = result {
                        tracing::error!(error = ?error, "tweet watch database failure");
                    }
                    false
                }
                () = stopped(&mut stop) => true,
            };
            if interrupted {
                self.interrupted().await;
                return;
            }
            tokio::select! {
                () = tokio::time::sleep(TICK) => {}
                () = stopped(&mut stop) => return,
            }
        }
    }

    /// A pass stopped by a shutdown is left to the next process, which reads only what is left.
    async fn interrupted(&mut self) {
        let Some(Running { previous, check_in }) = self.running.take() else {
            return;
        };
        // A deployment is not a failure, the next process reports its own run.
        check_in.finish(true);
        match self.store.restore_pass(previous).await {
            Ok(()) => tracing::warn!("tweet watch pass interrupted, left to the next start"),
            Err(error) => {
                tracing::error!(error = ?error, "failed to put back an interrupted pass");
            }
        }
    }

    async fn tick(&mut self) -> Result<(), StoreError> {
        // Held until the end of the tick, so replicas do not run the watch twice.
        let Some(_lock) = self.store.try_watch_lock().await? else {
            return Ok(());
        };
        let now = SystemTime::now();
        let waiting = self.retry_at.is_some_and(|at| Instant::now() < at);
        let last = self.store.last_pass().await?;
        if !waiting && is_due(last, now, self.hour) {
            self.running = Some(Running {
                previous: last,
                check_in: monitor(self.hour).start(),
            });
            let watch = Watch {
                catalog: &self.catalog,
                store: &self.store,
                source: &self.source,
                llm: &self.llm,
                translator: self.translator.as_ref(),
                gateway: &self.gateway,
                apps: &self.apps,
            };
            // Recorded by the pass once it knows the accounts to read.
            let result = watch.run(now).await;
            self.pass_failed = result.as_ref().map_or(true, |stats| stats.stopped_early);
            if let Some(running) = self.running.take() {
                running.check_in.finish(!self.pass_failed);
            }
            let stats = match result {
                Ok(stats) => stats,
                Err(error) => {
                    self.retry_at = Instant::now().checked_add(PASS_RETRY_DELAY);
                    return Err(error);
                }
            };
            self.retry_at = None;
            tracing::info!(
                accounts = stats.accounts,
                failed_accounts = stats.failed_accounts,
                tweets = stats.tweets,
                excluded = stats.excluded,
                classified = stats.classified,
                errors = stats.errors,
                retried = stats.retried,
                stopped_early = stats.stopped_early,
                "tweet watch pass done"
            );
        }
        for _ in 0..MAX_BATCHES {
            let flushed = webhook::flush(&self.store, &self.gateway).await?;
            // A full batch of failures would only be pushed back again.
            if !flushed.full || flushed.delivered == 0 {
                break;
            }
        }
        Ok(())
    }
}

/// Whether the latest scheduled time has no pass yet. A pass missed while the Hub was down is run
/// when it starts.
fn is_due(last: Option<SystemTime>, now: SystemTime, hour: u8) -> bool {
    let Some(last) = last else {
        return true;
    };
    let seconds = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    };
    let offset = u64::from(hour) * 3600;
    // Days counted from the hour of the pass.
    let day = |time| seconds(time).saturating_sub(offset) / DAY_SECONDS;
    day(now) > day(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panic_only_takes_the_watch_down() {
        let health = Health::new(Status::Up);
        #[allow(clippy::panic, reason = "the failure under test")]
        let job = tokio::spawn(async { panic!("boom") });
        supervise(job, health.clone()).await.unwrap();
        assert_eq!(health.status(), Status::Down("stopped"));
    }

    #[test]
    fn runs_once_a_day_at_the_hour() {
        let at =
            |day: u64, hour: u64| UNIX_EPOCH + Duration::from_secs(day * DAY_SECONDS + hour * 3600);
        assert!(is_due(None, at(10, 0), 6));
        assert!(!is_due(Some(at(10, 6)), at(10, 23), 6));
        assert!(!is_due(Some(at(10, 6)), at(11, 5), 6));
        assert!(is_due(Some(at(10, 6)), at(11, 6), 6));
        // A first pass before the hour does not stand for the one of the day.
        assert!(is_due(Some(at(10, 2)), at(10, 6), 6));
    }
}
