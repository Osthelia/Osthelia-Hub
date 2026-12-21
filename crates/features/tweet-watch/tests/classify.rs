// Osthelia-Hub — tweet-watch/tests/classify
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The LLM call of a tweet, against the fake model.

// Clippy only exempts `#[test]` functions, not the helpers of a test crate.
#![allow(clippy::unwrap_used)]

use domain::{Media, Tweet, TweetId};
use llm::{FakeLlm, LlmError, ToolAnswer, Usage};
use serde_json::json;
use tweet_watch::{Catalog, MediaKind, Plan, TweetContent, Verdict, classify};

fn tweet(text: &str) -> Tweet {
    let media = |kind, url: &str, preview: Option<&str>| Media {
        kind,
        url: url.to_owned(),
        preview_url: preview.map(str::to_owned),
    };
    Tweet {
        id: TweetId(1),
        url: String::new(),
        text: text.to_owned(),
        media: vec![
            media(MediaKind::Photo, "photo", None),
            media(MediaKind::Video, "video", Some("preview")),
        ],
        is_retweet: false,
        is_reply: false,
    }
}

fn plan<'a>(catalog: &'a Catalog, tweet: &Tweet) -> Plan<'a> {
    let content = TweetContent {
        text: &tweet.text,
        media: &[MediaKind::Photo, MediaKind::Video],
    };
    catalog.plan(&["gc_stats"], content)
}

fn answer() -> ToolAnswer {
    ToolAnswer {
        input: json!({ "gc_stats": {
            "verdict": "relevant", "topic": "roster_join", "players": ["kay"], "reason": "Joins.",
        } }),
        usage: Usage {
            input_tokens: 10,
            output_tokens: 2,
        },
    }
}

#[tokio::test]
async fn reads_the_answer_of_each_app() {
    let catalog = Catalog::embedded().unwrap();
    let llm = FakeLlm::default();
    llm.push(Ok(answer()));
    let tweet = tweet("Welcome @kay to the team https://t.co/abc");

    let result = classify(&llm, &catalog, &plan(&catalog, &tweet), "Team", &tweet)
        .await
        .unwrap()
        .unwrap();

    let (app, classification) = &result.answers[0];
    assert_eq!(*app, "gc_stats");
    assert_eq!(classification.as_ref().unwrap().verdict, Verdict::Relevant);
    assert_eq!(result.usage.input_tokens, 10);
    let calls = llm.calls();
    assert_eq!(
        calls[0].user,
        format!("Account: Team\nTweet:\n{}", tweet.text)
    );
    assert_eq!(calls[0].images, ["photo", "preview"]);
    assert_eq!(calls[0].tool_name, "classify_tweet");
}

#[tokio::test]
async fn sends_no_image_with_a_long_text() {
    let catalog = Catalog::embedded().unwrap();
    let llm = FakeLlm::default();
    llm.push(Ok(answer()));
    let tweet = tweet(&"Welcome to our new coach. ".repeat(5));

    classify(&llm, &catalog, &plan(&catalog, &tweet), "Team", &tweet)
        .await
        .unwrap();

    assert!(llm.calls()[0].images.is_empty());
}

#[tokio::test]
async fn retries_without_images_once_refused() {
    let catalog = Catalog::embedded().unwrap();
    let llm = FakeLlm::default();
    llm.push(Err(LlmError::Rejected { status: 400 }));
    llm.push(Ok(answer()));
    let tweet = tweet("Welcome kay to the team");

    let result = classify(&llm, &catalog, &plan(&catalog, &tweet), "Team", &tweet).await;

    assert!(result.unwrap().is_some());
    let images: Vec<usize> = llm.calls().iter().map(|call| call.images.len()).collect();
    assert_eq!(images, [2, 0]);
}

#[tokio::test]
async fn keeps_other_failures_and_skips_useless_calls() {
    let catalog = Catalog::embedded().unwrap();
    let llm = FakeLlm::default();
    llm.push(Err(LlmError::NoCredits));
    let tweet = tweet("Welcome kay to the team");

    let result = classify(&llm, &catalog, &plan(&catalog, &tweet), "Team", &tweet).await;
    assert!(matches!(result, Err(LlmError::NoCredits)));
    assert_eq!(llm.calls().len(), 1);

    let nobody = classify(&llm, &catalog, &Plan::default(), "Team", &tweet).await;
    assert!(nobody.unwrap().is_none());
    assert_eq!(llm.calls().len(), 1);
}
