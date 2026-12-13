//! Inert stand-in for `hayro-svg` 0.7.0, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep PDF-to-SVG conversion and `hayro-interpret` out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `typst-svg` 0.15.1, `src/image.rs:178`, which converts embedded PDF
//!   images to SVG strings for SVG preview export. It is the only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never embeds PDF files as Typst `#image` elements. Ignoring
//!   `interpreter_settings` and returning an empty string also lets LTO drop the 14 Foxit `.pfb`
//!   fallback fonts referenced only by `typst-svg`'s font resolver closure.
//! - Removal condition: delete this crate and its patch entry when `typst-svg` exposes a feature
//!   flag that drops PDF image rendering. If `typst-svg` moves to another `hayro-svg` version, the
//!   `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check the
//!   call site.
#![forbid(unsafe_code)]

use hayro::hayro_interpret::InterpreterSettings;
use hayro_syntax::page::Page;

/// Inert render cache.
#[derive(Debug, Default, Clone)]
pub struct RenderCache;

impl RenderCache {
    pub fn new() -> Self {
        Self
    }
}

/// SVG render settings accepted by [`convert`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SvgRenderSettings {
    pub bg_color: [u8; 4],
}

/// Returns an empty SVG string without invoking the PDF interpreter or font resolver.
pub fn convert(
    _page: &Page<'_>,
    _cache: &RenderCache,
    _interpreter_settings: &InterpreterSettings,
    _render_settings: &SvgRenderSettings,
) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn convert_returns_empty_string_without_invoking_resolver() {
        let page = Page::default();
        let cache = RenderCache::new();
        let settings = InterpreterSettings {
            font_resolver: Arc::new(|_| panic!("stub convert must not invoke font_resolver")),
            cmap_resolver: Arc::new(|_| None),
            warning_sink: Arc::new(|_| {}),
            render_annotations: false,
        };
        let svg = convert(
            &page,
            &cache,
            &settings,
            &SvgRenderSettings {
                bg_color: [0, 0, 0, 0],
            },
        );
        assert!(svg.is_empty());
    }

    #[test]
    fn cargo_lock_resolves_hayro_svg_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"hayro-svg\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no hayro-svg entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves hayro-svg from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/hayro-svg no longer applies (Cargo only warns). Set the stub \
                 version to the one typst-svg now requires and re-check its call site, or delete \
                 the stub and its patch entry if typst-svg can now drop hayro-svg by feature \
                 flag:\n{entry}"
            );
        }
    }
}
