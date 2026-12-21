// Osthelia-Hub — llm/anthropic
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The Messages API of Anthropic.

use serde_json::{Value, json};

use crate::{LlmError, ToolAnswer, ToolRequest, Usage};

pub(crate) const API_URL: &str = "https://api.anthropic.com";
pub(crate) const PATH: &str = "/v1/messages";
pub(crate) const VERSION: &str = "2026-10-21";

pub(crate) fn body(model: &str, request: &ToolRequest<'_>) -> Value {
    let mut content: Vec<Value> = request
        .images
        .iter()
        .map(|url| json!({ "type": "image", "source": { "type": "url", "url": url } }))
        .collect();
    content.push(json!({ "type": "text", "text": request.user }));
    json!({
        "model": model,
        "max_tokens": request.max_tokens,
        // Tools and system prompt are the same from one tweet to the next: cached together.
        "system": [{
            "type": "text",
            "text": request.system,
            "cache_control": { "type": "ephemeral" },
        }],
        "tools": [{
            "name": request.tool_name,
            "description": request.tool_description,
            "input_schema": request.input_schema,
        }],
        "tool_choice": { "type": "tool", "name": request.tool_name },
        "messages": [{ "role": "user", "content": content }],
    })
}

pub(crate) fn answer(body: &Value, tool_name: &str) -> Result<ToolAnswer, LlmError> {
    let blocks = body
        .get("content")
        .and_then(Value::as_array)
        .ok_or(LlmError::InvalidResponse)?;
    match body.get("stop_reason").and_then(Value::as_str) {
        Some("refusal") => return Err(LlmError::Refused),
        Some("max_tokens") => return Err(LlmError::Truncated),
        _ => {}
    }
    let input = blocks
        .iter()
        .find(|block| block["type"] == "tool_use" && block["name"].as_str() == Some(tool_name))
        .and_then(|block| block.get("input"))
        .filter(|input| input.is_object())
        .ok_or(LlmError::NoToolCall)?;
    let tokens = |name: &str| body["usage"][name].as_u64().unwrap_or(0);
    Ok(ToolAnswer {
        input: input.clone(),
        usage: Usage {
            input_tokens: tokens("input_tokens")
                .saturating_add(tokens("cache_creation_input_tokens"))
                .saturating_add(tokens("cache_read_input_tokens")),
            output_tokens: tokens("output_tokens"),
        },
    })
}
