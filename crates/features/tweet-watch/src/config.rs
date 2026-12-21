// Osthelia-Hub — tweet-watch/config
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The config file of one subscriber app.

use std::collections::HashSet;

use domain::Verdict;
use serde::Deserialize;

use crate::rules::{RawExclude, RawKeywords, RawOtherGames, Rules};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid TOML: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("app id {0:?} must be made of a to z, 0 to 9 and _, 64 characters at most")]
    Id(String),
    #[error("app {0}: empty prompt")]
    EmptyPrompt(String),
    #[error("app {app}: topics need at least one relevant and one not_relevant entry, none twice")]
    Topics { app: String },
    #[error("app {app}, rule {rule}: {reason}")]
    Rule {
        app: String,
        rule: String,
        reason: String,
    },
    #[error("app {0} is configured twice")]
    Duplicate(String),
    #[error("app {0} is for the players of an app which is not configured")]
    PlayersWithoutApp(String),
    #[error("no app is configured")]
    NoApp,
}

pub(crate) const VERDICTS: [&str; 3] = ["relevant", "not_relevant", "unsure"];

/// Topics of an app, grouped by the verdict they stand for.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Topics {
    pub relevant: Vec<String>,
    #[serde(default)]
    pub unsure: Vec<String>,
    pub not_relevant: Vec<String>,
}

impl Topics {
    pub fn all(&self) -> impl Iterator<Item = &str> {
        self.relevant
            .iter()
            .chain(&self.unsure)
            .chain(&self.not_relevant)
            .map(String::as_str)
    }

    /// The verdict kept for an answer, `None` for a topic the app does not have. The topic wins over
    /// the verdict of the model, except that a doubt on a not relevant topic is kept.
    pub fn enforce(&self, verdict: Verdict, topic: &str) -> Option<Verdict> {
        let has = |list: &[String]| list.iter().any(|t| t == topic);
        if has(&self.relevant) {
            Some(Verdict::Relevant)
        } else if has(&self.unsure) {
            Some(Verdict::Unsure)
        } else if has(&self.not_relevant) {
            Some(match verdict {
                Verdict::Relevant => Verdict::Unsure,
                other => other,
            })
        } else {
            None
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawApp {
    id: String,
    llm: RawLlm,
    #[serde(default)]
    other_games: RawOtherGames,
    #[serde(default)]
    never_exclude: RawKeywords,
    #[serde(default)]
    exclude: Vec<RawExclude>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLlm {
    prompt: String,
    topics: Topics,
}

#[derive(Debug)]
pub struct AppConfig {
    pub id: String,
    /// Block of the system prompt for this app.
    pub prompt: String,
    pub topics: Topics,
    pub rules: Rules,
}

impl AppConfig {
    pub fn parse(source: &str) -> Result<Self, ConfigError> {
        let raw: RawApp = toml::from_str(source)?;
        let id = raw.id;
        let valid_char = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if id.is_empty() || id.len() > 64 || !id.chars().all(valid_char) {
            return Err(ConfigError::Id(id));
        }
        let prompt = raw.llm.prompt.trim().to_owned();
        if prompt.is_empty() {
            return Err(ConfigError::EmptyPrompt(id));
        }
        let topics = raw.llm.topics;
        let mut seen = HashSet::new();
        if topics.relevant.is_empty()
            || topics.not_relevant.is_empty()
            || !topics.all().all(|topic| seen.insert(topic))
        {
            return Err(ConfigError::Topics { app: id });
        }
        let rules = Rules::compile(&id, raw.other_games, raw.never_exclude, raw.exclude)?;
        Ok(Self {
            id,
            prompt,
            topics,
            rules,
        })
    }
}
