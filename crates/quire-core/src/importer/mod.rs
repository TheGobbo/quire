pub mod budget;
pub mod combine;
pub mod markdown;
pub mod outline;
pub mod plaintext;
pub mod postprocess;
pub mod zip_io;

pub use crate::model::{MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES};
pub use combine::{
    AppendDelta, AppendOptions, CombineBundleStream, CombineMode, CombineOptions, append_into,
    combine_too_large, combine_too_many_files, merge_works, merge_works_fallible,
    open_combine_bundle_zip,
};
pub use markdown::MarkdownImporter;
pub use outline::{PreambleDecision, StructureDecision, StructurePolicy, TocResolution};
pub use plaintext::PlainTextImporter;

use std::io::{Read, Seek, SeekFrom};

use thiserror::Error;

use crate::error::{ErrorReason, SessionError};

use crate::model::Work;
use crate::pdf::is_pdf_bytes;

use budget::{ImportContentBudget, ImportWarningLog};
use zip_io::{
    MAX_IMPORT_ZIP_ENTRIES, ZipBudget, ZipContainerKind, ZipSniffError, decode_utf16_units,
    has_zip_magic, is_decodable_text_bytes, sniff_zip_container, sniff_zip_container_reader,
};

/// Object-safe `Read + Seek` supertrait for streaming large archive imports directly from disk.
pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// OLE2 Compound File Binary Format signature (legacy Word `.doc`, Excel `.xls`, etc.).
const OLE2_MAGIC: &[u8; 4] = &[0xD0, 0xCF, 0x11, 0xE0];

/// Specific cause behind [`ImportError::InvalidStructure`], allowing adapters and the Studio
/// UI to surface distinct localized causes instead of one generic structure error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportStructureReason {
    ZipEntryLimit,
    TextSizeLimit,
    EmptyFile,
    DocxStructure,
    NodeLimit,
    Other,
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImportError {
    #[error("unsupported input format: {0}")]
    UnsupportedFormat(String),
    #[error("corrupt or unreadable container: {0}")]
    InvalidArchive(String),
    #[error("invalid document structure: {message}")]
    InvalidStructure {
        reason: ImportStructureReason,
        message: String,
    },
    #[error("xml/html parse error: {0}")]
    Parse(String),
    #[error(
        "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB"
    )]
    Drm,
    #[error("{0}")]
    ContentLimit(String),
    #[error("{0}")]
    SizeLimit(String),
    #[error("{0}")]
    NoContent(String),
    #[error("{0}")]
    MissingPackage(String),
    #[error("{0}")]
    TextEncoding(String),
    #[error("xml/html parse error: {0}")]
    TagSoup(String),
}

impl ImportError {
    pub fn invalid_structure(reason: ImportStructureReason, message: impl Into<String>) -> Self {
        Self::InvalidStructure {
            reason,
            message: message.into(),
        }
    }

    /// Returns the typed structural failure reason when this error is [`Self::InvalidStructure`].
    pub const fn structure_reason(&self) -> Option<ImportStructureReason> {
        match self {
            Self::InvalidStructure { reason, .. } => Some(*reason),
            _ => None,
        }
    }

    pub const fn reason(&self) -> Option<ErrorReason> {
        Some(match self {
            Self::UnsupportedFormat(_) => ErrorReason::UnsupportedFormat,
            Self::InvalidArchive(_) => ErrorReason::CorruptContainer,
            Self::InvalidStructure { reason, .. } => match reason {
                ImportStructureReason::ZipEntryLimit | ImportStructureReason::NodeLimit => {
                    ErrorReason::ContentLimit
                }
                ImportStructureReason::TextSizeLimit => ErrorReason::ImportSizeLimit,
                ImportStructureReason::EmptyFile => ErrorReason::EmptyFile,
                ImportStructureReason::DocxStructure => ErrorReason::InvalidDocx,
                ImportStructureReason::Other => return None,
            },
            Self::Parse(_) => ErrorReason::MalformedMarkup,
            Self::Drm => ErrorReason::Drm,
            Self::ContentLimit(_) => ErrorReason::ContentLimit,
            Self::SizeLimit(_) => ErrorReason::ImportSizeLimit,
            Self::NoContent(_) => ErrorReason::NoContent,
            Self::MissingPackage(_) => ErrorReason::MissingPackage,
            Self::TextEncoding(_) => ErrorReason::InvalidTextEncoding,
            Self::TagSoup(_) => ErrorReason::HtmlTagSoup,
        })
    }
}

/// Shared budgets, optional filename hint, and typed warning log threaded through every importer.
/// Enables single-file imports and multi-file series combines to enforce one aggregate
/// content budget and one aggregate ZIP inflate budget.
pub struct ImportContext<'a> {
    pub filename: Option<&'a str>,
    pub structure_policy: StructurePolicy,
    pub content_budget: &'a mut ImportContentBudget,
    pub zip_budget: &'a mut ZipBudget,
    pub warnings: &'a mut ImportWarningLog,
}

/// Format-agnostic importer contract for literary sources (EPUB, HTML, Markdown, Plain Text, etc.).
pub trait Importer: Send + Sync {
    fn format_id(&self) -> &'static str;

    /// Lowercased file extensions handled by this importer (without leading `.`).
    /// Defaults to empty, in which case `ImporterRegistry` matches `format_id()`.
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool;

    /// Parses `bytes` under the caller's shared budgets and writes diagnostics into
    /// `ctx.warnings` (so multi-file combine can attribute and aggregate warnings across
    /// files without double-attaching).
    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError>;

    /// Streaming entrypoint over a seekable reader (e.g. `BufReader<File>` on native hosts).
    /// ZIP-backed importers (`EpubImporter`, `DocxImporter`) override this to open `ZipArchive`
    /// directly on the file without buffering the entire compressed container in RAM.
    fn import_from_reader(
        &self,
        reader: &mut dyn ReadSeek,
        len: u64,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        ctx.zip_budget.check_container_bytes(len)?;
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        let cap = usize::try_from(len)
            .unwrap_or(0)
            .min(ctx.zip_budget.max_total_bytes);
        let mut bytes = Vec::with_capacity(cap);
        let max_read = (ctx.zip_budget.max_total_bytes as u64).saturating_add(1);
        reader
            .take(max_read)
            .read_to_end(&mut bytes)
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        ctx.zip_budget.check_container_bytes(bytes.len() as u64)?;
        self.import_with_context(&bytes, ctx)
    }

    /// Convenience single-file entrypoint. Always drains `ctx.warnings` onto the returned `Work`
    /// (`structured_import_warnings` and legacy `import_warnings`) so direct `import()` callers
    /// never lose warnings.
    fn import(&self, bytes: &[u8]) -> Result<Work, ImportError> {
        self.import_with_policy(bytes, StructurePolicy::Auto)
    }

    /// Single-file entrypoint with an explicit [`StructurePolicy`].
    fn import_with_policy(
        &self,
        bytes: &[u8],
        structure_policy: StructurePolicy,
    ) -> Result<Work, ImportError> {
        let mut content_budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename: None,
            structure_policy,
            content_budget: &mut content_budget,
            zip_budget: &mut zip_budget,
            warnings: &mut warnings,
        };
        let mut work = self.import_with_context(bytes, &mut ctx)?;
        work.attach_import_warnings(warnings);
        Ok(work)
    }
}

/// Outcome of sniffing raw source bytes against [`ImporterRegistry`].
pub enum SniffedSource<'a> {
    Pdf,
    Literary(&'a dyn Importer),
}

/// Privacy-safe rejection returned when source bytes do not match any supported format.
pub struct SniffRejection {
    pub op: &'static str,
    /// `None` when no adapter phrases this case on its own.
    pub reason: Option<ErrorReason>,
    /// Filename-free message suitable for the privacy-safe trace buffer.
    pub trace_message: String,
    /// User-facing error message (may mention the provided filename).
    pub user_message: String,
}

impl SniffRejection {
    pub fn is_quire_archive(&self) -> bool {
        self.reason == Some(ErrorReason::QuireAsSource)
    }

    pub fn into_session_error(self) -> SessionError {
        match self.reason {
            Some(reason) => SessionError::Rejected {
                reason,
                message: self.user_message,
            },
            None => SessionError::InvalidInput(self.user_message),
        }
    }
}

/// Registry of pluggable literary [`Importer`]s paired with built-in pre-typeset PDF support.
///
/// Adapters (`quire-wasm`, `quire-cli`) register format crates once and delegate format sniffing
/// and dispatch to this single source of truth.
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

    /// Registers `quire-core`'s built-in text importers (`MarkdownImporter` and `PlainTextImporter`).
    pub fn with_builtin_text_importers(self) -> Self {
        self.with_importer(MarkdownImporter)
            .with_importer(PlainTextImporter)
    }

    /// Format IDs supported by this registry (registered literary formats plus built-in `"pdf"`).
    pub fn supported_formats(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.importers.iter().map(|i| i.format_id()).collect();
        out.push("pdf");
        out
    }

    fn importer_matches_ext(imp: &dyn Importer, ext: &str) -> bool {
        let exts = imp.extensions();
        if exts.is_empty() {
            imp.format_id().eq_ignore_ascii_case(ext)
        } else {
            exts.iter().any(|e| e.eq_ignore_ascii_case(ext))
        }
    }

    fn find_by_format_id(&self, format_id: &str) -> Option<&dyn Importer> {
        self.importers
            .iter()
            .find(|imp| imp.format_id().eq_ignore_ascii_case(format_id))
            .map(|imp| imp.as_ref())
    }

    fn find_by_extension(&self, ext: &str) -> Option<&dyn Importer> {
        self.importers
            .iter()
            .find(|imp| Self::importer_matches_ext(imp.as_ref(), ext))
            .map(|imp| imp.as_ref())
    }

    /// Returns the lowercased extension only when it names a format known to Quire (`"pdf"`,
    /// `"quire"`, explicitly handled unsupported containers `"doc"`, `"docm"`, `"docx"`, `"odt"`,
    /// or any registered literary importer's extension). Dotted names without a known extension
    /// (e.g. `"Report v1.2"`, `"Dr. Jekyll"`, `"scan.bin"`, `"archive.tar.gz"`) return `None` so
    /// sniffing falls back to unambiguous magic bytes.
    fn declared_extension(&self, filename: &str) -> Option<String> {
        let ext = file_extension_lower(filename)?;
        let is_known = matches!(
            ext.as_str(),
            "pdf" | "quire" | "doc" | "docm" | "docx" | "odt"
        ) || self
            .importers
            .iter()
            .any(|imp| Self::importer_matches_ext(imp.as_ref(), &ext));
        is_known.then_some(ext)
    }

    fn format_list(&self) -> String {
        let formats = self.supported_formats();
        format_extension_list(&formats)
    }

    fn manuscript_convert_hint(&self) -> &'static str {
        if self.find_by_format_id("docx").is_some() {
            ".docx, .epub, .html, or .md"
        } else {
            ".epub, .html, or .md"
        }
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

        // 0. Uniform 0-byte input rejection across all formats so WASM and Native agree.
        if bytes.is_empty() {
            let (trace_message, user_message) = match ext.as_deref() {
                Some(declared) => (
                    format!("source file named .{declared} is empty (0 bytes)"),
                    format!(
                        "file '{filename_display}' is named .{declared} and is empty (0 bytes)"
                    ),
                ),
                None => (
                    "source file is empty (0 bytes)".to_string(),
                    format!("file '{filename_display}' is empty (0 bytes)"),
                ),
            };
            return Err(SniffRejection {
                op: if ext.as_deref() == Some("pdf") {
                    "import_pdf"
                } else {
                    "import_source"
                },
                reason: Some(ErrorReason::EmptyFile),
                trace_message,
                user_message,
            });
        }

        // 1. Explicit `.quire` extension is always a project archive, never a source book.
        if ext.as_deref() == Some("quire") {
            return Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::QuireAsSource),
                trace_message: "source file named .quire is a project archive, not a source book"
                    .to_string(),
                user_message: format!(
                    "file '{filename_display}' is named .quire (project archive) and cannot be imported as a source book; open it as a project archive instead"
                ),
            });
        }

        // 2. Explicit macro-enabled `.docm` rejection.
        if ext.as_deref() == Some("docm") {
            let hint = self.manuscript_convert_hint();
            return Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::DocmUnsupported),
                trace_message: "macro-enabled .docm files are not supported for security"
                    .to_string(),
                user_message: format!(
                    "unsupported source format for '{filename_display}': macro-enabled .docm files are not supported for security; export as {hint} first"
                ),
            });
        }

        // 3. Explicit legacy binary `.doc` (extension or OLE2 magic).
        let is_ole2 = bytes.len() >= 4 && &bytes[..4] == OLE2_MAGIC;
        if ext.as_deref() == Some("doc") || is_ole2 {
            let hint = self.manuscript_convert_hint();
            return Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::DocLegacyUnsupported),
                trace_message: "legacy binary .doc format is not supported".to_string(),
                user_message: format!(
                    "unsupported source format for '{filename_display}': legacy binary .doc format is not supported; save as {hint} first"
                ),
            });
        }

        // 4. Explicit `.odt` extension rejection.
        if ext.as_deref() == Some("odt") {
            let hint = self.manuscript_convert_hint();
            return Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::OdtUnsupported),
                trace_message: "OpenDocument (.odt) format is not supported directly".to_string(),
                user_message: format!(
                    "unsupported source format for '{filename_display}': OpenDocument (.odt) files are not supported directly; export as {hint} first"
                ),
            });
        }

        // 5. PDF: explicit `.pdf` or anonymous/unrecognized extension with PDF magic.
        if ext.as_deref() == Some("pdf") {
            if is_pdf_bytes(bytes) {
                return Ok(SniffedSource::Pdf);
            }
            return Err(SniffRejection {
                op: "import_pdf",
                reason: Some(ErrorReason::PdfInvalid),
                trace_message: "source file named .pdf is not a valid PDF document".to_string(),
                user_message: format!(
                    "file '{filename_display}' is named .pdf but is not a valid PDF document"
                ),
            });
        }
        if ext.is_none() && is_pdf_bytes(bytes) {
            return Ok(SniffedSource::Pdf);
        }

        // 6. ZIP containers (strict constant-memory EOCD pre-check + zero-decompression CD scan).
        let ext_is_zip_format = matches!(ext.as_deref(), Some("epub" | "docx"));
        if has_zip_magic(bytes) || ext_is_zip_format {
            match sniff_zip_container(bytes) {
                Ok(ZipContainerKind::QuireArchive) => {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::QuireAsSource),
                        trace_message: "source ZIP is a .quire project archive, not a source book"
                            .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is a .quire project archive and cannot be imported as a source book; open it as a project archive instead"
                        ),
                    });
                }
                Ok(ZipContainerKind::OpenDocument) => {
                    let hint = self.manuscript_convert_hint();
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::OdtUnsupported),
                        trace_message: "OpenDocument (.odt) archive is not supported directly"
                            .to_string(),
                        user_message: format!(
                            "unsupported source format for '{filename_display}': OpenDocument (.odt) files are not supported directly; export as {hint} first"
                        ),
                    });
                }
                Ok(ZipContainerKind::Epub) => {
                    if matches!(ext.as_deref(), None | Some("epub"))
                        && let Some(imp) = self.find_by_format_id("epub")
                    {
                        return Ok(SniffedSource::Literary(imp));
                    }
                    if ext.as_deref() == Some("docx") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::DocxIsEpub),
                            trace_message:
                                "source file named .docx is an EPUB archive, not a Word document"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .docx but is an EPUB archive; rename it to .epub"
                            ),
                        });
                    }
                }
                Ok(ZipContainerKind::Docx) => {
                    if matches!(ext.as_deref(), None | Some("docx")) {
                        if let Some(imp) = self.find_by_format_id("docx") {
                            return Ok(SniffedSource::Literary(imp));
                        }
                        let list = self.format_list();
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::DocxNotEnabled),
                            trace_message: "Word (.docx) importer is not registered in this build"
                                .to_string(),
                            user_message: format!(
                                "unsupported source format for '{filename_display}': Word (.docx) import is not enabled in this build (supports {list}); export as .epub, .html, or .md first"
                            ),
                        });
                    }
                    if ext.as_deref() == Some("epub") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: None,
                            trace_message:
                                "source file named .epub is a Word (.docx) archive, not an EPUB"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .epub but is a Word (.docx) archive; rename it to .docx"
                            ),
                        });
                    }
                }
                Ok(ZipContainerKind::MarkdownBundle) => {
                    if ext.as_deref() == Some("epub") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::NotZip),
                            trace_message:
                                "source file named .epub is not a valid ZIP/EPUB archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                            ),
                        });
                    }
                    if ext.as_deref() == Some("docx") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::InvalidDocx),
                            trace_message:
                                "source file named .docx is not a valid Word (.docx) archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                            ),
                        });
                    }
                    if matches!(ext.as_deref(), None | Some("md" | "markdown"))
                        && let Some(imp) = self.find_by_format_id("md")
                    {
                        return Ok(SniffedSource::Literary(imp));
                    }
                    let list = self.format_list();
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::UnsupportedFormat),
                        trace_message: format!("unsupported source format (supports {list})"),
                        user_message: format!(
                            "unsupported source format for '{filename_display}' (supports {list})"
                        ),
                    });
                }
                Ok(ZipContainerKind::OtherZip) => {
                    if ext.as_deref() == Some("epub") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::NotZip),
                            trace_message:
                                "source file named .epub is not a valid ZIP/EPUB archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                            ),
                        });
                    }
                    if ext.as_deref() == Some("docx") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::InvalidDocx),
                            trace_message:
                                "source file named .docx is not a valid Word (.docx) archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                            ),
                        });
                    }
                    let list = self.format_list();
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::UnsupportedFormat),
                        trace_message: format!("unsupported source format (supports {list})"),
                        user_message: format!(
                            "unsupported source format for '{filename_display}' (supports {list})"
                        ),
                    });
                }
                Err(ZipSniffError::TooManyEntries(count)) => {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::ContentLimit),
                        trace_message: format!(
                            "ZIP archive exceeds import content limit ({count} ZIP entries; maximum {MAX_IMPORT_ZIP_ENTRIES})"
                        ),
                        user_message: format!(
                            "file '{filename_display}' exceeds import content limit ({count} ZIP entries; maximum {MAX_IMPORT_ZIP_ENTRIES}); split or simplify the archive first"
                        ),
                    });
                }
                Err(ZipSniffError::PathTooLong) => {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::ContentLimit),
                        trace_message:
                            "ZIP archive exceeds import content limit (archive entry path too long)"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' exceeds import content limit (archive entry path too long); simplify or repack the archive first"
                        ),
                    });
                }
                Err(ZipSniffError::Malformed | ZipSniffError::NotZip) => {
                    if ext.as_deref() == Some("epub") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::NotZip),
                            trace_message:
                                "source file named .epub is not a valid ZIP/EPUB archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                            ),
                        });
                    }
                    if ext.as_deref() == Some("docx") {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::InvalidDocx),
                            trace_message:
                                "source file named .docx is not a valid Word (.docx) archive"
                                    .to_string(),
                            user_message: format!(
                                "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                            ),
                        });
                    }
                    let list = self.format_list();
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::UnsupportedFormat),
                        trace_message: format!("unsupported source format (supports {list})"),
                        user_message: format!(
                            "unsupported source format for '{filename_display}' (supports {list})"
                        ),
                    });
                }
            }
        }

        // 7. Declared text / markup extensions (`.html`, `.xhtml`, `.htm`, `.md`, `.markdown`, `.txt`,
        //    or any custom registered non-ZIP importer).
        if let Some(ref declared) = ext {
            if let Some(imp) = self.find_by_extension(declared) {
                if matches!(
                    declared.as_str(),
                    "html" | "xhtml" | "htm" | "md" | "markdown" | "txt"
                ) {
                    if !is_decodable_text_bytes(bytes) || is_pdf_bytes(bytes) {
                        return Err(SniffRejection {
                            op: "import_source",
                            reason: Some(ErrorReason::InvalidTextEncoding),
                            trace_message: format!(
                                "source file named .{declared} is not valid UTF-8 or UTF-16 text"
                            ),
                            user_message: format!(
                                "file '{filename_display}' is named .{declared} but is not valid UTF-8 or UTF-16 text (binary or legacy-encoded files are not supported)"
                            ),
                        });
                    }
                    return Ok(SniffedSource::Literary(imp));
                }
                let head = &bytes[..bytes.len().min(64)];
                if let Some(name) = filename
                    && imp.can_import(name, head)
                {
                    return Ok(SniffedSource::Literary(imp));
                }
            }
        } else {
            // 8. Anonymous / unrecognized extension: sniff ONLY unambiguous markup signatures
            //    (HTML/XHTML). Never guess `.md` or `.txt` from anonymous bytes!
            if looks_like_html_bytes(bytes)
                && let Some(imp) = self.find_by_format_id("html")
            {
                return Ok(SniffedSource::Literary(imp));
            }
        }

        let list = self.format_list();
        Err(SniffRejection {
            op: "import_source",
            reason: Some(ErrorReason::UnsupportedFormat),
            trace_message: format!("unsupported source format (supports {list})"),
            user_message: format!(
                "unsupported source format for '{filename_display}' (supports {list})"
            ),
        })
    }
    /// Streaming counterpart of [`Self::sniff`] for disk-backed files: inspects only the file
    /// header (and ZIP central directory via tail seeks) without reading a 1 GiB container into
    /// memory first.
    pub fn sniff_reader(
        &self,
        filename: Option<&str>,
        reader: &mut dyn ReadSeek,
        file_len: u64,
    ) -> Result<SniffedSource<'_>, SniffRejection> {
        const HEAD_SAMPLE_BYTES: usize = 64 * 1024;
        if file_len == 0 {
            return self.sniff(filename, &[]);
        }
        let sample_len = (file_len as usize).min(HEAD_SAMPLE_BYTES);
        let mut head = vec![0u8; sample_len];
        if reader.seek(SeekFrom::Start(0)).is_err() || reader.read_exact(&mut head).is_err() {
            return self.sniff(filename, &[]);
        }
        let ext = filename.and_then(file_extension_lower);
        let filename_display = filename
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("source");
        // For non-ZIP inputs (PDF, HTML, MD, TXT, DOC, ODT, QUIRE), the 64 KiB sample suffices
        // unless a text extension needs full-file UTF-8 validation (handled inside the importer
        // after checking size limits).
        let ext_is_zip_format = matches!(ext.as_deref(), Some("epub" | "docx"));
        if has_zip_magic(&head) || ext_is_zip_format {
            // Fast-reject `.quire`, `.docm`, `.doc`, `.odt` before scanning any ZIP entries.
            if matches!(ext.as_deref(), Some("quire" | "docm" | "doc" | "odt"))
                || (head.len() >= 4 && &head[..4] == OLE2_MAGIC)
            {
                return self.sniff(filename, &head);
            }
            return self.classify_zip_sniff_result(
                filename_display,
                ext.as_deref(),
                sniff_zip_container_reader(reader, file_len),
            );
        }
        let _ = reader.seek(SeekFrom::Start(0));
        self.sniff(filename, &head)
    }

    fn classify_zip_sniff_result(
        &self,
        filename_display: &str,
        ext: Option<&str>,
        sniffed: Result<ZipContainerKind, ZipSniffError>,
    ) -> Result<SniffedSource<'_>, SniffRejection> {
        match sniffed {
            Ok(ZipContainerKind::QuireArchive) => Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::QuireAsSource),
                trace_message: "source ZIP is a .quire project archive, not a source book"
                    .to_string(),
                user_message: format!(
                    "file '{filename_display}' is a .quire project archive and cannot be imported as a source book; open it as a project archive instead"
                ),
            }),
            Ok(ZipContainerKind::OpenDocument) => {
                let hint = self.manuscript_convert_hint();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::OdtUnsupported),
                    trace_message: "OpenDocument (.odt) archive is not supported directly"
                        .to_string(),
                    user_message: format!(
                        "unsupported source format for '{filename_display}': OpenDocument (.odt) files are not supported directly; export as {hint} first"
                    ),
                })
            }
            Ok(ZipContainerKind::Epub) => {
                if matches!(ext, None | Some("epub"))
                    && let Some(imp) = self.find_by_format_id("epub")
                {
                    return Ok(SniffedSource::Literary(imp));
                }
                if ext == Some("docx") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::DocxIsEpub),
                        trace_message:
                            "source file named .docx is an EPUB archive, not a Word document"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .docx but is an EPUB archive; rename it to .epub"
                        ),
                    });
                }
                let list = self.format_list();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::UnsupportedFormat),
                    trace_message: format!("unsupported source format (supports {list})"),
                    user_message: format!(
                        "unsupported source format for '{filename_display}' (supports {list})"
                    ),
                })
            }
            Ok(ZipContainerKind::Docx) => {
                if matches!(ext, None | Some("docx")) {
                    if let Some(imp) = self.find_by_format_id("docx") {
                        return Ok(SniffedSource::Literary(imp));
                    }
                    let list = self.format_list();
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::DocxNotEnabled),
                        trace_message: "Word (.docx) importer is not registered in this build"
                            .to_string(),
                        user_message: format!(
                            "unsupported source format for '{filename_display}': Word (.docx) import is not enabled in this build (supports {list}); export as .epub, .html, or .md first"
                        ),
                    });
                }
                if ext == Some("epub") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: None,
                        trace_message:
                            "source file named .epub is a Word (.docx) archive, not an EPUB"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .epub but is a Word (.docx) archive; rename it to .docx"
                        ),
                    });
                }
                let list = self.format_list();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::UnsupportedFormat),
                    trace_message: format!("unsupported source format (supports {list})"),
                    user_message: format!(
                        "unsupported source format for '{filename_display}' (supports {list})"
                    ),
                })
            }
            Ok(ZipContainerKind::MarkdownBundle) => {
                if ext == Some("epub") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::NotZip),
                        trace_message: "source file named .epub is not a valid ZIP/EPUB archive"
                            .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                        ),
                    });
                }
                if ext == Some("docx") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::InvalidDocx),
                        trace_message:
                            "source file named .docx is not a valid Word (.docx) archive"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                        ),
                    });
                }
                if matches!(ext, None | Some("md" | "markdown"))
                    && let Some(imp) = self.find_by_format_id("md")
                {
                    return Ok(SniffedSource::Literary(imp));
                }
                let list = self.format_list();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::UnsupportedFormat),
                    trace_message: format!("unsupported source format (supports {list})"),
                    user_message: format!(
                        "unsupported source format for '{filename_display}' (supports {list})"
                    ),
                })
            }
            Ok(ZipContainerKind::OtherZip) => {
                if ext == Some("epub") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::NotZip),
                        trace_message: "source file named .epub is not a valid ZIP/EPUB archive"
                            .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                        ),
                    });
                }
                if ext == Some("docx") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::InvalidDocx),
                        trace_message:
                            "source file named .docx is not a valid Word (.docx) archive"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                        ),
                    });
                }
                let list = self.format_list();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::UnsupportedFormat),
                    trace_message: format!("unsupported source format (supports {list})"),
                    user_message: format!(
                        "unsupported source format for '{filename_display}' (supports {list})"
                    ),
                })
            }
            Err(ZipSniffError::TooManyEntries(count)) => Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::ContentLimit),
                trace_message: format!(
                    "ZIP archive exceeds import content limit ({count} ZIP entries; maximum {MAX_IMPORT_ZIP_ENTRIES})"
                ),
                user_message: format!(
                    "file '{filename_display}' exceeds import content limit ({count} ZIP entries; maximum {MAX_IMPORT_ZIP_ENTRIES}); split or simplify the archive first"
                ),
            }),
            Err(ZipSniffError::PathTooLong) => Err(SniffRejection {
                op: "import_source",
                reason: Some(ErrorReason::ContentLimit),
                trace_message:
                    "ZIP archive exceeds import content limit (archive entry path too long)"
                        .to_string(),
                user_message: format!(
                    "file '{filename_display}' exceeds import content limit (archive entry path too long); simplify or repack the archive first"
                ),
            }),
            Err(ZipSniffError::Malformed | ZipSniffError::NotZip) => {
                if ext == Some("epub") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::NotZip),
                        trace_message: "source file named .epub is not a valid ZIP/EPUB archive"
                            .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                        ),
                    });
                }
                if ext == Some("docx") {
                    return Err(SniffRejection {
                        op: "import_source",
                        reason: Some(ErrorReason::InvalidDocx),
                        trace_message:
                            "source file named .docx is not a valid Word (.docx) archive"
                                .to_string(),
                        user_message: format!(
                            "file '{filename_display}' is named .docx but is not a valid Word (.docx) archive"
                        ),
                    });
                }
                let list = self.format_list();
                Err(SniffRejection {
                    op: "import_source",
                    reason: Some(ErrorReason::UnsupportedFormat),
                    trace_message: format!("unsupported source format (supports {list})"),
                    user_message: format!(
                        "unsupported source format for '{filename_display}' (supports {list})"
                    ),
                })
            }
        }
    }
}

fn format_extension_list(formats: &[&str]) -> String {
    let exts: Vec<String> = formats.iter().map(|id| format!(".{id}")).collect();
    match exts.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} or {second}"),
        [head @ .., last] => format!("{}, or {last}", head.join(", ")),
    }
}

/// Returns `true` when `bytes` decodes cleanly as UTF-8 or UTF-16 text and opens with an
/// unambiguous HTML or XHTML document signature (`<!doctype html`, `<html`, or `<?xml` + `<html`).
pub fn looks_like_html_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty()
        || has_zip_magic(bytes)
        || is_pdf_bytes(bytes)
        || (bytes.len() >= 4 && &bytes[..4] == OLE2_MAGIC)
        || !is_decodable_text_bytes(bytes)
    {
        return false;
    }
    let decoded = if let Some(body) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let sample = &body[..body.len().min(4096) & !1];
        String::from_utf16_lossy(&decode_utf16_units(sample, false))
    } else if let Some(body) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let sample = &body[..body.len().min(4096) & !1];
        String::from_utf16_lossy(&decode_utf16_units(sample, true))
    } else {
        let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        let mut end = body.len().min(4096);
        while end > 0 && std::str::from_utf8(&body[..end]).is_err() {
            end -= 1;
        }
        std::str::from_utf8(&body[..end]).unwrap_or("").to_string()
    };

    let trimmed = decoded.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    let prefix: String = trimmed.chars().take(512).collect();
    let lower = prefix.to_ascii_lowercase();
    if lower.starts_with("<!doctype html") {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("<html")
        && rest
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_whitespace() || c == '>' || c == '/')
        && rest.contains('>')
    {
        return true;
    }
    if lower.starts_with("<?xml") {
        let wide: String = trimmed.chars().take(2048).collect();
        let wide_low = wide.to_ascii_lowercase();
        if let Some(idx) = wide_low.find("<html") {
            let after = &wide_low[idx + 5..];
            if after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_whitespace() || c == '>')
            {
                return true;
            }
        }
    }
    false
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
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    struct StubEpubImporter;

    impl Importer for StubEpubImporter {
        fn format_id(&self) -> &'static str {
            "epub"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["epub"]
        }

        fn can_import(&self, filename: &str, head: &[u8]) -> bool {
            head.starts_with(b"PK\x03\x04") && filename.to_ascii_lowercase().ends_with(".epub")
        }

        fn import_with_context(
            &self,
            _bytes: &[u8],
            _ctx: &mut ImportContext<'_>,
        ) -> Result<Work, ImportError> {
            Ok(Work::default())
        }
    }

    fn make_zip(entries: &[(&str, &[u8], zip::CompressionMethod)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            for (name, data, method) in entries {
                let opts = SimpleFileOptions::default().compression_method(*method);
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    fn stub_epub_bytes() -> Vec<u8> {
        make_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                zip::CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                b"<container/>",
                zip::CompressionMethod::Deflated,
            ),
        ])
    }

    #[test]
    fn sniff_is_symmetric_between_pdf_epub_and_quire_extensions() {
        let reg = ImporterRegistry::new().with_importer(StubEpubImporter);
        let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF";
        let epub = stub_epub_bytes();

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
            reg.sniff(Some("book.epub"), &epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        assert!(matches!(
            reg.sniff(None, &epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        assert!(matches!(
            reg.sniff(Some("uploaded"), &epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));

        // Dotted names without a declared Quire extension sniff by unambiguous magic bytes
        // and NEVER guess plain text.
        for dotted in ["Report v1.2", "Dr. Jekyll", "scan.bin", "archive.tar.gz"] {
            assert!(
                matches!(reg.sniff(Some(dotted), pdf), Ok(SniffedSource::Pdf)),
                "dotted PDF name {dotted:?} must sniff as PDF"
            );
            assert!(
                matches!(
                    reg.sniff(Some(dotted), &epub),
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

        let epub_as_pdf = match reg.sniff(Some("fake.pdf"), &epub) {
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

        // `.quire` archives are always refused on source import regardless of payload bytes,
        // and a `.quire` ZIP renamed or uploaded without `.quire` extension is also refused.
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
        let quire_zip = make_zip(&[("project.json", b"{}", zip::CompressionMethod::Stored)]);
        let hidden_quire = match reg.sniff(Some("disguised.epub"), &quire_zip) {
            Err(rej) => rej,
            Ok(_) => panic!(".quire ZIP renamed .epub must be rejected"),
        };
        assert!(hidden_quire.user_message.contains("project archive"));

        // Unrecognized extensions (when no .txt importer is registered) sniff by magic bytes.
        assert!(matches!(
            reg.sniff(Some("notes.txt"), pdf),
            Ok(SniffedSource::Pdf)
        ));
        assert!(matches!(
            reg.sniff(Some("notes.txt"), &epub),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
        ));
        let bad_txt = match reg.sniff(Some("notes.txt"), b"just plain text") {
            Err(rej) => rej,
            Ok(_) => panic!("plain text notes.txt must be rejected without txt importer"),
        };
        assert!(bad_txt.user_message.contains("unsupported source format"));
        assert!(!bad_txt.trace_message.contains("notes.txt"));
    }

    #[test]
    fn sniff_rejects_ole2_doc_docm_odt_and_formats_oxford_comma_list() {
        let reg = ImporterRegistry::new().with_importer(StubEpubImporter);

        let ole2 = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        let err_doc = reg.sniff(Some("draft.doc"), &ole2).err().unwrap();
        assert!(err_doc.user_message.contains("legacy binary .doc"));
        assert!(
            !err_doc.user_message.contains(".docx"),
            "must not recommend .docx when DocxImporter is not registered: {}",
            err_doc.user_message
        );
        let err_doc_renamed = reg.sniff(Some("draft.docx"), &ole2).err().unwrap();
        assert!(err_doc_renamed.user_message.contains("legacy binary .doc"));

        let err_docm = reg.sniff(Some("macros.docm"), b"PK\x03\x04").err().unwrap();
        assert!(err_docm.user_message.contains("macro-enabled .docm"));
        assert!(
            !err_docm.user_message.contains(".docx"),
            "must not recommend .docx when DocxImporter is not registered: {}",
            err_docm.user_message
        );

        let odt = make_zip(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.text",
                zip::CompressionMethod::Stored,
            ),
            (
                "content.xml",
                b"<office:document-content/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        let err_odt = reg.sniff(Some("book.odt"), &odt).err().unwrap();
        assert!(err_odt.user_message.contains("OpenDocument (.odt)"));
        let err_odt_anon = reg.sniff(None, &odt).err().unwrap();
        assert!(err_odt_anon.user_message.contains("OpenDocument (.odt)"));

        assert_eq!(format_extension_list(&["epub", "pdf"]), ".epub or .pdf");
        assert_eq!(
            format_extension_list(&["epub", "html", "md", "txt", "pdf"]),
            ".epub, .html, .md, .txt, or .pdf"
        );

        // Even with Markdown and PlainText registered, anonymous or unrecognized dotted names
        // (like "Report v1.2") must NEVER guess `.md` or `.txt`.
        let full_text_reg = ImporterRegistry::new()
            .with_importer(StubEpubImporter)
            .with_builtin_text_importers();
        for anon in [None, Some("Report v1.2"), Some("scan.bin")] {
            let err = full_text_reg
                .sniff(anon, b"# Heading\n\nPlain prose.")
                .err()
                .expect("anonymous/dotted name must not guess markdown or plaintext");
            assert!(err.user_message.contains("unsupported source format"));
        }
        // Valid UTF-8 and UTF-16 BOM `.md` and `.txt` dispatch cleanly; binary fails loud.
        assert!(matches!(
            full_text_reg.sniff(Some("story.md"), b"# Ch 1\n\nHi"),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "md"
        ));
        assert!(matches!(
            full_text_reg.sniff(Some("story.markdown"), b"# Ch 1\n\nHi"),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "md"
        ));
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "Hello world".encode_utf16() {
            utf16.extend_from_slice(&u.to_le_bytes());
        }
        assert!(matches!(
            full_text_reg.sniff(Some("notes.txt"), &utf16),
            Ok(SniffedSource::Literary(i)) if i.format_id() == "txt"
        ));
        let bad_bin = full_text_reg
            .sniff(Some("corrupt.txt"), b"hello\0world")
            .err()
            .expect("NUL bytes in .txt must fail loud");
        assert!(bad_bin.user_message.contains("UTF-8 or UTF-16"));

        // Empty 0-byte files across all formats report empty (0 bytes) uniformly.
        for empty_name in [
            "empty.md",
            "empty.txt",
            "empty.html",
            "empty.epub",
            "empty.docx",
            "empty.pdf",
        ] {
            let empty_err = full_text_reg
                .sniff(Some(empty_name), b"")
                .err()
                .expect("0-byte file must fail loud");
            assert!(
                empty_err.user_message.contains("empty (0 bytes)"),
                "expected empty file error for {empty_name}, got: {}",
                empty_err.user_message
            );
            assert!(!empty_err.user_message.contains("UTF-8"));
        }
        let anon_empty = full_text_reg
            .sniff(None, b"")
            .err()
            .expect("anonymous 0-byte input must fail loud");
        assert!(anon_empty.user_message.contains("empty (0 bytes)"));

        // Word (.docx) renamed .epub gets symmetric rename hint, and valid OPC .docx
        // with officeDocument outside `word/` sniffs cleanly as Docx.
        let docx_bytes = make_zip(&[
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
                zip::CompressionMethod::Deflated,
            ),
            (
                "word/document.xml",
                b"<w:document/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        let docx_as_epub = full_text_reg
            .sniff(Some("misnamed.epub"), &docx_bytes)
            .err()
            .expect(".docx renamed .epub must be rejected");
        assert!(
            docx_as_epub.user_message.contains("rename it to .docx"),
            "expected symmetric rename hint, got: {}",
            docx_as_epub.user_message
        );
        let custom_dir_docx = make_zip(&[
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/custom/dir/main.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
                zip::CompressionMethod::Deflated,
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="custom/dir/main.xml"/></Relationships>"#,
                zip::CompressionMethod::Deflated,
            ),
            (
                "custom/dir/main.xml",
                b"<w:document/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(
            sniff_zip_container(&custom_dir_docx),
            Ok(ZipContainerKind::Docx),
            "OPC .docx with officeDocument outside word/ must sniff as Docx"
        );

        // Valid EPUB with trailing NUL / CRLF / padding bytes sniffs cleanly.
        let base_epub = stub_epub_bytes();
        for suffix in [vec![0u8; 1], b"\r\n".to_vec(), vec![0u8; 512]] {
            let mut padded = base_epub.clone();
            padded.extend_from_slice(&suffix);
            assert!(
                matches!(
                    full_text_reg.sniff(Some("padded.epub"), &padded),
                    Ok(SniffedSource::Literary(i)) if i.format_id() == "epub"
                ),
                "EPUB with {} trailing bytes must sniff as EPUB",
                suffix.len()
            );
        }
    }
}
