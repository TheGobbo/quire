use quire_core::importer::ImportError;
use quire_core::model::{Inline, count_script_words};

/// Maximum literary nodes (sections/chapters) accepted in a single EPUB import.
pub(crate) const MAX_EPUB_NODES: usize = 20_000;
/// Maximum structural blocks (paragraphs, headings, list items, table rows, images, etc.) across an EPUB.
pub(crate) const MAX_EPUB_BLOCKS: usize = 300_000;
/// Maximum inline elements across an EPUB.
pub(crate) const MAX_EPUB_INLINES: usize = 1_500_000;
/// Maximum words across an EPUB (> 11x the 450,000-word single-volume compile limit).
pub(crate) const MAX_EPUB_WORDS: usize = 5_000_000;

/// Incremental content budget shared across all spine XHTML files during EPUB import.
/// Enforced during streaming XML parsing so pathological EPUBs abort before accumulating
/// gigabytes of `Block`/`Inline` AST nodes.
#[derive(Debug, Default)]
pub(crate) struct ImportContentBudget {
    nodes: usize,
    blocks: usize,
    inlines: usize,
    words: usize,
}

impl ImportContentBudget {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn add_nodes(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.nodes.saturating_add(count);
        Self::check_node_total(next)?;
        self.nodes = next;
        Ok(())
    }

    pub(crate) fn check_pending_nodes(&self, pending: usize) -> Result<(), ImportError> {
        Self::check_node_total(self.nodes.saturating_add(pending))
    }

    pub(crate) fn check_node_total(total: usize) -> Result<(), ImportError> {
        if total > MAX_EPUB_NODES {
            return Err(ImportError::InvalidStructure(format!(
                "EPUB exceeds import content limit (maximum {MAX_EPUB_NODES} sections/chapters); split the source EPUB into smaller files first"
            )));
        }
        Ok(())
    }

    pub(crate) fn add_blocks(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.blocks.saturating_add(count);
        if next > MAX_EPUB_BLOCKS {
            return Err(ImportError::InvalidStructure(format!(
                "EPUB exceeds import content limit (maximum {MAX_EPUB_BLOCKS} paragraphs/blocks); split the source EPUB into smaller files first"
            )));
        }
        self.blocks = next;
        Ok(())
    }

    pub(crate) fn add_inlines(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.inlines.saturating_add(count);
        Self::check_inline_total(next)?;
        self.inlines = next;
        Ok(())
    }

    pub(crate) fn check_pending_inlines(&self, pending: usize) -> Result<(), ImportError> {
        Self::check_inline_total(self.inlines.saturating_add(pending))
    }

    fn check_inline_total(total: usize) -> Result<(), ImportError> {
        if total > MAX_EPUB_INLINES {
            return Err(ImportError::InvalidStructure(format!(
                "EPUB exceeds import content limit (maximum {MAX_EPUB_INLINES} inline elements); split the source EPUB into smaller files first"
            )));
        }
        Ok(())
    }

    pub(crate) fn add_words(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.words.saturating_add(count);
        if next > MAX_EPUB_WORDS {
            return Err(ImportError::InvalidStructure(format!(
                "EPUB exceeds import content limit (maximum {MAX_EPUB_WORDS} words); split the source EPUB into smaller files first"
            )));
        }
        self.words = next;
        Ok(())
    }

    /// Streams word counting across large text nodes so a single multi-megabyte paragraph
    /// aborts as soon as `MAX_EPUB_WORDS` is exceeded instead of scanning the entire buffer.
    pub(crate) fn add_text_words(&mut self, text: &str) -> Result<(), ImportError> {
        const CHUNK_BYTES: usize = 64 * 1024;
        let mut rest = text;
        while rest.len() > CHUNK_BYTES {
            let mut probe = CHUNK_BYTES;
            while probe < rest.len() && !rest.is_char_boundary(probe) {
                probe += 1;
            }
            if probe >= rest.len() {
                break;
            }
            let split_at = rest[probe..]
                .find(char::is_whitespace)
                .map(|offset| probe + offset)
                .unwrap_or(probe);
            let (head, tail) = rest.split_at(split_at);
            self.add_words(count_script_words(head))?;
            rest = tail;
        }
        self.add_words(count_script_words(rest))
    }
}

pub(crate) fn count_inline_nodes(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|inl| match inl {
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
                1 + count_inline_nodes(children)
            }
            Inline::Text(_)
            | Inline::Superscript(_)
            | Inline::Subscript(_)
            | Inline::Ruby { .. }
            | Inline::LineBreak => 1,
        })
        .sum()
}

pub(crate) fn count_inline_words(inlines: &[Inline]) -> usize {
    let mut plain = String::new();
    for inl in inlines {
        inl.plain_text(&mut plain);
    }
    count_script_words(&plain)
}
