// Osthelia-Hub — tweet-watch/tests/apps
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Several apps on the same tweet: separate rules, one prompt, separate answers.

// Clippy only exempts `#[test]` functions, not the helpers of a test crate.
#![allow(clippy::unwrap_used)]

use serde_json::json;
use tweet_watch::{
    AnswerError, AppConfig, Catalog, ConfigError, MediaKind, TweetContent, Verdict, parse_answer,
};

const ROSTER: &str = r#"
id = "roster_app"
[llm]
prompt = "Look for roster changes."
[llm.topics]
relevant = ["join"]
unsure = ["other"]
not_relevant = ["noise"]
[[exclude]]
id = "short"
max_words = 3
"#;

const LFT: &str = r#"
id = "lft_app"
[llm]
prompt = "Look for players looking for a team."
[llm.topics]
relevant = ["lft"]
not_relevant = ["noise"]
"#;

fn catalog() -> Catalog {
    let apps = [ROSTER, LFT].map(|source| AppConfig::parse(source).unwrap());
    Catalog::new("Base.", apps.into()).unwrap()
}

fn tweet(text: &str) -> TweetContent<'_> {
    TweetContent {
        text,
        media: &[] as &[MediaKind],
    }
}

#[test]
fn composes_only_the_apps_still_interested() {
    let catalog = catalog();
    let plan = catalog.plan(&["roster_app", "lft_app"], tweet("LFT duelist"));
    assert_eq!(plan.excluded, [("roster_app", "short")]);

    let prompt = catalog.prompt(&plan).unwrap();
    assert!(prompt.system.starts_with("Base."));
    assert!(prompt.system.contains("looking for a team"));
    assert!(!prompt.system.contains("roster changes"));
    assert_eq!(prompt.input_schema["required"], json!(["lft_app"]));
}

#[test]
fn keeps_the_same_order_whatever_the_subscriptions_order() {
    let catalog = catalog();
    let text = "I am now looking for a team";
    let first = catalog.plan(&["roster_app", "lft_app"], tweet(text));
    let second = catalog.plan(&["lft_app", "roster_app"], tweet(text));
    let prompt = catalog.prompt(&first).unwrap();
    assert_eq!(Some(&prompt), catalog.prompt(&second).as_ref());
    assert_eq!(
        prompt.input_schema["required"],
        json!(["lft_app", "roster_app"])
    );
    assert_eq!(
        prompt.input_schema["properties"]["lft_app"]["properties"]["topic"]["enum"],
        json!(["lft", "noise"])
    );
}

#[test]
fn makes_no_call_without_interested_app() {
    let catalog = catalog();
    let plan = catalog.plan(&["roster_app", "nope"], tweet("gg"));
    assert_eq!(plan.unknown, ["nope"]);
    assert!(catalog.prompt(&plan).is_none());
}

#[test]
fn reads_each_answer_on_its_own() {
    let catalog = catalog();
    let plan = catalog.plan(&["roster_app", "lft_app"], tweet("I am looking for a team"));
    let input = json!({
        "lft_app": { "verdict": "not_relevant", "topic": "lft", "players": ["a", 3], "reason": "r" },
        "roster_app": { "verdict": "relevant", "topic": "lft" },
    });
    let answers = parse_answer(&plan.interested, &input);

    let lft = answers[0].1.as_ref().unwrap();
    assert_eq!((answers[0].0, lft.verdict), ("lft_app", Verdict::Relevant));
    assert_eq!(lft.players, ["a"]);
    // A topic of another app is not accepted.
    assert_eq!(answers[1], ("roster_app", Err(AnswerError::Topic)));
    assert_eq!(
        parse_answer(&plan.interested, &json!({}))[0].1,
        Err(AnswerError::Missing)
    );
}

#[test]
fn enforces_the_verdict_of_the_topic() {
    let catalog = catalog();
    let plan = catalog.plan(&["roster_app"], tweet("We welcome our new player"));
    let verdict = |verdict: &str, topic: &str| {
        let input = json!({ "roster_app": { "verdict": verdict, "topic": topic } });
        parse_answer(&plan.interested, &input)
            .remove(0)
            .1
            .map(|c| c.verdict)
    };
    assert_eq!(verdict("not_relevant", "join"), Ok(Verdict::Relevant));
    assert_eq!(verdict("relevant", "other"), Ok(Verdict::Unsure));
    assert_eq!(verdict("relevant", "noise"), Ok(Verdict::Unsure));
    assert_eq!(verdict("unsure", "noise"), Ok(Verdict::Unsure));
    assert_eq!(verdict("not_relevant", "noise"), Ok(Verdict::NotRelevant));
    assert_eq!(verdict("maybe", "noise"), Err(AnswerError::Verdict));
}

#[test]
fn refuses_broken_configs() {
    let parse = |from: &str, to: &str| AppConfig::parse(&ROSTER.replace(from, to));
    assert!(matches!(
        parse("roster_app", "Roster App"),
        Err(ConfigError::Id(_))
    ));
    assert!(matches!(
        parse("Look for roster changes.", " "),
        Err(ConfigError::EmptyPrompt(_))
    ));
    assert!(matches!(
        parse(r#"["noise"]"#, r#"["join"]"#),
        Err(ConfigError::Topics { .. })
    ));
    assert!(matches!(
        parse("max_words = 3", "regex = \"(\""),
        Err(ConfigError::Rule { .. })
    ));
    assert!(matches!(
        parse("max_words = 3", ""),
        Err(ConfigError::Rule { .. })
    ));
    assert!(matches!(
        parse("max_words", "max_word"),
        Err(ConfigError::Toml(_))
    ));

    let twice = [ROSTER, ROSTER].map(|source| AppConfig::parse(source).unwrap());
    assert!(matches!(
        Catalog::new("", twice.into()),
        Err(ConfigError::Duplicate(_))
    ));
}
