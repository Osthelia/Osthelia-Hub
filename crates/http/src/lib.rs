// Osthelia-Hub — http/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! HTTP plumbing shared by the binaries: probes, request logs and graceful shutdown.

mod restart;
mod router;
mod serve;

pub use restart::restart_routes;
pub use router::{app, health_routes};
pub use serve::{SHUTDOWN_GRACE, ServeError, run, run_until, serve, shutdown_signal};
