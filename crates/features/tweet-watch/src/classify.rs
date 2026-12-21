// Osthelia-Hub — tweet-watch/classify
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The one LLM call made for a tweet.

use std::sync::LazyLock;

use domain::{Classification, Media, MediaKind, Tweet};
use llm::{LlmClient, LlmError, ToolRequest, Usage};
use regex::Regex;

use crate::answer::{AnswerError, parse_answer};
use crate::catalog::{Catalog, Plan};
use crate::prompt::TOOL_NAME;

const TOOL_DESCRIPTION: &str = "Record the classification of the tweet.";
/// Images are only sent when the visible text is shorter than this.
const SHORT_TEXT_THRESHOLD: usize = 80;
const MAX_IMAGES: usize = 4;
const MAX_TOKENS_PER_APP: u32 = 1024;

/// Mentions, hashtags and links, which say little on their own.
static NOT_VISIBLE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[@#][A-Za-z0-9_]+|https?://\S+").ok());

#[derive(Debug)]
pub struct Classified<'a> {
    /// One result per interested app.
    pub answers: Vec<(&'a str, Result<Classification, AnswerError>)>,
    pub usage: Usage,
}

/// `Ok(None)` when no app is interested, so no call is made. `account` names the followed account.
pub async fn classify<'a, L: LlmClient>(
    llm: &L,
    catalog: &Catalog,
    plan: &Plan<'a>,
    account: &str,
    tweet: &Tweet,
) -> Result<Option<Classified<'a>>, LlmError> {
    let Some(prompt) = catalog.prompt(plan) else {
        return Ok(None);
    };
    let user = format!("Account: {account}\nTweet:\n{}", tweet.text);
    let images = images(&tweet.text, &tweet.media);
    let apps = u32::try_from(plan.interested.len()).unwrap_or(u32::MAX);
    let request = ToolRequest {
        system: &prompt.system,
        user: &user,
        images: &images,
        tool_name: TOOL_NAME,
        tool_description: TOOL_DESCRIPTION,
        input_schema: &prompt.input_schema,
        max_tokens: MAX_TOKENS_PER_APP.saturating_mul(apps),
    };
    let answer = match llm.call_tool(request).await {
        // An image the provider cannot read gets the request refused, the text alone can still be
        // classified.
        Err(LlmError::Rejected { status: 400 | 422 }) if !images.is_empty() => {
            tracing::warn!("LLM request with images refused, retrying without them");
            llm.call_tool(ToolRequest {
                images: &[],
                ..request
            })
            .await?
        }
        other => other?,
    };
    Ok(Some(Classified {
        answers: parse_answer(&plan.interested, &answer.input),
        usage: answer.usage,
    }))
}

/// The preview of a video stands in for it.
fn images<'a>(text: &str, media: &'a [Media]) -> Vec<&'a str> {
    let visible = match NOT_VISIBLE.as_ref() {
        Some(pattern) => pattern.replace_all(text, ""),
        None => text.into(),
    };
    // UTF-16 units, as the current job counts them.
    if visible.trim().encode_utf16().count() >= SHORT_TEXT_THRESHOLD {
        return Vec::new();
    }
    media
        .iter()
        .filter_map(|item| match item.kind {
            MediaKind::Photo => Some(item.url.as_str()),
            MediaKind::Video => item.preview_url.as_deref(),
        })
        .take(MAX_IMAGES)
        .collect()
}
