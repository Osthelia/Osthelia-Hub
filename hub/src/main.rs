// Osthelia-Hub — hub/main
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Internal binary: Discord notifications and the tweet watch.

mod modules;
mod watch;

use std::process::ExitCode;

use config::HubConfig;
use modules::Modules;
use telemetry::ErrorTracking;
use tokio::sync::oneshot;
use tracing::Level;

// A single thread keeps memory low and is enough for IO bound work.
#[tokio::main(flavor = "current_thread")]
#[allow(
    clippy::print_stderr,
    reason = "the log subscriber may not be installed"
)]
async fn main() -> ExitCode {
    let config = HubConfig::from_env();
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

    // Registered before anything starts, so no signal is missed.
    let signal = match http::shutdown_signal() {
        Ok(signal) => signal,
        Err(error) => {
            tracing::error!(error = ?error, "failed to install signal handlers");
            return ExitCode::FAILURE;
        }
    };
    let modules = Modules::start(config.modules);
    let mut routes = modules
        .routes()
        .merge(http::health_routes(modules.health()));
    if let Some(key) = &config.admin_key {
        let restarted = modules.clone();
        routes = routes.merge(http::restart_routes(key.expose(), move |name| {
            restarted.clone().restart(name)
        }));
    } else {
        tracing::info!("module restarts are off");
    }
    let app = http::app(routes);
    // The background work stops on the signal, while requests drain.
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let closing = tokio::spawn(async move {
        // An error means the server is already gone, which stops the work too.
        let _ = stop_rx.await;
        modules.close().await;
    });
    let shutdown = async move {
        signal.await;
        // The task waiting for it cannot be gone before.
        let _ = stop_tx.send(());
    };

    let served = http::run_until(config.port, app, shutdown).await;
    if let Err(error) = closing.await {
        tracing::error!(error = ?error, "failed to stop the background work");
    }
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = ?error, "server stopped with an error");
            ExitCode::FAILURE
        }
    }
}
