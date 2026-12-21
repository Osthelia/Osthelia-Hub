// Osthelia-Hub — webhook/sign
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The signature an app checks: HMAC SHA-256 of the timestamp, method, path and body, each but the
//! body followed by a line feed. The app refuses old timestamps and compares in constant time.

use std::fmt::Write;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub const TIMESTAMP_HEADER: &str = "x-osthelia-timestamp";
pub const SIGNATURE_HEADER: &str = "x-osthelia-signature";

/// `None` cannot happen, HMAC takes a key of any length.
pub fn sign(
    secret: &[u8],
    timestamp: u64,
    method: &str,
    path: &str,
    body: &[u8],
) -> Option<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).ok()?;
    mac.update(format!("{timestamp}\n{method}\n{path}\n").as_bytes());
    mac.update(body);
    let mut signature = String::from("v1=");
    for byte in mac.finalize().into_bytes() {
        write!(signature, "{byte:02x}").ok()?;
    }
    Some(signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_reference_signature() {
        // printf '1700000000\nPOST\n/x-signals\n{}' | openssl dgst -sha256 -hmac secret
        assert_eq!(
            sign(b"secret", 1_700_000_000, "POST", "/x-signals", b"{}").unwrap(),
            "v1=8168221bb991046892104a7f982dd665cb0e760cb4573e2b27d01ff8ad611496"
        );
    }
}
