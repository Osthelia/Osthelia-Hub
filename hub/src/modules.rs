// Osthelia-Hub — hub/modules
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The modules of `hub`: each is started, reported and restarted apart from the others. A module
//! that cannot start is reported down, the others run without it. A process only runs those listed
//! in `MODULES`.

use std::sync::{Arc, PoisonError, RwLock};

use axum::{Router, extract::Request, routing::post};
use config::{HubModule, NotificationsConfig, WatchConfig};
use discord::HttpDiscord;
use domain::{Health, Status};
use notifications::ActivityMonitor;
use tokio::sync::Mutex;
use tower::ServiceExt;

use crate::watch::{self, JobHandle};

pub(crate) struct Modules {
    /// Those this process runs, the others stay off.
    enabled: Vec<HubModule>,
    notifications_health: Health,
    /// Replaced on a restart. Requests in flight finish on the one they started with.
    notifications: RwLock<Router>,
    watch_health: Health,
    /// Held for a whole restart, so two of them never run two jobs.
    watch: Mutex<WatchSlot>,
}

#[derive(Default)]
struct WatchSlot {
    job: Option<JobHandle>,
    /// Set on shutdown: nothing starts after it.
    closed: bool,
}

impl Modules {
    pub(crate) fn start(enabled: Vec<HubModule>) -> Arc<Self> {
        let notifications_health = Health::new(Status::Off);
        let watch_health = Health::new(Status::Off);
        let notifications = if enabled.contains(&HubModule::Notifications) {
            notifications_router(&notifications_health)
        } else {
            Router::new()
        };
        let job = if enabled.contains(&HubModule::TweetWatch) {
            start_watch(&watch_health)
        } else {
            None
        };
        Arc::new(Self {
            enabled,
            notifications: RwLock::new(notifications),
            notifications_health,
            watch: Mutex::new(WatchSlot { job, closed: false }),
            watch_health,
        })
    }

    fn health_of(&self, module: HubModule) -> &Health {
        match module {
            HubModule::Notifications => &self.notifications_health,
            HubModule::TweetWatch => &self.watch_health,
        }
    }

    pub(crate) fn health(&self) -> [(&'static str, Health); 2] {
        HubModule::ALL.map(|module| (module.name(), self.health_of(module).clone()))
    }

    /// `/notify`, sent to the current notifications module when this process runs it.
    pub(crate) fn routes(self: &Arc<Self>) -> Router {
        if !self.enabled.contains(&HubModule::Notifications) {
            return Router::new();
        }
        let modules = self.clone();
        let forward = move |request: Request| {
            let router = modules
                .notifications
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            router.oneshot(request)
        };
        Router::new().route("/notify", post(forward))
    }

    /// Builds a module again from its settings, unless this process does not run it. `None` for an
    /// unknown name.
    pub(crate) async fn restart(self: Arc<Self>, name: String) -> Option<Status> {
        let module = HubModule::ALL
            .into_iter()
            .find(|module| module.name() == name)?;
        let health = self.health_of(module);
        if !self.enabled.contains(&module) {
            return Some(health.status());
        }
        tracing::info!(module = module.name(), "restarting a module");
        match module {
            HubModule::Notifications => {
                let router = notifications_router(health);
                *self
                    .notifications
                    .write()
                    .unwrap_or_else(PoisonError::into_inner) = router;
            }
            HubModule::TweetWatch => {
                let mut slot = self.watch.lock().await;
                if !slot.closed {
                    if let Some(job) = slot.job.take() {
                        job.stop().await;
                    }
                    slot.job = start_watch(health);
                }
            }
        }
        Some(health.status())
    }

    /// Stops the background work, for a shutdown.
    pub(crate) async fn close(&self) {
        let mut slot = self.watch.lock().await;
        slot.closed = true;
        if let Some(job) = slot.job.take() {
            job.stop().await;
        }
    }
}

fn notifications_router(health: &Health) -> Router {
    let down = |code| {
        health.set(Status::Down(code));
        notifications::unavailable_router()
    };
    let config = match NotificationsConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(error = %error, "invalid notifications configuration");
            return down("invalid_config");
        }
    };
    let sender = match HttpDiscord::new(config.discord_bot_token.expose()) {
        Ok(sender) => sender,
        Err(error) => {
            tracing::error!(error = ?error, "failed to set up the Discord client");
            return down("setup_failed");
        }
    };
    let keys = config
        .service_keys
        .iter()
        .map(|(service, key)| (service.clone(), key.expose().to_owned()))
        .collect();
    if config.alerts.is_none() {
        tracing::info!("activity alerts are off");
    }
    let activity = ActivityMonitor::new(config.alerts);
    health.set(Status::Up);
    notifications::router(sender, keys, activity, health.clone())
}

fn start_watch(health: &Health) -> Option<JobHandle> {
    let settings = match WatchConfig::from_env() {
        Ok(Some(settings)) => settings,
        Ok(None) => {
            tracing::info!("tweet watch is off");
            health.set(Status::Off);
            return None;
        }
        Err(error) => {
            tracing::error!(error = %error, "invalid tweet watch configuration");
            health.set(Status::Down("invalid_config"));
            return None;
        }
    };
    match watch::start(settings, health.clone()) {
        Ok(job) => Some(job),
        Err(error) => {
            tracing::error!(error = %error, "failed to set up the tweet watch");
            health.set(Status::Down("setup_failed"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::StatusCode};

    use super::*;

    #[tokio::test]
    async fn a_module_left_out_never_runs() {
        let modules = Modules::start(Vec::new());
        for module in HubModule::ALL {
            let restarted = modules.clone().restart(module.name().to_owned()).await;
            assert_eq!(restarted, Some(Status::Off));
        }
        let request = Request::post("/notify").body(Body::empty()).unwrap();
        let response = modules.routes().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
