// Osthelia-Hub — db/tests/postgres
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Every query against a real PostgreSQL. Skipped without `TEST_DATABASE_URL`, which must point to a
//! throwaway database: its tables are emptied.

#![allow(clippy::unwrap_used, clippy::print_stderr)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use db::Db;
use domain::{
    AccountKind, AccountUpdate, Classification, DeliveryQueue, Fault, FaultOrigin, FollowedAccount,
    Media, MediaKind, Outcome, Signal, Tweet, TweetId, Verdict, WatchStore,
};
use sqlx::Connection;

const FAULT: Fault = Fault {
    origin: FaultOrigin::Provider,
    code: "llm_timeout",
};

fn followed(handle: &str) -> FollowedAccount {
    FollowedAccount {
        handle: handle.parse().unwrap(),
        name: "Team".to_owned(),
        kind: AccountKind::Team,
    }
}

fn recent_id(age: Duration) -> TweetId {
    let millis = (SystemTime::now() - age)
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    TweetId((u64::try_from(millis).unwrap() - 1_288_834_974_657) << 22)
}

#[tokio::test]
async fn stores_retries_and_delivers() {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("TEST_DATABASE_URL is not set, skipped");
        return;
    };
    let db = Db::connect_lazy(&url).unwrap();
    db.migrate().await.unwrap();
    let mut admin = sqlx::PgConnection::connect(&url).await.unwrap();
    sqlx::query("TRUNCATE accounts, subscriptions, signals, signal_apps, watch_state")
        .execute(&mut admin)
        .await
        .unwrap();

    // Subscriptions.
    db.replace_subscriptions("gc_stats", &[followed("team"), followed("old")])
        .await
        .unwrap();
    db.replace_subscriptions("scouting", &[followed("team")])
        .await
        .unwrap();
    db.replace_subscriptions("gc_stats", &[followed("team"), followed("team")])
        .await
        .unwrap();
    let accounts = db.followed_accounts().await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].subscribers.len(), 2);
    assert_eq!(accounts[0].last_seen, None);

    // Signals.
    let id = recent_id(Duration::from_secs(3600));
    let signal = Signal {
        tweet: Tweet {
            id,
            url: "https://x.com/team/status/1".to_owned(),
            text: "Ana joins\0".to_owned(),
            media: vec![Media {
                kind: MediaKind::Photo,
                url: "https://img".to_owned(),
                preview_url: None,
            }],
            is_retweet: false,
            is_reply: false,
        },
        handle: "team".parse().unwrap(),
        text_en: None,
    };
    let classified = Outcome::Classified {
        classification: Classification {
            verdict: Verdict::Relevant,
            topic: "roster_join".to_owned(),
            players: vec!["Ana".to_owned()],
            reason: "said so".to_owned(),
        },
        model: "model".to_owned(),
        input_tokens: 10,
        output_tokens: 2,
    };
    let outcomes = [
        ("gc_stats".to_owned(), classified.clone()),
        (
            "scouting".to_owned(),
            Outcome::Error {
                fault: FAULT.into(),
            },
        ),
    ];
    db.save_signal(&signal, &outcomes).await.unwrap();
    db.save_signal(&signal, &outcomes).await.unwrap();
    assert!(
        db.known_tweets(&[id, TweetId(1)])
            .await
            .unwrap()
            .contains(&id)
    );

    db.update_account(
        &signal.handle,
        &AccountUpdate {
            user_id: Some("7".to_owned()),
            last_seen: Some(id),
            read: false,
            forget_user_id: false,
            fault: Some(FAULT),
        },
    )
    .await
    .unwrap();
    // Tried but never read, so it is overdue.
    let account = db.followed_accounts().await.unwrap().remove(0);
    assert_eq!(account.last_read, Some(UNIX_EPOCH));
    db.update_account(
        &signal.handle,
        &AccountUpdate {
            user_id: None,
            last_seen: None,
            read: true,
            forget_user_id: false,
            fault: None,
        },
    )
    .await
    .unwrap();
    let account = db.followed_accounts().await.unwrap().remove(0);
    assert_eq!(account.user_id.as_deref(), Some("7"));
    assert_eq!(account.last_seen, Some(id));
    assert!(account.last_read > Some(UNIX_EPOCH));
    db.update_account(
        &signal.handle,
        &AccountUpdate {
            user_id: None,
            last_seen: None,
            read: false,
            forget_user_id: true,
            fault: Some(FAULT),
        },
    )
    .await
    .unwrap();
    let forgotten = db.followed_accounts().await.unwrap().remove(0);
    assert_eq!(forgotten.user_id, None);
    assert_eq!(forgotten.last_read, account.last_read);

    // Deliveries.
    let due = db.due(10).await.unwrap();
    assert_eq!(due.len(), 2);
    assert_eq!(due[0].payload.result, classified);
    assert_eq!(due[0].payload.tweet.text, "Ana joins");
    assert_eq!(due[0].payload.tweet.media, signal.tweet.media);
    db.delivered(&due[0]).await.unwrap();
    // A postponed delivery keeps its attempts.
    db.postpone(&due[1], Duration::ZERO).await.unwrap();
    let postponed = db.due(10).await.unwrap();
    assert_eq!(postponed.len(), 1);
    assert_eq!(postponed[0].attempts, 0);
    db.failed(&due[1], Some(Duration::from_secs(60)))
        .await
        .unwrap();
    assert!(db.due(10).await.unwrap().is_empty());

    // Retry: only the failed app comes back, and its new result is queued again.
    let an_hour_ago = SystemTime::now() - Duration::from_secs(7200);
    let errored = db.errored_signals(an_hour_ago, 10).await.unwrap();
    assert_eq!(errored.len(), 1);
    assert_eq!(errored[0].apps.len(), 1);
    assert_eq!(errored[0].apps[0].app, "scouting");
    db.save_retry(&errored[0], &[("scouting".to_owned(), classified.clone())])
        .await
        .unwrap();
    assert!(
        db.errored_signals(an_hour_ago, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let again = db.due(10).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!((again[0].revision, again[0].attempts), (2, 0));
    // A late acknowledgement of the former result does not cover the new one.
    db.delivered(&due[1]).await.unwrap();
    assert_eq!(db.due(10).await.unwrap().len(), 1);
    db.failed(&again[0], None).await.unwrap();
    assert!(db.due(10).await.unwrap().is_empty());

    // An unreadable row is set aside and does not hold back the others.
    sqlx::query("UPDATE signal_apps SET next_attempt_at = now()")
        .execute(&mut admin)
        .await
        .unwrap();
    sqlx::query("UPDATE signal_apps SET topic = NULL WHERE app = 'scouting'")
        .execute(&mut admin)
        .await
        .unwrap();
    let readable = db.due(10).await.unwrap();
    assert_eq!(readable.len(), 1);
    assert_eq!(readable[0].app, "gc_stats");
    db.delivered(&readable[0]).await.unwrap();
    assert!(db.due(10).await.unwrap().is_empty());

    // Lock and last pass.
    let lock = db.try_watch_lock().await.unwrap().unwrap();
    assert!(db.try_watch_lock().await.unwrap().is_none());
    drop(lock);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(db.try_watch_lock().await.unwrap().is_some());
    assert_eq!(db.last_pass().await.unwrap(), None);
    let at = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    db.record_pass(at).await.unwrap();
    db.record_pass(at).await.unwrap();
    assert_eq!(db.last_pass().await.unwrap(), Some(at));
    db.restore_pass(None).await.unwrap();
    assert_eq!(db.last_pass().await.unwrap(), None);
    db.restore_pass(Some(at)).await.unwrap();
    assert_eq!(db.last_pass().await.unwrap(), Some(at));

    // An app removed from the configuration is neither read nor delivered any more.
    sqlx::query("UPDATE signal_apps SET next_attempt_at = now() WHERE app = 'scouting'")
        .execute(&mut admin)
        .await
        .unwrap();
    assert_eq!(
        db.forget_other_apps(&["gc_stats".to_owned()])
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        db.followed_accounts().await.unwrap()[0].subscribers.len(),
        1
    );
    assert!(db.due(10).await.unwrap().is_empty());
}
