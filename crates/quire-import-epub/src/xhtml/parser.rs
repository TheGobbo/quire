use std::collections::{HashMap, HashSet};
use std::io::Read;

use quick_xml::Reader;
use quick_xml::events::{BytesEnd, BytesStart, Event};

use quire_core::importer::ImportError;
use quire_core::importer::postprocess::{
    collapse_ws, is_text_scene_break, looks_like_section_heading, normalize_inlines,
    path_has_cover_token, strip_leading_list_bullet,
};
use quire_core::model::{Block, Inline, SourceWritingMode, TextDirection};

use crate::budget::{
    ImportContentBudget, ImportWarningLog, MAX_EPUB_PATH_BYTES, format_xml_error, short_path,
};
use crate::opf::{
    CssAlignRules, OriginAllocator, OriginId, attr_value, css_declares_vertical_rl,
    inspect_writing_mode_meta, local_name, parse_css_align_rules,
};
use crate::zip_io::{file_stem, percent_decode, resolve_path};

use super::align::{
    AlignSource, AlignStack, AncestorStack, ComplexCssRuleCache, DirStack,
    collect_relevant_ancestor_class_ids, is_align_container_tag, resolve_element_align,
    sync_origins,
};
use super::figures::{
    FigureCaption, FigureState, ImageImporter, attach_figure_caption, is_figure_caption,
    is_figure_container,
};
use super::footnotes::{
    FootnoteDef, is_footnote_container, is_noteref_anchor, strip_leading_note_marker,
};
use super::ruby::{RubySpanRole, RubyState, classify_ruby_span};
use super::tags::{
    is_hidden_element, is_html_void_tag, is_skipped_tag, pg_boilerplate_section_title,
};
use super::{BlockAlignOrigin, ParsedSection, XhtmlDocMeta, push_entity_ref, push_styled_text};

const MAX_HEAD_STYLE_BYTES: usize = 256 * 1024;
/// Maximum HTML `<title>` text retained per document so malformed multi-megabyte titles stay bounded.
const MAX_HTML_TITLE_BYTES: usize = 16 * 1024;
/// A note reference longer than this is not a marker, so its text is not collected further.
const MAX_NOTEREF_LABEL_BYTES: usize = 64;

/// Per-file inputs that stay fixed for the whole parse.
pub(super) struct SectionInput<'a> {
    pub(super) source_path: &'a str,
    pub(super) file_dir: &'a str,
    pub(super) default_title: &'a str,
    pub(super) fragment_splits: Option<&'a HashMap<&'a str, &'a str>>,
    pub(super) allow_leading_continuation: bool,
    pub(super) manifest_css_rules: &'a CssAlignRules,
    pub(super) book_is_rtl: bool,
}

/// Streaming state machine that turns one XHTML document into `ParsedSection`s.
pub(super) struct SectionParser<'a, R> {
    input: SectionInput<'a>,
    images: ImageImporter<'a, R>,
    origin_alloc: &'a mut OriginAllocator,
    shared_css_cache: &'a mut ComplexCssRuleCache,
    content_budget: &'a mut ImportContentBudget,
    import_warnings: &'a mut ImportWarningLog,
    footnote_defs: HashMap<String, FootnoteDef>,
    referenced_footnotes: HashSet<String>,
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
    html_title: String,
    is_cover_page: bool,
    is_lightbox_wrapper: bool,

    in_head: bool,
    in_title: bool,
    in_head_style: bool,
    head_style_buf: String,
    skip_depth: usize,
    footnote_aside_depth: usize,
    noteref_depth: usize,
    noteref_label: String,
    pg_boilerplate_depth: usize,
    pg_boilerplate_is_header: bool,
    after_pg_header: bool,
    saw_pg_footer: bool,
    active_link_href: Option<String>,
    link_depth: usize,
    in_blockquote: bool,
    quote_blocks: Vec<Block>,
    quote_origins: Vec<Option<OriginId>>,
    figure: Option<FigureState>,
    align_stack: AlignStack,
    ancestors: AncestorStack,
    dir_stack: DirStack,

    in_list: Option<bool>,
    list_items: Vec<Vec<Inline>>,
    in_list_item: bool,
    list_item_inlines: Vec<Inline>,
    list_has_visible: bool,
    leading_list_blocks: Vec<Block>,
    trailing_list_blocks: Vec<Block>,

    table_depth: usize,
    table_headers: Vec<Vec<Inline>>,
    table_rows: Vec<Vec<Vec<Inline>>>,
    cur_row: Vec<Vec<Inline>>,
    cur_row_is_header: bool,
    in_cell: bool,
    cell_inlines: Vec<Inline>,
    table_has_visible: bool,
    leading_table_blocks: Vec<Block>,
    trailing_table_blocks: Vec<Block>,

    active_heading: Option<u8>,
    active_para: bool,
    explicit_para: bool,
    active_block_align: Option<AlignSource>,
    inlines: Vec<Inline>,
    inlines_has_visible: bool,
    pending_post_block_images: Vec<Block>,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    ruby: RubyState,
}

impl<'a, R: Read + std::io::Seek> SectionParser<'a, R> {
    pub(super) fn new(
        input: SectionInput<'a>,
        images: ImageImporter<'a, R>,
        footnote_defs: HashMap<String, FootnoteDef>,
        origin_alloc: &'a mut OriginAllocator,
        shared_css_cache: &'a mut ComplexCssRuleCache,
        content_budget: &'a mut ImportContentBudget,
        import_warnings: &'a mut ImportWarningLog,
    ) -> Self {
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
            footnote_defs,
            referenced_footnotes: HashSet::new(),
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
            html_title: String::new(),
            is_cover_page,
            is_lightbox_wrapper,

            in_head: false,
            in_title: false,
            in_head_style: false,
            head_style_buf: String::new(),
            skip_depth: 0,
            footnote_aside_depth: 0,
            noteref_depth: 0,
            noteref_label: String::new(),
            pg_boilerplate_depth: 0,
            pg_boilerplate_is_header: false,
            after_pg_header: false,
            saw_pg_footer: false,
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
            list_item_inlines: Vec::new(),
            list_has_visible: false,
            leading_list_blocks: Vec::new(),
            trailing_list_blocks: Vec::new(),

            table_depth: 0,
            table_headers: Vec::new(),
            table_rows: Vec::new(),
            cur_row: Vec::new(),
            cur_row_is_header: false,
            in_cell: false,
            cell_inlines: Vec::new(),
            table_has_visible: false,
            leading_table_blocks: Vec::new(),
            trailing_table_blocks: Vec::new(),

            active_heading: None,
            active_para: false,
            explicit_para: false,
            active_block_align: None,
            inlines: Vec::new(),
            inlines_has_visible: false,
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
                Ok(Event::Start(e)) => self.on_start(&e)?,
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

    fn on_start(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
        let is_void = is_html_void_tag(&tag);
        if tag == "html" {
            capture_doc_meta(e, &mut self.doc_meta);
            if !is_void {
                self.html_open = true;
                self.html_class_attr = attr_value(e, "class");
            }
        }
        if tag == "head" {
            self.in_head = true;
            return Ok(());
        }
        if tag == "title" && self.in_head {
            self.in_title = true;
            return Ok(());
        }
        if tag == "style" && self.in_head {
            self.in_head_style = true;
            self.head_style_buf.clear();
            return Ok(());
        }
        if self.in_head {
            if tag == "meta" {
                self.inspect_head_meta(e);
            }
            return Ok(());
        }
        if self.skip_depth > 0 {
            if !is_void {
                self.skip_depth += 1;
            }
            return Ok(());
        }
        if is_skipped_tag(&tag) || is_hidden_element(e) {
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

        if tag == "body" {
            capture_doc_meta(e, &mut self.doc_meta);
            let cls = attr_value(e, "class")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let et = attr_value(e, "type")
                .or_else(|| attr_value(e, "epub:type"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if cls.contains("cover") || et.contains("cover") {
                self.is_cover_page = true;
            }
        }

        // Skip footnote definition containers from body flow (they are emitted inline at their noteref).
        if is_footnote_container(&tag, e)
            && let Some(id) = attr_value(e, "id")
            && self.footnote_defs.contains_key(&id)
        {
            self.footnote_aside_depth = 1;
            return Ok(());
        }

        // Isolate Project Gutenberg `#pg-header` and `#pg-footer` boilerplate containers
        // into dedicated sections so adjacent real text (Half Title / final chapter) stays intact.
        if self.pg_boilerplate_depth > 0 {
            if !is_void {
                self.pg_boilerplate_depth += 1;
            }
        } else if let Some(pg_title) = pg_boilerplate_section_title(&tag, e) {
            self.open_pg_boilerplate(pg_title)?;
        }

        self.split_at_fragment_anchor(e)?;

        if self.link_depth > 0 && !is_void {
            self.link_depth += 1;
        }

        self.track_figure_start(&tag, e, is_void)?;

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
            && matches!(
                tag.as_str(),
                "div" | "section" | "article" | "aside" | "header" | "footer" | "main" | "center"
            )
        {
            self.flush_text_block()?;
        }

        match tag.as_str() {
            "a" => self.open_anchor(e)?,
            "table" => {
                if self.table_depth == 0 {
                    self.flush_text_block()?;
                    self.flush_list()?;
                    self.table_headers.clear();
                    self.table_rows.clear();
                    self.cur_row.clear();
                    self.cur_row_is_header = false;
                    self.in_cell = false;
                    self.cell_inlines.clear();
                    self.table_has_visible = false;
                    self.leading_table_blocks.clear();
                    self.trailing_table_blocks.clear();
                }
                self.table_depth += 1;
            }
            "tr" if self.table_depth == 1 => {
                self.cur_row.clear();
                self.cur_row_is_header = false;
            }
            "th" if self.table_depth == 1 => {
                self.cur_row_is_header = true;
                self.in_cell = true;
                self.cell_inlines.clear();
            }
            "td" if self.table_depth == 1 => {
                self.in_cell = true;
                self.cell_inlines.clear();
            }
            "ol" | "ul" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                self.in_list = Some(tag == "ol");
                self.list_has_visible = false;
            }
            "li" if self.table_depth == 0 => {
                if self.in_list.is_some() {
                    if self.in_list_item {
                        let cleaned =
                            normalize_inlines(std::mem::take(&mut self.list_item_inlines));
                        if !cleaned.is_empty() {
                            self.content_budget.add_blocks(1)?;
                            self.list_items.push(cleaned);
                        }
                    }
                    self.in_list_item = true;
                    self.list_item_inlines.clear();
                } else {
                    self.flush_text_block()?;
                    // Stray `<li>` outside a list opens an implicit paragraph, not an explicit `<p>`.
                    self.begin_para(false);
                }
            }
            "p" if self.table_depth == 0 => {
                if !self.in_list_item {
                    self.flush_text_block()?;
                    let eff_align = if let Some(entry) = align_entry {
                        self.align_stack.push(tag.clone(), entry)
                    } else {
                        self.align_stack.current()
                    };
                    self.begin_para(true);
                    self.active_block_align = eff_align;
                    return Ok(());
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                let eff_align = if let Some(entry) = align_entry {
                    self.align_stack.push(tag.clone(), entry)
                } else {
                    self.align_stack.current()
                };
                let lvl = tag.as_bytes()[1].saturating_sub(b'0').clamp(1, 6);
                self.active_heading = Some(lvl);
                self.active_block_align = eff_align;
                return Ok(());
            }
            "blockquote" if self.table_depth == 0 => {
                self.flush_text_block()?;
                self.flush_list()?;
                self.in_blockquote = true;
            }
            "em" | "i" => self.em_depth += 1,
            "strong" | "b" => self.strong_depth += 1,
            "sup" => self.sup_depth += 1,
            "sub" => self.sub_depth += 1,
            "ruby" => {
                self.begin_para_for_ruby();
                self.ruby.start();
            }
            "rb" if self.ruby.active => self.ruby.start_rb(self.content_budget)?,
            "rt" if self.ruby.active => self.ruby.start_rt(),
            "rp" if self.ruby.active => self.ruby.in_rp = true,
            "span" => {
                if !self.ruby.active {
                    if classify_ruby_span(e, false) == Some(RubySpanRole::Container) {
                        self.begin_para_for_ruby();
                        self.ruby.start_span();
                    }
                } else {
                    let role = classify_ruby_span(e, true).unwrap_or(RubySpanRole::Other);
                    self.ruby.enter_span(role, self.content_budget)?;
                }
            }
            "hr" if self.table_depth == 0 => self.push_scene_break()?,
            "br" => self.push_line_break()?,
            "img" | "image" => self.push_image(e)?,
            _ => {}
        }

        if let Some(entry) = align_entry {
            self.align_stack.push(tag, entry);
        }
        Ok(())
    }

    fn on_empty(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
        if self.in_head {
            if tag == "meta" {
                self.inspect_head_meta(e);
            }
            return Ok(());
        }
        if self.skip_depth > 0 || self.footnote_aside_depth > 0 || self.noteref_depth > 0 {
            return Ok(());
        }
        if is_skipped_tag(&tag) || is_hidden_element(e) {
            return Ok(());
        }
        self.split_at_fragment_anchor(e)?;

        match tag.as_str() {
            "br" => self.push_line_break()?,
            "hr" if self.table_depth == 0 => self.push_scene_break()?,
            "img" | "image" => self.push_image(e)?,
            _ => {}
        }
        Ok(())
    }

    /// Handles character data. Text events, CDATA sections, and decoded entity references share
    /// this path.
    fn on_text(&mut self, txt: &str) -> Result<(), ImportError> {
        if self.in_head_style {
            self.push_head_style(txt);
        } else if self.in_title {
            let added = push_bounded_utf8(&mut self.html_title, txt, MAX_HTML_TITLE_BYTES);
            if added > 0 {
                self.content_budget.add_text_bytes(added)?;
            }
        } else if !self.in_head && self.skip_depth == 0 && self.footnote_aside_depth == 0 {
            if self.noteref_depth == 0 {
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
                // `<a noteref>` ran `track_figure_start` and incremented `pg_boilerplate_depth`
                // before `open_anchor` set `noteref_depth`, so close them on its matching `</a>`.
                self.track_figure_end()?;
                self.track_pg_boilerplate_end()?;
            }
            return Ok(());
        }
        if self.link_depth > 0 {
            self.link_depth -= 1;
            if self.link_depth == 0 {
                self.active_link_href = None;
            }
        }

        match tag.as_str() {
            "td" | "th" if self.table_depth == 1 => self.close_cell()?,
            "tr" if self.table_depth == 1 => {
                self.close_cell()?;
                let has_text = self.cur_row.iter().any(|c| !c.is_empty());
                if has_text {
                    self.content_budget.add_blocks(1)?;
                    if self.cur_row_is_header
                        && self.table_headers.is_empty()
                        && self.table_rows.is_empty()
                    {
                        self.table_headers = std::mem::take(&mut self.cur_row);
                    } else {
                        self.table_rows.push(std::mem::take(&mut self.cur_row));
                    }
                } else {
                    self.cur_row.clear();
                }
            }
            "table" => {
                if self.table_depth == 1 {
                    for pending in std::mem::take(&mut self.leading_table_blocks) {
                        self.push_block(pending, None);
                    }
                    if !self.table_headers.is_empty() || !self.table_rows.is_empty() {
                        self.content_budget.add_blocks(1)?;
                        let tbl = Block::Table {
                            headers: std::mem::take(&mut self.table_headers),
                            rows: std::mem::take(&mut self.table_rows),
                        };
                        self.push_block(tbl, None);
                    }
                    for pending in std::mem::take(&mut self.trailing_table_blocks) {
                        self.push_block(pending, None);
                    }
                }
                self.table_depth = self.table_depth.saturating_sub(1);
            }
            "li" if self.table_depth == 0 => {
                if self.in_list_item {
                    self.in_list_item = false;
                    let mut cleaned =
                        normalize_inlines(std::mem::take(&mut self.list_item_inlines));
                    strip_leading_list_bullet(&mut cleaned);
                    if !cleaned.is_empty() {
                        self.content_budget.add_blocks(1)?;
                        self.list_items.push(cleaned);
                    }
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
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if self.table_depth == 0 => {
                self.flush_text_block()?;
            }
            "div" | "section" | "article" | "aside" | "header" | "footer" | "main" | "center"
                if self.table_depth == 0
                    && !self.in_list_item
                    && self.active_para
                    && !self.explicit_para =>
            {
                self.flush_text_block()?;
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
        if is_align_container_tag(&tag) {
            self.align_stack.truncate_to_last_tag(&tag);
        }
        self.dir_stack.truncate_to_last_tag(&tag);
        if self.has_complex_css() {
            self.ancestors
                .truncate_to_last_tag(&tag, self.content_budget);
        }

        self.track_figure_end()?;
        self.track_pg_boilerplate_end()
    }

    fn finish(mut self) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
        self.flush_text_block()?;
        self.flush_list()?;
        for pending in std::mem::take(&mut self.leading_table_blocks) {
            self.push_block(pending, None);
        }
        for pending in std::mem::take(&mut self.trailing_table_blocks) {
            self.push_block(pending, None);
        }
        if self.in_blockquote && !self.quote_blocks.is_empty() {
            self.in_blockquote = false;
            self.content_budget.add_blocks(1)?;
            let quote = Block::BlockQuote(std::mem::take(&mut self.quote_blocks));
            let origin = BlockAlignOrigin::Quote(std::mem::take(&mut self.quote_origins));
            self.push_section_block(quote, origin);
        }
        self.append_unreferenced_footnotes()?;
        self.strip_lightbox_back_link();
        let used_html_title_fallback = self.resolve_final_title();

        if !self.cur_blocks.is_empty() || (!self.cur_title.is_empty() && !self.after_pg_header) {
            sync_origins(&self.cur_blocks, &mut self.cur_origins);
            let section = ParsedSection {
                title: std::mem::take(&mut self.cur_title),
                blocks: std::mem::take(&mut self.cur_blocks),
                align_origins: std::mem::take(&mut self.cur_origins),
                is_continuation: self.cur_is_continuation,
                is_lightbox_wrapper: self.is_lightbox_wrapper,
                used_html_title_fallback,
            };
            self.push_section(section)?;
        }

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
    }

    fn push_complex_css_budget_warning(&mut self) {
        self.import_warnings.push_summary(format!(
            "{}: complex CSS alignment selector matching reached safety budget; remaining elements use simple class rules",
            short_path(self.input.source_path)
        ));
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
        let section = ParsedSection {
            title,
            blocks: std::mem::take(&mut self.cur_blocks),
            align_origins: std::mem::take(&mut self.cur_origins),
            is_continuation,
            is_lightbox_wrapper: false,
            used_html_title_fallback: false,
        };
        self.push_section(section)
    }

    fn open_pg_boilerplate(&mut self, pg_title: &'static str) -> Result<(), ImportError> {
        self.flush_text_block()?;
        self.flush_list()?;
        if !self.cur_blocks.is_empty() {
            let flushed_title = if self.cur_title.is_empty() && !self.cur_is_continuation {
                collapse_ws(&self.html_title)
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
        self.pg_boilerplate_depth = 1;
        Ok(())
    }

    fn track_pg_boilerplate_end(&mut self) -> Result<(), ImportError> {
        if self.pg_boilerplate_depth == 0 {
            return Ok(());
        }
        self.pg_boilerplate_depth -= 1;
        if self.pg_boilerplate_depth == 0 {
            self.flush_text_block()?;
            self.flush_list()?;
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
    fn split_at_fragment_anchor(&mut self, e: &BytesStart<'_>) -> Result<(), ImportError> {
        let Some(splits) = self.input.fragment_splits else {
            return Ok(());
        };
        let Some(id_val) = attr_value(e, "id") else {
            return Ok(());
        };
        let Some(&new_title) = splits.get(id_val.as_str()) else {
            return Ok(());
        };
        self.flush_text_block()?;
        self.flush_list()?;
        if !self.cur_blocks.is_empty() {
            let is_leading_opener = !self.matched_any_fragment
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
        self.cur_is_continuation = false;
        self.matched_any_fragment = true;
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
                        first_block: self.cur_blocks.len(),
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
                first_block: self.cur_blocks.len(),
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
            c.end_block = Some(self.cur_blocks.len());
        }
        fig.depth -= 1;
        if fig.depth == 0 {
            if fig.section_count == self.sections.len() {
                attach_figure_caption(&mut self.cur_blocks, &mut self.cur_origins, &fig);
            }
        } else {
            self.figure = Some(fig);
        }
        Ok(())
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
            )
        {
            return;
        }
        if self.explicit_para {
            self.align_stack.remove_last_tag("p");
            self.dir_stack.remove_last_tag("p");
            if self.has_complex_css() {
                self.ancestors.remove_last_tag("p", self.content_budget);
            }
        }
        if let Some(lvl) = self.active_heading {
            let htag = format!("h{lvl}");
            self.align_stack.remove_last_tag(&htag);
            self.dir_stack.remove_last_tag(&htag);
            if self.has_complex_css() {
                self.ancestors.remove_last_tag(&htag, self.content_budget);
            }
        }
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
        if let Some((_, frag)) = href.split_once('#')
            && !frag.is_empty()
            && let Some(fn_def) = self.footnote_defs.get(frag)
            && (is_noteref_anchor(e) || !fn_def.inlines.is_empty())
        {
            let is_first_ref = self.referenced_footnotes.insert(frag.to_string());
            if is_first_ref {
                self.content_budget.add_inlines(1)?;
            } else {
                self.content_budget.add_inlines(1 + fn_def.inline_count)?;
                self.content_budget.add_words(fn_def.word_count)?;
                self.content_budget.add_text_bytes(fn_def.text_bytes)?;
            }
            let note = Inline::Footnote(fn_def.inlines.clone());
            if !self.in_cell
                && !self.in_list_item
                && !self.active_para
                && self.active_heading.is_none()
            {
                self.begin_para(false);
            }
            self.inline_target().push(note);
            self.mark_inline_target_visible();
            self.noteref_depth = 1;
            self.noteref_label.clear();
            self.link_depth = self.link_depth.saturating_sub(1);
            // `</a>` returns early via `noteref_depth`, so pop this anchor from ancestor/dir stacks now.
            if self.has_complex_css() {
                self.ancestors.remove_last_tag("a", self.content_budget);
            }
            self.dir_stack.remove_last_tag("a");
            if self.content_budget.take_complex_css_warning() {
                self.push_complex_css_budget_warning();
            }
            return Ok(());
        }
        let trimmed_href = href.trim();
        let is_non_archive_href = trimmed_href.starts_with('#')
            || ["http://", "https://", "mailto:", "tel:", "data:"]
                .iter()
                .any(|scheme| {
                    trimmed_href
                        .get(..scheme.len())
                        .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
                });
        if !is_non_archive_href {
            self.content_budget
                .add_path_work(self.input.file_dir.len().saturating_add(href.len()).max(1))?;
            if href.len() <= MAX_EPUB_PATH_BYTES * 4 {
                let resolved = resolve_path(self.input.file_dir, &percent_decode(&href));
                if self.images.zip_index.has_exact(&resolved) {
                    self.active_link_href = Some(resolved);
                    self.link_depth = 1;
                }
            }
        }
        Ok(())
    }

    /// Removes from the note just emitted a leading marker that repeats the reference label.
    ///
    /// Nothing else reaches the inline run while the reference is open, so the note is still
    /// its last item.
    fn close_noteref(&mut self) {
        let label = std::mem::take(&mut self.noteref_label);
        if label.len() <= MAX_NOTEREF_LABEL_BYTES
            && let Some(Inline::Footnote(note)) = self.inline_target().last_mut()
        {
            strip_leading_note_marker(note, &label);
        }
    }

    fn begin_para(&mut self, explicit: bool) {
        self.active_para = true;
        self.explicit_para = explicit;
        self.active_block_align = self.align_stack.current();
    }

    fn begin_para_for_ruby(&mut self) {
        if !self.in_cell
            && !self.in_list_item
            && self.table_depth == 0
            && !self.active_para
            && self.active_heading.is_none()
        {
            self.begin_para(false);
        }
    }

    /// The inline run that takes new content: the open table cell, list item, or text block.
    fn inline_target(&mut self) -> &mut Vec<Inline> {
        if self.in_cell {
            &mut self.cell_inlines
        } else if self.in_list_item {
            &mut self.list_item_inlines
        } else {
            &mut self.inlines
        }
    }

    fn mark_inline_target_visible(&mut self) {
        if self.in_cell {
            self.table_has_visible = true;
        } else if self.in_list_item {
            self.list_has_visible = true;
        } else if self.table_depth == 0 {
            self.inlines_has_visible = true;
        }
    }

    fn push_body_text(&mut self, txt: &str) -> Result<(), ImportError> {
        if self.ruby.active {
            return self.ruby.push_text(txt, self.content_budget);
        }
        let visible = has_visible_text(txt);
        let target = if self.in_cell {
            if visible {
                self.table_has_visible = true;
            }
            &mut self.cell_inlines
        } else if self.in_list_item {
            if visible {
                self.list_has_visible = true;
            }
            &mut self.list_item_inlines
        } else if self.table_depth == 0 {
            if !self.active_para && self.active_heading.is_none() && !txt.trim().is_empty() {
                self.begin_para(false);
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

    fn push_line_break(&mut self) -> Result<(), ImportError> {
        if self.in_cell {
            self.content_budget.add_inlines(1)?;
            self.cell_inlines.push(Inline::LineBreak);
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
            if !self.table_has_visible || !self.leading_table_blocks.is_empty() {
                self.leading_table_blocks.extend(emitted);
            } else {
                self.trailing_table_blocks.extend(emitted);
            }
            return Ok(());
        }
        if self.in_list.is_some() {
            if !self.list_has_visible || !self.leading_list_blocks.is_empty() {
                self.leading_list_blocks.extend(emitted);
            } else {
                self.trailing_list_blocks.extend(emitted);
            }
            return Ok(());
        }
        // Inside any open heading or paragraph (including bare text in `<div>`) with visible text
        // already accumulated, defer the image until the block flushes so headings stay single
        // blocks and mid-sentence inline glyphs/math never shatter a paragraph into fragments.
        if (self.active_heading.is_some() || self.active_para) && self.inlines_has_visible {
            self.pending_post_block_images.extend(emitted);
            return Ok(());
        }
        for blk in emitted {
            self.push_block(blk, None);
        }
        Ok(())
    }

    fn close_cell(&mut self) -> Result<(), ImportError> {
        if self.in_cell {
            self.in_cell = false;
            self.content_budget.add_inlines(1)?;
            self.cur_row
                .push(normalize_inlines(std::mem::take(&mut self.cell_inlines)));
        }
        Ok(())
    }

    fn close_ruby_element(&mut self) -> Result<(), ImportError> {
        let before = self.inline_target().len();
        let target = if self.in_cell {
            &mut self.cell_inlines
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

    fn push_section_block(&mut self, block: Block, origin: BlockAlignOrigin) {
        sync_origins(&self.cur_blocks, &mut self.cur_origins);
        self.cur_blocks.push(block);
        self.cur_origins.push(origin);
    }

    fn flush_text_block(&mut self) -> Result<(), ImportError> {
        self.inlines_has_visible = false;
        let align_src = self.active_block_align.take();
        let align = align_src.as_ref().map(|s| s.align);
        let css_cls = align_src.and_then(|s| s.css_class);
        if let Some(level) = self.active_heading.take() {
            self.explicit_para = false;
            let cleaned = normalize_inlines(std::mem::take(&mut self.inlines));
            if !cleaned.is_empty() {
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
            self.explicit_para = false;
            let cleaned = normalize_inlines(std::mem::take(&mut self.inlines));
            if !cleaned.is_empty() {
                self.content_budget.add_blocks(1)?;
                let mut plain = String::new();
                for i in &cleaned {
                    i.plain_text(&mut plain);
                }
                let (blk, origin_cls) = if is_text_scene_break(&plain) {
                    (Block::SceneBreak, None)
                } else {
                    (Block::aligned_paragraph(cleaned, align), css_cls)
                };
                self.push_block(blk, origin_cls);
            }
        } else {
            self.explicit_para = false;
            self.inlines.clear();
        }
        for img in std::mem::take(&mut self.pending_post_block_images) {
            self.push_block(img, None);
        }
        Ok(())
    }

    fn flush_list(&mut self) -> Result<(), ImportError> {
        self.list_has_visible = false;
        if self.in_list_item {
            self.in_list_item = false;
            let cleaned = normalize_inlines(std::mem::take(&mut self.list_item_inlines));
            if !cleaned.is_empty() {
                self.content_budget.add_blocks(1)?;
                self.list_items.push(cleaned);
            }
        }
        if let Some(ordered) = self.in_list.take() {
            for pending in std::mem::take(&mut self.leading_list_blocks) {
                self.push_block(pending, None);
            }
            let items = std::mem::take(&mut self.list_items);
            if !items.is_empty() {
                self.content_budget.add_blocks(1)?;
                self.push_block(Block::List { ordered, items }, None);
            }
            for pending in std::mem::take(&mut self.trailing_list_blocks) {
                self.push_block(pending, None);
            }
        }
        Ok(())
    }

    /// Preserve any unreferenced footnote definitions at chapter end so zero content is silently dropped.
    fn append_unreferenced_footnotes(&mut self) -> Result<(), ImportError> {
        if self.footnote_defs.len() > self.referenced_footnotes.len() {
            let mut unref: Vec<(String, Vec<Inline>)> = std::mem::take(&mut self.footnote_defs)
                .into_iter()
                .filter(|(id, _)| !self.referenced_footnotes.contains(id))
                .map(|(id, def)| (id, def.inlines))
                .collect();
            unref.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (_, note_inlines) in unref {
                self.content_budget.add_blocks(1)?;
                self.push_section_block(Block::paragraph(note_inlines), BlockAlignOrigin::None);
            }
        }
        Ok(())
    }

    /// Strip trivial "back" navigation link from Gutenberg click-to-zoom lightbox image wrappers
    /// and never let them inherit a bogus `<title>` such as "THE FULL PROJECT GUTENBERG LICENSE".
    fn strip_lightbox_back_link(&mut self) {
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

fn element_dir(e: &BytesStart<'_>) -> Option<TextDirection> {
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

fn has_visible_text(s: &str) -> bool {
    s.chars().any(|c| {
        !c.is_whitespace() && !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
    })
}

fn capture_doc_meta(e: &BytesStart<'_>, meta: &mut XhtmlDocMeta) {
    if let Some(dir) = attr_value(e, "dir") {
        match dir.trim().to_ascii_lowercase().as_str() {
            "rtl" => meta.dir = Some(TextDirection::Rtl),
            "ltr" => meta.dir = Some(TextDirection::Ltr),
            _ => {}
        }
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
