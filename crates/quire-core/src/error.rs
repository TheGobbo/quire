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
    EmptyVolume,
    VolumeTooLarge,
    NothingToUndo,
    NothingToRedo,
    UnsupportedForPdf,
    InvalidInput,
    ImportFailed,
    PdfImportFailed,
    TypesetFailed,
    ImposeFailed,
    ArchiveFailed,
}

/// Structured error payload accompanying user-readable error messages on transport boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
}

/// Typed library error returned by `QuireSession` operations.
///
/// Follows Rust library error conventions: lowercase messages without trailing
/// punctuation, `#[non_exhaustive]` for forward compatibility, and inner source
/// errors exposed cleanly via `std::error::Error::source` rather than duplicated
/// in `Display`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum SessionError {
    #[error("no project loaded; call import_source or project_archive load first")]
    NoProject,
    #[error("physical volume {0} not found")]
    VolumeNotFound(u32),
    #[error("literary node {0} not found")]
    NodeNotFound(u32),
    #[error("asset '{0}' not found")]
    AssetNotFound(String),
    #[error("volume {0} has no chapters to preview")]
    EmptyVolume(u32),
    #[error(
        "volume {volume_id} is too large for a single compile ({words} words, ~{estimated_pages} est. pages; limit {max_words} words / {max_pages} pages); run set_physical_splits (mode: 'auto') first"
    )]
    VolumeTooLarge {
        volume_id: u32,
        words: usize,
        estimated_pages: usize,
        max_words: usize,
        max_pages: usize,
    },
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("operation '{0}' is only available for EPUB projects, not pre-typeset PDFs")]
    UnsupportedForPdf(&'static str),
    #[error("{0}")]
    InvalidInput(String),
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
            Self::VolumeTooLarge { .. } => ErrorCode::VolumeTooLarge,
            Self::NothingToUndo => ErrorCode::NothingToUndo,
            Self::NothingToRedo => ErrorCode::NothingToRedo,
            Self::UnsupportedForPdf(_) => ErrorCode::UnsupportedForPdf,
            Self::InvalidInput(_) => ErrorCode::InvalidInput,
            Self::Import(_) => ErrorCode::ImportFailed,
            Self::PdfImport(_) => ErrorCode::PdfImportFailed,
            Self::Typeset(_) => ErrorCode::TypesetFailed,
            Self::Impose(_) => ErrorCode::ImposeFailed,
            Self::Archive(_) => ErrorCode::ArchiveFailed,
        }
    }

    /// Converts this error into a transport-ready structured error with full cause chain.
    pub fn to_structured(&self) -> StructuredError {
        StructuredError {
            code: self.code(),
            message: format_error_chain(self),
            causes: collect_error_causes(self),
        }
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
