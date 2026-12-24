// Osthelia-Hub — translation/deepl
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! DeepL. Ported from `translate.ts` and `deepl.ts` of the current roster watch.

use std::time::Duration;

use reqwest::{
    Client, Response, StatusCode, Url,
    header::{AUTHORIZATION, HeaderMap, HeaderValue},
    redirect,
};
use serde::Deserialize;
use serde_json::json;

use crate::{TranslationError, Translator};

const FREE_URL: &str = "https://api-free.deepl.com";
const PRO_URL: &str = "https://api.deepl.com";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ATTEMPTS: u32 = 3;
/// Doubled after each attempt.
const RETRY_BASE_DELAY: Duration = Duration::from_secs(1);
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_TRANSLATION_CHARS: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum TranslationSetupError {
    #[error("the API key contains characters not allowed in a header")]
    InvalidKey,
    #[error("the API URL must use https, or http on this machine only")]
    InsecureUrl,
    #[error("failed to build the HTTP client")]
    Client(#[source] reqwest::Error),
}

pub struct DeepL {
    client: Client,
    base_url: String,
    retry_delay: Duration,
}

#[derive(Deserialize)]
struct Body {
    translations: Vec<Translation>,
}

#[derive(Deserialize)]
struct Translation {
    detected_source_language: Option<String>,
    text: String,
}

impl DeepL {
    pub fn new(api_key: &str) -> Result<Self, TranslationSetupError> {
        // The keys of the free plan end with `:fx` and have their own host.
        let base_url = if api_key.ends_with(":fx") {
            FREE_URL
        } else {
            PRO_URL
        };
        Self::with_base_url(api_key, base_url, RETRY_BASE_DELAY)
    }

    /// Targets another API root with another backoff step, for tests against a local server.
    /// Plain http is refused for any other host, it would expose the key and the text.
    pub fn with_base_url(
        api_key: &str,
        base_url: &str,
        retry_delay: Duration,
    ) -> Result<Self, TranslationSetupError> {
        if !is_protected(base_url) {
            return Err(TranslationSetupError::InsecureUrl);
        }
        let mut authorization = HeaderValue::from_str(&format!("DeepL-Auth-Key {api_key}"))
            .map_err(|_| TranslationSetupError::InvalidKey)?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, authorization)]))
            .timeout(REQUEST_TIMEOUT)
            .redirect(redirect::Policy::none())
            .build()
            .map_err(TranslationSetupError::Client)?;
        Ok(Self {
            client,
            base_url: base_url.to_owned(),
            retry_delay,
        })
    }

    async fn attempt(&self, text: &str) -> Result<Body, TranslationError> {
        let mut response = self
            .client
            .post(format!("{}/v2/translate", self.base_url))
            .json(&json!({ "text": [text], "target_lang": "EN-US" }))
            .send()
            .await
            .map_err(|error| transport(&error))?;
        check(&response)?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| transport(&error))? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(TranslationError::InvalidResponse);
            }
            body.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&body).map_err(|_| TranslationError::InvalidResponse)
    }
}

impl Translator for DeepL {
    async fn to_english(&self, text: &str) -> Result<Option<String>, TranslationError> {
        let source = text.trim();
        if source.is_empty() {
            return Ok(None);
        }
        let mut attempt = 1;
        let body = loop {
            match self.attempt(source).await {
                Ok(body) => break body,
                Err(
                    TranslationError::Unavailable(_)
                    | TranslationError::Timeout
                    | TranslationError::Unreachable,
                ) if attempt < MAX_ATTEMPTS => {}
                Err(error) => return Err(error),
            }
            tokio::time::sleep(self.retry_delay.saturating_mul(1 << (attempt - 1))).await;
            attempt += 1;
        };
        let Some(translation) = body.translations.into_iter().next() else {
            return Err(TranslationError::InvalidResponse);
        };
        let english = translation
            .detected_source_language
            .is_some_and(|language| language.to_ascii_uppercase().starts_with("EN"));
        let text: String = translation
            .text
            .trim()
            .chars()
            .take(MAX_TRANSLATION_CHARS)
            .collect();
        Ok((!english && !text.is_empty()).then_some(text))
    }
}

/// Encrypted, or never leaving this machine.
fn is_protected(base_url: &str) -> bool {
    Url::parse(base_url).is_ok_and(|url| {
        url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
    })
}

fn check(response: &Response) -> Result<(), TranslationError> {
    let status = response.status();
    let code = status.as_u16();
    match code {
        200..=299 => Ok(()),
        401 | 403 => Err(TranslationError::Unauthorized),
        456 => Err(TranslationError::QuotaExceeded),
        _ if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() => {
            Err(TranslationError::Unavailable(code))
        }
        _ => Err(TranslationError::Rejected(code)),
    }
}

fn transport(error: &reqwest::Error) -> TranslationError {
    if error.is_timeout() {
        TranslationError::Timeout
    } else {
        TranslationError::Unreachable
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };

    use axum::{Json, Router, http::StatusCode, routing::post};
    use serde_json::{Value, json};

    use super::*;

    async fn client(router: Router) -> DeepL {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        DeepL::with_base_url("key:fx", &url, Duration::from_millis(1)).unwrap()
    }

    #[test]
    fn refuses_plain_http_to_another_host() {
        for url in [
            "http://api.deepl.com",
            "http://127.0.0.1@api.deepl.com",
            "api.deepl.com",
        ] {
            assert!(
                matches!(
                    DeepL::with_base_url("key", url, Duration::ZERO),
                    Err(TranslationSetupError::InsecureUrl)
                ),
                "{url}"
            );
        }
        assert!(DeepL::with_base_url("key", PRO_URL, Duration::ZERO).is_ok());
    }

    #[tokio::test]
    async fn translates_all_but_english() {
        let router = Router::new().route(
            "/v2/translate",
            post(|Json(body): Json<Value>| async move {
                let language = if body["text"][0] == "hello" {
                    "EN"
                } else {
                    "FR"
                };
                Json(json!({ "translations": [
                    { "detected_source_language": language, "text": " Welcome " }
                ] }))
            }),
        );
        let deepl = client(router).await;
        assert_eq!(
            deepl.to_english("bienvenue").await.unwrap().as_deref(),
            Some("Welcome")
        );
        assert_eq!(deepl.to_english("hello").await.unwrap(), None);
        assert_eq!(deepl.to_english("  ").await.unwrap(), None);
    }

    #[tokio::test]
    async fn retries_outages_but_not_an_exhausted_quota() {
        let calls = Arc::new(AtomicU32::new(0));
        let counted = calls.clone();
        let router = Router::new().route(
            "/v2/translate",
            post(move |Json(body): Json<Value>| {
                let calls = counted.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let status = if body["text"][0] == "quota" { 456 } else { 503 };
                    StatusCode::from_u16(status).unwrap()
                }
            }),
        );
        let deepl = client(router).await;
        assert!(matches!(
            deepl.to_english("quota").await,
            Err(TranslationError::QuotaExceeded)
        ));
        assert_eq!(calls.swap(0, Ordering::SeqCst), 1);
        assert!(matches!(
            deepl.to_english("down").await,
            Err(TranslationError::Unavailable(503))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), MAX_ATTEMPTS);
    }
}
