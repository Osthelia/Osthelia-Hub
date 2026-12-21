// Osthelia-Hub — notifications/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! `POST /notify` and its validation. The contract is the one of `DiscordNotificationsWorker`.

mod activity;
mod auth;
mod blocks;
mod health;
mod timestamp;
mod validate;

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::{any, post},
};
use discord::{DiscordSender, SendError};
use domain::{Content, DirectMessage, Health};
use serde::Serialize;
use serde_json::Value;
use tokio::{sync::Semaphore, time};

pub use activity::ActivityMonitor;
pub use auth::ServiceKeys;

/// Above the largest valid request, even with every character escaped.
const MAX_BODY_BYTES: usize = 1024 * 1024;
const BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Requests above this wait for a slot, which bounds buffered bodies and calls to Discord.
const MAX_IN_FLIGHT: usize = 32;

struct Notifications<S> {
    sender: S,
    keys: ServiceKeys,
    activity: ActivityMonitor,
    health: health::Tracker,
    slots: Semaphore,
}

#[derive(Serialize)]
struct Sent<'a> {
    ok: bool,
    #[serde(rename = "channelId")]
    channel_id: &'a str,
    #[serde(rename = "messageId")]
    message_id: &'a str,
}

#[derive(Serialize)]
struct Failed {
    ok: bool,
    error: &'static str,
}

/// Logs a send whose request was dropped, when the caller gave up: it may have gone through.
struct Unfinished<'a> {
    service: &'a str,
    message: &'a DirectMessage,
    done: bool,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if !self.done {
            tracing::warn!(
                service = self.service,
                kind = kind(&self.message.content),
                recipient = %self.message.recipient,
                "notification outcome unknown"
            );
        }
    }
}

fn kind(content: &Content) -> &'static str {
    match content {
        Content::Text { .. } => "message",
        Content::Embed { .. } => "embed",
        Content::Container(_) => "container",
        Content::Components(_) => "components",
    }
}

/// The sends keep `health` up to date.
pub fn router<S: DiscordSender>(
    sender: S,
    keys: ServiceKeys,
    activity: ActivityMonitor,
    health: Health,
) -> Router {
    let state = Arc::new(Notifications {
        sender,
        keys,
        activity,
        health: health::Tracker::new(health),
        slots: Semaphore::new(MAX_IN_FLIGHT),
    });
    Router::new()
        .route("/notify", post(notify::<S>))
        .with_state(state)
}

/// Stands for [`router`] when the module could not be set up.
pub fn unavailable_router() -> Router {
    let answer = || async { failure(StatusCode::SERVICE_UNAVAILABLE, "module_down") };
    Router::new().route("/notify", any(answer))
}

fn failure(status: StatusCode, error: &'static str) -> Response {
    (status, Json(Failed { ok: false, error })).into_response()
}

async fn notify<S: DiscordSender>(
    State(state): State<Arc<Notifications<S>>>,
    request: Request,
) -> Response {
    let header = request.headers().get(AUTHORIZATION);
    let Some(service) = state.keys.resolve(header.and_then(|v| v.to_str().ok())) else {
        state.activity.unauthorized();
        return failure(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    // The semaphore is never closed.
    let Ok(_slot) = state.slots.acquire().await else {
        return failure(StatusCode::INTERNAL_SERVER_ERROR, "internal_error");
    };

    let body = match read_json(request.into_body()).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let message = match validate::notify_body(&body, service) {
        Ok(message) => message,
        Err(code) => return failure(StatusCode::UNPROCESSABLE_ENTITY, code),
    };

    state.activity.message(service, &message);

    let mut unfinished = Unfinished {
        service,
        message: &message,
        done: false,
    };
    let result = state.sender.send_dm(&message).await;
    unfinished.done = true;
    state.health.record(&result);

    // The content is never logged.
    let kind = kind(&message.content);
    let recipient = message.recipient.as_str();
    match result {
        Ok(delivery) => {
            tracing::info!(
                service,
                kind,
                recipient,
                channel_id = %delivery.channel_id,
                message_id = %delivery.message_id,
                "notification sent"
            );
            Json(Sent {
                ok: true,
                channel_id: &delivery.channel_id,
                message_id: &delivery.message_id,
            })
            .into_response()
        }
        Err(error) => {
            let (status, code) = response_for(&error);
            tracing::warn!(service, kind, recipient, code, error = ?error, "notification not delivered");
            failure(status, code)
        }
    }
}

fn response_for(error: &SendError) -> (StatusCode, &'static str) {
    let refused = StatusCode::UNPROCESSABLE_ENTITY;
    match error {
        SendError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        SendError::DmBlocked => (refused, "dm_blocked"),
        SendError::ChannelCreationFailed { .. } => (refused, "channel_creation_failed"),
        SendError::MessageSendFailed { .. } => (refused, "message_send_failed"),
        SendError::Transport(_) | SendError::InvalidResponse => {
            (StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
        }
    }
}

async fn read_json(body: Body) -> Result<Value, Response> {
    let bytes = match time::timeout(BODY_TIMEOUT, to_bytes(body, MAX_BODY_BYTES)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return Err(failure(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large")),
        Err(_) => return Err(failure(StatusCode::REQUEST_TIMEOUT, "body_timeout")),
    };
    // Same decoding as the Fetch API: lossy UTF-8, leading BOM ignored.
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .map_err(|_| failure(StatusCode::BAD_REQUEST, "invalid_json"))
}
