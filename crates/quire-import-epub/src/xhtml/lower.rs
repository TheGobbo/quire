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
//!   that list read as paragraphs.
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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES, short_path,
};
use quire_core::importer::postprocess::{
    is_text_scene_break, normalize_inlines, strip_leading_list_bullet,
};
use quire_core::importer::zip_io::resolve_href;
use quire_core::model::{Block, Inline, LastLineMeasure, OrderedListStyle, TextDirection};

use crate::css::{OriginId, WhiteSpace};

use super::align::{
    AlignEntry, AlignSource, AncestorStack, ComplexCssRuleCache,
    collect_relevant_ancestor_class_ids, resolve_element_align, resolve_element_is_display_block,
    resolve_element_white_space,
};
use super::dom::{Dom, NodeId, ROOT};
use super::figures::{ImageImporter, ImageSource, attach_figure_caption, format_caption_blocks};
use super::footnotes::{
    CrossFileFootnotes, FootnoteDef, FootnoteIndex, MAX_NOTEREF_LABEL_BYTES, ScannedDoc,
    is_external_href, looks_like_plain_footnote_marker, strip_leading_note_marker,
};
use super::head::{Head, MAX_HTML_TITLE_BYTES, element_dir_from_attrs, push_bounded_utf8};
use super::ruby::{Mode as RubyMode, Role as RubyRole, RubyText, is_ruby_root, role as ruby_role};
use super::sections::{BlockPosition, DocumentEnd, SectionInput, Sections};
use super::tags::{
    Tag, TagKind, explicit_section_kind, has_cover_token, is_reading_system_nav, mark,
    pg_boilerplate_title,
};
use super::white_space::{
    KeptSpace, PendingLine, line_has_content, normalize_newlines, shape_line,
    trim_indented_run_edges,
};
use super::{BlockAlignOrigin, ParsedSection, TextStyle, push_styled_inlines, push_styled_text};

/// What an element hands down to its children.
#[derive(Clone, Copy, Default)]
struct Ctx {
    style: TextStyle,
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
    /// The open notes container is an HTML footnotes list, so its `<li>` items are notes.
    html_notes: bool,
    /// Inside a ruby annotation, where its text goes.
    ruby: Option<RubyMode>,
    white_space: WhiteSpace,
    /// Inside a `<pre>` or CSS `white-space: pre` block, whose paragraphs are never scene breaks.
    in_pre: bool,
    /// Inside an inline element styled with CSS `display: block`.
    in_display_block: bool,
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

    fn heading(&self) -> Option<u8> {
        match self.run {
            Some(Run::Heading(level)) => Some(level),
            _ => None,
        }
    }
}

/// One list item or table cell being read.
#[derive(Default)]
struct Slot {
    inlines: Vec<Inline>,
    has_visible: bool,
    had_leading_image: bool,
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
    blocks: Vec<(bool, Block, Option<OriginId>)>,
}

impl Default for Beside {
    fn default() -> Self {
        Self {
            has_visible: false,
            accepts_leading_images: true,
            blocks: Vec::new(),
        }
    }
}

impl Beside {
    fn push(&mut self, block: Block, origin: Option<OriginId>) {
        self.blocks.push((!self.has_visible, block, origin));
    }

    fn push_image(&mut self, slot: Option<&mut Slot>, image: Block) {
        let leading = match slot {
            Some(slot) if self.accepts_leading_images && !slot.has_visible => {
                slot.had_leading_image = true;
                true
            }
            None if self.accepts_leading_images => true,
            _ => {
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
}

struct List {
    open: bool,
    state: ListState,
    items: Vec<Vec<Inline>>,
    item: Option<Slot>,
    beside: Beside,
}

impl List {
    fn new(state: ListState) -> Self {
        Self {
            open: true,
            state,
            items: Vec::new(),
            item: None,
            beside: Beside::default(),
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
    /// The text style and block alignment where the ruby starts.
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
    /// This child and every one after it. A note reference that its own `</a>` never closed
    /// hides only the label before this child.
    From(NodeId),
}

/// A resolved note: whether this is its first reference, and the definition to copy.
struct ResolvedNote {
    is_first_ref: bool,
    def: FootnoteDef,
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
}

/// Note references across the document and the spine.
struct Notes<'x> {
    defs: BTreeMap<String, FootnoteDef>,
    same_file_referenced: BTreeSet<String>,
    /// Definitions here that an earlier spine file already consumed.
    cross_file_referenced: BTreeSet<String>,
    /// Definitions a reference has consumed so far.
    referenced: BTreeSet<String>,
    /// Definitions left out of the flow in place, in document order.
    skipped: Vec<String>,
    cross: Option<&'x mut CrossFileFootnotes>,
}

pub(super) struct DocumentInput<'x, 'a> {
    pub(super) input: &'x SectionInput<'x>,
    pub(super) images: ImageImporter<'x, 'a>,
    pub(super) head: &'x Head,
    pub(super) index: FootnoteIndex,
    pub(super) cross: Option<&'x mut CrossFileFootnotes>,
    pub(super) shared_css_cache: &'x mut ComplexCssRuleCache,
    pub(super) budget: &'x mut ImportContentBudget,
    pub(super) warnings: &'x mut ImportWarningLog,
}

struct Lowerer<'x, 'a> {
    dom: &'x Dom,
    input: &'x SectionInput<'x>,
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
    has_complex_css: bool,
    links: Vec<String>,
    /// Keyed by the original element that reopened copies stand for.
    copy_sources: HashMap<NodeId, CopySource>,
    /// The archive path each anchor in the flow points into, when that is another file.
    other_file_targets: HashMap<NodeId, String>,
    is_cover_page: bool,
    is_lightbox_wrapper: bool,
    /// Newlines and indentation of preserved text that wait for the next visible text.
    pending_line: PendingLine,
    /// The open `<pre>` in the flow.
    pre_flow: Option<PreFlow>,
    skipped_navs: usize,
}

/// Lowers the body of `dom` into sections.
pub(super) fn lower_document(
    dom: &Dom,
    doc: DocumentInput<'_, '_>,
) -> Result<(Vec<ParsedSection>, LoweredCounts), ImportError> {
    let DocumentInput {
        input,
        images,
        head,
        index,
        mut cross,
        shared_css_cache,
        budget,
        warnings,
    } = doc;
    let mut referenced = BTreeSet::new();
    let mut cross_file_referenced = BTreeSet::new();
    if let Some(cross) = cross.as_deref_mut() {
        cross.record_parsed_file_defs(input.source_path, &index.defs);
        for id in cross.consumed_ids_for(input.source_path) {
            if index.defs.contains_key(&id) {
                referenced.insert(id.clone());
                cross_file_referenced.insert(id);
            }
        }
    }
    let has_complex_css = !input.manifest_css_rules.complex_rules.is_empty()
        || head
            .local_css
            .as_ref()
            .is_some_and(|l| !l.complex_rules.is_empty());
    let mut lw = Lowerer {
        dom,
        input,
        images,
        head,
        shared_css_cache,
        budget,
        warnings,
        notes: Notes {
            defs: index.defs,
            same_file_referenced: index.same_file_referenced,
            cross_file_referenced,
            referenced,
            skipped: Vec::new(),
            cross,
        },
        out: Sections::new(input),
        text: TextBlock::default(),
        quote: None,
        ancestors: AncestorStack::default(),
        has_complex_css,
        links: Vec::new(),
        copy_sources: HashMap::new(),
        other_file_targets: HashMap::new(),
        is_cover_page: quire_core::importer::postprocess::path_has_cover_token(input.source_path),
        is_lightbox_wrapper: input.source_path.to_ascii_lowercase().contains(".wrap-"),
        pending_line: PendingLine::default(),
        pre_flow: None,
        skipped_navs: 0,
    };
    lw.scan_note_files()?;
    lw.children(ROOT, Lowered::All, Ctx::default(), &mut Scope::default())?;
    let missing_split_anchors = input.fragment_splits.map_or(0, |splits| {
        let ids: BTreeSet<&str> = dom.elements().filter_map(|n| dom.attr(n, "id")).collect();
        splits.keys().filter(|id| !ids.contains(**id)).count()
    });
    let counts = LoweredCounts {
        skipped_navs: lw.skipped_navs,
        missing_split_anchors,
    };
    Ok((lw.finish()?, counts))
}

/// What lowering left out or flattened, for the book-level summaries.
pub(super) struct LoweredCounts {
    /// Reading-system `<nav>` lists left out (`SectionInput::skip_reading_system_navs`).
    pub(super) skipped_navs: usize,
    /// TOC fragment splits whose id no element of the document carries.
    pub(super) missing_split_anchors: usize,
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
            self.skipped_navs += 1;
            return Ok(None);
        }
        let mut inner = ctx;
        self.mark_section(n, tag, sc);
        if self.skip_consumed_note(n, tag, ctx) {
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
                    let lowered = unclosed_label_end(dom, n).map_or(Lowered::None, Lowered::From);
                    return Ok((lowered, false));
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
                    self.apply_list_item_value(n, sc)?;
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
            Tag::Em | Tag::I => inner.style.em = true,
            Tag::Strong | Tag::B => inner.style.strong = true,
            Tag::Sup => inner.style.sup = true,
            Tag::Sub => inner.style.sub = true,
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
        let txt = normalize_newlines(txt);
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
        if let Some(t) = sc.table()
            && !t.in_cell_or_caption()
        {
            if !t.unclosed || t.foreign_depth == 0 {
                // Text directly in the table, a row group, or a row sits between cells. It
                // neither joins a cell nor ends the table.
                if !visible && t.stray.is_empty() {
                    return Ok(());
                }
                return push_styled_text(&mut t.stray, txt, ctx.style, self.budget);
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
                push_styled_text(run, txt, ctx.style, budget)
            } else {
                push_styled_inlines(run, txt.to_string(), ctx.style, budget)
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
            self.text.has_visible = true;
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
            self.text.has_visible = true;
        }
        let run = &mut self.text.inlines;
        for (piece, style) in [(indent.as_str(), TextStyle::default()), (txt, ctx.style)] {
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
    /// consumes it; other notes, a later element that repeats a note's id, and
    /// `epub:type="note"` sidebars read in place.
    fn skip_consumed_note(&mut self, n: NodeId, tag: Tag, ctx: Ctx) -> bool {
        let dom = self.dom;
        if (dom.marked(n, mark::NOTE_DEF) || (tag == Tag::Li && ctx.html_notes))
            && let Some(id) = dom.attr(n, "id")
            && self.notes.defs.get(id).is_some_and(|def| def.node == n)
            && (self.notes.same_file_referenced.contains(id)
                || self.notes.cross_file_referenced.contains(id))
        {
            self.notes.skipped.push(id.to_string());
            self.out.push_skipped_footnote(id.to_string());
            return true;
        }
        false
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
        if dom.marked(n, mark::NOTES_LIST) {
            inner.html_notes = true;
        }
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
            inner.html_notes |= dom.marked(n, mark::NOTES_LIST);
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

    /// Fills in the direction, alignment, white-space, and display flags that `n` gives its
    /// children. Reads `dir`, `style`, `class`, and `align` attributes in one pass over `n`.
    fn resolve_ctx(&mut self, n: NodeId, tag: Tag, ctx: Ctx, inner: &mut Ctx) -> ResolvedCtx {
        let dom = self.dom;
        let (base_align, base_dir) = if tag.is_inline() {
            (ctx.align, ctx.dir)
        } else {
            (ctx.block_align, ctx.block_dir)
        };
        let copy_of = dom.copy_of(n);
        let (dir_attr, style_attr, class_attr, align_attr) = if copy_of.is_some() {
            (None, None, None, None)
        } else {
            scan_layout_attrs(dom, n)
        };
        let own_dir = match copy_of {
            Some(original) => self.copy_source(original).dir,
            None => element_dir_from_attrs(style_attr, dir_attr),
        };
        inner.dir = own_dir.or(base_dir);
        if self.budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        let align_entry = if tag.is_align_container() {
            let is_rtl = self.is_rtl(inner.dir);
            Some(resolve_element_align(
                dom,
                n,
                style_attr,
                class_attr,
                align_attr,
                &mut self.ancestors,
                self.input.manifest_css_rules,
                self.head.local_css.as_ref(),
                self.shared_css_cache,
                self.budget,
                is_rtl,
            ))
        } else {
            None
        };
        let pushed_ancestor = if self.has_complex_css && !self.budget.is_complex_css_exhausted() {
            let classes = match copy_of {
                Some(original) => self.copy_source(original).classes.clone(),
                None => ancestor_class_ids_from_class(class_attr, self.input, self.head),
            };
            self.ancestors.push(tag, dom.name(n), classes, self.budget)
        } else {
            false
        };
        if self.budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        let own_white_space = match copy_of {
            Some(original) => self.copy_source(original).white_space,
            None => resolve_element_white_space(
                dom,
                n,
                style_attr,
                class_attr,
                self.input.manifest_css_rules,
                self.head.local_css.as_ref(),
            ),
        };
        let display_block = if tag.is_inline() {
            match copy_of {
                Some(original) => self.copy_source(original).display_block,
                None => resolve_element_is_display_block(
                    dom,
                    n,
                    style_attr,
                    class_attr,
                    self.input.manifest_css_rules,
                    self.head.local_css.as_ref(),
                ),
            }
        } else {
            false
        };
        inner.in_display_block |= display_block;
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
                style: ctx.style,
                block_align: ctx.block_align,
            });
            inner.ruby = Some(RubyMode::Base);
        }
        Ok(false)
    }

    /// What copies of `original` read from its attributes, read from them the first time.
    fn copy_source(&mut self, original: NodeId) -> &mut CopySource {
        let (dom, input, head) = (self.dom, self.input, self.head);
        let has_complex_css = self.has_complex_css;
        self.copy_sources.entry(original).or_insert_with(|| {
            let (dir_attr, style_attr, class_attr, _) = scan_layout_attrs(dom, original);
            CopySource {
                dir: element_dir_from_attrs(style_attr, dir_attr),
                classes: if has_complex_css {
                    ancestor_class_ids_from_class(class_attr, input, head)
                } else {
                    Vec::new()
                },
                link: None,
                white_space: resolve_element_white_space(
                    dom,
                    original,
                    style_attr,
                    class_attr,
                    input.manifest_css_rules,
                    head.local_css.as_ref(),
                ),
                display_block: dom.tag(original).is_inline()
                    && resolve_element_is_display_block(
                        dom,
                        original,
                        style_attr,
                        class_attr,
                        input.manifest_css_rules,
                        head.local_css.as_ref(),
                    ),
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
            .push_structured_summary(StructuredWarning::epub_complex_css_budget_reached(
                short_path(self.input.source_path).into_owned(),
            ));
    }

    /// Notes that an inline object (a footnote or ruby) landed in the run it was appended to.
    fn mark_inline_target_visible(&mut self, sc: &mut Scope<'_>) {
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
        self.text.has_visible = true;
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

    fn push_line_break(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        if self.pending_line.newlines > 0 {
            self.take_pending_line(sc)?;
        }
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
        if let Some(t) = sc.table() {
            for image in emitted {
                t.beside.push_image(t.cell.as_mut(), image);
            }
            return Ok(());
        }
        if let Some(list) = sc.list() {
            for image in emitted {
                list.beside.push_image(list.item.as_mut(), image);
            }
            return Ok(());
        }
        // A mid-sentence inline image never shatters its sentence or heading, so it goes out
        // right after its block. An image at the start of a paragraph (`<p><img/>Text</p>`), on
        // its own line after `<br/>` / preserved newline, or styled `display: block` preserves
        // document order ahead of the text that follows it.
        if self.text.has_visible && self.text.run.is_some() {
            let block_or_line_break_in_para = matches!(self.text.run, Some(Run::Para { .. }))
                && (ctx.in_display_block
                    || matches!(self.text.inlines.last(), Some(Inline::LineBreak))
                    || self.pending_line.newlines > 0
                    || {
                        let (_, style_attr, class_attr, _) = scan_layout_attrs(dom, n);
                        resolve_element_is_display_block(
                            dom,
                            n,
                            style_attr,
                            class_attr,
                            self.input.manifest_css_rules,
                            self.head.local_css.as_ref(),
                        )
                    });
            if let Some(Run::Para { literal }) = self.text.run
                && block_or_line_break_in_para
            {
                while matches!(self.text.inlines.last(), Some(Inline::LineBreak)) {
                    self.text.inlines.pop();
                }
                self.pending_line = PendingLine::default();
                let align = self.text.align;
                self.flush_text_block()?;
                for blk in emitted {
                    self.push_block(blk, None);
                }
                self.begin_para(align, literal);
            } else {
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
                return open.text.finish_into(&mut t.stray, open.style, self.budget);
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
                    if !literal && is_text_scene_break(&plain) {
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

    /// Applies an ordered list item's `value`: on the first item it moves the list start; on a
    /// later item that breaks the count it ends the list so far and starts a new one there.
    fn apply_list_item_value(&mut self, n: NodeId, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(list) = sc.list() else {
            return Ok(());
        };
        if !list.state.ordered {
            return Ok(());
        }
        let Some(val) = self.dom.attr(n, "value").and_then(parse_ordinal) else {
            return Ok(());
        };
        if list.items.is_empty() {
            list.state.start = Some(val);
        } else if val != list.state.next_ordinal {
            let items = std::mem::take(&mut list.items);
            let blk = Block::ordered_list(items, list.state.start, list.state.style);
            list.state.start = Some(val);
            list.state.next_ordinal = val;
            self.budget.add_blocks(1)?;
            self.push_block(blk, None);
            return Ok(());
        }
        list.state.next_ordinal = val;
        Ok(())
    }

    /// Ends the open list item. An item with nothing visible (only whitespace, bidi marks, or
    /// line breaks) is dropped.
    fn close_list_item(&mut self, sc: &mut Scope<'_>) -> Result<(), ImportError> {
        let Some(list) = sc.list() else {
            return Ok(());
        };
        let Some(item) = list.item.take() else {
            return Ok(());
        };
        let literal = item.literal;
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
        let items = std::mem::take(&mut list.items);
        let beside = std::mem::take(&mut list.beside);
        let state = list.state;
        let emitted_items = !items.is_empty();
        let block = emitted_items.then(|| {
            if state.ordered {
                Block::ordered_list(items, state.start, state.style)
            } else {
                Block::list(false, items)
            }
        });
        self.push_beside(beside, block)?;
        Ok(Some((state, open_item, emitted_items)))
    }

    /// Pushes a finished list or table with the blocks that go out before and after it.
    fn push_beside(&mut self, beside: Beside, block: Option<Block>) -> Result<(), ImportError> {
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
            list.beside.push_image(list.item.as_mut(), image);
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

        if !is_external
            && let Some((raw_file_part, frag)) = trimmed_href.split_once('#')
            && !frag.is_empty()
        {
            let target_path = if raw_file_part.is_empty() {
                None
            } else {
                self.other_file_targets.remove(&n)
            };
            if let Some(target_path) = target_path {
                // Only an explicit `noteref`, or a link into a note file, reads as a note, so a
                // plain cross-reference to an earlier chapter keeps its link text.
                let is_note_target =
                    is_noteref || target_path.to_ascii_lowercase().contains("note");
                let def_exists = is_note_target
                    && self.notes.cross.as_deref().is_some_and(|cross| {
                        cross
                            .defs_by_file
                            .get(&target_path)
                            .and_then(|m| m.get(frag))
                            .is_some_and(|d| is_noteref || !d.inlines.is_empty())
                    });
                if def_exists {
                    if is_noteref {
                        let note = self.consume_cross_file_note(&target_path, frag);
                        if let Some(note) = note {
                            let label = noteref_label(dom, n, unclosed_label_end(dom, n));
                            self.emit_note(note, label.as_deref(), ctx.block_align, sc)?;
                        }
                        return Ok(AnchorAction::Note);
                    }
                    return self.plain_note_anchor(n, ctx, Some(&target_path), frag, sc);
                }
                if is_noteref {
                    let src_s = short_path(self.input.source_path).into_owned();
                    let href_s = short_path(trimmed_href).into_owned();
                    self.warnings.push_structured_with(|| {
                        StructuredWarning::general(format!(
                            "{src_s}: unresolved cross-file note reference '{href_s}' was kept as plain text"
                        ))
                    });
                }
            } else if let Some(def) = self.notes.defs.get(frag)
                && (is_noteref || !def.inlines.is_empty())
            {
                if is_noteref {
                    let note = ResolvedNote {
                        is_first_ref: self.notes.referenced.insert(frag.to_string()),
                        def: def.clone(),
                    };
                    let label = noteref_label(dom, n, unclosed_label_end(dom, n));
                    self.emit_note(note, label.as_deref(), ctx.block_align, sc)?;
                    return Ok(AnchorAction::Note);
                }
                return self.plain_note_anchor(n, ctx, None, frag, sc);
            }
        }

        let is_non_archive_href = trimmed_href.starts_with('#') || is_external;
        if !is_non_archive_href && let ImageSource::Zip { zip_index, .. } = &self.images.source {
            self.budget
                .add_path_work(self.input.file_dir.len().saturating_add(href.len()).max(1))?;
            if trimmed_href.len() <= MAX_IMPORT_PATH_BYTES * 4 {
                let resolved = resolve_href(self.input.file_dir, trimmed_href);
                if let Some(entry) = zip_index.resolve(&resolved) {
                    self.links.push(entry.to_string());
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
        let mut pending = vec![ROOT];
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
            let Some(href) = dom.attr(n, "href").map(str::trim) else {
                continue;
            };
            if is_external_href(href) {
                continue;
            }
            let Some((raw_file_part, frag)) = href.split_once('#') else {
                continue;
            };
            if frag.is_empty() || raw_file_part.is_empty() {
                continue;
            }
            self.budget.add_path_work(
                self.input
                    .file_dir
                    .len()
                    .saturating_add(raw_file_part.len())
                    .max(1),
            )?;
            if raw_file_part.len() > MAX_IMPORT_PATH_BYTES * 4 {
                continue;
            }
            let target_path = resolve_href(self.input.file_dir, raw_file_part);
            if target_path == self.input.source_path {
                continue;
            }
            // Only an explicit `noteref`, or a link into a note file, reads as a note, so a
            // plain cross-reference to an earlier chapter keeps its link text.
            if dom.marked(n, mark::NOTEREF) || target_path.to_ascii_lowercase().contains("note") {
                self.scan_note_file(&target_path)?;
            }
            self.other_file_targets.insert(n, target_path);
        }
        Ok(())
    }

    /// Builds and indexes a note file the first time a reference points into it.
    fn scan_note_file(&mut self, target_path: &str) -> Result<(), ImportError> {
        let Some(cross) = self.notes.cross.as_deref_mut() else {
            return Ok(());
        };
        if !cross.scanned_paths.insert(target_path.to_string())
            || cross.adopt_cached_file(target_path)
        {
            return Ok(());
        }
        // A document the TOC scan built and the cache could not keep was charged then.
        let charged = cross.was_charged_early(target_path);
        let Some(target_xhtml) =
            self.images
                .read_archive_xhtml(target_path, charged, self.warnings)?
        else {
            return Ok(());
        };
        let mut spare = ImportContentBudget::new();
        let budget = if charged {
            &mut spare
        } else {
            &mut *self.budget
        };
        let doc = ScannedDoc::build(&target_xhtml, target_path, budget)?;
        drop(target_xhtml);
        cross.store_scanned_file(target_path.to_string(), doc);
        Ok(())
    }

    fn consume_cross_file_note(&mut self, target_path: &str, frag: &str) -> Option<ResolvedNote> {
        let cross = self.notes.cross.as_deref_mut()?;
        let def = cross.defs_by_file.get(target_path)?.get(frag)?.clone();
        let inserted = cross
            .consumed
            .entry(target_path.to_string())
            .or_default()
            .insert(frag.to_string());
        // A note in a file already in the book is copied, not moved, so it is charged in full.
        Some(ResolvedNote {
            is_first_ref: inserted && !cross.parsed_paths.contains(target_path),
            def,
        })
    }

    /// A plain link to a note becomes a footnote when its text reads as a marker (`1`, `[2]`,
    /// `*`); a link with prose text stays prose.
    fn plain_note_anchor(
        &mut self,
        n: NodeId,
        ctx: Ctx,
        target_path: Option<&str>,
        frag: &str,
        sc: &mut Scope<'_>,
    ) -> Result<AnchorAction, ImportError> {
        // Between the cells of a table the marker is stray table text, not a reference.
        if sc.table().is_some_and(|t| t.between_cells()) {
            return Ok(AnchorAction::Prose);
        }
        // A link still open at the end of the document holds the rest of it, not a marker.
        if self.dom.open_at_eof(n) {
            return Ok(AnchorAction::Prose);
        }
        let Some((marker, has_sup)) = plain_anchor_marker(self.dom, n) else {
            return Ok(AnchorAction::Prose);
        };
        if !looks_like_plain_footnote_marker(&marker, ctx.style.sup || has_sup) {
            return Ok(AnchorAction::Prose);
        }
        let note = match target_path {
            Some(path) => {
                let has_text = self.notes.cross.as_deref().is_some_and(|c| {
                    c.defs_by_file
                        .get(path)
                        .and_then(|m| m.get(frag))
                        .is_some_and(|d| !d.inlines.is_empty())
                });
                if has_text {
                    self.consume_cross_file_note(path, frag)
                } else {
                    None
                }
            }
            None => match self.notes.defs.get(frag) {
                Some(def) if !def.inlines.is_empty() => Some(ResolvedNote {
                    is_first_ref: self.notes.referenced.insert(frag.to_string()),
                    def: def.clone(),
                }),
                _ => None,
            },
        };
        let Some(note) = note else {
            return Ok(AnchorAction::Prose);
        };
        self.emit_note(note, Some(&marker), ctx.block_align, sc)?;
        Ok(AnchorAction::Note)
    }

    /// Emits a resolved note. A leading marker in the note that repeats the reference label
    /// is removed.
    fn emit_note(
        &mut self,
        note: ResolvedNote,
        label: Option<&str>,
        align: Option<AlignSource>,
        sc: &mut Scope<'_>,
    ) -> Result<(), ImportError> {
        let def = note.def;
        if note.is_first_ref {
            self.budget.add_inlines(1)?;
        } else {
            self.budget.add_inlines(1 + def.inline_count)?;
            self.budget.add_words(def.word_count)?;
            self.budget.add_text_bytes(def.text_bytes)?;
        }
        let mut inlines = def.inlines;
        if !def.stripped_leading_backlink
            && let Some(label) = label
        {
            strip_leading_note_marker(&mut inlines, label, def.has_leading_backlink_anchor);
        }
        self.begin_para_for_inline_object(align, sc);
        sc.run()
            .unwrap_or(&mut self.text.inlines)
            .push(Inline::Footnote(inlines));
        self.mark_inline_target_visible(sc);
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<ParsedSection>, ImportError> {
        self.flush_text_block()?;
        self.close_quote()?;
        // A definition left out of the flow for a reference that never emitted it reads in
        // place after all, in document order.
        let skipped = std::mem::take(&mut self.notes.skipped);
        let mut seen = BTreeSet::new();
        for id in skipped {
            if !self.notes.referenced.contains(&id)
                && seen.insert(id.clone())
                && let Some(def) = self.notes.defs.remove(&id)
            {
                self.budget.add_blocks(1)?;
                self.out
                    .push_block(Block::paragraph(def.inlines), BlockAlignOrigin::None);
            }
        }
        self.out.finish(
            self.input,
            DocumentEnd {
                html_title: &self.head.title,
                is_cover_page: self.is_cover_page,
                is_lightbox_wrapper: self.is_lightbox_wrapper,
                cross_file_referenced: &self.notes.cross_file_referenced,
            },
            self.budget,
        )
    }
}

/// Where the label of note reference `n` ends when its own `</a>` never closed it, so the
/// rest of its content is prose: at its first child when it stays open to the end of the
/// document, else at its first block child. `None` when all of its content is the label.
fn unclosed_label_end(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if dom.closed_by_end_tag(n) {
        return None;
    }
    if dom.open_at_eof(n) {
        return dom.children_with_stray_ends(n).next();
    }
    dom.children_with_stray_ends(n)
        .find(|&c| dom.is_element(c) && !dom.tag(c).is_inline())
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

/// The visible text of a plain link to a note, with whitespace runs collapsed, and whether any
/// of it sits in a `<sup>`. `None` when the link holds more than styled text (a block, a line
/// break, an image, ruby, or another link), which makes it prose.
fn plain_anchor_marker(dom: &Dom, n: NodeId) -> Option<(String, bool)> {
    fn walk(dom: &Dom, n: NodeId, text: &mut String, sup: &mut bool) -> Option<()> {
        for c in dom.children(n) {
            if dom.is_text(c) {
                if text.len() <= MAX_NOTEREF_LABEL_BYTES {
                    text.push_str(&quire_core::importer::postprocess::collapse_inline_ws(
                        dom.text(c),
                    ));
                }
                continue;
            }
            if dom.pruned(c) {
                continue;
            }
            let tag = dom.tag(c);
            // A reopened copy of a link has no `href` of its own but links all the same.
            let simple = tag.kind() == TagKind::Inline
                && !dom.self_closed(c)
                && !is_ruby_root(dom, c)
                && !matches!(tag, Tag::Image | Tag::Rb | Tag::Rt | Tag::Rp)
                && !(tag == Tag::A && (dom.attr(c, "href").is_some() || dom.copy_of(c).is_some()));
            if !simple {
                return None;
            }
            *sup |= tag == Tag::Sup;
            walk(dom, c, text, sup)?;
        }
        Some(())
    }
    let mut text = String::new();
    let mut sup = false;
    walk(dom, n, &mut text, &mut sup)?;
    Some((text, sup))
}

/// Extracts `(dir, style, class, align)` from `n`'s attributes in one pass.
fn scan_layout_attrs(
    dom: &Dom,
    n: NodeId,
) -> (Option<&str>, Option<&str>, Option<&str>, Option<&str>) {
    let mut dir = None;
    let mut style = None;
    let mut class = None;
    let mut align = None;
    for (k, v) in dom.attrs(n) {
        let local = crate::opf::local_name(k);
        match local {
            "dir" => {
                dir.get_or_insert(v);
            }
            "style" => {
                style.get_or_insert(v);
            }
            "class" => {
                class.get_or_insert(v);
            }
            "align" => {
                align.get_or_insert(v);
            }
            _ => {}
        }
    }
    (dir, style, class, align)
}

/// The interned classes of `n` that complex-CSS ancestor rules of the document name.
fn ancestor_class_ids_from_class(
    class_attr: Option<&str>,
    input: &SectionInput<'_>,
    head: &Head,
) -> Vec<u32> {
    class_attr
        .map(|c| {
            collect_relevant_ancestor_class_ids(
                c,
                input.manifest_css_rules,
                head.local_css.as_ref(),
            )
        })
        .unwrap_or_default()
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
            inline_list_style_type(dom, n).or_else(|| {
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
    }
}

fn parse_ordinal(raw: &str) -> Option<u32> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .map(|n| n.clamp(0, u32::MAX as i64) as u32)
}

fn inline_list_style_type(dom: &Dom, n: NodeId) -> Option<OrderedListStyle> {
    let style_raw = dom.attr(n, "style")?;
    for decl in style_raw.split(';') {
        if let Some((k, v)) = decl.split_once(':')
            && k.trim().eq_ignore_ascii_case("list-style-type")
            && let Some(parsed) = OrderedListStyle::from_css_list_style_type(v)
        {
            return Some(parsed);
        }
    }
    None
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
