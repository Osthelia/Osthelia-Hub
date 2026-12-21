// Osthelia-Hub — notifications/timestamp
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! ISO 8601 check for embed timestamps: `YYYY-MM-DD`, optionally followed by
//! `THH:MM[:SS[.fraction]]` and `Z` or `±HH[:]MM`.

pub(crate) fn is_iso8601(value: &str) -> bool {
    parse(value.as_bytes()).is_some_and(<[u8]>::is_empty)
}

/// Returns what is left after the timestamp.
fn parse(input: &[u8]) -> Option<&[u8]> {
    let (year, rest) = number(input, 4, 0..=9999)?;
    let (month, rest) = number(rest.strip_prefix(b"-")?, 2, 1..=12)?;
    let (_, rest) = number(rest.strip_prefix(b"-")?, 2, 1..=days_in_month(year, month))?;
    if rest.is_empty() {
        return Some(rest);
    }

    let rest = rest
        .strip_prefix(b"T")
        .or_else(|| rest.strip_prefix(b" "))?;
    let (_, rest) = number(rest, 2, 0..=23)?;
    let (_, mut rest) = number(rest.strip_prefix(b":")?, 2, 0..=59)?;
    if let Some(seconds) = rest.strip_prefix(b":") {
        rest = number(seconds, 2, 0..=59)?.1;
        if let Some(fraction) = rest.strip_prefix(b".") {
            let digits = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits == 0 {
                return None;
            }
            rest = &fraction[digits..];
        }
    }

    match rest.split_first() {
        None => Some(rest),
        Some((b'Z', rest)) => Some(rest),
        Some((b'+' | b'-', offset)) => {
            let (_, rest) = number(offset, 2, 0..=23)?;
            let rest = rest.strip_prefix(b":").unwrap_or(rest);
            Some(number(rest, 2, 0..=59)?.1)
        }
        Some(_) => None,
    }
}

fn number(
    input: &[u8],
    digits: usize,
    range: std::ops::RangeInclusive<u32>,
) -> Option<(u32, &[u8])> {
    let (head, rest) = input.split_at_checked(digits)?;
    let value = head.iter().try_fold(0, |value, b| {
        b.is_ascii_digit().then(|| value * 10 + u32::from(b - b'0'))
    })?;
    range.contains(&value).then_some((value, rest))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::is_iso8601;

    #[test]
    fn accepts_iso8601() {
        for value in [
            "2026-09-25",
            "2024-02-29",
            "2026-09-25T12:00",
            "2026-09-25 12:00:00",
            "2026-09-25T12:00:00.000Z",
            "2026-09-25T12:00:00.123456+02:00",
            "2026-09-25T12:00:00-0530",
        ] {
            assert!(is_iso8601(value), "{value}");
        }
    }

    #[test]
    fn rejects_anything_else() {
        for value in [
            "",
            "yesterday",
            "2026",
            "2026-02-29",
            "2026-13-01",
            "2026-09-25T25:00:00Z",
            "2026-09-25T12:00:00.Z",
            "2026-09-25T12:00:00Zjunk",
            "March 7, 2026",
        ] {
            assert!(!is_iso8601(value), "{value}");
        }
    }
}
