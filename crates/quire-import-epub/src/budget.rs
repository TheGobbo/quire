use quire_core::importer::ImportError;
use quire_core::model::{Inline, count_script_words};

/// Maximum literary nodes (sections/chapters) accepted in a single EPUB import.
pub(crate) const MAX_EPUB_NODES: usize = 20_000;
/// Maximum structural blocks (paragraphs, headings, list items, table rows, images, etc.) across an EPUB.
/// Sized for dialogue-heavy multi-million-word serials (~10 words/paragraph) while still stopping
/// multi-million-block `<p>` bombs early during streaming parse.
pub(crate) const MAX_EPUB_BLOCKS: usize = 500_000;
/// Maximum inline elements across an EPUB.
pub(crate) const MAX_EPUB_INLINES: usize = 2_000_000;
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

    /// Streams word counting across large text nodes in strictly O(n) time so a single
    /// multi-megabyte paragraph aborts as soon as `MAX_EPUB_WORDS` is exceeded and a long
    /// whitespace-free run never degrades to O(n^2) scanning.
    pub(crate) fn add_text_words(&mut self, text: &str) -> Result<(), ImportError> {
        const CHUNK_BYTES: usize = 64 * 1024;
        const MAX_WS_LOOKAHEAD: usize = 1024;
        let mut rest = text;
        while rest.len() > CHUNK_BYTES {
            let mut probe = CHUNK_BYTES;
            while probe < rest.len() && !rest.is_char_boundary(probe) {
                probe += 1;
            }
            if probe >= rest.len() {
                break;
            }
            let mut lookahead_end = probe.saturating_add(MAX_WS_LOOKAHEAD).min(rest.len());
            while lookahead_end < rest.len() && !rest.is_char_boundary(lookahead_end) {
                lookahead_end += 1;
            }
            let split_at = rest[probe..lookahead_end]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_text_words_stays_linear_on_large_whitespace_free_text_and_caps_script_words() {
        let mut budget = ImportContentBudget::new();
        // 8 MiB single token with no whitespace: bounded lookahead guarantees O(n) scanning
        // rather than scanning the remainder on every 64 KiB chunk.
        let solid = "a".repeat(8 * 1024 * 1024);
        budget
            .add_text_words(&solid)
            .expect("8 MiB single token should count cleanly without exceeding word limit");
        assert!(
            budget.words <= 256,
            "unexpected word inflation on 8 MiB solid run: {}",
            budget.words
        );

        // Multi-byte CJK ideographs count ~1 word per 2 chars and abort once MAX_EPUB_WORDS is hit.
        let mut cjk_budget = ImportContentBudget::new();
        let chunk = "漢".repeat(100_000);
        let mut rejected = false;
        for _ in 0..110 {
            if cjk_budget.add_text_words(&chunk).is_err() {
                rejected = true;
                break;
            }
        }
        assert!(rejected, "CJK word bomb must trip MAX_EPUB_WORDS");
    }
}
