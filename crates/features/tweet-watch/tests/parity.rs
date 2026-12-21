// Osthelia-Hub — tweet-watch/tests/parity
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The GC Stats rules decide as the current roster watch does, on cases recorded from it by
//! `scripts/generate-rules-fixtures.mjs`.

use serde::Deserialize;
use tweet_watch::{Catalog, MediaKind, TweetContent};

#[derive(Deserialize)]
struct Case {
    text: String,
    media: Vec<MediaKind>,
    rule: Option<String>,
}

#[test]
fn decides_as_the_current_rules() {
    let catalog = Catalog::embedded().unwrap();
    let cases = include_str!("fixtures/rules.json");
    let mut differences = Vec::new();

    for line in cases.lines() {
        let case: Case = serde_json::from_str(line).unwrap();
        let tweet = TweetContent {
            text: &case.text,
            media: &case.media,
        };
        let plan = catalog.plan(&["gc_stats"], tweet);
        let rule = plan.excluded.first().map(|(_, rule)| *rule);
        if rule != case.rule.as_deref() {
            differences.push(format!(
                "{:?}: expected {:?}, got {rule:?}",
                case.text, case.rule
            ));
        }
    }

    assert!(
        differences.is_empty(),
        "{} differences, first ones:\n{}",
        differences.len(),
        differences[..differences.len().min(20)].join("\n")
    );
}
