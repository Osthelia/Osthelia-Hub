// Osthelia-Hub — tweet-watch/prompt
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! One system prompt and one tool schema for the apps interested in a tweet.

use serde_json::{Map, Value, json};

use crate::config::{AppConfig, VERDICTS};

pub const TOOL_NAME: &str = "classify_tweet";

#[derive(Debug, PartialEq)]
pub struct Prompt {
    pub system: String,
    /// Input schema of the tool, one required object per app.
    pub input_schema: Value,
}

/// `apps` must come in a stable order, the prompt cache depends on it.
pub fn compose(base: &str, apps: &[&AppConfig]) -> Option<Prompt> {
    if apps.is_empty() {
        return None;
    }
    let mut system = base.to_owned();
    let mut properties = Map::new();
    let mut required = Vec::with_capacity(apps.len());
    for app in apps {
        system.push_str(&format!("\n\n## Section `{}`\n\n{}", app.id, app.prompt));
        let topics: Vec<&str> = app.topics.all().collect();
        properties.insert(
            app.id.clone(),
            json!({
                "type": "object",
                "properties": {
                    "verdict": { "type": "string", "enum": VERDICTS },
                    "topic": { "type": "string", "enum": topics },
                    "players": { "type": "array", "items": { "type": "string" } },
                    "reason": { "type": "string" },
                },
                "required": ["verdict", "topic", "players", "reason"],
            }),
        );
        required.push(app.id.as_str());
    }
    Some(Prompt {
        system,
        input_schema: json!({ "type": "object", "properties": properties, "required": required }),
    })
}
