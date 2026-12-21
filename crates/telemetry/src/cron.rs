// Osthelia-Hub — telemetry/cron
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Check-ins of a scheduled job to a cron monitor. Nothing is sent without error tracking.

use std::time::Instant;

use sentry::{
    Hub,
    protocol::{
        Envelope, MonitorCheckIn, MonitorCheckInStatus, MonitorConfig, MonitorSchedule, Uuid,
    },
    types::random_uuid,
};

/// A job run once a day, at a full hour in UTC.
#[derive(Debug, Clone, Copy)]
pub struct DailyMonitor {
    pub slug: &'static str,
    pub hour: u8,
    /// Minutes a run may be late before it counts as missed.
    pub margin_minutes: u64,
    /// Minutes before a run still in progress counts as failed.
    pub max_runtime_minutes: u64,
}

/// A run in progress, to close with [`CheckIn::finish`].
#[derive(Debug)]
#[must_use]
pub struct CheckIn {
    id: Uuid,
    monitor: DailyMonitor,
    started: Instant,
}

impl DailyMonitor {
    pub fn start(self) -> CheckIn {
        let check_in = CheckIn {
            id: random_uuid(),
            monitor: self,
            started: Instant::now(),
        };
        check_in.send(MonitorCheckInStatus::InProgress, None);
        check_in
    }
}

impl CheckIn {
    pub fn finish(self, succeeded: bool) {
        let status = if succeeded {
            MonitorCheckInStatus::Ok
        } else {
            MonitorCheckInStatus::Error
        };
        self.send(status, Some(self.started.elapsed().as_secs_f64()));
    }

    fn send(&self, status: MonitorCheckInStatus, duration: Option<f64>) {
        let Some(client) = Hub::current().client() else {
            return;
        };
        let monitor = self.monitor;
        let mut envelope = Envelope::new();
        envelope.add_item(MonitorCheckIn {
            check_in_id: self.id,
            monitor_slug: monitor.slug.to_owned(),
            status,
            environment: client.options().environment.as_deref().map(str::to_owned),
            duration,
            // Creates the monitor on its first check-in.
            monitor_config: Some(MonitorConfig {
                schedule: MonitorSchedule::Crontab {
                    value: format!("0 {} * * *", monitor.hour),
                },
                checkin_margin: Some(monitor.margin_minutes),
                max_runtime: Some(monitor.max_runtime_minutes),
                timezone: Some("Etc/UTC".to_owned()),
                failure_issue_threshold: Some(1),
                recovery_threshold: Some(1),
            }),
        });
        client.send_envelope(envelope);
    }
}

#[cfg(test)]
mod tests {
    use sentry::protocol::EnvelopeItem;

    use super::*;

    #[test]
    fn reports_the_start_and_the_end_of_a_run() {
        let monitor = DailyMonitor {
            slug: "job",
            hour: 6,
            margin_minutes: 15,
            max_runtime_minutes: 60,
        };
        let envelopes = sentry::test::with_captured_envelopes(|| monitor.start().finish(false));

        let check_ins: Vec<&MonitorCheckIn> = envelopes
            .iter()
            .flat_map(Envelope::items)
            .filter_map(|item| match item {
                EnvelopeItem::MonitorCheckIn(check_in) => Some(check_in),
                _ => None,
            })
            .collect();
        let [start, end] = check_ins[..] else {
            panic!("expected two check-ins");
        };
        assert_eq!(start.status, MonitorCheckInStatus::InProgress);
        assert_eq!(end.status, MonitorCheckInStatus::Error);
        assert_eq!(start.check_in_id, end.check_in_id);
        assert_eq!(
            end.monitor_config.as_ref().map(|config| &config.schedule),
            Some(&MonitorSchedule::Crontab {
                value: "0 6 * * *".to_owned()
            })
        );
    }
}
