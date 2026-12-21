// Osthelia-Hub — db/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The Hub database: pool, migrations and the repositories of the tweet watch.

mod deliveries;
mod rows;
mod store;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use domain::{StoreError, WatchStore};
use sqlx::{
    PgPool, Postgres,
    pool::{PoolConnection, PoolOptions},
    postgres::PgConnectOptions,
};

const MAX_CONNECTIONS: u32 = 4;
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);
const STATEMENT_TIMEOUT: &str = "15s";
/// Advisory lock held by the replica running a pass or sending deliveries.
const WATCH_LOCK: i64 = 0x6f73_7468_656c_6961;

#[derive(Debug, Clone)]
pub struct Db {
    pool: PgPool,
}

/// Released when dropped: the connection is closed, which frees the lock.
pub struct WatchLock {
    _connection: PoolConnection<Postgres>,
}

impl Db {
    /// Connects on first use, so a database that is down does not stop the binary.
    pub fn connect_lazy(url: &str) -> Result<Self, StoreError> {
        let options: PgConnectOptions = url.parse().map_err(database)?;
        let options = options.options([("statement_timeout", STATEMENT_TIMEOUT)]);
        let pool = PoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .acquire_timeout(ACQUIRE_TIMEOUT)
            .connect_lazy_with(options);
        Ok(Self { pool })
    }

    pub async fn migrate(&self) -> Result<(), StoreError> {
        sqlx::migrate!("../../migrations")
            .run(&self.pool)
            .await
            .map_err(database)
    }

    /// `None` when another replica holds it.
    pub async fn try_watch_lock(&self) -> Result<Option<WatchLock>, StoreError> {
        let mut connection = self.pool.acquire().await.map_err(database)?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
            .bind(WATCH_LOCK)
            .fetch_one(&mut *connection)
            .await
            .map_err(database)?;
        if !locked {
            return Ok(None);
        }
        connection.close_on_drop();
        Ok(Some(WatchLock {
            _connection: connection,
        }))
    }

    pub async fn last_pass(&self) -> Result<Option<SystemTime>, StoreError> {
        let seconds: Option<i64> = sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM last_pass_at))::bigint FROM watch_state",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?;
        Ok(seconds
            .and_then(|seconds| u64::try_from(seconds).ok())
            .map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)))
    }

    /// Puts back the pass recorded before `previous`, so a pass stopped by a shutdown is run again
    /// by the next process. Accounts already read keep their cursor, so it only reads what is left.
    pub async fn restore_pass(&self, previous: Option<SystemTime>) -> Result<(), StoreError> {
        match previous {
            Some(at) => WatchStore::record_pass(self, at).await,
            None => {
                sqlx::query("DELETE FROM watch_state")
                    .execute(&self.pool)
                    .await
                    .map_err(database)?;
                Ok(())
            }
        }
    }
}

fn database(error: impl std::error::Error + Send + Sync + 'static) -> StoreError {
    StoreError::Database(Box::new(error))
}

fn unix_seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or_default()
}
