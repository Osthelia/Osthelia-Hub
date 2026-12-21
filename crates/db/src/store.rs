// Osthelia-Hub — db/store
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Accounts, cursors and signals of the tweet watch.

use std::{
    collections::HashSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use domain::{
    AccountUpdate, FollowedAccount, Handle, Outcome, RetrySignal, Signal, StoreError, Subscriber,
    TweetId, WatchStore, WatchedAccount,
};
use sqlx::{Row, types::Json};

use crate::{Db, database, rows, unix_seconds};

impl WatchStore for Db {
    async fn forget_other_apps(&self, apps: &[String]) -> Result<u64, StoreError> {
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let dropped = sqlx::query("DELETE FROM subscriptions WHERE app <> ALL($1::text[])")
            .bind(apps)
            .execute(&mut *transaction)
            .await
            .map_err(database)?;
        sqlx::query(
            "UPDATE signal_apps SET next_attempt_at = NULL
             WHERE next_attempt_at IS NOT NULL AND app <> ALL($1::text[])",
        )
        .bind(apps)
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)?;
        Ok(dropped.rows_affected())
    }

    async fn record_pass(&self, at: SystemTime) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO watch_state (last_pass_at) VALUES (to_timestamp($1::bigint))
             ON CONFLICT (only_row) DO UPDATE SET last_pass_at = excluded.last_pass_at",
        )
        .bind(unix_seconds(at))
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn replace_subscriptions(
        &self,
        app: &str,
        accounts: &[FollowedAccount],
    ) -> Result<(), StoreError> {
        let handles: Vec<&str> = accounts.iter().map(|a| a.handle.as_str()).collect();
        let names: Vec<&str> = accounts.iter().map(|a| a.name.as_str()).collect();
        let mut transaction = self.pool.begin().await.map_err(database)?;
        sqlx::query(
            "INSERT INTO accounts (handle) SELECT unnest($1::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(&handles)
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        sqlx::query("DELETE FROM subscriptions WHERE app = $1")
            .bind(app)
            .execute(&mut *transaction)
            .await
            .map_err(database)?;
        sqlx::query(
            "INSERT INTO subscriptions (app, handle, name)
             SELECT $1, * FROM unnest($2::text[], $3::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(app)
        .bind(&handles)
        .bind(&names)
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        transaction.commit().await.map_err(database)
    }

    async fn followed_accounts(&self) -> Result<Vec<WatchedAccount>, StoreError> {
        let found = sqlx::query(
            "SELECT a.handle, a.x_user_id, a.last_seen_tweet_id, s.app, s.name,
                    EXTRACT(EPOCH FROM COALESCE(a.last_read_at,
                        CASE WHEN a.last_polled_at IS NOT NULL THEN to_timestamp(0) END
                    ))::bigint AS last_read_secs
             FROM accounts a JOIN subscriptions s USING (handle)
             ORDER BY a.last_polled_at NULLS FIRST, a.handle, s.app",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let mut accounts: Vec<WatchedAccount> = Vec::new();
        for row in &found {
            let handle = rows::handle(&rows::text(row, "handle")?)?;
            let subscriber = Subscriber {
                app: rows::text(row, "app")?,
                name: rows::text(row, "name")?,
            };
            match accounts.last_mut() {
                Some(account) if account.handle == handle => account.subscribers.push(subscriber),
                _ => {
                    let last_seen: Option<i64> =
                        row.try_get("last_seen_tweet_id").map_err(database)?;
                    let last_read: Option<i64> = row.try_get("last_read_secs").map_err(database)?;
                    accounts.push(WatchedAccount {
                        handle,
                        user_id: rows::optional_text(row, "x_user_id")?,
                        last_seen: last_seen.map(rows::tweet_id).transpose()?,
                        last_read: last_read
                            .and_then(|secs| u64::try_from(secs).ok())
                            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs)),
                        subscribers: vec![subscriber],
                    });
                }
            }
        }
        Ok(accounts)
    }

    async fn known_tweets(&self, ids: &[TweetId]) -> Result<HashSet<TweetId>, StoreError> {
        let ids: Vec<i64> = ids
            .iter()
            .map(|&id| rows::to_column(id))
            .collect::<Result<_, _>>()?;
        let found: Vec<i64> =
            sqlx::query_scalar("SELECT tweet_id FROM signals WHERE tweet_id = ANY($1)")
                .bind(ids)
                .fetch_all(&self.pool)
                .await
                .map_err(database)?;
        found.into_iter().map(rows::tweet_id).collect()
    }

    async fn save_signal(
        &self,
        signal: &Signal,
        outcomes: &[(String, Outcome)],
    ) -> Result<(), StoreError> {
        let id = rows::to_column(signal.tweet.id)?;
        let mut transaction = self.pool.begin().await.map_err(database)?;
        let inserted = sqlx::query(
            "INSERT INTO signals (tweet_id, handle, url, body, media, posted_at, text_en)
             VALUES ($1, $2, $3, $4, $5, to_timestamp($6::bigint), $7)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(signal.handle.as_str())
        .bind(&signal.tweet.url)
        // PostgreSQL text cannot hold a NUL.
        .bind(signal.tweet.text.replace('\0', ""))
        .bind(Json(&signal.tweet.media))
        .bind(unix_seconds(signal.tweet.id.posted_at()))
        .bind(signal.text_en.as_ref().map(|text| text.replace('\0', "")))
        .execute(&mut *transaction)
        .await
        .map_err(database)?;
        if inserted.rows_affected() == 0 {
            return Ok(());
        }
        for (app, outcome) in outcomes {
            self.upsert_outcome(&mut transaction, id, app, outcome)
                .await?;
        }
        transaction.commit().await.map_err(database)
    }

    async fn update_account(
        &self,
        handle: &Handle,
        update: &AccountUpdate,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE accounts SET
                 x_user_id = CASE WHEN $6 THEN NULL ELSE COALESCE($2, x_user_id) END,
                 last_seen_tweet_id = COALESCE($3, last_seen_tweet_id),
                 last_polled_at = now(),
                 last_read_at = CASE WHEN $5 THEN now() ELSE last_read_at END,
                 fault_code = $4
             WHERE handle = $1",
        )
        .bind(handle.as_str())
        .bind(&update.user_id)
        .bind(update.last_seen.map(rows::to_column).transpose()?)
        .bind(update.fault.map(|fault| fault.code))
        .bind(update.read)
        .bind(update.forget_user_id)
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn errored_signals(
        &self,
        posted_after: SystemTime,
        limit: u32,
    ) -> Result<Vec<RetrySignal>, StoreError> {
        let found = sqlx::query(
            "WITH retryable AS (
                 SELECT g.tweet_id FROM signals g
                 WHERE g.posted_at >= to_timestamp($1::bigint) AND EXISTS (
                     SELECT 1 FROM signal_apps r
                     JOIN subscriptions s ON s.app = r.app AND s.handle = g.handle
                     WHERE r.tweet_id = g.tweet_id AND r.stage = 'error')
                 ORDER BY g.tweet_id DESC LIMIT $2
             )
             SELECT g.tweet_id, g.handle, g.url, g.body, g.media, g.text_en, r.app, s.name
             FROM retryable
             JOIN signals g USING (tweet_id)
             JOIN signal_apps r ON r.tweet_id = g.tweet_id AND r.stage = 'error'
             JOIN subscriptions s ON s.app = r.app AND s.handle = g.handle
             ORDER BY g.tweet_id DESC, r.app",
        )
        .bind(unix_seconds(posted_after))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let mut signals: Vec<RetrySignal> = Vec::new();
        for row in &found {
            let tweet = rows::tweet(row)?;
            let subscriber = Subscriber {
                app: rows::text(row, "app")?,
                name: rows::text(row, "name")?,
            };
            match signals.last_mut() {
                Some(signal) if signal.tweet.id == tweet.id => signal.apps.push(subscriber),
                _ => signals.push(RetrySignal {
                    tweet,
                    handle: rows::handle(&rows::text(row, "handle")?)?,
                    text_en: rows::optional_text(row, "text_en")?,
                    apps: vec![subscriber],
                }),
            }
        }
        Ok(signals)
    }

    async fn save_retry(
        &self,
        signal: &RetrySignal,
        outcomes: &[(String, Outcome)],
    ) -> Result<(), StoreError> {
        let id = rows::to_column(signal.tweet.id)?;
        let mut transaction = self.pool.begin().await.map_err(database)?;
        sqlx::query("UPDATE signals SET text_en = $2 WHERE tweet_id = $1")
            .bind(id)
            .bind(signal.text_en.as_ref().map(|text| text.replace('\0', "")))
            .execute(&mut *transaction)
            .await
            .map_err(database)?;
        for (app, outcome) in outcomes {
            self.upsert_outcome(&mut transaction, id, app, outcome)
                .await?;
        }
        transaction.commit().await.map_err(database)
    }
}

impl Db {
    /// Writes a result and queues it for delivery.
    async fn upsert_outcome(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        tweet_id: i64,
        app: &str,
        outcome: &Outcome,
    ) -> Result<(), StoreError> {
        let c = rows::columns(outcome);
        sqlx::query(
            "INSERT INTO signal_apps (tweet_id, app, stage, rule_id, verdict, topic, players,
                 reason, model, input_tokens, output_tokens, fault_origin, fault_code)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (tweet_id, app) DO UPDATE SET
                 stage = excluded.stage, rule_id = excluded.rule_id, verdict = excluded.verdict,
                 topic = excluded.topic, players = excluded.players, reason = excluded.reason,
                 model = excluded.model, input_tokens = excluded.input_tokens,
                 output_tokens = excluded.output_tokens, fault_origin = excluded.fault_origin,
                 fault_code = excluded.fault_code, revision = signal_apps.revision + 1,
                 attempts = 0, next_attempt_at = now(), delivered_at = NULL",
        )
        .bind(tweet_id)
        .bind(app)
        .bind(c.stage)
        .bind(c.rule_id)
        .bind(c.verdict)
        .bind(c.topic.map(|value| value.replace('\0', "")))
        .bind(c.players)
        .bind(c.reason.map(|value| value.replace('\0', "")))
        .bind(c.model)
        .bind(c.input_tokens)
        .bind(c.output_tokens)
        .bind(c.fault_origin)
        .bind(c.fault_code)
        .execute(&mut **transaction)
        .await
        .map_err(database)?;
        Ok(())
    }
}
