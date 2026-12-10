//! Section assembly for one spine document: where its blocks start a new section, which
//! sections an endnotes container or Project Gutenberg boilerplate gets, and how each section
//! is titled.
//!
//! Lowering pushes finished blocks here in document order and calls the boundary methods at
//! TOC fragment anchors, notes containers, boilerplate wrappers, and preface wrappers. It
//! flushes its own open paragraph, list, and table before each boundary.

use std::collections::{HashMap, HashSet};

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::postprocess::{collapse_ws, looks_like_section_heading};
use quire_core::importer::zip_io::file_stem;
use quire_core::model::{Block, NodeKind};

use crate::css::CssRules;

use super::align::sync_origins;
use super::{BlockAlignOrigin, ParsedSection};

/// Per-file inputs that stay fixed for the whole document.
pub(crate) struct SectionInput<'b> {
    pub(crate) source_path: &'b str,
    pub(crate) file_dir: &'b str,
    pub(crate) default_title: &'b str,
    pub(crate) fragment_splits: Option<&'b HashMap<&'b str, &'b str>>,
    pub(crate) has_unfragmented_toc: bool,
    pub(crate) allow_leading_continuation: bool,
    pub(crate) isolate_preface_container: bool,
    /// The navigation document in the reading order: its contents, landmarks, and page-list
    /// `<nav>`s are left out, as Quire prints its own contents.
    pub(crate) skip_reading_system_navs: bool,
    pub(crate) manifest_css_rules: &'b CssRules,
    pub(crate) book_is_rtl: bool,
}

/// One TOC-split part of an explicit `epub:type="footnotes|endnotes"` container.
struct NotesChunk {
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    skipped_footnote_ids: Vec<String>,
    fragment_split: Option<(String, String)>,
}

impl NotesChunk {
    fn new(fragment_split: Option<(String, String)>) -> Self {
        Self {
            blocks: Vec::new(),
            origins: Vec::new(),
            skipped_footnote_ids: Vec::new(),
            fragment_split,
        }
    }

    fn only_shell_blocks(&self) -> bool {
        self.blocks.iter().all(is_shell_block)
    }
}

fn is_shell_block(b: &Block) -> bool {
    matches!(b, Block::Heading { .. } | Block::SceneBreak)
}

pub(super) struct Sections {
    sections: Vec<ParsedSection>,
    pending_nodes: usize,
    title: String,
    is_continuation: bool,
    matched_any_fragment: bool,
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    skipped_footnote_ids: Vec<String>,
    discarded_notes_container: bool,
    /// Chunks of the open endnotes container, which holds its blocks until it closes.
    notes: Option<Vec<NotesChunk>>,
    is_explicit_frontmatter: bool,
    is_endnotes_section: bool,
    explicit_node_kind: Option<NodeKind>,
    has_quire_chapter_title: bool,
    matched_fragment: Option<String>,
    after_pg_header: bool,
    saw_pg_footer: bool,
    pg_is_header: bool,
    saw_preface: bool,
}

/// What `finish` needs from the rest of the document.
pub(super) struct DocumentEnd<'a> {
    pub(super) html_title: &'a str,
    pub(super) is_cover_page: bool,
    pub(super) is_lightbox_wrapper: bool,
    pub(super) cross_file_referenced: &'a HashSet<String>,
}

impl Sections {
    pub(super) fn new(input: &SectionInput<'_>) -> Self {
        // Blocks before the first fragment anchor continue the previous chapter only when the
        // file has no unfragmented TOC entry of its own and a previous chapter exists.
        let title = if input.allow_leading_continuation {
            String::new()
        } else {
            input.default_title.to_string()
        };
        Self {
            sections: Vec::new(),
            pending_nodes: 0,
            title,
            is_continuation: input.allow_leading_continuation,
            matched_any_fragment: false,
            blocks: Vec::new(),
            origins: Vec::new(),
            skipped_footnote_ids: Vec::new(),
            discarded_notes_container: false,
            notes: None,
            is_explicit_frontmatter: false,
            is_endnotes_section: false,
            explicit_node_kind: None,
            has_quire_chapter_title: false,
            matched_fragment: None,
            after_pg_header: false,
            saw_pg_footer: false,
            pg_is_header: false,
            saw_preface: false,
        }
    }

    pub(super) fn has_blocks(&self) -> bool {
        !self.blocks.is_empty()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    pub(super) fn saw_preface(&self) -> bool {
        self.saw_preface
    }

    pub(super) fn has_quire_chapter_title(&self) -> bool {
        self.has_quire_chapter_title
    }

    pub(super) fn set_explicit_node_kind(&mut self, kind: NodeKind) {
        self.explicit_node_kind = Some(kind);
    }

    /// Marks the section as titled by a `quire-chapter-title` heading.
    pub(super) fn begin_quire_chapter_title(&mut self) {
        self.has_quire_chapter_title = true;
    }

    /// The heading text becomes the title unless the section already has one.
    pub(super) fn end_quire_chapter_title(&mut self, raw: &str) {
        if self.title.is_empty() {
            let cleaned = collapse_ws(raw);
            if !cleaned.is_empty() {
                self.title = cleaned;
            }
        }
    }

    /// Where a new block lands: the open notes chunk, or the current section.
    fn active(&mut self) -> (&mut Vec<Block>, &mut Vec<BlockAlignOrigin>) {
        if let Some(chunk) = self.notes.as_mut().and_then(|n| n.last_mut()) {
            (&mut chunk.blocks, &mut chunk.origins)
        } else {
            (&mut self.blocks, &mut self.origins)
        }
    }

    pub(super) fn push_block(&mut self, block: Block, origin: BlockAlignOrigin) {
        let (blocks, origins) = self.active();
        sync_origins(blocks, origins);
        blocks.push(block);
        origins.push(origin);
    }

    /// Where the blocks of an open figure start, so its caption can attach on close.
    pub(super) fn position(&self) -> BlockPosition {
        let (chunk, len) = match self.notes.as_ref().and_then(|n| n.last()) {
            Some(chunk) => (self.notes.as_ref().map_or(0, Vec::len), chunk.blocks.len()),
            None => (0, self.blocks.len()),
        };
        BlockPosition {
            section: self.sections.len(),
            chunk,
            len,
        }
    }

    /// The blocks pushed since `start`, when no boundary came between.
    pub(super) fn blocks_since(
        &mut self,
        start: BlockPosition,
    ) -> Option<(&mut Vec<Block>, &mut Vec<BlockAlignOrigin>)> {
        let now = self.position();
        (now.section == start.section && now.chunk == start.chunk).then(|| self.active())
    }

    pub(super) fn push_skipped_footnote(&mut self, id: String) {
        match self.notes.as_mut().and_then(|n| n.last_mut()) {
            Some(chunk) => chunk.skipped_footnote_ids.push(id),
            None => self.skipped_footnote_ids.push(id),
        }
    }

    fn push_section(
        &mut self,
        section: ParsedSection,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !section.title.is_empty() {
            budget.add_text_bytes(section.title.len())?;
        }
        if !section.is_continuation {
            self.pending_nodes = self.pending_nodes.saturating_add(1);
            budget.check_pending_nodes(self.pending_nodes)?;
        }
        self.sections.push(section);
        Ok(())
    }

    /// Emits the blocks collected so far as a section that is not the file's last one.
    fn close_section(
        &mut self,
        title: String,
        is_continuation: bool,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        sync_origins(&self.blocks, &mut self.origins);
        let section = ParsedSection {
            title,
            blocks: std::mem::take(&mut self.blocks),
            align_origins: std::mem::take(&mut self.origins),
            is_continuation,
            is_lightbox_wrapper: false,
            is_explicit_frontmatter: std::mem::take(&mut self.is_explicit_frontmatter),
            is_endnotes_section: std::mem::take(&mut self.is_endnotes_section),
            explicit_node_kind: self.explicit_node_kind.take(),
            has_quire_chapter_title: std::mem::take(&mut self.has_quire_chapter_title),
            used_html_title_fallback: false,
            matched_fragment: self.matched_fragment.take(),
            skipped_footnote_ids: std::mem::take(&mut self.skipped_footnote_ids),
        };
        self.discarded_notes_container = false;
        self.push_section(section, budget)
    }

    /// Starts a section at a TOC fragment anchor. Inside an open notes container the split
    /// becomes a new chunk instead, settled when the container closes. Every split charges
    /// the title it copies, whether or not its chunk survives.
    pub(super) fn split_at_fragment(
        &mut self,
        input: &SectionInput<'_>,
        id: &str,
        new_title: &str,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        budget.add_text_bytes(new_title.len())?;
        if let Some(chunks) = self.notes.as_mut() {
            let split = Some((id.to_string(), new_title.to_string()));
            match chunks.last_mut() {
                Some(last)
                    if last.blocks.is_empty()
                        && last.skipped_footnote_ids.is_empty()
                        && last.fragment_split.is_none() =>
                {
                    last.fragment_split = split;
                }
                _ => chunks.push(NotesChunk::new(split)),
            }
            return Ok(());
        }
        if !self.blocks.is_empty() {
            let is_leading_opener = !self.matched_any_fragment
                && !input.has_unfragmented_toc
                && (!input.allow_leading_continuation
                    || self.blocks.iter().all(|b| {
                        matches!(
                            b,
                            Block::BlockQuote(_)
                                | Block::Preformatted { .. }
                                | Block::Image { .. }
                                | Block::SceneBreak
                                | Block::Heading { .. }
                        )
                    }));
            if !is_leading_opener {
                let title = std::mem::take(&mut self.title);
                self.close_section(title, self.is_continuation, budget)?;
            }
        }
        self.title = new_title.to_string();
        self.matched_fragment = Some(id.to_string());
        self.is_continuation = false;
        self.discarded_notes_container = false;
        self.matched_any_fragment = true;
        Ok(())
    }

    /// Starts buffering an explicit endnotes container. `fragment_split` is the TOC entry that
    /// points at the container itself, whose title is charged here.
    pub(super) fn open_notes(
        &mut self,
        fragment_split: Option<(String, String)>,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if let Some((_, title)) = &fragment_split {
            budget.add_text_bytes(title.len())?;
        }
        self.notes = Some(vec![NotesChunk::new(fragment_split)]);
        Ok(())
    }

    /// Settles a closed endnotes container. A container whose notes were all consumed by
    /// references and that holds nothing but headings and scene breaks is dropped whole; each
    /// TOC-split chunk of it is judged the same way on its own.
    pub(super) fn close_notes(
        &mut self,
        referenced: &HashSet<String>,
        closed_by_end_tag: bool,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let Some(chunks) = self.notes.take() else {
            return Ok(());
        };
        let consumed = |c: &NotesChunk| {
            c.skipped_footnote_ids
                .iter()
                .any(|id| referenced.contains(id))
        };
        let unconsumed = |c: &NotesChunk| {
            c.skipped_footnote_ids
                .iter()
                .any(|id| !referenced.contains(id))
        };
        let had_consumed_note = chunks.iter().any(consumed);
        if had_consumed_note
            && !chunks.iter().any(unconsumed)
            && chunks.iter().all(NotesChunk::only_shell_blocks)
        {
            self.discarded_notes_container = true;
            return Ok(());
        }
        let mut drop_chunk: Vec<bool> = chunks
            .iter()
            .map(|c| consumed(c) && !unconsumed(c) && c.only_shell_blocks())
            .collect();
        if had_consumed_note && let Some(first) = chunks.first() {
            let first_only_shell =
                first.skipped_footnote_ids.is_empty() && first.only_shell_blocks();
            let has_surviving_split_after = chunks
                .iter()
                .enumerate()
                .skip(1)
                .any(|(i, c)| !drop_chunk[i] && c.fragment_split.is_some());
            if first_only_shell && has_surviving_split_after {
                drop_chunk[0] = true;
            }
        }
        for (chunk, drop) in chunks.into_iter().zip(drop_chunk) {
            if drop {
                continue;
            }
            if let Some((frag_id, frag_title)) = chunk.fragment_split {
                if !self.blocks.is_empty() {
                    let title = std::mem::take(&mut self.title);
                    self.close_section(title, self.is_continuation, budget)?;
                }
                self.title = frag_title;
                self.matched_fragment = Some(frag_id);
                self.is_continuation = false;
                self.is_endnotes_section = closed_by_end_tag;
                self.discarded_notes_container = false;
                self.matched_any_fragment = true;
            }
            sync_origins(&self.blocks, &mut self.origins);
            let mut chunk_origins = chunk.origins;
            sync_origins(&chunk.blocks, &mut chunk_origins);
            self.blocks.extend(chunk.blocks);
            self.origins.extend(chunk_origins);
            self.skipped_footnote_ids.extend(chunk.skipped_footnote_ids);
        }
        Ok(())
    }

    /// Starts the section of an explicit standalone-HTML preface wrapper.
    pub(super) fn open_preface(
        &mut self,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.blocks.is_empty() {
            let title = if self.title.is_empty() {
                "Preface".to_string()
            } else {
                std::mem::take(&mut self.title)
            };
            self.is_explicit_frontmatter = true;
            self.close_section(title, false, budget)?;
        }
        self.title = "Preface".to_string();
        self.is_continuation = false;
        self.is_explicit_frontmatter = true;
        self.saw_preface = true;
        Ok(())
    }

    pub(super) fn close_preface(
        &mut self,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.blocks.is_empty() {
            let title = std::mem::take(&mut self.title);
            self.close_section(title, false, budget)?;
        }
        self.title.clear();
        self.is_continuation = false;
        self.is_explicit_frontmatter = false;
        Ok(())
    }

    /// Starts the section of a Project Gutenberg `#pg-header` or `#pg-footer` wrapper.
    pub(super) fn open_pg_boilerplate(
        &mut self,
        source_path: &str,
        html_title: &str,
        pg_title: &'static str,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.blocks.is_empty() {
            let flushed_title = if self.title.is_empty() && !self.is_continuation {
                let candidate = collapse_ws(html_title);
                if looks_like_internal_filename(&candidate, source_path) {
                    String::new()
                } else {
                    candidate
                }
            } else {
                std::mem::take(&mut self.title)
            };
            self.close_section(flushed_title, self.is_continuation, budget)?;
        }
        self.title = pg_title.to_string();
        self.is_continuation = false;
        self.pg_is_header = pg_title == "Project Gutenberg Header";
        if !self.pg_is_header {
            self.saw_pg_footer = true;
        }
        Ok(())
    }

    pub(super) fn close_pg_boilerplate(
        &mut self,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.blocks.is_empty() {
            let title = std::mem::take(&mut self.title);
            self.close_section(title, false, budget)?;
        }
        if self.pg_is_header {
            self.after_pg_header = true;
        }
        self.title.clear();
        self.is_continuation = false;
        Ok(())
    }

    /// Emits the file's last section and returns every section with whether the last one took
    /// its title from the HTML `<title>`.
    pub(super) fn finish(
        mut self,
        input: &SectionInput<'_>,
        end: DocumentEnd<'_>,
        budget: &mut ImportContentBudget,
    ) -> Result<Vec<ParsedSection>, ImportError> {
        let is_lightbox_wrapper = self.strip_lightbox_back_link(end.is_lightbox_wrapper);
        let used_html_title_fallback = self.resolve_final_title(
            input,
            end.html_title,
            end.is_cover_page,
            is_lightbox_wrapper,
        );
        if !self.blocks.is_empty()
            || (!self.title.is_empty() && !self.after_pg_header && !self.discarded_notes_container)
        {
            sync_origins(&self.blocks, &mut self.origins);
            let section = ParsedSection {
                title: std::mem::take(&mut self.title),
                blocks: std::mem::take(&mut self.blocks),
                align_origins: std::mem::take(&mut self.origins),
                is_continuation: self.is_continuation,
                is_lightbox_wrapper,
                is_explicit_frontmatter: self.is_explicit_frontmatter,
                is_endnotes_section: self.is_endnotes_section,
                explicit_node_kind: self.explicit_node_kind.take(),
                has_quire_chapter_title: self.has_quire_chapter_title,
                used_html_title_fallback,
                matched_fragment: self.matched_fragment.take(),
                skipped_footnote_ids: std::mem::take(&mut self.skipped_footnote_ids),
            };
            self.push_section(section, budget)?;
        }
        // A section left with only headings and scene breaks (a standalone `<h2>Endnotes</h2>`
        // whose notes another file consumed) is dropped, but only when that section itself
        // held consumed cross-file notes: sibling part dividers stay.
        let cross = end.cross_file_referenced;
        self.sections.retain(|sec| {
            !sec.skipped_footnote_ids.iter().any(|id| cross.contains(id))
                || sec.blocks.iter().any(|b| !is_shell_block(b))
        });
        Ok(self.sections)
    }

    /// Drops the "back" link of a Gutenberg click-to-zoom image wrapper page. Returns whether
    /// the file is such a wrapper.
    fn strip_lightbox_back_link(&mut self, is_lightbox_wrapper: bool) -> bool {
        if self.has_quire_chapter_title {
            return is_lightbox_wrapper;
        }
        let is_back = |b: &Block| {
            matches!(b, Block::Paragraph { .. })
                && b.plain_text().trim().eq_ignore_ascii_case("back")
        };
        let blocks = &self.blocks;
        let is_image_plus_back = is_lightbox_wrapper
            || (blocks.len() == 2
                && ((matches!(blocks[0], Block::Image { .. }) && is_back(&blocks[1]))
                    || (is_back(&blocks[0]) && matches!(blocks[1], Block::Image { .. }))));
        if is_image_plus_back {
            self.blocks.retain(|b| !is_back(b));
            self.origins.clear();
            sync_origins(&self.blocks, &mut self.origins);
        }
        is_image_plus_back
    }

    /// Settles the title of the file's last section. Returns whether it fell back to the HTML
    /// `<title>`.
    fn resolve_final_title(
        &mut self,
        input: &SectionInput<'_>,
        html_title: &str,
        mut is_cover_page: bool,
        is_lightbox_wrapper: bool,
    ) -> bool {
        let cleaned_html_title = collapse_ws(html_title);
        let trimmed_html_title =
            cleaned_html_title.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
        if trimmed_html_title.eq_ignore_ascii_case("cover")
            || trimmed_html_title.eq_ignore_ascii_case("cover page")
        {
            is_cover_page = true;
        }

        let mut used_html_title_fallback = false;
        if is_cover_page && self.title.is_empty() {
            self.title = "Cover".to_string();
        } else if is_lightbox_wrapper {
            let stem = self
                .blocks
                .iter()
                .find_map(|b| match b {
                    Block::Image { alt, asset_id, .. } => {
                        let a = collapse_ws(alt);
                        Some(if a.is_empty() {
                            file_stem(&asset_id.0)
                        } else {
                            a
                        })
                    }
                    _ => None,
                })
                .unwrap_or_else(|| file_stem(input.source_path));
            self.title = format!("Image Wrapper: {stem}");
        } else if self.after_pg_header && self.title.is_empty() && !self.blocks.is_empty() {
            // Content after `#pg-header` is a "Half Title" only when it is a short title-page
            // block; a real chapter heading or substantial prose keeps its heading.
            let leading_heading = match self.blocks.first() {
                Some(Block::Heading { content, .. }) => {
                    let mut h = String::new();
                    for i in content {
                        i.plain_text(&mut h);
                    }
                    let cleaned = collapse_ws(&h);
                    (!cleaned.is_empty()).then_some(cleaned)
                }
                _ => None,
            };
            let word_count: usize = self.blocks.iter().map(Block::word_count).sum();
            self.title = match leading_heading {
                Some(h)
                    if self.blocks.len() >= 4
                        || word_count >= 60
                        || looks_like_section_heading(&h) =>
                {
                    h
                }
                _ => "Half Title".to_string(),
            };
        } else if self.title.is_empty() && !self.is_continuation {
            let is_image_only_plate = !self.blocks.is_empty()
                && self.blocks.iter().all(|b| matches!(b, Block::Image { .. }));
            if is_image_only_plate {
                if let Some(Block::Image { alt, asset_id, .. }) = self.blocks.first() {
                    let alt_clean = collapse_ws(alt);
                    self.title = if alt_clean.is_empty() {
                        file_stem(&asset_id.0)
                    } else {
                        alt_clean
                    };
                }
            } else if !cleaned_html_title.is_empty()
                && !looks_like_internal_filename(&cleaned_html_title, input.source_path)
                && !(self.saw_pg_footer && self.blocks.is_empty())
                && !(self.after_pg_header && self.blocks.is_empty())
            {
                self.title = cleaned_html_title;
                used_html_title_fallback = true;
            }
        }
        // A file that splits at TOC fragments, none of which matched, is a standalone section,
        // not a continuation of the previous chapter. A file the TOC only points into with
        // in-text entries has no splits and continues as a whole.
        if self.is_continuation && !self.matched_any_fragment && input.fragment_splits.is_some() {
            self.is_continuation = false;
            if self.title.is_empty() && !input.default_title.is_empty() {
                self.title = input.default_title.to_string();
            }
        }
        used_html_title_fallback
    }
}

/// A point in the block stream: the section count, the notes chunk count, and the block count
/// of the active section or chunk.
#[derive(Clone, Copy)]
pub(super) struct BlockPosition {
    section: usize,
    chunk: usize,
    pub(super) len: usize,
}

/// Whether an HTML `<title>` looks like an internal spine filename (such as `"ch001.xhtml"`,
/// which Pandoc writes for untitled chapters) rather than a chapter title.
fn looks_like_internal_filename(title: &str, source_path: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    let base = source_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(source_path);
    if !base.is_empty() && trimmed.eq_ignore_ascii_case(base) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with(".xhtml")
        || lower.ends_with(".html")
        || lower.ends_with(".htm")
        || lower.ends_with(".xml")
}
