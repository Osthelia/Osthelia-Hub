// Osthelia-Hub — http/serve
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Listening, graceful shutdown and the signals that trigger it.

use std::{
    future::{self, Future, IntoFuture},
    io,
    net::Ipv4Addr,
    time::Duration,
};

use axum::Router;
use tokio::{net::TcpListener, sync::oneshot, time};

/// Time left to in flight requests once a shutdown signal is received.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(20);

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("failed to listen on port {port}")]
    Bind {
        port: u16,
        #[source]
        source: io::Error,
    },
    #[error("failed to install signal handlers")]
    Signal(#[source] io::Error),
    #[error("server failed")]
    Server(#[source] io::Error),
    #[error("in flight requests did not finish before the shutdown deadline")]
    DrainTimeout,
}

/// Listens on `port` and serves `app` until `SIGTERM` or `SIGINT`.
pub async fn run(port: u16, app: Router) -> Result<(), ServeError> {
    run_until(port, app, shutdown_signal()?).await
}

/// Listens on `port` and serves `app` until `shutdown` resolves, for a binary that also stops
/// other work on the same signal.
pub async fn run_until(
    port: u16,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .map_err(|source| ServeError::Bind { port, source })?;
    tracing::info!(port, "listening");
    serve(listener, app, shutdown, SHUTDOWN_GRACE).await
}

/// Registers the handlers immediately and returns a future resolving on the first signal.
#[cfg(unix)]
pub fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static, ServeError> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut terminate = signal(SignalKind::terminate()).map_err(ServeError::Signal)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(ServeError::Signal)?;
    Ok(async move {
        let name = tokio::select! {
            _ = terminate.recv() => "SIGTERM",
            _ = interrupt.recv() => "SIGINT",
        };
        tracing::info!(signal = name, "shutting down");
    })
}

/// Registers the handlers immediately and returns a future resolving on the first signal.
/// Development only: the Hub is deployed on Linux, Windows has Ctrl+C and Ctrl+Break.
#[cfg(not(unix))]
pub fn shutdown_signal() -> Result<impl Future<Output = ()> + Send + 'static, ServeError> {
    use tokio::signal::windows::{ctrl_break, ctrl_c};

    let mut interrupt = ctrl_c().map_err(ServeError::Signal)?;
    let mut terminate = ctrl_break().map_err(ServeError::Signal)?;
    Ok(async move {
        let name = tokio::select! {
            _ = interrupt.recv() => "CTRL_C",
            _ = terminate.recv() => "CTRL_BREAK",
        };
        tracing::info!(signal = name, "shutting down");
    })
}

/// Stops accepting once `shutdown` resolves, then waits at most `grace` for in flight requests.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
    grace: Duration,
) -> Result<(), ServeError> {
    let (started_tx, started_rx) = oneshot::channel();
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.await;
            // The receiver only disappears when the server is already gone.
            let _ = started_tx.send(());
        })
        .into_future();
    let deadline = async move {
        match started_rx.await {
            Ok(()) => time::sleep(grace).await,
            Err(_) => future::pending().await,
        }
    };

    tokio::select! {
        result = server => result.map_err(ServeError::Server),
        () = deadline => Err(ServeError::DrainTimeout),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::routing::get;
    use tokio::{io::AsyncWriteExt, net::TcpStream, sync::Notify};

    use super::*;

    /// Starts a server, sends one request to a slow handler, then asks for shutdown.
    async fn shutdown_during_request(
        handler_time: Duration,
        grace: Duration,
    ) -> Result<(), ServeError> {
        let entered = Arc::new(Notify::new());
        let notify = entered.clone();
        let app = Router::new().route(
            "/slow",
            get(move || async move {
                notify.notify_one();
                time::sleep(handler_time).await;
            }),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let server = tokio::spawn(serve(
            listener,
            app,
            async move { stop_rx.await.unwrap() },
            grace,
        ));

        let mut client = TcpStream::connect(address).await.unwrap();
        client
            .write_all(b"GET /slow HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        entered.notified().await;
        stop_tx.send(()).unwrap();
        server.await.unwrap()
    }

    #[tokio::test]
    async fn waits_for_in_flight_requests() {
        let result =
            shutdown_during_request(Duration::from_millis(100), Duration::from_secs(5)).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn gives_up_after_the_grace_period() {
        let result =
            shutdown_during_request(Duration::from_secs(30), Duration::from_millis(100)).await;
        assert!(matches!(result, Err(ServeError::DrainTimeout)));
    }
}
