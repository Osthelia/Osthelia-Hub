// Osthelia-Hub — notifications/activity
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Unusual sending activity, counted over a sliding window. It only raises alerts, nothing is
//! blocked.

use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasher, Hash, RandomState},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use config::{AlertsConfig, MAX_THRESHOLD, Thresholds};
use domain::DirectMessage;

/// One more than the highest threshold, so it can still be passed.
const MAX_TRACKED: usize = MAX_THRESHOLD as usize + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Alert {
    code: &'static str,
    count: usize,
    threshold: u32,
}

#[derive(Clone, Copy)]
struct Sent {
    at: Instant,
    recipient: u64,
    content: u64,
}

/// What one service sent during the window.
#[derive(Default)]
struct Window {
    sent: VecDeque<Sent>,
    recipients: HashMap<u64, u32>,
    contents: HashMap<u64, HashMap<u64, u32>>,
}

/// Decrements a counter, and says whether it is gone.
fn release(counts: &mut HashMap<u64, u32>, key: u64) -> bool {
    if let Some(count) = counts.get_mut(&key) {
        *count -= 1;
        if *count == 0 {
            counts.remove(&key);
        }
    }
    counts.is_empty()
}

impl Window {
    fn add(&mut self, sent: Sent, period: Duration) {
        while let Some(&old) = self.sent.front() {
            if self.sent.len() < MAX_TRACKED && sent.at.duration_since(old.at) < period {
                break;
            }
            self.sent.pop_front();
            release(&mut self.recipients, old.recipient);
            if let Some(recipients) = self.contents.get_mut(&old.content)
                && release(recipients, old.recipient)
            {
                self.contents.remove(&old.content);
            }
        }
        self.sent.push_back(sent);
        *self.recipients.entry(sent.recipient).or_default() += 1;
        *self
            .contents
            .entry(sent.content)
            .or_default()
            .entry(sent.recipient)
            .or_default() += 1;
    }

    /// The thresholds passed by the message just added.
    fn passed(&self, sent: Sent, limits: Thresholds) -> impl Iterator<Item = Alert> {
        let count_of = |count: Option<&u32>| count.map_or(0, |&count| count as usize);
        [
            ("mass_messages", self.sent.len(), limits.max_messages),
            (
                "mass_recipients",
                self.recipients.len(),
                limits.max_recipients,
            ),
            (
                "mass_same_content",
                self.contents.get(&sent.content).map_or(0, HashMap::len),
                limits.max_recipients_same_content,
            ),
            (
                "recipient_flood",
                count_of(self.recipients.get(&sent.recipient)),
                limits.max_messages_per_recipient,
            ),
        ]
        .into_iter()
        .filter_map(|(code, count, threshold)| {
            let threshold = threshold?;
            (count > threshold as usize).then_some(Alert {
                code,
                count,
                threshold,
            })
        })
    }
}

#[derive(Default)]
struct State {
    services: HashMap<String, Window>,
    unauthorized: VecDeque<Instant>,
    /// Last alert of a service for a code, so a burst raises one per window.
    alerted: HashMap<(String, &'static str), Instant>,
}

/// Counts what the services send, when thresholds are configured.
#[derive(Default)]
pub struct ActivityMonitor {
    config: Option<AlertsConfig>,
    hasher: RandomState,
    state: Mutex<State>,
}

impl ActivityMonitor {
    pub fn new(config: Option<AlertsConfig>) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    fn hash(&self, value: impl Hash) -> u64 {
        self.hasher.hash_one(value)
    }

    /// Counts a message a service asked to send.
    pub(crate) fn message(&self, service: &str, message: &DirectMessage) {
        let Some(config) = &self.config else {
            return;
        };
        let sent = Sent {
            at: Instant::now(),
            recipient: self.hash(&message.recipient),
            content: self.hash(&message.content),
        };
        for alert in self.count(config, service, sent) {
            report(service, alert, config.window_seconds);
        }
    }

    /// Counts a request refused for its key.
    pub(crate) fn unauthorized(&self) {
        let Some(config) = &self.config else {
            return;
        };
        if let Some(alert) = self.count_unauthorized(config, Instant::now()) {
            report("unknown", alert, config.window_seconds);
        }
    }

    fn count(&self, config: &AlertsConfig, service: &str, sent: Sent) -> Vec<Alert> {
        let period = Duration::from_secs(config.window_seconds);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let State {
            services, alerted, ..
        } = &mut *state;
        let window = services.entry(service.to_owned()).or_default();
        window.add(sent, period);
        window
            .passed(sent, config.thresholds(service))
            .filter(|alert| due(alerted, service, alert.code, sent.at, period))
            .collect()
    }

    fn count_unauthorized(&self, config: &AlertsConfig, now: Instant) -> Option<Alert> {
        let threshold = config.max_unauthorized?;
        let period = Duration::from_secs(config.window_seconds);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let refused = &mut state.unauthorized;
        while refused
            .front()
            .is_some_and(|&at| refused.len() >= MAX_TRACKED || now.duration_since(at) >= period)
        {
            refused.pop_front();
        }
        refused.push_back(now);
        let count = refused.len();
        let code = "mass_unauthorized";
        (count > threshold as usize && due(&mut state.alerted, "unknown", code, now, period))
            .then_some(Alert {
                code,
                count,
                threshold,
            })
    }
}

fn due(
    alerted: &mut HashMap<(String, &'static str), Instant>,
    service: &str,
    code: &'static str,
    now: Instant,
    period: Duration,
) -> bool {
    let key = (service.to_owned(), code);
    let due = alerted
        .get(&key)
        .is_none_or(|&last| now.duration_since(last) >= period);
    if due {
        alerted.insert(key, now);
    }
    due
}

fn report(service: &str, alert: Alert, window_seconds: u64) {
    tracing::error!(
        severity = "critical",
        code = alert.code,
        service,
        count = alert.count,
        threshold = alert.threshold,
        window_seconds,
        "unusual notification activity"
    );
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn config(default: Thresholds) -> AlertsConfig {
        AlertsConfig {
            window_seconds: 60,
            max_unauthorized: Some(2),
            default,
            services: BTreeMap::new(),
        }
    }

    fn codes(
        monitor: &ActivityMonitor,
        config: &AlertsConfig,
        start: Instant,
        (seconds, recipient, content): (u64, u64, u64),
    ) -> Vec<&'static str> {
        let sent = Sent {
            at: start + Duration::from_secs(seconds),
            recipient,
            content,
        };
        monitor
            .count(config, "gc-stats", sent)
            .iter()
            .map(|alert| alert.code)
            .collect()
    }

    #[test]
    fn alerts_once_per_window_when_a_threshold_is_passed() {
        let config = config(Thresholds {
            max_recipients: Some(2),
            ..Thresholds::default()
        });
        let monitor = ActivityMonitor::default();
        let start = Instant::now();
        let send = |message| codes(&monitor, &config, start, message);

        assert!(send((0, 1, 1)).is_empty());
        assert!(send((1, 2, 2)).is_empty());
        // The same recipient again is not one more.
        assert!(send((2, 2, 3)).is_empty());
        assert_eq!(send((3, 3, 4)), ["mass_recipients"]);
        assert!(send((4, 4, 5)).is_empty());
        // Everything before has left the window.
        assert!(send((70, 5, 6)).is_empty());
        assert!(send((71, 6, 7)).is_empty());
        assert_eq!(send((72, 7, 8)), ["mass_recipients"]);
    }

    #[test]
    fn tells_the_kinds_of_activity_apart() {
        let config = config(Thresholds {
            max_messages: Some(3),
            max_recipients_same_content: Some(1),
            max_messages_per_recipient: Some(1),
            ..Thresholds::default()
        });
        let monitor = ActivityMonitor::default();
        let start = Instant::now();
        let send = |message| codes(&monitor, &config, start, message);

        assert!(send((0, 1, 9)).is_empty());
        assert_eq!(send((0, 2, 9)), ["mass_same_content"]);
        assert_eq!(send((0, 1, 8)), ["recipient_flood"]);
        assert_eq!(send((0, 3, 7)), ["mass_messages"]);
    }

    #[test]
    fn counts_refused_requests() {
        let config = config(Thresholds::default());
        let monitor = ActivityMonitor::default();
        let now = Instant::now();
        assert_eq!(monitor.count_unauthorized(&config, now), None);
        assert_eq!(monitor.count_unauthorized(&config, now), None);
        assert!(monitor.count_unauthorized(&config, now).is_some());
        assert_eq!(monitor.count_unauthorized(&config, now), None);
    }

    #[test]
    fn memory_stays_bounded() {
        let mut window = Window::default();
        let at = Instant::now();
        for recipient in 0..MAX_TRACKED as u64 + 100 {
            let sent = Sent {
                at,
                recipient,
                content: recipient,
            };
            window.add(sent, Duration::from_secs(60));
        }
        assert_eq!(window.sent.len(), MAX_TRACKED);
        assert_eq!(window.recipients.len(), MAX_TRACKED);
        assert_eq!(window.contents.len(), MAX_TRACKED);
    }
}
