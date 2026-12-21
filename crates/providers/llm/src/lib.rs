// Osthelia-Hub — llm/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Calling a model behind a trait: one prompt, one tool the model has to call, its arguments back.
//!
//! What is asked and how the answer is read belong to the features.

mod anthropic;
mod chat;
mod client;
mod fake;

use std::future::Future;

use domain::{Fault, FaultOrigin};
use serde_json::Value;

pub use client::{HttpLlm, LlmSetupError};
pub use fake::{FakeCall, FakeLlm};

#[derive(Clone, Copy, Debug)]
pub struct ToolRequest<'a> {
    pub system: &'a str,
    pub user: &'a str,
    /// Public URLs, fetched by the provider.
    pub images: &'a [&'a str],
    pub tool_name: &'a str,
    pub tool_description: &'a str,
    pub input_schema: &'a Value,
    /// Upper bound of the answer.
    pub max_tokens: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Cached tokens included.
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, PartialEq)]
pub struct ToolAnswer {
    /// Arguments of the tool call. Written by the model, not trusted.
    pub input: Value,
    pub usage: Usage,
}

/// The variants say what happened, [`LlmError::fault`] says whose it is.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("the LLM provider refused our credentials with status {status}")]
    Unauthorized { status: u16 },
    #[error("our credit at the LLM provider is exhausted")]
    NoCredits,
    #[error("our rate limit at the LLM provider is still exceeded after the retries")]
    RateLimited,
    #[error("the LLM provider refused our request with status {status}")]
    Rejected { status: u16 },
    #[error("the LLM provider is failing with status {status}")]
    Unavailable { status: u16 },
    #[error("the LLM provider did not answer in time")]
    Timeout(#[source] reqwest::Error),
    /// Our own network can cause it too, it cannot be told apart from here.
    #[error("the LLM provider could not be reached")]
    Unreachable(#[source] reqwest::Error),
    #[error("the LLM provider answered with an unreadable body")]
    InvalidResponse,
    #[error("the model did not call the tool")]
    NoToolCall,
    #[error("the answer of the model was cut at the token limit")]
    Truncated,
    #[error("the model declined to answer")]
    Refused,
}

impl LlmError {
    pub fn fault(&self) -> Fault {
        use FaultOrigin::{Hub, Provider};
        let (origin, code) = match self {
            Self::Unauthorized { .. } => (Hub, "llm_unauthorized"),
            Self::NoCredits => (Hub, "llm_no_credits"),
            Self::RateLimited => (Hub, "llm_rate_limited"),
            Self::Rejected { .. } => (Hub, "llm_request_rejected"),
            Self::Unavailable { .. } => (Provider, "llm_unavailable"),
            Self::Timeout(_) => (Provider, "llm_timeout"),
            Self::Unreachable(_) => (Provider, "llm_unreachable"),
            Self::InvalidResponse => (Provider, "llm_invalid_response"),
            Self::NoToolCall => (Provider, "llm_no_tool_call"),
            Self::Truncated => (Provider, "llm_truncated"),
            Self::Refused => (Provider, "llm_refused"),
        };
        Fault { origin, code }
    }
}

pub trait LlmClient: Send + Sync + 'static {
    /// The model asked, kept with the results for audit.
    fn model(&self) -> &str;

    /// Makes the model call the tool once. Transient failures are retried.
    fn call_tool(
        &self,
        request: ToolRequest<'_>,
    ) -> impl Future<Output = Result<ToolAnswer, LlmError>> + Send;
}
