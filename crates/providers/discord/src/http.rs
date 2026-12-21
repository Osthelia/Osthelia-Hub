// Osthelia-Hub — discord/http
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The real Discord sender, over the REST API.

use std::time::Duration;

use domain::{Attachment, DirectMessage};
use reqwest::{
    Client, RequestBuilder, Response, StatusCode,
    header::{AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER},
    multipart::{Form, Part},
    redirect,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Delivery, DiscordSender, SendError, payload};

const API_URL: &str = "https://discord.com/api/v10";
const USER_AGENT: &str = concat!(
    "DiscordBot (https://github.com/Osthelia, ",
    env!("CARGO_PKG_VERSION"),
    ")"
);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ATTEMPTS: u32 = 3;
/// A longer wait is not worth holding the caller's request open.
const MAX_RETRY_WAIT_SECS: f64 = 3.0;
/// Discord echoes the created message, which can be large for containers.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// "Cannot send messages to this user".
const CANNOT_SEND_TO_USER: u64 = 50007;

#[derive(Debug, thiserror::Error)]
pub enum DiscordSetupError {
    #[error("the bot token contains characters not allowed in a header")]
    InvalidToken,
    #[error("failed to build the HTTP client")]
    Client(#[source] reqwest::Error),
}

pub struct HttpDiscord {
    client: Client,
    base_url: String,
}

#[derive(Default, Deserialize)]
struct ErrorBody {
    code: Option<u64>,
    retry_after: Option<f64>,
}

enum Failure {
    DmBlocked,
    RateLimited,
    Status(u16),
    Other(SendError),
}

impl Failure {
    fn into_error(self, refused: impl FnOnce(u16) -> SendError) -> SendError {
        match self {
            Self::DmBlocked => SendError::DmBlocked,
            Self::RateLimited => SendError::RateLimited,
            Self::Status(status) => refused(status),
            Self::Other(error) => error,
        }
    }
}

impl HttpDiscord {
    pub fn new(token: &str) -> Result<Self, DiscordSetupError> {
        Self::with_base_url(token, API_URL)
    }

    /// Targets another API root, for tests against a local server.
    pub fn with_base_url(token: &str, base_url: &str) -> Result<Self, DiscordSetupError> {
        let mut authorization = HeaderValue::from_str(&format!("Bot {token}"))
            .map_err(|_| DiscordSetupError::InvalidToken)?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, authorization)]))
            .user_agent(USER_AGENT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(redirect::Policy::none())
            .build()
            .map_err(DiscordSetupError::Client)?;
        Ok(Self {
            client,
            base_url: base_url.to_owned(),
        })
    }

    /// Posts `body` and returns the `id` of the created object. Only rate limits are retried: any
    /// other failure could come after Discord accepted the message, and a retry would send it twice.
    async fn create(
        &self,
        path: &str,
        body: &Value,
        files: &[&Attachment],
    ) -> Result<String, Failure> {
        let url = format!("{}{path}", self.base_url);
        for attempt in 1..=MAX_ATTEMPTS {
            let response = with_body(self.client.post(&url), body, files)?
                .send()
                .await
                .map_err(transport)?;
            let status = response.status();

            if status.is_success() {
                return created_id(response).await;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                match retry_delay(response).await {
                    Some(delay) if attempt < MAX_ATTEMPTS => tokio::time::sleep(delay).await,
                    _ => return Err(Failure::RateLimited),
                }
                continue;
            }
            if status == StatusCode::FORBIDDEN
                && error_body(response).await.code == Some(CANNOT_SEND_TO_USER)
            {
                return Err(Failure::DmBlocked);
            }
            return Err(Failure::Status(status.as_u16()));
        }
        Err(Failure::RateLimited)
    }
}

impl DiscordSender for HttpDiscord {
    async fn send_dm(&self, message: &DirectMessage) -> Result<Delivery, SendError> {
        let channel_id = self
            .create(
                "/users/@me/channels",
                &json!({ "recipient_id": message.recipient }),
                &[],
            )
            .await
            .map_err(|f| f.into_error(|status| SendError::ChannelCreationFailed { status }))?;
        // Goes into the next URL, so it must be a plain snowflake.
        if !channel_id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(SendError::InvalidResponse);
        }
        let message_id = self
            .create(
                &format!("/channels/{channel_id}/messages"),
                &payload::message(&message.content),
                &payload::files(&message.content),
            )
            .await
            .map_err(|f| f.into_error(|status| SendError::MessageSendFailed { status }))?;
        Ok(Delivery {
            channel_id,
            message_id,
        })
    }
}

/// Plain JSON, or multipart when files go with it. Built again for each attempt.
fn with_body(
    request: RequestBuilder,
    body: &Value,
    files: &[&Attachment],
) -> Result<RequestBuilder, Failure> {
    if files.is_empty() {
        return Ok(request.json(body));
    }
    let payload = Part::text(body.to_string())
        .mime_str("application/json")
        .map_err(transport)?;
    let form = files.iter().enumerate().fold(
        Form::new().part("payload_json", payload),
        |form, (index, file)| {
            let part = Part::bytes(file.data.clone()).file_name(file.name.clone());
            form.part(format!("files[{index}]"), part)
        },
    );
    Ok(request.multipart(form))
}

fn transport(error: reqwest::Error) -> Failure {
    Failure::Other(SendError::Transport(error.without_url()))
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(Failure::Other(SendError::InvalidResponse));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn created_id(response: Response) -> Result<String, Failure> {
    #[derive(Deserialize)]
    struct Created {
        id: String,
    }
    let body = read_bounded(response).await?;
    serde_json::from_slice::<Created>(&body)
        .map(|created| created.id)
        .map_err(|_| Failure::Other(SendError::InvalidResponse))
}

/// An unreadable error body counts as an empty one: the status alone is enough to answer.
async fn error_body(response: Response) -> ErrorBody {
    match read_bounded(response).await {
        Ok(body) => serde_json::from_slice(&body).unwrap_or_default(),
        Err(_) => ErrorBody::default(),
    }
}

/// `None` when Discord asks for a wait that is too long or unreadable.
async fn retry_delay(response: Response) -> Option<Duration> {
    let header = response
        .headers()
        .get(RETRY_AFTER)
        .map(|value| value.to_str().ok().and_then(|v| v.parse::<f64>().ok()));
    let seconds = match error_body(response).await.retry_after {
        Some(seconds) => seconds,
        None => header.unwrap_or(Some(0.0))?,
    };
    (seconds <= MAX_RETRY_WAIT_SECS).then(|| Duration::from_secs_f64(seconds.max(0.0)))
}
