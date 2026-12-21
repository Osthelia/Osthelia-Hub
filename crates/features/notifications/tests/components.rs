// Osthelia-Hub — notifications/tests/components
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! What the Hub sends for the display components, and the limits it checks before sending.

// The lint exemption for tests does not reach helper functions of an integration test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use domain::{Health, Status};
use std::{
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
};
use discord::HttpDiscord;
use notifications::ActivityMonitor;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Content type and body of each message posted to the fake Discord.
type Calls = Arc<Mutex<Vec<(String, String)>>>;

async fn fake_discord(State(calls): State<Calls>, request: Request) -> Json<Value> {
    let is_message = request.uri().path().ends_with("/messages");
    let content_type = request.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
    if is_message {
        let body = String::from_utf8(body.to_vec()).unwrap();
        calls.lock().unwrap().push((content_type, body));
    }
    Json(json!({ "id": "111" }))
}

/// Posts a notification, and returns the answer with what reached Discord.
async fn notify(mut body: Value) -> (StatusCode, Value, Vec<(String, String)>) {
    let calls = Calls::default();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let server = Router::new()
        .fallback(fake_discord)
        .with_state(calls.clone());
    tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });

    let sender = HttpDiscord::with_base_url("token", &base_url).unwrap();
    let keys = [("gc-stats".to_owned(), "key".to_owned())]
        .into_iter()
        .collect();
    let app = http::app(notifications::router(
        sender,
        keys,
        ActivityMonitor::default(),
        Health::new(Status::Up),
    ));

    body["discordId"] = json!("123456789012345678");
    body["service"] = json!("gc-stats");
    let request = Request::post("/notify")
        .header(header::AUTHORIZATION, "Bearer key")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let answer = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let calls = std::mem::take(&mut *calls.lock().unwrap());
    (status, serde_json::from_slice(&answer).unwrap(), calls)
}

async fn refused(body: Value, code: &str) {
    let (status, answer, calls) = notify(body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{code}");
    assert_eq!(answer["error"], code);
    assert!(calls.is_empty());
}

#[tokio::test]
async fn sends_every_display_component() {
    let url = "https://example.com/a.png";
    let text = json!({ "kind": "text", "content": "t" });
    let blocks = json!([
        { "kind": "section", "texts": ["s"],
          "accessory": { "thumbnail": { "url": url, "size": "small" } } },
        { "kind": "images", "items": [{ "url": url, "description": "d", "spoiler": true }] },
        { "kind": "buttons", "buttons": [
            { "url": url, "emoji": "x", "disabled": true },
            { "skuId": "123456789012345678" },
            { "menu": [{ "label": "g", "items": [{ "label": "l", "url": url }] }] },
        ] },
        { "kind": "collapsible", "items": [{ "label": "c", "blocks": [text] }] },
        { "kind": "container", "blocks": [text] },
    ]);

    let (status, _, calls) = notify(json!({ "type": "components", "blocks": blocks })).await;

    assert_eq!(status, StatusCode::OK);
    let sent: Value = serde_json::from_str(&calls[0].1).unwrap();
    assert_eq!(
        sent,
        json!({ "flags": 32768, "components": [
            { "type": 9, "components": [{ "type": 10, "content": "s" }],
              "accessory": { "type": 11, "media": { "url": url }, "size": 4 } },
            { "type": 12, "items": [{ "media": { "url": url }, "description": "d", "spoiler": true }] },
            { "type": 1, "components": [
                { "type": 2, "style": 5, "url": url, "emoji": { "name": "x" }, "disabled": true },
                { "type": 2, "style": 6, "sku_id": "123456789012345678" },
                { "type": 25, "groups": [{ "label": "g",
                  "components": [{ "type": 26, "style": 3, "label": "l", "url": url }] }] },
            ] },
            { "type": 24, "items": [{ "label": "c",
              "components": [{ "type": 10, "content": "t" }] }] },
            { "type": 17, "components": [{ "type": 10, "content": "t" }] },
        ] })
    );
}

#[tokio::test]
async fn uploads_files_with_the_message() {
    let container = json!({ "blocks": [{ "kind": "file", "name": "a.txt", "data": "aGVsbG8=" }] });

    let (status, _, calls) = notify(json!({ "type": "container", "container": container })).await;

    assert_eq!(status, StatusCode::OK);
    let (content_type, body) = &calls[0];
    assert!(content_type.starts_with("multipart/form-data"));
    assert!(body.contains(r#"name="files[0]"; filename="a.txt""#));
    assert!(body.contains("hello"));
    assert!(body.contains(r#""attachments":[{"filename":"a.txt","id":0}]"#));
    assert!(body.contains("attachment://a.txt"));
}

#[tokio::test]
async fn checks_the_limits_of_a_whole_message() {
    let container =
        |blocks: Value| json!({ "type": "container", "container": { "blocks": blocks } });
    let text = json!({ "kind": "text", "content": "a".repeat(2001) });
    refused(container(json!([text, text])), "text_too_long").await;

    let link = json!({ "label": "l", "url": "https://example.com" });
    let row = json!({ "kind": "buttons", "buttons": vec![link; 5] });
    refused(container(json!(vec![row; 7])), "too_many_components").await;

    let file = json!({ "kind": "file", "name": "a", "data": "aGVsbG8=" });
    refused(container(json!([file, file])), "duplicate_file_name").await;

    let url = format!("https://example.com/{}", "a".repeat(500));
    let button = json!({ "label": "l", "url": url });
    refused(
        json!({ "type": "message", "message": "m", "button": button }),
        "invalid_button_url",
    )
    .await;

    let embed = json!({ "description": "a".repeat(4000),
        "fields": vec![json!({ "name": "n", "value": "v".repeat(1000) }); 3] });
    refused(json!({ "type": "embed", "embed": embed }), "embed_too_long").await;
}

#[tokio::test]
async fn refuses_what_would_call_an_application_back() {
    for kind in ["select", "modal"] {
        refused(
            json!({ "type": "components", "blocks": [{ "kind": kind }] }),
            "invalid_container_block_kind",
        )
        .await;
    }
}

#[tokio::test]
async fn a_module_that_is_down_refuses_every_request() {
    let app = http::app(notifications::unavailable_router());
    let request = Request::post("/notify").body(Body::empty()).unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 503);
}
