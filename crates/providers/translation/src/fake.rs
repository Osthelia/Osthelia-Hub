// Osthelia-Hub — translation/fake
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! In memory translator for tests.

use std::sync::{Mutex, PoisonError};

use crate::{TranslationError, Translator};

/// Prefixes every text with `en:`.
#[derive(Debug, Default)]
pub struct FakeTranslator {
    texts: Mutex<Vec<String>>,
}

impl FakeTranslator {
    /// What was asked so far.
    pub fn texts(&self) -> Vec<String> {
        self.texts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Translator for FakeTranslator {
    async fn to_english(&self, text: &str) -> Result<Option<String>, TranslationError> {
        self.texts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text.to_owned());
        Ok(Some(format!("en:{text}")))
    }
}
