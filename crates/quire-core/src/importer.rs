use thiserror::Error;

use crate::model::Work;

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

/// Format-agnostic importer contract.
/// `quire-core` has zero dependency on EPUB or any other input format.
pub trait Importer {
    fn format_id(&self) -> &'static str;
    fn can_import(&self, filename: &str, head: &[u8]) -> bool;
    fn import(&self, bytes: &[u8]) -> Result<Work, ImportError>;
}
