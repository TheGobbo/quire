//! Inert stand-in for `hayro` 0.7.1, wired through `[patch.crates-io]` in the root `Cargo.toml`
//! to keep `hayro-interpret`, `vello_cpu`, and `pic-scale` out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `typst-svg` 0.15.1, `src/image.rs`, which constructs
//!   `hayro::hayro_interpret::InterpreterSettings` before calling `hayro_svg::convert`. It is the
//!   only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never embeds PDF files as Typst `#image` elements, so
//!   `pdf_to_svg` never runs.
//! - Removal condition: delete this crate and its patch entry when `typst-svg` exposes a feature
//!   flag that drops PDF image rendering. If `typst-svg` moves to another `hayro` version, the
//!   `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check the
//!   call site.
#![forbid(unsafe_code)]

pub mod hayro_interpret {
    use std::sync::Arc;

    pub mod font {
        use std::sync::Arc;

        /// Byte buffer alias matching `hayro-interpret`'s font resolver contract.
        pub type FontData = Arc<dyn AsRef<[u8]> + Send + Sync>;

        /// The 14 standard PDF Type 1 fonts matched by `typst-svg`.
        #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
        pub enum StandardFont {
            Helvetica,
            HelveticaBold,
            HelveticaOblique,
            HelveticaBoldOblique,
            Courier,
            CourierBold,
            CourierOblique,
            CourierBoldOblique,
            TimesRoman,
            TimesBold,
            TimesItalic,
            TimesBoldItalic,
            ZapfDingBats,
            Symbol,
        }

        /// Inert fallback font query.
        #[derive(Debug, Copy, Clone, Default)]
        pub struct FallbackFontQuery;

        impl FallbackFontQuery {
            pub fn pick_standard_font(&self) -> StandardFont {
                StandardFont::Helvetica
            }
        }

        /// Font lookup variants matched by `typst-svg`'s font resolver closure.
        #[derive(Debug, Copy, Clone)]
        pub enum FontQuery {
            Standard(StandardFont),
            Fallback(FallbackFontQuery),
        }
    }

    pub type FontResolverFn =
        Arc<dyn Fn(&font::FontQuery) -> Option<(font::FontData, u32)> + Send + Sync>;
    pub type CMapResolverFn = Arc<dyn Fn(()) -> Option<&'static [u8]> + Send + Sync>;
    pub type WarningSinkFn = Arc<dyn Fn(()) + Send + Sync>;

    /// Inert interpreter settings accepted by `hayro_svg::convert`.
    #[derive(Clone)]
    pub struct InterpreterSettings {
        pub font_resolver: FontResolverFn,
        pub cmap_resolver: CMapResolverFn,
        pub warning_sink: WarningSinkFn,
        pub render_annotations: bool,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::hayro_interpret::InterpreterSettings;
    use crate::hayro_interpret::font::{FallbackFontQuery, FontQuery, StandardFont};

    #[test]
    fn fallback_font_query_picks_standard_font_and_settings_construct() {
        assert_eq!(
            FallbackFontQuery.pick_standard_font(),
            StandardFont::Helvetica
        );
        let settings = InterpreterSettings {
            font_resolver: Arc::new(|query| match query {
                FontQuery::Standard(_) | FontQuery::Fallback(_) => None,
            }),
            cmap_resolver: Arc::new(|_| None),
            warning_sink: Arc::new(|_| {}),
            render_annotations: false,
        };
        assert!(!settings.render_annotations);
        assert!((settings.font_resolver)(&FontQuery::Standard(StandardFont::Helvetica)).is_none());
    }

    #[test]
    fn cargo_lock_resolves_hayro_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"hayro\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no hayro entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves hayro from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/hayro no longer applies (Cargo only warns). Set the stub version to \
                 the one typst-svg now requires and re-check its call site, or delete the stub and \
                 its patch entry if typst-svg can now drop hayro by feature flag:\n{entry}"
            );
        }
    }
}
