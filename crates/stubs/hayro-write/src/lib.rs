//! Inert stand-in for `hayro-write` 0.7.0, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep PDF page rewriting out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `krilla` 0.8.2, `src/pdf.rs` (enabled by `typst-pdf`'s `pdf` feature).
//!   It is the only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never embeds PDF files as Typst `#image` elements, so `krilla`
//!   never serializes embedded PDFs. This crate re-exports `hayro_syntax` so `krilla::pdf::Pdf`
//!   and `typst_library`'s `hayro_syntax::Pdf` stay the identical type.
//! - Removal condition: delete this crate and its patch entry when `typst-pdf` exposes a feature
//!   flag that disables `krilla/pdf`. If `krilla` moves to another `hayro-write` version, the
//!   `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check the
//!   call site.
#![forbid(unsafe_code)]

pub use hayro_syntax;
use pdf_writer::{Chunk, Ref, Settings, writers::Group};

/// Page or XObject extraction request passed by `krilla`.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ExtractionQuery {
    page_index: usize,
}

impl ExtractionQuery {
    pub fn new_page(page_index: usize) -> Self {
        Self { page_index }
    }

    pub fn new_xobject(page_index: usize) -> Self {
        Self { page_index }
    }
}

/// Error returned when extracting pages from an embedded PDF.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ExtractionError {
    InvalidPageIndex(usize),
}

/// Output container expected by `krilla`'s PDF serializer.
pub struct ExtractionResult {
    pub chunk: Chunk,
    pub root_refs: Vec<Result<Ref, ExtractionError>>,
    pub page_tree_parent_ref: Ref,
}

/// Always fails with [`ExtractionError::InvalidPageIndex`] since embedded PDFs are unsupported.
pub fn extract<'a, G>(
    _pdf: &hayro_syntax::Pdf,
    _new_ref: Box<dyn FnMut() -> Ref + 'a>,
    _chunk_settings: Settings,
    _write_xobject_group_cs: G,
    queries: &[ExtractionQuery],
) -> Result<ExtractionResult, ExtractionError>
where
    G: for<'b> FnMut(&mut Group<'b>),
{
    Err(ExtractionError::InvalidPageIndex(
        queries.first().map_or(0, |q| q.page_index),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexported_hayro_syntax_rejects_pdfs_and_queries_capture_page_index() {
        assert!(matches!(
            hayro_syntax::Pdf::new(Vec::new()),
            Err(hayro_syntax::LoadPdfError::Invalid)
        ));
        assert_eq!(ExtractionQuery::new_page(2).page_index, 2);
        assert_eq!(ExtractionQuery::new_xobject(4).page_index, 4);
    }

    #[test]
    fn cargo_lock_resolves_hayro_write_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"hayro-write\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no hayro-write entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves hayro-write from a registry, so the [patch.crates-io] stub \
                 in crates/stubs/hayro-write no longer applies (Cargo only warns). Set the stub \
                 version to the one krilla now requires and re-check its call site, or delete the \
                 stub and its patch entry if typst-pdf can now drop krilla/pdf by feature flag:\n\
                 {entry}"
            );
        }
    }
}
