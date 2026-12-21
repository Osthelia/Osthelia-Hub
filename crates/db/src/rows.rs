// Osthelia-Hub — db/rows
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Conversions between the columns and the shared types.

use std::{borrow::Cow, time::UNIX_EPOCH};

use domain::{
    Classification, FaultOrigin, Handle, Media, Outcome, StoreError, StoredFault, Tweet, TweetId,
    Verdict,
};
use sqlx::{Row, postgres::PgRow, types::Json};

use crate::database;

pub(crate) fn to_column(id: TweetId) -> Result<i64, StoreError> {
    i64::try_from(id.0).map_err(|_| StoreError::Corrupted("tweet id"))
}

pub(crate) fn tweet_id(value: i64) -> Result<TweetId, StoreError> {
    u64::try_from(value)
        .map(TweetId)
        .map_err(|_| StoreError::Corrupted("tweet id"))
}

pub(crate) fn handle(value: &str) -> Result<Handle, StoreError> {
    value.parse().map_err(|_| StoreError::Corrupted("handle"))
}

pub(crate) fn posted_at_ms(id: TweetId) -> u64 {
    id.posted_at()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

pub(crate) fn text(row: &PgRow, column: &str) -> Result<String, StoreError> {
    row.try_get(column).map_err(database)
}

pub(crate) fn optional_text(row: &PgRow, column: &str) -> Result<Option<String>, StoreError> {
    row.try_get(column).map_err(database)
}

/// The columns `tweet_id`, `url`, `body` and `media`. Only original tweets are stored.
pub(crate) fn tweet(row: &PgRow) -> Result<Tweet, StoreError> {
    let media: Json<Vec<Media>> = row.try_get("media").map_err(database)?;
    Ok(Tweet {
        id: tweet_id(row.try_get("tweet_id").map_err(database)?)?,
        url: text(row, "url")?,
        text: text(row, "body")?,
        media: media.0,
        is_retweet: false,
        is_reply: false,
    })
}

/// The result columns of `signal_apps`, `None` for those the stage does not use.
#[derive(Default)]
pub(crate) struct OutcomeColumns<'a> {
    pub stage: &'static str,
    pub rule_id: Option<&'a str>,
    pub verdict: Option<&'static str>,
    pub topic: Option<&'a str>,
    pub players: Option<Json<&'a [String]>>,
    pub reason: Option<&'a str>,
    pub model: Option<&'a str>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub fault_origin: Option<&'static str>,
    pub fault_code: Option<&'a str>,
}

pub(crate) fn columns(outcome: &Outcome) -> OutcomeColumns<'_> {
    match outcome {
        Outcome::Excluded { rule_id } => OutcomeColumns {
            stage: "excluded",
            rule_id: Some(rule_id),
            ..OutcomeColumns::default()
        },
        Outcome::Classified {
            classification,
            model,
            input_tokens,
            output_tokens,
        } => OutcomeColumns {
            stage: "classified",
            verdict: Some(match classification.verdict {
                Verdict::Relevant => "relevant",
                Verdict::NotRelevant => "not_relevant",
                Verdict::Unsure => "unsure",
            }),
            topic: Some(&classification.topic),
            players: Some(Json(&classification.players)),
            reason: Some(&classification.reason),
            model: Some(model),
            input_tokens: i64::try_from(*input_tokens).ok(),
            output_tokens: i64::try_from(*output_tokens).ok(),
            ..OutcomeColumns::default()
        },
        Outcome::Error { fault } => OutcomeColumns {
            stage: "error",
            fault_origin: Some(match fault.origin {
                FaultOrigin::Hub => "hub",
                FaultOrigin::Provider => "provider",
                FaultOrigin::Account => "account",
            }),
            fault_code: Some(&fault.code),
            ..OutcomeColumns::default()
        },
    }
}

pub(crate) fn outcome(row: &PgRow) -> Result<Outcome, StoreError> {
    let required =
        |column: &str| optional_text(row, column)?.ok_or(StoreError::Corrupted("outcome"));
    let tokens = |column: &str| -> Result<u64, StoreError> {
        let value: Option<i64> = row.try_get(column).map_err(database)?;
        Ok(value
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or_default())
    };
    match text(row, "stage")?.as_str() {
        "excluded" => Ok(Outcome::Excluded {
            rule_id: required("rule_id")?,
        }),
        "classified" => {
            let players: Option<Json<Vec<String>>> = row.try_get("players").map_err(database)?;
            let verdict = match required("verdict")?.as_str() {
                "relevant" => Verdict::Relevant,
                "not_relevant" => Verdict::NotRelevant,
                "unsure" => Verdict::Unsure,
                _ => return Err(StoreError::Corrupted("verdict")),
            };
            Ok(Outcome::Classified {
                classification: Classification {
                    verdict,
                    topic: required("topic")?,
                    players: players.map(|players| players.0).unwrap_or_default(),
                    reason: required("reason")?,
                },
                model: required("model")?,
                input_tokens: tokens("input_tokens")?,
                output_tokens: tokens("output_tokens")?,
            })
        }
        "error" => {
            let origin = match required("fault_origin")?.as_str() {
                "hub" => FaultOrigin::Hub,
                "provider" => FaultOrigin::Provider,
                "account" => FaultOrigin::Account,
                _ => return Err(StoreError::Corrupted("fault origin")),
            };
            Ok(Outcome::Error {
                fault: StoredFault {
                    origin,
                    code: Cow::Owned(required("fault_code")?),
                },
            })
        }
        _ => Err(StoreError::Corrupted("stage")),
    }
}
