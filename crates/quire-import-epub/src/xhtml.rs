use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use base64::Engine as _;
use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::importer::ImportError;
use quire_core::importer::postprocess::{
    collapse_inline_ws, collapse_ws, is_text_scene_break, looks_like_section_heading,
    normalize_inlines, strip_leading_list_bullet,
};
use quire_core::model::{
    AssetId, Block, Inline, SourceWritingMode, TextAlign, TextDirection, Work,
};

use crate::budget::{ImportContentBudget, count_inline_nodes, count_inline_words};
use crate::opf::{
    CssAlignRules, CssAlignValue, attr_value, css_declares_vertical_rl, inspect_writing_mode_meta,
    local_name, parse_css_align_rules, parse_css_align_value, parse_inline_style_text_align_decl,
};
use crate::zip_io::{
    MAX_EPUB_ENTRY_BYTES, ZipBudget, ZipIndex, file_stem, guess_mime, percent_decode,
    read_zip_into, resolve_path,
};

#[derive(Debug, Default)]
pub(crate) struct XhtmlDocMeta {
    pub(crate) dir: Option<TextDirection>,
    pub(crate) lang: Option<String>,
    pub(crate) has_vertical_style: bool,
}

/// Tracks whether an emitted block's alignment came from a CSS class rule (so dominant body-class
/// boilerplate can be suppressed book-wide without discarding explicit inline/HTML overrides).
#[derive(Debug, Clone)]
pub(crate) enum BlockAlignOrigin {
    None,
    CssClass(String),
    Quote(Vec<Option<String>>),
}

pub(crate) struct ParsedSection {
    pub(crate) title: String,
    pub(crate) blocks: Vec<Block>,
    pub(crate) align_origins: Vec<BlockAlignOrigin>,
    pub(crate) is_continuation: bool,
    pub(crate) is_lightbox_wrapper: bool,
    pub(crate) used_html_title_fallback: bool,
}

#[derive(Debug, Clone)]
struct AlignSource {
    align: TextAlign,
    css_class: Option<String>,
}

#[derive(Debug, Clone)]
enum AlignEntry {
    Inherit,
    Clear,
    Set(AlignSource),
}

fn css_align_to_entry(
    val: CssAlignValue,
    is_rtl: bool,
    is_doc_root: bool,
    start_edge: TextAlign,
    css_class: Option<String>,
) -> AlignEntry {
    match val {
        CssAlignValue::Inherit => AlignEntry::Inherit,
        CssAlignValue::Justify => AlignEntry::Clear,
        CssAlignValue::Left | CssAlignValue::Center | CssAlignValue::Right | CssAlignValue::End => {
            let align = match val {
                CssAlignValue::Left => TextAlign::Left,
                CssAlignValue::Center => TextAlign::Center,
                CssAlignValue::Right => TextAlign::Right,
                CssAlignValue::End => {
                    if is_rtl {
                        TextAlign::Left
                    } else {
                        TextAlign::Right
                    }
                }
                CssAlignValue::Justify | CssAlignValue::Inherit => unreachable!(),
            };
            if is_doc_root && align == start_edge {
                AlignEntry::Inherit
            } else {
                AlignEntry::Set(AlignSource { align, css_class })
            }
        }
    }
}

fn resolve_element_align(
    tag: &str,
    e: &BytesStart<'_>,
    css_rules: &CssAlignRules,
    is_rtl: bool,
) -> AlignEntry {
    let is_doc_root = matches!(tag, "html" | "body");
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    // Parse inline `style="text-align: ..."` with its `!important` flag.
    let inline_decl = attr_value(e, "style").and_then(|s| parse_inline_style_text_align_decl(&s));

    // Find best CSS class rule (`!important` outranks normal; `tag.class` outranks `.class`;
    // stylesheet cascade order breaks ties).
    let class_decl = attr_value(e, "class").and_then(|class_attr| {
        let mut best_tag_cls: Option<(bool, u32, CssAlignValue, String)> = None;
        let mut best_cls: Option<(bool, u32, CssAlignValue, String)> = None;
        for raw_cls in class_attr.split_whitespace() {
            if let Some(&(order, imp, val)) = css_rules
                .tag_classes
                .get(&(tag.to_string(), raw_cls.to_string()))
                && best_tag_cls
                    .as_ref()
                    .is_none_or(|&(prev_imp, o, _, _)| (imp, order) >= (prev_imp, o))
            {
                best_tag_cls = Some((imp, order, val, format!("{tag}.{raw_cls}")));
            }
            if let Some(&(order, imp, val)) = css_rules.classes.get(raw_cls)
                && best_cls
                    .as_ref()
                    .is_none_or(|&(prev_imp, o, _, _)| (imp, order) >= (prev_imp, o))
            {
                best_cls = Some((imp, order, val, format!(".{raw_cls}")));
            }
        }
        match (best_tag_cls, best_cls) {
            (Some(t), Some(c)) => {
                if c.0 && !t.0 {
                    Some(c)
                } else {
                    Some(t)
                }
            }
            (t, c) => t.or(c),
        }
    });

    // CSS cascade priority:
    // 1. Inline `!important`
    if let Some((val, true)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("style".into()));
    }
    // 2. Stylesheet class `!important` (beats non-important inline style)
    if let Some((true, _, val, key)) = class_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(key));
    }
    // 3. Inline normal `style="text-align: ..."`
    if let Some((val, false)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("style".into()));
    }
    // 4. Stylesheet normal class rule (beats legacy HTML presentational hints)
    if let Some((false, _, val, key)) = class_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(key));
    }
    // 5. Legacy HTML `align="..."` presentational attribute (specificity 0)
    if let Some(raw_align) = attr_value(e, "align")
        && let Some(val) = parse_css_align_value(&raw_align)
    {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("align".into()));
    }
    // 6. Legacy `<center>` element
    if tag == "center" {
        return AlignEntry::Set(AlignSource {
            align: TextAlign::Center,
            css_class: None,
        });
    }

    AlignEntry::Inherit
}

fn current_align(stack: &[(String, AlignEntry)]) -> Option<AlignSource> {
    for (_, entry) in stack.iter().rev() {
        match entry {
            AlignEntry::Inherit => continue,
            AlignEntry::Clear => return None,
            AlignEntry::Set(src) => return Some(src.clone()),
        }
    }
    None
}

fn sync_origins(blocks: &[Block], origins: &mut Vec<BlockAlignOrigin>) {
    if origins.len() < blocks.len() {
        origins.resize(blocks.len(), BlockAlignOrigin::None);
    } else if origins.len() > blocks.len() {
        origins.truncate(blocks.len());
    }
}

pub(crate) fn upgrade_lightbox_thumbnails(
    work: &mut Work,
    linked_image_targets: &HashMap<AssetId, String>,
    lightbox_full_images: &HashMap<String, AssetId>,
) {
    if linked_image_targets.is_empty() || lightbox_full_images.is_empty() {
        return;
    }
    let pixel_area = |id: &AssetId| -> Option<u64> {
        let asset = work.assets.get(id)?;
        let (w, h) = image::ImageReader::new(Cursor::new(&asset.bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        Some(u64::from(w) * u64::from(h))
    };

    let mut upgrade_map: HashMap<AssetId, AssetId> = HashMap::new();
    for (thumb_id, wrapper_path) in linked_image_targets {
        if let Some(full_id) = lightbox_full_images.get(wrapper_path)
            && full_id != thumb_id
            && let (Some(thumb_area), Some(full_area)) = (pixel_area(thumb_id), pixel_area(full_id))
            && full_area > thumb_area
        {
            upgrade_map.insert(thumb_id.clone(), full_id.clone());
        }
    }
    if upgrade_map.is_empty() {
        return;
    }

    fn rewrite_blocks(blocks: &mut [Block], upgrade_map: &HashMap<AssetId, AssetId>) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    if let Some(better) = upgrade_map.get(asset_id) {
                        *asset_id = better.clone();
                    }
                }
                Block::BlockQuote(inner) => rewrite_blocks(inner, upgrade_map),
                _ => {}
            }
        }
    }

    for node in &mut work.tree {
        if node.title.starts_with("Image Wrapper:") {
            continue;
        }
        rewrite_blocks(&mut node.blocks, &upgrade_map);
    }
}

struct FootnoteDef {
    inlines: Vec<Inline>,
    inline_count: usize,
    word_count: usize,
}

/// Pre-scans an XHTML document for EPUB3 footnote/endnote `<aside>` definitions keyed by `id`
/// so `epub:type="noteref"` links can resolve them cleanly into `Inline::Footnote(...)`.
fn collect_footnote_defs(
    xhtml: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<HashMap<String, FootnoteDef>, ImportError> {
    let mut defs: HashMap<String, FootnoteDef> = HashMap::new();
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut active_id: Option<String> = None;
    let mut depth: usize = 0;
    let mut buf: Vec<Inline> = Vec::new();
    let mut em_depth = 0usize;
    let mut strong_depth = 0usize;
    let mut sup_depth = 0usize;
    let mut sub_depth = 0usize;
    let mut skip_backlink_depth = 0usize;
    let mut ruby = RubyState::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if active_id.is_none() {
                    if is_footnote_container(&tag, &e)
                        && let Some(id) = attr_value(&e, "id")
                        && !id.is_empty()
                    {
                        active_id = Some(id);
                        depth = 1;
                        buf.clear();
                        em_depth = 0;
                        strong_depth = 0;
                        sup_depth = 0;
                        sub_depth = 0;
                        skip_backlink_depth = 0;
                        ruby.reset();
                    }
                } else {
                    let is_void = is_html_void_tag(&tag);
                    if !is_void {
                        depth += 1;
                    }
                    if skip_backlink_depth > 0 {
                        if !is_void {
                            skip_backlink_depth += 1;
                        }
                    } else if tag == "a"
                        && attr_value(&e, "role")
                            .as_deref()
                            .is_some_and(|r| r.contains("doc-backlink"))
                    {
                        skip_backlink_depth = 1;
                    } else {
                        match tag.as_str() {
                            "ruby" => ruby.start(),
                            "rb" if ruby.active => ruby.start_rb(content_budget)?,
                            "rt" if ruby.active => ruby.start_rt(),
                            "rp" if ruby.active => ruby.in_rp = true,
                            "span" => {
                                if !ruby.active {
                                    if classify_ruby_span(&e, false)
                                        == Some(RubySpanRole::Container)
                                    {
                                        ruby.start_span();
                                    }
                                } else {
                                    let role =
                                        classify_ruby_span(&e, true).unwrap_or(RubySpanRole::Other);
                                    ruby.enter_span(role, content_budget)?;
                                }
                            }
                            "em" | "i" => em_depth += 1,
                            "strong" | "b" => strong_depth += 1,
                            "sup" => sup_depth += 1,
                            "sub" => sub_depth += 1,
                            "br" => {
                                content_budget.add_inlines(1)?;
                                buf.push(Inline::LineBreak);
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if tag == "br" {
                    content_budget.add_inlines(1)?;
                    buf.push(Inline::LineBreak);
                }
            }
            Ok(Event::Text(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                if ruby.active {
                    ruby.push_text(e.as_ref(), content_budget)?;
                } else {
                    push_styled_text(
                        &mut buf,
                        e.as_ref(),
                        em_depth,
                        strong_depth,
                        sup_depth,
                        sub_depth,
                        content_budget,
                    )?;
                }
            }
            Ok(Event::GeneralRef(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                let mut decoded = String::new();
                push_entity_ref(e.as_ref(), &mut decoded);
                if ruby.active {
                    ruby.push_text(&decoded, content_budget)?;
                } else {
                    push_styled_text(
                        &mut buf,
                        &decoded,
                        em_depth,
                        strong_depth,
                        sup_depth,
                        sub_depth,
                        content_budget,
                    )?;
                }
            }
            Ok(Event::End(e)) if active_id.is_some() => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_html_void_tag(&tag) {
                    continue;
                }
                if skip_backlink_depth > 0 {
                    skip_backlink_depth -= 1;
                } else {
                    match tag.as_str() {
                        "rp" if ruby.active => ruby.in_rp = false,
                        "rt" if ruby.active => ruby.end_rt(content_budget)?,
                        "ruby" if ruby.active => {
                            ruby.finish_into(
                                &mut buf,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                        "span" if !ruby.span_stack.is_empty() => {
                            ruby.leave_span(
                                &mut buf,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                        "em" | "i" => em_depth = em_depth.saturating_sub(1),
                        "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                        "sup" => sup_depth = sup_depth.saturating_sub(1),
                        "sub" => sub_depth = sub_depth.saturating_sub(1),
                        _ => {}
                    }
                }
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(id) = active_id.take()
                {
                    let cleaned = normalize_inlines(std::mem::take(&mut buf));
                    if !cleaned.is_empty() {
                        let inline_count = count_inline_nodes(&cleaned);
                        let word_count = count_inline_words(&cleaned);
                        defs.insert(
                            id,
                            FootnoteDef {
                                inlines: cleaned,
                                inline_count,
                                word_count,
                            },
                        );
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(defs)
}

fn is_footnote_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "aside" | "div" | "section" | "li" | "p") {
        return false;
    }
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype
        .split_whitespace()
        .any(|t| matches!(t, "footnote" | "endnote" | "rearnote" | "note"))
        || matches!(role.as_str(), "doc-footnote" | "doc-endnote")
}

fn is_noteref_anchor(e: &BytesStart<'_>) -> bool {
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype.split_whitespace().any(|t| t == "noteref") || role == "doc-noteref"
}

fn pg_boilerplate_section_title(tag: &str, e: &BytesStart<'_>) -> Option<&'static str> {
    if !matches!(tag, "header" | "section" | "footer" | "div") {
        return None;
    }
    let id = attr_value(e, "id").unwrap_or_default().to_ascii_lowercase();
    let class = attr_value(e, "class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if id == "pg-header" || (class.contains("pg-boilerplate") && class.contains("pgheader")) {
        Some("Project Gutenberg Header")
    } else if id == "pg-footer" || (class.contains("pg-boilerplate") && class.contains("pgfooter"))
    {
        Some("Project Gutenberg Footer")
    } else {
        None
    }
}

/// `<figure>` or classic figure wrapper div (whole class tokens only).
fn is_figure_container(tag: &str, e: &BytesStart<'_>) -> bool {
    tag == "figure"
        || (tag == "div"
            && has_class_token(e, |t| {
                matches!(
                    t,
                    "figure"
                        | "fig"
                        | "figcenter"
                        | "figleft"
                        | "figright"
                        | "illustration"
                        | "plate"
                )
            }))
}

/// `<figcaption>`, or an element with a `caption` / `figcaption` class inside a figure container.
fn is_figure_caption(tag: &str, e: &BytesStart<'_>) -> bool {
    tag == "figcaption" || has_class_token(e, |t| matches!(t, "caption" | "figcaption"))
}

fn has_class_token(e: &BytesStart<'_>, pred: impl Fn(&str) -> bool) -> bool {
    attr_value(e, "class").is_some_and(|c| {
        c.split_whitespace()
            .any(|t| pred(t.to_ascii_lowercase().as_str()))
    })
}

struct FigureState {
    depth: usize,
    section_count: usize,
    first_block: usize,
    caption: Option<FigureCaption>,
}

struct FigureCaption {
    depth: usize,
    first_block: usize,
    end_block: Option<usize>,
}

/// Moves a closed figure's caption paragraphs into its single uncaptioned image.
fn attach_figure_caption(
    blocks: &mut Vec<Block>,
    origins: &mut Vec<BlockAlignOrigin>,
    figure: &FigureState,
) {
    let Some(FigureCaption {
        first_block: cap_start,
        end_block: Some(cap_end),
        ..
    }) = figure.caption
    else {
        return;
    };
    if !(figure.first_block <= cap_start && cap_start < cap_end && cap_end <= blocks.len()) {
        return;
    }
    let caption_blocks = &blocks[cap_start..cap_end];
    if !caption_blocks
        .iter()
        .all(|b| matches!(b, Block::Paragraph { .. }))
    {
        return;
    }
    let text = collapse_ws(
        &caption_blocks
            .iter()
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" "),
    );
    let mut images = blocks[figure.first_block..]
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            matches!(b, Block::Image { .. })
                && !(cap_start..cap_end).contains(&(figure.first_block + i))
        })
        .map(|(i, _)| figure.first_block + i);
    let (Some(image_idx), None) = (images.next(), images.next()) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    if let Some(Block::Image { caption, .. }) = blocks.get_mut(image_idx)
        && caption.is_none()
    {
        *caption = Some(text);
        sync_origins(blocks, origins);
        blocks.drain(cap_start..cap_end);
        origins.drain(cap_start..cap_end);
    }
}

fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "button" | "iframe" | "audio" | "video" | "object" | "noscript"
    )
}

/// HTML5 void elements have no closing tag when parsed leniently (`check_end_names = false`),
/// so they must never increment/decrement nesting depth counters.
fn is_html_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_hidden_element(e: &BytesStart<'_>) -> bool {
    for attr in e.attributes().flatten() {
        let k = local_name(attr.key.as_ref());
        if k.eq_ignore_ascii_case("hidden") {
            return true;
        }
        if k.eq_ignore_ascii_case("style") {
            let v = attr.value.as_ref().to_ascii_lowercase();
            for decl in v.split(';') {
                if let Some((prop, val)) = decl.split_once(':')
                    && prop.trim() == "display"
                    && val
                        .split_whitespace()
                        .next()
                        .is_some_and(|tok| tok == "none" || tok == "none!important")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn is_align_container_tag(tag: &str) -> bool {
    matches!(
        tag,
        "body"
            | "div"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "main"
            | "blockquote"
            | "center"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_xhtml_sections<R: Read + std::io::Seek>(
    xhtml: &str,
    source_path: &str,
    file_dir: &str,
    default_title: &str,
    fragment_splits: Option<&HashMap<&str, &str>>,
    allow_leading_continuation: bool,
    manifest_css_rules: &CssAlignRules,
    book_is_rtl: bool,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    data_uri_seq: &mut usize,
    linked_image_targets: &mut HashMap<AssetId, String>,
    import_warnings: &mut Vec<String>,
) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
    let footnote_defs = collect_footnote_defs(xhtml, content_budget)?;
    let mut referenced_footnotes: HashSet<String> = HashSet::new();
    let mut doc_meta = XhtmlDocMeta::default();
    let mut local_css_rules: Option<CssAlignRules> = None;

    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut sections: Vec<ParsedSection> = Vec::new();
    let mut pending_nodes: usize = 0;
    // Only treat blocks preceding the first fragment anchor as a continuation of the previous
    // chapter when the file has no unfragmented TOC entry of its own and a previous chapter exists.
    let mut cur_title = if allow_leading_continuation {
        String::new()
    } else {
        default_title.to_string()
    };
    let mut cur_is_continuation = allow_leading_continuation;
    let mut matched_any_fragment = false;
    let mut cur_blocks: Vec<Block> = Vec::new();
    let mut cur_origins: Vec<BlockAlignOrigin> = Vec::new();
    let mut html_title = String::new();
    let mut is_cover_page = source_path.to_ascii_lowercase().contains("cover");
    let mut is_lightbox_wrapper = source_path.to_ascii_lowercase().contains(".wrap-");

    let mut in_head = false;
    let mut in_title = false;
    let mut in_head_style = false;
    let mut head_style_buf = String::new();
    let mut skip_depth: usize = 0;
    let mut footnote_aside_depth: usize = 0;
    let mut noteref_depth: usize = 0;
    let mut pg_boilerplate_depth: usize = 0;
    let mut pg_boilerplate_is_header = false;
    let mut after_pg_header = false;
    let mut saw_pg_footer = false;
    let mut active_link_href: Option<String> = None;
    let mut link_depth: usize = 0;
    let mut in_blockquote = false;
    let mut quote_blocks: Vec<Block> = Vec::new();
    let mut quote_origins: Vec<Option<String>> = Vec::new();
    let mut figure: Option<FigureState> = None;
    let mut align_stack: Vec<(String, AlignEntry)> = Vec::new();
    let mut dir_stack: Vec<(String, TextDirection)> = Vec::new();

    let mut in_list: Option<bool> = None;
    let mut list_items: Vec<Vec<Inline>> = Vec::new();
    let mut in_list_item = false;
    let mut list_item_inlines: Vec<Inline> = Vec::new();

    let mut table_depth: usize = 0;
    let mut table_headers: Vec<Vec<Inline>> = Vec::new();
    let mut table_rows: Vec<Vec<Vec<Inline>>> = Vec::new();
    let mut cur_row: Vec<Vec<Inline>> = Vec::new();
    let mut cur_row_is_header = false;
    let mut in_cell = false;
    let mut cell_inlines: Vec<Inline> = Vec::new();

    let mut active_heading: Option<u8> = None;
    let mut active_para = false;
    let mut explicit_para = false;
    let mut active_block_align: Option<AlignSource> = None;
    let mut inlines: Vec<Inline> = Vec::new();
    let mut em_depth: usize = 0;
    let mut strong_depth: usize = 0;
    let mut sup_depth: usize = 0;
    let mut sub_depth: usize = 0;
    let mut ruby = RubyState::default();

    let push_section = |sections: &mut Vec<ParsedSection>,
                        pending_nodes: &mut usize,
                        content_budget: &ImportContentBudget,
                        section: ParsedSection|
     -> Result<(), ImportError> {
        if !section.is_continuation {
            *pending_nodes = pending_nodes.saturating_add(1);
            content_budget.check_pending_nodes(*pending_nodes)?;
        }
        sections.push(section);
        Ok(())
    };

    let flush_text_block = |active_heading: &mut Option<u8>,
                            active_para: &mut bool,
                            explicit_para: &mut bool,
                            active_block_align: &mut Option<AlignSource>,
                            inlines: &mut Vec<Inline>,
                            in_blockquote: bool,
                            quote_blocks: &mut Vec<Block>,
                            quote_origins: &mut Vec<Option<String>>,
                            cur_blocks: &mut Vec<Block>,
                            cur_origins: &mut Vec<BlockAlignOrigin>,
                            content_budget: &mut ImportContentBudget|
     -> Result<(), ImportError> {
        let align_src = active_block_align.take();
        let align = align_src.as_ref().map(|s| s.align);
        let css_cls = align_src.and_then(|s| s.css_class);
        if let Some(level) = active_heading.take() {
            *explicit_para = false;
            let cleaned = normalize_inlines(std::mem::take(inlines));
            if !cleaned.is_empty() {
                content_budget.add_blocks(1)?;
                let blk = Block::Heading {
                    level,
                    content: cleaned,
                    align,
                };
                if in_blockquote {
                    quote_blocks.push(blk);
                    quote_origins.push(css_cls);
                } else {
                    sync_origins(cur_blocks, cur_origins);
                    cur_blocks.push(blk);
                    cur_origins
                        .push(css_cls.map_or(BlockAlignOrigin::None, BlockAlignOrigin::CssClass));
                }
            }
        } else if *active_para {
            *active_para = false;
            *explicit_para = false;
            let cleaned = normalize_inlines(std::mem::take(inlines));
            if !cleaned.is_empty() {
                content_budget.add_blocks(1)?;
                let mut plain = String::new();
                for i in &cleaned {
                    i.plain_text(&mut plain);
                }
                let (blk, origin_cls) = if is_text_scene_break(&plain) {
                    (Block::SceneBreak, None)
                } else {
                    (Block::aligned_paragraph(cleaned, align), css_cls)
                };
                if in_blockquote {
                    quote_blocks.push(blk);
                    quote_origins.push(origin_cls);
                } else {
                    sync_origins(cur_blocks, cur_origins);
                    cur_blocks.push(blk);
                    cur_origins.push(
                        origin_cls.map_or(BlockAlignOrigin::None, BlockAlignOrigin::CssClass),
                    );
                }
            }
        } else {
            *explicit_para = false;
            inlines.clear();
        }
        Ok(())
    };

    let flush_list = |in_list: &mut Option<bool>,
                      in_list_item: &mut bool,
                      list_item_inlines: &mut Vec<Inline>,
                      list_items: &mut Vec<Vec<Inline>>,
                      in_blockquote: bool,
                      quote_blocks: &mut Vec<Block>,
                      quote_origins: &mut Vec<Option<String>>,
                      cur_blocks: &mut Vec<Block>,
                      cur_origins: &mut Vec<BlockAlignOrigin>,
                      content_budget: &mut ImportContentBudget|
     -> Result<(), ImportError> {
        if *in_list_item {
            *in_list_item = false;
            let cleaned = normalize_inlines(std::mem::take(list_item_inlines));
            if !cleaned.is_empty() {
                content_budget.add_blocks(1)?;
                list_items.push(cleaned);
            }
        }
        if let Some(ordered) = in_list.take() {
            let items = std::mem::take(list_items);
            if !items.is_empty() {
                content_budget.add_blocks(1)?;
                if in_blockquote {
                    quote_blocks.push(Block::List { ordered, items });
                    quote_origins.push(None);
                } else {
                    sync_origins(cur_blocks, cur_origins);
                    cur_blocks.push(Block::List { ordered, items });
                    cur_origins.push(BlockAlignOrigin::None);
                }
            }
        }
        Ok(())
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                let is_void = is_html_void_tag(&tag);
                if tag == "html" {
                    capture_doc_meta(&e, &mut doc_meta);
                }
                if tag == "head" {
                    in_head = true;
                    continue;
                }
                if tag == "title" && in_head {
                    in_title = true;
                    continue;
                }
                if tag == "style" && in_head {
                    in_head_style = true;
                    head_style_buf.clear();
                    continue;
                }
                if in_head {
                    if tag == "meta" {
                        let mut meta_mode = None;
                        inspect_writing_mode_meta(&e, source_path, &mut meta_mode, import_warnings);
                        if meta_mode == Some(SourceWritingMode::VerticalRl) {
                            doc_meta.has_vertical_style = true;
                        }
                    }
                    continue;
                }
                if skip_depth > 0 {
                    if !is_void {
                        skip_depth += 1;
                    }
                    continue;
                }
                if is_skipped_tag(&tag) || is_hidden_element(&e) {
                    if !is_void {
                        skip_depth = 1;
                    }
                    continue;
                }
                if footnote_aside_depth > 0 {
                    if !is_void {
                        footnote_aside_depth += 1;
                    }
                    continue;
                }
                if noteref_depth > 0 {
                    if !is_void {
                        noteref_depth += 1;
                    }
                    continue;
                }

                if tag == "body" {
                    capture_doc_meta(&e, &mut doc_meta);
                    let cls = attr_value(&e, "class")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let et = attr_value(&e, "type")
                        .or_else(|| attr_value(&e, "epub:type"))
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if cls.contains("cover") || et.contains("cover") {
                        is_cover_page = true;
                    }
                }

                // Skip footnote definition containers from body flow (they are emitted inline at their noteref).
                if is_footnote_container(&tag, &e)
                    && let Some(id) = attr_value(&e, "id")
                    && footnote_defs.contains_key(&id)
                {
                    footnote_aside_depth = 1;
                    continue;
                }

                // Isolate Project Gutenberg `#pg-header` and `#pg-footer` boilerplate containers
                // into dedicated sections so adjacent real text (Half Title / final chapter) stays intact.
                if pg_boilerplate_depth > 0 {
                    if !is_void {
                        pg_boilerplate_depth += 1;
                    }
                } else if let Some(pg_title) = pg_boilerplate_section_title(&tag, &e) {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut explicit_para,
                        &mut active_block_align,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    if !cur_blocks.is_empty() {
                        sync_origins(&cur_blocks, &mut cur_origins);
                        let flushed_title = if cur_title.is_empty() && !cur_is_continuation {
                            collapse_ws(&html_title)
                        } else {
                            std::mem::take(&mut cur_title)
                        };
                        push_section(
                            &mut sections,
                            &mut pending_nodes,
                            content_budget,
                            ParsedSection {
                                title: flushed_title,
                                blocks: std::mem::take(&mut cur_blocks),
                                align_origins: std::mem::take(&mut cur_origins),
                                is_continuation: cur_is_continuation,
                                is_lightbox_wrapper: false,
                                used_html_title_fallback: false,
                            },
                        )?;
                    }
                    cur_title = pg_title.to_string();
                    cur_is_continuation = false;
                    pg_boilerplate_is_header = pg_title == "Project Gutenberg Header";
                    if !pg_boilerplate_is_header {
                        saw_pg_footer = true;
                    }
                    pg_boilerplate_depth = 1;
                }

                if let Some(splits) = fragment_splits
                    && let Some(id_val) = attr_value(&e, "id")
                    && let Some(&new_title) = splits.get(id_val.as_str())
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut explicit_para,
                        &mut active_block_align,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    if !cur_blocks.is_empty() {
                        let is_leading_opener = !matched_any_fragment
                            && (!allow_leading_continuation
                                || cur_blocks.iter().all(|b| {
                                    matches!(
                                        b,
                                        Block::BlockQuote(_)
                                            | Block::Image { .. }
                                            | Block::SceneBreak
                                            | Block::Heading { .. }
                                    )
                                }));
                        if !is_leading_opener {
                            sync_origins(&cur_blocks, &mut cur_origins);
                            push_section(
                                &mut sections,
                                &mut pending_nodes,
                                content_budget,
                                ParsedSection {
                                    title: std::mem::take(&mut cur_title),
                                    blocks: std::mem::take(&mut cur_blocks),
                                    align_origins: std::mem::take(&mut cur_origins),
                                    is_continuation: cur_is_continuation,
                                    is_lightbox_wrapper: false,
                                    used_html_title_fallback: false,
                                },
                            )?;
                        }
                    }
                    cur_title = new_title.to_string();
                    cur_is_continuation = false;
                    matched_any_fragment = true;
                }

                if link_depth > 0 && !is_void {
                    link_depth += 1;
                }

                if let Some(fig) = figure.as_mut() {
                    if !is_void {
                        fig.depth += 1;
                        if fig.caption.is_none() && is_figure_caption(&tag, &e) {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                            fig.caption = Some(FigureCaption {
                                depth: fig.depth,
                                first_block: cur_blocks.len(),
                                end_block: None,
                            });
                        }
                    }
                } else if !is_void
                    && !in_blockquote
                    && in_list.is_none()
                    && table_depth == 0
                    && is_figure_container(&tag, &e)
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut explicit_para,
                        &mut active_block_align,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    figure = Some(FigureState {
                        depth: 1,
                        section_count: sections.len(),
                        first_block: cur_blocks.len(),
                        caption: None,
                    });
                }

                let elem_dir = attr_value(&e, "dir").and_then(|d| {
                    let dl = d.trim().to_ascii_lowercase();
                    if dl == "rtl" {
                        Some(TextDirection::Rtl)
                    } else if dl == "ltr" {
                        Some(TextDirection::Ltr)
                    } else {
                        None
                    }
                });
                // Pop dangling alignment and direction entries FIRST when lenient HTML implicitly
                // closes an open `<p>` or `<h1..h6>` upon entering another block element, so the
                // new element resolves `dir` and `text-align: end` cleanly without stale state.
                if table_depth == 0
                    && !in_list_item
                    && matches!(
                        tag.as_str(),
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
                    if explicit_para {
                        if let Some(pos) = align_stack.iter().rposition(|(t, _)| t == "p") {
                            align_stack.remove(pos);
                        }
                        if let Some(pos) = dir_stack.iter().rposition(|(t, _)| t == "p") {
                            dir_stack.remove(pos);
                        }
                    }
                    if let Some(lvl) = active_heading {
                        let htag = format!("h{lvl}");
                        if let Some(pos) = align_stack.iter().rposition(|(t, _)| t == &htag) {
                            align_stack.remove(pos);
                        }
                        if let Some(pos) = dir_stack.iter().rposition(|(t, _)| t == &htag) {
                            dir_stack.remove(pos);
                        }
                    }
                }

                let inherited_dir = elem_dir.or_else(|| dir_stack.last().map(|(_, d)| *d));
                let eff_is_rtl = match inherited_dir {
                    Some(TextDirection::Rtl) => true,
                    Some(TextDirection::Ltr) => false,
                    None => {
                        doc_meta.dir == Some(TextDirection::Rtl)
                            || (doc_meta.dir.is_none()
                                && (doc_meta
                                    .lang
                                    .as_deref()
                                    .is_some_and(quire_core::model::is_rtl_language)
                                    || book_is_rtl))
                    }
                };
                if let Some(d) = elem_dir
                    && !is_void
                {
                    dir_stack.push((tag.clone(), d));
                }
                let active_css = local_css_rules.as_ref().unwrap_or(manifest_css_rules);
                let align_entry = if is_align_container_tag(&tag) && !is_void {
                    Some(resolve_element_align(&tag, &e, active_css, eff_is_rtl))
                } else {
                    None
                };

                // Flush implicit bare text before entering a new alignment container (e.g. <div> or <center>).
                if align_entry.is_some()
                    && table_depth == 0
                    && !in_list_item
                    && active_para
                    && !explicit_para
                    && matches!(
                        tag.as_str(),
                        "div"
                            | "section"
                            | "article"
                            | "aside"
                            | "header"
                            | "footer"
                            | "main"
                            | "center"
                    )
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut explicit_para,
                        &mut active_block_align,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                }

                match tag.as_str() {
                    "a" => {
                        if let Some(href) = attr_value(&e, "href") {
                            if let Some((_, frag)) = href.split_once('#')
                                && !frag.is_empty()
                                && let Some(fn_def) = footnote_defs.get(frag)
                                && (is_noteref_anchor(&e) || !fn_def.inlines.is_empty())
                            {
                                let is_first_ref = referenced_footnotes.insert(frag.to_string());
                                if is_first_ref {
                                    content_budget.add_inlines(1)?;
                                } else {
                                    content_budget.add_inlines(1 + fn_def.inline_count)?;
                                    content_budget.add_words(fn_def.word_count)?;
                                }
                                let target_inlines = if in_cell {
                                    &mut cell_inlines
                                } else if in_list_item {
                                    &mut list_item_inlines
                                } else {
                                    if !active_para && active_heading.is_none() {
                                        active_para = true;
                                        explicit_para = false;
                                        active_block_align = current_align(&align_stack);
                                    }
                                    &mut inlines
                                };
                                target_inlines.push(Inline::Footnote(fn_def.inlines.clone()));
                                noteref_depth = 1;
                                link_depth = link_depth.saturating_sub(1);
                                continue;
                            }
                            if !href.trim().starts_with('#')
                                && !href.trim().starts_with("http://")
                                && !href.trim().starts_with("https://")
                            {
                                active_link_href =
                                    Some(resolve_path(file_dir, &percent_decode(&href)));
                                link_depth = 1;
                            }
                        }
                    }
                    "table" => {
                        if table_depth == 0 {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                            flush_list(
                                &mut in_list,
                                &mut in_list_item,
                                &mut list_item_inlines,
                                &mut list_items,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                            table_headers.clear();
                            table_rows.clear();
                            cur_row.clear();
                            cur_row_is_header = false;
                            in_cell = false;
                            cell_inlines.clear();
                        }
                        table_depth += 1;
                    }
                    "tr" if table_depth == 1 => {
                        cur_row.clear();
                        cur_row_is_header = false;
                    }
                    "th" if table_depth == 1 => {
                        cur_row_is_header = true;
                        in_cell = true;
                        cell_inlines.clear();
                    }
                    "td" if table_depth == 1 => {
                        in_cell = true;
                        cell_inlines.clear();
                    }
                    "ol" | "ul" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        in_list = Some(tag == "ol");
                    }
                    "li" if table_depth == 0 => {
                        if in_list.is_some() {
                            if in_list_item {
                                let cleaned =
                                    normalize_inlines(std::mem::take(&mut list_item_inlines));
                                if !cleaned.is_empty() {
                                    content_budget.add_blocks(1)?;
                                    list_items.push(cleaned);
                                }
                            }
                            in_list_item = true;
                            list_item_inlines.clear();
                        } else {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                            active_para = true;
                            explicit_para = true;
                            active_block_align = current_align(&align_stack);
                        }
                    }
                    "p" if table_depth == 0 => {
                        if !in_list_item {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                            if let Some(entry) = align_entry.clone() {
                                align_stack.push((tag.clone(), entry));
                            }
                            active_para = true;
                            explicit_para = true;
                            active_block_align = current_align(&align_stack);
                            continue;
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        if let Some(entry) = align_entry.clone() {
                            align_stack.push((tag.clone(), entry));
                        }
                        let lvl = tag.as_bytes()[1].saturating_sub(b'0').clamp(1, 6);
                        active_heading = Some(lvl);
                        active_block_align = current_align(&align_stack);
                        continue;
                    }
                    "blockquote" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        in_blockquote = true;
                    }
                    "em" | "i" => em_depth += 1,
                    "strong" | "b" => strong_depth += 1,
                    "sup" => sup_depth += 1,
                    "sub" => sub_depth += 1,
                    "ruby" => {
                        if !in_cell
                            && !in_list_item
                            && table_depth == 0
                            && !active_para
                            && active_heading.is_none()
                        {
                            active_para = true;
                            explicit_para = false;
                            active_block_align = current_align(&align_stack);
                        }
                        ruby.start();
                    }
                    "rb" if ruby.active => ruby.start_rb(content_budget)?,
                    "rt" if ruby.active => ruby.start_rt(),
                    "rp" if ruby.active => ruby.in_rp = true,
                    "span" => {
                        if !ruby.active {
                            if classify_ruby_span(&e, false) == Some(RubySpanRole::Container) {
                                if !in_cell
                                    && !in_list_item
                                    && table_depth == 0
                                    && !active_para
                                    && active_heading.is_none()
                                {
                                    active_para = true;
                                    explicit_para = false;
                                    active_block_align = current_align(&align_stack);
                                }
                                ruby.start_span();
                            }
                        } else {
                            let role = classify_ruby_span(&e, true).unwrap_or(RubySpanRole::Other);
                            ruby.enter_span(role, content_budget)?;
                        }
                    }
                    "hr" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        content_budget.add_blocks(1)?;
                        sync_origins(&cur_blocks, &mut cur_origins);
                        cur_blocks.push(Block::SceneBreak);
                        cur_origins.push(BlockAlignOrigin::None);
                    }
                    "br" => {
                        if in_cell {
                            content_budget.add_inlines(1)?;
                            cell_inlines.push(Inline::LineBreak);
                        } else if in_list_item {
                            content_budget.add_inlines(1)?;
                            list_item_inlines.push(Inline::LineBreak);
                        } else if active_para || active_heading.is_some() {
                            content_budget.add_inlines(1)?;
                            inlines.push(Inline::LineBreak);
                        }
                    }
                    "img" | "image" => {
                        if attr_value(&e, "class")
                            .as_deref()
                            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
                        {
                            is_lightbox_wrapper = true;
                        }
                        maybe_push_image(
                            &e,
                            source_path,
                            file_dir,
                            archive,
                            zip_index,
                            budget,
                            content_budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            data_uri_seq,
                            active_link_href.as_deref(),
                            linked_image_targets,
                            import_warnings,
                            &mut cur_blocks,
                        )?;
                        sync_origins(&cur_blocks, &mut cur_origins);
                    }
                    _ => {}
                }

                if let Some(entry) = align_entry {
                    align_stack.push((tag, entry));
                }
            }
            Ok(Event::Empty(e)) => {
                if in_head {
                    let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                    if tag == "meta" {
                        let mut meta_mode = None;
                        inspect_writing_mode_meta(&e, source_path, &mut meta_mode, import_warnings);
                        if meta_mode == Some(SourceWritingMode::VerticalRl) {
                            doc_meta.has_vertical_style = true;
                        }
                    }
                    continue;
                }
                if skip_depth > 0 || footnote_aside_depth > 0 || noteref_depth > 0 {
                    continue;
                }
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_skipped_tag(&tag) || is_hidden_element(&e) {
                    continue;
                }
                if let Some(splits) = fragment_splits
                    && let Some(id_val) = attr_value(&e, "id")
                    && let Some(&new_title) = splits.get(id_val.as_str())
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut explicit_para,
                        &mut active_block_align,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut quote_origins,
                        &mut cur_blocks,
                        &mut cur_origins,
                        content_budget,
                    )?;
                    if !cur_blocks.is_empty() {
                        let is_leading_opener = !matched_any_fragment
                            && (!allow_leading_continuation
                                || cur_blocks.iter().all(|b| {
                                    matches!(
                                        b,
                                        Block::BlockQuote(_)
                                            | Block::Image { .. }
                                            | Block::SceneBreak
                                            | Block::Heading { .. }
                                    )
                                }));
                        if !is_leading_opener {
                            sync_origins(&cur_blocks, &mut cur_origins);
                            push_section(
                                &mut sections,
                                &mut pending_nodes,
                                content_budget,
                                ParsedSection {
                                    title: std::mem::take(&mut cur_title),
                                    blocks: std::mem::take(&mut cur_blocks),
                                    align_origins: std::mem::take(&mut cur_origins),
                                    is_continuation: cur_is_continuation,
                                    is_lightbox_wrapper: false,
                                    used_html_title_fallback: false,
                                },
                            )?;
                        }
                    }
                    cur_title = new_title.to_string();
                    cur_is_continuation = false;
                    matched_any_fragment = true;
                }

                match tag.as_str() {
                    "br" => {
                        if in_cell {
                            content_budget.add_inlines(1)?;
                            cell_inlines.push(Inline::LineBreak);
                        } else if in_list_item {
                            content_budget.add_inlines(1)?;
                            list_item_inlines.push(Inline::LineBreak);
                        } else if active_para || active_heading.is_some() {
                            content_budget.add_inlines(1)?;
                            inlines.push(Inline::LineBreak);
                        }
                    }
                    "hr" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        content_budget.add_blocks(1)?;
                        sync_origins(&cur_blocks, &mut cur_origins);
                        cur_blocks.push(Block::SceneBreak);
                        cur_origins.push(BlockAlignOrigin::None);
                    }
                    "img" | "image" => {
                        if attr_value(&e, "class")
                            .as_deref()
                            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
                        {
                            is_lightbox_wrapper = true;
                        }
                        maybe_push_image(
                            &e,
                            source_path,
                            file_dir,
                            archive,
                            zip_index,
                            budget,
                            content_budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            data_uri_seq,
                            active_link_href.as_deref(),
                            linked_image_targets,
                            import_warnings,
                            &mut cur_blocks,
                        )?;
                        sync_origins(&cur_blocks, &mut cur_origins);
                    }
                    _ => {}
                }
            }
            Ok(Event::CData(e)) if in_head_style => {
                if head_style_buf.len() < 256 * 1024 {
                    head_style_buf.push_str(e.as_ref());
                }
            }
            Ok(Event::Text(e)) => {
                let txt = e.as_ref();
                if in_head_style {
                    if head_style_buf.len() < 256 * 1024 {
                        head_style_buf.push_str(txt);
                    }
                } else if in_title {
                    html_title.push_str(txt);
                } else if !in_head
                    && skip_depth == 0
                    && footnote_aside_depth == 0
                    && noteref_depth == 0
                {
                    if ruby.active {
                        ruby.push_text(txt, content_budget)?;
                    } else if in_cell {
                        push_styled_text(
                            &mut cell_inlines,
                            txt,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    } else if in_list_item {
                        push_styled_text(
                            &mut list_item_inlines,
                            txt,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    } else if table_depth == 0 {
                        if !active_para && active_heading.is_none() && !txt.trim().is_empty() {
                            active_para = true;
                            explicit_para = false;
                            active_block_align = current_align(&align_stack);
                        }
                        if active_para || active_heading.is_some() {
                            push_styled_text(
                                &mut inlines,
                                txt,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let mut decoded = String::new();
                push_entity_ref(e.as_ref(), &mut decoded);
                if in_head_style {
                    if head_style_buf.len() < 256 * 1024 {
                        head_style_buf.push_str(&decoded);
                    }
                } else if in_title {
                    html_title.push_str(&decoded);
                } else if !in_head
                    && skip_depth == 0
                    && footnote_aside_depth == 0
                    && noteref_depth == 0
                {
                    if ruby.active {
                        ruby.push_text(&decoded, content_budget)?;
                    } else if in_cell {
                        push_styled_text(
                            &mut cell_inlines,
                            &decoded,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    } else if in_list_item {
                        push_styled_text(
                            &mut list_item_inlines,
                            &decoded,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    } else if table_depth == 0 {
                        if !active_para && active_heading.is_none() && !decoded.trim().is_empty() {
                            active_para = true;
                            explicit_para = false;
                            active_block_align = current_align(&align_stack);
                        }
                        if active_para || active_heading.is_some() {
                            push_styled_text(
                                &mut inlines,
                                &decoded,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_html_void_tag(&tag) {
                    continue;
                }
                if tag == "head" {
                    in_head = false;
                    in_head_style = false;
                    continue;
                }
                if tag == "title" {
                    in_title = false;
                    continue;
                }
                if tag == "style" && in_head_style {
                    in_head_style = false;
                    if !head_style_buf.trim().is_empty() {
                        if css_declares_vertical_rl(&head_style_buf) {
                            doc_meta.has_vertical_style = true;
                        }
                        let rules =
                            local_css_rules.get_or_insert_with(|| manifest_css_rules.clone());
                        parse_css_align_rules(&head_style_buf, rules);
                    }
                    head_style_buf.clear();
                    continue;
                }
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                if footnote_aside_depth > 0 {
                    footnote_aside_depth -= 1;
                    continue;
                }
                if noteref_depth > 0 {
                    noteref_depth -= 1;
                    continue;
                }
                if link_depth > 0 {
                    link_depth -= 1;
                    if link_depth == 0 {
                        active_link_href = None;
                    }
                }

                match tag.as_str() {
                    "td" | "th" if table_depth == 1 => {
                        if in_cell {
                            in_cell = false;
                            content_budget.add_inlines(1)?;
                            cur_row.push(normalize_inlines(std::mem::take(&mut cell_inlines)));
                        }
                    }
                    "tr" if table_depth == 1 => {
                        if in_cell {
                            in_cell = false;
                            content_budget.add_inlines(1)?;
                            cur_row.push(normalize_inlines(std::mem::take(&mut cell_inlines)));
                        }
                        let has_text = cur_row.iter().any(|c| !c.is_empty());
                        if has_text {
                            content_budget.add_blocks(1)?;
                            if cur_row_is_header
                                && table_headers.is_empty()
                                && table_rows.is_empty()
                            {
                                table_headers = std::mem::take(&mut cur_row);
                            } else {
                                table_rows.push(std::mem::take(&mut cur_row));
                            }
                        } else {
                            cur_row.clear();
                        }
                    }
                    "table" => {
                        if table_depth == 1 && (!table_headers.is_empty() || !table_rows.is_empty())
                        {
                            content_budget.add_blocks(1)?;
                            let tbl = Block::Table {
                                headers: std::mem::take(&mut table_headers),
                                rows: std::mem::take(&mut table_rows),
                            };
                            if in_blockquote {
                                quote_blocks.push(tbl);
                                quote_origins.push(None);
                            } else {
                                sync_origins(&cur_blocks, &mut cur_origins);
                                cur_blocks.push(tbl);
                                cur_origins.push(BlockAlignOrigin::None);
                            }
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    "li" if table_depth == 0 => {
                        if in_list_item {
                            in_list_item = false;
                            let mut cleaned =
                                normalize_inlines(std::mem::take(&mut list_item_inlines));
                            strip_leading_list_bullet(&mut cleaned);
                            if !cleaned.is_empty() {
                                content_budget.add_blocks(1)?;
                                list_items.push(cleaned);
                            }
                        } else {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                        }
                    }
                    "ol" | "ul" if table_depth == 0 => {
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                    }
                    "p" if table_depth == 0 => {
                        if !in_list_item {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut explicit_para,
                                &mut active_block_align,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut quote_origins,
                                &mut cur_blocks,
                                &mut cur_origins,
                                content_budget,
                            )?;
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                    }
                    "div" | "section" | "article" | "aside" | "header" | "footer" | "main"
                    | "center"
                        if table_depth == 0 && !in_list_item && active_para && !explicit_para =>
                    {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                    }
                    "blockquote" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        in_blockquote = false;
                        if !quote_blocks.is_empty() {
                            content_budget.add_blocks(1)?;
                            sync_origins(&cur_blocks, &mut cur_origins);
                            cur_blocks.push(Block::BlockQuote(std::mem::take(&mut quote_blocks)));
                            cur_origins
                                .push(BlockAlignOrigin::Quote(std::mem::take(&mut quote_origins)));
                        } else {
                            quote_origins.clear();
                        }
                    }
                    "rp" if ruby.active => ruby.in_rp = false,
                    "rt" if ruby.active => ruby.end_rt(content_budget)?,
                    "ruby" if ruby.active => {
                        let target = if in_cell {
                            &mut cell_inlines
                        } else if in_list_item {
                            &mut list_item_inlines
                        } else {
                            &mut inlines
                        };
                        ruby.finish_into(
                            target,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    }
                    "span" if !ruby.span_stack.is_empty() => {
                        let target = if in_cell {
                            &mut cell_inlines
                        } else if in_list_item {
                            &mut list_item_inlines
                        } else {
                            &mut inlines
                        };
                        ruby.leave_span(
                            target,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                            content_budget,
                        )?;
                    }
                    "em" | "i" => em_depth = em_depth.saturating_sub(1),
                    "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                    "sup" => sup_depth = sup_depth.saturating_sub(1),
                    "sub" => sub_depth = sub_depth.saturating_sub(1),
                    _ => {}
                }

                if is_align_container_tag(&tag)
                    && let Some(pos) = align_stack.iter().rposition(|(t, _)| t == &tag)
                {
                    align_stack.truncate(pos);
                }
                if let Some(pos) = dir_stack.iter().rposition(|(t, _)| t == &tag) {
                    dir_stack.truncate(pos);
                }

                if let Some(fig) = figure.as_mut() {
                    let closes_caption = fig
                        .caption
                        .as_ref()
                        .is_some_and(|c| c.end_block.is_none() && c.depth == fig.depth);
                    if closes_caption || fig.depth == 1 {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                    }
                    if closes_caption && let Some(c) = fig.caption.as_mut() {
                        c.end_block = Some(cur_blocks.len());
                    }
                    fig.depth -= 1;
                    if fig.depth == 0 {
                        if fig.section_count == sections.len() {
                            attach_figure_caption(&mut cur_blocks, &mut cur_origins, fig);
                        }
                        figure = None;
                    }
                }

                if pg_boilerplate_depth > 0 {
                    pg_boilerplate_depth -= 1;
                    if pg_boilerplate_depth == 0 {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut explicit_para,
                            &mut active_block_align,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut quote_origins,
                            &mut cur_blocks,
                            &mut cur_origins,
                            content_budget,
                        )?;
                        if !cur_blocks.is_empty() {
                            sync_origins(&cur_blocks, &mut cur_origins);
                            push_section(
                                &mut sections,
                                &mut pending_nodes,
                                content_budget,
                                ParsedSection {
                                    title: std::mem::take(&mut cur_title),
                                    blocks: std::mem::take(&mut cur_blocks),
                                    align_origins: std::mem::take(&mut cur_origins),
                                    is_continuation: false,
                                    is_lightbox_wrapper: false,
                                    used_html_title_fallback: false,
                                },
                            )?;
                        }
                        if pg_boilerplate_is_header {
                            after_pg_header = true;
                        }
                        cur_title.clear();
                        cur_is_continuation = false;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format!("{source_path}: {err}")));
            }
            _ => {}
        }
    }

    flush_text_block(
        &mut active_heading,
        &mut active_para,
        &mut explicit_para,
        &mut active_block_align,
        &mut inlines,
        in_blockquote,
        &mut quote_blocks,
        &mut quote_origins,
        &mut cur_blocks,
        &mut cur_origins,
        content_budget,
    )?;
    flush_list(
        &mut in_list,
        &mut in_list_item,
        &mut list_item_inlines,
        &mut list_items,
        in_blockquote,
        &mut quote_blocks,
        &mut quote_origins,
        &mut cur_blocks,
        &mut cur_origins,
        content_budget,
    )?;

    // Preserve any unreferenced footnote definitions at chapter end so zero content is silently dropped.
    if footnote_defs.len() > referenced_footnotes.len() {
        let mut unref: Vec<(String, Vec<Inline>)> = footnote_defs
            .into_iter()
            .filter(|(id, _)| !referenced_footnotes.contains(id))
            .map(|(id, def)| (id, def.inlines))
            .collect();
        unref.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (_, note_inlines) in unref {
            content_budget.add_blocks(1)?;
            sync_origins(&cur_blocks, &mut cur_origins);
            cur_blocks.push(Block::paragraph(note_inlines));
            cur_origins.push(BlockAlignOrigin::None);
        }
    }

    // Strip trivial "back" navigation link from Gutenberg click-to-zoom lightbox image wrappers
    // and never let them inherit a bogus `<title>` such as "THE FULL PROJECT GUTENBERG LICENSE".
    let is_image_plus_back = is_lightbox_wrapper
        || (cur_blocks.len() == 2
            && matches!(cur_blocks[0], Block::Image { .. })
            && cur_blocks[1]
                .plain_text()
                .trim()
                .eq_ignore_ascii_case("back"));
    if is_image_plus_back {
        is_lightbox_wrapper = true;
        cur_blocks.retain(|b| !b.plain_text().trim().eq_ignore_ascii_case("back"));
        cur_origins.clear();
        sync_origins(&cur_blocks, &mut cur_origins);
    }

    let cleaned_html_title = collapse_ws(&html_title);
    let trimmed_html_title = cleaned_html_title
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'))
        .to_string();
    if trimmed_html_title.eq_ignore_ascii_case("cover")
        || trimmed_html_title.eq_ignore_ascii_case("cover page")
    {
        is_cover_page = true;
    }

    let mut used_html_title_fallback = false;
    if is_cover_page && cur_title.is_empty() {
        cur_title = "Cover".to_string();
    } else if is_lightbox_wrapper {
        let stem = cur_blocks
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
            .unwrap_or_else(|| file_stem(source_path));
        cur_title = format!("Image Wrapper: {stem}");
    } else if after_pg_header && cur_title.is_empty() && !cur_blocks.is_empty() {
        // Content following `#pg-header` is only a "Half Title" when it is a short front-matter
        // / title-page block; if a real chapter heading or substantial prose follows, use its heading.
        let leading_heading = match cur_blocks.first() {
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
        let word_count: usize = cur_blocks.iter().map(Block::word_count).sum();
        if let Some(h) = leading_heading
            && (cur_blocks.len() >= 4 || word_count >= 60 || looks_like_section_heading(&h))
        {
            cur_title = h;
        } else {
            cur_title = "Half Title".to_string();
        }
    } else if cur_title.is_empty() && !cur_is_continuation {
        let is_image_only_plate =
            !cur_blocks.is_empty() && cur_blocks.iter().all(|b| matches!(b, Block::Image { .. }));
        if is_image_only_plate {
            if let Some(Block::Image { alt, asset_id, .. }) = cur_blocks.first() {
                let alt_clean = collapse_ws(alt);
                cur_title = if !alt_clean.is_empty() {
                    alt_clean
                } else {
                    file_stem(&asset_id.0)
                };
            }
        } else if !cleaned_html_title.is_empty()
            && !(saw_pg_footer && cur_blocks.is_empty())
            && !(after_pg_header && cur_blocks.is_empty())
        {
            cur_title = cleaned_html_title;
            used_html_title_fallback = true;
        }
    }
    // If no TOC fragment anchor ever matched in this file, treat it as a normal standalone section
    // rather than silently appending it as a continuation of the previous chapter.
    if cur_is_continuation && !matched_any_fragment {
        cur_is_continuation = false;
        if cur_title.is_empty() && !default_title.is_empty() {
            cur_title = default_title.to_string();
        }
    }

    if !cur_blocks.is_empty() || (!cur_title.is_empty() && !after_pg_header) {
        sync_origins(&cur_blocks, &mut cur_origins);
        push_section(
            &mut sections,
            &mut pending_nodes,
            content_budget,
            ParsedSection {
                title: cur_title,
                blocks: cur_blocks,
                align_origins: cur_origins,
                is_continuation: cur_is_continuation,
                is_lightbox_wrapper,
                used_html_title_fallback,
            },
        )?;
    }

    Ok((sections, doc_meta))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RubySpanRole {
    Container,
    Rb,
    Rt,
    Rp,
    Other,
}

fn classify_ruby_span(e: &BytesStart<'_>, ruby_active: bool) -> Option<RubySpanRole> {
    let cls = attr_value(e, "class")?;
    let mut role = None;
    for tok in cls.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "ruby" if !ruby_active => return Some(RubySpanRole::Container),
            "xhtml_rb" | "rb" if ruby_active => role = Some(RubySpanRole::Rb),
            "xhtml_rt" | "rt" if ruby_active => role = Some(RubySpanRole::Rt),
            "xhtml_rp" | "rp" if ruby_active => role = Some(RubySpanRole::Rp),
            _ => {}
        }
    }
    if ruby_active {
        Some(role.unwrap_or(RubySpanRole::Other))
    } else {
        None
    }
}

#[derive(Default)]
struct RubyState {
    active: bool,
    in_rt: bool,
    in_rp: bool,
    base: String,
    rt: String,
    pairs: Vec<(String, String)>,
    span_stack: Vec<RubySpanRole>,
}

impl RubyState {
    fn reset(&mut self) {
        self.active = false;
        self.in_rt = false;
        self.in_rp = false;
        self.base.clear();
        self.rt.clear();
        self.pairs.clear();
        self.span_stack.clear();
    }

    fn start(&mut self) {
        self.reset();
        self.active = true;
    }

    fn start_span(&mut self) {
        self.reset();
        self.active = true;
        self.span_stack.push(RubySpanRole::Container);
    }

    fn enter_span(
        &mut self,
        role: RubySpanRole,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        match role {
            RubySpanRole::Rb => self.start_rb(content_budget)?,
            RubySpanRole::Rt => self.start_rt(),
            RubySpanRole::Rp => self.in_rp = true,
            RubySpanRole::Container | RubySpanRole::Other => {}
        }
        self.span_stack.push(role);
        Ok(())
    }

    fn leave_span(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let Some(role) = self.span_stack.pop() else {
            return Ok(());
        };
        match role {
            RubySpanRole::Rp => self.in_rp = false,
            RubySpanRole::Rt => self.end_rt(content_budget)?,
            RubySpanRole::Container => {
                self.finish_into(
                    target,
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                    content_budget,
                )?;
            }
            RubySpanRole::Rb | RubySpanRole::Other => {}
        }
        Ok(())
    }

    fn start_rb(&mut self, content_budget: &mut ImportContentBudget) -> Result<(), ImportError> {
        if !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
            content_budget.check_pending_inlines(self.pairs.len())?;
        }
        self.in_rt = false;
        Ok(())
    }

    fn start_rt(&mut self) {
        self.in_rt = true;
    }

    fn end_rt(&mut self, content_budget: &mut ImportContentBudget) -> Result<(), ImportError> {
        self.in_rt = false;
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
            content_budget.check_pending_inlines(self.pairs.len())?;
        }
        Ok(())
    }

    fn push_text(
        &mut self,
        txt: &str,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if self.in_rp {
            return Ok(());
        }
        if self.in_rt {
            self.rt.push_str(txt);
        } else {
            content_budget.add_text_words(txt)?;
            self.base.push_str(txt);
        }
        Ok(())
    }

    fn finish_into(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
        let pairs = std::mem::take(&mut self.pairs);
        self.reset();
        for (raw_base, raw_rt) in pairs {
            let base = collapse_ws(&raw_base);
            let annotation = collapse_ws(&raw_rt);
            if !base.is_empty() && !annotation.is_empty() {
                let mut count = 1usize;
                let mut node = Inline::Ruby { base, annotation };
                if em_depth > 0 {
                    node = Inline::Emphasis(vec![node]);
                    count += 1;
                }
                if strong_depth > 0 {
                    node = Inline::Strong(vec![node]);
                    count += 1;
                }
                content_budget.add_inlines(count)?;
                target.push(node);
            } else if !base.is_empty() {
                push_styled_inlines(
                    target,
                    base,
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                    content_budget,
                )?;
            }
        }
        Ok(())
    }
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

#[allow(clippy::too_many_arguments)]
fn maybe_push_image<R: Read + std::io::Seek>(
    e: &BytesStart<'_>,
    source_path: &str,
    file_dir: &str,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    data_uri_seq: &mut usize,
    active_link_href: Option<&str>,
    linked_image_targets: &mut HashMap<AssetId, String>,
    import_warnings: &mut Vec<String>,
    blocks: &mut Vec<Block>,
) -> Result<(), ImportError> {
    let raw_src = attr_value(e, "src")
        .or_else(|| attr_value(e, "href"))
        .or_else(|| attr_value(e, "xlink:href"));
    let Some(src) = raw_src else {
        return Ok(());
    };
    let trimmed_src = src.trim();
    let alt = attr_value(e, "alt").unwrap_or_default();

    // Handle inline data:image/...;base64,... URIs directly instead of dropping them.
    if trimmed_src
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
    {
        match decode_data_uri_image(trimmed_src) {
            Some((mime, img_bytes)) => {
                content_budget.add_blocks(1)?;
                *data_uri_seq += 1;
                let ext = mime_to_ext(&mime);
                let id_str = format!("embedded/data-image-{:04}.{ext}", *data_uri_seq);
                let asset_id = assets.insert(id_str, mime, img_bytes);
                if let Some(link) = active_link_href {
                    linked_image_targets.insert(asset_id.clone(), link.to_string());
                }
                blocks.push(Block::Image {
                    asset_id,
                    alt,
                    caption: None,
                });
            }
            None => {
                import_warnings.push(format!(
                    "{source_path}: unsupported or malformed data: URI image was omitted"
                ));
            }
        }
        return Ok(());
    }

    // Warn explicitly on external remote URLs rather than dropping silently.
    if trimmed_src
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed_src
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        import_warnings.push(format!(
            "{source_path}: remote image '{trimmed_src}' is not fetched offline and was omitted"
        ));
        return Ok(());
    }

    let path = resolve_path(file_dir, &percent_decode(trimmed_src));

    let asset_id = if let Some(existing) = seen_assets.get(&path) {
        existing.clone()
    } else {
        let mut img_bytes = Vec::new();
        match read_zip_into(archive, zip_index, &path, &mut img_bytes, budget) {
            Ok(()) => {}
            Err(ImportError::InvalidArchive(msg)) if msg.contains("decompressed size limit") => {
                return Err(ImportError::InvalidArchive(msg));
            }
            Err(_) => {
                import_warnings.push(format!(
                    "{source_path}: missing image '{path}' not found in EPUB archive"
                ));
                return Ok(());
            }
        }
        let mime = manifest_by_path
            .get(&path)
            .cloned()
            .unwrap_or_else(|| guess_mime(&path).to_string());
        let id = assets.insert(path.clone(), mime, img_bytes);
        seen_assets.insert(path, id.clone());
        id
    };

    content_budget.add_blocks(1)?;
    if let Some(link) = active_link_href {
        linked_image_targets.insert(asset_id.clone(), link.to_string());
    }
    blocks.push(Block::Image {
        asset_id,
        alt,
        caption: None,
    });
    Ok(())
}

fn decode_data_uri_image(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .ok()?;
        if bytes.is_empty() || bytes.len() > MAX_EPUB_ENTRY_BYTES {
            return None;
        }
        Some((mime, bytes))
    } else if mime == "image/svg+xml" {
        let decoded = percent_decode(payload);
        if decoded.is_empty() {
            return None;
        }
        Some((mime, decoded.into_bytes()))
    } else {
        None
    }
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/svg+xml" => "svg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "bin",
    }
}

fn push_styled_text(
    inlines: &mut Vec<Inline>,
    raw: &str,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    content_budget.add_text_words(raw)?;
    let text = collapse_inline_ws(raw);
    if text.is_empty() {
        return Ok(());
    }
    push_styled_inlines(
        inlines,
        text,
        em_depth,
        strong_depth,
        sup_depth,
        sub_depth,
        content_budget,
    )
}

fn push_styled_inlines(
    inlines: &mut Vec<Inline>,
    text: String,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if sup_depth > 0 {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Superscript(text));
    } else if sub_depth > 0 {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Subscript(text));
    } else if strong_depth > 0 && em_depth > 0 {
        content_budget.add_inlines(3)?;
        inlines.push(Inline::Strong(vec![Inline::Emphasis(vec![Inline::Text(
            text,
        )])]));
    } else if strong_depth > 0 {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Strong(vec![Inline::Text(text)]));
    } else if em_depth > 0 {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Emphasis(vec![Inline::Text(text)]));
    } else if let Some(Inline::Text(prev)) = inlines.last_mut() {
        if !(prev.ends_with(' ') && text.starts_with(' ')) {
            prev.push_str(&text);
        } else {
            prev.push_str(text.trim_start());
        }
    } else {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Text(text));
    }
    Ok(())
}

pub(crate) fn push_entity_ref(raw: &str, out: &mut String) {
    let wrapped = format!("&{raw};");
    if let Ok(resolved) = unescape(&wrapped) {
        out.push_str(&resolved);
    } else {
        out.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// Parses `body` as a chapter file next to a one-image archive and returns its blocks.
    fn parse_body(body: &str) -> Vec<Block> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            zw.start_file("OEBPS/img.svg", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
                .unwrap();
            zw.finish().unwrap();
        }
        let mut archive = ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut warnings = Vec::new();
        let zip_index = ZipIndex::build(&archive, &mut warnings);
        let xhtml = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>{body}</body></html>"#
        );
        let css_rules = CssAlignRules::default();
        let (sections, _) = parse_xhtml_sections(
            &xhtml,
            "OEBPS/ch1.xhtml",
            "OEBPS",
            "Chapter 1",
            None,
            false,
            &css_rules,
            false,
            &mut archive,
            &zip_index,
            &mut ZipBudget::new(),
            &mut ImportContentBudget::new(),
            &HashMap::new(),
            &mut quire_core::model::AssetStore::default(),
            &mut HashMap::new(),
            &mut 0,
            &mut HashMap::new(),
            &mut warnings,
        )
        .unwrap();
        sections.into_iter().flat_map(|s| s.blocks).collect()
    }

    fn image_caption(blocks: &[Block]) -> Option<&str> {
        blocks.iter().find_map(|b| match b {
            Block::Image { caption, .. } => Some(caption.as_deref()),
            _ => None,
        })?
    }

    #[test]
    fn figcaption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<p>Before.</p><figure><img src="img.svg" alt="Press"/><figcaption>Fig. 1. The <em>standing</em> press.</figcaption></figure><p>After.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("Fig. 1. The standing press."));
        assert_eq!(blocks.len(), 3, "caption must not stay a loose paragraph");
        assert_eq!(blocks[2].plain_text(), "After.");
    }

    #[test]
    fn gutenberg_figure_wrapper_caption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<div class="figcenter" style="width: 300px;"><img src="img.svg" alt=""/><div class="caption"><p>FIG. 3.—Sewing frame.</p></div></div><p>Body text.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("FIG. 3.—Sewing frame."));
        assert_eq!(blocks.len(), 2, "caption must not stay a loose paragraph");
    }

    #[test]
    fn chapter_div_keeps_its_prose() {
        // A chapter wrapper is not a figure container, so its `.caption`-looking prose stays.
        let blocks = parse_body(
            r#"<div class="chapter"><img src="img.svg" alt=""/><p class="caption">A long opening paragraph.</p><p>More prose.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert_eq!(blocks.len(), 3);

        // A figure container with two images cannot tell which one the caption belongs to.
        let blocks = parse_body(
            r#"<div class="figure"><img src="img.svg" alt="a"/><img src="img.svg" alt="b"/><p class="caption">Plates I and II.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert!(blocks.iter().any(|b| b.plain_text() == "Plates I and II."));
    }
}
