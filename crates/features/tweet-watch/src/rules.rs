// Osthelia-Hub — tweet-watch/rules
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Prefilter of one app, run before the LLM: another game first, then `never_exclude`, then the first
//! matching exclusion rule. Ported from `rules.ts` of the current roster watch.

use domain::MediaKind;
use regex::Regex;
use serde::Deserialize;

use crate::config::ConfigError;

pub const OTHER_GAME_RULE_ID: &str = "other_game";

#[derive(Clone, Copy, Debug)]
pub struct TweetContent<'a> {
    pub text: &'a str,
    pub media: &'a [MediaKind],
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawOtherGames {
    #[serde(default)]
    any_keywords: Vec<String>,
    #[serde(default)]
    case_sensitive_keywords: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawKeywords {
    #[serde(default)]
    any_keywords: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawExclude {
    id: String,
    #[serde(default)]
    any_keywords: Vec<String>,
    regex: Option<String>,
    requires_media: Option<MediaKind>,
    /// Upper bound of the words of the tweet. Alone, it is the whole condition.
    max_words: Option<usize>,
    /// Stretched words, the `regex` crate has no backreference to express them.
    min_repeated_letters: Option<usize>,
}

#[derive(Debug)]
struct Exclude {
    id: String,
    keywords: Option<Regex>,
    regex: Option<Regex>,
    requires_media: Option<MediaKind>,
    max_words: Option<usize>,
    min_repeated_letters: Option<usize>,
}

#[derive(Debug)]
pub struct Rules {
    other_game: Option<Regex>,
    other_game_exact_case: Option<Regex>,
    never_exclude: Option<Regex>,
    exclude: Vec<Exclude>,
    /// Links, mentions and hashtags, which are not words.
    not_words: Regex,
    letter_or_digit: Regex,
    letters: Regex,
}

/// One regex matching any keyword as a whole word, so "ace" does not match "place".
fn keywords(list: &[String], flags: &str) -> Result<Option<Regex>, regex::Error> {
    let words: Vec<String> = list
        .iter()
        .map(|word| word.trim())
        .filter(|word| !word.is_empty())
        .map(regex::escape)
        .collect();
    if words.is_empty() {
        return Ok(None);
    }
    let edge = r"[^\p{L}\p{N}_]";
    let pattern = format!(r"{flags}(?:\A|{edge})(?:{})(?:{edge}|\z)", words.join("|"));
    Regex::new(&pattern).map(Some)
}

fn matches(regex: &Option<Regex>, text: &str) -> bool {
    regex.as_ref().is_some_and(|regex| regex.is_match(text))
}

impl Rules {
    pub(crate) fn compile(
        app: &str,
        other_games: RawOtherGames,
        never_exclude: RawKeywords,
        exclude: Vec<RawExclude>,
    ) -> Result<Self, ConfigError> {
        let fail = |rule: &str, reason: String| ConfigError::Rule {
            app: app.to_owned(),
            rule: rule.to_owned(),
            reason,
        };
        let list = |rule: &str, words: &[String], flags: &str| {
            keywords(words, flags).map_err(|error| fail(rule, error.to_string()))
        };
        let builtin =
            |pattern: &str| Regex::new(pattern).map_err(|error| fail("builtin", error.to_string()));

        let exclude = exclude
            .into_iter()
            .map(|raw| {
                let keywords = list(&raw.id, &raw.any_keywords, "(?i)")?;
                let regex = raw
                    .regex
                    .map(|pattern| Regex::new(&format!("(?i){pattern}")))
                    .transpose()
                    .map_err(|error| fail(&raw.id, error.to_string()))?;
                // A rule without any condition would exclude nothing or everything by mistake.
                if keywords.is_none()
                    && regex.is_none()
                    && raw.max_words.is_none()
                    && raw.min_repeated_letters.is_none()
                {
                    return Err(fail(&raw.id, "no condition".to_owned()));
                }
                Ok(Exclude {
                    id: raw.id,
                    keywords,
                    regex,
                    requires_media: raw.requires_media,
                    max_words: raw.max_words,
                    min_repeated_letters: raw.min_repeated_letters,
                })
            })
            .collect::<Result<_, _>>()?;

        Ok(Self {
            other_game: list(OTHER_GAME_RULE_ID, &other_games.any_keywords, "(?i)")?,
            other_game_exact_case: list(
                OTHER_GAME_RULE_ID,
                &other_games.case_sensitive_keywords,
                "",
            )?,
            never_exclude: list("never_exclude", &never_exclude.any_keywords, "(?i)")?,
            exclude,
            not_words: builtin(r"https?://\S+|[@#][\p{L}\p{N}_]+")?,
            letter_or_digit: builtin(r"[\p{L}\p{N}]")?,
            letters: builtin(r"\p{L}+")?,
        })
    }

    /// The id of the rule keeping the tweet away from the LLM, `None` when it has to be classified.
    pub fn excluded_by(&self, tweet: TweetContent<'_>) -> Option<&str> {
        let text = tweet.text;
        if matches(&self.other_game, text) || matches(&self.other_game_exact_case, text) {
            return Some(OTHER_GAME_RULE_ID);
        }
        if matches(&self.never_exclude, text) {
            return None;
        }
        self.exclude
            .iter()
            .find(|rule| self.rule_matches(rule, tweet))
            .map(|rule| rule.id.as_str())
    }

    fn rule_matches(&self, rule: &Exclude, tweet: TweetContent<'_>) -> bool {
        if rule
            .requires_media
            .is_some_and(|kind| !tweet.media.contains(&kind))
        {
            return false;
        }
        if let Some(max) = rule.max_words {
            if self.count_words(tweet.text) > max {
                return false;
            }
            if rule.keywords.is_none()
                && rule.regex.is_none()
                && rule.min_repeated_letters.is_none()
            {
                return true;
            }
        }
        matches(&rule.keywords, tweet.text)
            || matches(&rule.regex, tweet.text)
            || rule
                .min_repeated_letters
                .is_some_and(|min| self.has_stretched_letter(tweet.text, min))
    }

    /// Words made of letters or digits, so emojis, links, mentions and hashtags do not count.
    fn count_words(&self, text: &str) -> usize {
        self.not_words
            .replace_all(text, " ")
            .split_whitespace()
            .filter(|token| self.letter_or_digit.is_match(token))
            .count()
    }

    /// Whether one letter comes `min` times in a row, whatever its case.
    fn has_stretched_letter(&self, text: &str, min: usize) -> bool {
        self.letters.find_iter(text).any(|run| {
            let mut previous = None;
            let mut count = 0;
            run.as_str().chars().any(|c| {
                let lower = c.to_lowercase().next();
                count = if lower == previous { count + 1 } else { 1 };
                previous = lower;
                count >= min
            })
        })
    }
}
