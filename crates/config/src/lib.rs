// Osthelia-Hub — config/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Environment loading and validation, one struct per binary.

use std::{
    collections::{BTreeMap, HashSet},
    env::{self, VarError},
    fmt,
};

use tracing::Level;

mod alerts;

pub use alerts::{AlertsConfig, MAX_THRESHOLD, Thresholds};

const DEFAULT_PORT: u16 = 3000;
const DEFAULT_WATCH_HOUR: u8 = 6;
const MIN_SECRET_LENGTH: usize = 32;

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("{name} is required")]
    Missing { name: &'static str },
    // The rejected value is never part of the message: later variables hold secrets.
    #[error("{name} is invalid: expected {expected}")]
    Invalid {
        name: &'static str,
        expected: &'static str,
    },
}

/// A value that never shows up in logs or debug output.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A module of `hub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubModule {
    Notifications,
    TweetWatch,
}

impl HubModule {
    pub const ALL: [Self; 2] = [Self::Notifications, Self::TweetWatch];

    /// As written in `MODULES` and in the routes of the module.
    pub fn name(self) -> &'static str {
        match self {
            Self::Notifications => "notifications",
            Self::TweetWatch => "tweet-watch",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub port: u16,
    pub log_level: Level,
    /// Modules this process runs, all of them when `MODULES` is not set.
    pub modules: Vec<HubModule>,
    /// Key of the module restarts. `None` when `ADMIN_KEY` is not set: they are off.
    pub admin_key: Option<Secret>,
    /// `None` when `SENTRY_DSN` is not set: nothing is sent.
    pub sentry: Option<SentryConfig>,
}

/// Everything the notifications need. Read apart from [`HubConfig`], so an invalid value only takes
/// this module down.
#[derive(Debug, Clone)]
pub struct NotificationsConfig {
    pub discord_bot_token: Secret,
    /// API key of each calling service. An empty key never matches.
    pub service_keys: BTreeMap<String, Secret>,
    /// `None` when `ALERTS_FILE` is not set: no activity alert.
    pub alerts: Option<AlertsConfig>,
}

#[derive(Debug, Clone)]
pub struct IngestConfig {
    pub port: u16,
    pub log_level: Level,
    /// `None` when `SENTRY_DSN` is not set: nothing is sent.
    pub sentry: Option<SentryConfig>,
}

/// Where errors are reported (Rustrak, or any server speaking the Sentry protocol).
#[derive(Debug, Clone)]
pub struct SentryConfig {
    pub dsn: Secret,
    pub environment: Option<String>,
}

/// Where a subscriber app is called, and the key signing the calls.
#[derive(Debug, Clone)]
pub struct WatchApp {
    pub url: String,
    pub secret: Secret,
}

/// Everything the tweet watch needs.
#[derive(Debug, Clone)]
pub struct WatchConfig {
    pub apps: BTreeMap<String, WatchApp>,
    pub database_url: Secret,
    pub socialdata_api_key: Secret,
    pub llm: LlmConfig,
    /// No translation without it.
    pub deepl_api_key: Option<Secret>,
    /// Hour of the daily pass, UTC.
    pub hour: u8,
}

impl WatchConfig {
    /// `None` when `WATCH_APPS` is not set: the watch is off.
    pub fn from_env() -> Result<Option<Self>, ConfigError> {
        Self::from_lookup(read_env)
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, ConfigError> {
        let set = |name| lookup(name).filter(|value: &String| !value.is_empty());
        let Some(apps) = set("WATCH_APPS") else {
            return Ok(None);
        };
        let hour = match set("TWEET_WATCH_HOUR") {
            None => DEFAULT_WATCH_HOUR,
            Some(value) => {
                value
                    .parse()
                    .ok()
                    .filter(|hour| *hour < 24)
                    .ok_or(ConfigError::Invalid {
                        name: "TWEET_WATCH_HOUR",
                        expected: "an hour from 0 to 23",
                    })?
            }
        };
        Ok(Some(Self {
            apps: watch_apps(&apps)?,
            database_url: Secret(required(&lookup, "DATABASE_URL")?),
            socialdata_api_key: Secret(required(&lookup, "SOCIALDATA_API_KEY")?),
            llm: LlmConfig::from_lookup(&lookup)?,
            deepl_api_key: set("DEEPL_API_KEY").map(Secret),
            hour,
        }))
    }
}

fn watch_apps(json: &str) -> Result<BTreeMap<String, WatchApp>, ConfigError> {
    #[derive(serde::Deserialize)]
    struct Raw {
        url: String,
        secret: String,
    }
    let invalid = ConfigError::Invalid {
        name: "WATCH_APPS",
        expected: "a JSON object mapping app ids to a url and a secret of 32 characters or more",
    };
    // The parser error is dropped: it can quote parts of the value.
    let apps: BTreeMap<String, Raw> = serde_json::from_str(json).map_err(|_| invalid.clone())?;
    if apps.is_empty()
        || apps
            .values()
            .any(|app| app.url.is_empty() || app.secret.len() < MIN_SECRET_LENGTH)
    {
        return Err(invalid);
    }
    Ok(apps
        .into_iter()
        .map(|(id, raw)| {
            let secret = Secret(raw.secret);
            (
                id,
                WatchApp {
                    url: raw.url,
                    secret,
                },
            )
        })
        .collect())
}

/// The provider of the tweet watch and its credentials.
#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub provider: LlmProvider,
    pub api_key: Secret,
    pub model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmProvider {
    Anthropic,
    OpenAi,
    Infomaniak { product_id: u64 },
}

impl LlmConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(read_env)
    }

    /// Only the key of the chosen provider is required.
    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let set = |name| lookup(name).filter(|value: &String| !value.is_empty());
        let (provider, key_name, default_model) = match set("LLM_PROVIDER").as_deref() {
            None | Some("anthropic") => (
                LlmProvider::Anthropic,
                "ANTHROPIC_API_KEY",
                Some("claude-haiku-5-5"),
            ),
            Some("openai") => (LlmProvider::OpenAi, "OPENAI_API_KEY", Some("gpt-6-luna")),
            Some("infomaniak") => {
                let product_id = required(&lookup, "INFOMANIAK_PRODUCT_ID")?
                    .parse()
                    .map_err(|_| ConfigError::Invalid {
                        name: "INFOMANIAK_PRODUCT_ID",
                        expected: "a number",
                    })?;
                (
                    LlmProvider::Infomaniak { product_id },
                    "INFOMANIAK_API_KEY",
                    None,
                )
            }
            Some(_) => {
                return Err(ConfigError::Invalid {
                    name: "LLM_PROVIDER",
                    expected: "anthropic, openai or infomaniak",
                });
            }
        };
        Ok(Self {
            provider,
            api_key: Secret(required(&lookup, key_name)?),
            model: set("LLM_MODEL")
                .or_else(|| default_model.map(str::to_owned))
                .ok_or(ConfigError::Missing { name: "LLM_MODEL" })?,
        })
    }
}

impl HubConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(read_env)
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        Ok(Self {
            port: port(&lookup)?,
            log_level: log_level(&lookup)?,
            modules: modules(&lookup)?,
            admin_key: admin_key(&lookup)?,
            sentry: sentry(&lookup),
        })
    }
}

impl NotificationsConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(read_env)
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let discord_bot_token = Secret(required(&lookup, "DISCORD_BOT_TOKEN")?);
        let service_keys = service_keys(&required(&lookup, "SERVICE_KEYS")?)?;
        let alerts = lookup("ALERTS_FILE")
            .filter(|path| !path.is_empty())
            .map(|path| AlertsConfig::load(&path, &service_keys))
            .transpose()?;
        Ok(Self {
            discord_bot_token,
            service_keys,
            alerts,
        })
    }
}

impl IngestConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(read_env)
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        Ok(Self {
            port: port(&lookup)?,
            log_level: log_level(&lookup)?,
            sentry: sentry(&lookup),
        })
    }
}

fn read_env(name: &str) -> Option<String> {
    match env::var(name) {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        // Kept as an unparsable value so it is rejected instead of silently replaced by a default.
        Err(VarError::NotUnicode(value)) => Some(value.to_string_lossy().into_owned()),
    }
}

fn port(lookup: &impl Fn(&str) -> Option<String>) -> Result<u16, ConfigError> {
    match lookup("PORT").filter(|value| !value.is_empty()) {
        None => Ok(DEFAULT_PORT),
        Some(value) => value
            .parse()
            .ok()
            .filter(|port| *port != 0)
            .ok_or(ConfigError::Invalid {
                name: "PORT",
                expected: "a number from 1 to 65535",
            }),
    }
}

fn log_level(lookup: &impl Fn(&str) -> Option<String>) -> Result<Level, ConfigError> {
    match lookup("LOG_LEVEL").filter(|value| !value.is_empty()) {
        None => Ok(Level::INFO),
        Some(value) => value.parse().map_err(|_| ConfigError::Invalid {
            name: "LOG_LEVEL",
            expected: "error, warn, info, debug or trace",
        }),
    }
}

fn modules(lookup: &impl Fn(&str) -> Option<String>) -> Result<Vec<HubModule>, ConfigError> {
    let Some(list) = lookup("MODULES").filter(|list| !list.is_empty()) else {
        return Ok(HubModule::ALL.to_vec());
    };
    // A typo would silently leave a module running nowhere.
    let invalid = ConfigError::Invalid {
        name: "MODULES",
        expected: "a comma separated list of notifications and tweet-watch",
    };
    list.split(',')
        .map(|name| {
            HubModule::ALL
                .into_iter()
                .find(|module| module.name() == name.trim())
                .ok_or_else(|| invalid.clone())
        })
        .collect()
}

fn admin_key(lookup: &impl Fn(&str) -> Option<String>) -> Result<Option<Secret>, ConfigError> {
    match lookup("ADMIN_KEY").filter(|key| !key.is_empty()) {
        None => Ok(None),
        Some(key) if key.len() >= MIN_SECRET_LENGTH => Ok(Some(Secret(key))),
        Some(_) => Err(ConfigError::Invalid {
            name: "ADMIN_KEY",
            expected: "32 characters or more",
        }),
    }
}

/// The DSN is checked when the SDK is set up.
fn sentry(lookup: &impl Fn(&str) -> Option<String>) -> Option<SentryConfig> {
    let set = |name| lookup(name).filter(|value| !value.is_empty());
    set("SENTRY_DSN").map(|dsn| SentryConfig {
        dsn: Secret(dsn),
        environment: set("SENTRY_ENVIRONMENT"),
    })
}

fn required(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<String, ConfigError> {
    lookup(name)
        .filter(|value| !value.is_empty())
        .ok_or(ConfigError::Missing { name })
}

fn service_keys(json: &str) -> Result<BTreeMap<String, Secret>, ConfigError> {
    let invalid = |expected| ConfigError::Invalid {
        name: "SERVICE_KEYS",
        expected,
    };
    // The parser error is dropped: it can quote parts of the value.
    let keys: BTreeMap<String, String> = serde_json::from_str(json)
        .map_err(|_| invalid("a JSON object mapping service names to keys"))?;
    let mut seen = HashSet::new();
    if !keys
        .values()
        .filter(|key| !key.is_empty())
        .all(|key| seen.insert(key))
    {
        return Err(invalid("a different key for each service"));
    }
    Ok(keys
        .into_iter()
        .map(|(service, key)| (service, Secret(key)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    const REQUIRED: [(&str, &str); 2] = [
        ("DISCORD_BOT_TOKEN", "token-value"),
        ("SERVICE_KEYS", r#"{"gc-stats":"key-value","osthelia":""}"#),
    ];

    #[test]
    fn notifications_require_their_secrets() {
        let config = NotificationsConfig::from_lookup(vars(&REQUIRED)).unwrap();
        assert_eq!(config.discord_bot_token.expose(), "token-value");
        assert_eq!(config.service_keys["gc-stats"].expose(), "key-value");
        let debug = format!("{config:?}");
        assert!(!debug.contains("token-value") && !debug.contains("key-value"));

        for name in ["DISCORD_BOT_TOKEN", "SERVICE_KEYS"] {
            let result = NotificationsConfig::from_lookup(|key| {
                vars(&REQUIRED)(key).filter(|_| key != name)
            });
            assert_eq!(result.unwrap_err(), ConfigError::Missing { name });
        }
        // The binary itself starts without them.
        assert!(HubConfig::from_lookup(vars(&[])).is_ok());
    }

    #[test]
    fn modules_are_all_run_unless_listed() {
        let read = |pairs| HubConfig::from_lookup(vars(pairs)).map(|config| config.modules);
        assert_eq!(read(&[]).unwrap(), HubModule::ALL);
        assert_eq!(
            read(&[("MODULES", " tweet-watch ")]).unwrap(),
            [HubModule::TweetWatch]
        );
        for list in [
            &[("MODULES", "notification")],
            &[("MODULES", "notifications,")],
        ] {
            assert!(read(list).is_err());
        }
    }

    #[test]
    fn the_admin_key_is_optional_and_long() {
        assert!(
            HubConfig::from_lookup(vars(&[]))
                .unwrap()
                .admin_key
                .is_none()
        );
        assert!(HubConfig::from_lookup(vars(&[("ADMIN_KEY", "short")])).is_err());
        let pairs = &[("ADMIN_KEY", "0123456789012345678901234567890x")];
        let config = HubConfig::from_lookup(vars(pairs)).unwrap();
        assert!(!format!("{config:?}").contains("0123456789"));
    }

    #[test]
    fn llm_defaults_to_anthropic() {
        let config = LlmConfig::from_lookup(vars(&[("ANTHROPIC_API_KEY", "key-value")])).unwrap();
        assert_eq!(config.provider, LlmProvider::Anthropic);
        assert_eq!(config.model, "claude-haiku-5-5");
        assert!(!format!("{config:?}").contains("key-value"));
    }

    #[test]
    fn llm_reads_the_chosen_provider() {
        let config = LlmConfig::from_lookup(vars(&[
            ("LLM_PROVIDER", "openai"),
            ("OPENAI_API_KEY", "openai-key"),
            ("ANTHROPIC_API_KEY", "other"),
        ]))
        .unwrap();
        assert_eq!(config.provider, LlmProvider::OpenAi);
        assert_eq!(config.api_key.expose(), "openai-key");
        assert_eq!(config.model, "gpt-6-luna");

        let config = LlmConfig::from_lookup(vars(&[
            ("LLM_PROVIDER", "infomaniak"),
            ("INFOMANIAK_API_KEY", "key"),
            ("INFOMANIAK_PRODUCT_ID", "42"),
            ("LLM_MODEL", "some/model"),
        ]))
        .unwrap();
        assert_eq!(config.provider, LlmProvider::Infomaniak { product_id: 42 });
        assert_eq!(config.model, "some/model");
    }

    #[test]
    fn llm_rejects_incomplete_settings() {
        for pairs in [
            &[][..],
            &[("LLM_PROVIDER", "other")],
            &[("LLM_PROVIDER", "openai"), ("ANTHROPIC_API_KEY", "key")],
            &[
                ("LLM_PROVIDER", "infomaniak"),
                ("INFOMANIAK_API_KEY", "key"),
            ],
            &[
                ("LLM_PROVIDER", "infomaniak"),
                ("INFOMANIAK_API_KEY", "key"),
                ("INFOMANIAK_PRODUCT_ID", "../1"),
                ("LLM_MODEL", "m"),
            ],
            &[
                ("LLM_PROVIDER", "infomaniak"),
                ("INFOMANIAK_API_KEY", "key"),
                ("INFOMANIAK_PRODUCT_ID", "42"),
            ],
        ] {
            assert!(LlmConfig::from_lookup(vars(pairs)).is_err(), "{pairs:?}");
        }
    }

    #[test]
    fn rejects_bad_service_keys() {
        for json in ["not json", "[]", r#"{"a":1}"#, r#"{"a":"same","b":"same"}"#] {
            assert!(service_keys(json).is_err(), "{json}");
        }
    }

    #[test]
    fn defaults_apply_when_unset_or_empty() {
        for lookup in [vars(&[]), vars(&[("PORT", ""), ("LOG_LEVEL", "")])] {
            let config = IngestConfig::from_lookup(lookup).unwrap();
            assert_eq!(config.port, 3000);
            assert_eq!(config.log_level, Level::INFO);
        }
    }

    #[test]
    fn error_tracking_needs_a_dsn() {
        let config = IngestConfig::from_lookup(vars(&[("SENTRY_ENVIRONMENT", "staging")])).unwrap();
        assert!(config.sentry.is_none());

        let config = IngestConfig::from_lookup(vars(&[
            ("SENTRY_DSN", "https://key-value@rustrak/1"),
            ("SENTRY_ENVIRONMENT", "staging"),
        ]))
        .unwrap();
        assert!(!format!("{config:?}").contains("key-value"));
        let sentry = config.sentry.unwrap();
        assert_eq!(sentry.dsn.expose(), "https://key-value@rustrak/1");
        assert_eq!(sentry.environment.as_deref(), Some("staging"));
    }

    #[test]
    fn reads_values() {
        let config =
            IngestConfig::from_lookup(vars(&[("PORT", "8080"), ("LOG_LEVEL", "debug")])).unwrap();
        assert_eq!(config.port, 8080);
        assert_eq!(config.log_level, Level::DEBUG);
    }

    #[test]
    fn rejects_invalid_values() {
        for pairs in [
            &[("PORT", "0")],
            &[("PORT", "70000")],
            &[("PORT", "abc")],
            &[("LOG_LEVEL", "loud")],
        ] {
            assert!(IngestConfig::from_lookup(vars(pairs)).is_err());
        }
    }

    #[test]
    fn reads_the_watch_only_when_apps_are_set() {
        let watch = |pairs: &'static [(&'static str, &'static str)]| {
            WatchConfig::from_lookup(move |name| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        assert!(watch(&[]).unwrap().is_none());
        const APPS: &str = r#"{"gc_stats":{"url":"http://app/api/hub","secret":"0123456789012345678901234567890x"}}"#;
        let config = watch(&[
            ("WATCH_APPS", APPS),
            ("DATABASE_URL", "postgres://hub"),
            ("SOCIALDATA_API_KEY", "x-key"),
            ("ANTHROPIC_API_KEY", "llm-key"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(config.hour, 6);
        assert!(config.deepl_api_key.is_none());
        assert_eq!(config.apps["gc_stats"].url, "http://app/api/hub");
        assert!(!format!("{config:?}").contains("0123456789"));
        assert_eq!(
            watch(&[("WATCH_APPS", APPS)]).unwrap_err(),
            ConfigError::Missing {
                name: "DATABASE_URL"
            }
        );
        assert!(watch(&[("WATCH_APPS", r#"{"a":{"url":"http://a","secret":"short"}}"#)]).is_err());
    }
}
