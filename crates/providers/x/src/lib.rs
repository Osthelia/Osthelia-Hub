// Osthelia-Hub — x/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Reading posts of X behind a trait.

mod fake;
mod socialdata;

use std::future::Future;

use domain::{Fault, FaultOrigin, Handle, Tweet};

pub use fake::{FakeX, FetchCall};
pub use socialdata::{SocialData, XSetupError};

#[derive(Debug, Default)]
pub struct TweetPage {
    /// Newest first.
    pub tweets: Vec<Tweet>,
    /// `None` on the last page.
    pub next_cursor: Option<String>,
}

/// The variants say what happened, [`XError::fault`] says whose it is. Every source maps its own
/// answers to them, so replacing the provider changes nothing for the callers.
#[derive(Debug, thiserror::Error)]
pub enum XError {
    #[error("the X provider refused our credentials with status {status}")]
    Unauthorized { status: u16 },
    #[error("our credit at the X provider is exhausted")]
    NoCredits,
    #[error("our rate limit at the X provider is still exceeded after the retries")]
    RateLimited,
    #[error("the X provider refused our request with status {status}")]
    Rejected { status: u16 },
    #[error("the X provider is failing with status {status}")]
    Unavailable { status: u16 },
    /// The provider cannot read X itself. Seen lasting for minutes on the search endpoint, not billed.
    #[error("the X provider could not fetch the data from X")]
    UpstreamFailed,
    #[error("the X provider answered that it failed")]
    Failed,
    #[error("the X provider did not answer in time")]
    Timeout(#[source] reqwest::Error),
    /// Our own network can cause it too, it cannot be told apart from here.
    #[error("the X provider could not be reached")]
    Unreachable(#[source] reqwest::Error),
    #[error("the X provider answered with an unreadable body")]
    InvalidResponse,
    #[error("the X provider has shut its service down")]
    Discontinued,
    #[error("the X provider does not know this account")]
    UnknownAccount,
}

impl XError {
    pub fn fault(&self) -> Fault {
        use FaultOrigin::{Account, Hub, Provider};
        let (origin, code) = match self {
            Self::Unauthorized { .. } => (Hub, "x_unauthorized"),
            Self::NoCredits => (Hub, "x_no_credits"),
            Self::RateLimited => (Hub, "x_rate_limited"),
            Self::Rejected { .. } => (Hub, "x_request_rejected"),
            Self::Unavailable { .. } => (Provider, "x_unavailable"),
            Self::UpstreamFailed => (Provider, "x_upstream_failed"),
            Self::Failed => (Provider, "x_failed"),
            Self::Timeout(_) => (Provider, "x_timeout"),
            Self::Unreachable(_) => (Provider, "x_unreachable"),
            Self::InvalidResponse => (Provider, "x_invalid_response"),
            Self::Discontinued => (Provider, "x_discontinued"),
            Self::UnknownAccount => (Account, "x_unknown_account"),
        };
        Fault { origin, code }
    }
}

pub trait TweetSource: Send + Sync + 'static {
    /// The stable user id of a handle.
    fn resolve_user_id(
        &self,
        handle: &Handle,
    ) -> impl Future<Output = Result<String, XError>> + Send;

    /// One page of the tweets timeline of an account, newest first, as the provider serves it: it
    /// can hold retweets, replies and a pinned tweet, and cannot be filtered by date. A `None`
    /// cursor starts from the latest tweet. `user_id` comes from `resolve_user_id`.
    fn fetch_page(
        &self,
        handle: &Handle,
        user_id: &str,
        cursor: Option<&str>,
    ) -> impl Future<Output = Result<TweetPage, XError>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_apps_whose_fault_it_is() {
        let fault = XError::Unavailable { status: 503 }.fault();
        assert_eq!(
            serde_json::to_value(fault).ok(),
            Some(serde_json::json!({ "origin": "provider", "code": "x_unavailable" }))
        );
        assert_eq!(XError::NoCredits.fault().origin, FaultOrigin::Hub);
        assert_eq!(XError::UnknownAccount.fault().origin, FaultOrigin::Account);
    }
}
