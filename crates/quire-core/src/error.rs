use thiserror::Error;

use crate::archive::ArchiveError;
use crate::importer::ImportError;
use crate::impose::ImposeError;
use crate::typeset::TypesetError;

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
