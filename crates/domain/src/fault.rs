// Osthelia-Hub — domain/fault
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Who is responsible for a failure, so an app can tell an outage of a third party from a bug of ours.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultOrigin {
    /// Our code, configuration, credentials or quota: to report and fix.
    Hub,
    /// The third party failed: nothing to fix, apps do not report it to their error tracker.
    Provider,
    /// The followed account cannot be read: for an admin of the app to check.
    Account,
}

/// What the Hub tells an app about a failure. The code is stable, apps may match on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Fault {
    pub origin: FaultOrigin,
    pub code: &'static str,
}
