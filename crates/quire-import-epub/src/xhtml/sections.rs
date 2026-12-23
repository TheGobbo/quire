//! Section assembly for one spine document: where its blocks start a new section, which
//! sections an endnotes container or Project Gutenberg boilerplate gets, and how each section
//! is titled.
//!
//! Lowering pushes finished blocks here in document order and calls the boundary methods at
//! TOC fragment anchors, notes containers, boilerplate wrappers, and preface wrappers. It
//! flushes its own open paragraph, list, and table before each boundary.

use std::collections::{BTreeSet, HashMap};

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::outline::split_heading_title_and_footnotes;
use quire_core::importer::postprocess::{
    collapse_ws, has_ruby_or_footnote, looks_like_section_heading, normalize_heading_compare,
};
use quire_core::importer::zip_io::file_stem;
use quire_core::model::{Block, NodeKind};

use crate::css::CssRules;

use super::align::sync_origins;
use super::dom::NodeId;
use super::note_links::{DocBase, is_notes_title};
use super::{BlockAlignOrigin, ParsedSection};

/// Per-file inputs that stay fixed for the whole document.
pub(crate) struct SectionInput<'b> {
    pub(crate) base: DocBase<'b>,
    pub(crate) default_title: &'b str,
    pub(crate) book_title: &'b str,
    pub(crate) has_multiple_spine_files: bool,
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

/// A note that left a container, as a mark between the blocks that stay.
struct NoteMark {
    /// The number of blocks before it.
    at: usize,
    note: NodeId,
    /// A reference took it.
    is_taken: bool,
    /// The highest level of the headings over it that went. A heading before the mark that is of that
    /// level or below, in the container or around it, ended at the one that went, so it does not
    /// cover the note.
    cut: Option<u8>,
}

/// One TOC-split part of an explicit `epub:type="footnotes|endnotes"` container.
struct NotesChunk {
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    /// The notes left out of it, each with the number of blocks before it.
    notes: Vec<(usize, NodeId)>,
    fragment_split: Option<(String, String)>,
}

/// Buffered chunks of an open endnotes container, deduplicating repeated TOC fragment ids so
/// malformed documents with duplicate `id` anchors never allocate one chunk per repeat.
struct NotesBuffer {
    chunks: Vec<NotesChunk>,
    seen_fragments: BTreeSet<String>,
}

impl NotesChunk {
    fn new(fragment_split: Option<(String, String)>) -> Self {
        Self {
            blocks: Vec::new(),
            origins: Vec::new(),
            notes: Vec::new(),
            fragment_split,
        }
    }
}

/// What the notes of an explicit container left of one of its chunks.
struct Settled {
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    /// Its notes, where they stood among the blocks that are left.
    notes: Vec<NoteMark>,
    fragment_split: Option<(String, String)>,
    /// Nothing is left of the chunk, so it starts no section.
    is_dropped: bool,
    /// How many headings went with the notes under them.
    removed: usize,
}

impl Settled {
    fn is_bare(&self) -> bool {
        self.blocks.iter().all(is_rule) && self.notes.iter().all(|note| note.is_taken)
    }
}

fn is_rule(block: &Block) -> bool {
    matches!(block, Block::SceneBreak)
}

/// How many `blocks` there are without the rules. Only headings among them ever leave a container.
fn count_besides_rules(blocks: &[Block]) -> usize {
    blocks.iter().filter(|block| !is_rule(block)).count()
}

/// Takes out of the chunks of a closed container the headings that the notes `referenced` leave
/// behind. A heading covers what follows it across chunks, as in the rest of the text (`Flow`), so
/// the headings beside those of the notes stay with what is under them.
fn settle_container(chunks: Vec<NotesChunk>, referenced: &BTreeSet<NodeId>) -> Vec<Settled> {
    let mut flow = Flow {
        in_container: true,
        ..Flow::default()
    };
    // The chunk each block of `flow` is from. Blocks leave `flow` only at its end.
    let mut chunk_of = Vec::new();
    let mut note_counts = Vec::with_capacity(chunks.len());
    let mut settled = Vec::with_capacity(chunks.len());
    for (i, mut chunk) in chunks.into_iter().enumerate() {
        sync_origins(&chunk.blocks, &mut chunk.origins);
        note_counts.push(chunk.notes.len());
        settled.push(Settled {
            blocks: Vec::new(),
            origins: Vec::new(),
            notes: Vec::new(),
            fragment_split: chunk.fragment_split,
            is_dropped: false,
            removed: count_besides_rules(&chunk.blocks),
        });
        let mut notes = chunk.notes.into_iter().peekable();
        let blocks = chunk.blocks.into_iter().zip(chunk.origins);
        for (at, (block, origin)) in blocks.enumerate() {
            while let Some((_, note)) = notes.next_if(|&(before, _)| before <= at) {
                flow.mark_note(note, referenced.contains(&note));
            }
            flow.append(block, origin);
            chunk_of.truncate(flow.blocks.len() - 1);
            chunk_of.push(i);
        }
        for (_, note) in notes {
            flow.mark_note(note, referenced.contains(&note));
        }
    }
    flow.end();
    let has_taken_notes = flow.marks.iter().any(|mark| mark.is_taken);
    let mut only_frames_notes = vec![true; settled.len()];
    let left = flow.blocks.into_iter().zip(flow.origins);
    for (at, ((block, origin), i)) in left.zip(chunk_of).enumerate() {
        only_frames_notes[i] &= is_rule(&block) || flow.emptied.contains(&at);
        settled[i].blocks.push(block);
        settled[i].origins.push(origin);
    }
    // A mark never stands before the blocks that are left of an earlier chunk.
    let mut marks = flow.marks.into_iter();
    let mut blocks_before = 0;
    for (chunk, count) in settled.iter_mut().zip(note_counts) {
        let notes = marks.by_ref().take(count);
        chunk.notes = notes
            .map(|mark| NoteMark {
                at: mark.at - blocks_before,
                ..mark
            })
            .collect();
        blocks_before += chunk.blocks.len();
        chunk.removed -= count_besides_rules(&chunk.blocks);
    }
    if !has_taken_notes {
        return settled;
    }

    let is_all_bare = settled.iter().all(Settled::is_bare);
    for chunk in &mut settled {
        let lost_something = chunk.removed > 0 || chunk.notes.iter().any(|note| note.is_taken);
        chunk.is_dropped = is_all_bare || (chunk.is_bare() && lost_something);
    }
    // The heading of the whole container, before the first part that the contents list names,
    // would go to the text before the container.
    let starts_section = |chunk: &Settled| !chunk.is_dropped && chunk.fragment_split.is_some();
    if settled[0].notes.is_empty()
        && only_frames_notes[0]
        && settled[1..].iter().any(starts_section)
    {
        let first = &mut settled[0];
        first.is_dropped = true;
        first.removed += count_besides_rules(&first.blocks);
    }
    settled
}

/// What can frame notes without being one: a heading, a rule, or a paragraph that only says
/// "Notes". A heading that carries a note or a reading of its own is content.
fn is_shell_block(b: &Block) -> bool {
    match b {
        Block::Heading { content, .. } => !has_ruby_or_footnote(content),
        Block::SceneBreak => true,
        _ => is_notes_title_block(b),
    }
}

/// A heading or paragraph that names a notes section and holds nothing else.
fn is_notes_title_block(b: &Block) -> bool {
    let (Block::Heading { content, .. } | Block::Paragraph { content, .. }) = b else {
        return false;
    };
    content.len() <= 2 && !has_ruby_or_footnote(content) && is_notes_title(&b.plain_text())
}

/// The level of a paragraph that serves as a "Notes" heading, below every real one, as the note
/// survey counts it.
const TITLE_PARAGRAPH_LEVEL: u8 = 7;

/// A heading that what follows is still under: none of its level or above came after it.
struct OpenHeading {
    at: usize,
    level: u8,
    is_notes_title: bool,
    /// It stands in the explicit notes container that is being read.
    in_container: bool,
    /// A note that a reference took stood under it.
    held_notes: bool,
}

/// The blocks of a stretch of text, less the headings that the notes which left it leave behind.
///
/// A "Notes" heading covers what follows until a heading of its level or above, the rule by which
/// the note survey reads the document. When its part of the text ends, and nothing is left there
/// but the headings below it, it goes. A heading outside that part never does. In an explicit
/// notes container every heading over notes counts as such a heading.
#[derive(Default)]
struct Flow {
    /// The blocks and notes that come now are of an explicit notes container.
    in_container: bool,
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    open: Vec<OpenHeading>,
    /// Where the blocks after the last one with content of its own start.
    content_end: usize,
    /// The headings that stood over notes which references took, and hold none themselves.
    emptied: BTreeSet<usize>,
    /// Nothing is left after the last note that a reference took.
    notes_came_last: bool,
    /// Headings taken out with what was under them.
    removed: usize,
    /// The notes that `mark_note` was given, in order.
    marks: Vec<NoteMark>,
}

impl Flow {
    /// Adds a block, which can end the part of the text that a "Notes" heading covers.
    fn append(&mut self, block: Block, origin: BlockAlignOrigin) {
        let is_notes_title = is_notes_title_block(&block);
        let level = match &block {
            Block::Heading { level, .. } => Some(*level),
            _ => {
                let opens = is_notes_title && !self.open.iter().any(|h| h.is_notes_title);
                opens.then_some(TITLE_PARAGRAPH_LEVEL)
            }
        };
        if let Some(level) = level {
            self.end_headings(|heading| heading.level >= level);
            self.open.push(OpenHeading {
                at: self.blocks.len(),
                level,
                is_notes_title,
                in_container: self.in_container,
                held_notes: false,
            });
        }
        let is_content = !is_shell_block(&block);
        sync_origins(&self.blocks, &mut self.origins);
        self.blocks.push(block);
        self.origins.push(origin);
        if is_content {
            self.content_end = self.blocks.len();
        }
        self.notes_came_last = false;
    }

    /// A note left the flow here. `is_taken` says that a reference holds it already. One whose
    /// reference is still to come may read in place after all, so it counts as content.
    fn pass_note(&mut self, is_taken: bool) {
        if is_taken {
            for heading in &mut self.open {
                heading.held_notes = true;
            }
            self.notes_came_last = true;
        } else {
            self.content_end = self.blocks.len();
        }
    }

    /// Passes `note` and keeps its place among the blocks.
    fn mark_note(&mut self, note: NodeId, is_taken: bool) {
        self.pass_note(is_taken);
        self.marks.push(NoteMark {
            at: self.blocks.len(),
            note,
            is_taken,
            cut: None,
        });
    }

    /// Ends the open headings that `ends` names, from the last one on, and takes out a heading of
    /// notes among them that its notes left with nothing but headings under it.
    fn end_headings(&mut self, ends: impl Fn(&OpenHeading) -> bool) {
        while let Some(heading) = self.open.pop_if(|heading| ends(heading)) {
            if !heading.held_notes {
                continue;
            }
            if (heading.is_notes_title || heading.in_container) && self.content_end <= heading.at {
                self.blocks.truncate(heading.at);
                self.origins.truncate(heading.at);
                self.emptied.split_off(&heading.at);
                // Open headings differ in level, so a mark moves here once for each level at most.
                let under = self.marks.iter_mut().rev();
                for mark in under.take_while(|mark| mark.at > heading.at) {
                    mark.at = heading.at;
                    mark.cut = Some(heading.level);
                }
                self.removed += 1;
                self.notes_came_last = true;
            } else if is_shell_block(&self.blocks[heading.at]) {
                self.emptied.insert(heading.at);
            }
        }
    }

    /// Ends every heading, and drops the rule above the notes that came last.
    fn end(&mut self) {
        self.end_headings(|_| true);
        if self.notes_came_last {
            while matches!(self.blocks.last(), Some(Block::SceneBreak)) {
                self.blocks.pop();
            }
            self.origins.truncate(self.blocks.len());
            let len = self.blocks.len();
            let after = self.marks.iter_mut().rev();
            for mark in after.take_while(|mark| mark.at > len) {
                mark.at = len;
            }
        }
    }

    /// Adds what is left of a chunk of an explicit container, its blocks and its notes in the order
    /// of the document, so each note counts for the headings that were over it.
    fn join(&mut self, chunk: Settled) {
        self.removed += chunk.removed;
        self.in_container = true;
        let mut notes = chunk.notes.into_iter().peekable();
        let blocks = if chunk.is_dropped {
            Vec::new()
        } else {
            chunk.blocks
        };
        for (at, (block, origin)) in blocks.into_iter().zip(chunk.origins).enumerate() {
            while let Some(note) = notes.next_if(|note| note.at <= at) {
                self.join_note(&note);
            }
            self.append(block, origin);
        }
        notes.for_each(|note| self.join_note(&note));
        self.in_container = false;
        for heading in &mut self.open {
            heading.in_container = false;
        }
    }

    fn join_note(&mut self, note: &NoteMark) {
        // A paragraph that serves as a heading ends none.
        if let Some(level) = note.cut.filter(|&level| level < TITLE_PARAGRAPH_LEVEL) {
            self.end_headings(|heading| heading.level >= level);
        }
        self.pass_note(note.is_taken);
    }
}

/// A finished section and what its notes left of it.
struct Finished {
    section: ParsedSection,
    skipped_notes: Vec<NodeId>,
    /// Only headings over notes that references took are left of it, or nothing at all.
    is_emptied: bool,
    /// Its "Notes" heading was counted when it went.
    is_counted: bool,
}

pub(super) struct Sections {
    sections: Vec<Finished>,
    pending_nodes: usize,
    title: String,
    is_continuation: bool,
    matched_any_fragment: bool,
    flow: Flow,
    skipped_notes: Vec<NodeId>,
    /// "Notes" headings and sections left out because references took all their notes.
    emptied_notes: usize,
    discarded_notes_container: bool,
    /// Chunks of the open endnotes container, which holds its blocks until it closes.
    notes: Option<NotesBuffer>,
    is_explicit_frontmatter: bool,
    is_endnotes_section: bool,
    explicit_node_kind: Option<NodeKind>,
    has_quire_chapter_title: bool,
    /// The section is marked as a node with no title of its own.
    untitled: bool,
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
    pub(super) cross_file_referenced: &'a BTreeSet<NodeId>,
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
            flow: Flow::default(),
            skipped_notes: Vec::new(),
            emptied_notes: 0,
            discarded_notes_container: false,
            notes: None,
            is_explicit_frontmatter: false,
            is_endnotes_section: false,
            explicit_node_kind: None,
            has_quire_chapter_title: false,
            untitled: false,
            matched_fragment: None,
            after_pg_header: false,
            saw_pg_footer: false,
            pg_is_header: false,
            saw_preface: false,
        }
    }

    pub(super) fn has_blocks(&self) -> bool {
        !self.flow.blocks.is_empty()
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

    /// Marks the section as a node with no title of its own: the title the TOC or the HTML
    /// `<title>` would give it is only a display fallback.
    pub(super) fn mark_untitled(&mut self) {
        self.untitled = true;
        self.title.clear();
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

    /// Where blocks land now: the open notes chunk, or the current section.
    fn active(&mut self) -> (&mut Vec<Block>, &mut Vec<BlockAlignOrigin>) {
        if let Some(chunk) = self.notes.as_mut().and_then(|n| n.chunks.last_mut()) {
            (&mut chunk.blocks, &mut chunk.origins)
        } else {
            (&mut self.flow.blocks, &mut self.flow.origins)
        }
    }

    pub(super) fn push_block(&mut self, block: Block, origin: BlockAlignOrigin) {
        if let Some(chunk) = self.notes.as_mut().and_then(|n| n.chunks.last_mut()) {
            sync_origins(&chunk.blocks, &mut chunk.origins);
            chunk.blocks.push(block);
            chunk.origins.push(origin);
        } else {
            self.flow.append(block, origin);
        }
    }

    /// Returns the caption slot of the immediately preceding block when it is an uncaptioned
    /// image, so a standalone caption-styled `<h6>` directly after an image can attach to it.
    pub(super) fn last_uncaptioned_image_mut(&mut self) -> Option<&mut Option<String>> {
        match self.active().0.last_mut() {
            Some(Block::Image {
                caption: caption @ None,
                ..
            }) => Some(caption),
            _ => None,
        }
    }

    /// Where the blocks of an open figure start, so its caption can attach on close.
    pub(super) fn position(&self) -> BlockPosition {
        let (chunk, len) = match self.notes.as_ref().and_then(|n| n.chunks.last()) {
            Some(chunk) => (
                self.notes.as_ref().map_or(0, |n| n.chunks.len()),
                chunk.blocks.len(),
            ),
            None => (0, self.flow.blocks.len()),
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
        if now.section != start.section || now.chunk != start.chunk {
            return None;
        }
        if self.notes.is_none() {
            // The caller may take a caption out of these blocks, so no heading among them counts.
            let flow = &mut self.flow;
            flow.open.retain(|h| h.at < start.len);
            flow.emptied.split_off(&start.len);
            if flow.blocks.len() > start.len {
                flow.content_end = start.len + 1;
            }
        }
        Some(self.active())
    }

    /// Records that `note` left the flow here. `is_taken` says that a reference holds it already.
    /// An open container finds that out when it closes.
    pub(super) fn push_skipped_note(&mut self, note: NodeId, is_taken: bool) {
        if let Some(chunk) = self.notes.as_mut().and_then(|n| n.chunks.last_mut()) {
            chunk.notes.push((chunk.blocks.len(), note));
            return;
        }
        self.skipped_notes.push(note);
        self.flow.pass_note(is_taken);
    }

    /// Ends the headings of the finished section, and takes its blocks. Also returns whether only
    /// headings over notes that left are still there, and whether a heading went.
    fn end_flow(&mut self) -> (Vec<Block>, Vec<BlockAlignOrigin>, (bool, bool)) {
        let mut flow = std::mem::take(&mut self.flow);
        flow.end();
        self.emptied_notes += flow.removed;
        // A title that its own chapter headings follow at the same level frames their notes too.
        let is_emptied = flow.blocks.iter().enumerate().all(|(i, b)| {
            matches!(b, Block::SceneBreak) || flow.emptied.contains(&i) || is_notes_title_block(b)
        });
        sync_origins(&flow.blocks, &mut flow.origins);
        (flow.blocks, flow.origins, (is_emptied, flow.removed > 0))
    }

    fn push_section(
        &mut self,
        section: ParsedSection,
        (is_emptied, is_counted): (bool, bool),
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !section.title.is_empty() {
            budget.add_text_bytes(section.title.len())?;
        }
        if !section.is_continuation {
            self.pending_nodes = self.pending_nodes.saturating_add(1);
            budget.check_pending_nodes(self.pending_nodes)?;
        }
        self.sections.push(Finished {
            section,
            skipped_notes: std::mem::take(&mut self.skipped_notes),
            is_emptied,
            is_counted,
        });
        Ok(())
    }

    /// Emits the blocks collected so far as a section that is not the file's last one.
    fn close_section(
        &mut self,
        title: String,
        is_continuation: bool,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let (blocks, align_origins, left) = self.end_flow();
        let section = ParsedSection {
            title,
            blocks,
            align_origins,
            is_continuation,
            is_lightbox_wrapper: false,
            is_explicit_frontmatter: std::mem::take(&mut self.is_explicit_frontmatter),
            is_endnotes_section: std::mem::take(&mut self.is_endnotes_section),
            explicit_node_kind: self.explicit_node_kind.take(),
            has_quire_chapter_title: std::mem::take(&mut self.has_quire_chapter_title),
            untitled: std::mem::take(&mut self.untitled),
            used_html_title_fallback: false,
            matched_fragment: self.matched_fragment.take(),
        };
        self.discarded_notes_container = false;
        self.push_section(section, left, budget)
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
        if let Some(notes) = self.notes.as_mut() {
            if notes.seen_fragments.contains(id) {
                return Ok(());
            }
            notes.seen_fragments.insert(id.to_string());
            let split = Some((id.to_string(), new_title.to_string()));
            match notes.chunks.last_mut() {
                Some(last)
                    if last.blocks.is_empty()
                        && last.notes.is_empty()
                        && last.fragment_split.is_none() =>
                {
                    last.fragment_split = split;
                }
                _ => notes.chunks.push(NotesChunk::new(split)),
            }
            return Ok(());
        }
        if !self.flow.blocks.is_empty() {
            let is_leading_opener = !self.matched_any_fragment
                && !input.has_unfragmented_toc
                && (!input.allow_leading_continuation
                    || self.flow.blocks.iter().all(|b| {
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
        let mut seen_fragments = BTreeSet::new();
        if let Some((id, title)) = &fragment_split {
            budget.add_text_bytes(title.len())?;
            seen_fragments.insert(id.clone());
        }
        self.notes = Some(NotesBuffer {
            chunks: vec![NotesChunk::new(fragment_split)],
            seen_fragments,
        });
        Ok(())
    }

    /// Settles a closed endnotes container: the headings that its notes left with nothing under
    /// them go (`settle_container`), and so does each TOC-split chunk that nothing is left of.
    pub(super) fn close_notes(
        &mut self,
        referenced: &BTreeSet<NodeId>,
        closed_by_end_tag: bool,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let Some(NotesBuffer { chunks, .. }) = self.notes.take() else {
            return Ok(());
        };
        let settled = settle_container(chunks, referenced);
        if settled.iter().all(|chunk| chunk.is_dropped) {
            self.discarded_notes_container = true;
        }
        for mut chunk in settled {
            if let Some((frag_id, frag_title)) = chunk.fragment_split.take() {
                if chunk.is_dropped {
                    // The section goes with its heading. Any other heading in it counts too.
                    self.emptied_notes += chunk.removed.max(1);
                    continue;
                }
                if !self.flow.blocks.is_empty() {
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
            if !chunk.is_dropped {
                self.skipped_notes
                    .extend(chunk.notes.iter().map(|note| note.note));
            }
            self.flow.join(chunk);
        }
        Ok(())
    }

    /// Starts the section of an explicit standalone-HTML preface wrapper.
    pub(super) fn open_preface(
        &mut self,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.flow.blocks.is_empty() {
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
        if !self.flow.blocks.is_empty() {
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
        input: &SectionInput<'_>,
        html_title: &str,
        pg_title: &'static str,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.flow.blocks.is_empty() {
            let flushed_title = if self.title.is_empty() && !self.is_continuation {
                let candidate = collapse_ws(html_title);
                if is_usable_html_title(&candidate, input) {
                    candidate
                } else {
                    String::new()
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
        if !self.flow.blocks.is_empty() {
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

    /// Emits the file's last section, and returns every section with the count of the "Notes"
    /// headings and sections that went with their notes.
    pub(super) fn finish(
        mut self,
        input: &SectionInput<'_>,
        end: DocumentEnd<'_>,
        budget: &mut ImportContentBudget,
    ) -> Result<(Vec<ParsedSection>, usize), ImportError> {
        let (blocks, origins, left) = self.end_flow();
        self.flow = Flow {
            blocks,
            origins,
            ..Flow::default()
        };
        let is_lightbox_wrapper = self.strip_lightbox_back_link(end.is_lightbox_wrapper);
        let used_html_title_fallback = self.resolve_final_title(
            input,
            end.html_title,
            end.is_cover_page,
            is_lightbox_wrapper,
        );
        if !self.flow.blocks.is_empty()
            || ((!self.title.is_empty() || self.untitled)
                && !self.after_pg_header
                && !self.discarded_notes_container)
        {
            let flow = std::mem::take(&mut self.flow);
            let section = ParsedSection {
                title: std::mem::take(&mut self.title),
                blocks: flow.blocks,
                align_origins: flow.origins,
                is_continuation: self.is_continuation,
                is_lightbox_wrapper,
                is_explicit_frontmatter: self.is_explicit_frontmatter,
                is_endnotes_section: self.is_endnotes_section,
                explicit_node_kind: self.explicit_node_kind.take(),
                has_quire_chapter_title: self.has_quire_chapter_title,
                untitled: self.untitled,
                used_html_title_fallback,
                matched_fragment: self.matched_fragment.take(),
            };
            self.push_section(section, left, budget)?;
        }
        // A section left with nothing but the headings over its notes (a standalone
        // `<h2>Endnotes</h2>` whose notes another file consumed) is dropped, but only when that
        // section itself held consumed cross-file notes, or is a "Notes" section whose notes this
        // file consumed: sibling part dividers stay, and so does a heading that no note was under.
        let cross = end.cross_file_referenced;
        let mut emptied_notes = self.emptied_notes;
        let mut sections = Vec::with_capacity(self.sections.len());
        for sec in self.sections {
            let skipped = &sec.skipped_notes;
            let held_notes = skipped.iter().any(|note| cross.contains(note))
                || (!skipped.is_empty() && is_notes_title(&sec.section.title));
            if held_notes && sec.is_emptied {
                emptied_notes += usize::from(!sec.is_counted);
            } else {
                sections.push(sec.section);
            }
        }
        Ok((sections, emptied_notes))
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
        let blocks = &self.flow.blocks;
        let is_image_plus_back = is_lightbox_wrapper
            || (blocks.len() == 2
                && ((matches!(blocks[0], Block::Image { .. }) && is_back(&blocks[1]))
                    || (is_back(&blocks[0]) && matches!(blocks[1], Block::Image { .. }))));
        if is_image_plus_back {
            self.flow.blocks.retain(|b| !is_back(b));
            self.flow.origins.clear();
            sync_origins(&self.flow.blocks, &mut self.flow.origins);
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
        // A section marked untitled takes no title from a fallback: its `<title>` is one.
        if self.untitled {
            return false;
        }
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
                .flow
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
                .unwrap_or_else(|| file_stem(input.base.file));
            self.title = format!("Image Wrapper: {stem}");
        } else if self.after_pg_header && self.title.is_empty() && !self.flow.blocks.is_empty() {
            // Content after `#pg-header` is a "Half Title" only when it is a short title-page
            // block; a real chapter heading or substantial prose keeps its heading.
            let leading_heading = match self.flow.blocks.first() {
                Some(Block::Heading { content, .. }) => {
                    let cleaned = split_heading_title_and_footnotes(content).0;
                    (!cleaned.is_empty()).then_some(cleaned)
                }
                _ => None,
            };
            let word_count: usize = self.flow.blocks.iter().map(Block::word_count).sum();
            self.title = match leading_heading {
                Some(h)
                    if self.flow.blocks.len() >= 4
                        || word_count >= 60
                        || looks_like_section_heading(&h) =>
                {
                    h
                }
                _ => "Half Title".to_string(),
            };
        } else if self.title.is_empty() && !self.is_continuation {
            let is_image_only_plate = !self.flow.blocks.is_empty()
                && self
                    .flow
                    .blocks
                    .iter()
                    .all(|b| matches!(b, Block::Image { .. }));
            if is_image_only_plate {
                if let Some(Block::Image { alt, asset_id, .. }) = self.flow.blocks.first() {
                    let alt_clean = collapse_ws(alt);
                    if !alt_clean.is_empty()
                        && !looks_like_internal_filename(&alt_clean, &asset_id.0)
                        && !looks_like_internal_filename(&alt_clean, input.base.file)
                    {
                        self.title = alt_clean;
                    }
                }
            } else if is_usable_html_title(&cleaned_html_title, input)
                && !(self.saw_pg_footer && self.flow.blocks.is_empty())
                && !(self.after_pg_header && self.flow.blocks.is_empty())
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

/// Maximum character count accepted when falling back to an HTML `<title>` as a chapter title.
/// Longer `<title>` values are typically full-work catalog headers rather than chapter titles.
const MAX_FALLBACK_HTML_TITLE_CHARS: usize = 160;

/// Returns whether a cleaned HTML `<title>` is a plausible chapter/section title rather than an
/// internal filename, folder stem, overly long catalog string, or a multi-file EPUB repeating the
/// book's own title on every spine document.
fn is_usable_html_title(title: &str, input: &SectionInput<'_>) -> bool {
    if title.is_empty() || looks_like_internal_filename(title, input.base.file) {
        return false;
    }
    if title.chars().count() > MAX_FALLBACK_HTML_TITLE_CHARS {
        return false;
    }
    if input.has_multiple_spine_files && !input.book_title.is_empty() {
        let norm_title = normalize_heading_compare(title);
        let norm_book = normalize_heading_compare(input.book_title);
        if !norm_book.is_empty() && norm_title == norm_book {
            return false;
        }
    }
    true
}

/// Whether an HTML `<title>` or image `alt` looks like an internal spine filename, folder name,
/// or generated stem (such as `"ch001.xhtml"`, `"images"`, `"pg_2"`, `"Fourth_Wing_epub-6"`, or
/// `"Map3"`) rather than a human chapter title.
pub(crate) fn looks_like_internal_filename(title: &str, source_path: &str) -> bool {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return false;
    }
    if source_path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .any(|part| trimmed.eq_ignore_ascii_case(part))
    {
        return true;
    }

    let lower = trimmed.to_ascii_lowercase();
    if [
        ".xhtml", ".html", ".htm", ".xml", ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp",
        ".tif", ".tiff",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    if matches!(
        lower.as_str(),
        "images"
            | "image"
            | "img"
            | "imgs"
            | "media"
            | "assets"
            | "graphics"
            | "text"
            | "xhtml"
            | "html"
            | "oebps"
            | "ops"
            | "untitled"
            | "unknown"
    ) {
        return true;
    }
    // Underscore-joined single tokens (`pg_2`, `Fourth_Wing_epub-6`, `split_001`) are file stems.
    if lower.contains('_') {
        return true;
    }
    // Zero-padded pure numbers (`0001`, `01`) are generated spine stems.
    if lower.len() >= 2 && lower.starts_with('0') && lower.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    // Internal prefix + digits (with optional `-` / `.`), e.g. `Map3`, `ch001`, `s01`, `pg2`,
    // `split-001`, `fig1-2`. Real words like `Latin1` or `Catch-22` stay untouched.
    let alpha_len = lower
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    if alpha_len > 0 && alpha_len < lower.len() {
        let prefix = &lower[..alpha_len];
        let rest = &lower[alpha_len..];
        let rest_is_numeric_suffix = rest
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
            && rest.bytes().any(|b| b.is_ascii_digit());
        if rest_is_numeric_suffix
            && matches!(
                prefix,
                "ch" | "chap"
                    | "chapter"
                    | "sec"
                    | "sect"
                    | "s"
                    | "p"
                    | "pg"
                    | "page"
                    | "part"
                    | "pt"
                    | "split"
                    | "fig"
                    | "figure"
                    | "img"
                    | "image"
                    | "illus"
                    | "map"
                    | "plate"
                    | "pl"
                    | "text"
                    | "txt"
                    | "doc"
                    | "item"
                    | "file"
                    | "body"
                    | "xhtml"
                    | "html"
                    | "htm"
                    | "index"
                    | "idx"
                    | "calibre"
                    | "id"
                    | "x"
                    | "c"
                    | "f"
                    | "n"
                    | "nav"
                    | "epub"
                    | "opf"
                    | "ncx"
                    | "fm"
                    | "bm"
                    | "chp"
                    | "art"
                    | "div"
            )
        {
            return true;
        }
    }
    false
}
