use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::archive::ArchiveError;
use crate::importer::ImportError;
use crate::impose::ImposeError;
use crate::typeset::TypesetError;

/// Stable machine-readable error taxonomy exposed across MCP and HTTP boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NoProject,
    VolumeNotFound,
    NodeNotFound,
    AssetNotFound,
    AssetExists,
    EmptyVolume,
    VolumeTooLarge,
    NothingToUndo,
    NothingToRedo,
    UnsupportedForPdf,
    InvalidInput,
    PlainNewlineUnsupported,
    ProjectArchiveFull,
    StalePreview,
    ImportFailed,
    PdfImportFailed,
    TypesetFailed,
    ImposeFailed,
    ArchiveFailed,
}

impl ErrorCode {
    /// Returns the canonical `snake_case` wire string matching `serde` serialization.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoProject => "no_project",
            Self::VolumeNotFound => "volume_not_found",
            Self::NodeNotFound => "node_not_found",
            Self::AssetNotFound => "asset_not_found",
            Self::AssetExists => "asset_exists",
            Self::EmptyVolume => "empty_volume",
            Self::VolumeTooLarge => "volume_too_large",
            Self::NothingToUndo => "nothing_to_undo",
            Self::NothingToRedo => "nothing_to_redo",
            Self::UnsupportedForPdf => "unsupported_for_pdf",
            Self::InvalidInput => "invalid_input",
            Self::PlainNewlineUnsupported => "plain_newline_unsupported",
            Self::ProjectArchiveFull => "project_archive_full",
            Self::StalePreview => "stale_preview",
            Self::ImportFailed => "import_failed",
            Self::PdfImportFailed => "pdf_import_failed",
            Self::TypesetFailed => "typeset_failed",
            Self::ImposeFailed => "impose_failed",
            Self::ArchiveFailed => "archive_failed",
        }
    }
}

/// Structured counts returned when a single volume exceeds the active compile guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct OversizeErrorDetails {
    pub volume_id: u32,
    pub words: usize,
    pub estimated_pages: usize,
    pub max_words: usize,
    pub max_pages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub table_cells: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub max_table_cells: Option<usize>,
}

/// Structured detail for an inline markup parse error (`ErrorReason::InvalidInlineMarkup`)
/// so adapters can localize markup feedback without regex-parsing English error text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkupErrorDetail {
    UnsupportedAlias { tag: String, canonical: String },
    UnsupportedTag { tag: String },
    TagAttributes { tag: String },
    MismatchedClose { found: String, expected: String },
    ClosingBr,
    UnexpectedClose { tag: String },
    SelfClosing { tag: String },
    UnclosedTag { tag: String, expected: String },
    NestedFootnote,
    EmptyTag { tag: String },
    NestedInPlainTag { tag: String },
    RtOutsideRuby,
    RubyFormat,
    UnescapedLt,
    MalformedClose { tag: String },
    InvalidEntity { entity: String },
    NestingTooDeep { max: usize },
    TooLarge,
    NulByte,
}

/// Specific cause behind an [`ErrorCode`], for adapters that phrase each cause of one code
/// differently. `code` stays the stable family; `reason` is absent when the code says it all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ErrorReason {
    EmptyFile,
    QuireAsSource,
    DocmUnsupported,
    DocLegacyUnsupported,
    OdtUnsupported,
    DocxNotEnabled,
    DocxIsEpub,
    InvalidDocx,
    InvalidTextEncoding,
    HtmlTagSoup,
    UnsupportedFormat,
    NotZip,
    Drm,
    ContentLimit,
    ImportSizeLimit,
    MissingPackage,
    NoContent,
    MalformedMarkup,
    CorruptContainer,
    CombineTooManyFiles,
    CombineTooLarge,
    CombinePdfOrQuire,
    AppendPdfOrQuire,
    ReplacePdfOrQuire,
    ReplacementExpired,
    MissingBookTitle,
    PdfInvalid,
    PdfEncrypted,
    PdfEmpty,
    PdfTooLarge,
    PdfPageTreeLimit,
    PdfPageContentLimit,
    MissingManifest,
    UnsupportedVersion,
    MissingAsset,
    ArchiveSizeLimit,
    UnsafePath,
    BadManifest,
    CorruptZip,
    InvalidStructure,
    InvalidSettings,
    InvalidPageRange,
    TooManySelectedPages,
    /// The `!` entries of a page range leave no page to impose.
    EmptyPageRange,
    NoFonts,
    InvalidImposeOption,
    ImageTooLarge,
    ImagePixelLimit,
    PageHidden,
    WouldEmptyBook,
    TextOutsideTrim,
    InvalidImage,
    NoIllustrations,
    SignatureIndexMin,
    /// A color is not a 6-digit `#RRGGBB` hex value.
    InvalidColor,
    /// Inline canonical markup syntax failed validation (typed details in `StructuredError.markup`).
    InvalidInlineMarkup,
    /// A search or chapter break pattern is not a valid regular expression.
    InvalidPattern,
    /// A search or chapter break pattern compiles past the size limit (`limit`, in bytes).
    PatternTooComplex,
    /// A split point names a part, volume, or book rather than a chapter.
    SplitNotChapter,
    /// A split point's block index is past the end of its chapter.
    SplitBlockOutOfRange,
    /// A split point's block is not a heading, paragraph, or scene break, and `keep_block` is
    /// false.
    SplitNotBoundary,
    /// A split point's block text is longer than a chapter title (`limit`, in characters).
    SplitTitleTooLong,
    /// A split would leave a chapter with no blocks.
    SplitEmptyChapter,
    /// A split point's block already opens its chapter and holds no title to rename it with.
    SplitAtChapterStart,
    /// Two split points name the same block.
    SplitPointRepeated,
    InvalidParagraphSplit,
    InvalidParagraphJoin,
    InvalidFigureMove,
    /// A `.docx` export would hold more pictures, headers and footers than an import reads back
    /// (`limit`, in package relationships).
    DocxRelationshipLimit,
}

impl ErrorReason {
    /// The cap in files, pixels, selected pages, page-tree levels, package relationships,
    /// characters or bytes, according to the reason.
    const fn limit(self) -> Option<u64> {
        match self {
            Self::CombineTooManyFiles => Some(crate::model::bounds::MAX_COMBINE_FILES as u64),
            Self::CombineTooLarge => Some(crate::model::bounds::MAX_COMBINE_INPUT_BYTES as u64),
            Self::ImageTooLarge => Some(crate::images::MAX_IMAGE_ASSET_BYTES as u64),
            Self::ImagePixelLimit => Some(crate::images::MAX_IMAGE_PIXELS),
            Self::TooManySelectedPages => Some(crate::model::MAX_PAGE_RANGE_PAGES as u64),
            Self::PdfPageTreeLimit => Some(crate::policy::PAGE_TREE_DEPTH as u64),
            Self::PdfPageContentLimit => {
                Some(crate::policy::MAX_PAGE_CONTENT_DECOMPRESS_BYTES as u64)
            }
            Self::PatternTooComplex => Some(crate::policy::MAX_REGEX_COMPILED_BYTES as u64),
            Self::SplitTitleTooLong => Some(crate::policy::MAX_TITLE_CHARS as u64),
            Self::DocxRelationshipLimit => Some(crate::policy::MAX_DOCX_RELATIONSHIPS as u64),
            _ => None,
        }
    }
}

/// Unit printed after a [`RangeViolation`] bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RangeUnit {
    Mm,
    Pt,
    Em,
    Percent,
    Characters,
    Pages,
    Lines,
    Stations,
}

impl RangeUnit {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Pt => "pt",
            Self::Em => "em",
            Self::Percent => "%",
            Self::Characters => "characters",
            Self::Pages => "pages",
            Self::Lines => "lines",
            Self::Stations => "stations",
        }
    }
}

/// A numeric setting outside its [`crate::model::ContractBounds`] range. `field` is the setting
/// name the English message uses; `got` is left off the wire when it is not finite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RangeViolation {
    pub field: String,
    pub min: f64,
    pub max: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub unit: Option<RangeUnit>,
    #[serde(default = "not_a_number", skip_serializing_if = "is_not_finite")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<f64>", optional))]
    pub got: f64,
}

fn not_a_number() -> f64 {
    f64::NAN
}

fn is_not_finite(v: &f64) -> bool {
    !v.is_finite()
}

impl std::fmt::Display for RangeViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::model::format_f64_compact as num;
        let got = num(self.got);
        if self.unit == Some(RangeUnit::Characters) && self.min == 0.0 {
            return write!(
                f,
                "{} exceeds maximum length of {} characters (got {got})",
                self.field,
                num(self.max)
            );
        }
        let unit = self
            .unit
            .map_or(String::new(), |u| format!(" {}", u.as_str()));
        write!(
            f,
            "{} must be between {} and {}{unit} (got {got})",
            self.field,
            num(self.min),
            num(self.max)
        )
    }
}

/// The pair of opposite margins a [`RoomShortfall::Margins`] refusal is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MarginAxis {
    /// Inner and outer margins across the page width.
    Horizontal,
    /// Top and bottom margins across the page height.
    Vertical,
}

/// A setting refused because the page or the sheet has no room for it. `fields` names every
/// setting that makes up this room, so an adapter can point at the one the person changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoomShortfall {
    /// Two opposite margins leave less than the text block floor on the page.
    Margins {
        fields: Vec<String>,
        axis: MarginAxis,
        margins_mm: [f64; 2],
        trim_mm: f64,
        /// The smallest page these margins allow: their sum plus the text block floor.
        min_trim_mm: f64,
        /// Margins that fit this page, carried from the page they were set on.
        fit_margins_mm: [f64; 2],
    },
    /// The sheet margin leaves too little room in a page cell.
    SheetMargin {
        fields: Vec<String>,
        value_mm: f64,
        /// The largest sheet margin this sheet and fold allow, in tenths of a millimetre.
        max_mm: f64,
        sheet_width_mm: f64,
        sheet_height_mm: f64,
    },
    /// A page that fits the sheet would be smaller than the smallest page.
    FitPage {
        fields: Vec<String>,
        room_width_mm: f64,
        room_height_mm: f64,
        floor_mm: f64,
        format: crate::model::ImpositionFormat,
        sheet_width_mm: f64,
        sheet_height_mm: f64,
    },
}

impl RoomShortfall {
    /// The settings that make up the room this refusal is about.
    pub fn fields(&self) -> &[String] {
        match self {
            Self::Margins { fields, .. }
            | Self::SheetMargin { fields, .. }
            | Self::FitPage { fields, .. } => fields,
        }
    }
}

impl std::fmt::Display for RoomShortfall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::model::format_f64_compact as num;
        match self {
            Self::Margins {
                axis,
                margins_mm: [a, b],
                trim_mm,
                ..
            } => {
                let (side, extent) = match axis {
                    MarginAxis::Horizontal => ("horizontal", "width"),
                    MarginAxis::Vertical => ("vertical", "height"),
                };
                write!(
                    f,
                    "{side} margins ({} + {} mm) leave less than {} mm text {extent} on {} mm trim",
                    num(*a),
                    num(*b),
                    num(crate::model::bounds::TEXT_BLOCK_MIN_MM),
                    num(*trim_mm)
                )
            }
            Self::SheetMargin {
                value_mm,
                sheet_width_mm,
                sheet_height_mm,
                ..
            } => write!(
                f,
                "sheet_margin_mm ({value_mm:.1} mm) leaves too little printable cell space on a {sheet_width_mm:.1}×{sheet_height_mm:.1} mm sheet"
            ),
            Self::FitPage {
                room_width_mm,
                room_height_mm,
                floor_mm,
                sheet_width_mm,
                sheet_height_mm,
                ..
            } => write!(
                f,
                "a page that fits this fold on a {sheet_width_mm:.1}×{sheet_height_mm:.1} mm sheet would be {room_width_mm:.1}×{room_height_mm:.1} mm, below the {} mm smallest page",
                num(*floor_mm)
            ),
        }
    }
}

/// A rejected setting or project invariant, kept typed so adapters can tell a value out of range
/// from a broken reference without reading the English text.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SpecError {
    #[error("{0}")]
    Range(RangeViolation),
    #[error("{0}")]
    Room(RoomShortfall),
    #[error("{0}")]
    Settings(String),
    #[error("{0}")]
    InvalidPageRange(String),
    #[error("page_range selects more than {0} pages")]
    TooManySelectedPages(usize),
    #[error("page_range excludes every selected page")]
    EmptyPageRange,
    #[error("{0}")]
    Structure(String),
    #[error("physical book {0} title must not be empty")]
    MissingBookTitle(u32),
    #[error("{0}")]
    MissingAsset(String),
    #[error("{0}")]
    UnsupportedVersion(String),
}

impl SpecError {
    pub const fn reason(&self) -> ErrorReason {
        match self {
            Self::Range(_) | Self::Room(_) | Self::Settings(_) => ErrorReason::InvalidSettings,
            Self::InvalidPageRange(_) => ErrorReason::InvalidPageRange,
            Self::TooManySelectedPages(_) => ErrorReason::TooManySelectedPages,
            Self::EmptyPageRange => ErrorReason::EmptyPageRange,
            Self::Structure(_) => ErrorReason::InvalidStructure,
            Self::MissingBookTitle(_) => ErrorReason::MissingBookTitle,
            Self::MissingAsset(_) => ErrorReason::MissingAsset,
            Self::UnsupportedVersion(_) => ErrorReason::UnsupportedVersion,
        }
    }
}

impl From<SpecError> for String {
    fn from(err: SpecError) -> Self {
        err.to_string()
    }
}

/// Untyped validator text (for example from `Work::validate`) names a structural invariant.
impl From<String> for SpecError {
    fn from(message: String) -> Self {
        Self::Structure(message)
    }
}

impl From<SpecError> for SessionError {
    fn from(err: SpecError) -> Self {
        match err {
            SpecError::Range(range) => Self::OutOfRange(range),
            SpecError::Room(room) => Self::OutOfRoom(room),
            SpecError::MissingBookTitle(id) => Self::MissingBookTitle(id),
            other => Self::Rejected {
                reason: other.reason(),
                message: other.to_string(),
            },
        }
    }
}

/// Structured error payload accompanying user-readable error messages on transport boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub oversize: Option<OversizeErrorDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub reason: Option<ErrorReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub range: Option<RangeViolation>,
    /// The cap `reason` (or `project_archive_full`) refers to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub volume_id: Option<u32>,
    // One-based page in the source, before selection or imposition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub page: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub markup: Option<MarkupErrorDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub room: Option<RoomShortfall>,
}

impl StructuredError {
    /// A structured error for a failure an adapter raises itself, with no typed details.
    pub fn plain(code: ErrorCode, message: String) -> Self {
        Self {
            code,
            message,
            causes: Vec::new(),
            oversize: None,
            reason: None,
            range: None,
            limit: None,
            volume_id: None,
            page: None,
            markup: None,
            room: None,
        }
    }
}

/// What the regular expression engine says is wrong with a pattern, in one line.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct PatternFault(pub String);

/// Typed library error returned by `QuireSession` operations.
///
/// Follows Rust library error conventions: lowercase messages without trailing
/// punctuation, `#[non_exhaustive]` for forward compatibility, and inner source
/// errors exposed cleanly via `std::error::Error::source` rather than duplicated
/// in `Display`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum SessionError {
    #[error("no project loaded; import a source or open a project archive first")]
    NoProject,
    #[error("physical volume {0} not found")]
    VolumeNotFound(u32),
    #[error("literary node {0} not found")]
    NodeNotFound(u32),
    #[error("asset '{0}' not found")]
    AssetNotFound(String),
    #[error("volume {0} has no chapters to preview")]
    EmptyVolume(u32),
    #[error("{}", SpecError::MissingBookTitle(*.0))]
    MissingBookTitle(u32),
    #[error(
        "volume {volume_id} is too large for a single compile ({words} words, ~{estimated_pages} est. pages; limit {max_words} words / {max_pages} pages); split the project into multiple volumes first"
    )]
    VolumeTooLarge {
        volume_id: u32,
        words: usize,
        estimated_pages: usize,
        max_words: usize,
        max_pages: usize,
    },
    #[error(
        "volume {volume_id} exceeds the single-compile table cell limit ({table_cells} table cells; limit {max_table_cells} cells); split the project into multiple volumes or simplify large tables first"
    )]
    VolumeTablesTooLarge {
        volume_id: u32,
        words: usize,
        estimated_pages: usize,
        max_words: usize,
        max_pages: usize,
        table_cells: usize,
        max_table_cells: usize,
    },
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("operation '{0}' is only available for manuscript projects, not pre-typeset PDFs")]
    UnsupportedForPdf(&'static str),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    OutOfRange(RangeViolation),
    #[error("{0}")]
    OutOfRoom(RoomShortfall),
    /// Invalid input whose cause adapters phrase on their own.
    #[error("{message}")]
    Rejected {
        reason: ErrorReason,
        message: String,
    },
    #[error("could not parse inline markup")]
    InvalidMarkup(#[from] crate::edit::MarkupParseError),
    /// The regular expression engine's own account of the fault is the source, so it travels
    /// on its own in `StructuredError.causes`.
    #[error("pattern is not a valid regular expression")]
    InvalidPattern(#[source] PatternFault),
    #[error(
        "plain text edits cannot contain line breaks; use format 'markup' with '<br/>' for an explicit line break"
    )]
    PlainNewlineUnsupported,
    #[error(
        "adding or replacing artwork would exceed the {max_mib} MiB maximum project size; resize or compress the image first"
    )]
    ProjectArchiveFull { max_mib: usize },
    #[error(
        "preview is out of date because the project changed (expected state_version {expected}, current {actual}); re-run the preview before applying"
    )]
    StalePreview { expected: u64, actual: u64 },
    #[error("source import failed")]
    Import(#[from] ImportError),
    #[error("PDF import failed")]
    PdfImport(#[source] ImposeError),
    #[error("typesetting failed")]
    Typeset(#[from] TypesetError),
    #[error("imposition failed")]
    Impose(#[from] ImposeError),
    #[error("project archive failed")]
    Archive(#[from] ArchiveError),
}

impl SessionError {
    /// Returns the stable machine-readable error code for this session failure.
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::NoProject => ErrorCode::NoProject,
            Self::VolumeNotFound(_) => ErrorCode::VolumeNotFound,
            Self::NodeNotFound(_) => ErrorCode::NodeNotFound,
            Self::AssetNotFound(_) => ErrorCode::AssetNotFound,
            Self::EmptyVolume(_) => ErrorCode::EmptyVolume,
            Self::VolumeTooLarge { .. } | Self::VolumeTablesTooLarge { .. } => {
                ErrorCode::VolumeTooLarge
            }
            Self::NothingToUndo => ErrorCode::NothingToUndo,
            Self::NothingToRedo => ErrorCode::NothingToRedo,
            Self::UnsupportedForPdf(_) => ErrorCode::UnsupportedForPdf,
            Self::InvalidInput(_)
            | Self::MissingBookTitle(_)
            | Self::OutOfRange(_)
            | Self::OutOfRoom(_)
            | Self::Rejected { .. }
            | Self::InvalidMarkup(_)
            | Self::InvalidPattern(_) => ErrorCode::InvalidInput,
            Self::PlainNewlineUnsupported => ErrorCode::PlainNewlineUnsupported,
            Self::ProjectArchiveFull { .. } => ErrorCode::ProjectArchiveFull,
            Self::StalePreview { .. } => ErrorCode::StalePreview,
            Self::Import(_) => ErrorCode::ImportFailed,
            Self::PdfImport(_) => ErrorCode::PdfImportFailed,
            Self::Typeset(_) => ErrorCode::TypesetFailed,
            Self::Impose(ImposeError::InvalidOption(_)) => ErrorCode::InvalidInput,
            Self::Impose(_) => ErrorCode::ImposeFailed,
            Self::Archive(_) => ErrorCode::ArchiveFailed,
        }
    }

    /// The specific cause, when the code alone does not name it.
    pub fn reason(&self) -> Option<ErrorReason> {
        match self {
            Self::Rejected { reason, .. } => Some(*reason),
            Self::OutOfRange(_) | Self::OutOfRoom(_) => Some(ErrorReason::InvalidSettings),
            Self::MissingBookTitle(_) => Some(ErrorReason::MissingBookTitle),
            Self::InvalidMarkup(_) => Some(ErrorReason::InvalidInlineMarkup),
            Self::InvalidPattern(_) => Some(ErrorReason::InvalidPattern),
            Self::Import(err) => err.reason(),
            Self::PdfImport(err) | Self::Impose(err) => err.reason(),
            Self::Typeset(TypesetError::NoFonts) => Some(ErrorReason::NoFonts),
            Self::Archive(err) => err.reason(),
            _ => None,
        }
    }

    /// Converts this error into a transport-ready structured error with full cause chain.
    pub fn to_structured(&self) -> StructuredError {
        let reason = self.reason();
        let mut out = StructuredError {
            reason,
            limit: reason.and_then(ErrorReason::limit),
            causes: collect_error_causes(self),
            ..StructuredError::plain(self.code(), format_error_chain(self))
        };
        match *self {
            Self::VolumeTooLarge {
                volume_id,
                words,
                estimated_pages,
                max_words,
                max_pages,
            } => {
                out.volume_id = Some(volume_id);
                out.oversize = Some(OversizeErrorDetails {
                    volume_id,
                    words,
                    estimated_pages,
                    max_words,
                    max_pages,
                    table_cells: None,
                    max_table_cells: None,
                });
            }
            Self::VolumeTablesTooLarge {
                volume_id,
                words,
                estimated_pages,
                max_words,
                max_pages,
                table_cells,
                max_table_cells,
            } => {
                out.volume_id = Some(volume_id);
                out.oversize = Some(OversizeErrorDetails {
                    volume_id,
                    words,
                    estimated_pages,
                    max_words,
                    max_pages,
                    table_cells: Some(table_cells),
                    max_table_cells: Some(max_table_cells),
                });
            }
            Self::VolumeNotFound(volume_id)
            | Self::EmptyVolume(volume_id)
            | Self::MissingBookTitle(volume_id) => {
                out.volume_id = Some(volume_id);
            }
            Self::ProjectArchiveFull { max_mib } => out.limit = Some(max_mib as u64 * 1024 * 1024),
            Self::OutOfRange(ref range) => out.range = Some(range.clone()),
            Self::OutOfRoom(ref room) => out.room = Some(room.clone()),
            Self::InvalidMarkup(ref err) => out.markup = Some(err.to_detail()),
            Self::Impose(ImposeError::PageContentLimit { page }) => out.page = Some(page),
            _ => {}
        }
        out
    }
}

/// Formats an error together with its full `Error::source()` cause chain for
/// user-facing boundaries (CLI, MCP, WASM).
pub fn format_error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut out = err.to_string();
    let mut cur = err.source();
    while let Some(cause) = cur {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        cur = cause.source();
    }
    out
}

/// Collects every `Error::source()` message in order for structured trace reports.
pub fn collect_error_causes(err: &(dyn std::error::Error + 'static)) -> Vec<String> {
    let mut causes = Vec::new();
    let mut cur = err.source();
    while let Some(cause) = cur {
        causes.push(cause.to_string());
        cur = cause.source();
    }
    causes
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, OversizeErrorDetails, SessionError};

    #[test]
    fn error_code_as_str_matches_serde_json() {
        let all = [
            ErrorCode::NoProject,
            ErrorCode::VolumeNotFound,
            ErrorCode::NodeNotFound,
            ErrorCode::AssetNotFound,
            ErrorCode::EmptyVolume,
            ErrorCode::VolumeTooLarge,
            ErrorCode::NothingToUndo,
            ErrorCode::NothingToRedo,
            ErrorCode::UnsupportedForPdf,
            ErrorCode::InvalidInput,
            ErrorCode::PlainNewlineUnsupported,
            ErrorCode::ProjectArchiveFull,
            ErrorCode::StalePreview,
            ErrorCode::ImportFailed,
            ErrorCode::PdfImportFailed,
            ErrorCode::TypesetFailed,
            ErrorCode::ImposeFailed,
            ErrorCode::ArchiveFailed,
            ErrorCode::AssetExists,
        ];
        for (idx, code) in all.into_iter().enumerate() {
            // Exhaustive match guarantees every ErrorCode variant is listed once in `all`.
            let expected_idx = match code {
                ErrorCode::NoProject => 0,
                ErrorCode::VolumeNotFound => 1,
                ErrorCode::NodeNotFound => 2,
                ErrorCode::AssetNotFound => 3,
                ErrorCode::EmptyVolume => 4,
                ErrorCode::VolumeTooLarge => 5,
                ErrorCode::NothingToUndo => 6,
                ErrorCode::NothingToRedo => 7,
                ErrorCode::UnsupportedForPdf => 8,
                ErrorCode::InvalidInput => 9,
                ErrorCode::PlainNewlineUnsupported => 10,
                ErrorCode::ProjectArchiveFull => 11,
                ErrorCode::StalePreview => 12,
                ErrorCode::ImportFailed => 13,
                ErrorCode::PdfImportFailed => 14,
                ErrorCode::TypesetFailed => 15,
                ErrorCode::ImposeFailed => 16,
                ErrorCode::ArchiveFailed => 17,
                ErrorCode::AssetExists => 18,
            };
            assert_eq!(idx, expected_idx);
            let json_str = serde_json::to_string(&code).unwrap();
            assert_eq!(json_str, format!("\"{}\"", code.as_str()));
        }
    }

    #[test]
    fn structured_errors_are_adapter_neutral_and_carry_oversize_details() {
        let no_proj = SessionError::NoProject.to_structured();
        assert_eq!(no_proj.code, ErrorCode::NoProject);
        assert_eq!(no_proj.oversize, None);
        assert!(!no_proj.message.contains("import_source"));
        assert!(!no_proj.message.contains("project_archive"));

        let too_large = SessionError::VolumeTooLarge {
            volume_id: 2,
            words: 620_000,
            estimated_pages: 1_950,
            max_words: 450_000,
            max_pages: 1_500,
        }
        .to_structured();
        assert_eq!(too_large.code, ErrorCode::VolumeTooLarge);
        assert!(!too_large.message.contains("set_physical_splits"));
        assert_eq!(
            too_large.oversize,
            Some(OversizeErrorDetails {
                volume_id: 2,
                words: 620_000,
                estimated_pages: 1_950,
                max_words: 450_000,
                max_pages: 1_500,
                table_cells: None,
                max_table_cells: None,
            })
        );

        let serialized = serde_json::to_value(&too_large).unwrap();
        assert_eq!(serialized["code"], "volume_too_large");
        assert_eq!(serialized["oversize"]["volume_id"], 2);
        assert_eq!(serialized["oversize"]["estimated_pages"], 1_950);
        assert!(serialized["oversize"].get("table_cells").is_none());

        let tables_too_large = SessionError::VolumeTablesTooLarge {
            volume_id: 1,
            words: 12_000,
            estimated_pages: 48,
            max_words: 450_000,
            max_pages: 1_500,
            table_cells: 64_064,
            max_table_cells: 4_000,
        }
        .to_structured();
        assert_eq!(tables_too_large.code, ErrorCode::VolumeTooLarge);
        assert_eq!(tables_too_large.volume_id, Some(1));
        assert_eq!(
            tables_too_large.oversize,
            Some(OversizeErrorDetails {
                volume_id: 1,
                words: 12_000,
                estimated_pages: 48,
                max_words: 450_000,
                max_pages: 1_500,
                table_cells: Some(64_064),
                max_table_cells: Some(4_000),
            })
        );

        let markup_err = SessionError::from(
            crate::edit::parse_inlines_markup("<strong>hi</strong>").unwrap_err(),
        )
        .to_structured();
        assert_eq!(markup_err.code, ErrorCode::InvalidInput);
        assert_eq!(
            markup_err.reason,
            Some(super::ErrorReason::InvalidInlineMarkup)
        );
        assert_eq!(
            markup_err.markup,
            Some(super::MarkupErrorDetail::UnsupportedAlias {
                tag: "<strong>".into(),
                canonical: "<b>...</b>".into(),
            })
        );

        let no_proj_json = serde_json::to_value(&no_proj).unwrap();
        assert!(no_proj_json.get("oversize").is_none());
        assert!(no_proj_json.get("markup").is_none());
    }

    #[test]
    fn core_diagnostic_sources_contain_no_em_dash() {
        let sources = [
            ("src/error.rs", include_str!("error.rs")),
            ("src/trace.rs", include_str!("trace.rs")),
            ("src/diagnostics.rs", include_str!("diagnostics.rs")),
            (
                "src/warning_classify.rs",
                include_str!("warning_classify.rs"),
            ),
            ("src/model/work.rs", include_str!("model/work.rs")),
        ];
        for (path, src) in sources {
            let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
            for (idx, line) in prod.lines().enumerate() {
                assert!(
                    !line.contains('\u{2014}'),
                    "{path}:{} contains a literal em-dash in production source",
                    idx + 1
                );
            }
        }
    }
}
