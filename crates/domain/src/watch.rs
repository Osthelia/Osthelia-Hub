// Osthelia-Hub — domain/watch
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! What the tweet watch exchanges with its database and the subscriber apps.

use std::{
    borrow::Cow,
    collections::HashSet,
    future::Future,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::{Fault, FaultOrigin, Handle, Media, Tweet, TweetId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Relevant,
    NotRelevant,
    Unsure,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Classification {
    pub verdict: Verdict,
    pub topic: String,
    pub players: Vec<String>,
    pub reason: String,
}

/// A failure read back from the database, or about to be written to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StoredFault {
    pub origin: FaultOrigin,
    pub code: Cow<'static, str>,
}

impl From<Fault> for StoredFault {
    fn from(fault: Fault) -> Self {
        Self {
            origin: fault.origin,
            code: Cow::Borrowed(fault.code),
        }
    }
}

/// What happened to one tweet for one app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Outcome {
    /// Kept away from the LLM by a rule of the app.
    Excluded { rule_id: String },
    Classified {
        #[serde(flatten)]
        classification: Classification,
        model: String,
        /// Of the whole call, shared by the apps answered by it.
        input_tokens: u64,
        output_tokens: u64,
    },
    /// Retried on a later pass.
    Error { fault: StoredFault },
}

/// A tweet as it is stored, whatever the apps make of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub tweet: Tweet,
    pub handle: Handle,
    /// English translation, when one was needed.
    pub text_en: Option<String>,
}

/// What an account belongs to. A player is read less often than a team, and judged by its own rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountKind {
    #[default]
    Team,
    Player,
}

/// Suffix of the channel of the player accounts of an app.
const PLAYER_CHANNEL_SUFFIX: &str = "_players";

/// A subscription, a rules config and a delivery belong to a channel: the id of the app for its
/// teams, the id of the app followed by `_players` for its players. Both reach the same app.
pub fn channel(app: &str, kind: AccountKind) -> String {
    match kind {
        AccountKind::Team => app.to_owned(),
        AccountKind::Player => format!("{app}{PLAYER_CHANNEL_SUFFIX}"),
    }
}

/// The app a channel delivers to.
pub fn app_of(channel: &str) -> &str {
    channel
        .strip_suffix(PLAYER_CHANNEL_SUFFIX)
        .unwrap_or(channel)
}

pub fn kind_of(channel: &str) -> AccountKind {
    if channel.ends_with(PLAYER_CHANNEL_SUFFIX) {
        AccountKind::Player
    } else {
        AccountKind::Team
    }
}

/// An account as an app lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FollowedAccount {
    /// Lowercase.
    pub handle: Handle,
    /// Name the app gives to its owner, given to the classifier.
    pub name: String,
    pub kind: AccountKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscriber {
    pub app: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedAccount {
    pub handle: Handle,
    pub user_id: Option<String>,
    pub last_seen: Option<TweetId>,
    /// When it was last read successfully, the epoch if every try failed, `None` if never tried.
    pub last_read: Option<SystemTime>,
    /// Ordered by channel. `Subscriber::app` is a channel, see [`channel`].
    pub subscribers: Vec<Subscriber>,
}

/// The end of one pass over an account. A `None` id leaves the stored one as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountUpdate {
    pub user_id: Option<String>,
    pub last_seen: Option<TweetId>,
    /// Whether the account was read. A failed read stays overdue.
    pub read: bool,
    /// The stored id leads nowhere, the handle is resolved again next time.
    pub forget_user_id: bool,
    /// Cleared when `None`.
    pub fault: Option<Fault>,
}

/// A stored tweet with failed classifications.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetrySignal {
    pub tweet: Tweet,
    pub handle: Handle,
    pub text_en: Option<String>,
    /// Only the apps whose classification failed.
    pub apps: Vec<Subscriber>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TweetSnapshot {
    pub id: String,
    pub url: String,
    pub handle: String,
    pub text: String,
    pub text_en: Option<String>,
    pub media: Vec<Media>,
    pub posted_at_ms: u64,
}

/// Body of the signal webhook. An app upserts it by tweet id.
#[derive(Clone, Debug, Serialize)]
pub struct SignalPayload {
    pub tweet: TweetSnapshot,
    pub result: Outcome,
}

/// State of one account, told to the apps following it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountStatus {
    pub handle: String,
    pub user_id: Option<String>,
    /// `None` when the last pass went well.
    pub fault: Option<Fault>,
}

#[derive(Clone, Debug)]
pub struct Delivery {
    pub app: String,
    pub tweet_id: TweetId,
    /// Changes when the result does, so a late acknowledgement does not cover the newer one.
    pub revision: i32,
    /// Failed attempts so far.
    pub attempts: u32,
    pub payload: SignalPayload,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the Hub database failed")]
    Database(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("the Hub database holds an unreadable {0}")]
    Corrupted(&'static str),
}

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("no endpoint is configured for this app")]
    UnknownApp,
    #[error("the app answered with status {0}")]
    Status(u16),
    #[error("the app did not answer in time")]
    Timeout,
    #[error("the app could not be reached")]
    Unreachable,
    #[error("the app answered with an unreadable body")]
    InvalidResponse,
}

/// Persistence of the tweet watch.
pub trait WatchStore: Send + Sync + 'static {
    /// Drops the subscriptions of every app but `apps`, and cancels their pending deliveries, so
    /// an app removed from the configuration is neither read nor billed any more. Returns the
    /// number of subscriptions dropped.
    fn forget_other_apps(
        &self,
        apps: &[String],
    ) -> impl Future<Output = Result<u64, StoreError>> + Send;

    /// Records the start of the daily pass, once the accounts to read are known.
    fn record_pass(&self, at: SystemTime) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Replaces what one app follows.
    fn replace_subscriptions(
        &self,
        app: &str,
        accounts: &[FollowedAccount],
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Accounts with at least one subscriber.
    fn followed_accounts(
        &self,
    ) -> impl Future<Output = Result<Vec<WatchedAccount>, StoreError>> + Send;

    fn known_tweets(
        &self,
        ids: &[TweetId],
    ) -> impl Future<Output = Result<HashSet<TweetId>, StoreError>> + Send;

    /// Stores the tweet and queues one delivery per outcome, at once. No-op for a known tweet.
    fn save_signal(
        &self,
        signal: &Signal,
        outcomes: &[(String, Outcome)],
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn update_account(
        &self,
        handle: &Handle,
        update: &AccountUpdate,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Recent failed classifications of followed accounts, newest first.
    fn errored_signals(
        &self,
        posted_after: SystemTime,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<RetrySignal>, StoreError>> + Send;

    /// Replaces the failed outcomes and queues them again.
    fn save_retry(
        &self,
        signal: &RetrySignal,
        outcomes: &[(String, Outcome)],
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
}

pub trait DeliveryQueue: Send + Sync + 'static {
    /// Pending deliveries whose time has come, oldest tweets first.
    fn due(&self, limit: u32) -> impl Future<Output = Result<Vec<Delivery>, StoreError>> + Send;

    fn delivered(&self, delivery: &Delivery)
    -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Tries again after `retry_in`, or gives up when `None`.
    fn failed(
        &self,
        delivery: &Delivery,
        retry_in: Option<Duration>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Tries again after `retry_in` without counting an attempt: the delivery was not sent.
    fn postpone(
        &self,
        delivery: &Delivery,
        retry_in: Duration,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
}

/// The endpoints a subscriber app exposes to the Hub.
pub trait AppGateway: Send + Sync + 'static {
    fn accounts(
        &self,
        app: &str,
    ) -> impl Future<Output = Result<Vec<FollowedAccount>, GatewayError>> + Send;

    fn account_status(
        &self,
        app: &str,
        accounts: &[AccountStatus],
    ) -> impl Future<Output = Result<(), GatewayError>> + Send;

    fn deliver(
        &self,
        app: &str,
        signal: &SignalPayload,
    ) -> impl Future<Output = Result<(), GatewayError>> + Send;
}
