// Osthelia-Hub — notifications/tests/contract
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Replays the cases recorded from `DiscordNotificationsWorker`
//! (`scripts/generate-notify-fixtures.mjs`) against the real router and Discord client.

// The lint exemption for tests does not reach helper functions of an integration test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use domain::{Health, Status};
use notifications::ActivityMonitor;
use std::{
    collections::VecDeque,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use discord::HttpDiscord;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

#[derive(Deserialize)]
struct Case {
    name: String,
    method: String,
    path: String,
    auth: Option<String>,
    raw: Option<String>,
    discord: Vec<Answer>,
    status: u16,
    response: Value,
    calls: Vec<Value>,
}

#[derive(Clone, Deserialize)]
struct Answer {
    status: u16,
    body: Value,
    #[serde(rename = "retryAfter")]
    retry_after: Option<String>,
}

#[derive(Default)]
struct Script {
    answers: VecDeque<Answer>,
    calls: Vec<Value>,
}

type Shared = Arc<Mutex<Script>>;

/// Embeds that hold nothing once converted: the worker sends them and Discord refuses them, the
/// Hub refuses them itself (see `docs/modules/discord-notifications.md`).
const REFUSED_BY_THE_HUB: [&str; 2] = ["embed empty fields", "embed author url without name"];

async fn fake_discord(State(script): State<Shared>, request: Request) -> impl IntoResponse {
    let path = request.uri().path().to_owned();
    let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();

    let mut script = script.lock().unwrap();
    script
        .calls
        .push(json!({ "path": path, "payload": payload }));
    let answer = script.answers.pop_front().expect("unexpected Discord call");
    let mut response = (
        StatusCode::from_u16(answer.status).unwrap(),
        Json(answer.body),
    )
        .into_response();
    if let Some(value) = answer.retry_after {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, value.parse().unwrap());
    }
    response
}

#[tokio::test]
async fn matches_the_current_worker() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("fixtures/contract.json")).unwrap();
    assert!(cases.len() > 150);

    let script = Shared::default();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = Router::new()
        .fallback(fake_discord)
        .with_state(script.clone());
    tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });

    let keys = [("gc-stats", "key-gcs"), ("osthelia", "key-osthelia")]
        .map(|(service, key)| (service.to_owned(), key.to_owned()))
        .into_iter()
        .collect();
    let sender = HttpDiscord::with_base_url("token", &base_url).unwrap();
    let app = http::app(notifications::router(
        sender,
        keys,
        ActivityMonitor::default(),
        Health::new(Status::Up),
    ));

    let mut failures = Vec::new();
    for mut case in cases {
        if REFUSED_BY_THE_HUB.contains(&case.name.as_str()) {
            case.status = 422;
            case.response = json!({ "ok": false, "error": "invalid_embed" });
            case.calls = Vec::new();
            case.discord = Vec::new();
        }
        *script.lock().unwrap() = Script {
            answers: case.discord.into_iter().collect(),
            calls: Vec::new(),
        };
        let mut request = Request::builder()
            .method(case.method.as_str())
            .uri(&case.path);
        if let Some(auth) = &case.auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let request = request
            .body(case.raw.map_or_else(Body::empty, Body::from))
            .unwrap();

        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        let calls = std::mem::take(&mut script.lock().unwrap().calls);

        if (status, &body, &calls) != (case.status, &case.response, &case.calls) {
            failures.push(format!(
                "{}: expected {} {} {}, got {status} {body} {}",
                case.name,
                case.status,
                case.response,
                json!(case.calls),
                json!(calls),
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
