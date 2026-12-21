// Osthelia-Hub — x/socialdata
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! SocialData (socialdata.tools), an unofficial third party billed per returned tweet.

use std::time::Duration;

use domain::{Handle, Media, MediaKind, Tweet, TweetId};
use reqwest::{
    Client, Response, StatusCode,
    header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER},
    redirect,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{TweetPage, TweetSource, XError};

const API_URL: &str = "https://api.socialdata.tools";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Attempts of one request, for rate limits and failures of the provider.
const MAX_ATTEMPTS: u32 = 4;
/// Doubled after each attempt.
const RETRY_BASE_DELAY: Duration = Duration::from_secs(2);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);
/// A page holds about 20 tweets, each with its author.
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Message of the 500 answered when the provider cannot read X.
const UPSTREAM_FAILURE: &str = "Failed to fetch data from Twitter";

#[derive(Debug, thiserror::Error)]
pub enum XSetupError {
    #[error("the API key contains characters not allowed in a header")]
    InvalidKey,
    #[error("failed to build the HTTP client")]
    Client(#[source] reqwest::Error),
}

pub struct SocialData {
    client: Client,
    base_url: String,
    retry_delay: Duration,
}

#[derive(Deserialize)]
struct User {
    id_str: String,
}

#[derive(Deserialize)]
struct TimelineBody {
    tweets: Vec<Value>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct RawTweet {
    id_str: String,
    full_text: Option<String>,
    text: Option<String>,
    user: Option<Author>,
    in_reply_to_status_id_str: Option<String>,
    retweeted_status: Option<Value>,
    entities: Option<Entities>,
    extended_entities: Option<Entities>,
}

#[derive(Deserialize)]
struct Author {
    screen_name: Option<String>,
}

/// Media are not in the documentation of the provider: this is the format of Twitter, which its
/// other fields follow.
#[derive(Deserialize)]
struct Entities {
    media: Option<Vec<RawMedia>>,
}

#[derive(Deserialize)]
struct RawMedia {
    #[serde(rename = "type")]
    kind: Option<String>,
    media_url_https: Option<String>,
    video_info: Option<VideoInfo>,
}

#[derive(Deserialize)]
struct VideoInfo {
    variants: Option<Vec<Variant>>,
}

#[derive(Deserialize)]
struct Variant {
    url: Option<String>,
    content_type: Option<String>,
    bitrate: Option<u64>,
}

impl SocialData {
    pub fn new(api_key: &str) -> Result<Self, XSetupError> {
        Self::with_base_url(api_key, API_URL, RETRY_BASE_DELAY)
    }

    /// Targets another API root with another backoff step, for tests against a local server.
    pub fn with_base_url(
        api_key: &str,
        base_url: &str,
        retry_delay: Duration,
    ) -> Result<Self, XSetupError> {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {api_key}"))
            .map_err(|_| XSetupError::InvalidKey)?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .default_headers(HeaderMap::from_iter([
                (AUTHORIZATION, authorization),
                (ACCEPT, HeaderValue::from_static("application/json")),
            ]))
            .timeout(REQUEST_TIMEOUT)
            .redirect(redirect::Policy::none())
            .build()
            .map_err(XSetupError::Client)?;
        Ok(Self {
            client,
            base_url: base_url.to_owned(),
            retry_delay,
        })
    }

    /// Retries what can pass on its own: rate limits, server errors and network failures. The
    /// provider only bills successful requests.
    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, XError> {
        let url = format!("{}{path}", self.base_url);
        let mut attempt = 1;
        loop {
            let (error, asked_delay) = match self.attempt(&url, query).await {
                Ok(body) => return Ok(body),
                Err(failure) => failure,
            };
            let transient = matches!(
                error,
                XError::RateLimited
                    | XError::Unavailable { .. }
                    | XError::UpstreamFailed
                    | XError::Timeout(_)
                    | XError::Unreachable(_)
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
                "X request failed, retrying"
            );
            tokio::time::sleep(delay).await;
            attempt += 1;
        }
    }

    /// One request. A failure comes with the wait asked by the provider, if any.
    async fn attempt<T: DeserializeOwned>(
        &self,
        url: &str,
        query: &[(&str, &str)],
    ) -> Result<T, (XError, Option<Duration>)> {
        let response = self
            .client
            .get(url)
            .query(query)
            .send()
            .await
            .map_err(|error| (transport(error), None))?;
        let status = response.status();
        if !status.is_success() {
            let delay = retry_after(&response);
            return Err((failure(response).await, delay));
        }
        let body = read_bounded(response)
            .await
            .map_err(|error| (error, None))?;
        parse(&body).map_err(|error| (error, None))
    }
}

impl TweetSource for SocialData {
    async fn resolve_user_id(&self, handle: &Handle) -> Result<String, XError> {
        // A handle is validated, it cannot change the path.
        let path = format!("/twitter/user/{}", handle.as_str());
        let user: User = self.get(&path, &[]).await.map_err(unknown_account)?;
        Ok(user.id_str)
    }

    async fn fetch_page(
        &self,
        _handle: &Handle,
        user_id: &str,
        cursor: Option<&str>,
    ) -> Result<TweetPage, XError> {
        // The id comes from the provider, but it ends in a path: only digits are let through.
        if user_id.is_empty() || !user_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(XError::InvalidResponse);
        }
        // The timeline has no filter and no page size: retweets and replies come back and are
        // dropped by the caller.
        let path = format!("/twitter/user/{user_id}/tweets");
        let mut query = Vec::new();
        if let Some(cursor) = cursor {
            query.push(("cursor", cursor));
        }
        // Deleted since its id was resolved, or suspended.
        let body: TimelineBody = self.get(&path, &query).await.map_err(unknown_account)?;

        let received = body.tweets.len();
        let tweets: Vec<Tweet> = body.tweets.into_iter().filter_map(tweet).collect();
        if tweets.len() < received {
            tracing::warn!(
                skipped = received - tweets.len(),
                "unreadable tweets skipped"
            );
        }
        Ok(TweetPage {
            tweets,
            next_cursor: body.next_cursor.filter(|cursor| !cursor.is_empty()),
        })
    }
}

/// The provider answers 404 for a user it does not find.
fn unknown_account(error: XError) -> XError {
    match error {
        XError::Rejected { status: 404 } => XError::UnknownAccount,
        other => other,
    }
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, XError> {
    let body: Value = serde_json::from_slice(body).map_err(|_| XError::InvalidResponse)?;
    // A failure can come with a 200, it must not pass for an empty answer.
    if body.get("status").and_then(Value::as_str) == Some("error") {
        return Err(XError::Failed);
    }
    T::deserialize(body).map_err(|_| XError::InvalidResponse)
}

/// `None` for a tweet that cannot be read, so it does not fail the others.
fn tweet(value: Value) -> Option<Tweet> {
    let raw = RawTweet::deserialize(value).ok()?;
    let id: TweetId = raw.id_str.parse().ok()?;
    let author = raw
        .user
        .and_then(|user| user.screen_name)
        .and_then(|name| name.parse::<Handle>().ok());
    let author = author.as_ref().map_or("i", Handle::as_str);
    Some(Tweet {
        id,
        url: format!("https://x.com/{author}/status/{id}"),
        text: unescape(&raw.full_text.or(raw.text).unwrap_or_default()),
        // `extended_entities` lists every media, `entities` only the first one.
        media: raw
            .extended_entities
            .and_then(|entities| entities.media)
            .or_else(|| raw.entities.and_then(|entities| entities.media))
            .unwrap_or_default()
            .into_iter()
            .filter_map(media)
            .collect(),
        is_retweet: raw.retweeted_status.is_some(),
        is_reply: raw.in_reply_to_status_id_str.is_some(),
    })
}

/// The text of a tweet comes HTML escaped in the format of Twitter, for `&`, `<` and `>` only.
/// `&` is decoded last: an escaped `&lt;` is `&amp;lt;`, which holds no `&lt;` to decode.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn media(raw: RawMedia) -> Option<Media> {
    let image = raw.media_url_https?;
    match raw.kind.as_deref()? {
        "photo" => Some(Media {
            kind: MediaKind::Photo,
            url: image,
            preview_url: None,
        }),
        "video" | "animated_gif" => {
            let best = raw
                .video_info
                .and_then(|info| info.variants)
                .unwrap_or_default()
                .into_iter()
                .filter(|v| v.content_type.as_deref() == Some("video/mp4"))
                .filter_map(|v| Some((v.bitrate.unwrap_or(0), v.url?)))
                .max_by_key(|(bitrate, _)| *bitrate);
            Some(Media {
                kind: MediaKind::Video,
                url: best.map_or_else(|| image.clone(), |(_, url)| url),
                preview_url: Some(image),
            })
        }
        _ => None,
    }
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

/// The error of a refused request. Only the body of a 500 says more than the status.
async fn failure(response: Response) -> XError {
    let status = response.status();
    if status == StatusCode::INTERNAL_SERVER_ERROR && is_upstream_failure(response).await {
        return XError::UpstreamFailed;
    }
    status_error(status)
}

/// An unreadable body leaves the status to speak.
async fn is_upstream_failure(response: Response) -> bool {
    let Ok(body) = read_bounded(response).await else {
        return false;
    };
    serde_json::from_slice::<Value>(&body)
        .ok()
        .is_some_and(|body| body.get("message").and_then(Value::as_str) == Some(UPSTREAM_FAILURE))
}

fn status_error(status: StatusCode) -> XError {
    let code = status.as_u16();
    match code {
        401 | 403 => XError::Unauthorized { status: code },
        402 => XError::NoCredits,
        408 => XError::Unavailable { status: code },
        410 => XError::Discontinued,
        429 => XError::RateLimited,
        500.. => XError::Unavailable { status: code },
        // A redirect or another refusal: what we send has to change.
        _ => XError::Rejected { status: code },
    }
}

fn transport(error: reqwest::Error) -> XError {
    let error = error.without_url();
    if error.is_timeout() {
        XError::Timeout(error)
    } else {
        XError::Unreachable(error)
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, XError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(XError::InvalidResponse);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, VecDeque},
        sync::{Arc, Mutex},
    };

    use axum::{
        Router,
        extract::{Query, State},
        http::{HeaderMap, Uri},
    };
    use serde_json::json;

    use super::*;

    type Answer = (u16, Option<&'static str>, String);

    #[derive(Debug)]
    struct Seen {
        path: String,
        key: String,
        query: HashMap<String, String>,
    }

    #[derive(Clone, Default)]
    struct Server {
        answers: Arc<Mutex<VecDeque<Answer>>>,
        seen: Arc<Mutex<Vec<Seen>>>,
    }

    async fn handle_request(
        State(server): State<Server>,
        uri: Uri,
        headers: HeaderMap,
        Query(query): Query<HashMap<String, String>>,
    ) -> axum::http::Response<String> {
        server.seen.lock().unwrap().push(Seen {
            path: uri.path().to_owned(),
            key: headers["authorization"].to_str().unwrap().to_owned(),
            query,
        });
        let (status, retry_after, body) = server
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected call");
        let mut response = axum::http::Response::builder().status(status);
        if let Some(seconds) = retry_after {
            response = response.header("retry-after", seconds);
        }
        response.body(body).unwrap()
    }

    async fn serve(answers: Vec<Answer>) -> (SocialData, Server) {
        let server = Server {
            answers: Arc::new(Mutex::new(answers.into())),
            ..Server::default()
        };
        let router = Router::new()
            .fallback(handle_request)
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        let client = SocialData::with_base_url("secret", &url, Duration::from_millis(1)).unwrap();
        (client, server)
    }

    fn ok(body: Value) -> Answer {
        (200, None, body.to_string())
    }

    fn team() -> Handle {
        "team_gc".parse().unwrap()
    }

    fn status(status: u16) -> Answer {
        (status, None, String::new())
    }

    #[tokio::test]
    async fn reads_the_timeline_of_the_user_id() {
        let (client, server) = serve(vec![ok(json!({ "tweets": [] }))]).await;
        let page = client.fetch_page(&team(), "42", Some("abc")).await.unwrap();

        assert!(page.tweets.is_empty() && page.next_cursor.is_none());
        let seen = server.seen.lock().unwrap();
        assert_eq!(seen[0].path, "/twitter/user/42/tweets");
        assert_eq!(seen[0].key, "Bearer secret");
        assert_eq!(seen[0].query["cursor"], "abc");
    }

    #[tokio::test]
    async fn maps_tweets_and_skips_unreadable_ones() {
        let (client, _) = serve(vec![ok(json!({
            "next_cursor": "next",
            "tweets": [
                { "id_str": "12", "full_text": "hi", "text": null, "user": { "screen_name": "Team_GC" },
                  "in_reply_to_status_id_str": "3", "retweeted_status": null,
                  "entities": { "media": [{ "type": "photo", "media_url_https": "first.jpg" }] },
                  "extended_entities": { "media": [
                    { "type": "photo", "media_url_https": "p.jpg" },
                    { "type": "video", "media_url_https": "v.jpg", "video_info": { "variants": [
                        { "url": "low.mp4", "content_type": "video/mp4", "bitrate": 1 },
                        { "url": "best.mp4", "content_type": "video/mp4", "bitrate": 9 },
                        { "url": "list.m3u8", "content_type": "application/x-mpegURL" },
                    ] } },
                    { "type": "photo" },
                  ] } },
                { "id_str": "not a number" },
                { "full_text": "no id" },
                { "id_str": "11", "user": { "screen_name": "bad/name" }, "retweeted_status": { "id_str": "1" } },
            ],
        }))])
        .await;

        let page = client.fetch_page(&team(), "42", None).await.unwrap();

        assert_eq!(page.next_cursor.as_deref(), Some("next"));
        let [first, second] = page.tweets.as_slice() else {
            panic!("two tweets expected, got {:?}", page.tweets);
        };
        assert_eq!(first.url, "https://x.com/Team_GC/status/12");
        assert_eq!(
            (first.text.as_str(), first.is_reply, first.is_retweet),
            ("hi", true, false)
        );
        assert_eq!(
            first.media,
            [
                Media {
                    kind: MediaKind::Photo,
                    url: "p.jpg".into(),
                    preview_url: None
                },
                Media {
                    kind: MediaKind::Video,
                    url: "best.mp4".into(),
                    preview_url: Some("v.jpg".into())
                },
            ]
        );
        assert_eq!(second.url, "https://x.com/i/status/11");
        assert_eq!((second.is_reply, second.is_retweet), (false, true));
    }

    #[test]
    fn decodes_the_escaped_text() {
        assert_eq!(unescape("R&amp;D &lt;3 &gt; x"), "R&D <3 > x");
        assert_eq!(unescape("&amp;lt; &amp;amp; &quot;"), "&lt; &amp; &quot;");
    }

    #[tokio::test]
    async fn resolves_a_handle() {
        let (client, server) = serve(vec![ok(json!({ "id_str": "42" })), status(404)]).await;

        assert_eq!(client.resolve_user_id(&team()).await.unwrap(), "42");
        let missing = client.resolve_user_id(&team()).await;
        assert!(matches!(missing, Err(XError::UnknownAccount)));
        assert_eq!(server.seen.lock().unwrap()[0].path, "/twitter/user/team_gc");
    }

    #[tokio::test]
    async fn tells_a_deleted_account_from_a_refused_request() {
        let (client, _) = serve(vec![status(404)]).await;
        let missing = client.fetch_page(&team(), "42", None).await;
        assert!(matches!(missing, Err(XError::UnknownAccount)));
    }

    #[tokio::test]
    async fn retries_what_can_pass_on_its_own() {
        let (client, server) = serve(vec![
            status(429),
            (500, Some("0.01"), String::new()),
            status(503),
            ok(json!({ "id_str": "42" })),
        ])
        .await;
        assert_eq!(client.resolve_user_id(&team()).await.unwrap(), "42");
        assert_eq!(server.seen.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn gives_up_after_the_attempts() {
        for (code, fault) in [(429, "x_rate_limited"), (502, "x_unavailable")] {
            let answers = (0..MAX_ATTEMPTS).map(|_| status(code)).collect();
            let (client, server) = serve(answers).await;
            let error = client.resolve_user_id(&team()).await.unwrap_err();
            assert_eq!(error.fault().code, fault);
            assert_eq!(server.seen.lock().unwrap().len(), MAX_ATTEMPTS as usize);
        }
    }

    #[tokio::test]
    async fn tells_apart_the_failure_to_read_x() {
        let body = json!({ "status": "error", "message": UPSTREAM_FAILURE }).to_string();
        let answers = (0..MAX_ATTEMPTS)
            .map(|_| (500, None, body.clone()))
            .collect();
        let (client, server) = serve(answers).await;

        let error = client.fetch_page(&team(), "42", None).await.unwrap_err();

        assert!(matches!(error, XError::UpstreamFailed), "{error:?}");
        assert_eq!(server.seen.lock().unwrap().len(), MAX_ATTEMPTS as usize);
    }

    #[tokio::test]
    async fn fails_without_retrying_on_other_errors() {
        let cases = [
            (401, "", "x_unauthorized"),
            (402, "", "x_no_credits"),
            (403, "", "x_unauthorized"),
            (422, "", "x_request_rejected"),
            (302, "", "x_request_rejected"),
            (200, "<html>", "x_invalid_response"),
            (200, "{}", "x_invalid_response"),
            (200, r#"{"status":"error","message":"oops"}"#, "x_failed"),
        ];
        let answers = cases.map(|(status, body, _)| (status, None, body.to_owned()));
        let (client, server) = serve(answers.into()).await;

        for (status, body, code) in cases {
            let error = client.fetch_page(&team(), "42", None).await.unwrap_err();
            assert_eq!(error.fault().code, code, "{status} {body}");
        }
        assert_eq!(server.seen.lock().unwrap().len(), cases.len());
    }

    #[tokio::test]
    async fn refuses_an_oversized_answer() {
        let body = " ".repeat(MAX_RESPONSE_BYTES + 1);
        let (client, _) = serve(vec![(200, None, body)]).await;
        let result = client.fetch_page(&team(), "42", None).await;
        assert!(matches!(result, Err(XError::InvalidResponse)));
    }

    #[tokio::test]
    async fn blames_the_provider_when_it_cannot_be_reached() {
        // The port is free again once the listener is dropped.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let client = SocialData::with_base_url("secret", &url, Duration::ZERO).unwrap();

        let error = client.resolve_user_id(&team()).await.unwrap_err();
        assert!(matches!(error, XError::Unreachable(_)), "{error:?}");
    }
}
