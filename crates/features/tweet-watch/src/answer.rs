// Osthelia-Hub — tweet-watch/answer
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Reading of the tool arguments. The model output is not trusted.

use domain::{Classification, Verdict};
use serde::Deserialize;
use serde_json::Value;

use crate::config::AppConfig;

const MAX_PLAYERS: usize = 20;
const MAX_REASON_CHARS: usize = 500;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    #[error("no answer for this app")]
    Missing,
    #[error("invalid verdict")]
    Verdict,
    #[error("invalid topic")]
    Topic,
}

/// One result per app, so a bad answer for one app does not discard the others.
pub fn parse_answer<'a>(
    apps: &[&'a AppConfig],
    input: &Value,
) -> Vec<(&'a str, Result<Classification, AnswerError>)> {
    apps.iter()
        .map(|app| (app.id.as_str(), parse_one(app, input.get(&app.id))))
        .collect()
}

fn parse_one(app: &AppConfig, answer: Option<&Value>) -> Result<Classification, AnswerError> {
    let answer = answer
        .filter(|answer| answer.is_object())
        .ok_or(AnswerError::Missing)?;
    let verdict = answer
        .get("verdict")
        .and_then(|value| Verdict::deserialize(value).ok())
        .ok_or(AnswerError::Verdict)?;
    let topic = answer
        .get("topic")
        .and_then(Value::as_str)
        .ok_or(AnswerError::Topic)?;
    let verdict = app
        .topics
        .enforce(verdict, topic)
        .ok_or(AnswerError::Topic)?;
    let players = answer
        .get("players")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(MAX_PLAYERS)
        // PostgreSQL jsonb cannot hold a NUL.
        .map(|player| player.replace('\0', ""))
        .collect();
    let reason = answer
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(MAX_REASON_CHARS)
        .collect();
    Ok(Classification {
        verdict,
        topic: topic.to_owned(),
        players,
        reason,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn removes_nul_from_the_players() {
        let app = AppConfig::parse(include_str!("../rules/gc-stats.toml")).unwrap();
        let input = json!({ "gc_stats": {
            "verdict": "relevant", "topic": "roster_join", "players": ["A\0na"], "reason": ""
        } });

        let answers = parse_answer(&[&app], &input);

        assert_eq!(answers[0].1.as_ref().unwrap().players, ["Ana"]);
    }
}
