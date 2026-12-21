// Osthelia-Hub — ingest/main
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Public binary: live data receiver, only the probes so far.

use std::process::ExitCode;

use axum::Router;
use config::IngestConfig;
use telemetry::ErrorTracking;
use tracing::Level;

// A single thread keeps memory low and is enough for IO bound work.
#[tokio::main(flavor = "current_thread")]
#[allow(
    clippy::print_stderr,
    reason = "the log subscriber may not be installed"
)]
async fn main() -> ExitCode {
    let config = IngestConfig::from_env();
    let level = config
        .as_ref()
        .map_or(Level::INFO, |config| config.log_level);
    let tracking = config
        .as_ref()
        .ok()
        .and_then(|config| config.sentry.as_ref())
        .map(|sentry| ErrorTracking {
            dsn: sentry.dsn.expose(),
            environment: sentry.environment.as_deref(),
            release: concat!(env!("CARGO_PKG_NAME"), "@", env!("CARGO_PKG_VERSION")),
        });
    // Held until the end of `main`, so the last errors are sent.
    let _telemetry = match telemetry::init(level, tracking) {
        Ok(telemetry) => telemetry,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let config = match config {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(error = %error, "invalid configuration");
            return ExitCode::FAILURE;
        }
    };

    match http::run(config.port, http::app(Router::new())).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = ?error, "server stopped with an error");
            ExitCode::FAILURE
        }
    }
}
