// Osthelia-Hub — llm/chat
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The Chat Completions format of OpenAI, which Infomaniak AI Services follows too.

use serde_json::{Value, json};

use crate::{LlmError, ToolAnswer, ToolRequest, Usage};

pub(crate) const OPENAI_URL: &str = "https://api.openai.com";
pub(crate) const OPENAI_PATH: &str = "/v1/chat/completions";
pub(crate) const INFOMANIAK_URL: &str = "https://api.infomaniak.com";

pub(crate) fn infomaniak_path(product_id: u64) -> String {
    format!("/2/ai/{product_id}/openai/v1/chat/completions")
}

pub(crate) fn body(model: &str, request: &ToolRequest<'_>) -> Value {
    // A plain string without images: not every model behind this format takes parts.
    let content = if request.images.is_empty() {
        json!(request.user)
    } else {
        let mut parts: Vec<Value> = request
            .images
            .iter()
            .map(|url| json!({ "type": "image_url", "image_url": { "url": url } }))
            .collect();
        parts.push(json!({ "type": "text", "text": request.user }));
        Value::Array(parts)
    };
    json!({
        "model": model,
        "max_completion_tokens": request.max_tokens,
        // OpenAI only takes tools on this route without reasoning.
        "reasoning_effort": "none",
        "stream": false,
        "messages": [
            { "role": "system", "content": request.system },
            { "role": "user", "content": content },
        ],
        "tools": [{
            "type": "function",
            "function": {
                "name": request.tool_name,
                "description": request.tool_description,
                "parameters": request.input_schema,
            },
        }],
        "tool_choice": { "type": "function", "function": { "name": request.tool_name } },
    })
}

pub(crate) fn answer(body: &Value, tool_name: &str) -> Result<ToolAnswer, LlmError> {
    let choice = body
        .get("choices")
        .and_then(|choices| choices.get(0))
        .ok_or(LlmError::InvalidResponse)?;
    match choice["finish_reason"].as_str() {
        Some("content_filter") => return Err(LlmError::Refused),
        Some("length") => return Err(LlmError::Truncated),
        _ => {}
    }
    if choice["message"]["refusal"].is_string() {
        return Err(LlmError::Refused);
    }
    let arguments = choice["message"]["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|call| call["function"]["name"].as_str() == Some(tool_name))
        .and_then(|call| call["function"]["arguments"].as_str())
        .ok_or(LlmError::NoToolCall)?;
    let input = serde_json::from_str::<Value>(arguments)
        .ok()
        .filter(Value::is_object)
        .ok_or(LlmError::NoToolCall)?;
    let tokens = |name: &str| body["usage"][name].as_u64().unwrap_or(0);
    Ok(ToolAnswer {
        input,
        usage: Usage {
            input_tokens: tokens("prompt_tokens"),
            output_tokens: tokens("completion_tokens"),
        },
    })
}
