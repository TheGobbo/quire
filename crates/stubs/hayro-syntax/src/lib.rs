//! Inert stand-in for `hayro-syntax` 0.7.2, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep PDF image parsing and its codecs (`hayro-jbig2`, `hayro-jpeg2000`,
//! `hayro-ccitt`) out of `quire_wasm_bg.wasm`.
//!
//! - Upstream call sites: `typst-library` 0.15.1 (`src/visualize/image/{mod.rs,pdf.rs}`) and
//!   `krilla` 0.8.2 (`src/pdf.rs`, via `hayro_write::hayro_syntax`).
//! - Why inert in Quire: the core never embeds PDF files via Typst `#image` (PDF inputs bypass
//!   Typst and go straight to `lopdf` imposition). `Pdf::new` always returns `LoadPdfError::Invalid`,
//!   and making `Pdf` uninhabited lets LTO drop unreachable PDF-image rendering paths and fallback
//!   fonts.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops PDF image embedding. If Typst or `krilla` moves to another `hayro-syntax` version,
//!   the `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check
//!   its call sites.
#![forbid(unsafe_code)]

use std::convert::Infallible;
use std::sync::Arc;

/// Byte buffer wrapper accepted by [`Pdf::new`].
#[derive(Clone)]
pub struct PdfData(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl AsRef<[u8]> for PdfData {
    fn as_ref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

impl<T: AsRef<[u8]> + Send + Sync + 'static> From<Arc<T>> for PdfData {
    fn from(data: Arc<T>) -> Self {
        Self(data)
    }
}

impl From<Vec<u8>> for PdfData {
    fn from(data: Vec<u8>) -> Self {
        Self(Arc::new(data))
    }
}

/// PDF header version tags matched by `krilla`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum PdfVersion {
    Pdf10,
    Pdf11,
    Pdf12,
    Pdf13,
    Pdf14,
    Pdf15,
    Pdf16,
    Pdf17,
    Pdf20,
}

/// Encryption error payload for [`LoadPdfError::Decryption`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct DecryptionError;

/// Error returned when loading a PDF document.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LoadPdfError {
    Decryption(DecryptionError),
    Invalid,
}

/// Inert cross-reference table stand-in.
#[derive(Debug, Copy, Clone, Default)]
pub struct XRef;

impl XRef {
    pub fn has_optional_content_groups(&self) -> bool {
        false
    }
}

pub mod page {
    use std::marker::PhantomData;

    /// Inert PDF page descriptor.
    #[derive(Debug, Copy, Clone, Default)]
    pub struct Page<'a>(PhantomData<&'a ()>);

    impl Page<'_> {
        pub fn render_dimensions(&self) -> (f32, f32) {
            (0.0, 0.0)
        }
    }
}

/// Uninhabited PDF document handle; [`Pdf::new`] always returns [`LoadPdfError::Invalid`].
pub struct Pdf {
    uninhabited: Infallible,
}

impl Pdf {
    pub fn new(_data: impl Into<PdfData>) -> Result<Self, LoadPdfError> {
        Err(LoadPdfError::Invalid)
    }

    pub fn data(&self) -> &PdfData {
        match self.uninhabited {}
    }

    pub fn pages(&self) -> &[page::Page<'_>] {
        match self.uninhabited {}
    }

    pub fn version(&self) -> PdfVersion {
        match self.uninhabited {}
    }

    pub fn xref(&self) -> &XRef {
        match self.uninhabited {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_new_rejects_input_as_invalid() {
        let data = Arc::new(b"%PDF-1.7\n".to_vec());
        let wrapped = PdfData::from(data.clone());
        assert_eq!(wrapped.as_ref(), b"%PDF-1.7\n");
        assert!(matches!(Pdf::new(data), Err(LoadPdfError::Invalid)));
        assert!(!XRef.has_optional_content_groups());
        assert_eq!(page::Page::default().render_dimensions(), (0.0, 0.0));
    }

    #[test]
    fn cargo_lock_resolves_hayro_syntax_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"hayro-syntax\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no hayro-syntax entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves hayro-syntax from a registry, so the [patch.crates-io] stub \
                 in crates/stubs/hayro-syntax no longer applies (Cargo only warns). Set the stub \
                 version to the one typst-library now requires and re-check its call sites, or \
                 delete the stub and its patch entry if Typst can now drop PDF image support by \
                 feature flag:\n{entry}"
            );
        }
    }
}
