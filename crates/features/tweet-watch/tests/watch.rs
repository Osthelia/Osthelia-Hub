// Osthelia-Hub — tweet-watch/tests/watch
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! One pass with fake services and a database in memory.

#![allow(clippy::unwrap_used)]

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use domain::{
    AccountKind, AccountStatus, AccountUpdate, AppGateway, FaultOrigin, FollowedAccount,
    GatewayError, Handle, Outcome, RetrySignal, Signal, SignalPayload, StoreError, Subscriber,
    Tweet, TweetId, WatchStore, WatchedAccount,
};
use llm::{FakeLlm, LlmError, ToolAnswer, Usage};
use serde_json::json;
use translation::FakeTranslator;
use tweet_watch::{AppConfig, Catalog, MAX_PAGES, Stop, Watch, collect};
use x::{FakeX, TweetPage, XError};

/// An arbitrary present, far enough from the snowflake epoch.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

/// The id of a tweet posted `hours` before `now`.
fn id(hours: u64) -> TweetId {
    let millis = (1_800_000_000 - hours * 3600) * 1000 - 1_288_834_974_657;
    TweetId(millis << 22)
}

fn tweet(hours: u64, text: &str) -> Tweet {
    Tweet {
        id: id(hours),
        url: String::new(),
        text: text.to_owned(),
        media: Vec::new(),
        is_retweet: false,
        is_reply: false,
    }
}

fn page(tweets: Vec<Tweet>, next: Option<&str>) -> Result<TweetPage, XError> {
    Ok(TweetPage {
        tweets,
        next_cursor: next.map(str::to_owned),
    })
}

fn handle(name: &str) -> Handle {
    name.parse().unwrap()
}

#[derive(Default)]
struct State {
    accounts: BTreeMap<String, WatchedAccount>,
    signals: Vec<(Signal, Vec<(String, Outcome)>)>,
    faults: BTreeMap<String, Option<&'static str>>,
    pass: Option<SystemTime>,
    accounts_down: bool,
    /// Outcomes given to each `save_retry`.
    retries: Vec<Vec<(String, Outcome)>>,
    updates: BTreeMap<String, AccountUpdate>,
}

#[derive(Default)]
struct MemoryStore(Mutex<State>);

impl MemoryStore {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl WatchStore for MemoryStore {
    async fn forget_other_apps(&self, apps: &[String]) -> Result<u64, StoreError> {
        let mut dropped = 0;
        for account in self.state().accounts.values_mut() {
            let before = account.subscribers.len();
            account.subscribers.retain(|s| apps.contains(&s.app));
            dropped += (before - account.subscribers.len()) as u64;
        }
        Ok(dropped)
    }

    async fn record_pass(&self, at: SystemTime) -> Result<(), StoreError> {
        self.state().pass = Some(at);
        Ok(())
    }

    async fn replace_subscriptions(
        &self,
        app: &str,
        accounts: &[FollowedAccount],
    ) -> Result<(), StoreError> {
        let mut state = self.state();
        for account in state.accounts.values_mut() {
            account.subscribers.retain(|s| s.app != app);
        }
        for followed in accounts {
            state
                .accounts
                .entry(followed.handle.as_str().to_owned())
                .or_insert_with(|| WatchedAccount {
                    handle: followed.handle.clone(),
                    user_id: None,
                    last_seen: None,
                    last_read: None,
                    subscribers: Vec::new(),
                })
                .subscribers
                .push(Subscriber {
                    app: app.to_owned(),
                    name: followed.name.clone(),
                });
        }
        Ok(())
    }

    async fn followed_accounts(&self) -> Result<Vec<WatchedAccount>, StoreError> {
        let state = self.state();
        if state.accounts_down {
            return Err(StoreError::Corrupted("accounts"));
        }
        Ok(state
            .accounts
            .values()
            .filter(|a| !a.subscribers.is_empty())
            .cloned()
            .collect())
    }

    async fn known_tweets(&self, ids: &[TweetId]) -> Result<HashSet<TweetId>, StoreError> {
        Ok(self
            .state()
            .signals
            .iter()
            .map(|(signal, _)| signal.tweet.id)
            .filter(|id| ids.contains(id))
            .collect())
    }

    async fn save_signal(
        &self,
        signal: &Signal,
        outcomes: &[(String, Outcome)],
    ) -> Result<(), StoreError> {
        self.state()
            .signals
            .push((signal.clone(), outcomes.to_vec()));
        Ok(())
    }

    async fn update_account(
        &self,
        handle: &Handle,
        update: &AccountUpdate,
    ) -> Result<(), StoreError> {
        let mut state = self.state();
        let name = handle.as_str().to_owned();
        state
            .faults
            .insert(name.clone(), update.fault.map(|f| f.code));
        state.updates.insert(name.clone(), update.clone());
        let account = state.accounts.get_mut(&name).unwrap();
        account.user_id = update.user_id.clone().or(account.user_id.take());
        if update.forget_user_id {
            account.user_id = None;
        }
        account.last_seen = update.last_seen.or(account.last_seen);
        Ok(())
    }

    async fn errored_signals(
        &self,
        _posted_after: SystemTime,
        _limit: u32,
    ) -> Result<Vec<RetrySignal>, StoreError> {
        let mut signals: Vec<RetrySignal> = self
            .state()
            .signals
            .iter()
            .filter_map(|(signal, outcomes)| {
                let apps: Vec<Subscriber> = outcomes
                    .iter()
                    .filter(|(_, o)| matches!(o, Outcome::Error { .. }))
                    .map(|(app, _)| Subscriber {
                        app: app.clone(),
                        name: "Team".to_owned(),
                    })
                    .collect();
                (!apps.is_empty()).then(|| RetrySignal {
                    tweet: signal.tweet.clone(),
                    handle: signal.handle.clone(),
                    text_en: signal.text_en.clone(),
                    apps,
                })
            })
            .collect();
        // Newest first, as the database does.
        signals.sort_by_key(|signal| std::cmp::Reverse(signal.tweet.id));
        Ok(signals)
    }

    async fn save_retry(
        &self,
        retried: &RetrySignal,
        outcomes: &[(String, Outcome)],
    ) -> Result<(), StoreError> {
        let mut state = self.state();
        let (signal, stored) = state
            .signals
            .iter_mut()
            .find(|(signal, _)| signal.tweet.id == retried.tweet.id)
            .unwrap();
        signal.text_en = retried.text_en.clone();
        for (app, outcome) in outcomes {
            match stored.iter_mut().find(|(stored_app, _)| stored_app == app) {
                Some(entry) => entry.1 = outcome.clone(),
                None => stored.push((app.clone(), outcome.clone())),
            }
        }
        state.retries.push(outcomes.to_vec());
        Ok(())
    }
}

#[derive(Default)]
struct Apps {
    down: bool,
    handles: Vec<&'static str>,
    /// Followed as players.
    players: Vec<&'static str>,
    statuses: Mutex<Vec<AccountStatus>>,
}

impl AppGateway for Apps {
    async fn accounts(&self, _app: &str) -> Result<Vec<FollowedAccount>, GatewayError> {
        if self.down {
            return Err(GatewayError::Unreachable);
        }
        Ok(self
            .handles
            .iter()
            .map(|name| (name, AccountKind::Team))
            .chain(self.players.iter().map(|name| (name, AccountKind::Player)))
            .map(|(name, kind)| FollowedAccount {
                handle: handle(name),
                name: "Name".to_owned(),
                kind,
            })
            .collect())
    }

    async fn account_status(
        &self,
        _app: &str,
        accounts: &[AccountStatus],
    ) -> Result<(), GatewayError> {
        self.statuses.lock().unwrap().extend_from_slice(accounts);
        Ok(())
    }

    async fn deliver(&self, _app: &str, _signal: &SignalPayload) -> Result<(), GatewayError> {
        Ok(())
    }
}

struct Setup {
    catalog: Catalog,
    ids: Vec<String>,
    store: MemoryStore,
    source: FakeX,
    llm: FakeLlm,
    translator: FakeTranslator,
    apps: Apps,
}

impl Setup {
    fn new(handles: Vec<&'static str>) -> Self {
        let source = FakeX::default();
        for (index, name) in handles.iter().enumerate() {
            source.add_user(handle(name), &index.to_string());
        }
        Self {
            catalog: Catalog::embedded().unwrap(),
            ids: vec!["gc_stats".to_owned()],
            store: MemoryStore::default(),
            source,
            llm: FakeLlm::default(),
            translator: FakeTranslator::default(),
            apps: Apps {
                handles,
                ..Apps::default()
            },
        }
    }

    async fn run(&self) -> tweet_watch::PassStats {
        self.try_run().await.unwrap()
    }

    async fn try_run(&self) -> Result<tweet_watch::PassStats, StoreError> {
        Watch {
            catalog: &self.catalog,
            store: &self.store,
            source: &self.source,
            llm: &self.llm,
            translator: Some(&self.translator),
            gateway: &self.apps,
            apps: &self.ids,
        }
        .run(now())
        .await
    }

    fn with_players(players: Vec<&'static str>) -> Self {
        let mut setup = Self::new(Vec::new());
        for (index, name) in players.iter().enumerate() {
            setup.source.add_user(handle(name), &index.to_string());
        }
        setup.apps.players = players;
        setup
    }

    fn answer(&self, verdict: &str, topic: &str) {
        self.answer_for("gc_stats", verdict, topic);
    }

    fn answer_for(&self, config: &str, verdict: &str, topic: &str) {
        self.llm.push(Ok(ToolAnswer {
            input: json!({ config: {
                "verdict": verdict, "topic": topic, "players": ["Ana"], "reason": "said so"
            } }),
            usage: Usage {
                input_tokens: 10,
                output_tokens: 2,
            },
        }));
    }
}

#[tokio::test]
async fn stores_classifies_and_translates_new_tweets() {
    let setup = Setup::new(vec!["team"]);
    let mut retweet = tweet(1, "RT something");
    retweet.is_retweet = true;
    setup.source.push_page(
        handle("team"),
        page(
            vec![
                retweet.clone(),
                tweet(2, "Bienvenue Ana dans le roster"),
                tweet(3, "League of Legends roster"),
            ],
            None,
        ),
    );
    setup.answer("relevant", "roster_join");

    let stats = setup.run().await;

    assert_eq!(
        (stats.tweets, stats.excluded, stats.classified, stats.errors),
        (2, 1, 1, 0)
    );
    let state = setup.store.state();
    // Oldest first, and the other game never reached the LLM.
    assert!(matches!(
        &state.signals[0].1[0].1,
        Outcome::Excluded { rule_id } if rule_id == "other_game"
    ));
    assert_eq!(state.signals[0].0.text_en, None);
    assert_eq!(
        state.signals[1].0.text_en.as_deref(),
        Some("en:Bienvenue Ana dans le roster")
    );
    assert_eq!(setup.llm.calls().len(), 1);
    // The retweet is not stored but not paged again either.
    assert_eq!(state.accounts["team"].last_seen, Some(retweet.id));
    assert_eq!(state.accounts["team"].user_id.as_deref(), Some("0"));
}

#[tokio::test]
async fn retries_a_failed_classification_on_a_later_pass() {
    let setup = Setup::new(vec!["team"]);
    setup.source.push_page(
        handle("team"),
        page(vec![tweet(1, "Ana joins the roster")], None),
    );
    setup.llm.push(Err(LlmError::Refused));

    let first = setup.run().await;
    assert_eq!((first.errors, first.retried), (1, 0));
    assert_eq!(setup.llm.calls().len(), 1);

    setup.answer("relevant", "roster_join");
    let second = setup.run().await;
    assert_eq!(second.retried, 1);
    let state = setup.store.state();
    assert!(matches!(
        state.signals[0].1[0].1,
        Outcome::Classified { .. }
    ));
    assert!(state.signals[0].0.text_en.is_some());
}

#[tokio::test]
async fn stops_when_the_classifier_keeps_failing() {
    let setup = Setup::new(vec!["a", "b"]);
    for name in ["a", "b"] {
        let offset = if name == "a" { 0 } else { 10 };
        let tweets = (1..=4)
            .map(|hour| tweet(hour + offset, "joins the roster"))
            .collect();
        setup.source.push_page(handle(name), page(tweets, None));
    }
    for _ in 0..8 {
        setup.llm.push(Err(LlmError::NoCredits));
    }

    let stats = setup.run().await;

    assert_eq!(setup.llm.calls().len(), 3);
    assert_eq!((stats.accounts, stats.errors), (1, 3));
    // Read again next time.
    assert_eq!(setup.store.state().accounts["a"].last_seen, None);
    assert_eq!(setup.apps.statuses.lock().unwrap()[0].fault, None);
}

#[tokio::test]
async fn a_failing_account_does_not_stop_the_others() {
    let setup = Setup::new(vec!["gone", "team"]);
    setup
        .source
        .push_page(handle("gone"), Err(XError::InvalidResponse));
    setup.source.push_page(
        handle("team"),
        page(vec![tweet(1, "League of Legends")], None),
    );

    let stats = setup.run().await;

    assert_eq!(
        (stats.accounts, stats.failed_accounts, stats.tweets),
        (2, 1, 1)
    );
    assert_eq!(
        setup.store.state().faults["gone"],
        Some("x_invalid_response")
    );
    let statuses = setup.apps.statuses.lock().unwrap();
    assert_eq!(statuses[0].fault.unwrap().origin, FaultOrigin::Provider);
}

#[tokio::test]
async fn our_own_x_failure_stops_the_pass_and_is_not_told_to_apps() {
    let setup = Setup::new(vec!["a", "b"]);
    setup.source.push_page(handle("a"), Err(XError::NoCredits));

    let stats = setup.run().await;

    assert_eq!((stats.accounts, stats.failed_accounts), (1, 1));
    assert_eq!(setup.apps.statuses.lock().unwrap()[0].fault, None);
}

#[tokio::test]
async fn stops_the_pass_when_the_source_cannot_read_x() {
    let setup = Setup::new(vec!["a", "b", "c", "d"]);
    for name in ["a", "b", "c"] {
        setup
            .source
            .push_page(handle(name), Err(XError::UpstreamFailed));
    }

    let stats = setup.run().await;

    assert_eq!((stats.accounts, stats.failed_accounts), (3, 3));
    assert!(stats.stopped_early);
}

#[tokio::test]
async fn an_account_read_in_between_keeps_the_pass_going() {
    let setup = Setup::new(vec!["a", "b", "c", "d", "e"]);
    for name in ["a", "b", "d", "e"] {
        setup
            .source
            .push_page(handle(name), Err(XError::UpstreamFailed));
    }

    let stats = setup.run().await;

    assert_eq!((stats.accounts, stats.failed_accounts), (5, 4));
    assert!(!stats.stopped_early);
}

#[tokio::test]
async fn stops_the_pass_when_the_source_is_failing() {
    let setup = Setup::new(vec!["a", "b", "c", "d"]);
    for name in ["a", "b", "c"] {
        let error = XError::Unavailable { status: 503 };
        setup.source.push_page(handle(name), Err(error));
    }

    let stats = setup.run().await;

    assert_eq!((stats.accounts, stats.failed_accounts), (3, 3));
    assert!(stats.stopped_early);
    assert!(!setup.store.state().updates["a"].read);
}

#[tokio::test]
async fn resolves_again_an_account_that_is_gone() {
    let setup = Setup::new(vec!["team"]);
    setup.run().await;
    assert!(setup.store.state().updates["team"].read);
    setup
        .source
        .push_page(handle("team"), Err(XError::UnknownAccount));

    setup.run().await;

    assert_eq!(setup.store.state().accounts["team"].user_id, None);
    // The app is told, with the id it knows.
    let statuses = setup.apps.statuses.lock().unwrap();
    let last = statuses.last().unwrap();
    assert_eq!(last.user_id.as_deref(), Some("0"));
    assert_eq!(last.fault.unwrap().origin, FaultOrigin::Account);
}

/// Five tweets, all but the second oldest failing: the three newest come first in the retries.
async fn with_failed_tweets() -> Setup {
    let setup = Setup::new(vec!["team"]);
    let tweets = (1..=5)
        .map(|hour| tweet(hour, "Ana joins the roster"))
        .collect();
    setup.source.push_page(handle("team"), page(tweets, None));
    setup.llm.push(Err(LlmError::Refused));
    setup.answer("relevant", "roster_join");
    for _ in 0..3 {
        setup.llm.push(Err(LlmError::Refused));
    }
    setup.run().await;
    setup
}

#[tokio::test]
async fn tweets_that_always_fail_do_not_hold_back_the_other_retries() {
    let setup = with_failed_tweets().await;
    for _ in 0..3 {
        setup.llm.push(Err(LlmError::Refused));
    }
    setup.answer("relevant", "roster_join");

    let stats = setup.run().await;

    assert_eq!(stats.retried, 1);
    assert!(!stats.stopped_early);
}

#[tokio::test]
async fn stops_the_retries_when_the_classifier_is_down() {
    let setup = with_failed_tweets().await;
    for _ in 0..4 {
        setup.llm.push(Err(LlmError::NoCredits));
    }

    let stats = setup.run().await;

    assert_eq!(setup.llm.calls().len(), 8);
    assert!(stats.stopped_early);
}

#[tokio::test]
async fn an_app_that_is_down_keeps_its_accounts() {
    let mut setup = Setup::new(vec!["team"]);
    setup.run().await;
    setup.apps.down = true;

    assert_eq!(setup.run().await.accounts, 1);
}

#[tokio::test]
async fn pages_until_the_last_seen_tweet() {
    let source = FakeX::default();
    let team = handle("team");
    // The first one is pinned and old.
    source.push_page(
        team.clone(),
        page(vec![tweet(900, "pinned"), tweet(1, "a")], Some("2")),
    );
    source.push_page(
        team.clone(),
        page(vec![tweet(2, "b"), tweet(50, "seen")], Some("3")),
    );

    let collected = collect(&source, &team, "7", Some(id(50)), now())
        .await
        .unwrap();

    assert_eq!(collected.stop, Some(Stop::KnownTweet));
    assert_eq!(collected.newest_seen, Some(id(1)));
    let ids: Vec<TweetId> = collected.tweets.iter().map(|t| t.id).collect();
    assert_eq!(ids, [id(2), id(1)]);
    let calls = source.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].cursor.as_deref(), Some("2"));
    assert_eq!(calls[0].user_id, "7");
}

#[tokio::test]
async fn keeps_a_first_run_to_seven_days_and_twenty_pages() {
    let source = FakeX::default();
    let team = handle("team");
    source.push_page(
        team.clone(),
        page(vec![tweet(1, "a"), tweet(8 * 24, "old")], Some("2")),
    );
    let collected = collect(&source, &team, "7", None, now()).await.unwrap();
    assert_eq!(collected.stop, Some(Stop::OutsideWindow));
    assert_eq!(collected.tweets.len(), 1);

    let source = FakeX::default();
    for index in 0..30 {
        source.push_page(
            team.clone(),
            page(vec![tweet(index + 1, "a")], Some("next")),
        );
    }
    let collected = collect(&source, &team, "7", None, now()).await.unwrap();
    assert_eq!(collected.stop, Some(Stop::MaxPages));
    assert_eq!(source.calls().len(), MAX_PAGES);
}

#[tokio::test]
async fn forgets_the_apps_no_longer_configured() {
    let setup = Setup::new(vec!["team"]);
    setup
        .store
        .replace_subscriptions(
            "removed",
            &[FollowedAccount {
                handle: handle("old"),
                name: "Old".to_owned(),
                kind: AccountKind::Team,
            }],
        )
        .await
        .unwrap();

    assert_eq!(setup.run().await.accounts, 1);
    assert!(
        setup
            .source
            .calls()
            .iter()
            .all(|call| call.handle == handle("team"))
    );
}

#[tokio::test]
async fn records_the_pass_only_once_the_accounts_are_read() {
    let setup = Setup::new(vec!["team"]);
    setup.store.state().accounts_down = true;
    assert!(setup.try_run().await.is_err());
    assert_eq!(setup.store.state().pass, None);

    setup.store.state().accounts_down = false;
    setup.run().await;
    assert_eq!(setup.store.state().pass, Some(now()));
}

const LFT: &str = r#"
id = "lft_app"
[llm]
prompt = "Look for players looking for a team."
[llm.topics]
relevant = ["lft"]
not_relevant = ["noise"]
"#;

#[tokio::test]
async fn a_bad_answer_for_one_app_neither_stops_the_pass_nor_is_sent_again() {
    let apps = [include_str!("../rules/gc-stats.toml"), LFT]
        .map(|source| AppConfig::parse(source).unwrap());
    let mut setup = Setup::new(vec!["team"]);
    setup.catalog = Catalog::new("Base.", apps.into()).unwrap();
    setup.ids = vec!["gc_stats".to_owned(), "lft_app".to_owned()];
    let tweets = (1..=4)
        .map(|hour| tweet(hour, "Ana joins the roster"))
        .collect();
    setup.source.push_page(handle("team"), page(tweets, None));
    let gc_stats =
        json!({ "verdict": "relevant", "topic": "roster_join", "players": [], "reason": "" });
    for _ in 0..4 {
        setup.llm.push(Ok(ToolAnswer {
            input: json!({ "gc_stats": gc_stats, "lft_app": { "verdict": "maybe" } }),
            usage: Usage::default(),
        }));
    }

    let first = setup.run().await;
    assert_eq!((first.tweets, first.classified, first.errors), (4, 4, 4));

    for _ in 0..4 {
        setup.llm.push(Ok(ToolAnswer {
            input: json!({ "lft_app": { "verdict": "not_relevant", "topic": "noise", "players": [], "reason": "" } }),
            usage: Usage::default(),
        }));
    }
    assert_eq!(setup.run().await.retried, 4);
    let state = setup.store.state();
    // Only the result that changed is stored and queued again.
    assert!(
        state
            .retries
            .iter()
            .all(|outcomes| outcomes.len() == 1 && outcomes[0].0 == "lft_app")
    );
    assert!(state.signals.iter().all(|(_, outcomes)| {
        outcomes.len() == 2
            && outcomes
                .iter()
                .all(|(_, o)| matches!(o, Outcome::Classified { .. }))
    }));
}

/// The players the pass of `now()` reads, among those given.
fn due_players(players: &[&'static str]) -> Vec<&'static str> {
    players
        .iter()
        .copied()
        .filter(|name| {
            let account = WatchedAccount {
                handle: handle(name),
                user_id: None,
                last_seen: None,
                last_read: None,
                subscribers: vec![Subscriber {
                    app: "gc_stats_players".to_owned(),
                    name: String::new(),
                }],
            };
            tweet_watch::is_due(&account, now())
        })
        .collect()
}

#[tokio::test]
async fn reads_a_wave_of_players_and_every_team() {
    let players = vec!["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"];
    let due = due_players(&players);
    assert!(!due.is_empty() && due.len() < players.len());
    let mut setup = Setup::with_players(players);
    setup.apps.handles = vec!["team"];
    setup.source.add_user(handle("team"), "99");

    let stats = setup.run().await;

    assert_eq!(stats.accounts as usize, due.len() + 1);
    let mut read: Vec<String> = setup
        .source
        .calls()
        .iter()
        .map(|call| call.handle.as_str().to_owned())
        .collect();
    read.sort();
    let mut expected: Vec<String> = due.iter().map(|name| (*name).to_owned()).collect();
    expected.push("team".to_owned());
    expected.sort();
    assert_eq!(read, expected);
}

#[tokio::test]
async fn judges_a_player_with_the_rules_of_the_players() {
    let players = vec!["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"];
    let due = due_players(&players);
    let setup = Setup::with_players(players);
    setup.source.push_page(
        handle(due[0]),
        page(vec![tweet(2, "LFT, open to offers, DMs open")], None),
    );
    setup.answer_for("gc_stats_players", "relevant", "lft");

    let stats = setup.run().await;

    assert_eq!((stats.tweets, stats.classified), (1, 1));
    let state = setup.store.state();
    let (_, outcomes) = &state.signals[0];
    assert_eq!(outcomes[0].0, "gc_stats_players");
    assert!(matches!(
        &outcomes[0].1,
        Outcome::Classified { classification, .. } if classification.topic == "lft"
    ));
    // The prompt of the players, not the one of the teams.
    let calls = setup.llm.calls();
    assert!(calls[0].system.contains("gc_stats_players"));
    assert!(!calls[0].system.contains("official X account"));
}
