// Osthelia-Hub — tweet-watch/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Fetch, prefilter, classify, translate, store and deliver (phase 3).
//!
//! One pass is [`Watch::run`], deliveries are sent apart by the `webhook` crate. See section 6 of
//! `PROJECT.md`.

mod answer;
mod catalog;
mod classify;
mod collect;
mod config;
mod prompt;
mod rules;
mod schedule;
mod watch;

pub use answer::{AnswerError, parse_answer};
pub use catalog::{Catalog, Plan};
pub use classify::{Classified, classify};
pub use collect::{Collected, MAX_PAGES, Stop, collect};
pub use config::{AppConfig, ConfigError, Topics};
pub use domain::{Classification, MediaKind, Verdict};
pub use prompt::{Prompt, TOOL_NAME, compose};
pub use rules::{OTHER_GAME_RULE_ID, Rules, TweetContent};
pub use schedule::{WAVES, is_due};
pub use watch::{PassStats, Watch};
