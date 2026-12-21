// Osthelia-Hub — tweet-watch/watch
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! One pass of the watch: refresh what the apps follow, collect the new tweets of every account,
//! prefilter, classify, translate and store them, then retry the failures of earlier passes.
//! Ported from `run.ts` of the current roster watch.

use std::{
    collections::{BTreeMap, HashSet},
    time::{Duration, SystemTime},
};

use domain::{
    AccountKind, AccountStatus, AccountUpdate, AppGateway, Fault, FaultOrigin, MediaKind, Outcome,
    RetrySignal, Signal, StoreError, StoredFault, Subscriber, Tweet, TweetId, Verdict, WatchStore,
    WatchedAccount, channel,
};
use llm::{LlmClient, LlmError};
use translation::Translator;
use x::{TweetSource, XError};

use crate::catalog::{Catalog, Plan};
use crate::classify::classify;
use crate::collect::{Stop, collect};
use crate::rules::TweetContent;
use crate::schedule::is_due;

/// Consecutive classification failures after which the pass gives up (bad key, model or outage).
const MAX_CONSECUTIVE_FAILURES: u32 = 3;
const RETRY_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
/// Accounts in a row the source fails to serve before the pass stops: the others would most likely
/// fail too, after all their attempts.
const MAX_SOURCE_FAILURES: u32 = 3;
const RETRY_LIMIT: u32 = 50;
const PAGE_LIMIT_FAULT: Fault = Fault {
    origin: FaultOrigin::Account,
    code: "x_page_limit",
};
const INVALID_ANSWER_FAULT: Fault = Fault {
    origin: FaultOrigin::Provider,
    code: "llm_invalid_answer",
};
const STORE_FAULT: Fault = Fault {
    origin: FaultOrigin::Hub,
    code: "db_failed",
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassStats {
    pub accounts: u32,
    pub failed_accounts: u32,
    /// New tweets stored.
    pub tweets: u32,
    /// Outcomes, one per tweet and app.
    pub excluded: u32,
    pub classified: u32,
    pub errors: u32,
    pub retried: u32,
    /// The source or the classifier kept failing, what is left waits for the next pass.
    pub stopped_early: bool,
}

/// What builds up during one pass.
#[derive(Default)]
struct Pass {
    stats: PassStats,
    consecutive_failures: u32,
    /// Failures of one tweet then no longer count toward giving up.
    retrying: bool,
    /// Not worth a second call right away.
    failed: HashSet<TweetId>,
    /// Each failure is logged once per pass, with the number of times it happened.
    faults: BTreeMap<&'static str, (FaultOrigin, u32)>,
}

impl Pass {
    fn record(&mut self, fault: Fault) {
        self.faults.entry(fault.code).or_insert((fault.origin, 0)).1 += 1;
    }

    fn classifier_down(&self) -> bool {
        self.consecutive_failures >= MAX_CONSECUTIVE_FAILURES
    }

    fn log(&self) {
        for (&code, &(origin, count)) in &self.faults {
            match origin {
                FaultOrigin::Hub => tracing::error!(code, count, "tweet watch failure"),
                FaultOrigin::Provider | FaultOrigin::Account => {
                    tracing::warn!(code, count, "tweet watch failure");
                }
            }
        }
    }
}

/// Whether the classifier failed on this tweet in particular, rather than for any tweet.
fn about_the_tweet(error: &LlmError) -> bool {
    matches!(
        error,
        LlmError::Refused
            | LlmError::Truncated
            | LlmError::NoToolCall
            | LlmError::Rejected {
                status: 400 | 413 | 422
            }
    )
}

/// An outage of the source, which other accounts would meet too.
fn source_is_failing(error: &XError) -> bool {
    matches!(
        error,
        XError::Unavailable { .. }
            | XError::UpstreamFailed
            | XError::Failed
            | XError::Timeout(_)
            | XError::Unreachable(_)
    )
}

enum AccountError {
    Source(XError),
    Store(StoreError),
    /// The classifier keeps failing, the whole pass stops.
    ClassifierDown,
}

impl From<StoreError> for AccountError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

pub struct Watch<'a, S, X, L, T, A> {
    pub catalog: &'a Catalog,
    pub store: &'a S,
    pub source: &'a X,
    pub llm: &'a L,
    /// No translation when `None`.
    pub translator: Option<&'a T>,
    pub gateway: &'a A,
    /// Subscriber apps with endpoints.
    pub apps: &'a [String],
}

impl<S, X, L, T, A> Watch<'_, S, X, L, T, A>
where
    S: WatchStore,
    X: TweetSource,
    L: LlmClient,
    T: Translator,
    A: AppGateway,
{
    /// Fails only when the list of accounts cannot be read or the pass cannot be recorded. The pass
    /// is recorded once the accounts are known, so a failure before that is tried again.
    pub async fn run(&self, now: SystemTime) -> Result<PassStats, StoreError> {
        let mut pass = Pass::default();
        self.refresh_subscriptions(&mut pass).await;

        let accounts = self.store.followed_accounts().await?;
        // A pass that crashes the process must not start again in a loop.
        self.store.record_pass(now).await?;
        let mut statuses: BTreeMap<String, Vec<AccountStatus>> = BTreeMap::new();
        let mut source_failures = 0;
        // Players are read in waves, see `schedule`.
        for account in accounts.into_iter().filter(|a| is_due(a, now)) {
            pass.stats.accounts += 1;
            let mut user_id = account.user_id.clone();
            let result = self.account(&mut pass, &account, &mut user_id, now).await;
            match &result {
                Err(AccountError::Source(error)) if source_is_failing(error) => {
                    source_failures += 1;
                }
                _ => source_failures = 0,
            }
            let read = result.is_ok();
            let forget_user_id =
                matches!(result, Err(AccountError::Source(XError::UnknownAccount)));
            let (fault, last_seen, stop) = match result {
                Ok((fault, last_seen)) => (fault, last_seen, false),
                Err(error) => {
                    pass.stats.failed_accounts += 1;
                    let (fault, stop) = match &error {
                        // Every other account would fail the same way.
                        AccountError::Source(error) => (
                            Some(error.fault()),
                            matches!(
                                error,
                                XError::Unauthorized { .. }
                                    | XError::NoCredits
                                    | XError::RateLimited
                                    | XError::Discontinued
                            ) || source_failures >= MAX_SOURCE_FAILURES,
                        ),
                        AccountError::Store(error) => {
                            tracing::error!(error = ?error, "failed to store a tweet");
                            (Some(STORE_FAULT), false)
                        }
                        // Already counted tweet by tweet.
                        AccountError::ClassifierDown => (None, true),
                    };
                    if let Some(fault) = fault {
                        pass.record(fault);
                    }
                    // The last seen id stays, so the account is read again.
                    (fault, None, stop)
                }
            };
            let update = AccountUpdate {
                user_id: user_id.clone(),
                last_seen,
                read,
                forget_user_id,
                fault,
            };
            if let Err(error) = self.store.update_account(&account.handle, &update).await {
                tracing::error!(error = ?error, "failed to update an account");
                pass.record(STORE_FAULT);
            }
            for subscriber in &account.subscribers {
                statuses
                    .entry(subscriber.app.clone())
                    .or_default()
                    .push(AccountStatus {
                        handle: account.handle.as_str().to_owned(),
                        user_id: user_id.clone(),
                        // Our own failures are not the business of an app.
                        fault: fault.filter(|fault| fault.origin != FaultOrigin::Hub),
                    });
            }
            if stop {
                tracing::error!("tweet watch pass stopped early");
                pass.stats.stopped_early = true;
                break;
            }
        }

        if !pass.classifier_down() {
            self.retry(&mut pass, now).await;
        }
        for (app, accounts) in &statuses {
            if let Err(error) = self.gateway.account_status(app, accounts).await {
                tracing::warn!(app, error = %error, "failed to send the account statuses");
            }
        }
        pass.stats.stopped_early |= pass.classifier_down();
        pass.log();
        Ok(pass.stats)
    }

    /// An app that cannot be read keeps what it followed at the last pass.
    async fn refresh_subscriptions(&self, pass: &mut Pass) {
        let channels: Vec<String> = self
            .apps
            .iter()
            .flat_map(|app| {
                [
                    channel(app, AccountKind::Team),
                    channel(app, AccountKind::Player),
                ]
            })
            .collect();
        match self.store.forget_other_apps(&channels).await {
            Ok(0) => {}
            Ok(dropped) => {
                tracing::warn!(
                    dropped,
                    "subscriptions of apps no longer configured removed"
                );
            }
            Err(error) => {
                tracing::error!(error = ?error, "failed to remove the apps no longer configured");
                pass.record(STORE_FAULT);
            }
        }
        for app in self.apps {
            match self.gateway.accounts(app).await {
                Ok(accounts) => {
                    // Both channels are written, so an app that no longer follows a player
                    // loses them.
                    for kind in [AccountKind::Team, AccountKind::Player] {
                        let followed: Vec<_> = accounts
                            .iter()
                            .filter(|account| account.kind == kind)
                            .cloned()
                            .collect();
                        let channel = channel(app, kind);
                        if let Err(error) =
                            self.store.replace_subscriptions(&channel, &followed).await
                        {
                            tracing::error!(app, error = ?error, "failed to store the accounts of an app");
                            pass.record(STORE_FAULT);
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(app, error = %error, "failed to read the accounts of an app");
                }
            }
        }
    }

    /// The warning of the account and the id to remember.
    async fn account(
        &self,
        pass: &mut Pass,
        account: &WatchedAccount,
        user_id: &mut Option<String>,
        now: SystemTime,
    ) -> Result<(Option<Fault>, Option<TweetId>), AccountError> {
        if user_id.is_none() {
            let resolved = self.source.resolve_user_id(&account.handle).await;
            *user_id = Some(resolved.map_err(AccountError::Source)?);
        }
        let Some(id) = user_id.as_deref() else {
            return Err(AccountError::Source(XError::InvalidResponse));
        };
        let collected = collect(self.source, &account.handle, id, account.last_seen, now)
            .await
            .map_err(AccountError::Source)?;
        let ids: Vec<TweetId> = collected.tweets.iter().map(|tweet| tweet.id).collect();
        let known = self.store.known_tweets(&ids).await?;

        for tweet in collected.tweets {
            if known.contains(&tweet.id) {
                continue;
            }
            let (outcomes, text_en) = self
                .process(pass, &account.subscribers, tweet.clone())
                .await;
            if outcomes.is_empty() {
                continue;
            }
            let signal = Signal {
                tweet,
                handle: account.handle.clone(),
                text_en,
            };
            self.store.save_signal(&signal, &outcomes).await?;
            pass.stats.tweets += 1;
            if pass.classifier_down() {
                return Err(AccountError::ClassifierDown);
            }
        }

        let warning = (collected.stop == Some(Stop::MaxPages)).then_some(PAGE_LIMIT_FAULT);
        if let Some(fault) = warning {
            pass.record(fault);
        }
        Ok((warning, collected.newest_seen))
    }

    /// The outcome of one tweet for each subscriber with a config, and its translation.
    async fn process(
        &self,
        pass: &mut Pass,
        subscribers: &[Subscriber],
        tweet: Tweet,
    ) -> (Vec<(String, Outcome)>, Option<String>) {
        let media: Vec<MediaKind> = tweet.media.iter().map(|media| media.kind).collect();
        let ids: Vec<&str> = subscribers.iter().map(|s| s.app.as_str()).collect();
        let plan = self.catalog.plan(
            &ids,
            TweetContent {
                text: &tweet.text,
                media: &media,
            },
        );
        for app in &plan.unknown {
            tracing::error!(app = %app, "subscriber app without a rules file");
        }
        let mut outcomes: Vec<(String, Outcome)> = plan
            .excluded
            .iter()
            .map(|&(app, rule)| {
                pass.stats.excluded += 1;
                let rule_id = rule.to_owned();
                (app.to_owned(), Outcome::Excluded { rule_id })
            })
            .collect();
        outcomes.extend(self.ask(pass, &plan, subscribers, &tweet).await);
        let text_en = self.translate(pass, &outcomes, &tweet.text).await;
        (outcomes, text_en)
    }

    /// The one LLM call of a tweet, for the interested apps.
    async fn ask(
        &self,
        pass: &mut Pass,
        plan: &Plan<'_>,
        subscribers: &[Subscriber],
        tweet: &Tweet,
    ) -> Vec<(String, Outcome)> {
        // The name given by the first interested app, by id: apps can name an account differently.
        let name = plan
            .interested
            .first()
            .and_then(|app| subscribers.iter().find(|s| s.app == app.id))
            .map_or("", |subscriber| subscriber.name.as_str());
        let mut failure = None;
        let mut only_this_tweet = true;
        let outcomes: Vec<(String, Outcome)> =
            match classify(self.llm, self.catalog, plan, name, tweet).await {
                Ok(None) => return Vec::new(),
                Ok(Some(classified)) => classified
                    .answers
                    .into_iter()
                    .map(|(app, answer)| {
                        let outcome = match answer {
                            Ok(classification) => Outcome::Classified {
                                classification,
                                model: self.llm.model().to_owned(),
                                input_tokens: classified.usage.input_tokens,
                                output_tokens: classified.usage.output_tokens,
                            },
                            Err(_) => {
                                failure = Some(INVALID_ANSWER_FAULT);
                                Outcome::Error {
                                    fault: INVALID_ANSWER_FAULT.into(),
                                }
                            }
                        };
                        (app.to_owned(), outcome)
                    })
                    .collect(),
                Err(error) => {
                    only_this_tweet = about_the_tweet(&error);
                    failure = Some(error.fault());
                    let fault = StoredFault::from(error.fault());
                    plan.interested
                        .iter()
                        .map(|app| {
                            let fault = fault.clone();
                            (app.id.clone(), Outcome::Error { fault })
                        })
                        .collect()
                }
            };

        let mut answered = false;
        for (_, outcome) in &outcomes {
            match outcome {
                Outcome::Error { .. } => pass.stats.errors += 1,
                _ => {
                    pass.stats.classified += 1;
                    answered = true;
                }
            }
        }
        if let Some(fault) = failure {
            pass.record(fault);
            pass.failed.insert(tweet.id);
        }
        // Only a classifier that answers no app at all stops the pass: a bad answer for one app
        // says nothing about the others.
        if answered {
            pass.consecutive_failures = 0;
        } else if failure.is_some() && !(pass.retrying && only_this_tweet) {
            // A few tweets that always fail must not hold back the retries of the others.
            pass.consecutive_failures += 1;
        }
        outcomes
    }

    /// Only what an admin will read is translated, which keeps the quota small. A failure only
    /// means the original text is shown.
    async fn translate(
        &self,
        pass: &mut Pass,
        outcomes: &[(String, Outcome)],
        text: &str,
    ) -> Option<String> {
        let reviewed = outcomes.iter().any(|(_, outcome)| {
            matches!(
                outcome,
                Outcome::Classified { classification, .. }
                    if classification.verdict != Verdict::NotRelevant
            )
        });
        if !reviewed {
            return None;
        }
        match self.translator?.to_english(text).await {
            Ok(translation) => translation,
            Err(error) => {
                pass.record(error.fault());
                None
            }
        }
    }

    async fn retry(&self, pass: &mut Pass, now: SystemTime) {
        pass.retrying = true;
        let after = now.checked_sub(RETRY_MAX_AGE).unwrap_or(now);
        let signals = match self.store.errored_signals(after, RETRY_LIMIT).await {
            Ok(signals) => signals,
            Err(error) => {
                tracing::error!(error = ?error, "failed to read the tweets to retry");
                pass.record(STORE_FAULT);
                return;
            }
        };
        for signal in signals {
            if pass.failed.contains(&signal.tweet.id) {
                continue;
            }
            if let Err(error) = self.retry_one(pass, signal).await {
                tracing::error!(error = ?error, "failed to store a retried tweet");
                pass.record(STORE_FAULT);
            }
            if pass.classifier_down() {
                break;
            }
        }
    }

    async fn retry_one(&self, pass: &mut Pass, mut signal: RetrySignal) -> Result<(), StoreError> {
        // The rules are not run again: these apps already let the tweet through.
        let plan = Plan {
            interested: signal
                .apps
                .iter()
                .filter_map(|s| self.catalog.app(&s.app))
                .collect(),
            ..Plan::default()
        };
        let mut outcomes = self.ask(pass, &plan, &signal.apps, &signal.tweet).await;
        // An app still failing keeps its stored error, which is not delivered again.
        outcomes.retain(|(_, outcome)| matches!(outcome, Outcome::Classified { .. }));
        if outcomes.is_empty() {
            return Ok(());
        }
        if signal.text_en.is_none() {
            signal.text_en = self.translate(pass, &outcomes, &signal.tweet.text).await;
        }
        pass.stats.retried += 1;
        self.store.save_retry(&signal, &outcomes).await
    }
}
