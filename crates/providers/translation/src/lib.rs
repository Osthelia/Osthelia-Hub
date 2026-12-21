// Osthelia-Hub — translation/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! English translation of a text behind a trait.

mod deepl;
mod fake;

use std::future::Future;

use domain::{Fault, FaultOrigin};

pub use deepl::{DeepL, TranslationSetupError};
pub use fake::FakeTranslator;

#[derive(Debug, thiserror::Error)]
pub enum TranslationError {
    #[error("the translation provider refused our credentials")]
    Unauthorized,
    #[error("our translation quota is exhausted")]
    QuotaExceeded,
    #[error("the translation provider refused our request with status {0}")]
    Rejected(u16),
    #[error("the translation provider is failing with status {0}")]
    Unavailable(u16),
    #[error("the translation provider did not answer in time")]
    Timeout,
    #[error("the translation provider could not be reached")]
    Unreachable,
    #[error("the translation provider answered with an unreadable body")]
    InvalidResponse,
}

impl TranslationError {
    pub fn fault(&self) -> Fault {
        use FaultOrigin::{Hub, Provider};
        let (origin, code) = match self {
            Self::Unauthorized => (Hub, "translation_unauthorized"),
            Self::QuotaExceeded => (Hub, "translation_no_credits"),
            Self::Rejected(_) => (Hub, "translation_request_rejected"),
            Self::Unavailable(_) => (Provider, "translation_unavailable"),
            Self::Timeout => (Provider, "translation_timeout"),
            Self::Unreachable => (Provider, "translation_unreachable"),
            Self::InvalidResponse => (Provider, "translation_invalid_response"),
        };
        Fault { origin, code }
    }
}

pub trait Translator: Send + Sync + 'static {
    /// `None` when there is nothing to translate or the text is already English.
    fn to_english(
        &self,
        text: &str,
    ) -> impl Future<Output = Result<Option<String>, TranslationError>> + Send;
}
