// Osthelia-Hub — webhook/flush
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Sends what is due in the delivery queue.

use std::{collections::HashSet, time::Duration};

use domain::{AppGateway, DeliveryQueue, GatewayError, StoreError};

const BATCH: u32 = 50;
/// About three days of attempts with the delays below.
const MAX_ATTEMPTS: u32 = 20;
const FIRST_DELAY: Duration = Duration::from_secs(60);
const MAX_DELAY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flushed {
    pub delivered: u32,
    pub failed: u32,
    /// Not sent because their app failed earlier in the batch. No attempt is counted.
    pub postponed: u32,
    /// Whether another batch may be waiting.
    pub full: bool,
}

/// Whether the failure says the app cannot take anything right now, rather than refusing this
/// one delivery.
fn app_is_down(error: &GatewayError) -> bool {
    match error {
        GatewayError::Status(status) => !(400..500).contains(status) || matches!(status, 408 | 429),
        GatewayError::Timeout | GatewayError::Unreachable | GatewayError::InvalidResponse => true,
        // Each delivery fails on its own and is given up after its attempts.
        GatewayError::UnknownApp => false,
    }
}

/// One batch. An app that is down is left alone for the rest of it: its other deliveries are
/// postponed, without spending their attempts.
pub async fn flush<Q: DeliveryQueue, A: AppGateway>(
    queue: &Q,
    gateway: &A,
) -> Result<Flushed, StoreError> {
    let due = queue.due(BATCH).await?;
    let mut flushed = Flushed {
        full: due.len() == BATCH as usize,
        ..Flushed::default()
    };
    let mut down = HashSet::new();
    for delivery in &due {
        if down.contains(&delivery.app) {
            queue.postpone(delivery, FIRST_DELAY).await?;
            flushed.postponed += 1;
            continue;
        }
        let error = match gateway.deliver(&delivery.app, &delivery.payload).await {
            Ok(()) => {
                queue.delivered(delivery).await?;
                flushed.delivered += 1;
                continue;
            }
            Err(error) => error,
        };
        let attempts = delivery.attempts + 1;
        let delay = (attempts < MAX_ATTEMPTS).then(|| {
            FIRST_DELAY
                .saturating_mul(1 << delivery.attempts.min(16))
                .min(MAX_DELAY)
        });
        queue.failed(delivery, delay).await?;
        flushed.failed += 1;
        if delay.is_none() {
            tracing::error!(app = %delivery.app, tweet_id = delivery.tweet_id.0, error = %error, "delivery given up");
        } else {
            tracing::warn!(app = %delivery.app, error = %error, "delivery failed");
        }
        if app_is_down(&error) {
            down.insert(delivery.app.clone());
        }
    }
    Ok(flushed)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use domain::{
        AccountStatus, Delivery, FollowedAccount, Outcome, SignalPayload, TweetId, TweetSnapshot,
    };

    use super::*;

    #[derive(Default)]
    struct Queue {
        due: Vec<Delivery>,
        /// `(tweet id, event)`.
        events: Mutex<Vec<(u64, String)>>,
    }

    impl Queue {
        fn push(&self, delivery: &Delivery, event: String) {
            self.events
                .lock()
                .unwrap()
                .push((delivery.tweet_id.0, event));
        }

        fn events(&self) -> Vec<(u64, String)> {
            self.events.lock().unwrap().clone()
        }
    }

    impl DeliveryQueue for Queue {
        async fn due(&self, _limit: u32) -> Result<Vec<Delivery>, StoreError> {
            Ok(self.due.clone())
        }

        async fn delivered(&self, delivery: &Delivery) -> Result<(), StoreError> {
            self.push(delivery, "delivered".to_owned());
            Ok(())
        }

        async fn failed(
            &self,
            delivery: &Delivery,
            retry_in: Option<Duration>,
        ) -> Result<(), StoreError> {
            let event = retry_in.map_or("given up".to_owned(), |delay| {
                format!("failed {}", delay.as_secs())
            });
            self.push(delivery, event);
            Ok(())
        }

        async fn postpone(
            &self,
            delivery: &Delivery,
            retry_in: Duration,
        ) -> Result<(), StoreError> {
            self.push(delivery, format!("postponed {}", retry_in.as_secs()));
            Ok(())
        }
    }

    /// Answers each tweet id with the status listed for it, 200 otherwise.
    struct Gateway(Vec<(u64, u16)>);

    impl AppGateway for Gateway {
        async fn accounts(&self, _app: &str) -> Result<Vec<FollowedAccount>, GatewayError> {
            Ok(Vec::new())
        }

        async fn account_status(
            &self,
            _app: &str,
            _accounts: &[AccountStatus],
        ) -> Result<(), GatewayError> {
            Ok(())
        }

        async fn deliver(&self, _app: &str, signal: &SignalPayload) -> Result<(), GatewayError> {
            let id: u64 = signal.tweet.id.parse().unwrap();
            match self.0.iter().find(|(tweet, _)| *tweet == id) {
                Some(&(_, status)) => Err(GatewayError::Status(status)),
                None => Ok(()),
            }
        }
    }

    fn delivery(app: &str, id: u64, attempts: u32) -> Delivery {
        Delivery {
            app: app.to_owned(),
            tweet_id: TweetId(id),
            revision: 1,
            attempts,
            payload: SignalPayload {
                tweet: TweetSnapshot {
                    id: id.to_string(),
                    url: String::new(),
                    handle: "team".to_owned(),
                    text: String::new(),
                    text_en: None,
                    media: Vec::new(),
                    posted_at_ms: 0,
                },
                result: Outcome::Excluded {
                    rule_id: "rule".to_owned(),
                },
            },
        }
    }

    #[tokio::test]
    async fn postpones_the_rest_of_an_app_that_is_down() {
        let queue = Queue {
            due: vec![
                delivery("a", 1, 0),
                delivery("a", 2, 19),
                delivery("b", 3, 0),
            ],
            ..Queue::default()
        };
        let flushed = flush(&queue, &Gateway(vec![(1, 503)])).await.unwrap();

        assert_eq!(
            queue.events(),
            [
                (1, "failed 60".to_owned()),
                (2, "postponed 60".to_owned()),
                (3, "delivered".to_owned()),
            ]
        );
        assert_eq!(
            (flushed.delivered, flushed.failed, flushed.postponed),
            (1, 1, 1)
        );
    }

    #[tokio::test]
    async fn a_refused_delivery_does_not_hold_back_the_others() {
        let queue = Queue {
            due: vec![delivery("a", 1, 19), delivery("a", 2, 0)],
            ..Queue::default()
        };
        flush(&queue, &Gateway(vec![(1, 422)])).await.unwrap();

        assert_eq!(
            queue.events(),
            [(1, "given up".to_owned()), (2, "delivered".to_owned())]
        );
    }
}
