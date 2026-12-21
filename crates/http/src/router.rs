// Osthelia-Hub — http/router
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Health probes and request logs around the routes of a binary.

use std::time::Instant;

use axum::{
    Json, Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
};
use domain::{Health, Status};
use serde_json::json;

const PROBE_PATHS: [&str; 3] = ["/health", "/api/healthz", "/api/readyz"];
const MODULE_PREFIX: &str = "/health/";

/// Adds the probes, the JSON 404 and request logs to the routes of a binary.
pub fn app(routes: Router) -> Router {
    PROBE_PATHS
        .iter()
        .fold(routes, |router, path| router.route(path, any(probe)))
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(middleware::from_fn(log_request))
}

/// One `/health/<name>` route per module. The probes above stay up whatever the modules answer, so a
/// module that is down does not get the binary restarted or taken out of service.
pub fn health_routes(modules: impl IntoIterator<Item = (&'static str, Health)>) -> Router {
    modules
        .into_iter()
        .fold(Router::new(), |router, (name, health)| {
            let route = any(move || std::future::ready(module_health(health.status())));
            router.route(&format!("{MODULE_PREFIX}{name}"), route)
        })
}

pub(crate) fn module_health(status: Status) -> Response {
    match status {
        Status::Up => Json(json!({ "ok": true, "status": "up" })).into_response(),
        Status::Off => Json(json!({ "ok": true, "status": "off" })).into_response(),
        Status::Down(error) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "ok": false, "status": "down", "error": error })),
        )
            .into_response(),
    }
}

async fn probe() -> Response {
    Json(json!({ "ok": true })).into_response()
}

pub(crate) async fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "ok": false, "error": "not_found" })),
    )
        .into_response()
}

async fn log_request(request: Request, next: Next) -> Response {
    // Probes would drown the logs.
    let path = request.uri().path();
    if PROBE_PATHS.contains(&path) || path.starts_with(MODULE_PREFIX) {
        return next.run(request).await;
    }

    let start = Instant::now();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    tracing::info!(
        method = %method,
        path,
        status = response.status().as_u16(),
        ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
        "request handled"
    );
    response
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::Method,
    };
    use tower::ServiceExt;

    use super::*;

    async fn call(method: Method, path: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let response = app(Router::new()).oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn probes_answer_ok() {
        for path in PROBE_PATHS {
            for method in [Method::GET, Method::POST] {
                let (status, body) = call(method, path).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(body, r#"{"ok":true}"#);
            }
        }
    }

    #[tokio::test]
    async fn each_module_has_its_own_health() {
        let broken = Health::new(Status::Down("invalid_config"));
        let modules = [
            ("broken", broken.clone()),
            ("idle", Health::new(Status::Off)),
        ];
        let app = app(health_routes(modules));
        let get = async |path: &str| {
            let request = Request::builder().uri(path).body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        };

        let (status, body) = get("/health/broken").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body,
            r#"{"error":"invalid_config","ok":false,"status":"down"}"#
        );
        assert_eq!(get("/health/idle").await.1, r#"{"ok":true,"status":"off"}"#);
        // The binary stays ready with a module down.
        assert_eq!(get("/api/readyz").await.0, StatusCode::OK);
        assert_eq!(get("/health/nope").await.0, StatusCode::NOT_FOUND);

        broken.set(Status::Up);
        assert_eq!(
            get("/health/broken").await.1,
            r#"{"ok":true,"status":"up"}"#
        );
    }

    #[tokio::test]
    async fn unknown_path_is_a_json_404() {
        let (status, body) = call(Method::GET, "/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, r#"{"error":"not_found","ok":false}"#);
    }
}
