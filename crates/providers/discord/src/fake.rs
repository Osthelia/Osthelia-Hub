// Osthelia-Hub — discord/fake
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! In memory Discord sender for tests.

use std::sync::{Mutex, PoisonError};

use domain::DirectMessage;

use crate::{Delivery, DiscordSender, SendError};

/// Records messages instead of sending them.
#[derive(Debug, Default)]
pub struct FakeDiscord {
    sent: Mutex<Vec<DirectMessage>>,
}

impl FakeDiscord {
    pub fn sent(&self) -> Vec<DirectMessage> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl DiscordSender for FakeDiscord {
    async fn send_dm(&self, message: &DirectMessage) -> Result<Delivery, SendError> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(message.clone());
        Ok(Delivery {
            channel_id: "1".to_owned(),
            message_id: "2".to_owned(),
        })
    }
}
