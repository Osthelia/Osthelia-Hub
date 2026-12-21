// Osthelia-Hub — notifications/health
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Health of the module, told by the sends themselves: Discord is never called only to check it.

use std::sync::atomic::{AtomicU32, Ordering};

use discord::{Delivery, SendError};
use domain::{Health, Status};

/// Sends in a row without a usable answer before the module is down.
const MAX_FAILURES: u32 = 3;

pub(crate) struct Tracker {
    health: Health,
    failures: AtomicU32,
}

impl Tracker {
    pub(crate) fn new(health: Health) -> Self {
        Self {
            health,
            failures: AtomicU32::new(0),
        }
    }

    pub(crate) fn record(&self, result: &Result<Delivery, SendError>) {
        match result {
            // Says nothing either way.
            Err(SendError::RateLimited) => {}
            Err(
                SendError::ChannelCreationFailed { status: 401 }
                | SendError::MessageSendFailed { status: 401 },
            ) => self.health.set(Status::Down("discord_unauthorized")),
            Err(
                SendError::Transport(_)
                | SendError::InvalidResponse
                | SendError::ChannelCreationFailed { status: 500.. }
                | SendError::MessageSendFailed { status: 500.. },
            ) => {
                if self.failures.fetch_add(1, Ordering::Relaxed) + 1 >= MAX_FAILURES {
                    self.health.set(Status::Down("discord_unreachable"));
                }
            }
            // Discord answered: a refusal is about this message or its recipient.
            Ok(_)
            | Err(
                SendError::DmBlocked
                | SendError::ChannelCreationFailed { .. }
                | SendError::MessageSendFailed { .. },
            ) => {
                self.failures.store(0, Ordering::Relaxed);
                self.health.set(Status::Up);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_answers_of_discord() {
        let health = Health::new(Status::Up);
        let tracker = Tracker::new(health.clone());
        let outage = || Err(SendError::InvalidResponse);

        tracker.record(&outage());
        tracker.record(&outage());
        assert_eq!(health.status(), Status::Up);
        tracker.record(&outage());
        assert_eq!(health.status(), Status::Down("discord_unreachable"));
        tracker.record(&Err(SendError::RateLimited));
        assert_eq!(health.status(), Status::Down("discord_unreachable"));
        tracker.record(&Err(SendError::DmBlocked));
        assert_eq!(health.status(), Status::Up);
        // The count starts again after an answer.
        tracker.record(&outage());
        assert_eq!(health.status(), Status::Up);
        tracker.record(&Err(SendError::MessageSendFailed { status: 401 }));
        assert_eq!(health.status(), Status::Down("discord_unauthorized"));
    }
}
