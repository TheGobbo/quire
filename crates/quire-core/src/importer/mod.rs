pub mod postprocess;

use thiserror::Error;

use crate::model::Work;
use crate::pdf::is_pdf_bytes;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImportError {
    #[error("unsupported input format: {0}")]
    UnsupportedFormat(String),
    #[error("corrupt or unreadable container: {0}")]
    InvalidArchive(String),
    #[error("invalid document structure: {0}")]
    InvalidStructure(String),
    #[error("xml/html parse error: {0}")]
    Parse(String),
}

/// Format-agnostic importer contract for literary sources (EPUB, Markdown, DOCX, etc.).
/// `quire-core` has zero dependency on EPUB or any other format-specific crate.
pub trait Importer: Send + Sync {
    fn format_id(&self) -> &'static str;
    fn can_import(&self, filename: &str, head: &[u8]) -> bool;
    fn import(&self, bytes: &[u8]) -> Result<Work, ImportError>;
}

/// Outcome of sniffing raw source bytes against [`ImporterRegistry`].
pub enum SniffedSource<'a> {
    Pdf,
    Literary(&'a dyn Importer),
}

/// Privacy-safe rejection returned when source bytes do not match any supported format.
pub struct SniffRejection {
    pub op: &'static str,
    /// Filename-free message suitable for the privacy-safe trace buffer.
    pub trace_message: String,
    /// User-facing error message (may mention the provided filename).
    pub user_message: String,
}

/// Registry of pluggable literary [`Importer`]s paired with built-in pre-typeset PDF support.
///
/// Adapters (`quire-wasm`, `quire-cli`) register format crates once (e.g. `EpubImporter`) and
/// delegate format sniffing and dispatch to this single source of truth.
#[derive(Default)]
pub struct ImporterRegistry {
    importers: Vec<Box<dyn Importer>>,
}

impl ImporterRegistry {
    pub fn new() -> Self {
        Self {
            importers: Vec::new(),
        }
    }

    pub fn with_importer(mut self, importer: impl Importer + 'static) -> Self {
        self.register(importer);
        self
    }

    pub fn register(&mut self, importer: impl Importer + 'static) {
        self.importers.push(Box::new(importer));
    }

    /// Format IDs supported by this registry (registered literary formats plus built-in `"pdf"`).
    pub fn supported_formats(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.importers.iter().map(|i| i.format_id()).collect();
        out.push("pdf");
        out
    }

    /// Finds the first registered literary importer matching `filename` (or a default
    /// `book.<format_id>` probe when `filename` is `None`, e.g. anonymous `base64_data`)
    /// and the leading magic bytes `head`.
    pub fn find_literary_importer(
        &self,
        filename: Option<&str>,
        head: &[u8],
    ) -> Option<&dyn Importer> {
        self.importers
            .iter()
            .find(|imp| match filename {
                Some(name) => imp.can_import(name, head),
                None => {
                    let probe = format!("book.{}", imp.format_id());
                    imp.can_import(&probe, head)
                }
            })
            .map(|imp| imp.as_ref())
    }

    /// Sniffs `bytes` (and optional `filename`) into either a pre-typeset PDF or a registered
    /// literary importer, producing separate privacy-safe trace and user-facing rejection messages.
    pub fn sniff<'a>(
        &'a self,
        filename: Option<&str>,
        bytes: &[u8],
    ) -> Result<SniffedSource<'a>, SniffRejection> {
        if is_pdf_bytes(bytes) {
            return Ok(SniffedSource::Pdf);
        }
        let head = &bytes[..bytes.len().min(64)];
        if let Some(imp) = self.find_literary_importer(filename, head) {
            return Ok(SniffedSource::Literary(imp));
        }

        let lower = filename.map(str::to_ascii_lowercase).unwrap_or_default();
        let filename_display = filename.unwrap_or("uploaded file");
        let (op, trace_message, user_message) = if lower.ends_with(".pdf") {
            (
                "import_pdf",
                "source file named .pdf is not a valid PDF document".to_string(),
                format!("file '{filename_display}' is named .pdf but is not a valid PDF document"),
            )
        } else if lower.ends_with(".epub") {
            (
                "import_source",
                "source file named .epub is not a valid ZIP/EPUB archive".to_string(),
                format!(
                    "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                ),
            )
        } else {
            let exts: Vec<String> = self
                .supported_formats()
                .into_iter()
                .map(|id| format!(".{id}"))
                .collect();
            let list = exts.join(" and ");
            (
                "import_source",
                format!("unsupported source format (supports {list})"),
                format!("unsupported source format for '{filename_display}' (supports {list})"),
            )
        };
        Err(SniffRejection {
            op,
            trace_message,
            user_message,
        })
    }
}
