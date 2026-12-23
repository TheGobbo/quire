//! Lowering: one recursive walk over a built document that turns its body into sections of
//! blocks.
//!
//! An element's scope is the recursion itself. Context that only flows down (inline style,
//! alignment, direction, link target, SVG, ruby mode) is a `Copy` value. A list, table, figure,
//! ruby, or chapter title is a builder owned by the call that lowers its element and lent to the
//! descendants as a `Scope`, so it cannot outlive its element. The open paragraph or heading and
//! the open blockquote belong to the flow between elements. HTML reading rules that are not
//! tree-shaped end a builder early, in place, and the rest of its element then lowers as plain
//! flow:
//!
//! - A heading, list, table, or blockquote inside a list item ends the list; later items of
//!   that list read as paragraphs. After an item that is a note staying in the text, or one of an
//!   explicit notes container, the list goes on with the next number instead.
//! - Nested tables flatten into the cell of the outer one. Text between rows becomes
//!   paragraphs beside the table.
//! - A `<table>` its end tag never closed ends at the first heading, paragraph, list, rule,
//!   blockquote, table, `<pre>`, or `<dl>` outside its cells, at a heading inside them, at
//!   visible text in a block container between its rows, and at a TOC anchor outside its cells.
//! - Nested blockquotes flatten into one, which ends at the first `</blockquote>`.
//! - A `<pre>` in the flow becomes one preformatted block, in the open blockquote when there is
//!   one. Every newline in it is a line break, so blank lines stay; a block nested in it starts
//!   a new line, and a list, table, image, or rule nested in it ends the block, and the text
//!   after that starts another.
//!
//! Elsewhere under a preserving CSS `white-space` (`pre-wrap`, `pre-line`, or a `<pre>` in a
//! cell, caption, or list item), a newline ends the line: a blank line ends the paragraph (a
//! heading, cell, caption, or list item takes a line break instead), and a single newline is a
//! line break. Newlines are held until the next visible text, so newlines at the start or end of
//! an element add nothing, and a block boundary drops them.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES, short_path,
};
use quire_core::importer::postprocess::{
    has_ruby_or_footnote, is_text_scene_break, normalize_inlines, strip_leading_list_bullet,
};
use quire_core::importer::zip_io::resolve_href;
use quire_core::model::{Block, Inline, LastLineMeasure, OrderedListStyle, TextDirection};

use crate::css::{OriginId, WhiteSpace, parse_list_style_type};

use super::align::{
    AlignEntry, AlignSource, AncestorStack, BookCss, ComplexCssRuleCache, ComplexMatch,
    ElementFont, FontScope, Sheets, ancestor_class_ids, match_complex_rules, resolve_element_align,
    resolve_element_font, resolve_element_is_display_block, resolve_element_white_space,
};
use super::dom::{Dom, NodeId, ROOT};
use super::figures::{ImageImporter, ImageSource, attach_figure_caption, format_caption_blocks};
use super::footnotes::{
    Answered, CrossFileFootnotes, FootnoteIndex, MAX_NOTEREF_LABEL_BYTES, NamedNote, NoteDefs,
    NotePass, TakenNote, may_cite_note, strip_leading_note_marker,
};
use super::head::{Head, MAX_HTML_TITLE_BYTES, element_dir, push_bounded_utf8};
use super::note_links::{
    Citing, LinkTarget, Place, Reference, is_external_href, link_target, places_by_id,
    reference_marker,
};
use super::ruby::{Mode as RubyMode, Role as RubyRole, RubyText, is_ruby_root, role as ruby_role};
use super::sections::{BlockPosition, DocumentEnd, SectionInput, Sections};
use super::tags::{
    Tag, explicit_section_kind, has_cover_token, is_reading_system_nav, mark, pg_boilerplate_title,
};
use super::white_space::{
    KeptSpace, PendingLine, line_has_content, normalize_newlines, shape_line,
    trim_indented_run_edges,
};
use super::{
    BlockAlignOrigin, NoteCounts, ParsedSection, TextStyle, push_styled_inlines, push_styled_text,
};

/// What an element hands down to its children.
#[derive(Clone, Copy, Default)]
struct Ctx {
    font: FontScope,
    align: Option<AlignSource>,
    dir: Option<TextDirection>,
    /// Alignment and direction outside the enclosing paragraph or heading. A block nested in
    /// a paragraph ends it, so that block and the text after it take these instead.
    block_align: Option<AlignSource>,
    block_dir: Option<TextDirection>,
    /// Index into `Lowerer::links` of the archive entry the enclosing `<a>` points at.
    link: Option<usize>,
    in_pg_boilerplate: bool,
    in_preface: bool,
    in_notes: bool,
    /// Inside a ruby annotation, where its text goes.
    ruby: Option<RubyMode>,
    white_space: WhiteSpace,
    /// Inside a `<pre>` or CSS `white-space: pre` block, whose paragraphs are never scene breaks.
    in_pre: bool,
    /// Inside what the pass prints: the whole document, or a note of its `Selection`.
    is_selected: bool,
}

/// The kind of the open text block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    Para { literal: bool },
    Heading(u8),
}

/// The open paragraph or heading.
#[derive(Default)]
struct TextBlock {
    run: Option<Run>,
    align: Option<AlignSource>,
    inlines: Vec<Inline>,
    has_visible: bool,
    /// Images met in a heading before its text. They go out ahead of the heading.
    pre_images: Vec<Block>,
    post_images: Vec<Block>,
    line: TextLine,
    /// Preserved indentation opens the first line, which cleaning keeps.
    keeps_indent: bool,
    /// Where preserved text that joins `inlines` starts on its line.
    last_line: LastLineMeasure,
    /// Open `<h6>` carried an explicit figure-caption class (`caption`, `figure-title`).
    h6_is_caption: bool,
    /// Open `<h6>` sits inside an open figure wrapper, so `leave_figure` owns its attachment.
    in_figure: bool,
}

impl TextBlock {
    fn is_para(&self) -> bool {
        matches!(self.run, Some(Run::Para { .. }))
    }

    /// Visible text arrived in the block.
    fn saw_text(&mut self) {
        self.has_visible = true;
        self.line.saw_text();
    }

    fn heading(&self) -> Option<u8> {
        match self.run {
            Some(Run::Heading(level)) => Some(level),
            _ => None,
        }
    }
}

/// The current line of a paragraph, heading, list item, or cell, for the images that stand in it.
#[derive(Default)]
struct TextLine {
    /// Visible text stands on it. Whitespace does not count, whatever its styling.
    has_text: bool,
    /// Images met after text on it.
    images_after_text: usize,
    /// Images with text on both sides of the same line. They go below the text and are counted for
    /// the user.
    interrupting_images: usize,
}

impl TextLine {
    fn saw_text(&mut self) {
        self.has_text = true;
        self.interrupting_images += std::mem::take(&mut self.images_after_text);
    }

    /// The line ended. Images at its end interrupt nothing, whatever the next line holds.
    fn end(&mut self) {
        self.has_text = false;
        self.images_after_text = 0;
    }

    /// `count` images arrived. On a line of their own they interrupt nothing.
    fn saw_images(&mut self, count: usize, on_own_line: bool) {
        if !on_own_line {
            self.images_after_text += count;
        }
    }
}

/// One list item or table cell being read.
#[derive(Default)]
struct Slot {
    inlines: Vec<Inline>,
    has_visible: bool,
    had_leading_image: bool,
    /// The images in it, which are the last blocks beside its list or table while it is open.
    images: usize,
    line: TextLine,
    literal: bool,
    /// Preserved indentation opens the first line, which cleaning keeps.
    keeps_indent: bool,
    /// Where preserved text that joins `inlines` starts on its line.
    last_line: LastLineMeasure,
}

impl Slot {
    /// The run, trimmed at its edges. Preserved indentation that opens it stays.
    fn cleaned(self) -> Vec<Inline> {
        clean_run(self.inlines, self.keeps_indent)
    }
}

fn clean_run(inlines: Vec<Inline>, keeps_indent: bool) -> Vec<Inline> {
    if keeps_indent {
        trim_indented_run_edges(inlines)
    } else {
        normalize_inlines(inlines)
    }
}

/// Text that opens with preserved indentation is about to join `run`: when nothing visible
/// precedes it, the indentation opens the run's first line, and cleaning keeps it.
fn note_opening_indent(keeps_indent: &mut bool, run: &[Inline], opens_indented: bool) {
    if opens_indented && !has_visible_inlines(run) {
        *keeps_indent = true;
    }
}

/// Blocks that go out beside a list or table: before it while none of its items or cells has
/// shown text, after it afterwards. Images keep going before it while every item or cell that
/// shows text starts with an image.
struct Beside {
    has_visible: bool,
    accepts_leading_images: bool,
    /// Images that stood in the middle of the text of an item or cell.
    interrupting_images: usize,
    blocks: Vec<(bool, Block, Option<OriginId>)>,
}

impl Default for Beside {
    fn default() -> Self {
        Self {
            has_visible: false,
            accepts_leading_images: true,
            interrupting_images: 0,
            blocks: Vec::new(),
        }
    }
}

impl Beside {
    fn push(&mut self, block: Block, origin: Option<OriginId>) {
        self.blocks.push((!self.has_visible, block, origin));
    }

    fn push_image(&mut self, mut slot: Option<&mut Slot>, image: Block, on_own_line: bool) {
        if let Some(slot) = slot.as_deref_mut() {
            slot.images += 1;
        }
        let leading = match slot {
            Some(slot) if self.accepts_leading_images && !slot.has_visible => {
                slot.had_leading_image = true;
                true
            }
            None if self.accepts_leading_images => true,
            slot => {
                if let Some(slot) = slot.filter(|slot| slot.has_visible) {
                    slot.line.saw_images(1, on_own_line);
                }
                self.accepts_leading_images = false;
                false
            }
        };
        self.blocks.push((leading, image, None));
    }

    /// Visible text arrived in `slot`.
    fn saw_text(&mut self, slot: &mut Slot) {
        self.has_visible = true;
        slot.has_visible = true;
        slot.line.saw_text();
        self.interrupting_images += std::mem::take(&mut slot.line.interrupting_images);
        if !slot.had_leading_image {
            self.accepts_leading_images = false;
        }
    }
}

#[derive(Clone, Copy)]
struct ListState {
    ordered: bool,
    start: Option<u32>,
    style: Option<OrderedListStyle>,
    next_ordinal: u32,
    /// The number of the next item when the items right before it are not in the list: they left the
    /// flow, or all they hold is images, which stand beside the list.
    resume_at: Option<u32>,
}

struct List {
    open: bool,
    state: ListState,
    /// Images stand between the items so far and the next one, which starts a list of its own.
    split_before_next: bool,
    items: Vec<Vec<Inline>>,
    item: Option<Slot>,
    beside: Beside,
}

impl List {
    fn new(state: ListState) -> Self {
        Self {
            open: true,
            state,
            split_before_next: false,
            items: Vec::new(),
            item: None,
            beside: Beside::default(),
        }
    }

    /// The last `images` blocks beside the list stood on their own after its last item, so they go
    /// out between that item and the next.
    fn split_at_images(&mut self, images: usize) {
        if self.items.is_empty() {
            return;
        }
        let own = self.beside.blocks.iter_mut().rev().take(images);
        own.for_each(|(is_leading, ..)| *is_leading = false);
        self.split_before_next = true;
    }

    /// The items so far as a finished block.
    fn take_block(&mut self) -> Block {
        let items = std::mem::take(&mut self.items);
        if self.state.ordered {
            Block::ordered_list(items, self.state.start, self.state.style)
        } else {
            Block::list(false, items)
        }
    }
}

struct Table {
    open: bool,
    /// 1 plus the nested `<table>` elements open inside it.
    depth: usize,
    /// The document never closed the `<table>` with its own end tag.
    unclosed: bool,
    headers: Vec<Vec<Inline>>,
    rows: Vec<Vec<Vec<Inline>>>,
    row: Vec<Vec<Inline>>,
    row_is_header: bool,
    cell: Option<Slot>,
    /// Block containers open between the rows of an unclosed table. Text in one is prose that
    /// follows the table.
    foreign_depth: usize,
    /// Text found between rows or cells, kept out of both.
    stray: Vec<Inline>,
    caption: Option<(Slot, Option<AlignSource>)>,
    beside: Beside,
}

impl Table {
    fn new(unclosed: bool) -> Self {
        Self {
            open: true,
            depth: 1,
            unclosed,
            headers: Vec::new(),
            rows: Vec::new(),
            row: Vec::new(),
            row_is_header: false,
            cell: None,
            foreign_depth: 0,
            stray: Vec::new(),
            caption: None,
            beside: Beside::default(),
        }
    }

    fn in_cell_or_caption(&self) -> bool {
        self.cell.is_some() || self.caption.is_some()
    }

    /// Text and note markers here sit between the cells and belong to none of them.
    fn between_cells(&self) -> bool {
        !self.in_cell_or_caption() && (!self.unclosed || self.foreign_depth == 0)
    }
}

/// An open figure: where its blocks start and, once met, where its caption's blocks lie.
struct Figure {
    start: BlockPosition,
    /// A quote collects blocks separately until its closing tag.
    quote_start: Option<usize>,
    caption: Option<(usize, Option<usize>)>,
}

struct OpenRuby {
    text: RubyText,
    /// The text style of the ruby, its own CSS included, and the block alignment around it.
    style: TextStyle,
    block_align: Option<AlignSource>,
}

#[derive(Default)]
struct Quote {
    blocks: Vec<Block>,
    origins: Vec<Option<OriginId>>,
}

/// The builders of the elements around the one being lowered. Each belongs to the call that
/// lowers its element; a builder that a descendant ends early stays here, closed.
#[derive(Default)]
struct Scope<'s> {
    list: Option<&'s mut List>,
    table: Option<&'s mut Table>,
    figure: Option<&'s mut Figure>,
    ruby: Option<&'s mut OpenRuby>,
    title: Option<&'s mut String>,
}

/// The builder an element owns while its children are lowered.
enum Owned {
    None,
    List(List),
    /// A local item run collects just the caption, separate from the surrounding item.
    ListFigure(List),
    Table(Box<Table>),
    Figure(Figure),
    Ruby(OpenRuby),
    Title(String),
}

impl Scope<'_> {
    /// This scope with `owned` in place of the builder of its kind.
    fn with<'t>(&'t mut self, owned: &'t mut Owned) -> Scope<'t> {
        let mut s = Scope {
            list: self.list.as_deref_mut(),
            table: self.table.as_deref_mut(),
            figure: self.figure.as_deref_mut(),
            ruby: self.ruby.as_deref_mut(),
            title: self.title.as_deref_mut(),
        };
        match owned {
            Owned::None => {}
            Owned::List(l) | Owned::ListFigure(l) => s.list = Some(l),
            Owned::Table(t) => s.table = Some(t),
            Owned::Figure(f) => s.figure = Some(f),
            Owned::Ruby(r) => s.ruby = Some(r),
            Owned::Title(t) => s.title = Some(t),
        }
        s
    }

    fn list(&mut self) -> Option<&mut List> {
        self.list.as_deref_mut().filter(|l| l.open)
    }

    fn table(&mut self) -> Option<&mut Table> {
        self.table.as_deref_mut().filter(|t| t.open)
    }

    fn has_list(&self) -> bool {
        self.list.as_deref().is_some_and(|l| l.open)
    }

    fn has_table(&self) -> bool {
        self.table.as_deref().is_some_and(|t| t.open)
    }

    fn in_item(&self) -> bool {
        self.list
            .as_deref()
            .is_some_and(|l| l.open && l.item.is_some())
    }

    fn in_cell(&self) -> bool {
        self.table
            .as_deref()
            .is_some_and(|t| t.open && t.cell.is_some())
    }

    fn table_at_depth_one(&self) -> bool {
        self.table
            .as_deref()
            .is_some_and(|t| t.open && t.depth == 1)
    }

    /// The open cell or caption run, then the open list item.
    fn run(&mut self) -> Option<&mut Vec<Inline>> {
        self.slot().map(|slot| &mut slot.inlines)
    }

    /// The open cell, caption, or list item, whose run text joins.
    fn slot(&mut self) -> Option<&mut Slot> {
        if let Some(t) = self.table.as_deref_mut().filter(|t| t.open) {
            if let Some(cell) = t.cell.as_mut() {
                return Some(cell);
            }
            if let Some((caption, _)) = t.caption.as_mut() {
                return Some(caption);
            }
        }
        self.list
            .as_deref_mut()
            .filter(|l| l.open)
            .and_then(|l| l.item.as_mut())
    }
}

/// Which children of an element are lowered.
#[derive(Clone, Copy)]
enum Lowered {
    All,
    None,
    /// This child and every one after it. A note reference hides only the label before this child
    /// (`Lowerer::label_end`).
    From(NodeId),
}

enum AnchorAction {
    /// The anchor became a footnote; its content is not prose.
    Note,
    /// The anchor links to an archive entry.
    Link(usize),
    Prose,
}

/// What lowering reads from the attributes of formatting that reopened as copies. A copy has
/// no attributes of its own, so this is read from the original once and every copy after it
/// costs a lookup.
struct CopySource {
    dir: Option<TextDirection>,
    /// The complex-CSS ancestor class ids, when the document has complex rules.
    classes: Vec<u32>,
    /// The archive entry a copied link points at, once the first copy of it resolved it.
    link: Option<Option<usize>>,
    /// The `white-space` the original sets, `None` when it inherits.
    white_space: Option<WhiteSpace>,
    /// Whether the original inline element sets CSS `display: block`.
    display_block: bool,
    /// The italics and boldness the original's CSS sets, with descendant selectors matched where
    /// the first copy stands.
    font: ElementFont,
}

/// Note references across the document and the spine. A note goes by its element here, so what
/// leaves the flow is what a reference took and nothing else, whatever ids the document repeats.
struct Notes<'x> {
    defs: Rc<NoteDefs>,
    citations: HashMap<NodeId, Citing>,
    places: Vec<(NodeId, Place)>,
    same_file_referenced: BTreeSet<NodeId>,
    /// Definitions here that an earlier spine file already took.
    cross_file_referenced: BTreeSet<NodeId>,
    /// The links back of the notes here that lead to references in earlier files.
    answered: BTreeMap<NodeId, Answered>,
    /// Definitions a reference has taken so far.
    referenced: BTreeSet<NodeId>,
    /// Definitions left out of the flow in place, in document order.
    skipped: Vec<NodeId>,
    /// What this pass did with the notes here.
    pass: NotePass,
    cross: Option<&'x mut CrossFileFootnotes>,
}

impl Notes<'_> {
    /// Whether `note`, one of this document, leaves the flow for its references. The index and the
    /// earlier files decided that before lowering, so a reference takes a note exactly when the
    /// note does not read in place.
    fn leaves_flow(&self, note: NodeId) -> bool {
        self.same_file_referenced.contains(&note) || self.cross_file_referenced.contains(&note)
    }

    /// What the fragment of a link into this document names.
    fn named_here(&self, fragment: &str) -> Option<NamedNote> {
        let note = self.defs.find(fragment)?;
        if self.defs.is_rich(note) {
            let is_note = self.defs.is_proven_here(note);
            is_note.then_some(NamedNote::Rich(note))
        } else {
            self.leaves_flow(note).then_some(NamedNote::Note(note))
        }
    }

    /// The text of `note`, one of this document, for a reference in it.
    fn take_here(
        &mut self,
        note: NodeId,
        budget: &mut ImportContentBudget,
    ) -> Result<Option<TakenNote>, ImportError> {
        let Some(def) = self.defs.get(note) else {
            return Ok(None);
        };
        let is_first = self.referenced.insert(note);
        let answered = self.answered.get(&note).copied().unwrap_or_default();
        def.take(is_first, answered, budget).map(Some)
    }
}

pub(super) struct DocumentInput<'x, 'a> {
    pub(super) input: &'x SectionInput<'x>,
    /// The notes to print of a document outside the reading order. `None` prints all of it.
    pub(super) only: Option<&'x BTreeSet<NodeId>>,
    pub(super) images: ImageImporter<'x, 'a>,
    pub(super) head: &'x Head,
    pub(super) index: FootnoteIndex,
    pub(super) cross: Option<&'x mut CrossFileFootnotes>,
    pub(super) shared_css_cache: &'x mut ComplexCssRuleCache,
    pub(super) budget: &'x mut ImportContentBudget,
    pub(super) warnings: &'x mut ImportWarningLog,
}

/// The notes that a pass prints, when that is not the whole document.
struct Selection<'x> {
    notes: &'x BTreeSet<NodeId>,
    /// The elements around them, which give them their list, their style, and their direction.
    around: BTreeSet<NodeId>,
}

impl<'x> Selection<'x> {
    fn new(dom: &Dom, notes: &'x BTreeSet<NodeId>) -> Self {
        let mut around = BTreeSet::new();
        // The open elements, each with its children yet to visit.
        let mut open = vec![(ROOT, dom.children(ROOT))];
        while let Some((_, children)) = open.last_mut() {
            let Some(c) = children.next() else {
                open.pop();
                continue;
            };
            if notes.contains(&c) {
                // Around an element that is in the set, every element is.
                for &(n, _) in open.iter().rev() {
                    if !around.insert(n) {
                        break;
                    }
                }
            } else if dom.is_element(c) {
                open.push((c, dom.children(c)));
            }
        }
        Self { notes, around }
    }
}

struct Lowerer<'x, 'a> {
    dom: &'x Dom,
    input: &'x SectionInput<'x>,
    only: Option<Selection<'x>>,
    images: ImageImporter<'x, 'a>,
    head: &'x Head,
    shared_css_cache: &'x mut ComplexCssRuleCache,
    budget: &'x mut ImportContentBudget,
    warnings: &'x mut ImportWarningLog,
    notes: Notes<'x>,
    out: Sections,
    text: TextBlock,
    quote: Option<Quote>,
    ancestors: AncestorStack,
    sheets: Sheets<'x>,
    has_complex_css: bool,
    has_complex_font: bool,
    links: Vec<String>,
    /// Keyed by the original element that reopened copies stand for.
    copy_sources: HashMap<NodeId, CopySource>,
    /// Where each anchor in the flow points, when that is into another file.
    other_file_targets: HashMap<NodeId, OtherFile>,
    is_cover_page: bool,
    is_lightbox_wrapper: bool,
    /// Newlines and indentation of preserved text that wait for the next visible text.
    pending_line: PendingLine,
    /// The open `<pre>` in the flow.
    pre_flow: Option<PreFlow>,
    /// Visible text runs, images, and notes put out so far, which tells whether an element showed
    /// anything.
    shown: usize,
    counts: LoweredCounts,
}

/// The target of a link into another file of the archive.
struct OtherFile {
    path: String,
    /// The link reads as a note reference: an explicit `noteref`, a marker in running text, or
    /// any link into a file named after its notes. Every other link keeps its text.
    may_cite_note: bool,
}

/// Lowers the body of `dom` into sections.
pub(super) fn lower_document(
    dom: &Dom,
    doc: DocumentInput<'_, '_>,
) -> Result<(Vec<ParsedSection>, LoweredCounts), ImportError> {
    let DocumentInput {
        input,
        only,
        images,
        head,
        index,
        cross,
        shared_css_cache,
        budget,
        warnings,
    } = doc;
    let (cross_file_referenced, answered) = cross
        .as_deref()
        .map(|cross| cross.state_of(input.base.file))
        .unwrap_or_default();
    let sheets = Sheets {
        manifest: input.manifest_css_rules,
        local: head.local_css.as_ref(),
    };
    let mut lw = Lowerer {
        dom,
        input,
        only: only.map(|notes| Selection::new(dom, notes)),
        images,
        head,
        shared_css_cache,
        budget,
        warnings,
        notes: Notes {
            defs: index.notes,
            citations: index.citations,
            places: index.places,
            same_file_referenced: index.same_file_referenced,
            referenced: cross_file_referenced.clone(),
            cross_file_referenced,
            answered,
            skipped: Vec::new(),
            pass: NotePass::default(),
            cross,
        },
        out: Sections::new(input),
        text: TextBlock::default(),
        quote: None,
        ancestors: AncestorStack::default(),
        sheets,
        has_complex_css: sheets.has_complex_rules(),
        has_complex_font: sheets.has_complex_font(),
        links: Vec::new(),
        copy_sources: HashMap::new(),
        other_file_targets: HashMap::new(),
        is_cover_page: quire_core::importer::postprocess::path_has_cover_token(input.base.file),
        is_lightbox_wrapper: input.base.file.to_ascii_lowercase().contains(".wrap-"),
        pending_line: PendingLine::default(),
        pre_flow: None,
        shown: 0,
        counts: LoweredCounts::default(),
    };
    lw.scan_note_files()?;
    let body = Ctx {
        is_selected: lw.only.is_none(),
        ..Ctx::default()
    };
    lw.children(ROOT, Lowered::All, body, &mut Scope::default())?;
    lw.counts.missing_split_anchors = input.fragment_splits.map_or(0, |splits| {
        let ids: BTreeSet<&str> = dom.elements().filter_map(|n| dom.attr(n, "id")).collect();
        splits.keys().filter(|id| !ids.contains(**id)).count()
    });
    lw.finish()
}

/// What lowering left out, moved, or flattened, for the book-level summaries.
#[derive(Default)]
pub(super) struct LoweredCounts {
    /// Reading-system `<nav>` lists left out (`SectionInput::skip_reading_system_navs`).
    pub(super) skipped_navs: usize,
    /// TOC fragment splits whose id no element of the document carries.
    pub(super) missing_split_anchors: usize,
    /// Images that stood in the middle of a text and went out below it.
    pub(super) images_moved_out_of_text: usize,
    pub(super) notes: NoteCounts,
}

/// What an element's start effects leave for its children and its end.
struct Entered {
    owned: Owned,
    inner: Ctx,
    lowered: Lowered,
    nested_table: bool,
    /// The element is an `rt`, whose end closes the annotated pair.
    annotation: bool,
    /// The element is the first caption of the open figure.
    caption_role: bool,
    pushed_ancestor: bool,
    display_block: bool,
    wrappers: Wrappers,
    pre: Option<Pre>,
    /// The number of the list item that the element is, when the list goes on after it whatever it
    /// holds.
    resumed_item: Option<u32>,
    /// `Lowerer::shown` before the element.
    shown_before: usize,
}

/// Element-local context flags resolved in `resolve_ctx`.
struct ResolvedCtx {
    pushed_ancestor: bool,
    display_block: bool,
    is_pre_block: bool,
}

/// Where an open `<pre>` puts its lines.
#[derive(Clone, Copy)]
enum Pre {
    /// Into the open cell, caption, or list item run, between the cells of a table as stray
    /// text, or into the lines of an enclosing `<pre>`. Its lines stay line breaks of that run.
    Joined,
    /// Into a preformatted block, through `Lowerer::pre_flow`.
    Flow,
}

/// The lines of the open `<pre>` in the flow that wait to become a preformatted block.
struct PreFlow {
    /// Lines separated by `Inline::LineBreak`, with no leading or trailing break.
    inlines: Vec<Inline>,
    language: Option<String>,
}

/// Section wrappers an element opened, which its end closes.
#[derive(Clone, Copy, Default)]
struct Wrappers {
    notes: bool,
    pg: bool,
    preface: bool,
}

impl Lowerer<'_, '_> {
    fn children(
        &mut self,
        n: NodeId,
        lowered: Lowered,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let dom = self.dom;
        let first = match lowered {
            Lowered::All => dom.children_with_stray_ends(n).next(),
            Lowered::None => None,
            Lowered::From(first) => Some(first),
        };
        let Some(first) = first else {
            return Ok(());
        };
        for c in dom.children_with_stray_ends(n).skip_while(|&c| c != first) {
            let Some(ctx) = self.select(c, ctx, sc) else {
                continue;
            };
            if dom.is_text(c) {
                self.text(dom.text(c), ctx, sc)?;
            } else if let Some(tag) = dom.stray_end(c) {
                self.end_tag(tag, true, sc)?;
            } else {
                self.element(c, ctx, sc)?;
            }
        }
        Ok(())
    }

    /// The context for child `n` of an element in `ctx`, or `None` when it is neither printed nor
    /// around a note that is.
    fn select(&mut self, n: NodeId, mut ctx: Ctx, sc: &mut Scope<'_>) -> Option<Ctx> {
        if let Some(only) = &self.only
            && !ctx.is_selected
        {
            ctx.is_selected = only.notes.contains(&n);
            if !ctx.is_selected && !only.around.contains(&n) {
                self.pass_list_item(n, sc);
                return None;
            }
        }
        Some(ctx)
    }

    /// Lowers element `n` and its subtree. This frame is the one that stays on the stack while
    /// the subtree lowers, so the start and end effects run in frames of their own.
    fn element(&mut self, n: NodeId, ctx: Ctx, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(mut open) = self.enter_element(n, ctx, sc)? else {
            return Ok(());
        };
        {
            let mut child = sc.with(&mut open.owned);
            self.children(n, open.lowered, open.inner, &mut child)?;
            if open.annotation
                && let Some(ruby) = child.ruby.as_deref_mut()
            {
                ruby.text.end_annotation(self.budget)?;
            }
        }
        self.leave_element(n, open, sc)
    }

    /// The start effects of element `n`. `None` when its subtree is not lowered.
    #[inline(never)]
    fn enter_element(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<Option<Entered>, ImportError> {
        let dom = self.dom;
        let tag = dom.tag(n);
        if tag == Tag::Head {
            return Ok(None);
        }
        if dom.self_closed(n) || tag.is_void() {
            self.empty_element(n, tag, ctx, sc)?;
            return Ok(None);
        }
        if dom.pruned(n) {
            return Ok(None);
        }
        if self.input.skip_reading_system_navs && is_reading_system_nav(dom, n) {
            self.counts.skipped_navs += 1;
            return Ok(None);
        }
        let mut inner = ctx;
        let shown_before = self.shown;
        self.mark_section(n, tag, sc);
        if self.skip_consumed_note(n) {
            self.pass_list_item(n, sc);
            return Ok(None);
        }
        let wrappers = self.open_wrappers(n, ctx, &mut inner, sc)?;
        // The table ends before the anchor splits the section, so an unclosed table stays in
        // the chapter it belongs to.
        self.track_table_scope(tag, false, sc)?;
        self.split_at_fragment_anchor(n, tag, wrappers.notes, sc)?;
        let mut owned = Owned::None;
        let caption_role = self.enter_figure(n, &mut owned, sc)?;
        if sc
            .table
            .as_deref()
            .is_some_and(|t| t.open && t.depth == 1 && t.caption.is_some())
            && matches!(
                tag,
                Tag::Caption | Tag::Thead | Tag::Tbody | Tag::Tfoot | Tag::Tr | Tag::Th | Tag::Td
            )
        {
            self.close_table_caption(sc)?;
        }
        if tag.is_block_level() {
            self.pending_line = PendingLine::default();
            self.separate_block_in_run(tag, sc)?;
        }
        let resolved = self.resolve_ctx(n, tag, ctx, &mut inner);
        if resolved.display_block && self.pre_flow.is_none() {
            self.pending_line = PendingLine::default();
            self.separate_block_in_run(Tag::Div, sc)?;
        }
        // A block container ends the open paragraph.
        if tag.is_block_container() && !sc.has_table() && !sc.in_item() && self.text.is_para() {
            self.flush_text_block()?;
        }
        let annotation = self.enter_ruby(n, ctx, &mut inner, &mut owned, sc)?;
        let (lowered, nested_table) = self.open_element(n, tag, ctx, &mut inner, &mut owned, sc)?;
        let is_kept_note =
            tag == Tag::Li && (ctx.in_notes || self.notes.defs.is_rich(n)) && !sc.has_table();
        let resumed_item = sc
            .list()
            .filter(|_| is_kept_note)
            .map(|list| list.state.next_ordinal);
        let pre = if resolved.is_pre_block {
            Some(self.enter_pre(n, sc)?)
        } else {
            None
        };
        Ok(Some(Entered {
            owned,
            inner,
            lowered,
            nested_table,
            annotation,
            caption_role,
            pushed_ancestor: resolved.pushed_ancestor,
            display_block: resolved.display_block,
            wrappers,
            pre,
            resumed_item,
            shown_before,
        }))
    }

    /// The end effects of element `n`, once its subtree is lowered.
    #[inline(never)]
    fn leave_element(
        &mut self,
        n: NodeId,
        open: Entered,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let tag = self.dom.tag(n);
        let is_printed = open.inner.is_selected && self.shown > open.shown_before;
        if is_printed && self.notes.defs.proof(n).is_some() {
            self.notes.pass.printed.insert(n);
        }
        let mut owned = open.owned;
        if let Owned::Ruby(ruby) = owned {
            self.finish_ruby(ruby, sc)?;
            owned = Owned::None;
        }
        if let Some(pre) = open.pre {
            self.leave_pre(pre)?;
        }
        if let Owned::Title(title) = &owned {
            self.out.end_quire_chapter_title(title);
        } else if open.nested_table {
            if let Some(t) = sc.table() {
                t.depth -= 1;
            }
        } else {
            if tag == Tag::Table && !self.dom.closed_by_end_tag(n) {
                // A table its end tag never closed ends with the element around it, or with the
                // document. The paragraph a note between its cells opened is flow outside the
                // table, and the end of that element closes it first.
                self.flush_text_block()?;
            }
            self.end_tag(tag, false, &mut sc.with(&mut owned))?;
        }
        if let Some(item) = open.resumed_item {
            resume_list(item, sc);
        }
        if open.display_block && self.pre_flow.is_none() {
            self.pending_line = PendingLine::default();
            self.separate_block_in_run(Tag::Div, sc)?;
        }
        if open.pushed_ancestor {
            self.ancestors.pop();
        }
        if let Owned::Figure(fig) = owned {
            self.leave_figure(fig)?;
        } else if let Owned::ListFigure(figure) = owned {
            self.leave_list_figure(figure, sc)?;
        } else if open.caption_role {
            self.flush_text_block()?;
            let end = self.figure_position(sc);
            if let Some((_, slot)) = sc.figure.as_deref_mut().and_then(|f| f.caption.as_mut()) {
                *slot = Some(end);
            }
        }
        self.close_wrappers(n, open.wrappers, sc)
    }

    /// The start effect of element `n` that depends on its tag. Returns which of its children
    /// are lowered and whether it is a table nested in the open one.
    fn open_element(
        &mut self,
        n: NodeId,
        tag: Tag,
        ctx: Ctx,
        inner: &mut Ctx,
        owned: &mut Owned,
        sc: &mut Scope<'_>,
    ) -> Result<(Lowered, bool), ImportError> {
        let dom = self.dom;
        match tag {
            Tag::A => match self.anchor_action(n, ctx, sc)? {
                AnchorAction::Note => {
                    let is_marker = || reference_marker(dom, n, ctx.font.style.sup).is_some();
                    let rest = self.label_end(n);
                    match ctx.ruby {
                        // The base keeps a label with more text after it in the same element.
                        Some(RubyMode::Base) if rest.is_some() => {}
                        Some(RubyMode::Base) => {
                            let is_marker = is_marker();
                            let open = sc.ruby.as_deref().filter(|_| !dom.closed_by_end_tag(n));
                            let only_in = open.map(|open| open.text.pair());
                            inner.ruby = Some(RubyMode::Label { is_marker, only_in });
                        }
                        // An annotation keeps its words, whatever they cite.
                        Some(RubyMode::Annotation) if !is_marker() => {}
                        _ => return Ok((rest.map_or(Lowered::None, Lowered::From), false)),
                    }
                }
                AnchorAction::Link(idx) => inner.link = Some(idx),
                AnchorAction::Prose => {}
            },
            Tag::Table => match sc.table() {
                Some(t) => {
                    t.depth += 1;
                    return Ok((Lowered::All, true));
                }
                None => {
                    self.flush_text_block()?;
                    self.flush_list(sc)?;
                    *owned = Owned::Table(Box::new(Table::new(!dom.closed_by_end_tag(n))));
                }
            },
            Tag::Caption if sc.table_at_depth_one() && !sc.in_cell() => {
                self.close_table_caption(sc)?;
                self.close_table_row(sc)?;
                if let Some(t) = sc.table() {
                    t.caption = Some((Slot::default(), inner.align));
                }
            }
            Tag::Thead | Tag::Tbody | Tag::Tfoot | Tag::Tr if sc.table_at_depth_one() => {
                self.close_table_caption(sc)?;
                self.close_table_row(sc)?;
            }
            Tag::Th | Tag::Td if sc.table_at_depth_one() => {
                self.close_table_caption(sc)?;
                self.close_cell(sc)?;
                if let Some(t) = sc.table() {
                    t.row_is_header |= tag == Tag::Th;
                    t.cell = Some(Slot::default());
                }
            }
            Tag::Ol | Tag::Ul if !sc.has_table() => {
                self.flush_text_block()?;
                self.flush_list(sc)?;
                *owned = Owned::List(List::new(list_state(dom, n, tag == Tag::Ol)));
            }
            Tag::Li if !sc.has_table() => {
                if sc.has_list() {
                    self.close_list_item(sc)?;
                    self.start_list_item(n, sc)?;
                    if let Some(list) = sc.list() {
                        list.item = Some(Slot {
                            literal: dom.marked(n, mark::LITERAL),
                            ..Slot::default()
                        });
                    }
                } else {
                    // A stray `<li>` outside a list reads as a paragraph.
                    self.flush_text_block()?;
                    self.begin_para(inner.align, false);
                }
            }
            Tag::P if !sc.has_table() && !sc.in_item() => {
                self.flush_text_block()?;
                let literal = dom.marked(n, mark::LITERAL);
                self.begin_para(inner.align, literal);
            }
            Tag::Dt | Tag::Dd if !sc.has_table() && !sc.in_item() => self.flush_text_block()?,
            _ if tag.heading_level().is_some() && !sc.has_table() => {
                self.flush_text_block()?;
                self.flush_list(sc)?;
                if tag == Tag::H1
                    && self.quote.is_none()
                    && !ctx.in_notes
                    && !self.out.has_blocks()
                    && !self.out.has_quire_chapter_title()
                    && dom.marked(n, mark::CHAPTER_TITLE)
                {
                    self.out.begin_quire_chapter_title();
                    *owned = Owned::Title(String::new());
                } else {
                    self.text.run = tag.heading_level().map(Run::Heading);
                    self.text.align = inner.align;
                    self.text.h6_is_caption = tag == Tag::H6 && dom.marked(n, mark::FIGURE_CAPTION);
                    self.text.in_figure = sc.figure.is_some();
                }
            }
            Tag::Blockquote if !sc.has_table() => {
                self.flush_text_block()?;
                self.flush_list(sc)?;
                self.quote.get_or_insert_with(Quote::default);
            }
            Tag::Image => self.push_image(n, ctx, sc)?,
            _ => {}
        }
        Ok((Lowered::All, false))
    }

    /// The effect of the end tag of `tag`: of the element that just ended, or of a `stray` end
    /// tag that closed nothing. A stray end of a block still ends the open paragraph.
    fn end_tag(&mut self, tag: Tag, stray: bool, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if let Some(t) = sc.table()
            && !t.in_cell_or_caption()
        {
            if tag.is_block_container() {
                t.foreign_depth = t.foreign_depth.saturating_sub(1);
            }
            if tag.is_block_container()
                || tag.heading_level().is_some()
                || matches!(tag, Tag::P | Tag::Blockquote | Tag::Ol | Tag::Ul | Tag::Li)
            {
                self.close_table_stray(sc)?;
            }
        }
        if tag.is_block_level() {
            self.pending_line = PendingLine::default();
            self.separate_block_in_run(tag, sc)?;
        }
        let depth_one = sc.table_at_depth_one();
        let no_table = !sc.has_table();
        match tag {
            Tag::Caption if depth_one => self.close_table_caption(sc)?,
            Tag::Td | Tag::Th if depth_one => self.close_cell(sc)?,
            Tag::Tr if depth_one => self.close_table_row(sc)?,
            Tag::Table if !stray || depth_one => self.flush_table(sc)?,
            Tag::Li if no_table => {
                if sc.in_item() {
                    self.close_list_item(sc)?;
                } else {
                    self.flush_text_block()?;
                }
            }
            Tag::Ol | Tag::Ul if no_table => {
                self.flush_list(sc)?;
            }
            Tag::P | Tag::Dt | Tag::Dd if no_table && !sc.in_item() => self.flush_text_block()?,
            _ if tag.heading_level().is_some() && no_table => self.flush_text_block()?,
            _ if tag.is_block_container() && no_table && !sc.in_item() && self.text.is_para() => {
                self.flush_text_block()?;
            }
            Tag::Body => self.flush_all(sc)?,
            Tag::Blockquote if no_table => {
                self.flush_text_block()?;
                self.flush_list(sc)?;
                self.close_quote()?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A void element, or one written as a self-closing tag (`<p/>`, `<a id="x"/>`). It has no
    /// content, so only its own effect applies.
    fn empty_element(
        &mut self,
        n: NodeId,
        tag: Tag,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        if self.dom.pruned(n) {
            return Ok(());
        }
        self.track_table_scope(tag, true, sc)?;
        self.split_at_fragment_anchor(n, tag, false, sc)?;
        match tag {
            Tag::Th | Tag::Td if sc.table_at_depth_one() => {
                self.close_table_caption(sc)?;
                self.close_cell(sc)?;
                self.budget.add_inlines(1)?;
                if let Some(t) = sc.table() {
                    t.row_is_header |= tag == Tag::Th;
                    t.row.push(Vec::new());
                }
            }
            Tag::Br => self.push_line_break(sc)?,
            Tag::Dt | Tag::Dd if !sc.has_table() && !sc.in_item() => self.flush_text_block()?,
            Tag::Hr if !sc.has_table() => self.push_scene_break(sc)?,
            Tag::Img | Tag::Image => self.push_image(n, ctx, sc)?,
            _ if tag.is_block_level() => {
                self.pending_line = PendingLine::default();
                self.separate_block_in_run(tag, sc)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, txt: &str, ctx: Ctx, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if let Some(title) = sc.title.as_deref_mut() {
            let added = push_bounded_utf8(title, txt, MAX_HTML_TITLE_BYTES);
            if added > 0 {
                self.budget.add_text_bytes(added)?;
            }
            return Ok(());
        }
        if let (Some(open), Some(mode)) = (sc.ruby.as_deref_mut(), ctx.ruby) {
            return open.text.push_text(txt, mode, self.budget);
        }
        if ctx.white_space != WhiteSpace::Collapse {
            return self.preserved_text(txt, ctx, sc);
        }
        self.run_text(txt, true, ctx, sc)
    }

    /// Text under a preserving `white-space`, one line piece at a time.
    fn preserved_text(
        &mut self,
        txt: &str,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        self.budget.add_text_words(txt)?;
        let mut txt = normalize_newlines(txt);
        if ctx.white_space == WhiteSpace::PreserveSpaces {
            txt = Cow::Owned(txt.replace(['\n', '\t'], " "));
        }
        let mut pieces = txt.split('\n').peekable();
        let mut first = true;
        while let Some(piece) = pieces.next() {
            if !std::mem::take(&mut first) {
                self.pending_line.newline();
            }
            let line_start = self.at_line_start(sc);
            // Only a preserving mode keeps whitespace columns; tab stops need where it starts.
            let column = if ctx.white_space.preserves_spaces() {
                self.line_column(sc)
            } else {
                0
            };
            let kept = self.kept_space(sc);
            let budget = &mut *self.budget;
            let line = shape_line(
                piece,
                ctx.white_space,
                kept,
                line_start,
                column,
                pieces.peek().is_none(),
                &mut |extra| budget.add_text_bytes(extra),
            )?;
            if quire_core::model::has_visible_text(&line.text) {
                self.pending_line.indent += line.indent;
                self.run_text(&line.text, false, ctx, sc)?;
            } else if line_start {
                self.pending_line.indent += line.indent;
            } else if !line.text.is_empty() {
                self.run_text(&line.text, false, ctx, sc)?;
            }
        }
        Ok(())
    }

    /// Whether the next text starts a line: newlines wait, or the run it joins has nothing on
    /// its current line yet.
    fn at_line_start(&mut self, sc: &mut Scope<'_>) -> bool {
        if self.pending_line.newlines > 0 {
            return true;
        }
        if let Some(run) = sc.run() {
            return !line_has_content(run);
        }
        sc.has_table() || self.text.run.is_none() || !line_has_content(&self.text.inlines)
    }

    /// The column where the next text starts on its line: the indentation that waits before it
    /// plus what the run it joins already holds on its current line.
    fn line_column(&mut self, sc: &mut Scope<'_>) -> usize {
        let indent = self.pending_line.indent;
        if self.pending_line.newlines > 0 {
            return indent;
        }
        let held = if let Some(slot) = sc.slot() {
            slot.last_line.measure(&slot.inlines)
        } else if sc.has_table() || self.text.run.is_none() {
            0
        } else {
            self.text.last_line.measure(&self.text.inlines)
        };
        held + indent
    }

    /// Puts the newlines that wait before visible text into the run it joins, and returns the
    /// indentation that opens its line. Newlines with nothing before them on the line add
    /// nothing.
    fn take_pending_line(&mut self, sc: &mut Scope<'_>) -> Result<String, ImportError> {
        let pending = std::mem::take(&mut self.pending_line);
        if pending.newlines > 0 {
            self.end_line(sc);
            if let Some(run) = sc.run() {
                if line_has_content(run) {
                    push_line_break_inline(run, self.budget)?;
                }
            } else if !sc.has_table()
                && self.text.run.is_some()
                && line_has_content(&self.text.inlines)
            {
                if self.pre_flow.is_some() {
                    for _ in 0..pending.newlines {
                        self.budget.add_inlines(1)?;
                        self.text.inlines.push(Inline::LineBreak);
                    }
                } else if pending.newlines >= 2
                    && let Some(Run::Para { literal }) = self.text.run
                {
                    let align = self.text.align;
                    self.flush_text_block()?;
                    self.begin_para(align, literal);
                } else {
                    push_line_break_inline(&mut self.text.inlines, self.budget)?;
                }
            }
        }
        Ok(pending.indent_text(self.kept_space(sc)))
    }

    /// How the kept spaces of preserved text that reaches the open run are stored: as they are
    /// in the lines of a `<pre>` in the flow, as no-break spaces in prose.
    fn kept_space(&mut self, sc: &mut Scope<'_>) -> KeptSpace {
        if self.pre_flow.is_some() && sc.run().is_none() && !sc.has_table() {
            KeptSpace::Literal
        } else {
            KeptSpace::NoBreak
        }
    }

    /// Text that reaches the open run. `collapse` is false for preserved text, which arrives
    /// already shaped.
    fn run_text(
        &mut self,
        txt: &str,
        collapse: bool,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let visible = quire_core::model::has_visible_text(txt);
        self.shown += usize::from(visible);
        if let Some(t) = sc.table()
            && !t.in_cell_or_caption()
        {
            if !t.unclosed || t.foreign_depth == 0 {
                // Text directly in the table, a row group, or a row sits between cells. It
                // neither joins a cell nor ends the table.
                if !visible && t.stray.is_empty() {
                    return Ok(());
                }
                return push_styled_text(&mut t.stray, txt, ctx.font.style, self.budget);
            }
            if !visible {
                return Ok(());
            }
            // Visible prose in a block container after the rows of an unclosed table ends it.
            self.flush_table(sc)?;
        }
        if !sc.has_table() && self.text.run.is_none() && sc.run().is_none() {
            if !visible {
                return Ok(());
            }
            self.begin_para(ctx.block_align, ctx.in_pre);
        }
        if !collapse && self.kept_space(sc) == KeptSpace::Literal {
            return self.preformatted_text(txt, visible, ctx, sc);
        }
        let opens_indented = !collapse && visible && self.pending_line.indent > 0;
        let shaped: String;
        let txt = if visible && !self.pending_line.is_empty() {
            let mut line = self.take_pending_line(sc)?;
            line.push_str(txt);
            shaped = line;
            shaped.as_str()
        } else {
            txt
        };
        let budget = &mut *self.budget;
        let push = |run: &mut Vec<Inline>, budget: &mut ImportContentBudget| {
            if collapse {
                push_styled_text(run, txt, ctx.font.style, budget)
            } else {
                push_styled_inlines(run, txt.to_string(), ctx.font.style, budget)
            }
        };
        if let Some(t) = sc.table() {
            if let Some(cell) = t.cell.as_mut() {
                if visible {
                    t.beside.saw_text(cell);
                }
                note_opening_indent(&mut cell.keeps_indent, &cell.inlines, opens_indented);
                return push(&mut cell.inlines, budget);
            }
            if let Some((caption, _)) = t.caption.as_mut() {
                note_opening_indent(&mut caption.keeps_indent, &caption.inlines, opens_indented);
                return push(&mut caption.inlines, budget);
            }
        }
        if let Some(list) = sc.list()
            && let Some(item) = list.item.as_mut()
        {
            if visible {
                list.beside.saw_text(item);
            }
            note_opening_indent(&mut item.keeps_indent, &item.inlines, opens_indented);
            return push(&mut item.inlines, budget);
        }
        if sc.has_table() {
            return Ok(());
        }
        if visible {
            self.text.saw_text();
        }
        let text = &mut self.text;
        note_opening_indent(&mut text.keeps_indent, &text.inlines, opens_indented);
        push(&mut text.inlines, budget)
    }

    /// Shaped text of a `<pre>` in the flow, which joins the open paragraph that gathers its
    /// lines. Every space stays, at the start of a line too, and the indentation that opens a
    /// line stays outside the styling of the text after it.
    fn preformatted_text(
        &mut self,
        txt: &str,
        visible: bool,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let indent = if visible && !self.pending_line.is_empty() {
            self.take_pending_line(sc)?
        } else {
            String::new()
        };
        if visible {
            self.text.saw_text();
        }
        let run = &mut self.text.inlines;
        for (piece, style) in [
            (indent.as_str(), TextStyle::default()),
            (txt, ctx.font.style),
        ] {
            if piece.is_empty() {
                continue;
            }
            let mut styled = Vec::with_capacity(1);
            push_styled_inlines(&mut styled, piece.to_string(), style, self.budget)?;
            for inline in styled {
                // Text split by an element that adds nothing (`<span>`) stays one run under one styling.
                let rest = match run.last_mut() {
                    Some(last) => merge_same_style(last, inline),
                    None => Some(inline),
                };
                run.extend(rest);
            }
        }
        Ok(())
    }

    /// Records what `<body>` and a leading `<section>` say about the section they open.
    fn mark_section(&mut self, n: NodeId, tag: Tag, sc: &Scope<'_>) {
        let dom = self.dom;
        if tag == Tag::Body {
            if let Some(kind) = explicit_section_kind(dom, n) {
                self.out.set_explicit_node_kind(kind);
            }
            if dom.attr(n, "class").is_some_and(has_cover_token)
                || dom.attr(n, "type").is_some_and(has_cover_token)
            {
                self.is_cover_page = true;
            }
        } else if tag == Tag::Section
            && !self.out.has_blocks()
            && self.quote.is_none()
            && !sc.has_table()
        {
            if let Some(kind) = explicit_section_kind(dom, n) {
                self.out.set_explicit_node_kind(kind);
            }
            if dom.marked(n, mark::UNTITLED) {
                self.out.mark_untitled();
            }
        }
    }

    /// A note definition leaves the flow only when a reference in this file or an earlier one
    /// takes that very element; other notes, another element that repeats a note's id, and
    /// `epub:type="note"` sidebars read in place.
    fn skip_consumed_note(&mut self, n: NodeId) -> bool {
        let leaves_flow = self.notes.leaves_flow(n);
        if leaves_flow {
            self.notes.skipped.push(n);
            let is_taken = self.notes.referenced.contains(&n);
            self.out.push_skipped_note(n, is_taken);
        }
        leaves_flow
    }

    /// Opens the endnotes, Project Gutenberg boilerplate, or preface section that `n` wraps.
    fn open_wrappers(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        inner: &mut Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<Wrappers, ImportError> {
        let dom = self.dom;
        let mut opened = Wrappers::default();
        if !ctx.in_notes
            && !ctx.in_pg_boilerplate
            && self.quote.is_none()
            && !sc.has_table()
            && dom.marked(n, mark::NOTES)
        {
            self.flush_all(sc)?;
            let split = self.input.fragment_splits.and_then(|splits| {
                let id = dom.attr(n, "id")?;
                let &title = splits.get(id)?;
                Some((id.to_string(), title.to_string()))
            });
            self.out.open_notes(split, self.budget)?;
            inner.in_notes = true;
            opened.notes = true;
        }
        if !ctx.in_pg_boilerplate
            && let Some(pg_title) = pg_boilerplate_title(dom, n)
        {
            self.flush_all(sc)?;
            self.out
                .open_pg_boilerplate(self.input, &self.head.title, pg_title, self.budget)?;
            inner.in_pg_boilerplate = true;
            opened.pg = true;
        }
        if self.input.isolate_preface_container
            && !inner.in_pg_boilerplate
            && !ctx.in_preface
            && !self.out.saw_preface()
            && self.out.is_empty()
            && dom.marked(n, mark::FRONTMATTER)
        {
            self.flush_all(sc)?;
            self.out.open_preface(self.budget)?;
            inner.in_preface = true;
            opened.preface = true;
        }
        Ok(opened)
    }

    fn close_wrappers(
        &mut self,
        n: NodeId,
        opened: Wrappers,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        if opened.notes {
            self.flush_all(sc)?;
            self.close_quote()?;
            self.out.close_notes(
                &self.notes.referenced,
                self.dom.closed_by_end_tag(n),
                self.budget,
            )?;
        }
        if opened.preface {
            self.flush_all(sc)?;
            self.out.close_preface(self.budget)?;
        }
        if opened.pg {
            self.flush_all(sc)?;
            self.out.close_pg_boilerplate(self.budget)?;
        }
        Ok(())
    }

    /// Fills in the direction, alignment, text style, white-space, and display flags that `n`
    /// gives its children.
    fn resolve_ctx(&mut self, n: NodeId, tag: Tag, ctx: Ctx, inner: &mut Ctx) -> ResolvedCtx {
        let dom = self.dom;
        let (base_align, base_dir) = if tag.is_inline() {
            (ctx.align, ctx.dir)
        } else {
            (ctx.block_align, ctx.block_dir)
        };
        let own_dir = match dom.copy_of(n) {
            Some(original) => self.copy_source(original).dir,
            None => element_dir(dom, n),
        };
        inner.dir = own_dir.or(base_dir);
        if self.budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        let sheets = self.sheets;
        let copied_font = dom
            .copy_of(n)
            .map(|original| self.copy_source(original).font);
        let matched =
            if copied_font.is_none() && (self.has_complex_font || tag.is_align_container()) {
                match_complex_rules(
                    dom,
                    n,
                    &mut self.ancestors,
                    sheets,
                    self.shared_css_cache,
                    self.budget,
                )
            } else {
                ComplexMatch::default()
            };
        let align_entry = tag
            .is_align_container()
            .then(|| resolve_element_align(dom, n, &matched, sheets, self.is_rtl(inner.dir)));
        let font = copied_font.unwrap_or_else(|| resolve_element_font(dom, n, &matched, sheets));
        inner.font = ctx.font.enter(tag, font);
        let pushed_ancestor = if self.has_complex_css && !self.budget.is_complex_css_exhausted() {
            let classes = match dom.copy_of(n) {
                Some(original) => self.copy_source(original).classes.clone(),
                None => ancestor_class_ids(dom, n, sheets),
            };
            self.ancestors.push(dom.name(n), classes, self.budget)
        } else {
            false
        };
        if self.budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        let own_white_space = match dom.copy_of(n) {
            Some(original) => self.copy_source(original).white_space,
            None => resolve_element_white_space(dom, n, sheets),
        };
        let display_block = if tag.is_inline() {
            match dom.copy_of(n) {
                Some(original) => self.copy_source(original).display_block,
                None => resolve_element_is_display_block(dom, n, sheets),
            }
        } else {
            false
        };
        inner.white_space = own_white_space.unwrap_or(ctx.white_space);
        let is_pre_block = tag == Tag::Pre
            || (own_white_space == Some(WhiteSpace::Pre)
                && !tag.is_inline()
                && !matches!(
                    tag,
                    Tag::Html
                        | Tag::Body
                        | Tag::Table
                        | Tag::Thead
                        | Tag::Tbody
                        | Tag::Tfoot
                        | Tag::Tr
                        | Tag::Td
                        | Tag::Th
                        | Tag::Caption
                        | Tag::Ol
                        | Tag::Ul
                        | Tag::Li
                )
                && tag.heading_level().is_none());
        inner.in_pre |= is_pre_block;
        inner.align = match align_entry {
            None | Some(AlignEntry::Inherit) => base_align,
            Some(AlignEntry::Clear) => None,
            Some(AlignEntry::Set(src)) => Some(src),
        };
        if tag != Tag::P && tag.heading_level().is_none() {
            if !tag.is_inline() {
                inner.block_align = inner.align;
                inner.block_dir = inner.dir;
            } else if own_dir.is_some() {
                inner.block_dir = own_dir;
            }
        }
        ResolvedCtx {
            pushed_ancestor,
            display_block,
            is_pre_block,
        }
    }

    /// Starts a ruby annotation at its root, or applies the role of an element inside one.
    /// Returns whether `n` is an `rt`, whose end closes the annotated pair.
    fn enter_ruby(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        inner: &mut Ctx,
        owned: &mut Owned,
        sc: &mut Scope<'_>,
    ) -> Result<bool, ImportError> {
        let dom = self.dom;
        if ctx.ruby.is_some() {
            match ruby_role(dom, n) {
                RubyRole::Rb => {
                    if let Some(open) = sc.ruby.as_deref_mut() {
                        open.text.begin_base(self.budget)?;
                    }
                    inner.ruby = Some(RubyMode::Base);
                }
                RubyRole::Rt => {
                    inner.ruby = Some(RubyMode::Annotation);
                    return Ok(true);
                }
                RubyRole::Rp => inner.ruby = Some(RubyMode::Parenthesis),
                RubyRole::Other => {}
            }
        } else if is_ruby_root(dom, n) {
            if !sc.has_table() {
                self.begin_para_for_inline_object(ctx.block_align, sc);
            }
            *owned = Owned::Ruby(OpenRuby {
                text: RubyText::default(),
                style: inner.font.style,
                block_align: ctx.block_align,
            });
            inner.ruby = Some(RubyMode::Base);
        }
        Ok(false)
    }

    /// What copies of `original` read from its attributes, read from them the first time.
    fn copy_source(&mut self, original: NodeId) -> &mut CopySource {
        let (dom, sheets) = (self.dom, self.sheets);
        self.copy_sources.entry(original).or_insert_with(|| {
            let matched = if self.has_complex_font {
                match_complex_rules(
                    dom,
                    original,
                    &mut self.ancestors,
                    sheets,
                    self.shared_css_cache,
                    self.budget,
                )
            } else {
                ComplexMatch::default()
            };
            CopySource {
                dir: element_dir(dom, original),
                classes: if self.has_complex_css && !self.budget.is_complex_css_exhausted() {
                    ancestor_class_ids(dom, original, sheets)
                } else {
                    Vec::new()
                },
                link: None,
                white_space: resolve_element_white_space(dom, original, sheets),
                display_block: dom.tag(original).is_inline()
                    && resolve_element_is_display_block(dom, original, sheets),
                font: resolve_element_font(dom, original, &matched, sheets),
            }
        })
    }

    /// Opens anchor `n`. A copy of a reopened link points where its original does, which
    /// never names a fragment, so it is resolved once for all copies.
    fn anchor_action(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<AnchorAction, ImportError> {
        let Some(original) = self.dom.copy_of(n) else {
            return self.open_anchor(n, ctx, sc);
        };
        let link = match self.copy_source(original).link {
            Some(link) => link,
            None => {
                let link = match self.open_anchor(original, ctx, sc)? {
                    AnchorAction::Link(idx) => Some(idx),
                    AnchorAction::Note | AnchorAction::Prose => None,
                };
                self.copy_source(original).link = Some(link);
                link
            }
        };
        Ok(link.map_or(AnchorAction::Prose, AnchorAction::Link))
    }

    fn is_rtl(&self, dir: Option<TextDirection>) -> bool {
        let meta = &self.head.meta;
        match dir {
            Some(TextDirection::Rtl) => true,
            Some(TextDirection::Ltr) => false,
            None => {
                meta.dir == Some(TextDirection::Rtl)
                    || (meta.dir.is_none()
                        && (meta
                            .lang
                            .as_deref()
                            .is_some_and(quire_core::model::is_rtl_language)
                            || self.input.book_is_rtl))
            }
        }
    }

    fn push_complex_css_budget_warning(&mut self) {
        self.warnings
            .push_structured_summary(StructuredWarning::from(
                WarningDetail::EpubComplexCssBudgetReached {
                    path: short_path(self.input.base.file).into_owned(),
                },
            ));
    }

    /// Notes that an inline object (a footnote or ruby) landed in the run it was appended to.
    fn mark_inline_target_visible(&mut self, sc: &mut Scope<'_>) {
        self.shown += 1;
        if let Some(t) = sc.table() {
            if let Some(cell) = t.cell.as_mut() {
                t.beside.saw_text(cell);
            }
            // Caption text does not end the leading-image run of the table body.
            return;
        }
        if let Some(list) = sc.list()
            && let Some(item) = list.item.as_mut()
        {
            list.beside.saw_text(item);
            return;
        }
        self.text.saw_text();
    }

    /// Opens a paragraph for a footnote or ruby that arrives outside any open text run.
    fn begin_para_for_inline_object(&mut self, align: Option<AlignSource>, sc: &mut Scope<'_>) {
        if sc.run().is_none() && self.text.run.is_none() {
            self.begin_para(align, false);
        }
    }

    fn begin_para(&mut self, align: Option<AlignSource>, literal: bool) {
        self.text.run = Some(Run::Para { literal });
        self.text.align = align;
    }

    /// Inside a cell, caption, or list item, or inside a paragraph or heading that a block does
    /// not end (`<h2>Part<div>One</div></h2>`), a nested block only separates its text from its
    /// neighbours: with a space, or with a newline around a `<pre>`, whose lines stay lines.
    fn separate_block_in_run(&mut self, tag: Tag, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        self.end_line(sc);
        let in_table = sc.has_table();
        let run = match sc.run() {
            Some(run) => run,
            None if !in_table && self.text.run.is_some() => &mut self.text.inlines,
            None => return Ok(()),
        };
        if tag == Tag::Pre {
            if line_has_content(run) {
                self.pending_line.newline();
            }
        } else if !run.is_empty() && !ends_with_space_or_break(run) {
            push_styled_text(run, " ", TextStyle::default(), self.budget)?;
        }
        Ok(())
    }

    /// Opens `<pre>` element `n`: its lines join the open run, or else become a preformatted
    /// block.
    fn enter_pre(&mut self, n: NodeId, sc: &mut Scope<'_>) -> Result<Pre, ImportError> {
        if sc.run().is_some() || sc.has_table() || self.pre_flow.is_some() {
            return Ok(Pre::Joined);
        }
        self.flush_text_block()?;
        self.pre_flow = Some(PreFlow {
            inlines: Vec::new(),
            language: pre_language(self.dom, n),
        });
        Ok(Pre::Flow)
    }

    /// Closes a `<pre>`; one in the flow puts out its preformatted block.
    fn leave_pre(&mut self, pre: Pre) -> Result<(), ImportError> {
        if let Pre::Flow = pre {
            self.flush_text_block()?;
            self.push_preformatted();
            self.pre_flow = None;
        }
        Ok(())
    }

    /// Adds a finished paragraph of the open `<pre>` as its next lines. Trailing spaces on code
    /// lines stay intact to match Markdown, DOCX, and `normalize_preformatted`.
    fn append_preformatted_lines(&mut self, mut run: Vec<Inline>) -> Result<(), ImportError> {
        run.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
        while matches!(run.last(), Some(Inline::LineBreak)) {
            run.pop();
        }
        if !has_visible_inlines(&run) {
            return Ok(());
        }
        let Some(flow) = self.pre_flow.as_mut() else {
            return Ok(());
        };
        if flow.inlines.is_empty() {
            self.budget.add_blocks(1)?;
        } else {
            self.budget.add_inlines(1)?;
            flow.inlines.push(Inline::LineBreak);
        }
        let start = run
            .iter()
            .position(|i| !matches!(i, Inline::LineBreak))
            .unwrap_or(run.len());
        flow.inlines.extend(run.drain(start..));
        Ok(())
    }

    /// Puts out the lines the open `<pre>` gathered so far as a preformatted block.
    fn push_preformatted(&mut self) {
        let Some(flow) = self.pre_flow.as_mut() else {
            return;
        };
        if flow.inlines.is_empty() {
            return;
        }
        let block = Block::Preformatted {
            content: quire_core::model::normalize_preformatted(std::mem::take(&mut flow.inlines)),
            language: flow.language.clone(),
        };
        self.push_block_in_place(block, None);
    }

    /// The line of the open cell, caption, or list item, or else of the open paragraph or heading.
    fn text_line<'t>(&'t mut self, sc: &'t mut Scope<'_>) -> Option<&'t mut TextLine> {
        if sc.slot().is_some() {
            return sc.slot().map(|slot| &mut slot.line);
        }
        (!sc.has_table()).then_some(&mut self.text.line)
    }

    /// The text after this starts a new line of the open run.
    fn end_line(&mut self, sc: &mut Scope<'_>) {
        if let Some(line) = self.text_line(sc) {
            line.end();
        }
    }

    fn push_line_break(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if self.pending_line.newlines > 0 {
            self.take_pending_line(sc)?;
        }
        self.end_line(sc);
        self.pending_line = PendingLine::default();
        if let Some(t) = sc.table() {
            if let Some(run) = t
                .cell
                .as_mut()
                .map(|c| &mut c.inlines)
                .or(t.caption.as_mut().map(|c| &mut c.0.inlines))
            {
                push_line_break_inline(run, self.budget)?;
            } else if !t.stray.is_empty() && !ends_with_space_or_break(&t.stray) {
                push_styled_text(&mut t.stray, " ", TextStyle::default(), self.budget)?;
            }
        } else if let Some(run) = sc.run() {
            push_line_break_inline(run, self.budget)?;
        } else if self.text.run.is_some() {
            if !self.text.has_visible && self.pre_flow.is_none() {
                return Ok(());
            }
            push_line_break_inline(&mut self.text.inlines, self.budget)?;
        }
        Ok(())
    }

    fn push_scene_break(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if sc.in_item() {
            return self.push_line_break(sc);
        }
        if let Some(list) = sc.list() {
            self.budget.add_blocks(1)?;
            list.beside.push(Block::SceneBreak, None);
            return Ok(());
        }
        self.flush_text_block()?;
        self.budget.add_blocks(1)?;
        self.push_block(Block::SceneBreak, None);
        Ok(())
    }

    fn push_image(&mut self, n: NodeId, ctx: Ctx, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let dom = self.dom;
        if dom
            .attr(n, "class")
            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
        {
            self.is_lightbox_wrapper = true;
        }
        let mut emitted = Vec::with_capacity(1);
        let link = ctx.link.map(|i| self.links[i].as_str());
        self.images
            .push_image(dom, n, link, self.budget, self.warnings, &mut emitted)?;
        self.shown += emitted.len();
        // An image after `<br/>`, a preserved newline, or a block boundary, or itself styled
        // `display: block`, stands on a line of its own in every kind of run. The edges of an
        // inline ancestor styled that way are block boundaries; the inside of it is a line like
        // any other.
        let on_own_line = self.pending_line.newlines > 0
            || self.text_line(sc).is_none_or(|line| !line.has_text)
            || resolve_element_is_display_block(dom, n, self.sheets);
        if let Some(t) = sc.table() {
            for image in emitted {
                t.beside.push_image(t.cell.as_mut(), image, on_own_line);
            }
            return Ok(());
        }
        if let Some(list) = sc.list() {
            let images = emitted.len();
            for image in emitted {
                list.beside
                    .push_image(list.item.as_mut(), image, on_own_line);
            }
            if images > 0 && list.item.is_none() {
                list.split_at_images(images);
            }
            return Ok(());
        }
        // A mid-sentence inline image never shatters its sentence or heading, so it goes out
        // right after its block. An image at the start of a paragraph (`<p><img/>Text</p>`) or on
        // its own line in one keeps its place ahead of the text that follows it.
        if self.text.has_visible && self.text.run.is_some() {
            if let Some(Run::Para { literal }) = self.text.run
                && on_own_line
            {
                let line = &mut self.text.inlines;
                while line.len() > 1 && !has_visible_inlines(&line[line.len() - 1..]) {
                    line.pop();
                }
                self.pending_line = PendingLine::default();
                let align = self.text.align;
                self.flush_text_block()?;
                for blk in emitted {
                    self.push_block(blk, None);
                }
                self.begin_para(align, literal);
            } else {
                self.text.line.saw_images(emitted.len(), on_own_line);
                self.text.post_images.extend(emitted);
            }
        } else if self.text.heading().is_some() {
            self.text.pre_images.extend(emitted);
        } else {
            for blk in emitted {
                self.push_block(blk, None);
            }
        }
        Ok(())
    }

    /// Appends a closed ruby annotation where its text belongs.
    fn finish_ruby(&mut self, open: OpenRuby, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        // Between the cells of a table the ruby is stray table text, as plain text there is.
        if let Some(t) = sc.table()
            && !t.in_cell_or_caption()
        {
            if !t.unclosed || t.foreign_depth == 0 {
                let before = t.stray.len();
                open.text
                    .finish_into(&mut t.stray, open.style, self.budget)?;
                self.shown += t.stray.len() - before;
                return Ok(());
            }
            self.flush_table(sc)?;
        }
        // A block inside the ruby may have ended the run its text was for.
        if !sc.has_table() {
            self.begin_para_for_inline_object(open.block_align, sc);
        }
        let target = sc.run().unwrap_or(&mut self.text.inlines);
        let before = target.len();
        open.text.finish_into(target, open.style, self.budget)?;
        if target.len() > before {
            self.mark_inline_target_visible(sc);
        }
        Ok(())
    }

    /// Appends a finished block to the open blockquote, or to the current section. Lines the open
    /// `<pre>` gathered before it go out first.
    fn push_block(&mut self, block: Block, css_class: Option<OriginId>) {
        self.push_preformatted();
        self.push_block_in_place(block, css_class);
    }

    fn push_block_in_place(&mut self, block: Block, css_class: Option<OriginId>) {
        if let Some(quote) = self.quote.as_mut() {
            quote.blocks.push(block);
            quote.origins.push(css_class);
        } else {
            let origin = css_class.map_or(BlockAlignOrigin::None, BlockAlignOrigin::CssClass);
            self.out.push_block(block, origin);
        }
    }

    fn close_quote(&mut self) -> Result<(), ImportError> {
        if let Some(quote) = self.quote.take()
            && !quote.blocks.is_empty()
        {
            self.budget.add_blocks(1)?;
            self.out.push_block(
                Block::BlockQuote(quote.blocks),
                BlockAlignOrigin::Quote(quote.origins),
            );
        }
        Ok(())
    }

    fn flush_all(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        self.flush_text_block()?;
        self.flush_list(sc)?;
        self.flush_table(sc)
    }

    fn flush_text_block(&mut self) -> Result<(), ImportError> {
        let text = std::mem::take(&mut self.text);
        self.counts.images_moved_out_of_text += text.line.interrupting_images;
        let align = text.align.map(|s| s.align);
        let css_cls = text.align.and_then(|s| s.css_class);
        match text.run {
            Some(Run::Heading(level)) => {
                let cleaned = normalize_inlines(text.inlines);
                let visible_heading = has_visible_inlines(&cleaned);
                let had_pre_images = !text.pre_images.is_empty();
                for img in text.pre_images {
                    if !visible_heading || self.quote.is_some() {
                        self.push_block(img, None);
                    } else {
                        self.out.push_block(img, BlockAlignOrigin::HeadingLeadImage);
                    }
                }
                if visible_heading {
                    if level == 6
                        && !text.in_figure
                        && self.quote.is_none()
                        && !had_pre_images
                        && (text.h6_is_caption || looks_like_figure_caption_heading(&cleaned))
                        && let Some(cap_slot) = self.out.last_uncaptioned_image_mut()
                    {
                        let caption = format_caption_blocks(&[Block::Heading {
                            level,
                            content: cleaned,
                            align,
                        }]);
                        if !caption.is_empty() {
                            *cap_slot = Some(caption);
                        }
                    } else {
                        self.budget.add_blocks(1)?;
                        let blk = Block::Heading {
                            level,
                            content: cleaned,
                            align,
                        };
                        self.push_block(blk, css_cls);
                    }
                }
            }
            Some(Run::Para { .. }) if self.pre_flow.is_some() => {
                self.append_preformatted_lines(text.inlines)?;
            }
            Some(Run::Para { literal }) => {
                let cleaned = clean_run(text.inlines, literal || text.keeps_indent);
                if has_visible_inlines(&cleaned) {
                    self.budget.add_blocks(1)?;
                    let mut plain = String::new();
                    for i in &cleaned {
                        i.plain_text(&mut plain);
                    }
                    if !literal && is_text_scene_break(&plain) && !has_ruby_or_footnote(&cleaned) {
                        self.push_block(Block::SceneBreak, None);
                    } else {
                        self.push_block(Block::aligned_paragraph(cleaned, align), css_cls);
                    }
                }
            }
            None => {}
        }
        for img in text.post_images {
            self.push_block(img, None);
        }
        Ok(())
    }

    /// Counts list item `n`, which is not in the flow, so the item after it keeps its number.
    fn pass_list_item(&mut self, n: NodeId, sc: &mut Scope<'_>) {
        if !self.dom.is_element(n) || self.dom.tag(n) != Tag::Li || sc.has_table() {
            return;
        }
        if let Some(List { state, .. }) = sc.list() {
            let value = self.dom.attr(n, "value").and_then(parse_ordinal);
            let number = value.or(state.resume_at).unwrap_or(state.next_ordinal);
            state.resume_at = Some(number.saturating_add(1));
        }
    }

    /// Starts item `n` of the open list. Its number is its `value`, else `ListState::resume_at`, else
    /// the next one. The first item gives the list its start. A later one that breaks the count, or
    /// that follows images of their own, ends the list so far, with what stands beside it, and
    /// starts a new one with its number.
    fn start_list_item(&mut self, n: NodeId, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(list) = sc.list() else {
            return Ok(());
        };
        let follows_images = std::mem::take(&mut list.split_before_next);
        let resume_at = list.state.resume_at.take();
        let value = self.dom.attr(n, "value").and_then(parse_ordinal);
        let next = list.state.next_ordinal;
        let number = value.or(resume_at).filter(|_| list.state.ordered);
        list.state.next_ordinal = number.unwrap_or(next);
        if list.items.is_empty() {
            list.state.start = number.or(list.state.start);
        } else if follows_images || list.state.next_ordinal != next {
            let block = list.take_block();
            let beside = std::mem::take(&mut list.beside);
            list.state.start = list.state.ordered.then_some(list.state.next_ordinal);
            return self.push_beside(beside, Some(block));
        }
        Ok(())
    }

    /// Ends the open list item. An item with nothing visible (only whitespace, bidi marks, or
    /// line breaks) is dropped. One that holds an image still counts in an ordered list.
    fn close_list_item(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(list) = sc.list() else {
            return Ok(());
        };
        let Some(item) = list.item.take() else {
            return Ok(());
        };
        let literal = item.literal;
        let images = item.images;
        let mut cleaned = item.cleaned();
        if !literal {
            strip_leading_list_bullet(&mut cleaned);
        }
        if has_visible_inlines(&cleaned) {
            self.budget.add_blocks(1)?;
            list.items.push(cleaned);
            if list.state.ordered {
                list.state.next_ordinal = list.state.next_ordinal.saturating_add(1);
            }
        } else if images > 0 {
            if list.state.ordered {
                list.state.resume_at = Some(list.state.next_ordinal.saturating_add(1));
            }
            list.split_at_images(images);
        }
        Ok(())
    }

    /// Ends the open list. Returns its state after the last item, whether an item was open
    /// (and its literal flag), and whether it emitted any item.
    fn flush_list(
        &mut self,
        sc: &mut Scope<'_>,
    ) -> Result<Option<(ListState, Option<bool>, bool)>, ImportError> {
        let open_item = sc.list().and_then(|l| l.item.as_ref().map(|i| i.literal));
        self.close_list_item(sc)?;
        let Some(list) = sc.list() else {
            return Ok(None);
        };
        list.open = false;
        let beside = std::mem::take(&mut list.beside);
        let state = list.state;
        let emitted_items = !list.items.is_empty();
        let block = emitted_items.then(|| list.take_block());
        self.push_beside(beside, block)?;
        Ok(Some((state, open_item, emitted_items)))
    }

    /// Pushes a finished list or table with the blocks that go out before and after it.
    fn push_beside(&mut self, beside: Beside, block: Option<Block>) -> Result<(), ImportError> {
        self.counts.images_moved_out_of_text += beside.interrupting_images;
        let (leading, trailing): (Vec<_>, Vec<_>) =
            beside.blocks.into_iter().partition(|(lead, ..)| *lead);
        for (_, blk, origin) in leading {
            self.push_block(blk, origin);
        }
        if let Some(block) = block {
            self.budget.add_blocks(1)?;
            self.push_block(block, None);
        }
        for (_, blk, origin) in trailing {
            self.push_block(blk, origin);
        }
        Ok(())
    }

    fn close_table_caption(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(t) = sc.table() else {
            return Ok(());
        };
        let Some((caption, align_src)) = t.caption.take() else {
            return Ok(());
        };
        let cleaned = caption.cleaned();
        if has_visible_inlines(&cleaned) {
            self.budget.add_blocks(1)?;
            let blk = Block::aligned_paragraph(cleaned, align_src.map(|s| s.align));
            t.beside.push(blk, align_src.and_then(|s| s.css_class));
        }
        Ok(())
    }

    /// Emits text found between rows or cells as a paragraph beside the table: above it while
    /// no cell has shown text, below it afterwards.
    fn close_table_stray(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(t) = sc.table() else {
            return Ok(());
        };
        if t.stray.is_empty() {
            return Ok(());
        }
        let cleaned = normalize_inlines(std::mem::take(&mut t.stray));
        if has_visible_inlines(&cleaned) {
            self.budget.add_blocks(1)?;
            t.beside.push(Block::paragraph(cleaned), None);
        }
        Ok(())
    }

    /// Ends the open cell. Every table boundary comes through here, so text found between
    /// cells is settled here too. A cell with nothing visible (only whitespace, bidi marks, or
    /// line breaks) keeps its column but holds nothing.
    fn close_cell(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        self.close_table_stray(sc)?;
        let Some(t) = sc.table() else {
            return Ok(());
        };
        if let Some(cell) = t.cell.take() {
            self.budget.add_inlines(1)?;
            let cleaned = cell.cleaned();
            t.row.push(if has_visible_inlines(&cleaned) {
                cleaned
            } else {
                Vec::new()
            });
        }
        Ok(())
    }

    fn close_table_row(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        self.close_cell(sc)?;
        let Some(t) = sc.table() else {
            return Ok(());
        };
        if t.row.iter().any(|c| !c.is_empty()) {
            self.budget.add_blocks(1)?;
            let row = std::mem::take(&mut t.row);
            if t.row_is_header && t.headers.is_empty() && t.rows.is_empty() {
                t.headers = row;
            } else {
                t.rows.push(row);
            }
        } else {
            t.row.clear();
        }
        t.row_is_header = false;
        Ok(())
    }

    fn flush_table(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if !sc.has_table() {
            return Ok(());
        }
        self.close_table_caption(sc)?;
        self.close_table_row(sc)?;
        let Some(t) = sc.table() else {
            return Ok(());
        };
        t.open = false;
        let headers = std::mem::take(&mut t.headers);
        let rows = std::mem::take(&mut t.rows);
        let beside = std::mem::take(&mut t.beside);
        let block =
            (!headers.is_empty() || !rows.is_empty()).then_some(Block::Table { headers, rows });
        self.push_beside(beside, block)
    }

    /// Follows elements inside a table outside its cells and caption.
    ///
    /// A closed table stays whole: block elements between its rows only end the stray text
    /// before them. An unclosed table ends at the block elements that start prose after it,
    /// and at a heading even inside a cell.
    fn track_table_scope(
        &mut self,
        tag: Tag,
        is_void: bool,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let Some(t) = sc.table() else {
            return Ok(());
        };
        if t.in_cell_or_caption() {
            if t.unclosed && tag.heading_level().is_some() {
                self.flush_table(sc)?;
            }
            return Ok(());
        }
        if matches!(
            tag,
            Tag::Tr | Tag::Td | Tag::Th | Tag::Thead | Tag::Tbody | Tag::Tfoot | Tag::Caption
        ) {
            t.foreign_depth = 0;
            return Ok(());
        }
        if !t.unclosed {
            if tag.is_block_container()
                || tag.heading_level().is_some()
                || matches!(
                    tag,
                    Tag::P | Tag::Blockquote | Tag::Ol | Tag::Ul | Tag::Hr | Tag::Li
                )
            {
                self.close_table_stray(sc)?;
            }
            return Ok(());
        }
        if tag.breaks_unclosed_table() {
            self.flush_table(sc)?;
        } else if !is_void && tag.is_block_container() {
            t.foreign_depth += 1;
            self.close_table_stray(sc)?;
        }
        Ok(())
    }

    /// Starts a new section when the element carries an `id` that a TOC entry points at.
    fn split_at_fragment_anchor(
        &mut self,
        n: NodeId,
        tag: Tag,
        opened_notes_here: bool,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let Some(splits) = self.input.fragment_splits else {
            return Ok(());
        };
        let Some(id) = self.dom.attr(n, "id") else {
            return Ok(());
        };
        let Some(&new_title) = splits.get(id) else {
            return Ok(());
        };
        if opened_notes_here {
            return Ok(());
        }
        // The anchor splits the section, not the element it sits in: a heading with no text
        // yet carries over whole, with the images met before its text.
        let pending_heading = if self.text.has_visible {
            None
        } else {
            self.text.heading().map(|lvl| {
                (
                    lvl,
                    self.text.align,
                    std::mem::take(&mut self.text.pre_images),
                )
            })
        };
        // A closed table is never torn by a TOC anchor inside it; an unclosed table ends before
        // an anchor outside its cells, so it stays in the chapter it belongs to.
        let ends_unclosed_table = sc
            .table
            .as_deref()
            .is_some_and(|t| t.open && t.unclosed && !t.in_cell_or_caption())
            && !matches!(
                tag,
                Tag::Table
                    | Tag::Tr
                    | Tag::Td
                    | Tag::Th
                    | Tag::Thead
                    | Tag::Tbody
                    | Tag::Tfoot
                    | Tag::Caption
            );
        // An open paragraph resumes in the new section with its own alignment.
        let open_para = match self.text.run {
            Some(Run::Para { literal }) => Some((self.text.align, literal)),
            _ => None,
        };
        self.flush_text_block()?;
        let open_list = self.flush_list(sc)?;
        if ends_unclosed_table {
            self.flush_table(sc)?;
        }
        self.out
            .split_at_fragment(self.input, id, new_title, self.budget)?;
        // The rest of an open list stays a list in the new section, numbered on from the
        // items the previous section kept.
        if let Some((mut state, open_item, emitted_items)) = open_list
            && let Some(list) = sc.list.as_deref_mut()
        {
            if state.ordered && emitted_items {
                state.start = Some(state.next_ordinal);
            }
            *list = List::new(state);
            list.item = open_item.map(|literal| Slot {
                literal,
                ..Slot::default()
            });
        }
        if let Some((lvl, align, pre_images)) = pending_heading {
            self.text.run = Some(Run::Heading(lvl));
            self.text.align = align;
            self.text.pre_images = pre_images;
        } else if let Some((align, literal)) = open_para {
            self.begin_para(align, literal);
        }
        Ok(())
    }

    /// Opens a figure at a figure container, or marks the first caption inside an open one.
    /// Returns whether `n` is that caption.
    fn enter_figure(
        &mut self,
        n: NodeId,
        owned: &mut Owned,
        sc: &mut Scope<'_>,
    ) -> Result<bool, ImportError> {
        let dom = self.dom;
        if let Some(fig) = sc.figure.as_deref() {
            if fig.caption.is_none()
                && (dom.marked(n, mark::FIGURE_CAPTION) || dom.tag(n) == Tag::H6)
                && (fig.quote_start.is_none()
                    || (dom.tag(n) == Tag::Figcaption && dom.closed_by_end_tag(n)))
            {
                self.flush_text_block()?;
                let start = self.figure_position(sc);
                if let Some(fig) = sc.figure.as_deref_mut() {
                    fig.caption = Some((start, None));
                }
                return Ok(true);
            }
            return Ok(false);
        }
        if sc.has_table() || !dom.marked(n, mark::FIGURE) {
            return Ok(false);
        }
        if (sc.has_list() || self.quote.is_some()) && !simple_nested_figure(dom, n) {
            return Ok(false);
        }
        if let Some(list) = sc.list() {
            if list.item.is_some() {
                let mut figure = List::new(list.state);
                figure.item = Some(Slot::default());
                *owned = Owned::ListFigure(figure);
            }
        } else {
            self.flush_text_block()?;
            *owned = Owned::Figure(Figure {
                start: self.out.position(),
                quote_start: self.quote.as_ref().map(|q| q.blocks.len()),
                caption: None,
            });
        }
        Ok(false)
    }

    fn figure_position(&self, sc: &Scope<'_>) -> usize {
        if sc.figure.as_ref().is_some_and(|f| f.quote_start.is_some())
            && let Some(quote) = &self.quote
        {
            return quote.blocks.len();
        }
        self.out.position().len
    }

    fn leave_figure(&mut self, fig: Figure) -> Result<(), ImportError> {
        self.flush_text_block()?;
        if let Some((start, Some(end))) = fig.caption {
            if let Some(first) = fig.quote_start {
                if let Some(quote) = &mut self.quote {
                    attach_figure_caption(&mut quote.blocks, &mut quote.origins, first, start..end);
                }
            } else if let Some((blocks, origins)) = self.out.blocks_since(fig.start) {
                super::align::sync_origins(blocks, origins);
                attach_figure_caption(blocks, origins, fig.start.len, start..end);
            }
        }
        Ok(())
    }

    fn leave_list_figure(&mut self, figure: List, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(list) = sc.list() else { return Ok(()) };
        let inlines = figure.item.map(Slot::cleaned).unwrap_or_default();
        let mut blocks = figure.beside.blocks;
        if let [(_, Block::Image { caption, .. }, _)] = blocks.as_mut_slice() {
            let text = format_caption_blocks(&[Block::paragraph(inlines)]);
            if !text.is_empty() {
                *caption = Some(text);
            }
        } else if let Some(item) = list.item.as_mut()
            && has_visible_inlines(&inlines)
        {
            // An unresolved image must leave its words in their original list item.
            list.beside.saw_text(item);
            for inline in inlines {
                match (item.inlines.last_mut(), inline) {
                    (Some(Inline::Text(previous)), Inline::Text(text)) => previous.push_str(&text),
                    (_, inline) => item.inlines.push(inline),
                }
            }
            push_styled_text(&mut item.inlines, " ", TextStyle::default(), self.budget)?;
        }
        for (_, image, _) in blocks {
            // A figure is a block, so its image has a line of its own.
            list.beside.push_image(list.item.as_mut(), image, true);
        }
        Ok(())
    }

    /// Resolves a footnote reference into an inline footnote, or records a link to another
    /// archive entry.
    fn open_anchor(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        sc: &mut Scope<'_>,
    ) -> Result<AnchorAction, ImportError> {
        let dom = self.dom;
        let Some(href) = dom.attr(n, "href") else {
            return Ok(AnchorAction::Prose);
        };
        let trimmed_href = href.trim();
        let is_external = is_external_href(trimmed_href);
        let is_noteref = dom.marked(n, mark::NOTEREF);

        // A link around a note that prints on its own is not in the book, so it cites nothing.
        if ctx.is_selected
            && !is_external
            && let Some((raw_file_part, frag)) = trimmed_href.split_once('#')
            && !frag.is_empty()
        {
            let target = if raw_file_part.is_empty() {
                None
            } else {
                self.other_file_targets.remove(&n)
            };
            let named = match &target {
                // A path that `link_target` reads as leading nowhere has no target either.
                None if raw_file_part.len() > MAX_IMPORT_PATH_BYTES * 4 => None,
                None => self.notes.named_here(frag),
                Some(target) => target
                    .may_cite_note
                    .then_some(self.notes.cross.as_deref())
                    .flatten()
                    .and_then(|cross| cross.named_note(&target.path, frag)),
            };
            let path = target.as_ref().map(|target| target.path.as_str());
            match named {
                Some(NamedNote::Note(note)) if is_noteref => {
                    if let Some(taken) = self.take_note(path, note)? {
                        let label = noteref_label(dom, n, self.label_end(n));
                        self.emit_note(taken, label.as_deref(), ctx.block_align, sc)?;
                    }
                    return Ok(AnchorAction::Note);
                }
                Some(NamedNote::Note(note)) => {
                    return self.plain_note_anchor(n, ctx, path, note, sc);
                }
                Some(NamedNote::Rich(note)) => {
                    if is_noteref
                        || self
                            .note_marker(n, ctx, sc)
                            .is_some_and(|marker| self.answers(path, note, &marker))
                    {
                        self.cite_rich_note(path, note);
                    }
                }
                Some(NamedNote::Printed) => {}
                None => {
                    if is_noteref && target.is_some() {
                        let src_s = short_path(self.input.base.file).into_owned();
                        let href_s = short_path(trimmed_href).into_owned();
                        self.warnings.push_structured_with(|| {
                            StructuredWarning::general(format!(
                                "{src_s}: unresolved cross-file note reference '{href_s}' was kept as plain text"
                            ))
                        });
                    }
                }
            }
        }

        let is_non_archive_href = trimmed_href.starts_with('#') || is_external;
        if !is_non_archive_href && let ImageSource::Zip { zip_index, .. } = &self.images.source {
            self.budget
                .add_path_work(self.input.base.dir.len().saturating_add(href.len()).max(1))?;
            if trimmed_href.len() <= MAX_IMPORT_PATH_BYTES * 4 {
                let path = resolve_href(self.input.base.dir, trimmed_href);
                if zip_index.resolve(&path).is_some() {
                    self.links.push(zip_index.canonical_path(path));
                    return Ok(AnchorAction::Link(self.links.len() - 1));
                }
            }
        }
        Ok(AnchorAction::Prose)
    }

    /// Resolves the file every anchor in the flow points into, and builds and indexes each note
    /// file a reference points into, before lowering starts. A scan builds another document,
    /// so it never runs inside the lowering recursion, whose depth it would add to.
    fn scan_note_files(&mut self) -> Result<(), ImportError> {
        let dom = self.dom;
        let mut places: Option<BTreeMap<&str, Place>> = None;
        let mut pending = match &self.only {
            Some(only) => only.notes.iter().rev().copied().collect(),
            None => vec![ROOT],
        };
        while let Some(n) = pending.pop() {
            let first_child = pending.len();
            for c in dom.children(n) {
                if dom.is_element(c)
                    && dom.tag(c) != Tag::Head
                    && !dom.pruned(c)
                    && !dom.self_closed(c)
                {
                    pending.push(c);
                }
            }
            pending[first_child..].reverse();
            if dom.tag(n) != Tag::A || n == ROOT {
                continue;
            }
            let Some(href) = dom.attr(n, "href").filter(|href| href.contains('#')) else {
                continue;
            };
            let target = link_target(href, self.input.base, self.budget)?;
            let Some(LinkTarget::File { path, fragment }) = target else {
                continue;
            };
            if fragment.is_empty() {
                continue;
            }
            let is_noteref = dom.marked(n, mark::NOTEREF);
            let is_citation = is_noteref || self.notes.citations.contains_key(&n);
            let may_cite_note = may_cite_note(is_citation, &path);
            if may_cite_note {
                self.scan_note_file(&path)?;
            }
            if is_citation && let Some(cross) = self.notes.cross.as_deref_mut() {
                let places = places.get_or_insert_with(|| places_by_id(dom, &self.notes.places));
                let reference = Reference {
                    source: self.input.base.file,
                    place_of: &|id| places.get(id).copied(),
                    node: n,
                    citing: self.notes.citations.get(&n),
                };
                cross.cite(&path, fragment, &reference);
            }
            let target = OtherFile {
                path,
                may_cite_note,
            };
            self.other_file_targets.insert(n, target);
        }
        Ok(())
    }

    /// Builds and indexes a note file the first time a reference points into it.
    fn scan_note_file(&mut self, target_path: &str) -> Result<(), ImportError> {
        let Some(cross) = self.notes.cross.as_deref_mut() else {
            return Ok(());
        };
        let mut css = BookCss {
            rules: self.input.manifest_css_rules,
            cache: self.shared_css_cache,
        };
        let base = self.input.base.beside(target_path);
        let source = &mut self.images.source;
        cross.read_note_file(base, source, &mut css, self.budget, self.warnings)
    }

    /// Whether a plain link here with the text `marker` can cite `note` of the file `path`, or of
    /// this document.
    fn answers(&self, path: Option<&str>, note: NodeId, marker: &str) -> bool {
        let proof = match (path, self.notes.cross.as_deref()) {
            (Some(path), Some(cross)) => cross.proof(path, note),
            _ => self.notes.defs.proof(note),
        };
        proof.is_some_and(|proof| proof.answers(marker))
    }

    /// A copy of `note` of the file `path`, or of this document, for a reference here.
    fn take_note(
        &mut self,
        path: Option<&str>,
        note: NodeId,
    ) -> Result<Option<TakenNote>, ImportError> {
        let taken = match (path, self.notes.cross.as_deref_mut()) {
            (Some(path), Some(cross)) => cross.take(path, note, self.budget)?,
            _ => self.notes.take_here(note, self.budget)?,
        };
        if let Some(taken) = &taken {
            self.counts.notes.inferred += usize::from(taken.is_first && taken.is_inferred);
        }
        Ok(taken)
    }

    /// Records a reference here to a note that stays in the text for what it holds. The reference
    /// stays text too.
    fn cite_rich_note(&mut self, path: Option<&str>, note: NodeId) {
        match (path, self.notes.cross.as_deref_mut()) {
            (Some(path), Some(cross)) => cross.cite_rich(path, note),
            _ => {
                self.notes.pass.cited_rich.insert(note);
            }
        }
    }

    /// The text of link `n` when it reads as a note marker (`1`, `[2]`, `*`) in running text.
    /// Between the cells of a table the marker is stray table text, not a reference.
    fn note_marker(&mut self, n: NodeId, ctx: Ctx, sc: &mut Scope<'_>) -> Option<String> {
        if sc.table().is_some_and(|t| t.between_cells()) {
            return None;
        }
        reference_marker(self.dom, n, ctx.font.style.sup)
    }

    /// A plain link to a note becomes a footnote when its text reads as the marker of that note;
    /// a link with prose text stays prose.
    fn plain_note_anchor(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        path: Option<&str>,
        note: NodeId,
        sc: &mut Scope<'_>,
    ) -> Result<AnchorAction, ImportError> {
        let Some(marker) = self.note_marker(n, ctx, sc) else {
            return Ok(AnchorAction::Prose);
        };
        if !self.answers(path, note, &marker) {
            return Ok(AnchorAction::Prose);
        }
        let Some(taken) = self.take_note(path, note)? else {
            return Ok(AnchorAction::Prose);
        };
        self.emit_note(taken, Some(&marker), ctx.block_align, sc)?;
        Ok(AnchorAction::Note)
    }

    /// Where the label of note reference `n` ends, so the rest of its content is prose: at the first
    /// child with a note of its own in it. When its own `</a>` never closed it, at its first child
    /// when it stays open to the end of the document, else at its first block child. `None` when all
    /// of its content is the label.
    fn label_end(&self, n: NodeId) -> Option<NodeId> {
        fn holds_note(dom: &Dom, notes: &NoteDefs, n: NodeId) -> bool {
            dom.is_element(n)
                && (notes.is_proven_here(n) || dom.children(n).any(|c| holds_note(dom, notes, c)))
        }
        let dom = self.dom;
        let is_closed = dom.closed_by_end_tag(n);
        if dom.open_at_eof(n) {
            return dom.children_with_stray_ends(n).next();
        }
        dom.children_with_stray_ends(n).find(|&c| {
            let is_block = dom.is_element(c) && !dom.tag(c).is_inline();
            (is_block && !is_closed) || holds_note(dom, &self.notes.defs, c)
        })
    }

    /// Emits a note where its reference stands, or after the ruby pair around that. A leading marker
    /// in the note that repeats the reference label is removed.
    fn emit_note(
        &mut self,
        note: TakenNote,
        label: Option<&str>,
        align: Option<AlignSource>,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let mut inlines = note.text.inlines;
        if !note.text.lost_marker
            && let Some(label) = label
        {
            strip_leading_note_marker(&mut inlines, label, note.has_marker_link);
        }
        let note = Inline::Footnote(inlines);
        if let Some(open) = sc.ruby.as_deref_mut() {
            open.text.push_note(note);
            return Ok(());
        }
        self.begin_para_for_inline_object(align, sc);
        sc.run().unwrap_or(&mut self.text.inlines).push(note);
        self.mark_inline_target_visible(sc);
        Ok(())
    }

    fn finish(mut self) -> Result<(Vec<ParsedSection>, LoweredCounts), ImportError> {
        self.flush_text_block()?;
        self.close_quote()?;
        // A definition left out of the flow for a reference that never emitted it reads in
        // place after all, in document order.
        let mut pass = std::mem::take(&mut self.notes.pass);
        for note in std::mem::take(&mut self.notes.skipped) {
            if self.notes.referenced.contains(&note) {
                pass.moved.insert(note);
                continue;
            }
            if let Some(def) = self.notes.defs.get(note) {
                pass.printed.insert(note);
                self.budget.add_blocks(1)?;
                let (text, _) = def.text(Answered::default());
                self.out
                    .push_block(Block::paragraph(text.inlines), BlockAlignOrigin::None);
            }
        }
        let file = self.input.base.file;
        match self.notes.cross.as_deref_mut() {
            Some(cross) if self.only.is_some() => cross.finish_unprinted(file, &pass),
            Some(cross) => cross.finish_file(file, std::mem::take(&mut self.notes.defs), &pass),
            None => self.counts.notes.rich = pass.kept_rich(),
        }
        let (sections, emptied) = self.out.finish(
            self.input,
            DocumentEnd {
                html_title: &self.head.title,
                is_cover_page: self.is_cover_page,
                is_lightbox_wrapper: self.is_lightbox_wrapper,
                cross_file_referenced: &self.notes.cross_file_referenced,
            },
            self.budget,
        )?;
        self.counts.notes.emptied = emptied;
        Ok((sections, self.counts))
    }
}

/// Opens the list around `item` again when something in that item ended it: a table, a heading, or
/// another list. The next item takes the next number, whether `item` left one in the list or not.
fn resume_list(item: u32, sc: &mut Scope<'_>) {
    let Some(list) = sc.list.as_deref_mut().filter(|list| !list.open) else {
        return;
    };
    let next = list.state.next_ordinal.max(item.saturating_add(1));
    *list = List::new(ListState {
        start: list.state.ordered.then_some(next),
        next_ordinal: next,
        ..list.state
    });
}

/// The text of a note reference before `label_end`, kept to find its copy at the start of the
/// note. `None` when it is too long to be a marker.
fn noteref_label(dom: &Dom, n: NodeId, label_end: Option<NodeId>) -> Option<String> {
    fn walk(dom: &Dom, c: NodeId, out: &mut String) {
        if dom.is_text(c) {
            if out.len() <= MAX_NOTEREF_LABEL_BYTES {
                out.push_str(dom.text(c));
            }
        } else if !dom.self_closed(c) && !dom.pruned(c) {
            for child in dom.children(c) {
                walk(dom, child, out);
            }
        }
    }
    let mut label = String::new();
    for c in dom
        .children_with_stray_ends(n)
        .take_while(|&c| Some(c) != label_end)
    {
        if dom.stray_end(c).is_none() {
            walk(dom, c, &mut label);
        }
    }
    (label.len() <= MAX_NOTEREF_LABEL_BYTES).then_some(label)
}

/// Only an explicit, closed pair can take words out of a list item or quote.
/// Keep ordinary lowering for a group of images, extra prose, or complex content.
fn simple_nested_figure(dom: &Dom, n: NodeId) -> bool {
    fn content(dom: &Dom, n: NodeId, caption: bool, images: &mut usize) -> bool {
        if dom.is_text(n) {
            return caption || dom.text(n).trim().is_empty();
        }
        if !dom.is_element(n) {
            return false;
        }
        let tag = dom.tag(n);
        if matches!(tag, Tag::Img | Tag::Image) {
            *images += 1;
            return !caption && *images == 1 && dom.children_with_stray_ends(n).next().is_none();
        }
        (tag.is_phrasing() || matches!(tag, Tag::Div | Tag::P))
            && dom
                .children_with_stray_ends(n)
                .all(|child| content(dom, child, caption, images))
    }
    if dom.tag(n) != Tag::Figure || !dom.closed_by_end_tag(n) {
        return false;
    }
    let mut images = 0;
    let mut caption = false;
    let simple = dom.children_with_stray_ends(n).all(|child| {
        if dom.is_element(child) && dom.tag(child) == Tag::Figcaption {
            if caption || !dom.closed_by_end_tag(child) {
                return false;
            }
            caption = true;
            dom.children_with_stray_ends(child)
                .all(|c| content(dom, c, true, &mut images))
        } else {
            content(dom, child, false, &mut images)
        }
    });
    simple && caption && images == 1
}

/// The numbering a list element declares.
fn list_state(dom: &Dom, n: NodeId, ordered: bool) -> ListState {
    let start = ordered
        .then(|| dom.attr(n, "start").and_then(parse_ordinal))
        .flatten();
    let style = ordered
        .then(|| {
            let style = dom.attr(n, "style").and_then(parse_list_style_type);
            style.or_else(|| {
                dom.attr(n, "type")
                    .and_then(OrderedListStyle::from_html_type)
            })
        })
        .flatten();
    ListState {
        ordered,
        start,
        style,
        next_ordinal: start.unwrap_or(1),
        resume_at: None,
    }
}

fn parse_ordinal(raw: &str) -> Option<u32> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .map(|n| n.clamp(0, u32::MAX as i64) as u32)
}

/// Ends the line of `run`. A space at the end of the line goes, as a reader drops it.
fn push_line_break_inline(
    run: &mut Vec<Inline>,
    budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if let Some(Inline::Text(last)) = run.last_mut() {
        last.truncate(last.trim_end_matches(' ').len());
    }
    budget.add_inlines(1)?;
    run.push(Inline::LineBreak);
    Ok(())
}

fn ends_with_space_or_break(inlines: &[Inline]) -> bool {
    match inlines.last() {
        Some(Inline::Text(s)) => s.ends_with(char::is_whitespace),
        Some(Inline::Emphasis(children) | Inline::Strong(children)) => {
            ends_with_space_or_break(children)
        }
        Some(Inline::LineBreak) => true,
        _ => false,
    }
}

/// Appends `next` to `prev` when both are text under the same styling, and hands `next` back
/// when they differ.
fn merge_same_style(prev: &mut Inline, next: Inline) -> Option<Inline> {
    match (prev, next) {
        (Inline::Text(a), Inline::Text(b))
        | (Inline::Superscript(a), Inline::Superscript(b))
        | (Inline::Subscript(a), Inline::Subscript(b)) => {
            a.push_str(&b);
            None
        }
        (Inline::Emphasis(a), Inline::Emphasis(b)) | (Inline::Strong(a), Inline::Strong(b))
            if b.len() == 1 && !a.is_empty() =>
        {
            let inner = b.into_iter().next()?;
            let rest = merge_same_style(a.last_mut()?, inner);
            a.extend(rest);
            None
        }
        (_, next) => Some(next),
    }
}

/// The language a `<pre>` names for its code: a `language-x` or `lang-x` class, or
/// `data-code-language`, on the `<pre>` or on a `<code>` that opens it.
fn pre_language(dom: &Dom, pre: NodeId) -> Option<String> {
    let from = |n: NodeId| {
        dom.attr(n, "data-code-language")
            .and_then(quire_core::model::code_language_hint)
            .or_else(|| {
                dom.attr(n, "class")?
                    .split_ascii_whitespace()
                    .find_map(|class| {
                        let name = class
                            .strip_prefix("language-")
                            .or_else(|| class.strip_prefix("lang-"))?;
                        quire_core::model::code_language_hint(name)
                    })
            })
    };
    from(pre).or_else(|| {
        let first = dom
            .children(pre)
            .find(|&c| !(dom.is_text(c) && dom.text(c).trim().is_empty()))?;
        (dom.is_element(first) && dom.name(first) == "code")
            .then(|| from(first))
            .flatten()
    })
}

fn looks_like_figure_caption_heading(inlines: &[Inline]) -> bool {
    let mut plain = String::new();
    for inl in inlines {
        inl.plain_text(&mut plain);
    }
    let lower = plain.trim_start().to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "figure ",
        "figure\u{00a0}",
        "fig. ",
        "fig.",
        "fig ",
        "plate ",
        "illustration ",
        "diagram ",
        "map ",
        "chart ",
        "figura ",
        "abb. ",
        "abbildung ",
    ];
    PREFIXES.iter().any(|p| lower.starts_with(p))
}

fn has_visible_inlines(inlines: &[Inline]) -> bool {
    use quire_core::model::has_visible_text;
    inlines.iter().any(|inl| match inl {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => has_visible_text(s),
        Inline::Ruby { base, annotation } => has_visible_text(base) || has_visible_text(annotation),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            has_visible_inlines(children)
        }
        Inline::LineBreak => false,
    })
}
