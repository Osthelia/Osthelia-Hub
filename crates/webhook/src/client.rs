// Osthelia-Hub — webhook/client
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The two signed endpoints of an app, under its base URL.

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use domain::{
    AccountKind, AccountStatus, AppGateway, FollowedAccount, GatewayError, Handle, SignalPayload,
    app_of, kind_of,
};
use reqwest::{Client, Method, Url, header::CONTENT_TYPE, redirect};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::sign::{SIGNATURE_HEADER, TIMESTAMP_HEADER, sign};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Attempts to read the accounts. Deliveries are retried by their queue.
const MAX_ATTEMPTS: u32 = 3;
const RETRY_BASE_DELAY: Duration = Duration::from_secs(2);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_ACCOUNTS: usize = 5000;
const MAX_NAME_CHARS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum WebhookSetupError {
    #[error("the URL of an app must be http or https, without query or fragment")]
    Url,
    #[error("failed to build the HTTP client")]
    Client(#[source] reqwest::Error),
}

#[derive(Clone)]
pub struct AppEndpoint {
    url: Url,
    secret: String,
}

impl AppEndpoint {
    pub fn new(url: &str, secret: &str) -> Result<Self, WebhookSetupError> {
        let url = Url::parse(url.trim_end_matches('/')).map_err(|_| WebhookSetupError::Url)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(WebhookSetupError::Url);
        }
        Ok(Self {
            url,
            secret: secret.to_owned(),
        })
    }
}

#[derive(Clone)]
pub struct HttpApps {
    client: Client,
    apps: BTreeMap<String, AppEndpoint>,
    retry_delay: Duration,
}

#[derive(Deserialize)]
struct AccountsBody {
    /// Read one by one, so a bad one does not discard the others.
    accounts: Vec<Value>,
}

#[derive(Deserialize)]
struct RawAccount {
    handle: String,
    name: String,
    /// Absent for an app that only follows teams.
    #[serde(default)]
    kind: AccountKind,
}

impl HttpApps {
    pub fn new(apps: BTreeMap<String, AppEndpoint>) -> Result<Self, WebhookSetupError> {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            // A redirect could take the signed body elsewhere.
            .redirect(redirect::Policy::none())
            .build()
            .map_err(WebhookSetupError::Client)?;
        Ok(Self {
            client,
            apps,
            retry_delay: RETRY_BASE_DELAY,
        })
    }

    async fn call(
        &self,
        app: &str,
        method: Method,
        route: &str,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, GatewayError> {
        // `app` can be the channel of the players of an app, which shares its endpoints.
        let endpoint = self.apps.get(app_of(app)).ok_or(GatewayError::UnknownApp)?;
        let url = format!("{}/{route}", endpoint.url.as_str().trim_end_matches('/'));
        let url = Url::parse(&url).map_err(|_| GatewayError::UnknownApp)?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let signature = sign(
            endpoint.secret.as_bytes(),
            timestamp,
            method.as_str(),
            url.path(),
            &body,
        )
        .ok_or(GatewayError::UnknownApp)?;
        let mut request = self
            .client
            .request(method, url)
            .header(TIMESTAMP_HEADER, timestamp)
            .header(SIGNATURE_HEADER, signature);
        if !body.is_empty() {
            request = request.header(CONTENT_TYPE, "application/json").body(body);
        }
        let mut response = request.send().await.map_err(|error| transport(&error))?;
        let status = response.status();
        if !status.is_success() {
            return Err(GatewayError::Status(status.as_u16()));
        }
        let mut answer = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| transport(&error))? {
            if answer.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(GatewayError::InvalidResponse);
            }
            answer.extend_from_slice(&chunk);
        }
        Ok(answer)
    }
}

impl AppGateway for HttpApps {
    async fn accounts(&self, app: &str) -> Result<Vec<FollowedAccount>, GatewayError> {
        let mut attempt = 1;
        let body = loop {
            match self.call(app, Method::GET, "x-accounts", Vec::new()).await {
                Ok(body) => break body,
                Err(
                    GatewayError::Timeout
                    | GatewayError::Unreachable
                    | GatewayError::Status(429 | 500..),
                ) if attempt < MAX_ATTEMPTS => {}
                Err(error) => return Err(error),
            }
            tokio::time::sleep(self.retry_delay.saturating_mul(1 << (attempt - 1))).await;
            attempt += 1;
        };
        let body: AccountsBody =
            serde_json::from_slice(&body).map_err(|_| GatewayError::InvalidResponse)?;
        if body.accounts.len() > MAX_ACCOUNTS {
            return Err(GatewayError::InvalidResponse);
        }
        let received = body.accounts.len();
        let accounts: Vec<FollowedAccount> = body
            .accounts
            .into_iter()
            .filter_map(|account| {
                let account = RawAccount::deserialize(account).ok()?;
                Some(FollowedAccount {
                    // Handles ignore case on X.
                    handle: account.handle.to_ascii_lowercase().parse::<Handle>().ok()?,
                    name: account
                        .name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(MAX_NAME_CHARS)
                        .collect(),
                    kind: account.kind,
                })
            })
            .collect();
        if accounts.len() < received {
            tracing::warn!(
                app,
                skipped = received - accounts.len(),
                "invalid accounts skipped"
            );
        }
        // A list with nothing readable is a broken answer, it must not remove every subscription.
        if accounts.is_empty() && received > 0 {
            return Err(GatewayError::InvalidResponse);
        }
        Ok(accounts)
    }

    async fn account_status(
        &self,
        app: &str,
        accounts: &[AccountStatus],
    ) -> Result<(), GatewayError> {
        let body = serde_json::to_vec(&json!({ "accounts": accounts }))
            .map_err(|_| GatewayError::InvalidResponse)?;
        self.call(app, Method::POST, "x-account-status", body)
            .await?;
        Ok(())
    }

    async fn deliver(&self, app: &str, signal: &SignalPayload) -> Result<(), GatewayError> {
        // The app tells a player from a team by the kind of the channel the signal came from.
        let mut body = serde_json::to_value(signal).map_err(|_| GatewayError::InvalidResponse)?;
        if let Some(object) = body.as_object_mut() {
            object.insert("kind".to_owned(), json!(kind_of(app)));
        }
        let body = serde_json::to_vec(&body).map_err(|_| GatewayError::InvalidResponse)?;
        self.call(app, Method::POST, "x-signals", body).await?;
        Ok(())
    }
}

fn transport(error: &reqwest::Error) -> GatewayError {
    if error.is_timeout() {
        GatewayError::Timeout
    } else {
        GatewayError::Unreachable
    }
}

#[cfg(test)]
mod tests {
    use axum::{Router, http::HeaderMap, routing::get};

    use super::*;

    #[tokio::test]
    async fn signs_the_request_and_cleans_the_accounts() {
        let router = Router::new().route(
            "/api/hub/x-accounts",
            get(|headers: HeaderMap| async move {
                let timestamp = headers[TIMESTAMP_HEADER].to_str().unwrap().parse().unwrap();
                let expected =
                    sign(b"s3cret", timestamp, "GET", "/api/hub/x-accounts", b"").unwrap();
                assert_eq!(headers[SIGNATURE_HEADER], expected.as_str());
                r#"{"accounts":[{"handle":"Team_GC","name":"Team\n GC"},{"handle":"a b","name":"x"},{"handle":"no_name","name":null},{"handle":"odd","name":"Odd","kind":"coach"},{"handle":"Ana","name":"Ana","kind":"player"}]}"#
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/hub/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let apps = HttpApps::new(BTreeMap::from([(
            "gc_stats".to_owned(),
            AppEndpoint::new(&url, "s3cret").unwrap(),
        )]))
        .unwrap();

        let accounts = apps.accounts("gc_stats").await.unwrap();
        assert_eq!(accounts.len(), 2);
        assert_eq!(accounts[0].handle.as_str(), "team_gc");
        assert_eq!(accounts[0].name, "Team GC");
        // An app that does not say what an account is only follows teams.
        assert_eq!(accounts[0].kind, AccountKind::Team);
        assert_eq!(accounts[1].kind, AccountKind::Player);
        assert!(matches!(
            apps.accounts("other").await,
            Err(GatewayError::UnknownApp)
        ));
    }

    #[tokio::test]
    async fn refuses_a_list_with_nothing_readable() {
        let router = Router::new().route(
            "/x-accounts",
            get(|| async { r#"{"accounts":[{"handle":"team"}]}"# }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let endpoint = AppEndpoint::new(&url, "s3cret").unwrap();
        let apps = HttpApps::new(BTreeMap::from([("gc_stats".to_owned(), endpoint)])).unwrap();

        assert!(matches!(
            apps.accounts("gc_stats").await,
            Err(GatewayError::InvalidResponse)
        ));
    }

    #[test]
    fn refuses_other_schemes() {
        for url in ["ftp://app", "app", "https://app/?a=1"] {
            assert!(AppEndpoint::new(url, "s").is_err(), "{url}");
        }
    }
}
