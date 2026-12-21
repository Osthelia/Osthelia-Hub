// Osthelia-Hub — tweet-watch/catalog
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Every configured app, and what to do with one tweet.

use domain::app_of;

use crate::config::{AppConfig, ConfigError};
use crate::prompt::{Prompt, compose};
use crate::rules::TweetContent;

const BASE_PROMPT: &str = include_str!("../rules/base.md");
/// One entry per file of `rules/`.
const APPS: [&str; 2] = [
    include_str!("../rules/gc-stats.toml"),
    include_str!("../rules/gc-stats-players.toml"),
];

#[derive(Debug)]
pub struct Catalog {
    base: String,
    /// Sorted by id, so a set of apps always composes the same prompt.
    apps: Vec<AppConfig>,
}

/// The apps subscribed to an account, split for one tweet.
#[derive(Debug, Default)]
pub struct Plan<'a> {
    /// To send to the LLM.
    pub interested: Vec<&'a AppConfig>,
    /// Kept away by their own rules, with the rule id, for audit.
    pub excluded: Vec<(&'a str, &'a str)>,
    /// Subscribed ids without a config, for the caller to report.
    pub unknown: Vec<String>,
}

impl Catalog {
    /// The configs shipped with the binary.
    pub fn embedded() -> Result<Self, ConfigError> {
        let apps = APPS
            .into_iter()
            .map(AppConfig::parse)
            .collect::<Result<_, _>>()?;
        Self::new(BASE_PROMPT, apps)
    }

    pub fn new(base: &str, mut apps: Vec<AppConfig>) -> Result<Self, ConfigError> {
        if apps.is_empty() {
            return Err(ConfigError::NoApp);
        }
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(pair) = apps.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(ConfigError::Duplicate(pair[0].id.clone()));
        }
        // The config of the players of an app is named after the app, see `domain::channel`.
        for config in &apps {
            let app = app_of(&config.id);
            if app != config.id && !apps.iter().any(|other| other.id == app) {
                return Err(ConfigError::PlayersWithoutApp(config.id.clone()));
            }
        }
        Ok(Self {
            base: base.trim().to_owned(),
            apps,
        })
    }

    pub fn plan(&self, subscribed: &[&str], tweet: TweetContent<'_>) -> Plan<'_> {
        let mut plan = Plan::default();
        for app in &self.apps {
            if !subscribed.contains(&app.id.as_str()) {
                continue;
            }
            match app.rules.excluded_by(tweet) {
                Some(rule) => plan.excluded.push((&app.id, rule)),
                None => plan.interested.push(app),
            }
        }
        plan.unknown = subscribed
            .iter()
            .filter(|id| !self.apps.iter().any(|app| app.id == **id))
            .map(|id| (*id).to_owned())
            .collect();
        plan
    }

    pub fn app(&self, id: &str) -> Option<&AppConfig> {
        self.apps.iter().find(|app| app.id == id)
    }

    /// `None` when no app is interested, so no call is made.
    pub fn prompt(&self, plan: &Plan<'_>) -> Option<Prompt> {
        compose(&self.base, &plan.interested)
    }
}
