// Osthelia-Hub — llm/tests/providers
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The requests sent to each provider and the reading of its answers, against a local server.

// Clippy only exempts `#[test]` functions, not the helpers of a test crate.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Uri},
};
use llm::{HttpLlm, LlmClient, LlmError, ToolAnswer, ToolRequest, Usage};
use serde_json::{Value, json};

type Answer = (u16, String);

struct Seen {
    path: String,
    headers: HeaderMap,
    body: Value,
}

#[derive(Clone, Default)]
struct Server {
    answers: Arc<Mutex<VecDeque<Answer>>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn handle(
    State(server): State<Server>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> axum::http::Response<String> {
    server.seen.lock().unwrap().push(Seen {
        path: uri.path().to_owned(),
        headers,
        body: serde_json::from_slice(&body).unwrap(),
    });
    let (status, body) = server
        .answers
        .lock()
        .unwrap()
        .pop_front()
        .expect("unexpected call");
    axum::http::Response::builder()
        .status(status)
        .body(body)
        .unwrap()
}

async fn serve(llm: HttpLlm, answers: Vec<Answer>) -> (HttpLlm, Server) {
    let server = Server::default();
    server.answers.lock().unwrap().extend(answers);
    let app = Router::new().fallback(handle).with_state(server.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (llm.with_base_url(&url, Duration::from_millis(1)), server)
}

async fn call(llm: &HttpLlm, images: &[&str]) -> Result<ToolAnswer, LlmError> {
    let schema = json!({ "type": "object" });
    llm.call_tool(ToolRequest {
        system: "Sort.",
        user: "A tweet",
        images,
        tool_name: "classify",
        tool_description: "Record it.",
        input_schema: &schema,
        max_tokens: 100,
    })
    .await
}

fn anthropic() -> HttpLlm {
    HttpLlm::anthropic("secret-key", "claude-test").unwrap()
}

fn openai() -> HttpLlm {
    HttpLlm::openai("secret-key", "gpt-test").unwrap()
}

fn anthropic_answer() -> Answer {
    let body = json!({
        "content": [{ "type": "tool_use", "name": "classify", "input": { "a": 1 } }],
        "stop_reason": "tool_use",
        "usage": { "input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 3 },
    });
    (200, body.to_string())
}

fn chat_answer(finish_reason: &str, arguments: &str) -> Answer {
    let body = json!({
        "choices": [{
            "finish_reason": finish_reason,
            "message": {
                "tool_calls": [{ "function": { "name": "classify", "arguments": arguments } }],
            },
        }],
        "usage": { "prompt_tokens": 15, "completion_tokens": 3 },
    });
    (200, body.to_string())
}

fn expected() -> ToolAnswer {
    ToolAnswer {
        input: json!({ "a": 1 }),
        usage: Usage {
            input_tokens: 15,
            output_tokens: 3,
        },
    }
}

#[tokio::test]
async fn talks_to_anthropic() {
    let (llm, server) = serve(anthropic(), vec![anthropic_answer()]).await;
    let answer = call(&llm, &["https://img.test/a.jpg"]).await.unwrap();
    assert_eq!(answer, expected());

    let seen = server.seen.lock().unwrap();
    assert_eq!(seen[0].path, "/v1/messages");
    assert_eq!(seen[0].headers["x-api-key"], "secret-key");
    assert_eq!(seen[0].headers["anthropic-version"], "2026-10-21");
    let body = &seen[0].body;
    assert_eq!(body["model"], "claude-test");
    assert_eq!(body["max_tokens"], 100);
    assert_eq!(body["system"][0]["text"], "Sort.");
    assert_eq!(
        body["tool_choice"],
        json!({ "type": "tool", "name": "classify" })
    );
    assert_eq!(
        body["messages"][0]["content"][0]["source"]["url"],
        "https://img.test/a.jpg"
    );
    assert_eq!(body["messages"][0]["content"][1]["text"], "A tweet");
}

#[tokio::test]
async fn talks_to_openai_and_infomaniak() {
    let infomaniak = HttpLlm::infomaniak("secret-key", 42, "some/model").unwrap();
    for (llm, path) in [
        (openai(), "/v1/chat/completions"),
        (infomaniak, "/2/ai/42/openai/v1/chat/completions"),
    ] {
        let answers = vec![chat_answer("tool_calls", r#"{"a":1}"#); 2];
        let (llm, server) = serve(llm, answers).await;
        assert_eq!(call(&llm, &[]).await.unwrap(), expected());
        call(&llm, &["https://img.test/a.jpg"]).await.unwrap();

        let seen = server.seen.lock().unwrap();
        assert_eq!(seen[0].path, path);
        assert_eq!(seen[0].headers["authorization"], "Bearer secret-key");
        let body = &seen[0].body;
        assert_eq!(body["max_completion_tokens"], 100);
        assert_eq!(body["stream"], false);
        assert_eq!(
            body["messages"][0],
            json!({ "role": "system", "content": "Sort." })
        );
        assert_eq!(body["messages"][1]["content"], "A tweet");
        assert_eq!(body["tool_choice"]["function"]["name"], "classify");
        let parts = &seen[1].body["messages"][1]["content"];
        assert_eq!(parts[0]["image_url"]["url"], "https://img.test/a.jpg");
        assert_eq!(parts[1]["text"], "A tweet");
    }
}

#[tokio::test]
async fn retries_transient_failures() {
    let answers = vec![
        (429, String::new()),
        (529, String::new()),
        anthropic_answer(),
    ];
    let (llm, server) = serve(anthropic(), answers).await;
    assert!(call(&llm, &[]).await.is_ok());
    assert_eq!(server.seen.lock().unwrap().len(), 3);

    let (llm, server) = serve(anthropic(), vec![(503, String::new()); 4]).await;
    let error = call(&llm, &[]).await.unwrap_err();
    assert!(matches!(error, LlmError::Unavailable { status: 503 }));
    assert_eq!(server.seen.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn gives_up_at_once_on_what_cannot_pass() {
    let quota = json!({ "error": { "code": "insufficient_quota" } }).to_string();
    for (status, body, code) in [
        (400, String::new(), "llm_request_rejected"),
        (401, String::new(), "llm_unauthorized"),
        (402, String::new(), "llm_no_credits"),
        (429, quota, "llm_no_credits"),
        (302, String::new(), "llm_request_rejected"),
        (200, "not json".to_owned(), "llm_invalid_response"),
        (200, "x".repeat(2 * 1024 * 1024), "llm_invalid_response"),
    ] {
        let (llm, server) = serve(openai(), vec![(status, body)]).await;
        let error = call(&llm, &[]).await.unwrap_err();
        assert_eq!(error.fault().code, code, "{status}");
        assert_eq!(server.seen.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn refuses_unusable_answers() {
    for (answer, code) in [
        (chat_answer("length", r#"{"a":"#), "llm_truncated"),
        (chat_answer("content_filter", "{}"), "llm_refused"),
        (chat_answer("tool_calls", "[1]"), "llm_no_tool_call"),
        (chat_answer("tool_calls", "oops"), "llm_no_tool_call"),
        ((200, "{}".to_owned()), "llm_invalid_response"),
    ] {
        let (llm, _) = serve(openai(), vec![answer]).await;
        assert_eq!(call(&llm, &[]).await.unwrap_err().fault().code, code);
    }
    for (body, code) in [
        (
            json!({ "content": [], "stop_reason": "refusal" }),
            "llm_refused",
        ),
        (
            json!({ "content": [], "stop_reason": "max_tokens" }),
            "llm_truncated",
        ),
        (
            json!({ "content": [{ "type": "text", "text": "no" }] }),
            "llm_no_tool_call",
        ),
    ] {
        let (llm, _) = serve(anthropic(), vec![(200, body.to_string())]).await;
        assert_eq!(call(&llm, &[]).await.unwrap_err().fault().code, code);
    }
}
