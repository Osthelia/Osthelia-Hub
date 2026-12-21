// Osthelia-Hub — x/fake
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! In memory X source for tests.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
};

use domain::Handle;

use crate::{TweetPage, TweetSource, XError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchCall {
    pub handle: Handle,
    pub user_id: String,
    pub cursor: Option<String>,
}

#[derive(Debug, Default)]
struct State {
    users: HashMap<Handle, String>,
    pages: HashMap<Handle, VecDeque<Result<TweetPage, XError>>>,
    calls: Vec<FetchCall>,
}

/// Serves prepared answers instead of calling a provider.
#[derive(Debug, Default)]
pub struct FakeX {
    state: Mutex<State>,
}

impl FakeX {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add_user(&self, handle: Handle, id: &str) {
        self.state().users.insert(handle, id.to_owned());
    }

    /// Queues the next answer for this handle. Once the queue is empty, pages are empty.
    pub fn push_page(&self, handle: Handle, page: Result<TweetPage, XError>) {
        self.state()
            .pages
            .entry(handle)
            .or_default()
            .push_back(page);
    }

    pub fn calls(&self) -> Vec<FetchCall> {
        self.state().calls.clone()
    }
}

impl TweetSource for FakeX {
    async fn resolve_user_id(&self, handle: &Handle) -> Result<String, XError> {
        self.state()
            .users
            .get(handle)
            .cloned()
            .ok_or(XError::UnknownAccount)
    }

    async fn fetch_page(
        &self,
        handle: &Handle,
        user_id: &str,
        cursor: Option<&str>,
    ) -> Result<TweetPage, XError> {
        let mut state = self.state();
        state.calls.push(FetchCall {
            handle: handle.clone(),
            user_id: user_id.to_owned(),
            cursor: cursor.map(str::to_owned),
        });
        state
            .pages
            .get_mut(handle)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Ok(TweetPage::default()))
    }
}
