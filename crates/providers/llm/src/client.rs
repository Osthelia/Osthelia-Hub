// Osthelia-Hub — llm/client
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The real client: one transport and one retry policy for every provider.

use std::time::Duration;

use reqwest::{
    Client, Response, StatusCode,
    header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER},
    redirect,
};
use serde_json::Value;

use crate::{LlmClient, LlmError, ToolAnswer, ToolRequest, anthropic, chat};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Attempts of one call, for rate limits and failures of the provider.
const MAX_ATTEMPTS: u32 = 4;
/// Doubled after each attempt.
const RETRY_BASE_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LlmSetupError {
    #[error("the API key contains characters not allowed in a header")]
    InvalidKey,
    #[error("failed to build the HTTP client")]
    Client(#[source] reqwest::Error),
}

#[derive(Clone, Copy)]
enum Format {
    Anthropic,
    Chat,
}

/// A model reached over HTTP, one constructor per provider.
pub struct HttpLlm {
    client: Client,
    format: Format,
    base_url: String,
    path: String,
    model: String,
    retry_delay: Duration,
}

impl HttpLlm {
    /// The model must accept a forced tool call, which the largest Claude models refuse.
    pub fn anthropic(api_key: &str, model: &str) -> Result<Self, LlmSetupError> {
        let headers = HeaderMap::from_iter([
            (HeaderName::from_static("x-api-key"), secret(api_key)?),
            (
                HeaderName::from_static("anthropic-version"),
                HeaderValue::from_static(anthropic::VERSION),
            ),
        ]);
        Self::build(
            headers,
            Format::Anthropic,
            anthropic::API_URL,
            anthropic::PATH.to_owned(),
            model,
        )
    }

    /// The model must accept function tools on Chat Completions with `reasoning_effort` `none`.
    pub fn openai(api_key: &str, model: &str) -> Result<Self, LlmSetupError> {
        Self::build(
            bearer(api_key)?,
            Format::Chat,
            chat::OPENAI_URL,
            chat::OPENAI_PATH.to_owned(),
            model,
        )
    }

    /// `product_id` is the one of the AI Services product. The model must support function calling.
    pub fn infomaniak(api_key: &str, product_id: u64, model: &str) -> Result<Self, LlmSetupError> {
        Self::build(
            bearer(api_key)?,
            Format::Chat,
            chat::INFOMANIAK_URL,
            chat::infomaniak_path(product_id),
            model,
        )
    }

    /// Targets another API root with another backoff step, for tests against a local server.
    #[must_use]
    pub fn with_base_url(mut self, base_url: &str, retry_delay: Duration) -> Self {
        self.base_url = base_url.to_owned();
        self.retry_delay = retry_delay;
        self
    }

    fn build(
        mut headers: HeaderMap,
        format: Format,
        base_url: &str,
        path: String,
        model: &str,
    ) -> Result<Self, LlmSetupError> {
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let client = Client::builder()
            .default_headers(headers)
            .timeout(REQUEST_TIMEOUT)
            // A redirect could take the key or the tweet elsewhere.
            .redirect(redirect::Policy::none())
            .build()
            .map_err(LlmSetupError::Client)?;
        Ok(Self {
            client,
            format,
            base_url: base_url.to_owned(),
            path,
            model: model.to_owned(),
            retry_delay: RETRY_BASE_DELAY,
        })
    }

    /// One request. A failure comes with the wait asked by the provider, if any.
    async fn attempt(&self, body: &Value) -> Result<Value, (LlmError, Option<Duration>)> {
        let response = self
            .client
            .post(format!("{}{}", self.base_url, self.path))
            .json(body)
            .send()
            .await
            .map_err(|error| (transport(error), None))?;
        let status = response.status();
        let asked_delay = retry_after(&response);
        let body = read_bounded(response).await;
        if !status.is_success() {
            let body = body.unwrap_or_default();
            return Err((status_error(status, &body), asked_delay));
        }
        body.and_then(|body| serde_json::from_slice(&body).map_err(|_| LlmError::InvalidResponse))
            .map_err(|error| (error, None))
    }
}

impl LlmClient for HttpLlm {
    fn model(&self) -> &str {
        &self.model
    }

    async fn call_tool(&self, request: ToolRequest<'_>) -> Result<ToolAnswer, LlmError> {
        let body = match self.format {
            Format::Anthropic => anthropic::body(&self.model, &request),
            Format::Chat => chat::body(&self.model, &request),
        };
        let mut attempt = 1;
        let response = loop {
            let (error, asked_delay) = match self.attempt(&body).await {
                Ok(response) => break response,
                Err(failure) => failure,
            };
            let transient = matches!(
                error,
                LlmError::RateLimited
                    | LlmError::Unavailable { .. }
                    | LlmError::Timeout(_)
                    | LlmError::Unreachable(_)
            );
            if !transient || attempt >= MAX_ATTEMPTS {
                return Err(error);
            }
            let delay = asked_delay
                .unwrap_or_else(|| self.retry_delay.saturating_mul(1 << (attempt - 1)))
                .min(MAX_RETRY_DELAY);
            tracing::warn!(
                code = error.fault().code,
                attempt,
                delay_ms = delay.as_millis(),
                "LLM request failed, retrying"
            );
            tokio::time::sleep(delay).await;
            attempt += 1;
        };
        match self.format {
            Format::Anthropic => anthropic::answer(&response, request.tool_name),
            Format::Chat => chat::answer(&response, request.tool_name),
        }
    }
}

fn secret(value: &str) -> Result<HeaderValue, LlmSetupError> {
    let mut value = HeaderValue::from_str(value).map_err(|_| LlmSetupError::InvalidKey)?;
    value.set_sensitive(true);
    Ok(value)
}

fn bearer(api_key: &str) -> Result<HeaderMap, LlmSetupError> {
    Ok(HeaderMap::from_iter([(
        AUTHORIZATION,
        secret(&format!("Bearer {api_key}"))?,
    )]))
}

/// The wait asked by the provider, in seconds. Anything else falls back to the backoff.
fn retry_after(response: &Response) -> Option<Duration> {
    let seconds: f64 = response
        .headers()
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|delay| !delay.is_zero())
}

fn status_error(status: StatusCode, body: &[u8]) -> LlmError {
    let code = status.as_u16();
    match code {
        401 | 403 => LlmError::Unauthorized { status: code },
        402 => LlmError::NoCredits,
        // OpenAI says an exhausted quota with the status of a rate limit, retrying is useless.
        429 if exhausted_quota(body) => LlmError::NoCredits,
        429 => LlmError::RateLimited,
        408 | 500.. => LlmError::Unavailable { status: code },
        _ => LlmError::Rejected { status: code },
    }
}

fn exhausted_quota(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .is_ok_and(|body| body["error"]["code"] == "insufficient_quota")
}

fn transport(error: reqwest::Error) -> LlmError {
    let error = error.without_url();
    if error.is_timeout() {
        LlmError::Timeout(error)
    } else {
        LlmError::Unreachable(error)
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, LlmError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(LlmError::InvalidResponse);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
