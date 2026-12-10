//! Inert stand-in for `icu_collator` 2.4.0, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep `icu_collator_data` (about 1 MiB of collation tables) out of
//! `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `hayagriva` 0.10.1, `src/csl/sort.rs:25-27`, which sorts CSL
//!   bibliography entries by locale. It is the only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never emits a Typst bibliography, so the sort never runs.
//!   If it did, this stub compares by `str::cmp`, the same fallback hayagriva uses for a locale
//!   it cannot parse.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops bibliography support. If hayagriva moves to another `icu_collator` version, the
//!   `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check the
//!   call site.
#![forbid(unsafe_code)]

use core::cmp::Ordering;
use core::convert::Infallible;

use icu_locale_core::Locale;

pub mod options {
    /// Accepted and ignored.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct CollatorOptions;
}

/// Accepted and ignored.
#[derive(Clone, Copy, Debug, Default)]
pub struct CollatorPreferences;

impl From<Locale> for CollatorPreferences {
    fn from(_: Locale) -> Self {
        Self
    }
}

/// Compares strings by code point instead of by locale rules.
#[derive(Clone, Copy, Debug)]
pub struct Collator;

impl Collator {
    pub fn try_new(
        _prefs: CollatorPreferences,
        _options: options::CollatorOptions,
    ) -> Result<Self, Infallible> {
        Ok(Self)
    }

    pub fn compare(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_matches_code_point_order() {
        let locale: Locale = "de-DE".parse().expect("valid locale");
        let collator =
            Collator::try_new(locale.into(), options::CollatorOptions).expect("infallible");
        for (left, right) in [("a", "b"), ("b", "a"), ("ä", "b"), ("same", "same")] {
            assert_eq!(collator.compare(left, right), left.cmp(right));
        }
    }

    #[test]
    fn cargo_lock_resolves_icu_collator_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"icu_collator\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no icu_collator entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves icu_collator from a registry, so the [patch.crates-io] stub \
                 in crates/stubs/icu-collator no longer applies (Cargo only warns). Set the stub \
                 version to the one hayagriva now requires and re-check its call site, or delete \
                 the stub and its patch entry if Typst can now drop hayagriva by feature flag:\n\
                 {entry}"
            );
        }
    }
}
