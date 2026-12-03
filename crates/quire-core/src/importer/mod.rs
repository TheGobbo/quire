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

    /// Returns the lowercased extension only when it names a format known to Quire (`"pdf"`,
    /// `"quire"`, or any registered literary importer's `format_id`). Dotted names without a
    /// known extension (e.g. `"Report v1.2"`, `"Dr. Jekyll"`, `"scan.bin"`, `"archive.tar.gz"`)
    /// return `None` so sniffing falls back to magic bytes.
    fn declared_extension(&self, filename: &str) -> Option<String> {
        let ext = file_extension_lower(filename)?;
        let is_known = ext == "pdf"
            || ext == "quire"
            || self
                .importers
                .iter()
                .any(|imp| imp.format_id().eq_ignore_ascii_case(&ext));
        is_known.then_some(ext)
    }

    /// Finds the first registered literary importer matching `filename` (or a default
    /// `book.<format_id>` probe when `filename` is `None` or has no declared Quire format
    /// extension, e.g. anonymous `base64_data` or `"Report v1.2"`) and the leading magic bytes
    /// `head`.
    pub fn find_literary_importer(
        &self,
        filename: Option<&str>,
        head: &[u8],
    ) -> Option<&dyn Importer> {
        let has_declared_ext = filename.and_then(|n| self.declared_extension(n)).is_some();
        self.importers
            .iter()
            .find(|imp| match filename {
                Some(name) if has_declared_ext => imp.can_import(name, head),
                _ => {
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
        let ext = filename.and_then(|n| self.declared_extension(n));
        let filename_display = filename.unwrap_or("uploaded file");

        if ext.as_deref() == Some("quire") {
            return Err(SniffRejection {
                op: "import_source",
                trace_message: "source file named .quire is a project archive, not a source book"
                    .to_string(),
                user_message: format!(
                    "file '{filename_display}' is named .quire (project archive) and cannot be imported as a source book; open it as a project archive instead"
                ),
            });
        }

        if is_pdf_bytes(bytes) && matches!(ext.as_deref(), None | Some("pdf")) {
            return Ok(SniffedSource::Pdf);
        }
        let head = &bytes[..bytes.len().min(64)];
        if let Some(imp) = self.find_literary_importer(filename, head) {
            return Ok(SniffedSource::Literary(imp));
        }

        let (op, trace_message, user_message) = if ext.as_deref() == Some("pdf") {
            (
                "import_pdf",
                "source file named .pdf is not a valid PDF document".to_string(),
                format!("file '{filename_display}' is named .pdf but is not a valid PDF document"),
            )
        } else if ext.as_deref() == Some("epub") {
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

fn file_extension_lower(filename: &str) -> Option<String> {
    let base = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    let (_, ext) = base.rsplit_once('.')?;
    (!ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubEpubImporter;

    impl Importer for StubEpubImporter {
        fn format_id(&self) -> &'static str {
            "epub"
        }

        fn can_import(&self, filename: &str, head: &[u8]) -> bool {
            head.starts_with(b"PK\x03\x04") && filename.to_ascii_lowercase().ends_with(".epub")
        }

        fn import(&self, _bytes: &[u8]) -> Result<Work, ImportError> {
            Ok(Work::default())
        }
    }

    #[test]
    fn sniff_is_symmetric_between_pdf_epub_and_quire_extensions() {
        let reg = ImporterRegistry::new().with_importer(StubEpubImporter);
        let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF";
        let epub = b"PK\x03\x04\x14\x00\x00\x00mimetypeapplication/epub+zip";

        // Matching extension or anonymous / extensionless uploads sniff by magic bytes.
        assert!(matches!(
            reg.sniff(Some("book.pdf"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(
            reg.sniff(Some("BOOK.PDF"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(reg.sniff(None, pdf), Ok(SniffedSource::Pdf)));
        assert!(matches!(
            reg.sniff(Some("uploaded"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(
            reg.sniff(Some("dir.with.dot/uploaded"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(
            reg.sniff(Some("book.epub"), epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        assert!(matches!(
            reg.sniff(None, epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        assert!(matches!(
            reg.sniff(Some("uploaded"), epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));

        // Dotted names without a declared Quire extension (.pdf / .epub / .quire) sniff by magic bytes.
        for dotted in ["Report v1.2", "Dr. Jekyll", "scan.bin", "archive.tar.gz"] {
            assert!(
                matches!(reg.sniff(Some(dotted), pdf), Ok(SniffedSource::Pdf)),
                "dotted PDF name {dotted:?} must sniff as PDF"
            );
            assert!(
                matches!(
                    reg.sniff(Some(dotted), epub),
                    Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
                ),
                "dotted EPUB name {dotted:?} must sniff as EPUB"
            );
            let bad = match reg.sniff(Some(dotted), b"plain text garbage") {
                Err(rej) => rej,
                Ok(_) => panic!("garbage bytes with dotted name {dotted:?} must be rejected"),
            };
            assert!(bad.user_message.contains("unsupported source format"));
            assert!(!bad.trace_message.contains(dotted));
        }

        // Mismatched extensions are rejected symmetrically in both directions.
        let pdf_as_epub = match reg.sniff(Some("fake.epub"), pdf) {
            Err(rej) => rej,
            Ok(_) => panic!("PDF renamed .epub must be rejected"),
        };
        assert!(pdf_as_epub.user_message.contains("named .epub"));
        assert!(
            pdf_as_epub
                .user_message
                .contains("not a valid ZIP/EPUB archive")
        );
        assert!(!pdf_as_epub.trace_message.contains("fake"));

        let epub_as_pdf = match reg.sniff(Some("fake.pdf"), epub) {
            Err(rej) => rej,
            Ok(_) => panic!("EPUB renamed .pdf must be rejected"),
        };
        assert!(epub_as_pdf.user_message.contains("named .pdf"));
        assert!(
            epub_as_pdf
                .user_message
                .contains("not a valid PDF document")
        );
        assert!(!epub_as_pdf.trace_message.contains("fake"));

        // `.quire` archives are always refused on source import regardless of payload bytes.
        for payload in [pdf.as_slice(), epub.as_slice(), b"garbage".as_slice()] {
            let as_quire = match reg.sniff(Some("fake.quire"), payload) {
                Err(rej) => rej,
                Ok(_) => panic!(".quire file must be rejected by source sniff"),
            };
            assert!(as_quire.user_message.contains("named .quire"));
            assert!(as_quire.user_message.contains("project archive"));
            assert!(!as_quire.user_message.contains("load_project_archive"));
            assert!(!as_quire.trace_message.contains("fake"));
        }

        // Unrecognized extensions (e.g. .txt) sniff by magic bytes symmetrically and reject
        // non-matching payloads with a privacy-safe trace message.
        assert!(matches!(
            reg.sniff(Some("notes.txt"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(
            reg.sniff(Some("notes.txt"), epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        let bad_txt = match reg.sniff(Some("notes.txt"), b"just plain text") {
            Err(rej) => rej,
            Ok(_) => panic!("plain text notes.txt must be rejected"),
        };
        assert!(bad_txt.user_message.contains("unsupported source format"));
        assert!(!bad_txt.trace_message.contains("notes.txt"));
    }
}
