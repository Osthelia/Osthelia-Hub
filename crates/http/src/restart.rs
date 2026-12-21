// Osthelia-Hub — http/restart
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! `POST /modules/<name>/restart`, behind the admin key.

use std::{future::Future, sync::Arc};

use axum::{
    Json, Router,
    extract::Path,
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::post,
};
use domain::Status;
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::router::{module_health, not_found};

/// `restart` gives the state of the module once restarted, `None` for an unknown name. It runs in
/// its own task: a caller giving up does not leave a module half restarted.
pub fn restart_routes<F, R>(key: &str, restart: F) -> Router
where
    F: Fn(String) -> R + Clone + Send + Sync + 'static,
    R: Future<Output = Option<Status>> + Send + 'static,
{
    let key: Arc<str> = key.into();
    let route = post(move |Path(name): Path<String>, headers: HeaderMap| {
        let allowed = authorized(&headers, &key);
        let restart = restart.clone();
        async move {
            if !allowed {
                tracing::warn!("module restart refused");
                return failure(StatusCode::UNAUTHORIZED, "unauthorized");
            }
            match tokio::spawn(restart(name)).await {
                Ok(Some(status)) => module_health(status),
                Ok(None) => not_found().await,
                Err(error) => {
                    tracing::error!(error = ?error, "module restart failed");
                    failure(StatusCode::INTERNAL_SERVER_ERROR, "internal_error")
                }
            }
        }
    });
    Router::new().route("/modules/{name}/restart", route)
}

fn authorized(headers: &HeaderMap, key: &str) -> bool {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|given| bool::from(given.as_bytes().ct_eq(key.as_bytes())))
}

fn failure(status: StatusCode, error: &'static str) -> Response {
    (status, Json(json!({ "ok": false, "error": error }))).into_response()
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, extract::Request};
    use tower::ServiceExt;

    use super::*;

    #[tokio::test]
    async fn restarts_only_with_the_admin_key() {
        let app = restart_routes("admin", |name| async move {
            (name == "known").then_some(Status::Up)
        });
        for (module, header, expected) in [
            ("known", Some("Bearer admin"), StatusCode::OK),
            ("other", Some("Bearer admin"), StatusCode::NOT_FOUND),
            ("known", Some("Bearer admi"), StatusCode::UNAUTHORIZED),
            ("known", Some("admin"), StatusCode::UNAUTHORIZED),
            ("known", None, StatusCode::UNAUTHORIZED),
        ] {
            let mut request = Request::post(format!("/modules/{module}/restart"));
            if let Some(header) = header {
                request = request.header(AUTHORIZATION, header);
            }
            let request = request.body(Body::empty()).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "{module} {header:?}");
        }
    }
}
