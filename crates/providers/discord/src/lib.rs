// Osthelia-Hub — discord/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Discord delivery behind a trait.

mod fake;
mod http;
mod payload;

use std::future::Future;

use domain::DirectMessage;

pub use fake::FakeDiscord;
pub use http::{DiscordSetupError, HttpDiscord};

/// Identifiers of a delivered message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub channel_id: String,
    pub message_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("Discord rate limit still in force after the internal retries")]
    RateLimited,
    #[error("the recipient does not accept direct messages from the bot")]
    DmBlocked,
    #[error("Discord refused to create the channel with status {status}")]
    ChannelCreationFailed { status: u16 },
    #[error("Discord refused the message with status {status}")]
    MessageSendFailed { status: u16 },
    #[error("Discord could not be reached")]
    Transport(#[source] reqwest::Error),
    #[error("Discord answered with an unreadable body")]
    InvalidResponse,
}

pub trait DiscordSender: Send + Sync + 'static {
    fn send_dm(
        &self,
        message: &DirectMessage,
    ) -> impl Future<Output = Result<Delivery, SendError>> + Send;
}
