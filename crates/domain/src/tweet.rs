// Osthelia-Hub — domain/tweet
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! A post on X, as any provider returns it.

use std::{
    fmt,
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// Start of the snowflake clock, in milliseconds since the Unix epoch.
const SNOWFLAKE_EPOCH_MS: u64 = 1_288_834_974_657;

/// A snowflake: it orders tweets and carries the time they were posted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TweetId(pub u64);

impl TweetId {
    pub fn posted_at(self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis((self.0 >> 22) + SNOWFLAKE_EPOCH_MS)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidTweetId;

impl FromStr for TweetId {
    type Err = InvalidTweetId;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        // `u64::from_str` alone would accept a leading `+`.
        if !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(InvalidTweetId);
        }
        value.parse().map(Self).map_err(|_| InvalidTweetId)
    }
}

impl fmt::Display for TweetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// An X handle without the `@`. Being validated, it can be put in a search query.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Handle(String);

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidHandle;

impl Handle {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Handle {
    type Err = InvalidHandle;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let valid = (1..=15).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        valid.then(|| Self(value.to_owned())).ok_or(InvalidHandle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Photo,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Media {
    pub kind: MediaKind,
    pub url: String,
    /// Still image of a video.
    pub preview_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tweet {
    pub id: TweetId,
    pub url: String,
    pub text: String,
    pub media: Vec<Media>,
    pub is_retweet: bool,
    pub is_reply: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_date_of_an_id() {
        let id: TweetId = "1541815603606036480".parse().unwrap();
        let millis = id.posted_at().duration_since(UNIX_EPOCH).unwrap();
        // 2022-06-28T16:07:40.105Z
        assert_eq!(millis.as_millis(), 1_656_432_460_105);
    }

    #[test]
    fn refuses_bad_ids_and_handles() {
        for id in ["", "+1", "-1", "1a", "99999999999999999999"] {
            assert!(id.parse::<TweetId>().is_err(), "{id}");
        }
        for handle in ["", "a b", "team OR from:x", "@team", "sixteen_chars_xx"] {
            assert!(handle.parse::<Handle>().is_err(), "{handle}");
        }
        assert_eq!("Team_GC".parse::<Handle>().unwrap().as_str(), "Team_GC");
    }
}
