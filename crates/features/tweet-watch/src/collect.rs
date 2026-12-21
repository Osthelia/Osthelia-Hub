// Osthelia-Hub — tweet-watch/collect
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The new tweets of one account, newest page first, until the last seen tweet (or the first run
//! window) is reached. Ported from `collect.ts` of the current roster watch.

use std::{
    collections::HashSet,
    time::{Duration, SystemTime},
};

use domain::{Handle, Tweet, TweetId};
use x::{TweetSource, XError};

const FIRST_RUN_WINDOW: Duration = Duration::from_secs(7 * 24 * 3600);
pub const MAX_PAGES: usize = 20;

/// Why paging ended before the history ran out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    KnownTweet,
    OutsideWindow,
    /// Older tweets are skipped.
    MaxPages,
}

#[derive(Debug)]
pub struct Collected {
    /// Original tweets only, oldest first.
    pub tweets: Vec<Tweet>,
    pub stop: Option<Stop>,
    /// Retweets and replies included, so they are not paged again.
    pub newest_seen: Option<TweetId>,
}

pub async fn collect<X: TweetSource>(
    source: &X,
    handle: &Handle,
    user_id: &str,
    last_seen: Option<TweetId>,
    now: SystemTime,
) -> Result<Collected, XError> {
    let window_start = now.checked_sub(FIRST_RUN_WINDOW).unwrap_or(now);
    let mut tweets = Vec::new();
    let mut seen = HashSet::new();
    let mut stop = None;
    let mut newest_seen = None;
    let mut cursor: Option<String> = None;

    for page in 0..MAX_PAGES {
        let result = source
            .fetch_page(handle, user_id, cursor.as_deref())
            .await?;
        let empty = result.tweets.is_empty();
        let mut reached = false;
        for (index, tweet) in result.tweets.into_iter().enumerate() {
            let old = match last_seen {
                Some(last) => tweet.id <= last,
                None => tweet.id.posted_at() < window_start,
            };
            if old {
                // A pinned tweet comes first whatever its age, it must not end the walk.
                if page == 0 && index == 0 {
                    continue;
                }
                reached = true;
                stop = Some(if last_seen.is_some() {
                    Stop::KnownTweet
                } else {
                    Stop::OutsideWindow
                });
                break;
            }
            newest_seen = newest_seen.max(Some(tweet.id));
            // Pages can overlap when something is posted while we walk them.
            if !tweet.is_retweet && !tweet.is_reply && seen.insert(tweet.id) {
                tweets.push(tweet);
            }
        }
        match result.next_cursor {
            Some(next) if !reached && !empty => cursor = Some(next),
            _ => break,
        }
        if page == MAX_PAGES - 1 {
            stop = Some(Stop::MaxPages);
        }
    }

    tweets.sort_by_key(|tweet| tweet.id);
    Ok(Collected {
        tweets,
        stop,
        newest_seen,
    })
}
