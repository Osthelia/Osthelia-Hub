// Osthelia-Hub — db/deliveries
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The delivery queue.

use std::time::Duration;

use domain::{Delivery, DeliveryQueue, SignalPayload, StoreError, TweetSnapshot};
use sqlx::{Row, postgres::PgRow, types::Json};

use crate::{Db, database, rows};

/// Wait before an unreadable row is looked at again: it is kept, so a fix can still deliver it.
const UNREADABLE_DELAY: Duration = Duration::from_secs(6 * 3600);

impl DeliveryQueue for Db {
    async fn due(&self, limit: u32) -> Result<Vec<Delivery>, StoreError> {
        let found = sqlx::query(
            "SELECT g.tweet_id, g.handle, g.url, g.body, g.media, g.text_en, r.*
             FROM signal_apps r JOIN signals g USING (tweet_id)
             WHERE r.next_attempt_at <= now()
             ORDER BY r.next_attempt_at, r.tweet_id LIMIT $1",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(database)?;
        let mut deliveries = Vec::with_capacity(found.len());
        for row in &found {
            match delivery(row) {
                Ok(delivery) => deliveries.push(delivery),
                Err(error) => self.set_aside(row, &error).await?,
            }
        }
        Ok(deliveries)
    }

    async fn delivered(&self, delivery: &Delivery) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE signal_apps SET delivered_at = now(), next_attempt_at = NULL
             WHERE tweet_id = $1 AND app = $2 AND revision = $3",
        )
        .bind(rows::to_column(delivery.tweet_id)?)
        .bind(&delivery.app)
        .bind(delivery.revision)
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn failed(
        &self,
        delivery: &Delivery,
        retry_in: Option<Duration>,
    ) -> Result<(), StoreError> {
        let seconds = retry_in.map(|delay| delay.as_secs_f64());
        sqlx::query(
            "UPDATE signal_apps SET attempts = attempts + 1,
                 next_attempt_at = now() + make_interval(secs => $4)
             WHERE tweet_id = $1 AND app = $2 AND revision = $3",
        )
        .bind(rows::to_column(delivery.tweet_id)?)
        .bind(&delivery.app)
        .bind(delivery.revision)
        // `make_interval` is strict: a NULL delay leaves nothing scheduled.
        .bind(seconds)
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }

    async fn postpone(&self, delivery: &Delivery, retry_in: Duration) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE signal_apps SET next_attempt_at = now() + make_interval(secs => $4)
             WHERE tweet_id = $1 AND app = $2 AND revision = $3 AND next_attempt_at IS NOT NULL",
        )
        .bind(rows::to_column(delivery.tweet_id)?)
        .bind(&delivery.app)
        .bind(delivery.revision)
        .bind(retry_in.as_secs_f64())
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }
}

impl Db {
    async fn set_aside(&self, row: &PgRow, error: &StoreError) -> Result<(), StoreError> {
        let tweet_id: i64 = row.try_get("tweet_id").map_err(database)?;
        let app = rows::text(row, "app")?;
        tracing::error!(app, tweet_id, error = ?error, "unreadable delivery set aside");
        sqlx::query(
            "UPDATE signal_apps SET next_attempt_at = now() + make_interval(secs => $3)
             WHERE tweet_id = $1 AND app = $2",
        )
        .bind(tweet_id)
        .bind(app)
        .bind(UNREADABLE_DELAY.as_secs_f64())
        .execute(&self.pool)
        .await
        .map_err(database)?;
        Ok(())
    }
}

fn delivery(row: &PgRow) -> Result<Delivery, StoreError> {
    let tweet = rows::tweet(row)?;
    let revision = row.try_get("revision").map_err(database)?;
    let attempts: i32 = row.try_get("attempts").map_err(database)?;
    // `media` is a JSON array, checked when the tweet was read.
    let media: Json<Vec<domain::Media>> = row.try_get("media").map_err(database)?;
    Ok(Delivery {
        app: rows::text(row, "app")?,
        tweet_id: tweet.id,
        revision,
        attempts: u32::try_from(attempts).unwrap_or_default(),
        payload: SignalPayload {
            tweet: TweetSnapshot {
                id: tweet.id.to_string(),
                url: tweet.url,
                handle: rows::text(row, "handle")?,
                text: tweet.text,
                text_en: rows::optional_text(row, "text_en")?,
                media: media.0,
                posted_at_ms: rows::posted_at_ms(tweet.id),
            },
            result: rows::outcome(row)?,
        },
    })
}
