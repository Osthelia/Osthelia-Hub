// Osthelia-Hub — llm/fake
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! In memory model for tests.

use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde_json::Value;

use crate::{LlmClient, LlmError, ToolAnswer, ToolRequest};

/// What was asked, owned.
#[derive(Clone, Debug, PartialEq)]
pub struct FakeCall {
    pub system: String,
    pub user: String,
    pub images: Vec<String>,
    pub tool_name: String,
    pub input_schema: Value,
    pub max_tokens: u32,
}

#[derive(Debug, Default)]
struct State {
    answers: VecDeque<Result<ToolAnswer, LlmError>>,
    calls: Vec<FakeCall>,
}

/// Serves prepared answers instead of calling a model.
#[derive(Debug, Default)]
pub struct FakeLlm {
    state: Mutex<State>,
}

impl FakeLlm {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues the next answer. Once the queue is empty, the tool is not called.
    pub fn push(&self, answer: Result<ToolAnswer, LlmError>) {
        self.state().answers.push_back(answer);
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.state().calls.clone()
    }
}

impl LlmClient for FakeLlm {
    fn model(&self) -> &str {
        "fake"
    }

    async fn call_tool(&self, request: ToolRequest<'_>) -> Result<ToolAnswer, LlmError> {
        let mut state = self.state();
        state.calls.push(FakeCall {
            system: request.system.to_owned(),
            user: request.user.to_owned(),
            images: request.images.iter().map(|url| (*url).to_owned()).collect(),
            tool_name: request.tool_name.to_owned(),
            input_schema: request.input_schema.clone(),
            max_tokens: request.max_tokens,
        });
        state
            .answers
            .pop_front()
            .unwrap_or(Err(LlmError::NoToolCall))
    }
}
