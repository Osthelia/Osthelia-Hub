// Osthelia-Hub — notifications/auth
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Service keys, compared in constant time.

use std::fmt;

use subtle::ConstantTimeEq;

/// API keys of the calling services.
pub struct ServiceKeys(Vec<(String, String)>);

impl fmt::Debug for ServiceKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServiceKeys(..)")
    }
}

impl FromIterator<(String, String)> for ServiceKeys {
    /// Takes `(service, key)` pairs.
    fn from_iter<I: IntoIterator<Item = (String, String)>>(pairs: I) -> Self {
        Self(pairs.into_iter().collect())
    }
}

impl ServiceKeys {
    /// Name of the service whose key is in the `Authorization` header.
    pub(crate) fn resolve(&self, header: Option<&str>) -> Option<&str> {
        let key = header?.strip_prefix("Bearer ")?.trim();
        if key.is_empty() {
            return None;
        }
        // Every key is compared, so timing does not reveal which one matched.
        self.0.iter().fold(None, |found, (service, expected)| {
            if bool::from(key.as_bytes().ct_eq(expected.as_bytes())) {
                Some(service.as_str())
            } else {
                found
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_exact_bearer_keys() {
        let keys: ServiceKeys = [("gc-stats", "secret"), ("empty", "")]
            .map(|(s, k)| (s.to_owned(), k.to_owned()))
            .into_iter()
            .collect();
        assert_eq!(keys.resolve(Some("Bearer secret")), Some("gc-stats"));
        assert_eq!(keys.resolve(Some("Bearer  secret ")), Some("gc-stats"));
        for header in [
            None,
            Some(""),
            Some("secret"),
            Some("bearer secret"),
            Some("Bearer "),
            Some("Bearer secre"),
            Some("Bearer secrets"),
        ] {
            assert_eq!(keys.resolve(header), None);
        }
    }
}
