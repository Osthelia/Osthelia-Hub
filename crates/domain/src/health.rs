// Osthelia-Hub — domain/health
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! The state of a module of a binary. A module that is down never stops the others.

use std::sync::{Arc, Mutex, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Up,
    /// Not enabled by the configuration.
    Off,
    /// With a stable code saying why.
    Down(&'static str),
}

/// Written by a module, read by its health route. Clones share the same state.
#[derive(Debug, Clone)]
pub struct Health(Arc<Mutex<Status>>);

impl Health {
    pub fn new(status: Status) -> Self {
        Self(Arc::new(Mutex::new(status)))
    }

    pub fn set(&self, status: Status) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    pub fn status(&self) -> Status {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
