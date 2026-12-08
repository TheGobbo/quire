//! Streaming XHTML body parser: turns one spine document into `ParsedSection`s.
//!
//! EPUB content is often not well formed, so the parser recovers the way an HTML reader would
//! instead of failing or dropping text:
//!
//! - An unclosed `<head>` ends where `<body>` or any body content block starts.
//! - A `<head>` that opens after `<body>` is ignored, and so is everything it would have
//!   configured: a `<style>` inside it is not applied, the same as any other `<style>` in the
//!   body.
//! - An unclosed `<p>`, heading, `<li>`, `<tr>`, `<caption>`, or cell ends where the next one starts.
//! - A properly closed `<table>` is never torn by stray blocks between rows (their text becomes
//!   paragraphs beside the table); a `<table>` without a matching `</table>` ends at the next
//!   block, heading, TOC anchor outside cells, `</body>`, or EOF.

use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::{BytesEnd, BytesStart, Event};

use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES, short_path,
};
use quire_core::importer::postprocess::{
    collapse_ws, is_text_scene_break, looks_like_section_heading, normalize_inlines,
    path_has_cover_token, strip_leading_list_bullet,
};
use quire_core::importer::zip_io::{file_stem, resolve_href};
use quire_core::model::{
    Block, Inline, NodeKind, OrderedListStyle, SourceWritingMode, TextDirection,
};
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::css::{
    CssAlignRules, OriginAllocator, OriginId, css_declares_vertical_rl, css_rule_limit_warning,
    parse_css_align_rules, parse_inline_style_direction,
};
use crate::opf::{
    attr_value, epub_type_value, format_xml_error, inspect_writing_mode_meta, local_name,
};

use super::align::{
    AlignSource, AlignStack, AncestorStack, ComplexCssRuleCache, DirStack,
    collect_relevant_ancestor_class_ids, is_align_container_tag, resolve_element_align,
    sync_origins,
};
use super::figures::{
    FigureCaption, FigureState, ImageImporter, ImageSource, attach_figure_caption,
    is_figure_caption, is_figure_container,
};
use super::footnotes::{
    CrossFileFootnotes, FootnoteDef, XhtmlPrescan, is_footnote_container,
    is_html_footnotes_container, is_noteref_anchor, looks_like_plain_footnote_marker,
    prescan_xhtml, strip_leading_note_marker,
};
use super::ruby::{RubySpanRole, RubyState, classify_ruby_span};
use super::tags::{
    has_class_token, has_cover_token, is_applicable_style_media, is_block_container_tag,
    is_body_content_tag, is_explicit_frontmatter_container, is_hidden_element, is_html_void_tag,
    is_skipped_tag, is_svg_metadata_tag, pg_boilerplate_section_title,
};
use super::{BlockAlignOrigin, ParsedSection, XhtmlDocMeta, push_entity_ref, push_styled_text};

const MAX_HEAD_STYLE_BYTES: usize = 256 * 1024;
/// Maximum HTML `<title>` text retained per document so malformed multi-megabyte titles stay bounded.
const MAX_HTML_TITLE_BYTES: usize = 16 * 1024;
/// A note reference longer than this is not a marker, so its text is not collected further.
const MAX_NOTEREF_LABEL_BYTES: usize = 64;

/// Per-file inputs that stay fixed for the whole parse.
pub(super) struct SectionInput<'b> {
    pub(super) source_path: &'b str,
    pub(super) file_dir: &'b str,
    pub(super) default_title: &'b str,
    pub(super) fragment_splits: Option<&'b HashMap<&'b str, &'b str>>,
    pub(super) has_unfragmented_toc: bool,
    pub(super) allow_leading_continuation: bool,
    pub(super) isolate_preface_container: bool,
    pub(super) manifest_css_rules: &'b CssAlignRules,
    pub(super) book_is_rtl: bool,
}

/// Buffered anchor content for a plain (non-`noteref`) link targeting a footnote/endnote.
/// Resolved on `</a>`: short footnote markers become `Inline::Footnote`, while prose anchor
/// text is kept intact (`R2-06`).
struct PendingPlainNoteref {
    depth: usize,
    in_sup: bool,
    target_path: Option<String>,
    frag: String,
    inlines: Vec<Inline>,
}

/// One TOC-split chunk buffered inside an explicit `epub:type="footnotes|endnotes"` container.
struct NotesContainerChunk {
    blocks: Vec<Block>,
    origins: Vec<BlockAlignOrigin>,
    skipped_footnote_ids: Vec<String>,
    fragment_split: Option<(String, String)>,
}

/// Buffered chunks collected while inside an explicit `epub:type="footnotes|endnotes"` container
/// so multi-split all-consumed endnotes shells are discarded cleanly as a whole on container close
/// without mutating enclosing chapters or tearing blockquotes (`R2A-03`, `R3C-01`, `R3C-02`).
struct NotesContainerBuffer {
    tags: Vec<String>,
    overflow: usize,
    outer_depth: Option<usize>,
    is_html_footnotes: bool,
    chunks: Vec<NotesContainerChunk>,
}

impl NotesContainerBuffer {
    fn current_chunk(&self) -> &NotesContainerChunk {
        self.chunks
            .last()
            .expect("NotesContainerBuffer always holds at least one chunk")
    }

    fn current_chunk_mut(&mut self) -> &mut NotesContainerChunk {
        self.chunks
            .last_mut()
            .expect("NotesContainerBuffer always holds at least one chunk")
    }
}

/// Streaming state machine that turns one XHTML document into `ParsedSection`s.
pub(super) struct SectionParser<'b, 'a> {
    input: SectionInput<'b>,
    images: ImageImporter<'b, 'a>,
    origin_alloc: &'b mut OriginAllocator,
    shared_css_cache: &'b mut ComplexCssRuleCache,
    content_budget: &'b mut ImportContentBudget,
    import_warnings: &'b mut ImportWarningLog,
    footnote_defs: HashMap<String, FootnoteDef>,
    same_file_referenced_footnotes: HashSet<String>,
    actually_skipped_footnote_ids: Vec<String>,
    unclosed_tables: HashSet<u64>,
    referenced_footnotes: HashSet<String>,
    cross_file_referenced_footnotes: HashSet<String>,
    cross_file_footnotes: Option<&'b mut CrossFileFootnotes>,
    doc_meta: XhtmlDocMeta,
    local_css_rules: Option<CssAlignRules>,
    html_open: bool,
    html_class_attr: Option<String>,

    sections: Vec<ParsedSection>,
    pending_nodes: usize,
    cur_title: String,
    cur_is_continuation: bool,
    matched_any_fragment: bool,
    cur_blocks: Vec<Block>,
    cur_origins: Vec<BlockAlignOrigin>,
    cur_skipped_footnote_ids: Vec<String>,
    cur_discarded_notes_container: bool,
    notes_container: Option<NotesContainerBuffer>,
    container_tags: Vec<&'static str>,
    container_tags_overflow: usize,
    html_title: String,
    is_cover_page: bool,
    is_lightbox_wrapper: bool,

    in_head: bool,
    head_skip_tag: Option<String>,
    seen_body: bool,
    in_title: bool,
    in_head_style: bool,
    head_style_buf: String,
    skip_depth: usize,
    svg_depth: usize,
    footnote_aside_depth: usize,
    noteref_depth: usize,
    noteref_label: String,
    cur_noteref_stripped_leading_backlink: bool,
    cur_noteref_has_leading_backlink_anchor: bool,
    pending_plain_noteref: Option<PendingPlainNoteref>,
    pg_boilerplate_tags: Vec<String>,
    pg_boilerplate_overflow: usize,
    pg_boilerplate_is_header: bool,
    after_pg_header: bool,
    saw_pg_footer: bool,
    preface_tags: Vec<String>,
    preface_overflow: usize,
    saw_preface: bool,
    cur_is_explicit_frontmatter: bool,
    cur_is_endnotes_section: bool,
    cur_explicit_node_kind: Option<NodeKind>,
    cur_has_quire_chapter_title: bool,
    cur_matched_fragment: Option<String>,
    in_quire_chapter_title: bool,
    quire_chapter_title_buf: String,
    active_link_href: Option<String>,
    link_depth: usize,
    in_blockquote: bool,
    quote_blocks: Vec<Block>,
    quote_origins: Vec<Option<OriginId>>,
    figure: Option<FigureState>,
    align_stack: AlignStack,
    ancestors: AncestorStack,
    dir_stack: DirStack,

    in_list: Option<ActiveListState>,
    list_items: Vec<Vec<Inline>>,
    in_list_item: bool,
    active_list_item_literal: bool,
    list_item_inlines: Vec<Inline>,
    list_has_visible: bool,
    list_item_has_visible: bool,
    list_item_had_leading_image: bool,
    list_accepts_leading_images: bool,
    leading_list_blocks: Vec<Block>,
    trailing_list_blocks: Vec<Block>,

    table_depth: usize,
    cur_table_unclosed: bool,
    table_headers: Vec<Vec<Inline>>,
    table_rows: Vec<Vec<Vec<Inline>>>,
    cur_row: Vec<Vec<Inline>>,
    cur_row_is_header: bool,
    in_cell: bool,
    cell_inlines: Vec<Inline>,
    cell_has_visible: bool,
    cell_had_leading_image: bool,
    /// Block containers open inside an unclosed table outside its cells and rows. Text in one is
    /// prose that follows the unclosed table, not table content.
    table_foreign_depth: usize,
    /// Text found between rows or cells, kept out of both.
    table_stray_inlines: Vec<Inline>,
    in_table_caption: bool,
    caption_stack_open: bool,
    table_caption_inlines: Vec<Inline>,
    table_caption_align: Option<AlignSource>,
    table_has_visible: bool,
    table_accepts_leading_images: bool,
    leading_table_blocks: Vec<(Block, Option<OriginId>)>,
    trailing_table_blocks: Vec<(Block, Option<OriginId>)>,

    active_heading: Option<u8>,
    active_para: bool,
    active_para_literal: bool,
    open_block_stack_tag: Option<&'static str>,
    active_block_align: Option<AlignSource>,
    inlines: Vec<Inline>,
    inlines_has_visible: bool,
    /// Images met in a heading before its text. They go out ahead of the heading, in source
    /// order.
    pending_pre_block_images: Vec<Block>,
    pending_post_block_images: Vec<Block>,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    ruby: RubyState,
}

impl<'b, 'a> SectionParser<'b, 'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        input: SectionInput<'b>,
        images: ImageImporter<'b, 'a>,
        prescan: XhtmlPrescan,
        mut cross_file_footnotes: Option<&'b mut CrossFileFootnotes>,
        origin_alloc: &'b mut OriginAllocator,
        shared_css_cache: &'b mut ComplexCssRuleCache,
        content_budget: &'b mut ImportContentBudget,
        import_warnings: &'b mut ImportWarningLog,
    ) -> Self {
        let mut referenced_footnotes: HashSet<String> = HashSet::new();
        let mut cross_file_referenced_footnotes: HashSet<String> = HashSet::new();
        if let Some(cross) = cross_file_footnotes.as_deref_mut() {
            cross.record_parsed_file_defs(input.source_path, &prescan.footnote_defs);
            for id in cross.consumed_ids_for(input.source_path) {
                if prescan.footnote_defs.contains_key(&id) {
                    referenced_footnotes.insert(id.clone());
                    cross_file_referenced_footnotes.insert(id);
                }
            }
        }
        // Only treat blocks preceding the first fragment anchor as a continuation of the previous
        // chapter when the file has no unfragmented TOC entry of its own and a previous chapter exists.
        let cur_title = if input.allow_leading_continuation {
            String::new()
        } else {
            input.default_title.to_string()
        };
        let cur_is_continuation = input.allow_leading_continuation;
        let is_cover_page = path_has_cover_token(input.source_path);
        let is_lightbox_wrapper = input.source_path.to_ascii_lowercase().contains(".wrap-");
        Self {
            input,
            images,
            origin_alloc,
            shared_css_cache,
            content_budget,
            import_warnings,
            footnote_defs: prescan.footnote_defs,
            same_file_referenced_footnotes: prescan.same_file_referenced_footnotes,
            actually_skipped_footnote_ids: Vec::new(),
            unclosed_tables: prescan.unclosed_tables,
            referenced_footnotes,
            cross_file_referenced_footnotes,
            cross_file_footnotes,
            doc_meta: XhtmlDocMeta::default(),
            local_css_rules: None,
            html_open: false,
            html_class_attr: None,

            sections: Vec::new(),
            pending_nodes: 0,
            cur_title,
            cur_is_continuation,
            matched_any_fragment: false,
            cur_blocks: Vec::new(),
            cur_origins: Vec::new(),
            cur_skipped_footnote_ids: Vec::new(),
            cur_discarded_notes_container: false,
            notes_container: None,
            container_tags: Vec::new(),
            container_tags_overflow: 0,
            html_title: String::new(),
            is_cover_page,
            is_lightbox_wrapper,

            in_head: false,
            head_skip_tag: None,
            seen_body: false,
            in_title: false,
            in_head_style: false,
            head_style_buf: String::new(),
            skip_depth: 0,
            svg_depth: 0,
            footnote_aside_depth: 0,
            noteref_depth: 0,
            noteref_label: String::new(),
            cur_noteref_stripped_leading_backlink: false,
            cur_noteref_has_leading_backlink_anchor: false,
            pending_plain_noteref: None,
            pg_boilerplate_tags: Vec::new(),
            pg_boilerplate_overflow: 0,
            pg_boilerplate_is_header: false,
            after_pg_header: false,
            saw_pg_footer: false,
            preface_tags: Vec::new(),
            preface_overflow: 0,
            saw_preface: false,
            cur_is_explicit_frontmatter: false,
            cur_is_endnotes_section: false,
            cur_explicit_node_kind: None,
            cur_has_quire_chapter_title: false,
            cur_matched_fragment: None,
            in_quire_chapter_title: false,
            quire_chapter_title_buf: String::new(),
            active_link_href: None,
            link_depth: 0,
            in_blockquote: false,
            quote_blocks: Vec::new(),
            quote_origins: Vec::new(),
            figure: None,
            align_stack: AlignStack::default(),
            ancestors: AncestorStack::default(),
            dir_stack: DirStack::default(),

            in_list: None,
            list_items: Vec::new(),
            in_list_item: false,
            active_list_item_literal: false,
            list_item_inlines: Vec::new(),
            list_has_visible: false,
            list_item_has_visible: false,
            list_item_had_leading_image: false,
            list_accepts_leading_images: true,
            leading_list_blocks: Vec::new(),
            trailing_list_blocks: Vec::new(),

            table_depth: 0,
            cur_table_unclosed: false,
            table_headers: Vec::new(),
            table_rows: Vec::new(),
            cur_row: Vec::new(),
            cur_row_is_header: false,
            in_cell: false,
            cell_inlines: Vec::new(),
            cell_has_visible: false,
            cell_had_leading_image: false,
            table_foreign_depth: 0,
            table_stray_inlines: Vec::new(),
            in_table_caption: false,
            caption_stack_open: false,
            table_caption_inlines: Vec::new(),
            table_caption_align: None,
            table_has_visible: false,
            table_accepts_leading_images: true,
            leading_table_blocks: Vec::new(),
            trailing_table_blocks: Vec::new(),

            active_heading: None,
            active_para: false,
            active_para_literal: false,
            open_block_stack_tag: None,
            active_block_align: None,
            inlines: Vec::new(),
            inlines_has_visible: false,
            pending_pre_block_images: Vec::new(),
            pending_post_block_images: Vec::new(),
            em_depth: 0,
            strong_depth: 0,
            sup_depth: 0,
            sub_depth: 0,
            ruby: RubyState::default(),
        }
    }

    pub(super) fn parse(
        mut self,
        xhtml: &str,
    ) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
        let mut reader = Reader::from_str(xhtml);
        reader.config_mut().check_end_names = false;

        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) => {
                    let event_pos = reader.buffer_position();
                    self.on_start(&e, event_pos)?;
                }
                Ok(Event::Empty(e)) => self.on_empty(&e)?,
                // A CDATA section is character data: it takes the same path as a text node.
                Ok(Event::CData(e)) => self.on_text(e.as_ref())?,
                Ok(Event::Text(e)) => self.on_text(e.as_ref())?,
                Ok(Event::GeneralRef(e)) => {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    self.on_text(&decoded)?;
                }
                Ok(Event::End(e)) => self.on_end(&e)?,
                Ok(Event::Eof) => break,
                Err(err) => {
                    let source_path = self.input.source_path;
                    return Err(ImportError::Parse(format_xml_error(source_path, &err)));
                }
                _ => {}
            }
        }

        self.finish()
    }

    fn has_complex_css(&self) -> bool {
        !self.input.manifest_css_rules.complex_rules.is_empty()
            || self
                .local_css_rules
                .as_ref()
                .is_some_and(|l| !l.complex_rules.is_empty())
    }

    fn on_start(&mut self, e: &BytesStart<'_>, event_pos: u64) -> Result<(), ImportError> {
        let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
        let is_void = is_html_void_tag(&tag);
        if tag == "html" {
            capture_doc_meta(e, &mut self.doc_meta);
            if !is_void {
                self.html_open = true;
                self.html_class_attr = attr_value(e, "class");
            }
        }
        // An unclosed `<head>` ends implicitly when `<body>` or any body block element starts,
        // unless we are inside a skipped head element (`<script>`, `<noscript>`, `<template>`);
        // a late `<head>` inside `<body>` is ignored per HTML5 tree construction so it cannot
        // swallow body prose.
        if self.in_head {
            if self.head_skip_tag.is_some() {
                return Ok(());
            }
            if is_body_content_tag(&tag) {
                if self.in_head_style {
                    self.close_head_style();
                }
                self.in_head = false;
                self.in_title = false;
            }
        }
        if tag == "head" {
            if !self.seen_body {
                self.in_head = true;
            }
            return Ok(());
        }
        if tag == "title" && self.in_head {
            self.in_title = true;
            return Ok(());
        }
        if tag == "style" && self.in_head {
            if is_applicable_style_media(e) {
                self.in_head_style = true;
                self.head_style_buf.clear();
            }
            return Ok(());
        }
        if self.in_head {
            if tag == "meta" {
                self.inspect_head_meta(e);
            } else if !is_void && (is_skipped_tag(&tag) || tag == "template") {
                self.head_skip_tag = Some(tag);
            }
            return Ok(());
        }
        if self.skip_depth > 0 {
            if !is_void {
                self.skip_depth += 1;
            }
            return Ok(());
        }
        if is_skipped_tag(&tag)
            || is_hidden_element(e)
            || (self.svg_depth > 0 && is_svg_metadata_tag(&tag))
        {
            if !is_void {
                self.skip_depth = 1;
            }
            return Ok(());
        }
        if self.footnote_aside_depth > 0 {
            if !is_void {
                self.footnote_aside_depth += 1;
            }
            return Ok(());
        }
        if self.noteref_depth > 0 {
            if !is_void {
                self.noteref_depth += 1;
            }
            return Ok(());
        }

        if tag == "svg" && !is_void {
            self.svg_depth += 1;
        }

        if tag == "body" {
            self.seen_body = true;
            capture_doc_meta(e, &mut self.doc_meta);
            if let Some(kind) = parse_explicit_section_epub_type(e) {
                self.cur_explicit_node_kind = Some(kind);
            }
            if attr_value(e, "class")
                .as_deref()
                .is_some_and(has_cover_token)
                || attr_value(e, "type")
                    .or_else(|| attr_value(e, "epub:type"))
                    .as_deref()
                    .is_some_and(has_cover_token)
            {
                self.is_cover_page = true;
            }
        } else if tag == "section"
            && self.cur_blocks.is_empty()
            && !self.in_blockquote
            && self.table_depth == 0
            && let Some(kind) = parse_explicit_section_epub_type(e)
        {
            self.cur_explicit_node_kind = Some(kind);
        }

        // Skip footnote definition containers from body flow ONLY when a same-file or cross-file
        // note reference actually consumes them; unreferenced notes and `epub:type="note"`
        // sidebars parse naturally in place in original chapter and document order (`R3-05`).
        let is_note_def = is_footnote_container(&tag, e)
            || (tag == "li"
                && self
                    .notes_container
                    .as_ref()
                    .is_some_and(|nc| nc.is_html_footnotes));
        if is_note_def
            && let Some(id) = attr_value(e, "id")
            && self.footnote_defs.contains_key(&id)
            && (self.same_file_referenced_footnotes.contains(&id)
                || self.cross_file_referenced_footnotes.contains(&id))
        {
            self.actually_skipped_footnote_ids.push(id.clone());
            if let Some(ref mut nc) = self.notes_container {
                nc.current_chunk_mut().skipped_footnote_ids.push(id);
            } else {
                self.cur_skipped_footnote_ids.push(id);
            }
            self.footnote_aside_depth = 1;
            return Ok(());
        }

        // Buffer explicit endnotes/footnotes containers (e.g. `<section epub:type="footnotes">`)
        // separately from the enclosing chapter instead of splitting/closing the active section.
        // On its matching close tag, if all skipped notes were consumed and only shell blocks
        // (headings or `<hr/>` scene breaks) remain, the buffer is discarded cleanly (`R2A-03`).
        let notes_outer_depth =
            (self.container_tags_overflow == 0).then_some(self.container_tags.len());
        let mut opened_notes_container_here = false;
        if let Some(ref mut nc) = self.notes_container {
            if !is_void {
                if nc.tags.len() >= MAX_NESTING_DEPTH {
                    nc.overflow += 1;
                } else {
                    nc.tags.push(tag.clone());
                }
            }
        } else if !is_void
            && !self.in_blockquote
            && self.table_depth == 0
            && self.pg_boilerplate_tags.is_empty()
            && is_endnotes_container(&tag, e)
        {
            self.open_notes_container(&tag, e, notes_outer_depth)?;
            opened_notes_container_here = true;
        }
        if !is_void && let Some(norm) = notes_enclosing_container_tag(&tag) {
            if self.container_tags.len() >= MAX_NESTING_DEPTH {
                self.container_tags_overflow += 1;
            } else {
                self.container_tags.push(norm);
            }
        }

        // Isolate Project Gutenberg `#pg-header` and `#pg-footer` boilerplate containers
        // into dedicated sections so adjacent real text (Half Title / final chapter) stays intact.
        if !self.pg_boilerplate_tags.is_empty() {
            if !is_void {
                if self.pg_boilerplate_tags.len() >= MAX_NESTING_DEPTH {
                    self.pg_boilerplate_overflow += 1;
                } else {
                    self.pg_boilerplate_tags.push(tag.clone());
                }
            }
        } else if let Some(pg_title) = pg_boilerplate_section_title(&tag, e) {
            self.open_pg_boilerplate(&tag, pg_title)?;
        }

        // Isolate explicit standalone-HTML frontmatter wrappers (`<div id="preface">`,
        // `<div class="preface">`, `<section epub:type="frontmatter">`) ahead of chapters so
        // lengthy AO3 tag/summary prefaces stay `NodeKind::FrontMatter` cleanly.
        if self.input.isolate_preface_container && self.pg_boilerplate_tags.is_empty() {
            if !self.preface_tags.is_empty() {
                if !is_void {
                    if self.preface_tags.len() >= MAX_NESTING_DEPTH {
                        self.preface_overflow += 1;
                    } else {
                        self.preface_tags.push(tag.clone());
                    }
                }
            } else if !self.saw_preface
                && self.sections.is_empty()
                && !is_void
                && is_explicit_frontmatter_container(&tag, e)
            {
                self.open_preface_container(&tag)?;
            }
        }

        // The table ends before the anchor splits the section, so an unclosed table stays in the
        // chapter it belongs to.
        self.track_table_scope(&tag, is_void)?;
        self.split_at_fragment_anchor(&tag, e, opened_notes_container_here)?;

        if self.link_depth > 0 && !is_void {
            self.link_depth += 1;
        }
        if let Some(ref mut pending) = self.pending_plain_noteref
            && !is_void
        {
            pending.depth += 1;
        }

        self.track_figure_start(&tag, e, is_void)?;

        // Close an unclosed `<caption>` BEFORE pushing the next table part's alignment/direction
        // frames so `<caption>`'s alignment never leaks onto following rows or out of the table.
        if self.in_table_caption
            && self.table_depth == 1
            && matches!(
                tag.as_str(),
                "caption" | "thead" | "tbody" | "tfoot" | "tr" | "th" | "td"
            )
        {
            self.close_table_caption()?;
        }

        if (self.in_cell || self.in_table_caption || self.in_list_item)
            && matches!(
                tag.as_str(),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"
            )
        {
            self.separate_inline_container_block()?;
        }

        let elem_dir = element_dir(e);
        self.pop_implicitly_closed_block(&tag);
        if self.content_budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        let eff_is_rtl = self.is_rtl_context(elem_dir);
        if !is_void {
            self.dir_stack.push(&tag, elem_dir);
        }
        let align_entry = if is_align_container_tag(&tag) && !is_void {
            Some(resolve_element_align(
                &tag,
                e,
                &mut self.ancestors,
                self.input.manifest_css_rules,
                self.local_css_rules.as_ref(),
                self.shared_css_cache,
                self.content_budget,
                eff_is_rtl,
            ))
        } else {
            None
        };
        if !is_void && self.has_complex_css() && !self.content_budget.is_complex_css_exhausted() {
            let classes = attr_value(e, "class")
                .map(|c| {
                    collect_relevant_ancestor_class_ids(
                        &c,
                        self.input.manifest_css_rules,
                        self.local_css_rules.as_ref(),
                    )
                })
                .unwrap_or_default();
            self.ancestors.push(&tag, classes, self.content_budget);
        }
        if self.content_budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }

        // A block container ends the open paragraph: implicit bare text, and also a `<p>` that
        // the source left unclosed. The `<p>` already lost its alignment and direction entries
        // above, so text of the container must not join it.
        if align_entry.is_some()
            && self.table_depth == 0
            && !self.in_list_item
            && self.active_para
            && is_block_container_tag(&tag)
        {
            self.flush_text_block()?;
        }

        match tag.as_str() {
            "a" => self.open_anchor(e)?,
            "table" => {
                if self.table_depth == 0 {
                    self.flush_text_block()?;
                    self.flush_list()?;
                    self.cur_table_unclosed = self.unclosed_tables.contains(&event_pos);
                    self.table_headers.clear();
                    self.table_rows.clear();
                    self.cur_row.clear();
                    self.cur_row_is_header = false;
                    self.in_cell = false;
                    self.cell_inlines.clear();
                    self.cell_has_visible = false;
                    self.cell_had_leading_image = false;
                    self.table_foreign_depth = 0;
                    self.table_stray_inlines.clear();
                    self.in_table_caption = false;
                    self.caption_stack_open = false;
                    self.table_caption_inlines.clear();
                    self.table_caption_align = None;
                    self.table_has_visible = false;
                    self.table_accepts_leading_images = true;
                    self.leading_table_blocks.clear();
                    self.trailing_table_blocks.clear();
                }
                self.table_depth += 1;
            }
            "caption" if self.table_depth == 1 && !self.in_cell => {
                self.close_table_caption()?;
                self.close_table_row()?;
                let eff_align = if let Some(entry) = align_entry {
                    self.align_stack.push(&tag, entry)
                } else {
                    self.align_stack.current()
                };
                self.in_table_caption = true;
                self.caption_stack_open = true;
                self.table_caption_inlines.clear();
                self.table_caption_align = eff_align;
                return Ok(());
            }
            "thead" | "tbody" | "tfoot" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_table_row()?;
            }
            "tr" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_table_row()?;
            }
            "th" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_cell()?;
                self.cur_row_is_header = true;
                self.in_cell = true;
                self.cell_inlines.clear();
                self.cell_has_visible = false;
                self.cell_had_leading_image = false;
            }
            "td" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_cell()?;
                self.in_cell = true;
                self.cell_inlines.clear();
                self.cell_has_visible = false;
                self.cell_had_leading_image = false;
            }
            "ol" | "ul" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                let ordered = tag == "ol";
                let start = if ordered {
                    attr_value(e, "start")
                        .and_then(|v| v.trim().parse::<i64>().ok())
                        .map(|n| n.clamp(0, u32::MAX as i64) as u32)
                } else {
                    None
                };
                let list_style = if ordered {
                    parse_inline_list_style_type(e).or_else(|| {
                        attr_value(e, "type").and_then(|v| OrderedListStyle::from_html_type(&v))
                    })
                } else {
                    None
                };
                self.in_list = Some(ActiveListState {
                    ordered,
                    start,
                    list_style,
                    next_ordinal: start.unwrap_or(1),
                });
                self.list_has_visible = false;
                self.list_item_has_visible = false;
                self.list_item_had_leading_image = false;
                self.list_accepts_leading_images = true;
            }
            "li" if self.table_depth == 0 => {
                if self.in_list.is_some() {
                    self.close_list_item()?;
                    if let Some(mut list_state) = self.in_list
                        && list_state.ordered
                        && let Some(val) = attr_value(e, "value")
                            .and_then(|v| v.trim().parse::<i64>().ok())
                            .map(|n| n.clamp(0, u32::MAX as i64) as u32)
                    {
                        if self.list_items.is_empty() {
                            list_state.start = Some(val);
                            list_state.next_ordinal = val;
                            self.in_list = Some(list_state);
                        } else if val != list_state.next_ordinal {
                            let items = std::mem::take(&mut self.list_items);
                            self.content_budget.add_blocks(1)?;
                            self.push_block(
                                Block::ordered_list(items, list_state.start, list_state.list_style),
                                None,
                            );
                            list_state.start = Some(val);
                            list_state.next_ordinal = val;
                            self.in_list = Some(list_state);
                        }
                    }
                    self.in_list_item = true;
                    self.active_list_item_literal = has_class_token(e, |t| t == "quire-literal-li");
                    self.list_item_inlines.clear();
                } else {
                    self.flush_text_block()?;
                    // Stray `<li>` outside a list opens an implicit paragraph.
                    self.begin_para();
                }
            }
            "p" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                    let eff_align = if let Some(entry) = align_entry {
                        self.align_stack.push(&tag, entry)
                    } else {
                        self.align_stack.current()
                    };
                    self.begin_para();
                    self.active_para_literal = has_class_token(e, |t| t == "quire-literal-p");
                    self.open_block_stack_tag = Some("p");
                    self.active_block_align = eff_align;
                    return Ok(());
                }
            }
            "dt" | "dd" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                if tag == "h1"
                    && !self.in_blockquote
                    && self.notes_container.is_none()
                    && self.cur_blocks.is_empty()
                    && !self.cur_has_quire_chapter_title
                    && has_class_token(e, |t| t == "quire-chapter-title")
                {
                    self.in_quire_chapter_title = true;
                    self.cur_has_quire_chapter_title = true;
                    self.quire_chapter_title_buf.clear();
                } else {
                    let eff_align = if let Some(entry) = align_entry {
                        self.align_stack.push(&tag, entry)
                    } else {
                        self.align_stack.current()
                    };
                    let lvl = tag.as_bytes()[1].saturating_sub(b'0').clamp(1, 6);
                    self.active_heading = Some(lvl);
                    self.open_block_stack_tag = Some(heading_tag_name(lvl));
                    self.active_block_align = eff_align;
                    return Ok(());
                }
            }
            "blockquote" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                self.in_blockquote = true;
            }
            "em" | "i" => self.em_depth += 1,
            "strong" | "b" => self.strong_depth += 1,
            "sup" => {
                self.sup_depth += 1;
                if let Some(ref mut pending) = self.pending_plain_noteref {
                    pending.in_sup = true;
                }
            }
            "sub" => self.sub_depth += 1,
            "ruby" => {
                self.flush_pending_plain_noteref_as_prose();
                self.begin_para_for_ruby();
                self.ruby.start();
            }
            "rb" if self.ruby.active => self.ruby.start_rb(self.content_budget)?,
            "rt" if self.ruby.active => self.ruby.start_rt(),
            "rp" if self.ruby.active => self.ruby.in_rp = true,
            "span" => {
                if !self.ruby.active {
                    if classify_ruby_span(e, false) == Some(RubySpanRole::Container) {
                        self.flush_pending_plain_noteref_as_prose();
                        self.begin_para_for_ruby();
                        self.ruby.start_span();
                    }
                } else {
                    let role = classify_ruby_span(e, true).unwrap_or(RubySpanRole::Other);
                    self.ruby.enter_span(role, self.content_budget)?;
                }
            }
            "hr" if self.table_depth == 0 => self.push_scene_break()?,
            "br" => {
                self.flush_pending_plain_noteref_as_prose();
                self.push_line_break()?;
            }
            "img" | "image" => {
                self.flush_pending_plain_noteref_as_prose();
                self.push_image(e)?;
            }
            _ => {}
        }

        if let Some(entry) = align_entry {
            self.align_stack.push(&tag, entry);
        }
        Ok(())
    }

    fn on_empty(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
        if self.in_head {
            if self.head_skip_tag.is_none() && is_body_content_tag(&tag) {
                if self.in_head_style {
                    self.close_head_style();
                }
                self.in_head = false;
                self.in_title = false;
            } else {
                if self.head_skip_tag.is_none() && tag == "meta" {
                    self.inspect_head_meta(e);
                }
                return Ok(());
            }
        }
        if self.skip_depth > 0 || self.footnote_aside_depth > 0 || self.noteref_depth > 0 {
            return Ok(());
        }
        if is_skipped_tag(&tag)
            || is_hidden_element(e)
            || (self.svg_depth > 0 && is_svg_metadata_tag(&tag))
        {
            return Ok(());
        }
        self.track_table_scope(&tag, true)?;
        self.split_at_fragment_anchor(&tag, e, false)?;

        match tag.as_str() {
            "th" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_cell()?;
                self.cur_row_is_header = true;
                self.content_budget.add_inlines(1)?;
                self.cur_row.push(Vec::new());
            }
            "td" if self.table_depth == 1 => {
                self.close_table_caption()?;
                self.close_cell()?;
                self.content_budget.add_inlines(1)?;
                self.cur_row.push(Vec::new());
            }
            "br" => self.push_line_break()?,
            "dt" | "dd" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                }
            }
            "hr" if self.table_depth == 0 => self.push_scene_break()?,
            "img" | "image" => self.push_image(e)?,
            _ => {}
        }
        Ok(())
    }

    /// Handles character data. Text events, CDATA sections, and decoded entity references share
    /// this path.
    fn on_text(&mut self, txt: &str) -> Result<(), ImportError> {
        if self.head_skip_tag.is_some() {
            return Ok(());
        }
        if self.in_head_style {
            self.push_head_style(txt);
        } else if self.in_title {
            let added = push_bounded_utf8(&mut self.html_title, txt, MAX_HTML_TITLE_BYTES);
            if added > 0 {
                self.content_budget.add_text_bytes(added)?;
            }
        } else if !self.in_head && self.skip_depth == 0 && self.footnote_aside_depth == 0 {
            if self.in_quire_chapter_title {
                let added =
                    push_bounded_utf8(&mut self.quire_chapter_title_buf, txt, MAX_HTML_TITLE_BYTES);
                if added > 0 {
                    self.content_budget.add_text_bytes(added)?;
                }
            } else if self.noteref_depth == 0 {
                self.push_body_text(txt)?;
            } else if self.noteref_label.len() <= MAX_NOTEREF_LABEL_BYTES {
                // The reference text is not body text. It is kept to find its copy in the note.
                self.noteref_label.push_str(txt);
            }
        }
        Ok(())
    }

    fn on_end(&mut self, e: &BytesEnd<'_>) -> Result<(), ImportError> {
        let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
        if is_html_void_tag(&tag) {
            return Ok(());
        }
        if tag == "head" {
            self.in_head = false;
            self.in_head_style = false;
            self.head_skip_tag = None;
            return Ok(());
        }
        if self.in_head && self.head_skip_tag.is_some() {
            if self.head_skip_tag.as_deref() == Some(tag.as_str()) {
                self.head_skip_tag = None;
            }
            return Ok(());
        }
        if tag == "title" && self.in_title {
            self.in_title = false;
            return Ok(());
        }
        if tag == "style" && self.in_head_style {
            self.close_head_style();
            return Ok(());
        }
        if self.skip_depth > 0 {
            self.skip_depth -= 1;
            return Ok(());
        }
        if self.footnote_aside_depth > 0 {
            self.footnote_aside_depth -= 1;
            return Ok(());
        }
        if self.noteref_depth > 0 {
            self.noteref_depth -= 1;
            if self.noteref_depth == 0 {
                self.close_noteref();
                // `<a noteref>` ran `track_figure_start` and pushed onto `pg_boilerplate_tags`
                // before `open_anchor` set `noteref_depth`, so close them on its matching `</a>`.
                self.track_figure_end()?;
                self.track_notes_container_end("a")?;
                self.track_pg_boilerplate_end("a")?;
            }
            return Ok(());
        }
        if tag == "svg" {
            self.svg_depth = self.svg_depth.saturating_sub(1);
        }
        if self.link_depth > 0 {
            self.link_depth -= 1;
            if self.link_depth == 0 {
                self.active_link_href = None;
            }
        }
        if let Some(ref mut pending) = self.pending_plain_noteref {
            pending.depth = pending.depth.saturating_sub(1);
            if pending.depth == 0 {
                let finished = self.pending_plain_noteref.take().expect("just matched");
                self.close_pending_plain_noteref(finished)?;
            }
        }

        // `flush_text_block` and `close_table_caption` pop the stack frames of the `<p>`,
        // heading, or `<caption>` they close. The shared pop below must then be skipped, or it
        // would close an outer frame (or consume one overflow slot) for the same end tag.
        let closes_open_block = self.open_block_stack_tag == Some(tag.as_str());
        let closes_open_caption = tag == "caption" && self.caption_stack_open;

        if self.table_depth > 0 && !self.in_cell && !self.in_table_caption {
            if is_block_container_tag(&tag) {
                self.table_foreign_depth = self.table_foreign_depth.saturating_sub(1);
            }
            if is_block_container_tag(&tag)
                || matches!(
                    tag.as_str(),
                    "p" | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "blockquote"
                        | "ol"
                        | "ul"
                        | "li"
                )
            {
                self.close_table_stray()?;
            }
        }
        if (self.in_cell || self.in_table_caption || self.in_list_item)
            && matches!(
                tag.as_str(),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"
            )
        {
            self.separate_inline_container_block()?;
        }

        match tag.as_str() {
            "caption" if self.table_depth == 1 => self.close_table_caption()?,
            "td" | "th" if self.table_depth == 1 => self.close_cell()?,
            "tr" if self.table_depth == 1 => self.close_table_row()?,
            "table" => {
                if self.table_depth == 1 {
                    self.flush_table()?;
                } else {
                    self.table_depth = self.table_depth.saturating_sub(1);
                }
            }
            "li" if self.table_depth == 0 => {
                if self.in_list_item {
                    self.close_list_item()?;
                } else {
                    self.flush_text_block()?;
                }
            }
            "ol" | "ul" if self.table_depth == 0 => self.flush_list()?,
            "p" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                }
            }
            "dt" | "dd" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if self.table_depth == 0 => {
                if tag == "h1" && self.in_quire_chapter_title {
                    self.in_quire_chapter_title = false;
                    if self.cur_title.is_empty() {
                        let cleaned = collapse_ws(&self.quire_chapter_title_buf);
                        if !cleaned.is_empty() {
                            self.cur_title = cleaned;
                        }
                    }
                } else {
                    self.flush_text_block()?;
                }
            }
            container
                if is_block_container_tag(container)
                    && self.table_depth == 0
                    && !self.in_list_item
                    && self.active_para =>
            {
                self.flush_text_block()?;
            }
            "body" => {
                self.flush_text_block()?;
                self.flush_list()?;
                self.flush_table()?;
            }
            "blockquote" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                self.in_blockquote = false;
                if !self.quote_blocks.is_empty() {
                    self.content_budget.add_blocks(1)?;
                    let quote = Block::BlockQuote(std::mem::take(&mut self.quote_blocks));
                    let origin = BlockAlignOrigin::Quote(std::mem::take(&mut self.quote_origins));
                    self.push_section_block(quote, origin);
                } else {
                    self.quote_origins.clear();
                }
            }
            "rp" if self.ruby.active => self.ruby.in_rp = false,
            "rt" if self.ruby.active => self.ruby.end_rt(self.content_budget)?,
            "ruby" if self.ruby.active => self.close_ruby_element()?,
            "span" if !self.ruby.span_stack.is_empty() => self.close_ruby_span()?,
            "em" | "i" => self.em_depth = self.em_depth.saturating_sub(1),
            "strong" | "b" => self.strong_depth = self.strong_depth.saturating_sub(1),
            "sup" => self.sup_depth = self.sup_depth.saturating_sub(1),
            "sub" => self.sub_depth = self.sub_depth.saturating_sub(1),
            _ => {}
        }

        if tag == "html" {
            self.html_open = false;
        }
        let already_popped = (closes_open_block && self.open_block_stack_tag.is_none())
            || (closes_open_caption && !self.caption_stack_open);
        if !already_popped {
            if is_align_container_tag(&tag) || tag == "html" {
                self.align_stack.truncate_to_last_tag(&tag);
            }
            self.dir_stack.truncate_to_last_tag(&tag);
            if self.has_complex_css() {
                self.ancestors
                    .truncate_to_last_tag(&tag, self.content_budget);
            }
        }

        self.track_figure_end()?;
        if matches!(tag.as_str(), "body" | "html") {
            self.container_tags.clear();
            self.container_tags_overflow = 0;
        } else if let Some(norm) = notes_enclosing_container_tag(&tag) {
            if self.container_tags_overflow > 0 {
                self.container_tags_overflow -= 1;
            } else if let Some(pos) = self.container_tags.iter().rposition(|&t| t == norm) {
                self.container_tags.truncate(pos);
            }
        }
        self.track_notes_container_end(&tag)?;
        self.track_preface_end(&tag)?;
        self.track_pg_boilerplate_end(&tag)
    }

    fn finish(mut self) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
        self.close_notes_container(false)?;
        self.flush_text_block()?;
        self.flush_list()?;
        self.flush_table()?;
        if self.in_blockquote && !self.quote_blocks.is_empty() {
            self.in_blockquote = false;
            self.content_budget.add_blocks(1)?;
            let quote = Block::BlockQuote(std::mem::take(&mut self.quote_blocks));
            let origin = BlockAlignOrigin::Quote(std::mem::take(&mut self.quote_origins));
            self.push_section_block(quote, origin);
        }
        self.append_unreferenced_footnotes()?;
        self.strip_lightbox_back_link();
        let cleaned_html_title = collapse_ws(&self.html_title);
        if !cleaned_html_title.is_empty() {
            self.doc_meta.title = Some(cleaned_html_title);
        }
        let used_html_title_fallback = self.resolve_final_title();

        if !self.cur_blocks.is_empty()
            || (!self.cur_title.is_empty()
                && !self.after_pg_header
                && !self.cur_discarded_notes_container)
        {
            sync_origins(&self.cur_blocks, &mut self.cur_origins);
            let has_quire_chapter_title = self.cur_has_quire_chapter_title;
            let explicit_node_kind = self.cur_explicit_node_kind.take();
            let section = ParsedSection {
                title: std::mem::take(&mut self.cur_title),
                blocks: std::mem::take(&mut self.cur_blocks),
                align_origins: std::mem::take(&mut self.cur_origins),
                is_continuation: self.cur_is_continuation,
                is_lightbox_wrapper: self.is_lightbox_wrapper,
                is_explicit_frontmatter: self.cur_is_explicit_frontmatter,
                is_endnotes_section: self.cur_is_endnotes_section,
                explicit_node_kind,
                has_quire_chapter_title,
                used_html_title_fallback,
                matched_fragment: self.cur_matched_fragment.take(),
                skipped_footnote_ids: std::mem::take(&mut self.cur_skipped_footnote_ids),
            };
            self.push_section(section)?;
        }

        // Drop a heading/scene-break-only shell section (e.g. standalone `<h2>Endnotes</h2>`
        // with all `<li>` endnotes consumed cross-file) ONLY when THAT specific section actually
        // held consumed cross-file notes, so both sibling Part dividers and same-file
        // `<h1>Part One<a epub:type="noteref" href="#n1">*</a></h1>` stay intact (`R2-05`, `R2A-08`).
        self.sections.retain(|sec| {
            let had_consumed_cross_file_note = sec
                .skipped_footnote_ids
                .iter()
                .any(|id| self.cross_file_referenced_footnotes.contains(id));
            !had_consumed_cross_file_note
                || sec
                    .blocks
                    .iter()
                    .any(|b| !matches!(b, Block::Heading { .. } | Block::SceneBreak))
        });

        Ok((self.sections, self.doc_meta))
    }

    fn inspect_head_meta(&mut self, e: &BytesStart<'_>) {
        let mut meta_mode = None;
        inspect_writing_mode_meta(
            e,
            self.input.source_path,
            &mut meta_mode,
            self.import_warnings,
        );
        if meta_mode == Some(SourceWritingMode::VerticalRl) {
            self.doc_meta.has_vertical_style = true;
        }
        if self.doc_meta.authors.len() < 64
            && let Some(name) = attr_value(e, "name")
            && (name.trim().eq_ignore_ascii_case("author")
                || name.trim().eq_ignore_ascii_case("dc.creator"))
            && let Some(content) = attr_value(e, "content")
        {
            let author = collapse_ws(&content);
            if !author.is_empty() && author.len() <= 512 && !self.doc_meta.authors.contains(&author)
            {
                self.doc_meta.authors.push(author);
            }
        }
    }

    fn push_complex_css_budget_warning(&mut self) {
        self.import_warnings.push_structured_summary(
            StructuredWarning::epub_complex_css_budget_reached(
                short_path(self.input.source_path).into_owned(),
            ),
        );
    }

    fn push_head_style(&mut self, txt: &str) {
        push_bounded_utf8(&mut self.head_style_buf, txt, MAX_HEAD_STYLE_BYTES);
    }

    fn close_head_style(&mut self) {
        self.in_head_style = false;
        if !self.head_style_buf.trim().is_empty() {
            if css_declares_vertical_rl(&self.head_style_buf) {
                self.doc_meta.has_vertical_style = true;
            }
            let manifest_css_rules = self.input.manifest_css_rules;
            let rules = self
                .local_css_rules
                .get_or_insert_with(|| CssAlignRules::new_local_overlay(manifest_css_rules));
            let prev_rev = rules.complex_revision;
            parse_css_align_rules(
                &self.head_style_buf,
                rules,
                Some(manifest_css_rules),
                self.origin_alloc,
            );
            if rules.take_rule_cap_reached() && self.content_budget.note_css_rule_cap_reached() {
                self.import_warnings
                    .push_structured_summary(css_rule_limit_warning(self.input.source_path));
            }
            if rules.complex_revision != prev_rev {
                let raw = self.html_class_attr.as_deref().unwrap_or("");
                let style_units = self
                    .ancestors
                    .depth()
                    .saturating_add(1)
                    .saturating_mul(4)
                    .saturating_add(raw.len());
                if self.content_budget.meter_complex_css(style_units) {
                    self.ancestors.clear_local_caches();
                    if self.html_open {
                        let classes = if raw.is_empty() {
                            Vec::new()
                        } else {
                            collect_relevant_ancestor_class_ids(
                                raw,
                                manifest_css_rules,
                                self.local_css_rules.as_ref(),
                            )
                        };
                        self.ancestors
                            .refresh_html_frame(classes, self.content_budget);
                    }
                }
                if self.content_budget.take_complex_css_warning() {
                    self.push_complex_css_budget_warning();
                }
            }
        }
        self.head_style_buf.clear();
    }

    fn push_section(&mut self, section: ParsedSection) -> Result<(), ImportError> {
        if !section.title.is_empty() {
            self.content_budget.add_text_bytes(section.title.len())?;
        }
        if !section.is_continuation {
            self.pending_nodes = self.pending_nodes.saturating_add(1);
            self.content_budget
                .check_pending_nodes(self.pending_nodes)?;
        }
        self.sections.push(section);
        Ok(())
    }

    /// Emits the blocks collected so far as a section that is not the file's last one.
    fn close_section(&mut self, title: String, is_continuation: bool) -> Result<(), ImportError> {
        sync_origins(&self.cur_blocks, &mut self.cur_origins);
        let has_quire_chapter_title = std::mem::take(&mut self.cur_has_quire_chapter_title);
        let explicit_node_kind = self.cur_explicit_node_kind.take();
        let section = ParsedSection {
            title,
            blocks: std::mem::take(&mut self.cur_blocks),
            align_origins: std::mem::take(&mut self.cur_origins),
            is_continuation,
            is_lightbox_wrapper: false,
            is_explicit_frontmatter: std::mem::take(&mut self.cur_is_explicit_frontmatter),
            is_endnotes_section: std::mem::take(&mut self.cur_is_endnotes_section),
            explicit_node_kind,
            has_quire_chapter_title,
            used_html_title_fallback: false,
            matched_fragment: self.cur_matched_fragment.take(),
            skipped_footnote_ids: std::mem::take(&mut self.cur_skipped_footnote_ids),
        };
        self.cur_discarded_notes_container = false;
        self.push_section(section)
    }

    fn open_notes_container(
        &mut self,
        tag: &str,
        e: &BytesStart<'_>,
        outer_depth: Option<usize>,
    ) -> Result<(), ImportError> {
        self.flush_text_block()?;
        self.flush_list()?;
        self.flush_table()?;
        let fragment_split = self.input.fragment_splits.and_then(|splits| {
            let id_val = attr_value(e, "id")?;
            let &new_title = splits.get(id_val.as_str())?;
            Some((id_val, new_title.to_string()))
        });
        self.notes_container = Some(NotesContainerBuffer {
            tags: vec![tag.to_string()],
            overflow: 0,
            outer_depth,
            is_html_footnotes: is_html_footnotes_container(tag, e),
            chunks: vec![NotesContainerChunk {
                blocks: Vec::new(),
                origins: Vec::new(),
                skipped_footnote_ids: Vec::new(),
                fragment_split,
            }],
        });
        Ok(())
    }

    fn track_notes_container_end(&mut self, tag: &str) -> Result<(), ImportError> {
        let mut closed_by_matching_tag = false;
        let should_close = {
            let Some(ref mut nc) = self.notes_container else {
                return Ok(());
            };
            if nc
                .outer_depth
                .is_some_and(|d| self.container_tags_overflow == 0 && self.container_tags.len() < d)
            {
                nc.tags.clear();
                nc.overflow = 0;
                true
            } else {
                if nc.overflow > 0 {
                    if matches!(tag, "body" | "html") || nc.tags.first().is_some_and(|r| r == tag) {
                        nc.overflow = 0;
                    } else {
                        nc.overflow -= 1;
                        return Ok(());
                    }
                }
                if matches!(tag, "body" | "html") {
                    nc.tags.clear();
                } else if let Some(pos) = nc.tags.iter().rposition(|t| t == tag) {
                    nc.tags.truncate(pos);
                    closed_by_matching_tag = nc.tags.is_empty();
                } else {
                    return Ok(());
                }
                nc.tags.is_empty()
            }
        };
        if should_close {
            self.close_notes_container(closed_by_matching_tag)?;
        }
        Ok(())
    }

    fn close_notes_container(&mut self, closed_by_matching_tag: bool) -> Result<(), ImportError> {
        if self.notes_container.is_none() {
            return Ok(());
        }
        self.flush_text_block()?;
        self.flush_list()?;
        self.flush_table()?;
        if self.in_blockquote {
            self.in_blockquote = false;
            if !self.quote_blocks.is_empty() {
                self.content_budget.add_blocks(1)?;
                let quote = Block::BlockQuote(std::mem::take(&mut self.quote_blocks));
                let origin = BlockAlignOrigin::Quote(std::mem::take(&mut self.quote_origins));
                self.push_section_block(quote, origin);
            } else {
                self.quote_origins.clear();
            }
        }
        let Some(nc) = self.notes_container.take() else {
            return Ok(());
        };
        let had_consumed_note = nc.chunks.iter().any(|c| {
            c.skipped_footnote_ids
                .iter()
                .any(|id| self.referenced_footnotes.contains(id))
        });
        let has_unconsumed_note = nc.chunks.iter().any(|c| {
            c.skipped_footnote_ids
                .iter()
                .any(|id| !self.referenced_footnotes.contains(id))
        });
        let only_shell_blocks = nc.chunks.iter().all(|c| {
            c.blocks
                .iter()
                .all(|b| matches!(b, Block::Heading { .. } | Block::SceneBreak))
        });
        if had_consumed_note && !has_unconsumed_note && only_shell_blocks {
            self.cur_discarded_notes_container = true;
            return Ok(());
        }

        // Evaluate per-chunk survival so a partially consumed multi-split endnotes container
        // discards any sub-section whose notes were all consumed (and any empty parent wrapper
        // heading that owns no remaining content), instead of printing heading-only blank pages
        // (`R4-19`).
        let mut drop_chunk = vec![false; nc.chunks.len()];
        for (idx, chunk) in nc.chunks.iter().enumerate() {
            let chunk_had_consumed = chunk
                .skipped_footnote_ids
                .iter()
                .any(|id| self.referenced_footnotes.contains(id));
            let chunk_has_unconsumed = chunk
                .skipped_footnote_ids
                .iter()
                .any(|id| !self.referenced_footnotes.contains(id));
            let chunk_only_shell = chunk
                .blocks
                .iter()
                .all(|b| matches!(b, Block::Heading { .. } | Block::SceneBreak));
            if chunk_had_consumed && !chunk_has_unconsumed && chunk_only_shell {
                drop_chunk[idx] = true;
            }
        }
        if had_consumed_note && let Some(first) = nc.chunks.first() {
            let first_only_shell = first.skipped_footnote_ids.is_empty()
                && first
                    .blocks
                    .iter()
                    .all(|b| matches!(b, Block::Heading { .. } | Block::SceneBreak));
            let has_surviving_split_after = nc
                .chunks
                .iter()
                .enumerate()
                .skip(1)
                .any(|(i, c)| !drop_chunk[i] && c.fragment_split.is_some());
            if first_only_shell && has_surviving_split_after {
                drop_chunk[0] = true;
            }
        }

        for (idx, chunk) in nc.chunks.into_iter().enumerate() {
            if drop_chunk[idx] {
                continue;
            }
            if let Some((frag_id, frag_title)) = chunk.fragment_split {
                if !self.cur_blocks.is_empty() {
                    let title = std::mem::take(&mut self.cur_title);
                    self.close_section(title, self.cur_is_continuation)?;
                }
                self.content_budget.add_text_bytes(frag_title.len())?;
                self.cur_title = frag_title;
                self.cur_matched_fragment = Some(frag_id);
                self.cur_is_continuation = false;
                self.cur_is_endnotes_section = closed_by_matching_tag;
                self.cur_discarded_notes_container = false;
                self.matched_any_fragment = true;
            }
            sync_origins(&self.cur_blocks, &mut self.cur_origins);
            let mut chunk_origins = chunk.origins;
            sync_origins(&chunk.blocks, &mut chunk_origins);
            self.cur_blocks.extend(chunk.blocks);
            self.cur_origins.extend(chunk_origins);
            self.cur_skipped_footnote_ids
                .extend(chunk.skipped_footnote_ids);
        }
        Ok(())
    }

    fn open_preface_container(&mut self, tag: &str) -> Result<(), ImportError> {
        self.flush_text_block()?;
        self.flush_list()?;
        self.flush_table()?;
        if !self.cur_blocks.is_empty() {
            let title = if self.cur_title.is_empty() {
                "Preface".to_string()
            } else {
                std::mem::take(&mut self.cur_title)
            };
            self.cur_is_explicit_frontmatter = true;
            self.close_section(title, false)?;
        }
        self.cur_title = "Preface".to_string();
        self.cur_is_continuation = false;
        self.cur_is_explicit_frontmatter = true;
        self.saw_preface = true;
        self.preface_tags.clear();
        self.preface_tags.push(tag.to_string());
        self.preface_overflow = 0;
        Ok(())
    }

    fn track_preface_end(&mut self, tag: &str) -> Result<(), ImportError> {
        if self.preface_tags.is_empty() {
            return Ok(());
        }
        if self.preface_overflow > 0 {
            if matches!(tag, "body" | "html") || self.preface_tags.first().is_some_and(|r| r == tag)
            {
                self.preface_overflow = 0;
            } else {
                self.preface_overflow -= 1;
                return Ok(());
            }
        }
        if matches!(tag, "body" | "html") {
            self.preface_tags.clear();
        } else if let Some(pos) = self.preface_tags.iter().rposition(|t| t == tag) {
            self.preface_tags.truncate(pos);
        } else {
            return Ok(());
        }
        if self.preface_tags.is_empty() {
            self.flush_text_block()?;
            self.flush_list()?;
            self.flush_table()?;
            if !self.cur_blocks.is_empty() {
                let title = std::mem::take(&mut self.cur_title);
                self.close_section(title, false)?;
            }
            self.cur_title.clear();
            self.cur_is_continuation = false;
            self.cur_is_explicit_frontmatter = false;
        }
        Ok(())
    }

    fn open_pg_boilerplate(
        &mut self,
        tag: &str,
        pg_title: &'static str,
    ) -> Result<(), ImportError> {
        self.flush_text_block()?;
        self.flush_list()?;
        self.flush_table()?;
        if !self.cur_blocks.is_empty() {
            let flushed_title = if self.cur_title.is_empty() && !self.cur_is_continuation {
                let candidate = collapse_ws(&self.html_title);
                if looks_like_internal_filename(&candidate, self.input.source_path) {
                    String::new()
                } else {
                    candidate
                }
            } else {
                std::mem::take(&mut self.cur_title)
            };
            self.close_section(flushed_title, self.cur_is_continuation)?;
        }
        self.cur_title = pg_title.to_string();
        self.cur_is_continuation = false;
        self.pg_boilerplate_is_header = pg_title == "Project Gutenberg Header";
        if !self.pg_boilerplate_is_header {
            self.saw_pg_footer = true;
        }
        self.pg_boilerplate_tags.clear();
        self.pg_boilerplate_tags.push(tag.to_string());
        self.pg_boilerplate_overflow = 0;
        Ok(())
    }

    fn track_pg_boilerplate_end(&mut self, tag: &str) -> Result<(), ImportError> {
        if self.pg_boilerplate_tags.is_empty() {
            return Ok(());
        }
        if self.pg_boilerplate_overflow > 0 {
            if matches!(tag, "body" | "html")
                || self.pg_boilerplate_tags.first().is_some_and(|r| r == tag)
            {
                self.pg_boilerplate_overflow = 0;
            } else {
                self.pg_boilerplate_overflow -= 1;
                return Ok(());
            }
        }
        if matches!(tag, "body" | "html") {
            self.pg_boilerplate_tags.clear();
        } else if let Some(pos) = self.pg_boilerplate_tags.iter().rposition(|t| t == tag) {
            self.pg_boilerplate_tags.truncate(pos);
        } else {
            return Ok(());
        }
        if self.pg_boilerplate_tags.is_empty() {
            self.flush_text_block()?;
            self.flush_list()?;
            self.flush_table()?;
            if !self.cur_blocks.is_empty() {
                let title = std::mem::take(&mut self.cur_title);
                self.close_section(title, false)?;
            }
            if self.pg_boilerplate_is_header {
                self.after_pg_header = true;
            }
            self.cur_title.clear();
            self.cur_is_continuation = false;
        }
        Ok(())
    }

    /// Starts a new section when the element carries an `id` that a TOC entry points at.
    fn split_at_fragment_anchor(
        &mut self,
        tag: &str,
        e: &BytesStart<'_>,
        opened_notes_container_here: bool,
    ) -> Result<(), ImportError> {
        let Some(splits) = self.input.fragment_splits else {
            return Ok(());
        };
        let Some(id_val) = attr_value(e, "id") else {
            return Ok(());
        };
        let Some(&new_title) = splits.get(id_val.as_str()) else {
            return Ok(());
        };
        if self.notes_container.is_some() && opened_notes_container_here {
            return Ok(());
        }
        // The anchor splits the section, not the element it sits in: capture open block/heading
        // and list state BEFORE closing any open notes container or flushing prior blocks so
        // `<h2><a id="notes"/>Notes</h2>` inside `<section epub:type="endnotes">` or after an
        // unclosed `<div epub:type="footnotes">` preserves `Notes` as a `Block::Heading` (`R3A-07`).
        let stack_tag = self.open_block_stack_tag.take();
        let reopen_list = if tag == "li" { self.in_list } else { None };
        let pending_heading = if self.inlines_has_visible {
            None
        } else {
            self.active_heading.map(|lvl| {
                (
                    lvl,
                    self.active_block_align,
                    std::mem::take(&mut self.pending_pre_block_images),
                )
            })
        };
        // A closed table is never torn by a TOC anchor inside it; an unclosed table ends before
        // any non-table TOC anchor outside its cells/caption so the table stays in the chapter it
        // belongs to.
        let should_flush_unclosed_table = self.cur_table_unclosed
            && !self.in_cell
            && !self.in_table_caption
            && !matches!(
                tag,
                "table" | "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "caption"
            );
        if self.notes_container.is_some() {
            // Buffer TOC fragment splits as chunks inside the open notes container so container
            // close evaluates the whole container for all-consumed shell discard (`R3C-01`)
            // without force-closing open blockquotes (`R3C-02`), while preserving non-empty
            // sub-sections and open heading/list state (`R3-02`, `R3A-07`).
            self.flush_text_block()?;
            self.flush_list()?;
            if should_flush_unclosed_table {
                self.flush_table()?;
            }
            if let Some(ref mut nc) = self.notes_container {
                let last = nc.current_chunk_mut();
                if last.blocks.is_empty()
                    && last.skipped_footnote_ids.is_empty()
                    && last.fragment_split.is_none()
                {
                    last.fragment_split = Some((id_val, new_title.to_string()));
                } else {
                    nc.chunks.push(NotesContainerChunk {
                        blocks: Vec::new(),
                        origins: Vec::new(),
                        skipped_footnote_ids: Vec::new(),
                        fragment_split: Some((id_val, new_title.to_string())),
                    });
                }
            }
            self.open_block_stack_tag = stack_tag;
            if let Some(list_state) = reopen_list {
                self.in_list = Some(list_state);
            }
            if let Some((lvl, align, lead_images)) = pending_heading {
                self.active_heading = Some(lvl);
                self.active_block_align = align;
                self.pending_pre_block_images = lead_images;
            }
            return Ok(());
        }
        self.flush_text_block()?;
        self.flush_list()?;
        if should_flush_unclosed_table {
            self.flush_table()?;
        }
        if !self.cur_blocks.is_empty() {
            let is_leading_opener = !self.matched_any_fragment
                && !self.input.has_unfragmented_toc
                && (!self.input.allow_leading_continuation
                    || self.cur_blocks.iter().all(|b| {
                        matches!(
                            b,
                            Block::BlockQuote(_)
                                | Block::Image { .. }
                                | Block::SceneBreak
                                | Block::Heading { .. }
                        )
                    }));
            if !is_leading_opener {
                let title = std::mem::take(&mut self.cur_title);
                self.close_section(title, self.cur_is_continuation)?;
            }
        }
        self.content_budget.add_text_bytes(new_title.len())?;
        self.cur_title = new_title.to_string();
        self.cur_matched_fragment = Some(id_val);
        self.cur_is_continuation = false;
        self.cur_discarded_notes_container = false;
        self.matched_any_fragment = true;
        self.open_block_stack_tag = stack_tag;
        if let Some(list_state) = reopen_list {
            self.in_list = Some(list_state);
        }
        if let Some((lvl, align, lead_images)) = pending_heading {
            self.active_heading = Some(lvl);
            self.active_block_align = align;
            self.pending_pre_block_images = lead_images;
        }
        Ok(())
    }

    /// Follows elements inside a `<table>` outside its cells and caption.
    ///
    /// Closed tables (those with a matching `</table>` found by the prescan) stay intact: stray
    /// block elements flush `table_stray_inlines` at block boundaries so separate stray paragraphs
    /// become distinct paragraphs beside the table. Unclosed tables auto-close on block elements
    /// (and on headings even inside an unclosed cell) so prose after a missing `</table>` is never
    /// swallowed.
    fn track_table_scope(&mut self, tag: &str, is_void: bool) -> Result<(), ImportError> {
        if self.table_depth == 0 {
            return Ok(());
        }
        if self.in_cell {
            if self.cur_table_unclosed && matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                self.flush_table()?;
            }
            return Ok(());
        }
        if self.in_table_caption {
            if self.cur_table_unclosed && matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                self.flush_table()?;
            }
            return Ok(());
        }
        if matches!(
            tag,
            "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" | "caption"
        ) {
            self.table_foreign_depth = 0;
            return Ok(());
        }
        let is_stray_block = is_block_container_tag(tag)
            || matches!(
                tag,
                "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "ol" | "ul" | "hr"
            );
        if !self.cur_table_unclosed {
            if is_stray_block || tag == "li" {
                self.close_table_stray()?;
            }
            return Ok(());
        }
        if matches!(
            tag,
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "ol" | "ul" | "hr"
        ) {
            self.flush_table()?;
        } else if !is_void && is_block_container_tag(tag) {
            self.close_table_stray()?;
            self.table_foreign_depth += 1;
        }
        Ok(())
    }

    fn track_figure_start(
        &mut self,
        tag: &str,
        e: &BytesStart<'_>,
        is_void: bool,
    ) -> Result<(), ImportError> {
        // The figure leaves `self` while its pending text is flushed. A flush error aborts the
        // whole parse, so the figure is never missed afterwards.
        if let Some(mut fig) = self.figure.take() {
            if !is_void {
                fig.depth += 1;
                if fig.caption.is_none() && is_figure_caption(tag, e) {
                    self.flush_text_block()?;
                    fig.caption = Some(FigureCaption {
                        depth: fig.depth,
                        first_block: self.active_blocks_len(),
                        end_block: None,
                    });
                }
            }
            self.figure = Some(fig);
        } else if !is_void
            && !self.in_blockquote
            && self.in_list.is_none()
            && self.table_depth == 0
            && is_figure_container(tag, e)
        {
            self.flush_text_block()?;
            self.figure = Some(FigureState {
                depth: 1,
                section_count: self.sections.len(),
                notes_chunk_count: self.active_notes_chunk_count(),
                first_block: self.active_blocks_len(),
                caption: None,
            });
        }
        Ok(())
    }

    fn track_figure_end(&mut self) -> Result<(), ImportError> {
        let Some(mut fig) = self.figure.take() else {
            return Ok(());
        };
        let closes_caption = fig
            .caption
            .as_ref()
            .is_some_and(|c| c.end_block.is_none() && c.depth == fig.depth);
        if closes_caption || fig.depth == 1 {
            self.flush_text_block()?;
        }
        if closes_caption && let Some(c) = fig.caption.as_mut() {
            c.end_block = Some(self.active_blocks_len());
        }
        fig.depth -= 1;
        if fig.depth == 0 {
            if fig.section_count == self.sections.len()
                && fig.notes_chunk_count == self.active_notes_chunk_count()
            {
                let (blocks, origins) = self.active_blocks_and_origins_mut();
                attach_figure_caption(blocks, origins, &fig);
            }
        } else {
            self.figure = Some(fig);
        }
        Ok(())
    }

    fn pop_open_block_stacks(&mut self) {
        if let Some(bt) = self.open_block_stack_tag.take() {
            self.align_stack.truncate_to_last_tag(bt);
            self.dir_stack.truncate_to_last_tag(bt);
            if self.has_complex_css() {
                self.ancestors.truncate_to_last_tag(bt, self.content_budget);
            }
        }
    }

    /// Pop dangling alignment, direction, and ancestor entries FIRST when lenient HTML implicitly
    /// closes an open `<li>`, `<p>`, or `<h1..h6>` upon entering another block element, so the
    /// new element resolves `dir`, `text-align: end`, and complex selectors cleanly without stale state.
    fn pop_implicitly_closed_block(&mut self, tag: &str) {
        if tag == "li" && self.table_depth == 0 && self.in_list.is_some() && self.in_list_item {
            if self.has_complex_css() {
                self.ancestors
                    .truncate_to_last_tag("li", self.content_budget);
            }
            self.dir_stack.truncate_to_last_tag("li");
            return;
        }
        if self.table_depth != 0
            || self.in_list_item
            || !matches!(
                tag,
                "p" | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "div"
                    | "section"
                    | "article"
                    | "aside"
                    | "header"
                    | "footer"
                    | "main"
                    | "center"
                    | "blockquote"
                    | "table"
                    | "ol"
                    | "ul"
                    | "hr"
                    | "figure"
            )
        {
            return;
        }
        // The stack tag, not the paragraph state, says whether frames are still open: after a
        // fragment anchor split the section inside a `<p>`, the paragraph restarts as an implicit
        // one while its frames stay.
        self.pop_open_block_stacks();
    }

    fn is_rtl_context(&self, elem_dir: Option<TextDirection>) -> bool {
        let inherited_dir = elem_dir.or_else(|| self.dir_stack.current());
        match inherited_dir {
            Some(TextDirection::Rtl) => true,
            Some(TextDirection::Ltr) => false,
            None => {
                self.doc_meta.dir == Some(TextDirection::Rtl)
                    || (self.doc_meta.dir.is_none()
                        && (self
                            .doc_meta
                            .lang
                            .as_deref()
                            .is_some_and(quire_core::model::is_rtl_language)
                            || self.input.book_is_rtl))
            }
        }
    }

    /// Resolves a footnote reference into an inline footnote, or records a link to another file.
    fn open_anchor(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let Some(href) = attr_value(e, "href") else {
            return Ok(());
        };
        let trimmed_href = href.trim();
        let is_external_scheme = ["http://", "https://", "mailto:", "tel:", "data:"]
            .iter()
            .any(|scheme| {
                trimmed_href
                    .get(..scheme.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
            });
        let is_noteref = is_noteref_anchor(e);

        if !is_external_scheme
            && let Some((raw_file_part, frag)) = trimmed_href.split_once('#')
            && !frag.is_empty()
        {
            let target_path = if raw_file_part.is_empty() {
                None
            } else {
                self.content_budget.add_path_work(
                    self.input
                        .file_dir
                        .len()
                        .saturating_add(raw_file_part.len())
                        .max(1),
                )?;
                if raw_file_part.len() <= MAX_IMPORT_PATH_BYTES * 4 {
                    let resolved = resolve_href(self.input.file_dir, raw_file_part);
                    if resolved == self.input.source_path {
                        None
                    } else {
                        Some(resolved)
                    }
                } else {
                    None
                }
            };

            if let Some(target_path) = target_path {
                // Cross-file endnote/footnote resolution (Standard Ebooks pattern, P5-05).
                let is_note_target =
                    is_noteref || target_path.to_ascii_lowercase().contains("note");
                let mut candidate_exists = false;
                let resolved_note = if let Some(cross) = self.cross_file_footnotes.as_deref_mut() {
                    let should_scan = !cross.scanned_paths.contains(&target_path) && is_note_target;
                    if should_scan {
                        cross.scanned_paths.insert(target_path.clone());
                        if let Some(target_xhtml) = self
                            .images
                            .read_archive_xhtml(&target_path, self.import_warnings)?
                        {
                            let target_dir =
                                target_path.rsplit_once('/').map_or("", |(dir, _)| dir);
                            let target_prescan = prescan_xhtml(
                                &target_xhtml,
                                &target_path,
                                target_dir,
                                self.content_budget,
                            )?;
                            cross.store_scanned_file(
                                target_path.clone(),
                                target_xhtml,
                                target_prescan,
                            );
                        }
                    }
                    // Require explicit `noteref` (or a dedicated note-file href) so plain
                    // cross-references to already-parsed chapters never swallow link text (`W5-07`).
                    if is_note_target
                        && let Some(fn_def) = cross
                            .defs_by_file
                            .get(&target_path)
                            .and_then(|m| m.get(frag))
                        && (is_noteref || !fn_def.inlines.is_empty())
                    {
                        if is_noteref {
                            let inserted = cross
                                .consumed
                                .entry(target_path.clone())
                                .or_default()
                                .insert(frag.to_string());
                            // If the target file was already parsed into the book, charge the full
                            // cloned inline budget instead of treating this as an in-place move (`W5-07`).
                            let is_first_ref =
                                inserted && !cross.parsed_paths.contains(&target_path);
                            Some((
                                is_first_ref,
                                fn_def.inline_count,
                                fn_def.word_count,
                                fn_def.text_bytes,
                                fn_def.inlines.clone(),
                                fn_def.stripped_leading_backlink,
                                fn_def.has_leading_backlink_anchor,
                            ))
                        } else {
                            // Plain (non-noteref) cross-file link: defer decision until `</a>` so
                            // multi-word prose link text is never swallowed (`R2-06`).
                            candidate_exists = true;
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some((
                    is_first_ref,
                    inline_count,
                    word_count,
                    text_bytes,
                    inlines,
                    stripped_leading_backlink,
                    has_leading_backlink_anchor,
                )) = resolved_note
                {
                    return self.emit_resolved_noteref(
                        is_first_ref,
                        inline_count,
                        word_count,
                        text_bytes,
                        inlines,
                        stripped_leading_backlink,
                        has_leading_backlink_anchor,
                    );
                }

                if candidate_exists {
                    self.start_pending_plain_noteref(Some(target_path), frag.to_string());
                    return Ok(());
                }

                if is_noteref {
                    let src_s = short_path(self.input.source_path).into_owned();
                    let href_s = short_path(trimmed_href).into_owned();
                    self.import_warnings.push_structured_with(|| {
                        StructuredWarning::general(format!(
                            "{src_s}: unresolved cross-file note reference '{href_s}' was kept as plain text"
                        ))
                    });
                }
            } else if let Some(fn_def) = self.footnote_defs.get(frag)
                && (is_noteref || !fn_def.inlines.is_empty())
            {
                if is_noteref {
                    let is_first_ref = self.referenced_footnotes.insert(frag.to_string());
                    let inline_count = fn_def.inline_count;
                    let word_count = fn_def.word_count;
                    let text_bytes = fn_def.text_bytes;
                    let inlines = fn_def.inlines.clone();
                    let stripped_leading_backlink = fn_def.stripped_leading_backlink;
                    let has_leading_backlink_anchor = fn_def.has_leading_backlink_anchor;
                    return self.emit_resolved_noteref(
                        is_first_ref,
                        inline_count,
                        word_count,
                        text_bytes,
                        inlines,
                        stripped_leading_backlink,
                        has_leading_backlink_anchor,
                    );
                }
                // Plain (non-noteref) same-file link to a footnote/aside: defer decision until
                // `</a>` so multi-word prose anchor text stays intact (`R2-06`).
                self.start_pending_plain_noteref(None, frag.to_string());
                return Ok(());
            }
        }

        let is_non_archive_href = trimmed_href.starts_with('#') || is_external_scheme;
        if !is_non_archive_href && let ImageSource::Zip { zip_index, .. } = &self.images.source {
            self.content_budget
                .add_path_work(self.input.file_dir.len().saturating_add(href.len()).max(1))?;
            if trimmed_href.len() <= MAX_IMPORT_PATH_BYTES * 4 {
                let resolved = resolve_href(self.input.file_dir, trimmed_href);
                if let Some(actual_entry) = zip_index.resolve(&resolved) {
                    self.active_link_href = Some(actual_entry.to_string());
                    self.link_depth = 1;
                }
            }
        }
        Ok(())
    }

    fn start_pending_plain_noteref(&mut self, target_path: Option<String>, frag: String) {
        self.flush_pending_plain_noteref_as_prose();
        if !self.in_cell
            && !self.in_table_caption
            && !self.in_list_item
            && !self.active_para
            && self.active_heading.is_none()
        {
            self.begin_para();
        }
        self.pending_plain_noteref = Some(PendingPlainNoteref {
            depth: 1,
            in_sup: self.sup_depth > 0,
            target_path,
            frag,
            inlines: Vec::new(),
        });
    }

    fn flush_pending_plain_noteref_as_prose(&mut self) {
        let Some(pending) = self.pending_plain_noteref.take() else {
            return;
        };
        self.append_inlines_to_target(pending.inlines);
    }

    fn append_inlines_to_target(&mut self, inlines: Vec<Inline>) {
        if inlines.is_empty() {
            return;
        }
        let has_vis = has_visible_inlines(&inlines);
        let target = self.inline_target();
        for inl in inlines {
            if let Inline::Text(s) = inl {
                if let Some(Inline::Text(prev)) = target.last_mut() {
                    prev.push_str(&s);
                } else {
                    target.push(Inline::Text(s));
                }
            } else {
                target.push(inl);
            }
        }
        if has_vis {
            self.mark_inline_target_visible();
        }
    }

    fn close_pending_plain_noteref(
        &mut self,
        pending: PendingPlainNoteref,
    ) -> Result<(), ImportError> {
        let mut plain = String::new();
        for inl in &pending.inlines {
            inl.plain_text(&mut plain);
        }
        if !looks_like_plain_footnote_marker(&plain, pending.in_sup) {
            self.append_inlines_to_target(pending.inlines);
            return Ok(());
        }
        let resolved = if let Some(target_path) = pending.target_path {
            self.cross_file_footnotes.as_deref_mut().and_then(|cross| {
                let fn_def = cross
                    .defs_by_file
                    .get(&target_path)
                    .and_then(|m| m.get(&pending.frag))?;
                if fn_def.inlines.is_empty() {
                    return None;
                }
                let inserted = cross
                    .consumed
                    .entry(target_path.clone())
                    .or_default()
                    .insert(pending.frag.clone());
                let is_first_ref = inserted && !cross.parsed_paths.contains(&target_path);
                Some((
                    is_first_ref,
                    fn_def.inline_count,
                    fn_def.word_count,
                    fn_def.text_bytes,
                    fn_def.inlines.clone(),
                    fn_def.stripped_leading_backlink,
                    fn_def.has_leading_backlink_anchor,
                ))
            })
        } else if let Some(fn_def) = self.footnote_defs.get(&pending.frag)
            && !fn_def.inlines.is_empty()
        {
            let is_first_ref = self.referenced_footnotes.insert(pending.frag.clone());
            Some((
                is_first_ref,
                fn_def.inline_count,
                fn_def.word_count,
                fn_def.text_bytes,
                fn_def.inlines.clone(),
                fn_def.stripped_leading_backlink,
                fn_def.has_leading_backlink_anchor,
            ))
        } else {
            None
        };

        let Some((
            is_first_ref,
            inline_count,
            word_count,
            text_bytes,
            mut inlines,
            stripped_leading_backlink,
            has_leading_backlink_anchor,
        )) = resolved
        else {
            self.append_inlines_to_target(pending.inlines);
            return Ok(());
        };

        if is_first_ref {
            self.content_budget.add_inlines(1)?;
        } else {
            self.content_budget.add_inlines(1 + inline_count)?;
            self.content_budget.add_words(word_count)?;
            self.content_budget.add_text_bytes(text_bytes)?;
        }
        if !stripped_leading_backlink && plain.len() <= MAX_NOTEREF_LABEL_BYTES {
            strip_leading_note_marker(&mut inlines, &plain, has_leading_backlink_anchor);
        }
        if !self.in_cell
            && !self.in_table_caption
            && !self.in_list_item
            && !self.active_para
            && self.active_heading.is_none()
        {
            self.begin_para();
        }
        self.inline_target().push(Inline::Footnote(inlines));
        self.mark_inline_target_visible();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_resolved_noteref(
        &mut self,
        is_first_ref: bool,
        inline_count: usize,
        word_count: usize,
        text_bytes: usize,
        inlines: Vec<Inline>,
        stripped_leading_backlink: bool,
        has_leading_backlink_anchor: bool,
    ) -> Result<(), ImportError> {
        if is_first_ref {
            self.content_budget.add_inlines(1)?;
        } else {
            self.content_budget.add_inlines(1 + inline_count)?;
            self.content_budget.add_words(word_count)?;
            self.content_budget.add_text_bytes(text_bytes)?;
        }
        let note = Inline::Footnote(inlines);
        if !self.in_cell
            && !self.in_table_caption
            && !self.in_list_item
            && !self.active_para
            && self.active_heading.is_none()
        {
            self.begin_para();
        }
        self.inline_target().push(note);
        self.mark_inline_target_visible();
        self.noteref_depth = 1;
        self.noteref_label.clear();
        self.cur_noteref_stripped_leading_backlink = stripped_leading_backlink;
        self.cur_noteref_has_leading_backlink_anchor = has_leading_backlink_anchor;
        self.link_depth = self.link_depth.saturating_sub(1);
        // `</a>` returns early via `noteref_depth`, so pop this anchor from ancestor/dir stacks now.
        if self.has_complex_css() {
            self.ancestors
                .truncate_to_last_tag("a", self.content_budget);
        }
        self.dir_stack.truncate_to_last_tag("a");
        if self.content_budget.take_complex_css_warning() {
            self.push_complex_css_budget_warning();
        }
        Ok(())
    }

    /// Removes from the note just emitted a leading marker that repeats the reference label.
    ///
    /// Nothing else reaches the inline run while the reference is open, so the note is still
    /// its last item.
    fn close_noteref(&mut self) {
        let label = std::mem::take(&mut self.noteref_label);
        let stripped_leading_backlink =
            std::mem::take(&mut self.cur_noteref_stripped_leading_backlink);
        let has_leading_backlink_anchor =
            std::mem::take(&mut self.cur_noteref_has_leading_backlink_anchor);
        if !stripped_leading_backlink
            && label.len() <= MAX_NOTEREF_LABEL_BYTES
            && let Some(Inline::Footnote(note)) = self.inline_target().last_mut()
        {
            strip_leading_note_marker(note, &label, has_leading_backlink_anchor);
        }
    }

    fn begin_para(&mut self) {
        self.active_para = true;
        self.active_para_literal = false;
        self.active_block_align = self.align_stack.current();
    }

    fn begin_para_for_ruby(&mut self) {
        if !self.in_cell
            && !self.in_table_caption
            && !self.in_list_item
            && self.table_depth == 0
            && !self.active_para
            && self.active_heading.is_none()
        {
            self.begin_para();
        }
    }

    /// The inline run that takes new content: the open table cell, table caption, list item, or text block.
    fn inline_target(&mut self) -> &mut Vec<Inline> {
        if let Some(ref mut pending) = self.pending_plain_noteref {
            &mut pending.inlines
        } else if self.in_cell {
            &mut self.cell_inlines
        } else if self.in_table_caption {
            &mut self.table_caption_inlines
        } else if self.in_list_item {
            &mut self.list_item_inlines
        } else {
            &mut self.inlines
        }
    }

    fn mark_inline_target_visible(&mut self) {
        if self.in_cell {
            self.table_has_visible = true;
            self.cell_has_visible = true;
            if !self.cell_had_leading_image {
                self.table_accepts_leading_images = false;
            }
        } else if self.in_table_caption {
            // Caption text does not break leading-image grouping for the table body.
        } else if self.in_list_item {
            self.list_has_visible = true;
            self.list_item_has_visible = true;
            if !self.list_item_had_leading_image {
                self.list_accepts_leading_images = false;
            }
        } else if self.table_depth == 0 {
            self.inlines_has_visible = true;
        }
    }

    fn push_body_text(&mut self, txt: &str) -> Result<(), ImportError> {
        if self.ruby.active {
            return self.ruby.push_text(txt, self.content_budget);
        }
        let visible = has_visible_text(txt);
        if self.table_depth > 0 && !self.in_cell && !self.in_table_caption {
            if !self.cur_table_unclosed || self.table_foreign_depth == 0 {
                // Text directly in the table, a row group, or a row (or inside stray markup in a
                // closed table) sits between cells. It neither joins a cell nor ends the table.
                if !visible && self.table_stray_inlines.is_empty() {
                    return Ok(());
                }
                return push_styled_text(
                    &mut self.table_stray_inlines,
                    txt,
                    self.em_depth,
                    self.strong_depth,
                    self.sup_depth,
                    self.sub_depth,
                    self.content_budget,
                );
            }
            if !visible {
                return Ok(());
            }
            // Visible prose in a block container that follows the rows of an unclosed `<table>`
            // ends the table instead of dropping the rest of the file until EOF.
            self.flush_table()?;
        }
        if let Some(ref mut pending) = self.pending_plain_noteref {
            return push_styled_text(
                &mut pending.inlines,
                txt,
                self.em_depth,
                self.strong_depth,
                self.sup_depth,
                self.sub_depth,
                self.content_budget,
            );
        }
        let target = if self.in_cell {
            if visible {
                self.table_has_visible = true;
                self.cell_has_visible = true;
                if !self.cell_had_leading_image {
                    self.table_accepts_leading_images = false;
                }
            }
            &mut self.cell_inlines
        } else if self.in_table_caption {
            &mut self.table_caption_inlines
        } else if self.in_list_item {
            if visible {
                self.list_has_visible = true;
                self.list_item_has_visible = true;
                if !self.list_item_had_leading_image {
                    self.list_accepts_leading_images = false;
                }
            }
            &mut self.list_item_inlines
        } else if self.table_depth == 0 {
            if !self.active_para && self.active_heading.is_none() && visible {
                self.begin_para();
            }
            if !self.active_para && self.active_heading.is_none() {
                return Ok(());
            }
            if visible {
                self.inlines_has_visible = true;
            }
            &mut self.inlines
        } else {
            return Ok(());
        };
        push_styled_text(
            target,
            txt,
            self.em_depth,
            self.strong_depth,
            self.sup_depth,
            self.sub_depth,
            self.content_budget,
        )
    }

    fn separate_inline_container_block(&mut self) -> Result<(), ImportError> {
        self.flush_pending_plain_noteref_as_prose();
        let target = if self.in_cell {
            &mut self.cell_inlines
        } else if self.in_table_caption {
            &mut self.table_caption_inlines
        } else if self.in_list_item {
            &mut self.list_item_inlines
        } else {
            return Ok(());
        };
        if !target.is_empty() && !ends_with_space_or_break(target) {
            push_styled_text(target, " ", 0, 0, 0, 0, self.content_budget)?;
        }
        Ok(())
    }

    fn push_line_break(&mut self) -> Result<(), ImportError> {
        if self.in_cell {
            self.content_budget.add_inlines(1)?;
            self.cell_inlines.push(Inline::LineBreak);
        } else if self.in_table_caption {
            self.content_budget.add_inlines(1)?;
            self.table_caption_inlines.push(Inline::LineBreak);
        } else if self.table_depth > 0 {
            if !self.table_stray_inlines.is_empty()
                && !ends_with_space_or_break(&self.table_stray_inlines)
            {
                push_styled_text(
                    &mut self.table_stray_inlines,
                    " ",
                    0,
                    0,
                    0,
                    0,
                    self.content_budget,
                )?;
            }
        } else if self.in_list_item {
            self.content_budget.add_inlines(1)?;
            self.list_item_inlines.push(Inline::LineBreak);
        } else if self.active_para || self.active_heading.is_some() {
            self.content_budget.add_inlines(1)?;
            self.inlines.push(Inline::LineBreak);
        }
        Ok(())
    }

    fn push_scene_break(&mut self) -> Result<(), ImportError> {
        if self.in_list_item {
            return self.push_line_break();
        }
        if self.in_list.is_some() {
            self.content_budget.add_blocks(1)?;
            if !self.list_has_visible {
                self.leading_list_blocks.push(Block::SceneBreak);
            } else {
                self.trailing_list_blocks.push(Block::SceneBreak);
            }
            return Ok(());
        }
        self.flush_text_block()?;
        self.content_budget.add_blocks(1)?;
        self.push_block(Block::SceneBreak, None);
        Ok(())
    }

    fn push_image(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        if attr_value(e, "class")
            .as_deref()
            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
        {
            self.is_lightbox_wrapper = true;
        }
        let mut emitted = Vec::with_capacity(1);
        self.images.push_image(
            e,
            self.active_link_href.as_deref(),
            self.content_budget,
            self.import_warnings,
            &mut emitted,
        )?;
        // Missing or unresolvable images must never split or disturb surrounding text.
        if emitted.is_empty() {
            return Ok(());
        }
        if self.table_depth > 0 {
            if self.table_accepts_leading_images && !self.cell_has_visible {
                self.cell_had_leading_image = true;
                self.leading_table_blocks
                    .extend(emitted.into_iter().map(|b| (b, None)));
            } else {
                self.table_accepts_leading_images = false;
                self.trailing_table_blocks
                    .extend(emitted.into_iter().map(|b| (b, None)));
            }
            return Ok(());
        }
        if self.in_list.is_some() {
            if self.list_accepts_leading_images && !self.list_item_has_visible {
                self.list_item_had_leading_image = true;
                self.leading_list_blocks.extend(emitted);
            } else {
                self.list_accepts_leading_images = false;
                self.trailing_list_blocks.extend(emitted);
            }
            return Ok(());
        }
        // An image never splits the heading or paragraph it sits in, and the blocks keep source
        // order. One met after visible text goes out after its block. One met in a heading
        // before any text goes out ahead of the heading: it waits for the heading to end so
        // that it moves with the heading when a fragment anchor splits the section. In a
        // paragraph with no text yet (`<p><img/>Fig. 1</p>`) it goes out at once.
        if self.inlines_has_visible && (self.active_heading.is_some() || self.active_para) {
            self.pending_post_block_images.extend(emitted);
            return Ok(());
        }
        if self.active_heading.is_some() {
            self.pending_pre_block_images.extend(emitted);
            return Ok(());
        }
        for blk in emitted {
            self.push_block(blk, None);
        }
        Ok(())
    }

    fn close_table_caption(&mut self) -> Result<(), ImportError> {
        self.flush_pending_plain_noteref_as_prose();
        if self.caption_stack_open {
            self.caption_stack_open = false;
            self.align_stack.truncate_to_last_tag("caption");
            self.dir_stack.truncate_to_last_tag("caption");
            if self.has_complex_css() {
                self.ancestors
                    .truncate_to_last_tag("caption", self.content_budget);
            }
        }
        if self.in_table_caption {
            self.in_table_caption = false;
            let align_src = self.table_caption_align.take();
            let cleaned = normalize_inlines(std::mem::take(&mut self.table_caption_inlines));
            if has_visible_inlines(&cleaned) {
                self.content_budget.add_blocks(1)?;
                let blk = Block::aligned_paragraph(cleaned, align_src.as_ref().map(|s| s.align));
                let origin = align_src.and_then(|s| s.css_class);
                if !self.table_has_visible {
                    self.leading_table_blocks.push((blk, origin));
                } else {
                    self.trailing_table_blocks.push((blk, origin));
                }
            }
        }
        Ok(())
    }

    /// Emits text found between rows or cells as a paragraph beside the table: above it while
    /// no cell has shown text, below it afterwards.
    fn close_table_stray(&mut self) -> Result<(), ImportError> {
        if self.table_stray_inlines.is_empty() {
            return Ok(());
        }
        let cleaned = normalize_inlines(std::mem::take(&mut self.table_stray_inlines));
        if has_visible_inlines(&cleaned) {
            self.content_budget.add_blocks(1)?;
            let blk = Block::paragraph(cleaned);
            if self.table_has_visible {
                self.trailing_table_blocks.push((blk, None));
            } else {
                self.leading_table_blocks.push((blk, None));
            }
        }
        Ok(())
    }

    /// Ends the open cell. Every table boundary comes through here (a cell, row, row group,
    /// caption, or the table itself), so text found between cells is settled here too.
    fn close_cell(&mut self) -> Result<(), ImportError> {
        self.flush_pending_plain_noteref_as_prose();
        self.close_table_stray()?;
        if self.in_cell {
            self.in_cell = false;
            self.cell_has_visible = false;
            self.cell_had_leading_image = false;
            self.content_budget.add_inlines(1)?;
            self.cur_row
                .push(normalize_inlines(std::mem::take(&mut self.cell_inlines)));
        }
        Ok(())
    }

    fn close_table_row(&mut self) -> Result<(), ImportError> {
        self.close_cell()?;
        let has_text = self.cur_row.iter().any(|c| !c.is_empty());
        if has_text {
            self.content_budget.add_blocks(1)?;
            if self.cur_row_is_header && self.table_headers.is_empty() && self.table_rows.is_empty()
            {
                self.table_headers = std::mem::take(&mut self.cur_row);
            } else {
                self.table_rows.push(std::mem::take(&mut self.cur_row));
            }
        } else {
            self.cur_row.clear();
        }
        self.cur_row_is_header = false;
        Ok(())
    }

    fn flush_table(&mut self) -> Result<(), ImportError> {
        if self.table_depth == 0 {
            return Ok(());
        }
        self.close_table_caption()?;
        self.close_table_row()?;
        self.table_depth = 0;
        self.cur_table_unclosed = false;
        self.table_foreign_depth = 0;
        self.table_has_visible = false;
        self.table_accepts_leading_images = true;
        self.cell_has_visible = false;
        self.cell_had_leading_image = false;
        for (pending, origin) in std::mem::take(&mut self.leading_table_blocks) {
            self.push_block(pending, origin);
        }
        if !self.table_headers.is_empty() || !self.table_rows.is_empty() {
            self.content_budget.add_blocks(1)?;
            let tbl = Block::Table {
                headers: std::mem::take(&mut self.table_headers),
                rows: std::mem::take(&mut self.table_rows),
            };
            self.push_block(tbl, None);
        }
        for (pending, origin) in std::mem::take(&mut self.trailing_table_blocks) {
            self.push_block(pending, origin);
        }
        Ok(())
    }

    fn close_ruby_element(&mut self) -> Result<(), ImportError> {
        let before = self.inline_target().len();
        let target = if self.in_cell {
            &mut self.cell_inlines
        } else if self.in_table_caption {
            &mut self.table_caption_inlines
        } else if self.in_list_item {
            &mut self.list_item_inlines
        } else {
            &mut self.inlines
        };
        self.ruby.finish_into(
            target,
            self.em_depth,
            self.strong_depth,
            self.sup_depth,
            self.sub_depth,
            self.content_budget,
        )?;
        if self.inline_target().len() > before {
            self.mark_inline_target_visible();
        }
        Ok(())
    }

    fn close_ruby_span(&mut self) -> Result<(), ImportError> {
        let before = self.inline_target().len();
        let target = if self.in_cell {
            &mut self.cell_inlines
        } else if self.in_table_caption {
            &mut self.table_caption_inlines
        } else if self.in_list_item {
            &mut self.list_item_inlines
        } else {
            &mut self.inlines
        };
        self.ruby.leave_span(
            target,
            self.em_depth,
            self.strong_depth,
            self.sup_depth,
            self.sub_depth,
            self.content_budget,
        )?;
        if self.inline_target().len() > before {
            self.mark_inline_target_visible();
        }
        Ok(())
    }

    /// Appends a finished block to the open blockquote, or to the current section.
    fn push_block(&mut self, block: Block, css_class: Option<OriginId>) {
        if self.in_blockquote {
            self.quote_blocks.push(block);
            self.quote_origins.push(css_class);
        } else {
            let origin = css_class.map_or(BlockAlignOrigin::None, BlockAlignOrigin::CssClass);
            self.push_section_block(block, origin);
        }
    }

    fn active_notes_chunk_count(&self) -> usize {
        self.notes_container
            .as_ref()
            .map_or(0, |nc| nc.chunks.len())
    }

    fn active_blocks_len(&self) -> usize {
        if let Some(ref nc) = self.notes_container {
            nc.current_chunk().blocks.len()
        } else {
            self.cur_blocks.len()
        }
    }

    fn active_blocks_and_origins_mut(&mut self) -> (&mut Vec<Block>, &mut Vec<BlockAlignOrigin>) {
        if let Some(ref mut nc) = self.notes_container {
            let chunk = nc.current_chunk_mut();
            (&mut chunk.blocks, &mut chunk.origins)
        } else {
            (&mut self.cur_blocks, &mut self.cur_origins)
        }
    }

    fn push_section_block(&mut self, block: Block, origin: BlockAlignOrigin) {
        let (blocks, origins) = self.active_blocks_and_origins_mut();
        sync_origins(blocks, origins);
        blocks.push(block);
        origins.push(origin);
    }

    fn flush_text_block(&mut self) -> Result<(), ImportError> {
        self.flush_pending_plain_noteref_as_prose();
        self.inlines_has_visible = false;
        self.pop_open_block_stacks();
        let align_src = self.active_block_align.take();
        let align = align_src.as_ref().map(|s| s.align);
        let css_cls = align_src.and_then(|s| s.css_class);
        if let Some(level) = self.active_heading.take() {
            let cleaned = normalize_inlines(std::mem::take(&mut self.inlines));
            let visible_heading = has_visible_inlines(&cleaned);
            for img in std::mem::take(&mut self.pending_pre_block_images) {
                if !visible_heading || self.in_blockquote {
                    self.push_block(img, None);
                } else {
                    self.push_section_block(img, BlockAlignOrigin::HeadingLeadImage);
                }
            }
            if visible_heading {
                self.content_budget.add_blocks(1)?;
                let blk = Block::Heading {
                    level,
                    content: cleaned,
                    align,
                };
                self.push_block(blk, css_cls);
            }
        } else if self.active_para {
            self.active_para = false;
            let is_literal = std::mem::take(&mut self.active_para_literal);
            let cleaned = normalize_inlines(std::mem::take(&mut self.inlines));
            if has_visible_inlines(&cleaned) {
                self.content_budget.add_blocks(1)?;
                let mut plain = String::new();
                for i in &cleaned {
                    i.plain_text(&mut plain);
                }
                let (blk, origin_cls) = if !is_literal && is_text_scene_break(&plain) {
                    (Block::SceneBreak, None)
                } else {
                    (Block::aligned_paragraph(cleaned, align), css_cls)
                };
                self.push_block(blk, origin_cls);
            }
        } else {
            self.active_para_literal = false;
            self.inlines.clear();
        }
        for img in std::mem::take(&mut self.pending_post_block_images) {
            self.push_block(img, None);
        }
        Ok(())
    }

    /// Ends the open `<li>`, whether its end tag, the next `<li>`, or the end of the list
    /// closes it.
    fn close_list_item(&mut self) -> Result<(), ImportError> {
        self.flush_pending_plain_noteref_as_prose();
        self.list_item_has_visible = false;
        self.list_item_had_leading_image = false;
        if self.in_list_item {
            self.in_list_item = false;
            let is_literal = std::mem::take(&mut self.active_list_item_literal);
            let mut cleaned = normalize_inlines(std::mem::take(&mut self.list_item_inlines));
            if !is_literal {
                strip_leading_list_bullet(&mut cleaned);
            }
            if !cleaned.is_empty() {
                self.content_budget.add_blocks(1)?;
                self.list_items.push(cleaned);
                if let Some(ref mut list_state) = self.in_list
                    && list_state.ordered
                {
                    list_state.next_ordinal = list_state.next_ordinal.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    fn flush_list(&mut self) -> Result<(), ImportError> {
        self.close_list_item()?;
        self.list_has_visible = false;
        self.list_accepts_leading_images = true;
        if let Some(list_state) = self.in_list.take() {
            for pending in std::mem::take(&mut self.leading_list_blocks) {
                self.push_block(pending, None);
            }
            let items = std::mem::take(&mut self.list_items);
            if !items.is_empty() {
                self.content_budget.add_blocks(1)?;
                let blk = if list_state.ordered {
                    Block::ordered_list(items, list_state.start, list_state.list_style)
                } else {
                    Block::list(false, items)
                };
                self.push_block(blk, None);
            }
            for pending in std::mem::take(&mut self.trailing_list_blocks) {
                self.push_block(pending, None);
            }
        }
        Ok(())
    }

    /// Fallback recovery only for definitions that were skipped from body flow in anticipation of
    /// a same-file reference that failed to emit (preserving original document order, never
    /// sorting by ID string). Unreferenced notes and sidebars are never skipped (`R3-05`).
    fn append_unreferenced_footnotes(&mut self) -> Result<(), ImportError> {
        let skipped = std::mem::take(&mut self.actually_skipped_footnote_ids);
        let mut seen = HashSet::new();
        for id in skipped {
            if !self.referenced_footnotes.contains(&id)
                && seen.insert(id.clone())
                && let Some(def) = self.footnote_defs.remove(&id)
            {
                self.content_budget.add_blocks(1)?;
                self.push_section_block(Block::paragraph(def.inlines), BlockAlignOrigin::None);
            }
        }
        Ok(())
    }

    /// Strip trivial "back" navigation link from Gutenberg click-to-zoom lightbox image wrappers
    /// and never let them inherit a bogus `<title>` such as "THE FULL PROJECT GUTENBERG LICENSE".
    fn strip_lightbox_back_link(&mut self) {
        if self.cur_has_quire_chapter_title {
            return;
        }
        let is_back = |b: &Block| {
            matches!(b, Block::Paragraph { .. })
                && b.plain_text().trim().eq_ignore_ascii_case("back")
        };
        let is_image_plus_back = self.is_lightbox_wrapper
            || (self.cur_blocks.len() == 2
                && ((matches!(self.cur_blocks[0], Block::Image { .. })
                    && is_back(&self.cur_blocks[1]))
                    || (is_back(&self.cur_blocks[0])
                        && matches!(self.cur_blocks[1], Block::Image { .. }))));
        if is_image_plus_back {
            self.is_lightbox_wrapper = true;
            self.cur_blocks.retain(|b| !is_back(b));
            self.cur_origins.clear();
            sync_origins(&self.cur_blocks, &mut self.cur_origins);
        }
    }

    /// Settles the title of the file's last section. Returns whether it fell back to the HTML
    /// `<title>`.
    fn resolve_final_title(&mut self) -> bool {
        let cleaned_html_title = collapse_ws(&self.html_title);
        let trimmed_html_title = cleaned_html_title
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'))
            .to_string();
        if trimmed_html_title.eq_ignore_ascii_case("cover")
            || trimmed_html_title.eq_ignore_ascii_case("cover page")
        {
            self.is_cover_page = true;
        }

        let mut used_html_title_fallback = false;
        if self.is_cover_page && self.cur_title.is_empty() {
            self.cur_title = "Cover".to_string();
        } else if self.is_lightbox_wrapper {
            let stem = self
                .cur_blocks
                .iter()
                .find_map(|b| match b {
                    Block::Image { alt, asset_id, .. } => {
                        let a = collapse_ws(alt);
                        if !a.is_empty() {
                            Some(a)
                        } else {
                            Some(file_stem(&asset_id.0))
                        }
                    }
                    _ => None,
                })
                .unwrap_or_else(|| file_stem(self.input.source_path));
            self.cur_title = format!("Image Wrapper: {stem}");
        } else if self.after_pg_header && self.cur_title.is_empty() && !self.cur_blocks.is_empty() {
            // Content following `#pg-header` is only a "Half Title" when it is a short front-matter
            // / title-page block; if a real chapter heading or substantial prose follows, use its heading.
            let leading_heading = match self.cur_blocks.first() {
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
            let word_count: usize = self.cur_blocks.iter().map(Block::word_count).sum();
            if let Some(h) = leading_heading
                && (self.cur_blocks.len() >= 4
                    || word_count >= 60
                    || looks_like_section_heading(&h))
            {
                self.cur_title = h;
            } else {
                self.cur_title = "Half Title".to_string();
            }
        } else if self.cur_title.is_empty() && !self.cur_is_continuation {
            let is_image_only_plate = !self.cur_blocks.is_empty()
                && self
                    .cur_blocks
                    .iter()
                    .all(|b| matches!(b, Block::Image { .. }));
            if is_image_only_plate {
                if let Some(Block::Image { alt, asset_id, .. }) = self.cur_blocks.first() {
                    let alt_clean = collapse_ws(alt);
                    self.cur_title = if !alt_clean.is_empty() {
                        alt_clean
                    } else {
                        file_stem(&asset_id.0)
                    };
                }
            } else if !cleaned_html_title.is_empty()
                && !looks_like_internal_filename(&cleaned_html_title, self.input.source_path)
                && !(self.saw_pg_footer && self.cur_blocks.is_empty())
                && !(self.after_pg_header && self.cur_blocks.is_empty())
            {
                self.cur_title = cleaned_html_title;
                used_html_title_fallback = true;
            }
        }
        // If no TOC fragment anchor ever matched in this file, treat it as a normal standalone section
        // rather than silently appending it as a continuation of the previous chapter.
        if self.cur_is_continuation && !self.matched_any_fragment {
            self.cur_is_continuation = false;
            if self.cur_title.is_empty() && !self.input.default_title.is_empty() {
                self.cur_title = self.input.default_title.to_string();
            }
        }
        used_html_title_fallback
    }
}

#[derive(Debug, Clone, Copy)]
struct ActiveListState {
    ordered: bool,
    start: Option<u32>,
    list_style: Option<OrderedListStyle>,
    next_ordinal: u32,
}

fn parse_inline_list_style_type(e: &BytesStart<'_>) -> Option<OrderedListStyle> {
    let style_raw = attr_value(e, "style")?;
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

/// Returns `true` when an HTML `<title>` looks like an internal EPUB spine filename (such as
/// `"ch001.xhtml"` emitted by Pandoc for untitled chapters) rather than a human chapter title
/// (`R4-07`).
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

fn parse_explicit_section_epub_type(e: &BytesStart<'_>) -> Option<NodeKind> {
    let raw = epub_type_value(e)?;
    for tok in raw.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "frontmatter" => return Some(NodeKind::FrontMatter),
            "backmatter" => return Some(NodeKind::BackMatter),
            "book" => return Some(NodeKind::Book),
            "volume" => return Some(NodeKind::Volume),
            "part" => return Some(NodeKind::Part),
            "chapter" => return Some(NodeKind::Chapter),
            _ => {}
        }
    }
    None
}

fn heading_tag_name(level: u8) -> &'static str {
    match level {
        1 => "h1",
        2 => "h2",
        3 => "h3",
        4 => "h4",
        5 => "h5",
        _ => "h6",
    }
}

/// Resolves an element's direction override with standard CSS precedence: inline
/// `style="direction: ..."` overrides HTML presentational `dir="..."`.
fn element_dir(e: &BytesStart<'_>) -> Option<TextDirection> {
    if let Some(style) = attr_value(e, "style")
        && let Some(dir) = parse_inline_style_direction(&style)
    {
        return Some(dir);
    }
    attr_value(e, "dir").and_then(|d| {
        let dl = d.trim().to_ascii_lowercase();
        if dl == "rtl" {
            Some(TextDirection::Rtl)
        } else if dl == "ltr" {
            Some(TextDirection::Ltr)
        } else {
            None
        }
    })
}

fn push_bounded_utf8(buf: &mut String, txt: &str, max_bytes: usize) -> usize {
    let remaining = max_bytes.saturating_sub(buf.len());
    if remaining == 0 {
        return 0;
    }
    if txt.len() <= remaining {
        buf.push_str(txt);
        txt.len()
    } else {
        let mut end = remaining;
        while end > 0 && !txt.is_char_boundary(end) {
            end -= 1;
        }
        buf.push_str(&txt[..end]);
        end
    }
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

fn has_visible_inlines(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => has_visible_text(s),
        Inline::Ruby { base, annotation } => has_visible_text(base) || has_visible_text(annotation),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            has_visible_inlines(children)
        }
        Inline::LineBreak => false,
    })
}

fn has_visible_text(s: &str) -> bool {
    quire_core::model::has_visible_text(s)
}

fn capture_doc_meta(e: &BytesStart<'_>, meta: &mut XhtmlDocMeta) {
    if let Some(dir) = element_dir(e) {
        meta.dir = Some(dir);
    }
    if let Some(lang) = attr_value(e, "xml:lang").or_else(|| attr_value(e, "lang")) {
        let trimmed = lang.trim();
        if !trimmed.is_empty() {
            meta.lang = Some(trimmed.to_string());
        }
    }
    if let Some(style) = attr_value(e, "style")
        && css_declares_vertical_rl(&style)
    {
        meta.has_vertical_style = true;
    }
}

fn notes_enclosing_container_tag(tag: &str) -> Option<&'static str> {
    match tag {
        "section" => Some("section"),
        "article" => Some("article"),
        "main" => Some("main"),
        "div" => Some("div"),
        "aside" => Some("aside"),
        _ => None,
    }
}

fn is_endnotes_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "section" | "div" | "aside") {
        return false;
    }
    let has_token = |raw: &str| {
        raw.split_whitespace().any(|t| {
            let low = t.to_ascii_lowercase();
            matches!(
                low.as_str(),
                "endnotes" | "footnotes" | "doc-endnotes" | "doc-footnotes"
            )
        })
    };
    attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .as_deref()
        .is_some_and(has_token)
        || attr_value(e, "role").as_deref().is_some_and(has_token)
        || has_class_token(e, |t| matches!(t, "footnotes" | "endnotes"))
}
