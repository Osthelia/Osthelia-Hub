// Osthelia-Hub — telemetry/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Tracing setup: one JSON object per line on stdout, and errors sent to Rustrak when a DSN is set.

mod cron;

use std::borrow::Cow;

use sentry::{
    ClientInitGuard, ClientOptions,
    integrations::tracing::ErrorLayer,
    protocol::{Context, Event, Level as SentryLevel},
    types::Dsn,
};
use tracing::{Level, Subscriber, level_filters::LevelFilter};
use tracing_subscriber::{
    Layer, layer::SubscriberExt, registry::LookupSpan, util::SubscriberInitExt,
};

pub use cron::{CheckIn, DailyMonitor};

/// Where the errors of a binary are reported, through the Sentry protocol.
pub struct ErrorTracking<'a> {
    pub dsn: &'a str,
    /// `production` when not set.
    pub environment: Option<&'a str>,
    pub release: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    // The DSN holds the project key: neither it nor the parser error is kept.
    #[error("SENTRY_DSN is invalid")]
    Dsn,
    #[error("failed to install the tracing subscriber")]
    Subscriber(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// Keep it until the process ends: dropping it sends the errors still queued.
#[must_use]
pub struct Telemetry {
    _sentry: Option<ClientInitGuard>,
}

pub fn init(
    level: Level,
    tracking: Option<ErrorTracking<'_>>,
) -> Result<Telemetry, TelemetryError> {
    // Nothing is sent, and the environment is not read by the SDK, without a DSN.
    let options = tracking.map(client_options).transpose()?;
    let sentry = options.map(|options| {
        // `ring`, as reqwest and sqlx use. rustls deprecates it in favour of aws-lc, for post
        // quantum key exchange.
        #[expect(deprecated, reason = "one crypto library in the binaries")]
        let provider = rustls::crypto::ring::default_provider();
        // Fails only when a provider is already installed, which then serves.
        let _ = provider.install_default();
        sentry::init(options)
    });
    let stdout = tracing_subscriber::fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_filter(LevelFilter::from_level(level));
    tracing_subscriber::registry()
        .with(stdout)
        .with(sentry.is_some().then(error_layer))
        .try_init()
        .map_err(|error| TelemetryError::Subscriber(Box::new(error)))?;
    Ok(Telemetry { _sentry: sentry })
}

fn client_options(tracking: ErrorTracking<'_>) -> Result<ClientOptions, TelemetryError> {
    let dsn: Dsn = tracking.dsn.parse().map_err(|_| TelemetryError::Dsn)?;
    let mut options = ClientOptions::new()
        .release(tracking.release)
        .before_send(prepare);
    options.dsn = Some(dsn);
    options.environment = tracking.environment.map(|name| Cow::Owned(name.to_owned()));
    Ok(options)
}

/// Only `error` events leave the process: a `warn` is the failure of a third party.
fn error_layer<S>() -> impl Layer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    ErrorLayer::new().with_filter(LevelFilter::ERROR)
}

/// Messages are constant, so failures sharing one are told apart by their `code` field. An error
/// with `severity = "critical"` is raised to the highest level, one issue per calling service.
fn prepare(mut event: Event<'static>) -> Option<Event<'static>> {
    let Some(Context::Other(fields)) = event.contexts.get("Rust Tracing Fields") else {
        return Some(event);
    };
    let field = |name| fields.get(name).and_then(|value| value.as_str());
    let critical = field("severity") == Some("critical");
    let mut fingerprint: Vec<Cow<'static, str>> = vec!["{{ default }}".into()];
    fingerprint.extend(field("code").map(|code| code.to_owned().into()));
    if critical {
        fingerprint.extend(field("service").map(|service| service.to_owned().into()));
    }
    event.fingerprint = Cow::Owned(fingerprint);
    if critical {
        event.level = SentryLevel::Fatal;
    }
    Some(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DSN: &str = "https://key@rustrak.example.com/1";

    fn tracking(dsn: &str) -> ErrorTracking<'_> {
        ErrorTracking {
            dsn,
            environment: Some("staging"),
            release: "hub@0.0.0",
        }
    }

    #[test]
    fn sends_errors_only_grouped_by_code() {
        let events = sentry::test::with_captured_events_options(
            || {
                let subscriber = tracing_subscriber::registry().with(error_layer());
                tracing::subscriber::with_default(subscriber, || {
                    tracing::warn!(code = "provider_down", "tweet watch failure");
                    tracing::info!("tweet watch is off");
                    tracing::error!(code = "store_failed", count = 2, "tweet watch failure");
                    tracing::error!("server stopped with an error");
                    tracing::error!(
                        severity = "critical",
                        code = "mass_recipients",
                        service = "gc-stats",
                        "unusual notification activity"
                    );
                });
            },
            client_options(tracking(DSN)).unwrap(),
        );

        assert_eq!(events.len(), 3);
        assert_eq!(events[2].level, SentryLevel::Fatal);
        assert_eq!(
            events[2].fingerprint[..],
            ["{{ default }}", "mass_recipients", "gc-stats"]
        );
        assert_eq!(events[0].level, SentryLevel::Error);
        assert_eq!(events[0].message.as_deref(), Some("tweet watch failure"));
        assert_eq!(events[0].fingerprint[..], ["{{ default }}", "store_failed"]);
        assert_eq!(events[0].environment.as_deref(), Some("staging"));
        assert_eq!(events[0].release.as_deref(), Some("hub@0.0.0"));
        assert_eq!(events[1].fingerprint[..], ["{{ default }}"]);
    }

    #[test]
    fn rejects_an_invalid_dsn_without_quoting_it() {
        let error = client_options(tracking("secret-value")).unwrap_err();
        assert_eq!(error.to_string(), "SENTRY_DSN is invalid");
    }
}
