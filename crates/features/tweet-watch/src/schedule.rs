// Osthelia-Hub — tweet-watch/schedule
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Which accounts a pass reads. Teams are read every pass. Players are far more numerous and
//! post less about what matters, so they are read in waves: each takes a fixed share of the
//! days, and a player is read once every [`WAVES`] days.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use domain::{AccountKind, WatchedAccount, kind_of};

/// Days of a cycle, and the number of groups the players are split into.
pub const WAVES: u64 = 4;
const DAY: u64 = 24 * 3600;
/// A player not successfully read for this long is read at the next pass whatever its wave, so a Hub that was
/// down on the day of a wave does not leave a quarter of the players unread for another cycle.
const OVERDUE: Duration = Duration::from_secs((WAVES + 1) * DAY);

/// Whether the pass of `now` reads this account.
pub fn is_due(account: &WatchedAccount, now: SystemTime) -> bool {
    let followed_as_team = account
        .subscribers
        .iter()
        .any(|subscriber| kind_of(&subscriber.app) == AccountKind::Team);
    if followed_as_team {
        return true;
    }
    let overdue = account.last_read.is_some_and(|read| {
        now.duration_since(read)
            .is_ok_and(|elapsed| elapsed >= OVERDUE)
    });
    overdue || wave_of(account.handle.as_str()) == current_wave(now)
}

/// The wave read on the day of `now`. Waves follow each other, one per UTC day.
fn current_wave(now: SystemTime) -> u64 {
    let days = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / DAY;
    days % WAVES
}

/// A handle always belongs to the same wave, whatever the other accounts are (FNV-1a, which is
/// fixed, unlike the hasher of the standard library).
fn wave_of(handle: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in handle.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash % WAVES
}

#[cfg(test)]
mod tests {
    use domain::{Handle, Subscriber};

    use super::*;

    fn account(handle: &str, channels: &[&str], last_read: Option<SystemTime>) -> WatchedAccount {
        WatchedAccount {
            handle: handle.parse::<Handle>().unwrap(),
            user_id: None,
            last_seen: None,
            last_read,
            subscribers: channels
                .iter()
                .map(|channel| Subscriber {
                    app: (*channel).to_owned(),
                    name: String::new(),
                })
                .collect(),
        }
    }

    fn day(index: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(index * DAY + 6 * 3600)
    }

    #[test]
    fn reads_a_team_every_day() {
        let team = account("team", &["gc_stats"], None);
        assert!((0..8).all(|index| is_due(&team, day(index))));
        // One team subscriber is enough, even when a player app also follows the account.
        let both = account("both", &["gc_stats", "scouting_players"], None);
        assert!((0..8).all(|index| is_due(&both, day(index))));
    }

    #[test]
    fn reads_a_player_once_per_cycle() {
        for handle in ["ana", "bob", "kay_1", "x"] {
            let player = account(handle, &["gc_stats_players"], None);
            let days: Vec<u64> = (100..100 + WAVES)
                .filter(|&i| is_due(&player, day(i)))
                .collect();
            assert_eq!(days.len(), 1, "{handle}");
            // And again one cycle later, on the same day of the cycle.
            assert!(is_due(&player, day(days[0] + WAVES)), "{handle}");
        }
    }

    #[test]
    fn spreads_the_players_over_the_waves() {
        let mut per_day = [0_u32; WAVES as usize];
        for index in 0..400 {
            let handle = format!("player_{index}");
            let player = account(&handle, &["gc_stats_players"], None);
            for (offset, count) in per_day.iter_mut().enumerate() {
                if is_due(&player, day(offset as u64)) {
                    *count += 1;
                }
            }
        }
        assert_eq!(per_day.iter().sum::<u32>(), 400);
        assert!(
            per_day.iter().all(|&count| (60..=140).contains(&count)),
            "{per_day:?}"
        );
    }

    #[test]
    fn reads_an_overdue_player_whatever_its_wave() {
        let channels = ["gc_stats_players"];
        let off_day = (100..100 + WAVES)
            .find(|&index| !is_due(&account("ana", &channels, None), day(index)))
            .unwrap();
        let read = |days_ago: u64| Some(day(off_day) - Duration::from_secs(days_ago * DAY));
        assert!(!is_due(&account("ana", &channels, read(3)), day(off_day)));
        assert!(is_due(
            &account("ana", &channels, read(WAVES + 1)),
            day(off_day)
        ));
    }
}
