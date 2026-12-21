// Osthelia-Hub — config/alerts
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Thresholds of the unusual activity alerts, read from a file kept out of the repository: whoever
//! reads the code must not learn how far they can go unnoticed.

use std::{collections::BTreeMap, fs};

use serde::Deserialize;

use crate::{ConfigError, Secret};

/// The most events a threshold can count, which bounds the memory of the counters.
pub const MAX_THRESHOLD: u32 = 10_000;
const MAX_WINDOW_SECONDS: u64 = 24 * 3600;

/// Highest values seen in a window without an alert. An unset one is not checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    pub max_messages: Option<u32>,
    pub max_recipients: Option<u32>,
    pub max_recipients_same_content: Option<u32>,
    pub max_messages_per_recipient: Option<u32>,
}

impl Thresholds {
    fn values(self) -> [Option<u32>; 4] {
        [
            self.max_messages,
            self.max_recipients,
            self.max_recipients_same_content,
            self.max_messages_per_recipient,
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertsConfig {
    pub window_seconds: u64,
    /// Requests with a wrong or missing key.
    pub max_unauthorized: Option<u32>,
    #[serde(default)]
    pub default: Thresholds,
    /// Values replacing the default ones for a service.
    #[serde(default)]
    pub services: BTreeMap<String, Thresholds>,
}

impl AlertsConfig {
    pub fn thresholds(&self, service: &str) -> Thresholds {
        let own = self.services.get(service).copied().unwrap_or_default();
        Thresholds {
            max_messages: own.max_messages.or(self.default.max_messages),
            max_recipients: own.max_recipients.or(self.default.max_recipients),
            max_recipients_same_content: own
                .max_recipients_same_content
                .or(self.default.max_recipients_same_content),
            max_messages_per_recipient: own
                .max_messages_per_recipient
                .or(self.default.max_messages_per_recipient),
        }
    }

    pub(crate) fn load(
        path: &str,
        services: &BTreeMap<String, Secret>,
    ) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|_| invalid("the path of a readable file"))?;
        Self::parse(&text, services)
    }

    fn parse(text: &str, services: &BTreeMap<String, Secret>) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text)
            .map_err(|_| invalid("TOML with the keys of alerts.example.toml only"))?;
        if !(1..=MAX_WINDOW_SECONDS).contains(&config.window_seconds) {
            return Err(invalid("window_seconds from 1 to 86400"));
        }
        // A misspelled service would silently keep the default values.
        if config
            .services
            .keys()
            .any(|name| !services.contains_key(name))
        {
            return Err(invalid("services named as in SERVICE_KEYS"));
        }
        let all = config
            .services
            .values()
            .chain([&config.default])
            .flat_map(|thresholds| thresholds.values())
            .chain([config.max_unauthorized])
            .flatten();
        let mut count = 0;
        for value in all {
            count += 1;
            if !(1..=MAX_THRESHOLD).contains(&value) {
                return Err(invalid("thresholds from 1 to 10000"));
            }
        }
        if count == 0 {
            return Err(invalid("at least one threshold"));
        }
        Ok(config)
    }
}

fn invalid(expected: &'static str) -> ConfigError {
    ConfigError::Invalid {
        name: "ALERTS_FILE",
        expected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn services() -> BTreeMap<String, Secret> {
        BTreeMap::from([("gc-stats".to_owned(), Secret("key".to_owned()))])
    }

    #[test]
    fn service_values_replace_the_default_ones() {
        let config = AlertsConfig::parse(
            "window_seconds = 60\n[default]\nmax_messages = 10\nmax_recipients = 5\n\
             [services.gc-stats]\nmax_messages = 100\n",
            &services(),
        )
        .unwrap();
        let own = config.thresholds("gc-stats");
        assert_eq!((own.max_messages, own.max_recipients), (Some(100), Some(5)));
        assert_eq!(config.thresholds("osthelia").max_messages, Some(10));
    }

    #[test]
    fn the_example_file_is_valid() {
        let services = BTreeMap::from([("gc-stats".to_owned(), Secret("key".to_owned()))]);
        let example = include_str!("../../../alerts.example.toml");
        AlertsConfig::parse(example, &services).unwrap();
    }

    #[test]
    fn rejects_files_that_would_check_less_than_written() {
        for text in [
            "",
            "window_seconds = 60",
            "window_seconds = 0\nmax_unauthorized = 1",
            "window_seconds = 60\nmax_unauthorised = 1",
            "window_seconds = 60\nmax_unauthorized = 0",
            "window_seconds = 60\nmax_unauthorized = 10001",
            "window_seconds = 60\n[services.gcstats]\nmax_messages = 1",
        ] {
            assert!(AlertsConfig::parse(text, &services()).is_err(), "{text}");
        }
        assert!(AlertsConfig::load("/nonexistent/alerts.toml", &services()).is_err());
    }
}
