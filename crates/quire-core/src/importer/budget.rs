use std::borrow::Cow;
use std::collections::HashSet;

use crate::importer::ImportError;
pub use crate::model::count_inline_words;
use crate::model::{Inline, count_script_words};
use crate::warning_classify::{StructuredWarning, WarningDetail};

pub use crate::policy::MAX_IMPORT_NODES;
/// Maximum structural blocks (paragraphs, headings, list items, table rows, images, etc.).
/// Sized for dialogue-heavy multi-million-word serials (~10 words/paragraph) while still stopping
/// multi-million-block `<p>` bombs early during streaming parse.
pub const MAX_IMPORT_BLOCKS: usize = 500_000;
/// Maximum inline elements across an import.
pub const MAX_IMPORT_INLINES: usize = 2_000_000;
/// Maximum words across an import (> 11x the 450,000-word single-volume compile limit).
pub const MAX_IMPORT_WORDS: usize = 5_000_000;
/// Maximum XML start/empty elements across an entire XML/HTML/EPUB/DOCX import (caps empty-tag
/// bombs such as millions of `<span/>` elements that emit zero blocks or words).
pub const MAX_IMPORT_XML_ELEMENTS: usize = 5_000_000;
/// Maximum byte length of a single archive entry path or resolved internal path.
pub const MAX_IMPORT_PATH_BYTES: usize = 2048;
/// Maximum cumulative UTF-8 text bytes across an import (caps footnote/title-cloning bombs).
pub const MAX_IMPORT_TEXT_BYTES: usize = 48 * 1024 * 1024;
/// Maximum cumulative spine itemref path work across an import.
pub const MAX_IMPORT_SPINE_WORK: usize = 16 * 1024 * 1024;
/// Maximum cumulative internal path-resolution bytes across `<img>` and `<a href>` elements.
pub const MAX_IMPORT_PATH_WORK: usize = 32 * 1024 * 1024;
/// Maximum TOC entries parsed from NCX or EPUB 3 Nav.
pub const MAX_IMPORT_TOC_ENTRIES: usize = 50_000;
/// Maximum cumulative UTF-8 bytes stored across parsed TOC entries (labels, paths, fragments).
pub const MAX_IMPORT_TOC_BYTES: usize = 16 * 1024 * 1024;
/// Maximum total complex CSS selector matching work units across an entire import
/// before falling back to simple rules.
pub const MAX_IMPORT_COMPLEX_CSS_WORK: usize = 1_000_000;
/// Maximum cumulative Markdown inline-scanner steps across an import (fails loud if any
/// degenerate input ever approaches superlinear scanning).
pub const MAX_IMPORT_INLINE_STEPS: usize = 128 * 1024 * 1024;

/// Maximum per-item import warnings retained before summarizing overflow.
pub const MAX_IMPORT_WARNINGS: usize = 256;
/// Maximum byte length of a single import warning message.
const MAX_WARNING_BYTES: usize = 512;
/// Maximum byte length of a single path embedded inside an import warning.
const MAX_WARNING_PATH_BYTES: usize = 160;
/// Maximum byte length of a single formatted parse error message.
const MAX_PARSE_ERROR_BYTES: usize = 512;

/// Truncates `s` to at most `max_bytes` on a UTF-8 char boundary, appending `"..."` if truncated.
pub fn truncate_utf8(s: &str, max_bytes: usize) -> Cow<'_, str> {
    if s.len() <= max_bytes {
        return Cow::Borrowed(s);
    }
    let keep = max_bytes.saturating_sub(3);
    let mut end = keep.min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + 3);
    out.push_str(&s[..end]);
    out.push_str("...");
    Cow::Owned(out)
}

/// Formats `prefix: err` with a bounded UTF-8 byte ceiling without allocating an unbounded error
/// display (which can otherwise echo multi-megabyte mismatched XML tag names).
pub fn format_bounded_display(prefix: &str, err: &dyn std::fmt::Display) -> String {
    struct BoundedFmt {
        buf: String,
        limit: usize,
        truncated: bool,
    }
    impl std::fmt::Write for BoundedFmt {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            if self.truncated {
                return Ok(());
            }
            let rem = self.limit.saturating_sub(self.buf.len());
            if s.len() <= rem {
                self.buf.push_str(s);
            } else {
                let keep = rem.saturating_sub(3);
                let mut end = keep.min(s.len());
                while end > 0 && !s.is_char_boundary(end) {
                    end -= 1;
                }
                self.buf.push_str(&s[..end]);
                self.buf.push_str("...");
                self.truncated = true;
            }
            Ok(())
        }
    }
    let mut out = BoundedFmt {
        buf: String::with_capacity(256),
        limit: MAX_PARSE_ERROR_BYTES,
        truncated: false,
    };
    let _ = std::fmt::write(&mut out, format_args!("{}: {err}", short_path(prefix)));
    out.buf
}

/// Truncates a source path or identifier for display inside import warnings and error messages,
/// preserving both the prefix and trailing filename on UTF-8 boundaries.
pub fn short_path(path: &str) -> Cow<'_, str> {
    if path.len() <= MAX_WARNING_PATH_BYTES {
        return Cow::Borrowed(path);
    }
    let budget = MAX_WARNING_PATH_BYTES.saturating_sub(3);
    let head_budget = budget / 2;
    let tail_budget = budget - head_budget;
    let mut head_end = head_budget.min(path.len());
    while head_end > 0 && !path.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = path.len().saturating_sub(tail_budget).max(head_end);
    while tail_start < path.len() && !path.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let mut out = String::with_capacity(head_end + 3 + (path.len() - tail_start));
    out.push_str(&path[..head_end]);
    out.push_str("...");
    out.push_str(&path[tail_start..]);
    Cow::Owned(out)
}

/// Bounded, deduplicated collector for non-fatal typed import warnings.
///
/// Caps per-item warnings at `MAX_IMPORT_WARNINGS` (skipping message formatting once full) and
/// truncates individual warnings to `MAX_WARNING_BYTES`, while always allowing book-level summary
/// warnings via `push_structured_summary`.
#[derive(Debug, Default)]
pub struct ImportWarningLog {
    /// `(warning, is_summary)` so multi-file combine can merge per-file summaries without losing
    /// them to the 256 per-item warning cap.
    entries: Vec<(StructuredWarning, bool)>,
    seen: HashSet<(Option<String>, String)>,
    per_item_count: usize,
    omitted_count: usize,
}

impl ImportWarningLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a typed per-item warning (missing image, local image omitted, unresolved footnote).
    /// Skips invoking `make` once `MAX_IMPORT_WARNINGS` unique per-item warnings are stored.
    pub fn push_structured_with(&mut self, make: impl FnOnce() -> StructuredWarning) {
        if self.per_item_count >= MAX_IMPORT_WARNINGS {
            self.omitted_count = self.omitted_count.saturating_add(1);
            return;
        }
        let mut warn = make();
        warn.message = truncate_utf8(&warn.message, MAX_WARNING_BYTES).into_owned();
        if self
            .seen
            .insert((warn.source_file.clone(), warn.message.clone()))
        {
            self.per_item_count += 1;
            self.entries.push((warn, false));
        }
    }

    /// Records a typed book-level summary warning, bypassing the per-item warning cap so critical
    /// notices are never crowded out by hundreds of missing-image warnings.
    pub fn push_structured_summary(&mut self, mut warn: StructuredWarning) {
        warn.message = truncate_utf8(&warn.message, MAX_WARNING_BYTES).into_owned();
        if self
            .seen
            .insert((warn.source_file.clone(), warn.message.clone()))
        {
            self.entries.push((warn, true));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.omitted_count == 0
    }

    /// Merges another file's warning log into `self`, attributing `source_file` while preserving
    /// summary warnings via `push_structured_summary` so later files' summaries are never crowded
    /// out by per-item warnings.
    pub fn merge_from(&mut self, other: Self, source_file: Option<&str>) {
        for (warn, is_summary) in other.entries {
            let attributed = if warn.source_file.is_some() {
                warn
            } else {
                warn.with_source_file(source_file.map(ToString::to_string))
            };
            if is_summary {
                self.push_structured_summary(attributed);
            } else {
                self.push_structured_with(|| attributed);
            }
        }
        if other.omitted_count > 0 {
            self.omitted_count = self.omitted_count.saturating_add(other.omitted_count);
        }
    }

    pub fn into_structured_vec(self) -> Vec<StructuredWarning> {
        let mut out: Vec<StructuredWarning> = self.entries.into_iter().map(|(w, _)| w).collect();
        if self.omitted_count > 0 {
            out.push(StructuredWarning::from(
                WarningDetail::EpubWarningsOmitted {
                    count: self.omitted_count,
                },
            ));
        }
        out
    }
}

/// Incremental content budget shared across files/sections during manuscript import.
/// Enforced during streaming parse so pathological inputs abort before accumulating
/// gigabytes of `Block`/`Inline` AST nodes.
#[derive(Debug, Default, Clone)]
pub struct ImportContentBudget {
    nodes: usize,
    blocks: usize,
    inlines: usize,
    words: usize,
    xml_elements: usize,
    text_bytes: usize,
    spine_work: usize,
    path_work: usize,
    toc_entries: usize,
    toc_bytes: usize,
    inline_steps: usize,
    complex_css_work: usize,
    complex_css_exhausted: bool,
    complex_css_warning_emitted: bool,
    css_rule_cap_warning_emitted: bool,
}

impl ImportContentBudget {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_nodes(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.nodes.saturating_add(count);
        Self::check_node_total(next)?;
        self.nodes = next;
        Ok(())
    }

    pub fn check_pending_nodes(&self, pending: usize) -> Result<(), ImportError> {
        Self::check_node_total(self.nodes.saturating_add(pending))
    }

    pub fn check_node_total(total: usize) -> Result<(), ImportError> {
        if total > MAX_IMPORT_NODES {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_NODES} sections/chapters); split the source into smaller files first"
            )));
        }
        Ok(())
    }

    pub fn add_blocks(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.blocks.saturating_add(count);
        if next > MAX_IMPORT_BLOCKS {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_BLOCKS} paragraphs/blocks); split the source into smaller files first"
            )));
        }
        self.blocks = next;
        Ok(())
    }

    pub fn add_inlines(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.inlines.saturating_add(count);
        Self::check_inline_total(next)?;
        self.inlines = next;
        Ok(())
    }

    pub fn check_pending_inlines(&self, pending: usize) -> Result<(), ImportError> {
        Self::check_inline_total(self.inlines.saturating_add(pending))
    }

    fn check_inline_total(total: usize) -> Result<(), ImportError> {
        if total > MAX_IMPORT_INLINES {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_INLINES} inline elements); split the source into smaller files first"
            )));
        }
        Ok(())
    }

    pub fn add_words(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.words.saturating_add(count);
        if next > MAX_IMPORT_WORDS {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_WORDS} words); split the source into smaller files first"
            )));
        }
        self.words = next;
        Ok(())
    }

    pub fn add_xml_element(&mut self) -> Result<(), ImportError> {
        self.add_xml_elements(1)
    }

    pub fn add_xml_elements(&mut self, count: usize) -> Result<(), ImportError> {
        let next = self.xml_elements.saturating_add(count);
        if next > MAX_IMPORT_XML_ELEMENTS {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_XML_ELEMENTS} XML elements); simplify or split the source first"
            )));
        }
        self.xml_elements = next;
        Ok(())
    }

    /// Returns the maximum aggregate raw XHTML bytes safe to dispatch in one parallel spine chunk
    /// (bounded by `max_chunk_bytes`), shrinking automatically as XML-element or text headroom
    /// narrows and returning `0` (forcing sequential parsing) once either budget is nearly spent.
    pub fn parallel_chunk_byte_budget(&self, max_chunk_bytes: usize) -> usize {
        let rem_elems = MAX_IMPORT_XML_ELEMENTS.saturating_sub(self.xml_elements);
        let rem_text = MAX_IMPORT_TEXT_BYTES.saturating_sub(self.text_bytes);
        let rem_blocks = MAX_IMPORT_BLOCKS.saturating_sub(self.blocks);
        let rem_nodes = MAX_IMPORT_NODES.saturating_sub(self.nodes);
        if rem_elems < 128 * 1024 || rem_text < 512 * 1024 || rem_blocks < 4_096 || rem_nodes < 64 {
            return 0;
        }
        // Even the smallest XML tag (`<a>`) takes >= 3 bytes, so `rem_elems * 3` raw bytes across
        // all workers combined cannot exceed the remaining element budget.
        let by_elems = rem_elems.saturating_mul(3);
        max_chunk_bytes.min(by_elems).min(rem_text)
    }

    /// Merges a worker's consumption (measured relative to the `base` snapshot passed to the
    /// worker) into `self` in deterministic spine order, enforcing every cumulative limit
    /// identically to sequential parsing.
    pub fn merge_since(&mut self, base: &Self, worker_end: &Self) -> Result<(), ImportError> {
        let d_nodes = worker_end.nodes.saturating_sub(base.nodes);
        let d_blocks = worker_end.blocks.saturating_sub(base.blocks);
        let d_inlines = worker_end.inlines.saturating_sub(base.inlines);
        let d_words = worker_end.words.saturating_sub(base.words);
        let d_xml = worker_end.xml_elements.saturating_sub(base.xml_elements);
        let d_text = worker_end.text_bytes.saturating_sub(base.text_bytes);
        let d_spine = worker_end.spine_work.saturating_sub(base.spine_work);
        let d_path = worker_end.path_work.saturating_sub(base.path_work);
        let d_steps = worker_end.inline_steps.saturating_sub(base.inline_steps);
        let d_css = worker_end
            .complex_css_work
            .saturating_sub(base.complex_css_work);
        if d_nodes > 0 {
            self.add_nodes(d_nodes)?;
        }
        if d_blocks > 0 {
            self.add_blocks(d_blocks)?;
        }
        if d_inlines > 0 {
            self.add_inlines(d_inlines)?;
        }
        if d_words > 0 {
            self.add_words(d_words)?;
        }
        if d_xml > 0 {
            self.add_xml_elements(d_xml)?;
        }
        if d_text > 0 {
            self.add_text_bytes(d_text)?;
        }
        if d_spine > 0 {
            self.add_spine_work(d_spine)?;
        }
        if d_path > 0 {
            self.add_path_work(d_path)?;
        }
        if d_steps > 0 {
            self.add_inline_steps(d_steps)?;
        }
        if d_css > 0 {
            self.meter_complex_css(d_css);
        }
        Ok(())
    }

    pub fn add_text_bytes(&mut self, bytes: usize) -> Result<(), ImportError> {
        let next = self.text_bytes.saturating_add(bytes);
        if next > MAX_IMPORT_TEXT_BYTES {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {} MiB of text); split the source into smaller files first",
                MAX_IMPORT_TEXT_BYTES / (1024 * 1024)
            )));
        }
        self.text_bytes = next;
        Ok(())
    }

    pub fn add_spine_work(&mut self, units: usize) -> Result<(), ImportError> {
        let next = self.spine_work.saturating_add(units);
        if next > MAX_IMPORT_SPINE_WORK {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {} MiB of spine path work); simplify or split the source first",
                MAX_IMPORT_SPINE_WORK / (1024 * 1024)
            )));
        }
        self.spine_work = next;
        Ok(())
    }

    pub fn add_path_work(&mut self, bytes: usize) -> Result<(), ImportError> {
        let next = self.path_work.saturating_add(bytes);
        if next > MAX_IMPORT_PATH_WORK {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {} MiB of internal path resolution); simplify or split the source first",
                MAX_IMPORT_PATH_WORK / (1024 * 1024)
            )));
        }
        self.path_work = next;
        Ok(())
    }

    pub fn add_toc_entry(&mut self, bytes: usize) -> Result<(), ImportError> {
        let next_entries = self.toc_entries.saturating_add(1);
        if next_entries > MAX_IMPORT_TOC_ENTRIES {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_TOC_ENTRIES} table of contents entries); simplify or split the source first"
            )));
        }
        let next_bytes = self.toc_bytes.saturating_add(bytes);
        if next_bytes > MAX_IMPORT_TOC_BYTES {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {} MiB of table of contents data); simplify or split the source first",
                MAX_IMPORT_TOC_BYTES / (1024 * 1024)
            )));
        }
        self.toc_entries = next_entries;
        self.toc_bytes = next_bytes;
        Ok(())
    }

    pub fn add_inline_steps(&mut self, steps: usize) -> Result<(), ImportError> {
        let next = self.inline_steps.saturating_add(steps);
        if next > MAX_IMPORT_INLINE_STEPS {
            return Err(ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_INLINE_STEPS} inline parser steps); simplify or split the source first"
            )));
        }
        self.inline_steps = next;
        Ok(())
    }

    pub fn inline_steps(&self) -> usize {
        self.inline_steps
    }

    pub fn is_complex_css_exhausted(&self) -> bool {
        self.complex_css_exhausted
    }

    /// Charges `units` against the import-wide complex CSS matching budget. Returns `false` once
    /// the budget is exhausted so callers fall back to simple `.class` / `tag.class` rules.
    pub fn meter_complex_css(&mut self, units: usize) -> bool {
        if self.complex_css_exhausted {
            return false;
        }
        let next = self.complex_css_work.saturating_add(units);
        if next > MAX_IMPORT_COMPLEX_CSS_WORK {
            self.complex_css_work = MAX_IMPORT_COMPLEX_CSS_WORK;
            self.complex_css_exhausted = true;
            return false;
        }
        self.complex_css_work = next;
        true
    }

    /// Returns `true` at most once per import when the complex CSS budget has been exhausted.
    pub fn take_complex_css_warning(&mut self) -> bool {
        if self.complex_css_exhausted && !self.complex_css_warning_emitted {
            self.complex_css_warning_emitted = true;
            true
        } else {
            false
        }
    }

    /// Records that a CSS rule cap was reached in any stylesheet or `<style>` block,
    /// returning `true` only the first time per import so at most one summary warning emits.
    pub fn note_css_rule_cap_reached(&mut self) -> bool {
        if !self.css_rule_cap_warning_emitted {
            self.css_rule_cap_warning_emitted = true;
            true
        } else {
            false
        }
    }

    /// Streams word counting across large text nodes in strictly O(n) time so a single
    /// multi-megabyte paragraph aborts as soon as `MAX_IMPORT_WORDS` is exceeded and a long
    /// whitespace-free run never degrades to O(n^2) scanning.
    pub fn add_text_words(&mut self, text: &str) -> Result<(), ImportError> {
        self.add_text_bytes(text.len())?;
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

pub fn count_inline_nodes(inlines: &[Inline]) -> usize {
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

pub fn count_inline_bytes(inlines: &[Inline]) -> usize {
    inlines
        .iter()
        .map(|inl| match inl {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => s.len(),
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
                count_inline_bytes(children)
            }
            Inline::Ruby { base, annotation } => base.len() + annotation.len(),
            Inline::LineBreak => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_text_words_stays_linear_on_large_whitespace_free_text_and_caps_script_words() {
        let mut budget = ImportContentBudget::new();
        let solid = "a".repeat(8 * 1024 * 1024);
        budget
            .add_text_words(&solid)
            .expect("8 MiB single token should count cleanly without exceeding word limit");
        assert!(
            budget.words <= 256,
            "unexpected word inflation on 8 MiB solid run: {}",
            budget.words
        );

        let mut cjk_budget = ImportContentBudget::new();
        let chunk = "漢".repeat(100_000);
        let mut rejected = false;
        for _ in 0..110 {
            if cjk_budget.add_text_words(&chunk).is_err() {
                rejected = true;
                break;
            }
        }
        assert!(rejected, "CJK word bomb must trip MAX_IMPORT_WORDS");
    }
}
