mod assets;
mod craft;
mod drop_cap;
mod inlines;
mod title_stack;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

use typst::syntax::{Source, ast};
use typst::text::{Glyph, TextItem};

use crate::diagnostics::{SourceBlock, StructuredWarning};
use crate::images::{
    ImageRole, body_width_mm, compute_framed_geometry, effective_inline_box_f64,
    plate_frame_mm_with_caption,
};
use crate::model::bounds::{
    BOUNDS, CHAPTER_AFTER_SPACE_MAX_MM, CHAPTER_AFTER_SPACE_MIN_MM, CHAPTER_TITLE_TRACKING_MAX_EM,
    CHAPTER_TITLE_TRACKING_MIN_EM, PAGE_NUMBER_FIRST_MAX, PAGE_NUMBER_FIRST_MIN,
    RUNNING_HEAD_TRACKING_MAX_EM, RUNNING_HEAD_TRACKING_MIN_EM,
};
use crate::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetId, Block, Caption,
    ChapterHeadingStyle, ChapterLabelMode, ChapterNumbers, ChapterStart, DropCapStyle,
    ImageAlignment, ImagePlacement, ImageRotation, ImageSpec, Inline, LayoutSpec, LiteraryNode,
    MM_TO_PT, NodeId, NodeKind, OpeningLeadIn, OpeningLeadInStyle, PageArtworkFit,
    PageArtworkFraming, PageDirection, PageNumberPosition, PageNumberStart, PhysicalBook,
    RunningHeadRecto, TextAlign, TextCase, TextDirection, TocStyle, Work, has_visible_text,
    is_verse_paragraph, primary_lang_subtag, split_inline_lines, trim_blank_edge_lines, typst_lang,
};

use super::fonts::FontRegistry;
use super::script_fonts::{
    build_font_list_expr_with_extras, is_cursive_joining_char, resolve_volume_font_stack,
};
pub use assets::PreparedAsset;
#[cfg(test)]
pub(crate) use assets::prepare_virtual_assets;
pub(crate) use assets::{
    PreparedAssetCache, collect_book_needed_assets, prepare_virtual_assets_bytes,
    prepare_virtual_assets_with_prefix,
};
pub(super) use assets::{collect_needed_assets, collect_page_needed_assets};
use assets::{format_framed_image_box, format_page_art_content};
pub(crate) use craft::chapter_label;
use craft::{
    Opening, SmallCaps, accent_paint, case_expr, fill_arg, rule_stroke, small_caps_preamble,
};
pub use drop_cap::chapter_opening_letter;
use drop_cap::render_opening;
pub(crate) use drop_cap::{opening_letter, printed_initial};
pub(crate) use title_stack::unwrapped_ornament_height_mm;
use title_stack::{
    PageWords, PrintedOrnament, TitleParts, centered, centered_page, page_stack, title_stack,
};
pub(crate) use title_stack::{
    divider_title_size_pt, heading_gap_mm, heading_prints_rule, heading_title_size_pt,
};

/// Label of the metadata that records the innermost container a recto running head names.
const PART_TITLE_LABEL: &str = "quire-part-title";

// Typst bottom-aligns the header in the top margin less this share of it, and
// top-aligns the footer in the bottom margin less `FOOTER_DESCENT_PCT`.
const HEADER_ASCENT_PCT: f64 = 28.0;
const FOOTER_DESCENT_PCT: f64 = 32.0;
/// The line box's bottom edge below the baseline, as the text rules set it.
const LINE_BOX_DESCENT_EM: f64 = 0.28;
/// The highest ink a running head prints above its baseline. An accented
/// capital rises past the 0.72 em line box. Calibration: in the bundled
/// Liberation Serif the tallest accented capital is Bold Ĉ at 0.901 em
/// (Regular Ů 0.887 em, É 0.858 em), rounded up. A head prints a plain-text
/// title, so no superscript sets higher.
const HEAD_INK_ASCENT_EM: f64 = 0.91;

/// Where printed page numbering begins for one volume or export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolvedPageNumberAnchor {
    FirstPage,
    AtNode(NodeId),
}

/// Resolves `PageNumberStart` against the ordered printable content nodes `(id, kind)` of one
/// volume or export. Missing, excluded, or out-of-volume targets degrade cleanly to the first
/// body `NodeKind::Chapter`, and then to `FirstPage`.
pub(crate) fn resolve_page_number_anchor(
    start: PageNumberStart,
    nodes: impl IntoIterator<Item = (NodeId, NodeKind)> + Clone,
) -> ResolvedPageNumberAnchor {
    let first_chapter = || {
        nodes
            .clone()
            .into_iter()
            .find(|&(_, kind)| kind == NodeKind::Chapter)
            .map_or(ResolvedPageNumberAnchor::FirstPage, |(id, _)| {
                ResolvedPageNumberAnchor::AtNode(id)
            })
    };
    match start {
        PageNumberStart::FirstPage => ResolvedPageNumberAnchor::FirstPage,
        PageNumberStart::FirstChapter => first_chapter(),
        PageNumberStart::Chapter { node_id } => {
            if nodes.clone().into_iter().any(|(id, _)| id == node_id) {
                ResolvedPageNumberAnchor::AtNode(node_id)
            } else {
                first_chapter()
            }
        }
    }
}

/// How far the running-head and folio lines stay from the trim's top and bottom
/// edges, as `(top, bottom)` in mm. The head line's box sits on the head
/// margin less its ascent share, and its ink reaches `HEAD_INK_ASCENT_EM`
/// above the baseline. The folio line's box is 1 em tall below the foot
/// margin's descent share. Without a head or footer line the corresponding
/// margin is completely blank.
pub(crate) fn marginal_clearance_mm(l: &LayoutSpec) -> (f64, f64) {
    let folio_pt = BOUNDS
        .layout
        .page_number_size_pt
        .clamp(l.page_number_size_pt);
    let has_folio = l.page_number_position != PageNumberPosition::None;
    let folio_head = l.page_number_position == PageNumberPosition::TopOuter;
    let head_pt = if l.running_headers {
        let size = BOUNDS
            .layout
            .running_head_size_pt
            .clamp(l.running_head_size_pt);
        Some(if folio_head { size.max(folio_pt) } else { size })
    } else {
        folio_head.then_some(folio_pt)
    };
    let top = head_pt.map_or(l.margin_top_mm, |pt| {
        l.margin_top_mm * (1.0 - HEADER_ASCENT_PCT / 100.0)
            - (LINE_BOX_DESCENT_EM + HEAD_INK_ASCENT_EM) * pt / MM_TO_PT
    });
    // Every position except `None` prints a folio in the footer of some page
    // (`TopOuter` moves chapter-opener and contents folios to the footer).
    let bottom = if has_folio {
        l.margin_bottom_mm * (1.0 - FOOTER_DESCENT_PCT / 100.0) - folio_pt / MM_TO_PT
    } else {
        l.margin_bottom_mm
    };
    (top.max(0.0), bottom.max(0.0))
}

/// Resolved lines printed on the auto-generated title page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TitlePageLines {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub author: Option<String>,
}

/// Resolved lines printed on the auto-generated end page plus core defaults.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EndPageLines {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
    /// Core default closing heading when `end_page_title` is empty (localized by book language).
    pub default_title: String,
    /// Core default secondary line when `end_page_title` and `end_page_subtitle` are empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub default_subtitle: Option<String>,
}

fn localized_end_of_heading(lang: Option<&str>, target: &str) -> String {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match primary.as_str() {
        "pt" => format!("Fim de {target}"),
        "es" => format!("Fin de {target}"),
        "fr" => format!("Fin de {target}"),
        "de" => format!("Ende von {target}"),
        "it" => format!("Fine di {target}"),
        "nl" => format!("Einde van {target}"),
        "ja" => format!("{target}・完"),
        "zh" => format!("{target} 完"),
        "ko" => format!("{target} 끝"),
        _ => format!("End of {target}"),
    }
}

/// Resolves both the effective printed lines AND default placeholder lines for a physical book's
/// closing end page, localized by the book's language.
pub fn resolve_end_page_lines_for_work(work: &Work, book: &PhysicalBook) -> EndPageLines {
    let lang = work.language_for(&book.layout);
    let book_sub = book
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (default_title, default_subtitle) = match book_sub {
        Some(sub) => (
            localized_end_of_heading(lang, sub),
            Some(book.title.clone()),
        ),
        None => (localized_end_of_heading(lang, &book.title), None),
    };
    let custom_title = book
        .layout
        .end_page_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let custom_sub = book
        .layout
        .end_page_subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let (title, subtitle) = if let Some(t) = custom_title {
        (t, custom_sub)
    } else {
        (
            default_title.clone(),
            custom_sub.or_else(|| default_subtitle.clone()),
        )
    };
    EndPageLines {
        title,
        subtitle,
        default_title,
        default_subtitle,
    }
}

/// Returns the effective vertical gap (mm) emitted between chapters when `chapter_start == SamePage`.
pub fn effective_chapter_break_space_mm(layout: &LayoutSpec) -> f64 {
    layout
        .chapter_break_space_mm
        .max(crate::model::bounds::CHAPTER_BREAK_SPACE_FLOOR_MM)
}

/// Resolves the title, subtitle, and author line printed on a physical book's title page,
/// matching `generate_typst_source_with_options` verbatim. Returns `author: None` when neither
/// the volume nor the work metadata specifies a non-empty author so the title is never repeated.
pub fn resolve_title_page_lines(work: &Work, book: &PhysicalBook) -> TitlePageLines {
    let author = book
        .author_line
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            work.metadata
                .authors
                .iter()
                .map(|a| a.trim())
                .find(|s| !s.is_empty())
        })
        .map(str::to_string);
    TitlePageLines {
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        author,
    }
}
use inlines::{
    CODE_FIT_BINDING, emit_code_inlines, emit_inlines, escape_typst_markup_no_wrap,
    first_verse_lead_word,
};
pub(super) use inlines::{escape_typst_markup, escape_typst_string};

/// Returns `true` when any printed heading in `book` (enabled TOC title, expanded volume
/// chapters, or their printed top-2 ancestor containers) contains a cursive-joining script
/// character that would break letter joining under positive Typst `tracking`.
fn volume_has_cursive_heading(work: &Work, book: &PhysicalBook) -> bool {
    if book.toc.enabled
        && book
            .toc
            .effective_title(work.language_for(&book.layout))
            .chars()
            .any(is_cursive_joining_char)
    {
        return true;
    }
    if book.node_ids.is_empty() {
        return false;
    }
    let selected: HashSet<NodeId> = book.node_ids.iter().copied().collect();
    fn walk(
        nodes: &[LiteraryNode],
        selected: &HashSet<NodeId>,
        in_selected: bool,
        depth: usize,
        ancestor_cursive: bool,
    ) -> bool {
        for node in nodes {
            let now_selected = in_selected || selected.contains(&node.id);
            let is_leaf = !node.blocks.is_empty() || node.children.is_empty();
            let node_cursive = node.title.chars().any(is_cursive_joining_char);
            if now_selected && is_leaf && (ancestor_cursive || node_cursive) {
                return true;
            }
            if !node.children.is_empty() {
                let child_anc_cursive = ancestor_cursive || (depth < 2 && node_cursive);
                if walk(
                    &node.children,
                    selected,
                    now_selected,
                    depth + 1,
                    child_anc_cursive,
                ) {
                    return true;
                }
            }
        }
        false
    }
    walk(&work.tree, &selected, false, 0, false)
}

/// Computes the volume-wide zero-heading-tracking decision once from the full volume so
/// single-chapter and divider previews match full-book compilation identically.
pub(crate) fn volume_zero_heading_tracking(work: &Work, book: &PhysicalBook) -> bool {
    book.layout.text_direction == TextDirection::Rtl || volume_has_cursive_heading(work, book)
}

/// Generates clean, self-contained Typst markup (zero external Typst packages).
pub fn generate_typst_source(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> String {
    let zero_heading_tracking = volume_zero_heading_tracking(work, book)
        || nodes
            .iter()
            .any(|n| n.title.chars().any(is_cursive_joining_char));
    generate_typst_source_with_options(
        work,
        book,
        nodes,
        prepared_assets,
        image_overrides,
        true,
        None,
        &BTreeSet::new(),
        zero_heading_tracking,
        &work.whole_work_chapter_numbers(),
    )
    .markup
}

/// The Typst source of a volume and the typesetting decisions made while writing it.
pub(crate) struct VolumeSource {
    pub(crate) markup: String,
    pub(crate) warnings: Vec<StructuredWarning>,
    pub(crate) blocks: PrintedBlocks,
}

/// Facts collected as blocks are emitted. Byte ranges are disjoint and in source order.
#[derive(Default)]
pub(crate) struct PrintedBlocks {
    /// Paragraphs set line by line as verse (`model::is_verse_paragraph`).
    pub(crate) verse_paragraphs: usize,
    ranges: Vec<(Range<usize>, SourceBlock)>,
}

impl PrintedBlocks {
    fn record(&mut self, range: Range<usize>, block: &Block, node_id: NodeId, block_index: usize) {
        // Quoted text is recorded by its children. Images can consume a neighbouring
        // caption or print an override, and scene ornaments come from the layout.
        if !range.is_empty()
            && !matches!(
                block,
                Block::BlockQuote(_) | Block::Image { .. } | Block::SceneBreak
            )
        {
            self.ranges.push((
                range,
                SourceBlock {
                    node_id,
                    block_index,
                },
            ));
        }
    }
}

pub(crate) struct GlyphSources<'a> {
    pub(crate) source: &'a Source,
    pub(crate) blocks: &'a PrintedBlocks,
    pub(crate) block_base: usize,
}

impl GlyphSources<'_> {
    pub(crate) fn locate(&self, run: &TextItem, glyph: &Glyph) -> Option<SourceBlock> {
        // The span identifies a single literal even when Typst's u16 offset
        // within it overflows. Never search other literals for a matching glyph.
        let token = self.source.find(glyph.span.0)?;
        let literal = token.cast::<ast::Str>()?.get();
        if !literal.contains(run.text.get(glyph.range())?) {
            return None;
        }
        let text = token.range();
        let ranges = &self.blocks.ranges;
        let index = ranges.partition_point(|(range, _)| range.end <= text.start);
        let (range, block) = ranges.get(index)?;
        (range.start <= text.start && text.end <= range.end).then(|| SourceBlock {
            node_id: block.node_id,
            block_index: self.block_base + block.block_index,
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn generate_typst_source_with_options(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    emit_dividers: bool,
    fonts: Option<&FontRegistry>,
    continued_containers: &BTreeSet<NodeId>,
    zero_heading_tracking: bool,
    chapter_numbers: &ChapterNumbers,
) -> VolumeSource {
    generate_typst_source_with_page_offset(
        work,
        book,
        nodes,
        prepared_assets,
        image_overrides,
        emit_dividers,
        fonts,
        continued_containers,
        zero_heading_tracking,
        chapter_numbers,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn generate_typst_source_with_page_offset(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    emit_dividers: bool,
    fonts: Option<&FontRegistry>,
    continued_containers: &BTreeSet<NodeId>,
    zero_heading_tracking: bool,
    chapter_numbers: &ChapterNumbers,
    slice_page_base: usize,
) -> VolumeSource {
    // Determine whether this book spans literary containers (Volume / Part / Book).
    // When containers exist, they print as divider pages at heading level 1..depth,
    // and each chapter prints at its own `ancestor_depth + 1` so uneven nesting stays accurate.
    // Single-chapter or empty-node previews skip resolving titles across the entire work.
    let lang = work.language_for(&book.layout);
    let resolved_titles: HashMap<NodeId, String> = if emit_dividers || nodes.len() > 1 {
        work.resolved_titles_for(&book.layout, chapter_numbers)
    } else if let Some(single) = nodes.first() {
        let mut map = HashMap::with_capacity(1);
        map.insert(
            single.id,
            work.resolved_node_title(single.id, lang, chapter_numbers),
        );
        map
    } else {
        HashMap::new()
    };
    let text = super::FontScanText::new(
        work,
        &resolved_titles,
        image_overrides,
        emit_dividers,
        super::SceneArtwork::Prepared(prepared_assets),
        chapter_numbers,
    );
    let font_stack = resolve_volume_font_stack(&text, book, nodes, fonts, &[]);
    let l: &LayoutSpec = &font_stack.printed_layout;
    let mut out = String::with_capacity(64 * 1024);

    let header_left = book
        .author_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| work.metadata.authors.first().map(String::as_str))
        .unwrap_or(&book.title);

    let cost_pct = if l.widow_orphan_control { "100%" } else { "0%" };

    // Small capitals are the font's own where it has them, drawn from capitals otherwise.
    let body_small_caps = SmallCaps::for_family(fonts, &l.font_family);
    let heading_family = l
        .chapter_heading_font
        .as_deref()
        .filter(|f| !f.trim().is_empty())
        .unwrap_or(&l.font_family);
    let heading_small_caps = if heading_family.eq_ignore_ascii_case(&l.font_family) {
        body_small_caps
    } else {
        SmallCaps::for_family(fonts, heading_family)
    };
    let anchor = if l.page_number_position == PageNumberPosition::None {
        ResolvedPageNumberAnchor::FirstPage
    } else {
        resolve_page_number_anchor(l.page_number_start, nodes.iter().map(|n| (n.id, n.kind)))
    };
    let has_num_start_anchor = matches!(anchor, ResolvedPageNumberAnchor::AtNode(_));
    let mut single_preview_ancestors: Vec<(NodeId, String)> = Vec::new();
    let mut single_preview_is_part_intro = false;
    if !emit_dividers && let Some(single) = nodes.first() {
        fn find_ancestors(nodes: &[LiteraryNode], target: NodeId, out: &mut Vec<NodeId>) -> bool {
            for n in nodes {
                if n.id == target {
                    return true;
                }
                if !n.children.is_empty() {
                    out.push(n.id);
                    if find_ancestors(&n.children, target, out) {
                        return true;
                    }
                    out.pop();
                }
            }
            false
        }
        let mut anc_ids = Vec::new();
        if find_ancestors(&work.tree, single.id, &mut anc_ids) {
            let depth = anc_ids.len().min(2);
            for anc_id in anc_ids.into_iter().take(2) {
                single_preview_ancestors.push((
                    anc_id,
                    work.resolved_node_title(anc_id, lang, chapter_numbers),
                ));
            }
            if let Some(orig) = work.find_node(single.id) {
                single_preview_is_part_intro = crate::structure::opens_own_divider(orig, depth);
            }
        }
    }
    let first_folio = usize::from(l.page_number_first)
        .clamp(PAGE_NUMBER_FIRST_MIN, PAGE_NUMBER_FIRST_MAX)
        .saturating_add(slice_page_base);
    let is_continuation_slice = slice_page_base > 0;
    let continuation_recto_title = if is_continuation_slice {
        nodes.first().map(|single| {
            let ch_title = text.title(single);
            match l.running_head_recto {
                RunningHeadRecto::PartAndChapter => {
                    let part_title = text
                        .dividers(single.id)
                        .last()
                        .map(|&(_, t)| t)
                        .or_else(|| single_preview_ancestors.last().map(|(_, t)| t.as_str()));
                    if let Some(part_title) = part_title {
                        format!("{part_title} · {ch_title}")
                    } else {
                        ch_title.to_string()
                    }
                }
                _ => ch_title.to_string(),
            }
        })
    } else {
        None
    };

    let header_body = build_header_snippet(
        l,
        header_left,
        &book.title,
        continuation_recto_title.as_deref(),
        zero_heading_tracking,
        body_small_caps,
        has_num_start_anchor,
    );
    let footer_body = build_footer_snippet(l, has_num_start_anchor);
    let page_header_expr = if header_body.is_empty() {
        "none".to_string()
    } else {
        format!(
            "context {{\n    let p = counter(page).get().first()\n    let pg = here().page()\n    if quire-unnumbered-page(pg) or quire-footer-only-page(pg) {{ return }}\n    {header_body}\n  }}"
        )
    };
    let page_footer_expr = if footer_body.is_empty() {
        "none".to_string()
    } else {
        format!(
            "context {{\n    let p = counter(page).get().first()\n    let pg = here().page()\n    if quire-unnumbered-page(pg) {{ return }}\n    {footer_body}\n  }}"
        )
    };

    // Explicit `top-edge: 0.72em, bottom-edge: -0.28em` locks Typst's line box height to
    // EXACTLY 1.00em (`font_size_pt`), so `par.leading = leading_pt - font_size_pt` produces
    // true baseline-to-baseline pitch equal to `leading_pt` regardless of font metrics.
    let leading_gap = body_leading_gap_pt(l);
    let binding_str = match l.page_direction {
        PageDirection::Ltr => "left",
        PageDirection::Rtl => "right",
    };
    let text_dir_str = match l.text_direction {
        TextDirection::Ltr => "ltr",
        TextDirection::Rtl => "rtl",
    };
    let typst_lang = typst_lang(lang);
    let font_expr = build_font_list_expr_with_extras(
        &[l.font_family.trim()],
        lang,
        fonts,
        &font_stack.ext_b_chars,
        &font_stack.extra_script_fallbacks,
    );
    let heading_font_expr = l
        .chapter_heading_font
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|hf| {
            build_font_list_expr_with_extras(
                &[hf, l.font_family.trim()],
                lang,
                fonts,
                &font_stack.ext_b_chars,
                &font_stack.extra_script_fallbacks,
            )
        });
    let heading_rules = build_heading_rules(
        l,
        prepared_assets,
        heading_font_expr.as_deref(),
        zero_heading_tracking,
        heading_small_caps,
    );
    let cap_family = match &l.drop_cap {
        DropCapStyle::Typographic {
            font_family: Some(f),
            ..
        } => f.as_str(),
        _ => "",
    };
    let cap_font_expr = build_font_list_expr_with_extras(
        &[cap_family, l.font_family.trim()],
        lang,
        fonts,
        &font_stack.ext_b_chars,
        &font_stack.extra_script_fallbacks,
    );
    let opening = Opening::new(l, body_small_caps, cap_font_expr);
    let draws_small_caps = (!heading_small_caps.real
        && (l.chapter_title_case == TextCase::SmallCaps))
        || (!body_small_caps.real
            && (l.running_headers && l.running_head_case == TextCase::SmallCaps
                || l.opening_lead_in != OpeningLeadIn::None
                    && l.opening_lead_in_style == OpeningLeadInStyle::SmallCaps));
    let small_caps_def = if draws_small_caps {
        small_caps_preamble()
    } else {
        String::new()
    };

    let _ = writeln!(
        out,
        r#"#set document(title: "{title}")
// Cache the query by selector. Passing an entire chapter array into a
// page-specific function makes Typst hash every entry for every page.
#let quire-items(sel) = query(sel)

// Last item before this page and first item on or after it, in document order.
#let quire-page-boundary(sel, target) = {{
  let items = quire-items(sel)
  let lo = 0
  let hi = items.len()
  while lo < hi {{
    let mid = calc.quo(lo + hi, 2)
    if items.at(mid).location().page() < target {{
      lo = mid + 1
    }} else {{
      hi = mid
    }}
  }}
  let previous = if lo > 0 {{ items.at(lo - 1) }}
  (previous, items.at(lo, default: none))
}}

#let quire-first-on-page(sel, target) = {{
  let (_, first) = quire-page-boundary(sel, target)
  if first != none and first.location().page() == target {{ first }}
}}

// Helper: returns true strictly on empty verso pages inserted by `#pagebreak(to: "odd")`.
#let quire-is-blank-page(target) = {{
  let (previous, next) = quire-page-boundary(<quire-bg>, target)
  (
    previous != none and previous.value == "start"
    and next != none and next.location().page() > target
  )
}}

// Title text and contents can each span several pages on small trims.
#let quire-in-page-range(target, start-label, end-label) = {{
  let starts = query(start-label)
  if starts.len() == 0 {{ return false }}
  let ends = query(end-label)
  (
    ends.len() > 0
    and starts.first().location().page() <= target
    and ends.last().location().page() >= target
  )
}}

#let quire-unnumbered-page(target) = (
  quire-is-blank-page(target)
  or quire-in-page-range(target, <quire-title-start>, <quire-title-end>)
  or quire-first-on-page(<quire-plate>, target) != none
  or quire-first-on-page(<quire-added-page>, target) != none
  or quire-first-on-page(<quire-divider-page>, target) != none
)

// Contents pages and chapter openers suppress the running head and move
// top-outer folios to the footer. A continuation above a flowing heading
// places the preceding chapter's end marker before that heading.
#let quire-footer-only-page(target) = {{
  if quire-in-page-range(target, <quire-toc-start>, <quire-toc-end>) {{ return true }}
  let first = quire-first-on-page(<quire-marker>, target)
  first != none and first.value.kind == "chapter-start"
}}

#let quire-is-part-intro-page(target) = {{
  let starts = query(<quire-part-intro-start>)
  if starts.len() == 0 {{ return false }}
  let ends = query(<quire-part-intro-end>)
  let lo = 0
  let hi = starts.len()
  while lo < hi {{
    let mid = calc.quo(lo + hi, 2)
    if starts.at(mid).location().page() <= target {{
      lo = mid + 1
    }} else {{
      hi = mid
    }}
  }}
  let idx = lo - 1
  idx >= 0 and idx < ends.len() and ends.at(idx).location().page() >= target
}}

#let quire-before-num-start(target) = {{
  let starts = quire-items(<quire-num-start>)
  starts.len() > 0 and target < starts.first().location().page()
}}

#let quire-plain(c) = {{
  if type(c) == str {{ c }}
  else if c == [ ] {{ " " }}
  else if c.has("text") {{ c.text }}
  else if c.has("children") {{ c.children.map(quire-plain).join() }}
  else if c.has("body") {{ quire-plain(c.body) }}
  else {{ "" }}
}}

// Prints the folio `p` with one `<quire-folio>` record, which diagnostics read to locate it.
#let quire-folio(p) = [#metadata(str(p))<quire-folio>#p]

// Fits a running head on one line of its column: a slightly long head shrinks down to 85%;
// a longer one is truncated with an ellipsis and records `<quire-head-truncated>`.
#let quire-fit-head(render, body) = layout(region => {{
  set par(justify: false)
  set text(hyphenate: false)
  let styled = render(body)
  let w = measure(styled).width
  if w <= region.width {{
    styled
  }} else if w * 0.85 <= region.width {{
    text(size: (region.width / w) * 1em, styled)
  }} else {{
    let plain = quire-plain(body).replace("\u{{200B}}", "").trim()
    let clusters = plain.clusters()
    let lo = 0
    let hi = clusters.len()
    while lo < hi {{
      let mid = calc.quo(lo + hi + 1, 2)
      let cand = clusters.slice(0, mid).join() + "…"
      if measure(text(size: 0.85em, render(cand))).width <= region.width {{
        lo = mid
      }} else {{
        hi = mid - 1
      }}
    }}
    let cut = lo
    if cut < clusters.len() and cut > 4 {{
      let sp = cut
      while sp > calc.quo(cut, 2) and clusters.at(sp - 1) != " " {{
        sp -= 1
      }}
      if sp > calc.quo(cut, 2) {{
        cut = sp
      }}
    }}
    let trim-tail = (" ", ",", ":", ";", "-", "·", "\u{{2013}}", "\u{{2014}}")
    while cut > 0 and trim-tail.contains(clusters.at(cut - 1)) {{
      cut -= 1
    }}
    let prefix = clusters.slice(0, cut).join()
    let truncated = text(size: 0.85em, render(prefix + "…"))
    [#metadata(plain) <quire-head-truncated>#truncated]
  }}
}})

{small_caps_def}#set page(
  width: {w}mm,
  height: {h}mm,
  binding: {binding},
  margin: (inside: {mi}mm, outside: {mo}mm, top: {mt}mm, bottom: {mb}mm),
  header-ascent: {HEADER_ASCENT_PCT}%,
  footer-descent: {FOOTER_DESCENT_PCT}%,
  header: {page_header_expr},
  footer: {page_footer_expr},
)
#set text(
  font: {font_expr},
  size: {size}pt,
  dir: {text_dir},
  top-edge: 0.72em,
  bottom-edge: -0.28em,
  lang: "{lang}",
  hyphenate: {hyphenate},
  costs: (widow: {cost_pct}, orphan: {cost_pct}),
)
#set par(
  justify: {justify},
  leading: {leading_gap:.3}pt,
  spacing: {leading_gap:.3}pt,
  first-line-indent: (amount: {indent}em, all: true),
)
#set smartquote(enabled: false)
{heading_rules}

// Lightweight horizontal ruby (furigana) helper with zero context/layout passes.
// Fixing the outer box to `1em` height with `baseline: 0.28em` matches normal body line edges
// (`top-edge: 0.72em`, `bottom-edge: -0.28em`) while a zero-height upper slot sets the reading
// in the leading gap so ruby annotations never inflate line height or make line spacing uneven.
#let quire-ruby(base, rt) = box(height: 1em, baseline: 0.28em)[
  #set text(hyphenate: false)
  #stack(
    dir: ttb,
    spacing: 0pt,
    box(height: 0pt, align(bottom + center, move(dy: -0.04em)[#text(size: 0.44em, top-edge: "ascender", bottom-edge: "baseline")[#rt]])),
    align(center)[#base],
  )
]

// Drop cap beside the opening lines. A typographic cap is sized from the measured height of
// `H` in its own font so its capital height spans exactly from the cap line of the first line
// to the baseline of the last; an image cap fills the same lines from the first line's top.
// Each line is filled token by token to the narrowed measure, so lines never rewrap beside the
// cap. `lead` styles the first `lead-words` tokens, or the first line when `lead-words` is 0.
// Each token is `(plain, [markup], space-before, [footnote])`.
#let quire-dropcap(cap, lines: 3, gap: 2mm, lead: none, lead-words: 0, marker: none, tokens) = layout(avail => {{
  let span = {leading}pt * (lines - 1)
  let cap-box = if type(cap) == dictionary {{
    let body-cap = measure(text(top-edge: "bounds", bottom-edge: "baseline")[H]).height
    let probe = measure(text(font: cap.font, size: 100pt, top-edge: "bounds", bottom-edge: "baseline")[H]).height
    // A font whose `H` measures no height falls back to a capital of 0.7 em.
    let cap-size = if probe > 0pt {{ (span + body-cap) / probe * 100pt }} else {{ (span + body-cap) / 0.7 }}
    box(height: span + {size}pt * 0.72, align(bottom, text(font: cap.font, size: cap-size, fill: cap.at("fill", default: black), top-edge: "bounds", bottom-edge: "baseline", cap.letter)))
  }} else {{
    box(height: span + {size}pt * 0.72, cap)
  }}
  let cap-w = measure(cap-box).width
  let narrow-w = calc.max(12pt, avail.width - cap-w - gap)
  let styled(i, row) = lead != none and (if lead-words > 0 {{ i < lead-words }} else {{ row == 0 }})
  let body-of(i, row) = if styled(i, row) {{ lead(tokens.at(i).at(1)) }} else {{ tokens.at(i).at(1) }}
  let shown(i, row) = body-of(i, row) + tokens.at(i).at(3)
  let wrapped = ()
  let idx = 0
  for row in range(lines) {{
    if idx >= tokens.len() {{ break }}
    if tokens.at(idx) == none {{
      wrapped.push(([], true))
      idx += 1
      continue
    }}
    let cur-meas = body-of(idx, row)
    let cur-content = shown(idx, row)
    let hard-break = false
    idx += 1
    while idx < tokens.len() {{
      if tokens.at(idx) == none {{
        hard-break = true
        idx += 1
        break
      }}
      let sp = tokens.at(idx).at(2)
      let next-meas = body-of(idx, row)
      let cand-meas = if sp {{ [#cur-meas #next-meas] }} else {{ [#cur-meas#next-meas] }}
      if measure(cand-meas).width <= narrow-w {{
        cur-meas = cand-meas
        cur-content = if sp {{ [#cur-content #shown(idx, row)] }} else {{ [#cur-content#shown(idx, row)] }}
        idx += 1
      }} else {{
        break
      }}
    }}
    wrapped.push((cur-content, hard-break))
  }}
  let has-rest = idx < tokens.len()
  block(above: 0pt, below: {leading_gap:.3}pt)[
    #marker#grid(
      columns: (cap-w, gap, 1fr),
      align: (top + start, top, top + start),
      cap-box,
      [],
      {{
        set par(first-line-indent: 0pt, justify: {justify}, leading: {leading_gap:.3}pt, spacing: 0pt)
        for (i, item) in wrapped.enumerate() {{
          let (ln, hard-break) = item
          ln
          if i + 1 < wrapped.len() {{
            linebreak(justify: if hard-break {{ false }} else {{ {justify} }})
          }} else if has-rest and not hard-break {{
            linebreak(justify: {justify})
          }}
        }}
      }}
    )
  ]
  if has-rest {{
    let rest-parts = ()
    let need-space = false
    for i in range(idx, tokens.len()) {{
      if tokens.at(i) == none {{
        rest-parts.push(linebreak())
        need-space = false
      }} else {{
        if need-space and tokens.at(i).at(2) {{
          rest-parts.push([ ])
        }}
        rest-parts.push(shown(i, -1))
        need-space = true
      }}
    }}
    par(first-line-indent: 0pt, justify: {justify})[#rest-parts.join()]
  }}
}})

// Opening paragraph whose first words are set by `lead`: the first `words` tokens, or with
// `words: 0` as many styled tokens as fit the first line, which then ends at the column edge.
#let quire-lead-in(lead, words: 0, tokens) = layout(avail => {{
  let n = words
  if n == 0 {{
    let line = none
    while n < tokens.len() and tokens.at(n) != none {{
      let tok = tokens.at(n)
      let item = lead(tok.at(1))
      let cand = if line == none {{ item }} else if tok.at(2) {{ [#line #item] }} else {{ [#line#item] }}
      if line != none and measure(cand).width > avail.width {{ break }}
      line = cand
      n += 1
    }}
  }}
  let body-parts = ()
  let need-space = false
  for i in range(tokens.len()) {{
    let tok = tokens.at(i)
    if tok == none {{
      body-parts.push(linebreak())
      need-space = false
      continue
    }}
    if need-space and tok.at(2) {{ body-parts.push([ ]) }}
    body-parts.push(if i < n {{ lead(tok.at(1)) }} else {{ tok.at(1) }})
    body-parts.push(tok.at(3))
    need-space = true
    if words == 0 and i + 1 == n and n < tokens.len() and tokens.at(n) != none {{
      body-parts.push(linebreak(justify: {justify}))
      need-space = false
    }}
  }}
  par(first-line-indent: 0pt)[#body-parts.join()]
}})

// Full-page custom artwork helper (bleed places on trim box; margins places inside page margins).
#let quire-full-page-art(content, bleed: true, extra: none) = block(width: 100%, height: 100%, breakable: false)[
  #if extra != none {{ place(top + left)[#extra] }}
  #if bleed {{
    context {{
      let even = calc.even(here().page())
      let left-m = if {rtl_pages} {{ if even {{ {mi}mm }} else {{ {mo}mm }} }} else {{ if even {{ {mo}mm }} else {{ {mi}mm }} }}
      place(top + left, dx: -left-m, dy: -{mt}mm, content)
    }}
  }} else {{
    place(top + left, content)
  }}
]
"#,
        title = escape_typst_string(&book.title),
        w = l.trim_width_mm,
        h = l.trim_height_mm,
        binding = binding_str,
        rtl_pages = l.page_direction == PageDirection::Rtl,
        mi = l.margin_inner_mm,
        mo = l.margin_outer_mm,
        mt = l.margin_top_mm,
        mb = l.margin_bottom_mm,
        page_header_expr = page_header_expr,
        page_footer_expr = page_footer_expr,
        font_expr = font_expr,
        size = l.font_size_pt,
        text_dir = text_dir_str,
        lang = typst_lang,
        hyphenate = l.hyphenate,
        cost_pct = cost_pct,
        justify = l.justify,
        leading = l.leading_pt,
        leading_gap = leading_gap,
        indent = l.indent_em,
        heading_rules = heading_rules,
        small_caps_def = small_caps_def,
    );
    if let Some(mono) = l.monospace_font() {
        let mono_expr = build_font_list_expr_with_extras(
            &[mono, l.font_family.trim()],
            lang,
            fonts,
            &font_stack.ext_b_chars,
            &font_stack.extra_script_fallbacks,
        );
        let _ = writeln!(out, "#let {MONOSPACE_FONT_BINDING} = {mono_expr}");
    }

    if l.page_number_position != PageNumberPosition::None
        && anchor == ResolvedPageNumberAnchor::FirstPage
        && first_folio != 1
    {
        let _ = writeln!(out, "#counter(page).update({first_folio})");
    }

    let mut emitted_any_body = false;
    let emit_added_at = |out: &mut String, pos: AddedPagePosition, emitted: &mut bool| {
        if !emit_dividers {
            return;
        }
        for page in &l.added_pages {
            if page.enabled && page.position == pos {
                emit_added_page(out, page, &book.title, *emitted, l, prepared_assets);
                *emitted = true;
            }
        }
    };

    emit_added_at(
        &mut out,
        AddedPagePosition::BeforeTitle,
        &mut emitted_any_body,
    );

    if l.include_title_page {
        if emitted_any_body {
            emit_recto_break(&mut out);
        }
        emit_title_page(&mut out, work, book, prepared_assets);
        emitted_any_body = true;
    }

    emit_added_at(
        &mut out,
        AddedPagePosition::AfterTitle,
        &mut emitted_any_body,
    );
    emit_added_at(
        &mut out,
        AddedPagePosition::BeforeContents,
        &mut emitted_any_body,
    );

    if book.toc.enabled {
        let toc_title = book.toc.effective_title(lang);
        if emitted_any_body {
            emit_recto_break(&mut out);
        }
        out.push_str("#metadata(true) <quire-toc-start>\n");
        let _ = writeln!(
            out,
            "#metadata((kind: \"contents-page\", title: \"{}\")) <quire-marker>",
            escape_typst_string(toc_title),
        );
        let has_containers = emit_dividers
            && nodes
                .iter()
                .any(|node| !node.children.is_empty() || !text.dividers(node.id).is_empty());
        emit_toc(
            &mut out,
            &book.toc,
            toc_title,
            has_containers,
            l.page_number_position == PageNumberPosition::None,
            has_num_start_anchor,
        );
        out.push_str("#metadata(true) <quire-toc-end>\n");
        emitted_any_body = true;
    }

    emit_added_at(
        &mut out,
        AddedPagePosition::AfterContents,
        &mut emitted_any_body,
    );

    let printed_dividers = text
        .volume_openings(nodes, continued_containers)
        .map_or_else(HashSet::new, |openings| openings.divider_ids());
    let mut active_ancestors: Vec<(NodeId, &str)> = Vec::new();
    let mut prev_ended_with_plate = false;
    let mut printed_blocks = PrintedBlocks::default();
    let mut warnings = Vec::new();
    // The innermost container a recto running head names, recorded whenever it changes.
    let tracks_parts =
        l.running_headers && l.running_head_recto == RunningHeadRecto::PartAndChapter;
    let mut marked_part: Option<Option<&str>> = None;

    for (idx, node) in nodes.iter().enumerate() {
        let mut ancestors = text.dividers(node.id).to_vec();
        let is_self_container = text.opens_divider(node);
        let node_display_title = text.title(node);
        if is_self_container {
            ancestors.push((node.id, node_display_title));
        }

        // Emit half-title divider pages whenever we enter a new literary Volume / Part / Book.
        let mut common = 0usize;
        while common < active_ancestors.len()
            && common < ancestors.len()
            && active_ancestors[common].0 == ancestors[common].0
        {
            common += 1;
        }
        let mut just_emitted_divider = false;
        // A container continued from an earlier physical book gets no second divider page, only
        // an invisible outline entry so the TOC keeps its Volume > Chapter nesting. The entry
        // goes onto the next page this loop opens, so its TOC page number is not the TOC's own.
        let mut continued_headings = String::new();
        for (lvl_idx, (anc_id, title)) in ancestors.iter().enumerate().skip(common) {
            if !printed_dividers.contains(anc_id) {
                let _ = writeln!(
                    continued_headings,
                    "#place(hide[#heading(level: {}, outlined: true)[{}] <quire-part-heading-hidden>])",
                    lvl_idx + 1,
                    escape_typst_markup(title),
                );
                continue;
            }
            emit_divider_page(
                &mut out,
                *anc_id,
                title,
                lvl_idx + 1,
                emitted_any_body,
                l,
                prepared_assets,
                &std::mem::take(&mut continued_headings),
            );
            emitted_any_body = true;
            prev_ended_with_plate = false;
            just_emitted_divider = true;
            emit_added_at(
                &mut out,
                AddedPagePosition::AfterDivider { node_id: *anc_id },
                &mut emitted_any_body,
            );
        }
        let node_chapter_level = if emit_dividers {
            (ancestors.len() + 1).min(3)
        } else {
            1
        };
        let part = ancestors.last().map(|&(_, title)| title).or_else(|| {
            (!emit_dividers && idx == 0)
                .then(|| single_preview_ancestors.last().map(|(_, t)| t.as_str()))
                .flatten()
        });
        let is_part_intro =
            is_self_container || (!emit_dividers && idx == 0 && single_preview_is_part_intro);
        let mut prelude = continued_headings;
        if tracks_parts && marked_part != Some(part) {
            let value = part.map_or_else(
                || "none".to_string(),
                |t| format!("\"{}\"", escape_typst_string(t)),
            );
            let _ = writeln!(prelude, "#metadata({value}) <{PART_TITLE_LABEL}>");
            marked_part = Some(part);
        }
        if is_part_intro {
            prelude.push_str("#metadata(true) <quire-part-intro-start>\n");
        }
        active_ancestors = ancestors;
        let label = text.chapter_label(l, node);

        let is_slice_continuation = is_continuation_slice && idx == 0;
        let opener = if is_slice_continuation {
            None
        } else {
            render_opening(
                node,
                l,
                image_overrides,
                prepared_assets,
                &opening,
                &mut warnings,
            )
        };
        let starts_numbering_at =
            (anchor == ResolvedPageNumberAnchor::AtNode(node.id)).then_some(first_folio);
        prev_ended_with_plate = emit_chapter(
            &mut out,
            node,
            node_display_title,
            node_chapter_level,
            emitted_any_body,
            idx > 0 && !just_emitted_divider,
            prev_ended_with_plate,
            is_part_intro,
            is_slice_continuation,
            starts_numbering_at,
            l,
            prepared_assets,
            image_overrides,
            &prelude,
            &mut printed_blocks,
            opener,
            label.as_deref(),
        );
        if is_part_intro {
            out.push_str("#metadata(true) <quire-part-intro-end>\n");
        }
        emitted_any_body = true;
    }

    emit_added_at(
        &mut out,
        AddedPagePosition::BeforeEnd,
        &mut emitted_any_body,
    );

    if emit_dividers && l.include_end_page {
        emit_end_page(&mut out, work, book, emitted_any_body, prepared_assets);
    }

    VolumeSource {
        markup: out,
        warnings,
        blocks: printed_blocks,
    }
}

pub(super) fn emit_title_page(
    out: &mut String,
    work: &Work,
    book: &PhysicalBook,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) {
    let l = &book.layout;
    out.push_str("#metadata((kind: \"title-page\")) <quire-marker>\n");
    if let Some(pa) = page_artwork(l.title_page_asset.as_ref(), prepared_assets) {
        let (content, bleed) = format_page_art_content(pa, l, &l.title_page_framing);
        let _ = writeln!(
            out,
            "#metadata(true) <quire-plate>\n#quire-full-page-art([{content}], bleed: {bleed})\n",
        );
        return;
    }
    let stack = page_stack(
        ImageRole::TitlePageOrnament,
        &l.title_page_ornament,
        PageWords::of_title_page(work, book).parts(
            l,
            format!("#line(length: 34mm, stroke: {})", rule_stroke(l, 0.5)),
        ),
        l,
        prepared_assets,
    );
    // The words of a long title run on to further pages.
    let _ = writeln!(
        out,
        "#metadata(true) <quire-title-start>\n#{}\n#metadata(true) <quire-title-end>\n",
        centered(&stack),
    );
}

/// The full-page artwork `asset` prints on a page of its own. `None` also when it did not load,
/// because the page then falls back to its words.
pub(super) fn page_artwork<'a>(
    asset: Option<&AssetId>,
    prepared_assets: &'a HashMap<AssetId, PreparedAsset>,
) -> Option<&'a PreparedAsset> {
    prepared_assets.get(asset?)
}

/// The full-page artwork a divider page prints in place of its title.
pub(super) fn divider_artwork<'a>(
    layout: &LayoutSpec,
    node_id: NodeId,
    prepared_assets: &'a HashMap<AssetId, PreparedAsset>,
) -> Option<&'a PreparedAsset> {
    page_artwork(layout.divider_page_assets.get(&node_id), prepared_assets)
}

/// `page_prelude` is out-of-flow markup placed on the divider page (outline entries of
/// containers continued from an earlier physical book).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_divider_page(
    out: &mut String,
    node_id: NodeId,
    title: &str,
    heading_lvl: usize,
    after_preceding_content: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    page_prelude: &str,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    out.push_str("#metadata(true) <quire-divider-page>\n");
    out.push_str(page_prelude);
    let _ = writeln!(
        out,
        "#metadata((kind: \"divider-page\", id: {}, title: \"{}\")) <quire-marker>",
        node_id.0,
        escape_typst_string(title),
    );
    if let Some(pa) = divider_artwork(layout, node_id, prepared_assets) {
        let default_framing = PageArtworkFraming::default();
        let framing = layout
            .divider_page_framings
            .get(&node_id)
            .unwrap_or(&default_framing);
        let (content, bleed) = format_page_art_content(pa, layout, framing);
        let _ = writeln!(
            out,
            "#quire-full-page-art([{content}], bleed: {bleed}, extra: hide[#heading(level: {heading_lvl}, outlined: true)[{}] <quire-part-heading-hidden>])\n",
            escape_typst_markup(title),
        );
    } else {
        let _ = writeln!(
            out,
            "#heading(level: {heading_lvl})[{}] <quire-part-heading>\n",
            escape_typst_markup(title)
        );
    }
}

fn escape_typst_multiline(raw: &str) -> String {
    raw.split('\n')
        .map(escape_typst_markup)
        .collect::<Vec<_>>()
        .join(" \\\n    ")
}

/// Emits one user-added single-page binder insert with clean unnumbered binder styling
/// (or full-page artwork when `page.asset_id` is configured).
pub(super) fn emit_added_page(
    out: &mut String,
    page: &AddedPage,
    book_title: &str,
    after_preceding_content: bool,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) {
    if after_preceding_content {
        match page.starts_on {
            AddedPageStart::Recto => emit_recto_break(out),
            AddedPageStart::NextPage => {
                out.push_str("#pagebreak(weak: true)\n");
            }
        }
    }
    out.push_str("#metadata(true) <quire-added-page>\n");
    let _ = writeln!(
        out,
        "#metadata((kind: \"added-page\", added_id: \"{}\", title: \"{}\")) <quire-marker>",
        escape_typst_string(&page.id),
        escape_typst_string(&page.name),
    );
    let toc_extra = if page.list_in_contents && page.kind != AddedPageKind::BlankLeaf {
        format!(
            "hide[#heading(level: 1, outlined: true)[{}] <quire-part-heading-hidden>]",
            escape_typst_markup(&page.name)
        )
    } else {
        String::new()
    };

    if page.kind == AddedPageKind::BlankLeaf {
        // Explicit 2-page blank leaf (recto + verso), both marked unnumbered.
        out.push_str("#box[]\n#pagebreak()\n#metadata(true) <quire-added-page>\n#box[]\n");
        return;
    }

    if let Some(ref aid) = page.asset_id
        && let Some(pa) = prepared_assets.get(aid)
    {
        let (content, bleed) = format_page_art_content(pa, layout, &page.framing);
        out.push_str("#metadata(true) <quire-plate>\n");
        if toc_extra.is_empty() {
            let _ = writeln!(out, "#quire-full-page-art([{content}], bleed: {bleed})\n");
        } else {
            let _ = writeln!(
                out,
                "#quire-full-page-art([{content}], bleed: {bleed}, extra: {toc_extra})\n"
            );
        }
        return;
    }

    if !toc_extra.is_empty() {
        let _ = writeln!(out, "#place(top + left)[#{toc_extra}]");
    }

    let heading_opt = page
        .heading
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let text_opt = page
        .text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let source_opt = page
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match page.kind {
        AddedPageKind::HalfTitle => {
            let book_title_opt = Some(book_title.trim()).filter(|s| !s.is_empty());
            let title_str = heading_opt
                .or(text_opt)
                .or(book_title_opt)
                .unwrap_or(page.name.as_str());
            let _ = writeln!(
                out,
                r#"#block(width: 100%, height: 100%, breakable: false)[
  #v(28%)
  #align(center)[
    #set text(hyphenate: false)
    #set par(justify: false, first-line-indent: 0pt)
    #text(size: 14pt, tracking: 0.04em)[{title}]
  ]
]
"#,
                title = escape_typst_multiline(title_str),
            );
        }
        AddedPageKind::Dedication => {
            let head_markup = heading_opt
                .map(|h| {
                    format!(
                        "#text(size: 10pt, weight: \"semibold\")[{}]\n    #v(4mm)\n    ",
                        escape_typst_markup(h)
                    )
                })
                .unwrap_or_default();
            let body_markup = text_opt
                .map(|t| {
                    format!(
                        "#text(size: 10.5pt, style: \"italic\")[{}]",
                        escape_typst_multiline(t)
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                r#"#block(width: 100%, height: 100%, breakable: false)[
  #v(28%)
  #align(center)[
    #set text(hyphenate: false)
    #set par(justify: false, first-line-indent: 0pt)
    {head_markup}{body_markup}
  ]
]
"#,
            );
        }
        AddedPageKind::Epigraph => {
            let quote_markup = text_opt
                .or(heading_opt)
                .map(|t| {
                    format!(
                        "#text(size: 10pt, style: \"italic\")[{}]",
                        escape_typst_multiline(t)
                    )
                })
                .unwrap_or_default();
            let source_markup = source_opt
                .map(|s| {
                    format!(
                        "\n    #v(3mm)\n    #align(right)[#text(size: 9pt)[{}]]",
                        escape_typst_markup(s)
                    )
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                r#"#block(width: 100%, height: 100%, breakable: false)[
  #v(28%)
  #align(right)[
    #box(width: 78%)[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      {quote_markup}{source_markup}
    ]
  ]
]
"#,
            );
        }
        AddedPageKind::Credits => {
            let head_markup = heading_opt
                .map(|h| {
                    format!(
                        "#text(size: 9pt, weight: \"semibold\")[{}]\n    #v(3mm)\n    ",
                        escape_typst_markup(h)
                    )
                })
                .unwrap_or_default();
            let body_markup = text_opt
                .map(|t| format!("#text(size: 8.5pt)[{}]", escape_typst_multiline(t)))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                r#"#block(width: 100%, height: 100%, breakable: false)[
  #align(bottom + left)[
    #set text(hyphenate: false)
    #set par(justify: false, first-line-indent: 0pt, leading: 3.5pt)
    {head_markup}{body_markup}
  ]
]
"#,
            );
        }
        AddedPageKind::BlankLeaf => unreachable!(),
    }
}

pub(super) fn emit_end_page(
    out: &mut String,
    work: &Work,
    book: &PhysicalBook,
    after_preceding_content: bool,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
) {
    if after_preceding_content {
        emit_recto_break(out);
    }
    let end_title = resolve_end_page_lines_for_work(work, book).title;
    out.push_str("#metadata(true) <quire-divider-page>\n");
    let _ = writeln!(
        out,
        "#metadata((kind: \"end-page\", title: \"{}\")) <quire-marker>",
        escape_typst_string(&end_title),
    );
    let l = &book.layout;
    if let Some(pa) = page_artwork(l.end_page_asset.as_ref(), prepared_assets) {
        let (content, bleed) = format_page_art_content(pa, l, &l.end_page_framing);
        let _ = writeln!(out, "#quire-full-page-art([{content}], bleed: {bleed})\n",);
        return;
    }
    let stack = page_stack(
        ImageRole::EndPageOrnament,
        &l.end_page_ornament,
        PageWords::of_end_page(work, book).parts(
            l,
            format!("#line(length: 28mm, stroke: {})", rule_stroke(l, 0.45)),
        ),
        l,
        prepared_assets,
    );
    let _ = writeln!(out, "#{}\n", centered_page(&stack));
}

fn emit_recto_break(out: &mut String) {
    out.push_str("#metadata(\"start\") <quire-bg>\n");
    out.push_str("#pagebreak(to: \"odd\", weak: true)\n");
    out.push_str("#metadata(\"end\") <quire-bg>\n");
}

fn emit_toc(
    out: &mut String,
    toc: &crate::model::TocConfig,
    toc_title: &str,
    has_containers: bool,
    omit_all_pages: bool,
    has_num_start_anchor: bool,
) {
    let title = escape_typst_markup(toc_title);
    let depth = toc.depth.clamp(1, 3);
    let bold_l1 = if has_containers && depth >= 2 {
        "  #show outline.entry.where(level: 1): set text(weight: \"bold\")\n"
    } else {
        ""
    };
    // Custom outline.entry show rules avoid Typst's built-in `it.inner()`, which injects
    // U+2060 (Word Joiner) before every page number and U+202B/U+202C bidi controls in RTL
    // into the PDF text layer. A 2-column `(1fr, auto)` grid isolates body and page number
    // across LTR/RTL and multi-line wrapping without invisible formatting characters.
    let dotted_grid = "grid(columns: (1fr, auto), column-gutter: 0.35em, align: (start + bottom, end + bottom), [#it.body()#h(0.25em, weak: true)#box(width: 1fr, it.fill)], it.page())";
    let clean_grid = "grid(columns: (1fr, auto), column-gutter: 0.8em, align: (start + bottom, end + bottom), it.body(), it.page())";
    let wrap_entry = |grid: &str| {
        if omit_all_pages {
            "  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), it.body()))\n"
                .to_string()
        } else if has_num_start_anchor {
            format!(
                "  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), if quire-before-num-start(it.element.location().page()) {{ it.body() }} else {{ {grid} }}))\n"
            )
        } else {
            format!(
                "  #show outline.entry: it => link(it.element.location(), it.indented(it.prefix(), {grid}))\n"
            )
        }
    };
    let dotted_entry = wrap_entry(dotted_grid);
    let clean_entry = wrap_entry(clean_grid);
    match toc.style {
        TocStyle::Classic => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}{dotted_entry}  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Clean => {
            let _ = writeln!(
                out,
                "#[\n  #set par(first-line-indent: 0pt, justify: false)\n{bold_l1}{clean_entry}  #outline(title: [{title}], depth: {depth}, indent: 1.2em)\n]\n"
            );
        }
        TocStyle::Compact => {
            let _ = writeln!(
                out,
                "#[\n  #set text(size: 8.8pt)\n  #set par(first-line-indent: 0pt, justify: false, leading: 2.2pt, spacing: 2.4pt)\n{bold_l1}{dotted_entry}  #outline(title: [{title}], depth: {depth}, indent: 0.9em)\n]\n"
            );
        }
    }
}

fn build_header_snippet(
    l: &LayoutSpec,
    header_left: &str,
    book_title: &str,
    continuation_recto_title: Option<&str>,
    zero_heading_tracking: bool,
    small_caps: SmallCaps,
    has_num_start_anchor: bool,
) -> String {
    let left_txt = escape_typst_markup(header_left);
    let right_txt = escape_typst_markup(book_title);
    let chapter_fallback_txt = escape_typst_markup(continuation_recto_title.unwrap_or(book_title));
    let rtl_pages = l.page_direction == PageDirection::Rtl;
    let rtl_text = l.text_direction == TextDirection::Rtl;

    // Physical outer alignment (always keyed to physical `pg = here().page()`, never `counter(page)`,
    // so starting a recto chapter on an even folio or starting on a verso never swaps outer/inner).
    // - Left-bound (`ltr`): even pages have outer = left, odd pages have outer = right.
    // - Right-bound (`rtl`): even pages have outer = right, odd pages have outer = left.
    let (even_outer, odd_outer) = if rtl_pages {
        ("right", "left")
    } else {
        ("left", "right")
    };
    let (even_inner, odd_inner) = if rtl_pages {
        ("left", "right")
    } else {
        ("right", "left")
    };

    let size = BOUNDS
        .layout
        .running_head_size_pt
        .clamp(l.running_head_size_pt);
    let folio_size = BOUNDS
        .layout
        .page_number_size_pt
        .clamp(l.page_number_size_pt);
    let before_guard = if has_num_start_anchor {
        "if quire-before-num-start(pg) { return }\n    "
    } else {
        ""
    };
    if !l.running_headers {
        return if l.page_number_position == PageNumberPosition::TopOuter {
            format!(
                "{before_guard}set text(size: {folio_size}pt)\n    if calc.even(pg) {{ align({even_outer})[#quire-folio(p)] }} else {{ align({odd_outer})[#quire-folio(p)] }}"
            )
        } else {
            String::new()
        };
    }

    // The head text takes the style; the folio beside it keeps plain ink at its own size.
    let mut style = Vec::new();
    if l.running_head_italic {
        style.push("style: \"italic\"".to_string());
    }
    let tracking_em = l
        .running_head_tracking_em
        .clamp(RUNNING_HEAD_TRACKING_MIN_EM, RUNNING_HEAD_TRACKING_MAX_EM);
    if !zero_heading_tracking && tracking_em > 0.0 {
        style.push(format!("tracking: {tracking_em}em"));
    }
    if let Some(paint) = accent_paint(l, l.accent_targets.running_head) {
        style.push(format!("fill: {paint}"));
    }
    let render_fn = format!(
        "(s => text({})[#{}])",
        style.join(", "),
        case_expr(l.running_head_case, small_caps, "s")
    );
    let head = |body: &str| format!("quire-fit-head({render_fn}, {body})");
    let verso = head(&format!("[{left_txt}]"));
    let recto = head("title");
    let recto_title = match l.running_head_recto {
        RunningHeadRecto::Book => format!("let title = [{right_txt}]"),
        RunningHeadRecto::Chapter => format!(
            "let (ch, _) = quire-page-boundary(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)), pg)
      let title = if ch != none {{ ch.body }} else {{ [{chapter_fallback_txt}] }}"
        ),
        RunningHeadRecto::PartAndChapter => format!(
            "let (ch, _) = quire-page-boundary(selector(<quire-chapter-heading>).or(selector(<quire-chapter-heading-flow>)), pg)
      let (part, _) = quire-page-boundary(<{PART_TITLE_LABEL}>, pg)
      let title = if ch == none {{ [{chapter_fallback_txt}] }} else if part == none or part.value == none {{ ch.body }} else {{ [#part.value · #ch.body] }}"
        ),
    };
    // A part introduction has no chapter heading. A lookup there would find the previous chapter.
    let suppress_part_intro_guard = if l.running_head_recto != RunningHeadRecto::Book {
        if l.page_number_position == PageNumberPosition::TopOuter {
            if has_num_start_anchor {
                format!(
                    "if quire-is-part-intro-page(pg) {{ if not quire-before-num-start(pg) {{ set text(size: {folio_size}pt); if calc.even(pg) {{ align({even_outer})[#quire-folio(p)] }} else {{ align({odd_outer})[#quire-folio(p)] }} }}; return }}\n    "
                )
            } else {
                format!(
                    "if quire-is-part-intro-page(pg) {{ set text(size: {folio_size}pt); if calc.even(pg) {{ align({even_outer})[#quire-folio(p)] }} else {{ align({odd_outer})[#quire-folio(p)] }}; return }}\n    "
                )
            }
        } else {
            "if quire-is-part-intro-page(pg) { return }\n    ".to_string()
        }
    } else {
        String::new()
    };

    if l.page_number_position == PageNumberPosition::TopOuter {
        // In Typst, `grid` places column 0 on the start edge (left in LTR text, right in RTL text).
        let folio_cell = format!("text(size: {folio_size}pt)[#quire-folio(p)]");
        let even_folio_first = (even_outer == "left") != rtl_text;
        let odd_folio_first = (odd_outer == "left") != rtl_text;
        let even_row = if even_folio_first {
            format!(
                "grid(columns: (auto, 1fr), align: bottom, {folio_cell}, align({even_inner})[#{verso}])"
            )
        } else {
            format!(
                "grid(columns: (1fr, auto), align: bottom, align({even_inner})[#{verso}], {folio_cell})"
            )
        };
        let odd_row = if odd_folio_first {
            format!(
                "grid(columns: (auto, 1fr), align: bottom, {folio_cell}, align({odd_inner})[#{recto}])"
            )
        } else {
            format!(
                "grid(columns: (1fr, auto), align: bottom, align({odd_inner})[#{recto}], {folio_cell})"
            )
        };
        if has_num_start_anchor {
            format!(
                r#"{suppress_part_intro_guard}set text(size: {size}pt)
    let show-folio = not quire-before-num-start(pg)
    if calc.even(pg) {{
      if show-folio {{ {even_row} }} else {{ align({even_outer})[#{verso}] }}
    }} else {{
      {recto_title}
      if show-folio {{ {odd_row} }} else {{ align({odd_outer})[#{recto}] }}
    }}"#
            )
        } else {
            format!(
                r#"{suppress_part_intro_guard}set text(size: {size}pt)
    if calc.even(pg) {{
      {even_row}
    }} else {{
      {recto_title}
      {odd_row}
    }}"#
            )
        }
    } else {
        format!(
            r#"{suppress_part_intro_guard}set text(size: {size}pt)
    if calc.even(pg) {{
      align({even_outer})[#{verso}]
    }} else {{
      {recto_title}
      align({odd_outer})[#{recto}]
    }}"#
        )
    }
}

pub(super) fn build_footer_snippet(l: &LayoutSpec, has_num_start_anchor: bool) -> String {
    let (even_outer, odd_outer) = if l.page_direction == PageDirection::Rtl {
        ("right", "left")
    } else {
        ("left", "right")
    };
    let folio_size = BOUNDS
        .layout
        .page_number_size_pt
        .clamp(l.page_number_size_pt);
    let before_guard = if has_num_start_anchor {
        "if quire-before-num-start(pg) { return }\n    "
    } else {
        ""
    };
    match l.page_number_position {
        PageNumberPosition::None => String::new(),
        PageNumberPosition::BottomCenter => {
            format!(
                "{before_guard}set text(size: {folio_size}pt)\n    align(center)[#quire-folio(p)]"
            )
        }
        PageNumberPosition::BottomOuter => format!(
            "{before_guard}set text(size: {folio_size}pt)\n    if calc.even(pg) {{ align({even_outer})[#quire-folio(p)] }} else {{ align({odd_outer})[#quire-folio(p)] }}"
        ),
        PageNumberPosition::TopOuter => {
            format!(
                "{before_guard}if not quire-footer-only-page(pg) {{ return }}\n    set text(size: {folio_size}pt)\n    align(center)[#quire-folio(p)]"
            )
        }
    }
}

fn build_heading_rules(
    l: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    heading_font_expr: Option<&str>,
    zero_heading_tracking: bool,
    small_caps: SmallCaps,
) -> String {
    // Disambiguate Part/Volume/Book divider pages (`<quire-part-heading>`) from fresh-page
    // chapter headings (`<quire-chapter-heading>`) and mid-page same_page continuation headings
    // (`<quire-chapter-heading-flow>`). Folding `chapter_top_space_mm` into the fresh-page heading
    // block's top inset with `sticky: false` prevents a tall unbreakable opening illustration from
    // pushing the chapter heading off its odd recto page while leaving a blank `#v(...)` behind.
    let top_sink = l.chapter_top_space_mm.max(0.0);
    let font_arg = heading_font_expr
        .map(|expr| format!("font: {expr}, "))
        .unwrap_or_default();
    let ornament = l
        .heading_ornament()
        .and_then(|orn| PrintedOrnament::new(orn, l, prepared_assets));

    let align_kw = match l.chapter_heading_style {
        ChapterHeadingStyle::Left => "start",
        ChapterHeadingStyle::Centered | ChapterHeadingStyle::Ornamental => "center",
    };
    let below_mm = l
        .chapter_after_space_mm
        .clamp(CHAPTER_AFTER_SPACE_MIN_MM, CHAPTER_AFTER_SPACE_MAX_MM);
    let gap_mm = heading_gap_mm(l);
    let weight = match l.chapter_heading_style {
        ChapterHeadingStyle::Left => "semibold",
        ChapterHeadingStyle::Centered | ChapterHeadingStyle::Ornamental => "regular",
    };
    let tracking = |em: f64| {
        if zero_heading_tracking || em <= 0.0 {
            "0pt".to_string()
        } else {
            format!("{em}em")
        }
    };
    let title_size = heading_title_size_pt(l);
    let title_tracking_em = l
        .chapter_title_tracking_em
        .clamp(CHAPTER_TITLE_TRACKING_MIN_EM, CHAPTER_TITLE_TRACKING_MAX_EM);
    let chapter_tracking = tracking(title_tracking_em);
    let part_tracking = tracking(0.06);
    let toc_tracking = tracking(0.04);
    let heading_fill = fill_arg(l, l.accent_targets.headings);

    let title_elem = format!(
        "#text({font_arg}size: {title_size}pt, weight: \"{weight}\", tracking: {chapter_tracking}{heading_fill})[#{}]",
        case_expr(l.chapter_title_case, small_caps, "it.body")
    );
    // A derived label rides on the heading's `supplement`, which outlines and running heads never
    // print; chapters without one carry `supplement: none`, which reads back as empty content.
    let label_elem = (l.chapter_label_mode != ChapterLabelMode::None).then(|| {
        let label_size = (title_size * 0.52).clamp(8.0, 11.0);
        let label_case = match l.chapter_title_case {
            TextCase::SmallCaps => TextCase::SmallCaps,
            TextCase::AsWritten | TextCase::Uppercase => TextCase::Uppercase,
        };
        format!(
            "#if it.supplement != [] [#text({font_arg}size: {label_size:.2}pt, tracking: {}{heading_fill})[#{}]\n        #v({gap_mm}mm)]",
            tracking((title_tracking_em + 0.12).min(CHAPTER_TITLE_TRACKING_MAX_EM)),
            case_expr(label_case, small_caps, "it.supplement")
        )
    });
    let show_ornamental_rule = heading_prints_rule(l, ornament.as_ref().map(|orn| orn.position));
    let aligned_content = title_stack(
        align_kw,
        gap_mm,
        ornament.as_ref(),
        TitleParts {
            label: label_elem,
            title: title_elem,
            rule: show_ornamental_rule
                .then(|| format!("#line(length: 28mm, stroke: {})", rule_stroke(l, 0.45))),
            after: None,
        },
    );

    let chapter_inner = |is_flow: bool| -> String {
        let sticky = if is_flow { "true" } else { "false" };
        let breakable_part = if is_flow { ", breakable: false" } else { "" };
        let inset_part = if !is_flow && top_sink > 0.01 {
            format!(", inset: (top: {top_sink:.2}mm)")
        } else {
            String::new()
        };
        format!(
            r#"block(above: 0pt, below: {below_mm}mm, width: 100%, sticky: {sticky}{breakable_part}{inset_part})[
      #set text(hyphenate: false)
      #set par(justify: false, first-line-indent: 0pt)
      {aligned_content}
    ]"#
        )
    };
    let chapter_fresh = chapter_inner(false);
    let chapter_flow = chapter_inner(true);
    let divider_page = centered_page(&page_stack(
        ImageRole::DividerOrnament,
        &l.divider_ornament,
        TitleParts {
            rule: Some(format!(
                "#line(length: 34mm, stroke: {})",
                rule_stroke(l, 0.5)
            )),
            title: format!(
                "#text({font_arg}size: sz, weight: \"regular\", tracking: {part_tracking}{heading_fill})[#it.body]"
            ),
            ..TitleParts::default()
        },
        l,
        prepared_assets,
    ));

    let mut rules = format!(
        r#"#show heading.where(outlined: true): it => {{
  if it.has("label") and it.label == <quire-part-heading-hidden> {{
    box(width: 0pt, height: 0pt)[]
  }} else if it.has("label") and it.label == <quire-part-heading> {{
    let sz = if it.level == 1 {{ {outer_divider_size}pt }} else {{ {inner_divider_size}pt }}
    {divider_page}
  }} else if it.has("label") and it.label == <quire-chapter-heading-flow> {{
    {chapter_flow}
  }} else {{
    {chapter_fresh}
  }}
}}
#show heading.where(level: 1, outlined: false): it => block(above: 0pt, below: 8mm, width: 100%, sticky: true)[
  #set text(hyphenate: false)
  #set par(justify: false, first-line-indent: 0pt)
  #align(center)[#text({font_arg}size: 15pt, weight: "regular", tracking: {toc_tracking}{heading_fill})[#it.body]]
]
"#,
        outer_divider_size = divider_title_size_pt(1),
        inner_divider_size = divider_title_size_pt(2),
    );

    // In-chapter subheadings (always sticky so headings never strand alone at page bottom).
    for sub in 2..=6 {
        let sz = if sub <= 2 { "11.5pt" } else { "10.5pt" };
        let _ = writeln!(
            rules,
            r#"#show heading.where(level: {sub}, outlined: false): it => block(above: 5mm, below: 2.5mm, width: 100%, sticky: true)[
  #set par(justify: false, first-line-indent: 0pt)
  #text(size: {sz}, weight: "semibold")[#it.body]
]"#
        );
    }

    rules
}

fn finish_plate_before_content(out: &mut String, after_plate: &mut bool) {
    if *after_plate {
        out.push_str("#pagebreak(weak: true)\n");
        *after_plate = false;
    }
}

/// `page_prelude` is out-of-flow markup placed where the chapter opens (outline entries of
/// containers continued from an earlier physical book). Returns `true` when the chapter's last
/// rendered element is a `FullPagePlate`, so a trailing `#pagebreak(weak: true)` is deferred
/// instead of stranding `#metadata("chapter-end")` and `<quire-bg>` on a blank verso page.
#[allow(clippy::too_many_arguments)]
fn emit_chapter(
    out: &mut String,
    node: &LiteraryNode,
    display_title: &str,
    chapter_level: usize,
    after_preceding_content: bool,
    same_page_continuation: bool,
    prev_ended_with_plate: bool,
    suppress_heading: bool,
    is_continuation_slice: bool,
    starts_numbering_at: Option<usize>,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    page_prelude: &str,
    printed_blocks: &mut PrintedBlocks,
    opener: Option<(usize, String)>,
    label: Option<&str>,
) -> bool {
    let starts_fresh_page = match layout.chapter_start {
        ChapterStart::Recto => {
            if after_preceding_content {
                emit_recto_break(out);
            }
            true
        }
        ChapterStart::NextPage => {
            if after_preceding_content {
                out.push_str("#pagebreak(weak: true)\n");
            }
            true
        }
        ChapterStart::SamePage => {
            if after_preceding_content && !same_page_continuation {
                emit_recto_break(out);
                true
            } else if same_page_continuation
                && (prev_ended_with_plate || starts_numbering_at.is_some())
            {
                out.push_str("#pagebreak(weak: true)\n");
                true
            } else if same_page_continuation {
                // Typst attaches pending metadata to the next frame. Anchor the preceding
                // chapter and part-intro ends here before a sticky heading can move them.
                let _ = writeln!(
                    out,
                    "#place[]\n#v({:.2}mm, weak: true)",
                    effective_chapter_break_space_mm(layout)
                );
                false
            } else {
                true
            }
        }
    };

    if let Some(first_num) = starts_numbering_at {
        out.push_str("#metadata(true) <quire-num-start>\n");
        let _ = writeln!(out, "#counter(page).update({first_num})");
    }

    out.push_str(page_prelude);

    let override_cfg = layout.chapter_overrides.get(&node.id);
    let eff_par_gap = chapter_par_gap(layout, node.id);
    let has_override = override_cfg
        .map(|o| o.leading_delta_pt.abs() > 1e-6 || o.tracking_em.abs() > 1e-6)
        .unwrap_or(false);

    if has_override {
        out.push_str("#[\n");
        if let Some(ov) = override_cfg {
            if ov.leading_delta_pt.abs() > 1e-6 {
                let _ = writeln!(
                    out,
                    "#set par(leading: {eff_par_gap:.3}pt, spacing: {eff_par_gap:.3}pt)"
                );
            }
            if ov.tracking_em.abs() > 1e-6 {
                let _ = writeln!(out, "#set text(tracking: {:.4}em)", ov.tracking_em);
            }
        }
    }

    if !is_continuation_slice {
        let _ = writeln!(
            out,
            "#metadata((kind: \"chapter-start\", id: {})) <quire-marker>",
            node.id.0
        );
    }
    if !suppress_heading && !is_continuation_slice {
        let heading_label = if starts_fresh_page {
            "<quire-chapter-heading>"
        } else {
            "<quire-chapter-heading-flow>"
        };
        let supplement = if layout.chapter_label_mode == ChapterLabelMode::None {
            String::new()
        } else {
            label.map_or_else(
                || ", supplement: none".to_string(),
                |text| format!(", supplement: [{}]", escape_typst_markup(text)),
            )
        };
        let _ = writeln!(
            out,
            "#heading(level: {chapter_level}{supplement})[{}] {heading_label}\n",
            escape_typst_markup(display_title)
        );
    }

    let kwn_set = layout.keep_with_next_blocks.get(&node.id);
    let mut suppress_next_indent = !is_continuation_slice;
    let mut after_plate = false;
    let mut bi = 0usize;
    while bi < node.blocks.len() {
        let start = out.len();
        let block = &node.blocks[bi];
        let keep_with_next = kwn_set.is_some_and(|s| s.contains(&bi));
        if let Some((index, markup)) = &opener
            && bi == *index
        {
            finish_plate_before_content(out, &mut after_plate);
            if keep_with_next {
                let breakable = block.word_count() > 40;
                let _ = writeln!(
                    out,
                    "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                );
            }
            out.push_str(markup);
            if keep_with_next {
                out.push_str("]\n\n");
            }
            suppress_next_indent = false;
            printed_blocks.record(start..out.len(), block, node.id, bi);
            bi += 1;
            continue;
        }

        if let Block::Image { asset_id, alt, .. } = block {
            let spec = image_overrides
                .get(asset_id)
                .unwrap_or(ImageSpec::default_ref());
            let (printed, consumed_caption) =
                spec.printed_caption_at(node.id, &[], &node.blocks, bi);
            // A consumed caption prints inside the image block, so a keep-with-next flag set on
            // the caption paragraph belongs to that block too.
            let sticky = keep_with_next
                || (consumed_caption && kwn_set.is_some_and(|s| s.contains(&(bi + 1))));
            let renders_plate = spec.placement == ImagePlacement::FullPagePlate
                && prepared_assets.contains_key(asset_id);
            if spec.placement != ImagePlacement::Hidden && !renders_plate {
                finish_plate_before_content(out, &mut after_plate);
            }
            if emit_image_block(
                out,
                asset_id,
                &ImageSpec::occurrence_key(node.id, bi),
                alt,
                printed,
                spec,
                layout,
                prepared_assets,
                sticky,
            ) {
                after_plate = true;
            }
            if spec.placement != ImagePlacement::Hidden {
                suppress_next_indent = false;
            }
            bi += if consumed_caption { 2 } else { 1 };
            continue;
        }

        match block {
            Block::Paragraph {
                content: inlines,
                align,
            } => {
                if !inlines_have_visible_content(inlines) {
                    bi += 1;
                    continue;
                }
                finish_plate_before_content(out, &mut after_plate);
                if align.is_none() && is_verse_paragraph(inlines) {
                    emit_line_block(
                        out,
                        inlines,
                        LineSet::Verse,
                        layout,
                        eff_par_gap,
                        keep_with_next,
                        follows_verse_paragraph(&node.blocks, bi),
                        0,
                    );
                    printed_blocks.verse_paragraphs += 1;
                } else if keep_with_next {
                    let breakable = block.word_count() > 40;
                    let _ = writeln!(
                        out,
                        "#block(sticky: true, breakable: {breakable}, width: 100%, above: {eff_par_gap:.3}pt, below: {eff_par_gap:.3}pt)["
                    );
                    emit_paragraph(out, inlines, *align, suppress_next_indent);
                    out.push_str("]\n\n");
                } else {
                    emit_paragraph(out, inlines, *align, suppress_next_indent);
                }
                suppress_next_indent = false;
            }
            Block::Preformatted { content, .. } => {
                if has_preformatted_text(content) {
                    finish_plate_before_content(out, &mut after_plate);
                    emit_line_block(
                        out,
                        content,
                        LineSet::Preformatted,
                        layout,
                        eff_par_gap,
                        keep_with_next,
                        false,
                        0,
                    );
                    suppress_next_indent = false;
                }
            }
            Block::Heading {
                level,
                content,
                align,
            } => {
                if !inlines_have_visible_content(content) {
                    bi += 1;
                    continue;
                }
                finish_plate_before_content(out, &mut after_plate);
                emit_heading(out, *level, content, *align, chapter_level);
                suppress_next_indent = true;
            }
            Block::SceneBreak => {
                finish_plate_before_content(out, &mut after_plate);
                emit_scene_break(out, layout, prepared_assets, keep_with_next);
                suppress_next_indent = true;
            }
            Block::BlockQuote(inner) => {
                let mut open_pads = 0usize;
                emit_blockquote_blocks(
                    out,
                    node.id,
                    &[bi],
                    inner,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                    &mut open_pads,
                    1,
                    &mut after_plate,
                    printed_blocks,
                );
                close_quote_pads(out, &mut open_pads, 0);
                suppress_next_indent = false;
            }
            Block::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                if !items.is_empty() {
                    finish_plate_before_content(out, &mut after_plate);
                    emit_list(out, *ordered, items, *start, *list_style);
                    suppress_next_indent = false;
                }
            }
            Block::Table { headers, rows } => {
                if !headers.is_empty() || !rows.is_empty() {
                    finish_plate_before_content(out, &mut after_plate);
                    emit_table(out, headers, rows);
                    suppress_next_indent = false;
                }
            }
            Block::Image { .. } => unreachable!("handled above"),
        }
        printed_blocks.record(start..out.len(), block, node.id, bi);
        bi += 1;
    }

    let _ = writeln!(
        out,
        "#metadata((kind: \"chapter-end\", id: {})) <quire-marker>\n",
        node.id.0
    );

    if has_override {
        out.push_str("]\n");
    }
    after_plate
}

fn inlines_have_visible_content(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => has_visible_text(t),
        Inline::LineBreak => false,
        Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
            inlines_have_visible_content(ch)
        }
        Inline::Ruby { base, annotation } => has_visible_text(base) || has_visible_text(annotation),
    })
}

fn typst_align_keyword(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn emit_heading(
    out: &mut String,
    level: u8,
    content: &[Inline],
    align: Option<TextAlign>,
    chapter_level: usize,
) {
    let sub_lvl = (chapter_level + usize::from(level.saturating_sub(1).max(1))).min(5);
    let mut h_rendered = String::new();
    emit_inlines(&mut h_rendered, content);
    if let Some(a) = align {
        let kw = typst_align_keyword(a);
        let _ = writeln!(
            out,
            "#[#set align({kw})\n#heading(level: {sub_lvl}, outlined: false)[{h_rendered}]]\n"
        );
    } else {
        let _ = writeln!(
            out,
            "#heading(level: {sub_lvl}, outlined: false)[{h_rendered}]\n"
        );
    }
}

fn emit_paragraph(
    out: &mut String,
    inlines: &[Inline],
    align: Option<TextAlign>,
    suppress_indent: bool,
) {
    let mut rendered = String::new();
    emit_inlines(&mut rendered, inlines);
    if let Some(a) = align {
        let kw = typst_align_keyword(a);
        let _ = writeln!(
            out,
            "#[#set align({kw})\n#par(justify: false, first-line-indent: 0pt)[{rendered}]]\n"
        );
    } else if suppress_indent {
        let _ = writeln!(out, "#par(first-line-indent: 0pt)[{rendered}]\n");
    } else {
        out.push_str(&rendered);
        out.push_str("\n\n");
    }
}

/// Each fragment of a split code block retains its label.
pub(super) const CODE_BLOCK_LABEL: &str = "quire-code";

/// Typst binding the preamble defines for the monospace font stack when `monospace_font` is set.
const MONOSPACE_FONT_BINDING: &str = "quire-monospace-font";

/// The space available to tighten the book's default line boxes before they touch.
pub(crate) fn body_leading_gap_pt(layout: &LayoutSpec) -> f64 {
    (layout.leading_pt - layout.font_size_pt).max(0.0)
}

/// The requested and effective baseline pitches. A line box occupies one em even at solid leading.
pub(super) fn chapter_leading_pt(layout: &LayoutSpec, node_id: NodeId) -> (f64, f64) {
    let delta = layout
        .chapter_overrides
        .get(&node_id)
        .map_or(0.0, |o| o.leading_delta_pt);
    let requested = layout.leading_pt + delta;
    (requested, requested.max(layout.font_size_pt))
}

fn chapter_par_gap(layout: &LayoutSpec, node_id: NodeId) -> f64 {
    let (_, effective) = chapter_leading_pt(layout, node_id);
    effective - layout.font_size_pt
}

fn has_preformatted_text(content: &[Inline]) -> bool {
    content.iter().any(|i| !matches!(i, Inline::LineBreak))
}

/// Whether the block at `idx` is the second or a later stanza: the nearest block before it in
/// the same container that prints anything is a verse paragraph too.
fn follows_verse_paragraph(blocks: &[Block], idx: usize) -> bool {
    blocks[..idx]
        .iter()
        .rev()
        .find(|b| {
            !matches!(b, Block::Paragraph { content, .. } if !inlines_have_visible_content(content))
        })
        .is_some_and(|b| {
            matches!(b, Block::Paragraph { content, align: None } if is_verse_paragraph(content))
        })
}

/// How a line-structured block is set. Both kinds print each source line as its own paragraph
/// with no first-line indent, no justification, no hyphenation, and a hanging indent that marks
/// turnovers only.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LineSet {
    /// Preformatted text: every space keeps its width and no ligature joins two characters, so
    /// columns stay aligned; with about half a line of extra space above and below. A monospace
    /// font sets it a little smaller, since monospace faces run wide; the body font sets it at body
    /// size.
    Preformatted,
    /// A short-lined paragraph (`model::is_verse_paragraph`): leading spaces keep their width,
    /// body font and size, ordinary paragraph spacing.
    Verse,
}

#[allow(clippy::too_many_arguments)]
fn emit_line_block(
    out: &mut String,
    content: &[Inline],
    kind: LineSet,
    layout: &LayoutSpec,
    par_gap: f64,
    sticky: bool,
    stanza_break: bool,
    quote_depth: usize,
) {
    let (separation, text_rule, hanging) = match kind {
        LineSet::Preformatted => {
            let font = if layout.monospace_font().is_some() {
                format!("font: {MONOSPACE_FONT_BINDING}, size: {MONOSPACE_SIZE_EM}em, ")
            } else {
                String::new()
            };
            (
                par_gap + layout.leading_pt * 0.5,
                format!("#set text({font}hyphenate: false, ligatures: false)"),
                "2em",
            )
        }
        LineSet::Verse => (par_gap, "#set text(hyphenate: false)".to_string(), "1em"),
    };
    let keep_inner_runs = kind == LineSet::Preformatted;
    let column_pt = line_column_pt(layout, quote_depth);
    // A code run with more characters than a turnover line holds at one em each may be wider
    // than any line, so Typst measures it (see `CODE_FIT_BINDING`).
    let size_em = if layout.monospace_font().is_some() {
        MONOSPACE_SIZE_EM
    } else {
        1.0
    };
    let code_em_pt = size_em * layout.font_size_pt;
    let fit_check_chars = ((column_pt - 2.0 * code_em_pt) / code_em_pt).floor() as usize;
    let mut checks_fit = false;
    // Blank lines at the edges would print as empty lines above or below the block; a break
    // that ends a line of verse (a trailing `<br/>`) is not a line of its own.
    let mut lines = String::new();
    let mut indented_turnovers = false;
    for line in trim_blank_edge_lines(split_inline_lines(content)) {
        let mut spaced = space_preserving_line(&line, keep_inner_runs);
        let indent = take_line_indent(&mut spaced);
        let mut rendered = String::new();
        let (unbroken_exprs, lead_expr, lead_piece_expr) = match kind {
            LineSet::Preformatted => {
                let code_line = emit_code_inlines(&mut rendered, &spaced, fit_check_chars);
                checks_fit |= code_line.checks_fit;
                (
                    code_line.unbroken_exprs,
                    code_line.lead_expr,
                    code_line.lead_piece_expr,
                )
            }
            LineSet::Verse => {
                emit_inlines(&mut rendered, &spaced);
                let lead = first_verse_lead_word(&spaced)
                    .map(|w| format!("\"{}\"", escape_typst_string(&w)));
                (Vec::new(), lead, None)
            }
        };
        if !indent.is_empty() {
            rendered = if rendered.is_empty() {
                escape_typst_markup_no_wrap(&indent)
            } else {
                indented_turnovers = true;
                let mut extra = String::new();
                if !unbroken_exprs.is_empty() {
                    let _ = write!(extra, ", unbroken: ({},)", unbroken_exprs.join(", "));
                }
                if let Some(ref lead) = lead_expr {
                    let _ = write!(extra, ", lead: {lead}");
                }
                if let Some(ref piece) = lead_piece_expr {
                    let _ = write!(extra, ", lead-piece: {piece}");
                }
                format!("#{TURNOVER_BINDING}(\"{indent}\"{extra})[{rendered}]")
            };
        }
        if rendered.is_empty() {
            // A blank line keeps its height.
            rendered.push('~');
        }
        lines.push_str(&rendered);
        lines.push_str("\n\n");
    }

    // Adjacent blocks keep the larger of their gaps, so one more line above a stanza that
    // follows a stanza prints a blank line between them.
    let above = if stanza_break {
        separation + layout.leading_pt
    } else {
        separation
    };
    let sticky = if sticky { ", sticky: true" } else { "" };
    let _ = writeln!(
        out,
        "#block(above: {above:.3}pt, below: {separation:.3}pt, breakable: true{sticky})[{text_rule}\n#set par(first-line-indent: 0pt, justify: false, hanging-indent: {hanging})\n"
    );
    if kind == LineSet::Preformatted {
        // A paragraph is one source line. Measure it before wrapping can remove
        // the advances of break spaces and expanded tabs.
        let _ = writeln!(
            out,
            "#show par: it => {{ let col = {column_pt}pt; let w = measure(it.body).width; if w > col {{ metadata((width: w, measure: col)) }}; it }}\n"
        );
    }
    if checks_fit {
        let _ = writeln!(
            out,
            "#let {CODE_FIT_BINDING}(..pieces) = context {{ let p = pieces.pos(); if measure(p.join()).width > {column_pt:.3}pt - {hanging}.to-absolute() {{ p.join(box(width: 0pt)) }} else {{ p.join() }} }}\n"
        );
    }
    if indented_turnovers {
        // An indented line turns over under its own text, `hanging` further in, measured in the
        // font that sets it. On line 1, a deep U+00A0 indent glued to a wide leading stretch is
        // clamped so line 1 stays inside the column without overflowing; on turnovers, every
        // candidate stretch (fixed or fit-checked) is measured so a broken overlong run never
        // masks a narrower unbreakable stretch, and the hang never drops below the unindented
        // floor or exceeds a readable share of the column.
        let cap_pt = column_pt * TURNOVER_MAX_COLUMN_SHARE;
        let _ = writeln!(
            out,
            "#let {TURNOVER_BINDING}(indent, unbroken: (), lead: \"\", lead-piece: \"\", body) = context {{ let col = {column_pt:.3}pt; let floor = {hanging}.to-absolute(); let ind-w = measure(indent).width; let lead-w = measure(lead).width; let eff-lead = if lead-w > col - floor and lead-piece != \"\" {{ measure(lead-piece).width }} else {{ lead-w }}; let ind-fits = ind-w <= col and (eff-lead == 0pt or ind-w + eff-lead <= col); let sp = measure(\"\\u{{00A0}}\").width; let keep = if ind-fits {{ -1 }} else if sp > 0pt {{ calc.min(indent.clusters().len(), calc.max(0, calc.floor((col - eff-lead) / sp))) }} else {{ 0 }}; let eff-ind = if ind-fits {{ ind-w }} else {{ sp * keep }}; let wide = 0pt; for s in unbroken {{ let w = if type(s) == array {{ let full = measure(s.at(0)).width; if full > col - floor {{ measure(s.at(1)).width }} else {{ full }} }} else {{ measure(s).width }}; if w > wide {{ wide = w }} }}; let room = if wide > col - floor {{ col }} else {{ col - wide }}; let hang = calc.min(eff-ind + floor, {cap_pt:.3}pt, calc.max(room, floor)); set par(hanging-indent: hang); if ind-fits {{ indent }} else if keep > 0 {{ \"\\u{{00A0}}\" * keep }}; body }}\n"
        );
    }
    out.push_str(&lines);
    if kind == LineSet::Preformatted {
        let _ = writeln!(out, "] <{CODE_BLOCK_LABEL}>\n");
    } else {
        out.push_str("]\n\n");
    }
}

/// Size of preformatted text set in the monospace font, relative to the body text.
const MONOSPACE_SIZE_EM: f64 = 0.9;

/// Typst function a line block defines when it has an indented line: it sets that line with a
/// hanging indent measured from the line's own indent.
const TURNOVER_BINDING: &str = "quire-turnover";

/// Share of the column an indented line's turnover hang may take, so a deep indent still leaves
/// its turnovers a readable measure.
const TURNOVER_MAX_COLUMN_SHARE: f64 = 0.55;

/// Start and end padding of one blockquote level.
const QUOTE_PAD_START_MM: f64 = 8.0;
const QUOTE_PAD_END_MM: f64 = 4.0;

/// Width of the text column `quote_depth` blockquotes deep.
fn line_column_pt(layout: &LayoutSpec, quote_depth: usize) -> f64 {
    let column_mm =
        body_width_mm(layout) - (QUOTE_PAD_START_MM + QUOTE_PAD_END_MM) * quote_depth as f64;
    column_mm.max(10.0) * MM_TO_PT
}

/// Removes the no-break spaces that indent a line (`space_preserving_line` output) from its
/// leading text runs, peeling through outer `Emphasis` / `Strong` wrappers so styled indented
/// lines hang under their own indent rather than falling back to the block margin.
fn take_line_indent(line: &mut [Inline]) -> String {
    fn peel(inlines: &mut [Inline], out: &mut String) -> bool {
        for inline in inlines {
            match inline {
                Inline::Text(text) => {
                    let end = text.find(|c| c != '\u{00A0}').unwrap_or(text.len());
                    if end > 0 {
                        out.push_str(&text[..end]);
                        text.drain(..end);
                    }
                    if !text.is_empty() {
                        return true;
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    if peel(children, out) {
                        return true;
                    }
                }
                _ => return true,
            }
        }
        false
    }
    let mut out = String::new();
    peel(line, &mut out);
    out
}

/// Rewrites the spaces of one line so Typst keeps their width. Code (`keep_inner_runs`): every
/// leading space becomes a no-break space, and a run of `n` inner spaces becomes `n - 1` no-break
/// spaces and one ordinary space, which keeps alignment and one break opportunity. Verse: an
/// ordinary leading space is collapsed source whitespace (a newline after a break inside a styled
/// run) and is dropped; kept indentation reaches verse as no-break spaces, which stay.
fn space_preserving_line(line: &[Inline], keep_inner_runs: bool) -> Vec<Inline> {
    struct State {
        at_line_start: bool,
        prev_plain_space: bool,
        keep_inner_runs: bool,
    }
    fn rewrite(text: &str, st: &mut State) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != ' ' {
                out.push(ch);
                st.at_line_start = false;
                st.prev_plain_space = false;
                continue;
            }
            if st.at_line_start && !st.keep_inner_runs {
                continue;
            }
            let hold_width = st.at_line_start
                || (st.keep_inner_runs && (chars.peek() == Some(&' ') || st.prev_plain_space));
            if hold_width {
                out.push('\u{00A0}');
                st.prev_plain_space = false;
            } else {
                out.push(' ');
                st.prev_plain_space = true;
            }
        }
        out
    }
    fn walk(inlines: &[Inline], st: &mut State) -> Vec<Inline> {
        inlines
            .iter()
            .map(|inline| match inline {
                Inline::Text(t) => Inline::Text(rewrite(t, st)),
                Inline::Emphasis(children) => Inline::Emphasis(walk(children, st)),
                Inline::Strong(children) => Inline::Strong(walk(children, st)),
                other => {
                    st.at_line_start = false;
                    st.prev_plain_space = false;
                    other.clone()
                }
            })
            .collect()
    }
    let mut st = State {
        at_line_start: true,
        prev_plain_space: false,
        keep_inner_runs,
    };
    walk(line, &mut st)
}

#[allow(clippy::too_many_arguments)]
fn emit_image_block(
    out: &mut String,
    asset_id: &AssetId,
    occurrence_key: &str,
    alt: &str,
    caption: Option<Caption<'_>>,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) -> bool {
    if spec.placement == ImagePlacement::Hidden {
        return false;
    }
    // Keep-with-next only means something for an image in the text flow: a full-page plate
    // sits between its own page breaks.
    let sticky = sticky && spec.placement == ImagePlacement::Inline;
    let img_marker = format!(
        "#metadata((kind: \"image\", asset: \"{}\", occurrence: \"{occurrence_key}\")) <quire-marker>",
        escape_typst_string(&asset_id.0)
    );
    let body_w_mm =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(20.0);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(20.0);

    // Captions print as plain italic text, without Typst injecting a "Figure N:" prefix.
    let caption_plain: Option<String> = caption
        .map(|c| c.plain_text())
        .filter(|c| !c.trim().is_empty());
    let caption_markup: Option<String> = if caption_plain.is_some() {
        match caption {
            Some(Caption::Text(c)) => Some(
                c.split('\n')
                    .map(escape_typst_markup)
                    .collect::<Vec<_>>()
                    .join("#linebreak()"),
            ),
            Some(Caption::Paired(inlines)) => {
                let mut buf = String::new();
                emit_inlines(&mut buf, inlines);
                Some(buf)
            }
            None => None,
        }
    } else {
        None
    };

    if let Some(pa) = prepared_assets.get(asset_id) {
        match spec.placement {
            ImagePlacement::Inline => {
                let (target_w_mm, target_h_mm) = effective_inline_box_f64(
                    pa.aspect_dims(),
                    pa.width_px.zip(pa.height_px),
                    body_w_mm,
                    body_h_mm,
                    spec,
                    caption_markup.is_some(),
                );
                let align_str = match spec.alignment {
                    ImageAlignment::Left => "left",
                    ImageAlignment::Center => "center",
                    ImageAlignment::Right => "right",
                };
                let is_framed =
                    spec.rotation != ImageRotation::Deg0 || (spec.zoom - 1.0).abs() > 1e-4;
                let img_markup = if is_framed
                    && let Some((src_w, src_h)) = pa.aspect_dims()
                    && let Some(h_mm) = target_h_mm
                {
                    let geom = compute_framed_geometry(
                        src_w,
                        src_h,
                        target_w_mm,
                        h_mm,
                        PageArtworkFit::Contain,
                        spec.rotation,
                        spec.zoom,
                        1.0,
                        spec.offset_x,
                        spec.offset_y,
                    );
                    format_framed_image_box(&pa.vpath, geom)
                } else {
                    // Keep the short edge of rules and panoramas. Even at the
                    // default width it can round to zero at display precision.
                    let h_expr = target_h_mm
                        .map(|h| format!("{h}mm"))
                        .unwrap_or_else(|| "auto".to_string());
                    let inner = format!(
                        "#image(\"{}\", width: {}mm, height: {h_expr}, fit: \"contain\")",
                        escape_typst_string(&pa.vpath),
                        target_w_mm
                    );
                    let rotated = match spec.rotation.degrees() {
                        0 => inner,
                        deg => format!("#rotate({deg}deg, reflow: true)[{inner}]"),
                    };
                    format!("#box(height: auto)[{rotated}]")
                };

                if spec.alignment == ImageAlignment::Center {
                    let _ = writeln!(
                        out,
                        "#block(breakable: false, sticky: {sticky}, width: 100%, above: 3mm, below: 3mm)[#align(center)[\n  {img_markup}\n  {img_marker}",
                    );
                    if let Some(cap) = caption_markup {
                        let _ = writeln!(
                            out,
                            "  #v(1.8mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{cap}]"
                        );
                    }
                    out.push_str("]]\n\n");
                } else {
                    let _ = writeln!(
                        out,
                        "#block(breakable: false, sticky: {sticky}, width: 100%, above: 3mm, below: 3mm)[#align({align_str})[#box(width: {target_w_mm}mm)[#align(center)[\n  {img_markup}\n  {img_marker}",
                    );
                    if let Some(cap) = caption_markup {
                        let _ = writeln!(
                            out,
                            "  #v(1.8mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{cap}]"
                        );
                    }
                    out.push_str("]]]]\n\n");
                }
            }
            ImagePlacement::FullPagePlate => {
                out.push_str("#pagebreak(weak: true)\n");
                out.push_str("#metadata(true) <quire-plate>\n");
                let _ = writeln!(out, "{img_marker}");
                let ((frame_w, frame_h), _) =
                    plate_frame_mm_with_caption(layout, spec.plate_fit, caption_plain.as_deref());
                let framed = if let Some((src_w, src_h)) = pa.aspect_dims() {
                    let geom = compute_framed_geometry(
                        src_w,
                        src_h,
                        frame_w,
                        frame_h,
                        spec.plate_fit,
                        spec.rotation,
                        spec.zoom,
                        1.0,
                        spec.offset_x,
                        spec.offset_y,
                    );
                    format_framed_image_box(&pa.vpath, geom)
                } else {
                    let fit_str = match spec.plate_fit {
                        PageArtworkFit::Cover => "cover",
                        PageArtworkFit::Contain | PageArtworkFit::Margins => "contain",
                    };
                    let inner = format!(
                        "#image(\"{}\", width: 100%, height: 100%, fit: \"{fit_str}\")",
                        escape_typst_string(&pa.vpath),
                    );
                    let rotated = match spec.rotation.degrees() {
                        0 => inner,
                        deg => format!("#rotate({deg}deg, reflow: true)[{inner}]"),
                    };
                    format!(
                        "#box(width: {frame_w:.3}mm, height: {frame_h:.3}mm, clip: true)[#align(center + horizon)[{rotated}]]"
                    )
                };

                if spec.plate_fit == PageArtworkFit::Margins {
                    let cap_snippet = caption_markup
                        .map(|c| {
                            format!(
                                "\n  #v(2.5mm)\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{c}]"
                            )
                        })
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "#align(center + horizon)[#block(breakable: false)[{framed}{cap_snippet}]]\n",
                    );
                } else if let Some(cap) = caption_markup {
                    let caption_dy_mm = frame_h - layout.margin_top_mm + 2.5;
                    let _ = writeln!(
                        out,
                        "#quire-full-page-art([{framed}], bleed: true, extra: place(top + left, dy: {caption_dy_mm:.3}mm)[#block(width: {body_w_mm:.3}mm, breakable: false)[#align(center)[#set par(first-line-indent: 0pt, justify: false)\n#text(size: 8.5pt, style: \"italic\")[{cap}]]]])\n",
                    );
                } else {
                    let _ = writeln!(out, "#quire-full-page-art([{framed}], bleed: true)\n");
                }
                return true;
            }
            ImagePlacement::Hidden => {}
        }
    } else {
        let label = if !alt.is_empty() {
            format!("[Unreadable or missing image: {} ({})]", asset_id.0, alt)
        } else {
            format!("[Unreadable or missing image: {}]", asset_id.0)
        };
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, above: 2.5mm, below: 2.5mm, inset: 2.5mm, stroke: 0.4pt + luma(160))[#align(center)[\n  {img_marker}\n  #set par(first-line-indent: 0pt, justify: false)\n  #text(size: 8.5pt, style: \"italic\")[{}]",
            escape_typst_markup(&label)
        );
        if let Some(caption) = caption_markup {
            let _ = writeln!(
                out,
                "  #v(1.8mm)\n  #text(size: 8.5pt, style: \"italic\")[{caption}]"
            );
        }
        out.push_str("]]\n\n");
    }
    false
}

fn open_quote_pads(out: &mut String, open_pads: &mut usize, target: usize, layout: &LayoutSpec) {
    let (left, right) = if layout.text_direction == TextDirection::Rtl {
        (QUOTE_PAD_END_MM, QUOTE_PAD_START_MM)
    } else {
        (QUOTE_PAD_START_MM, QUOTE_PAD_END_MM)
    };
    let pad_open = format!("#pad(left: {left}mm, right: {right}mm)[\n");
    while *open_pads < target {
        out.push_str(&pad_open);
        *open_pads += 1;
    }
}

fn close_quote_pads(out: &mut String, open_pads: &mut usize, target: usize) {
    while *open_pads > target {
        out.push_str("]\n\n");
        *open_pads -= 1;
    }
}

/// Emits blockquote children while closing `#pad[...]` around any `FullPagePlate` image so
/// Typst never sees `#pagebreak` inside a container, then reopening `#pad` for following prose.
#[allow(clippy::too_many_arguments)]
fn emit_blockquote_blocks(
    out: &mut String,
    node_id: NodeId,
    path_prefix: &[usize],
    blocks: &[Block],
    chapter_level: usize,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    open_pads: &mut usize,
    target_pads: usize,
    after_plate: &mut bool,
    printed_blocks: &mut PrintedBlocks,
) {
    let mut idx = 0usize;
    while idx < blocks.len() {
        let start = out.len();
        match &blocks[idx] {
            Block::Image { asset_id, alt, .. } => {
                let spec = image_overrides
                    .get(asset_id)
                    .unwrap_or(ImageSpec::default_ref());
                let (resolved_caption, consumed_caption) =
                    spec.printed_caption_at(node_id, path_prefix, blocks, idx);
                match spec.placement {
                    ImagePlacement::Hidden => {}
                    ImagePlacement::FullPagePlate => {
                        close_quote_pads(out, open_pads, 0);
                        if !prepared_assets.contains_key(asset_id) {
                            finish_plate_before_content(out, after_plate);
                        }
                        if emit_image_block(
                            out,
                            asset_id,
                            &ImageSpec::occurrence_key_at(node_id, path_prefix, idx),
                            alt,
                            resolved_caption,
                            spec,
                            layout,
                            prepared_assets,
                            false,
                        ) {
                            *after_plate = true;
                        }
                    }
                    ImagePlacement::Inline => {
                        finish_plate_before_content(out, after_plate);
                        open_quote_pads(out, open_pads, target_pads, layout);
                        emit_image_block(
                            out,
                            asset_id,
                            &ImageSpec::occurrence_key_at(node_id, path_prefix, idx),
                            alt,
                            resolved_caption,
                            spec,
                            layout,
                            prepared_assets,
                            false,
                        );
                    }
                }
                idx += if consumed_caption { 2 } else { 1 };
                continue;
            }
            Block::BlockQuote(inner) => {
                let mut next_path = Vec::with_capacity(path_prefix.len() + 1);
                next_path.extend_from_slice(path_prefix);
                next_path.push(idx);
                emit_blockquote_blocks(
                    out,
                    node_id,
                    &next_path,
                    inner,
                    chapter_level,
                    layout,
                    prepared_assets,
                    image_overrides,
                    open_pads,
                    target_pads + 1,
                    after_plate,
                    printed_blocks,
                );
                close_quote_pads(out, open_pads, target_pads);
            }
            Block::Paragraph {
                content: inlines,
                align,
            } => {
                if !inlines_have_visible_content(inlines) {
                    idx += 1;
                    continue;
                }
                finish_plate_before_content(out, after_plate);
                open_quote_pads(out, open_pads, target_pads, layout);
                if align.is_none() && is_verse_paragraph(inlines) {
                    let gap = chapter_par_gap(layout, node_id);
                    let stanza_break = follows_verse_paragraph(blocks, idx);
                    emit_line_block(
                        out,
                        inlines,
                        LineSet::Verse,
                        layout,
                        gap,
                        false,
                        stanza_break,
                        target_pads,
                    );
                    printed_blocks.verse_paragraphs += 1;
                } else {
                    emit_paragraph(out, inlines, *align, false);
                }
            }
            Block::Preformatted { content, .. } => {
                if has_preformatted_text(content) {
                    finish_plate_before_content(out, after_plate);
                    open_quote_pads(out, open_pads, target_pads, layout);
                    let gap = chapter_par_gap(layout, node_id);
                    emit_line_block(
                        out,
                        content,
                        LineSet::Preformatted,
                        layout,
                        gap,
                        false,
                        false,
                        target_pads,
                    );
                }
            }
            Block::Heading {
                level,
                content,
                align,
            } => {
                if !inlines_have_visible_content(content) {
                    idx += 1;
                    continue;
                }
                finish_plate_before_content(out, after_plate);
                open_quote_pads(out, open_pads, target_pads, layout);
                emit_heading(out, *level, content, *align, chapter_level);
            }
            Block::SceneBreak => {
                finish_plate_before_content(out, after_plate);
                open_quote_pads(out, open_pads, target_pads, layout);
                emit_scene_break(out, layout, prepared_assets, false);
            }
            Block::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                if !items.is_empty() {
                    finish_plate_before_content(out, after_plate);
                    open_quote_pads(out, open_pads, target_pads, layout);
                    emit_list(out, *ordered, items, *start, *list_style);
                }
            }
            Block::Table { headers, rows } => {
                if !headers.is_empty() || !rows.is_empty() {
                    finish_plate_before_content(out, after_plate);
                    open_quote_pads(out, open_pads, target_pads, layout);
                    emit_table(out, headers, rows);
                }
            }
        }
        printed_blocks.record(start..out.len(), &blocks[idx], node_id, path_prefix[0]);
        idx += 1;
    }
}

fn emit_list(
    out: &mut String,
    ordered: bool,
    items: &[Vec<Inline>],
    start: Option<u32>,
    list_style: Option<crate::model::OrderedListStyle>,
) {
    if !items.is_empty() {
        out.push_str("#block(above: 2mm, below: 2mm)[#set par(first-line-indent: 0pt)\n");
        if ordered {
            out.push_str("#enum(");
            let style = list_style.unwrap_or(crate::model::OrderedListStyle::Decimal);
            if let Some(s) = start {
                let eff_start = if style == crate::model::OrderedListStyle::Decimal {
                    s
                } else {
                    s.max(1)
                };
                if eff_start != 1 {
                    let _ = write!(out, "start: {eff_start}, ");
                }
            }
            if style != crate::model::OrderedListStyle::Decimal {
                let _ = write!(out, "numbering: \"{}\", ", style.typst_numbering());
            }
            out.push('\n');
        } else {
            out.push_str("#list(\n");
        }
        for item in items {
            out.push_str("  [");
            emit_inlines(out, item);
            out.push_str("],\n");
        }
        out.push_str(")]\n\n");
    }
}

fn emit_table(out: &mut String, headers: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) {
    let cols = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let _ = writeln!(
        out,
        "#block(breakable: true, above: 3mm, below: 3mm)[#set text(size: 8.8pt)\n#set par(first-line-indent: 0pt, justify: false)\n#table(columns: {cols}, stroke: (x: none, y: 0.35pt), inset: (x: 4pt, y: 3pt),"
    );
    if !headers.is_empty() {
        out.push_str("  table.header(");
        for ci in 0..cols {
            out.push_str("[#strong[");
            if let Some(cell) = headers.get(ci) {
                emit_inlines(out, cell);
            }
            out.push_str("]], ");
        }
        out.push_str("),\n");
    }
    for row in rows {
        out.push_str("  ");
        for ci in 0..cols {
            out.push('[');
            if let Some(cell) = row.get(ci) {
                emit_inlines(out, cell);
            }
            out.push_str("], ");
        }
        out.push('\n');
    }
    out.push_str(")]\n\n");
}

fn emit_scene_break(
    out: &mut String,
    layout: &LayoutSpec,
    prepared_assets: &HashMap<AssetId, PreparedAsset>,
    sticky: bool,
) {
    // Lock scene-break vertical rhythm to an exact multiple of `leading_pt` so
    // body lines following the break stay aligned to the facing page's baseline grid.
    let lead = layout.leading_pt.max(4.0);
    let gap = body_leading_gap_pt(layout);
    let pad = lead + gap;
    if let Some(orn_id) = &layout.scene_break_asset
        && let Some(pa) = prepared_assets.get(orn_id)
    {
        let height_pt = layout.scene_break_height_mm.clamp(4.0, 35.0) * (72.0 / 25.4);
        let slot_h = (height_pt / lead).ceil().max(1.0) * lead;
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {slot_h:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#metadata((kind: \"scene-ornament\")) <quire-marker>#align(center + horizon)[#image(\"{}\", width: 100%, height: {height_pt:.2}pt, fit: \"contain\")]]\n",
            escape_typst_string(&pa.vpath),
        );
    } else {
        let glyph = escape_typst_markup(&layout.scene_break_glyph);
        let glyph = match accent_paint(layout, layout.accent_targets.rules) {
            Some(paint) => format!("#text(fill: {paint})[{glyph}]"),
            None => glyph,
        };
        let _ = writeln!(
            out,
            "#block(breakable: false, sticky: {sticky}, width: 100%, height: {lead:.3}pt, above: {pad:.3}pt, below: {pad:.3}pt)[#set par(first-line-indent: 0pt, justify: false)\n#align(center + horizon)[{glyph}]]\n",
        );
    }
}
