// Osthelia-Hub — webhook/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Signed calls to the subscriber apps, and the sending of the delivery queue.

mod client;
mod flush;
mod sign;

pub use client::{AppEndpoint, HttpApps, WebhookSetupError};
pub use flush::{Flushed, flush};
pub use sign::{SIGNATURE_HEADER, TIMESTAMP_HEADER, sign};
