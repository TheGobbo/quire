//! Inert stand-in for `two-face` 0.4.5, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep about 1 MiB of bundled syntax dumps out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `typst-library` 0.15.1, `src/text/raw.rs:1064`, which builds the
//!   `RAW_SYNTAXES` set used only to highlight Typst `raw` blocks.
//! - Why inert in Quire: the core never emits `raw` (preformatted and code text is set as plain
//!   text runs), and an empty set makes every language lookup miss, so Typst takes its
//!   unhighlighted path.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops `two-face`. If Typst moves to another `two-face` version, the `Cargo.lock`
//!   ratchet below fails: set the version in `Cargo.toml` to match and re-check the call site.
#![forbid(unsafe_code)]

pub mod syntax {
    use syntect::parsing::SyntaxSet;

    /// Returns an empty syntax set in place of the bundled `bat` syntaxes.
    pub fn extra_no_newlines() -> SyntaxSet {
        SyntaxSet::default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn syntax_lookups_miss_so_typst_skips_highlighting() {
        let set = crate::syntax::extra_no_newlines();
        assert!(set.syntaxes().is_empty());
        assert!(set.find_syntax_by_token("rust").is_none());
    }

    #[test]
    fn cargo_lock_resolves_two_face_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"two-face\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no two-face entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves two-face from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/two-face no longer applies (Cargo only warns). Set the stub version \
                 to the one typst-library now requires and re-check its call site, or delete the \
                 stub and its patch entry if Typst can now drop two-face by feature flag:\n{entry}"
            );
        }
    }
}
