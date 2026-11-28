use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use typst::foundations::{Label, Selector, Value};
use typst::introspection::{MetadataElem, PagedPosition};
use typst::layout::{Frame, FrameItem, Transform};
use typst_layout::PagedDocument;

use crate::images::{DpiSeverity, ImageDiagnostic, inspect_referenced_images};
use crate::impose::{
    ImpositionSpec, SignaturePlan, imposition_plan_warnings, parse_page_range,
    plan_signatures_for_document,
};
use crate::model::{
    AssetId, AssetStore, Block, ChapterStart, ImageSpec, LayoutSpec, LiteraryNode, NodeId,
    PageDirection, PdfSourceInfo, PhysicalBook, TextDirection,
};
use crate::structure::estimate_spine_thickness_mm;

const MM_TO_PT: f64 = 72.0 / 25.4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterMetrics {
    pub node_id: NodeId,
    pub title: String,
    pub start_page: usize,
    pub end_page: usize,
    pub page_span: usize,
    /// Exact count of body text lines laid out on this chapter's final page.
    pub trailing_lines: usize,
    /// Fraction of body text height filled on this chapter's final page (0.0..=1.0).
    pub trailing_fill_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortTrailingPage {
    pub node_id: NodeId,
    pub title: String,
    pub page: usize,
    pub trailing_lines: usize,
    pub trailing_fill_ratio: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakIssueKind {
    /// Last line of a paragraph stranded alone at the top of a page.
    Widow,
    /// First indented line of a multi-line paragraph stranded alone at the bottom of a page.
    Orphan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidowOrphanIssue {
    pub page: usize,
    pub kind: BreakIssueKind,
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialPageKind {
    TitlePage,
    DividerPage,
    EndPage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpecialPageMarker {
    pub kind: SpecialPageKind,
    pub page: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookDiagnostics {
    pub total_pages: usize,
    pub blank_verso_pages: Vec<usize>,
    pub estimated_spine_mm: f64,
    pub chapters: Vec<ChapterMetrics>,
    /// Auto-generated / customizable book chrome pages (Title page, Book/Part dividers, End page).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub special_pages: Vec<SpecialPageMarker>,
    /// Multi-page chapters whose final page has 1..=4 trailing lines.
    pub short_trailing_pages: Vec<ShortTrailingPage>,
    /// Genuine single-line widows and orphans verified across page boundaries.
    pub widows_and_orphans: Vec<WidowOrphanIssue>,
    /// Images with low or critical effective print DPI (< 200 DPI).
    pub image_warnings: Vec<ImageDiagnostic>,
    pub signature_plan: SignaturePlan,
    /// If non-zero, the book spills past an exact multiple of full signatures by 1..=4 pages.
    pub signature_overflow_pages: Option<usize>,
    /// Actionable layout, font, overflow, and binding-thickness warnings surfaced during compilation.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Programmatically inspects Typst's laid-out `PagedDocument` frames to compute
/// exact page counts, blank verso pages, chapter page ranges, trailing-page line counts,
/// genuine widows/orphans, image DPI warnings, spine thickness, signature fit, and warnings.
#[allow(clippy::too_many_arguments)]
pub fn analyze_document(
    document: &PagedDocument,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    titles_by_id: &HashMap<NodeId, String>,
    assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    initial_warnings: Vec<String>,
) -> BookDiagnostics {
    let total_pages = document.pages().len();
    let label =
        Label::new(typst::utils::PicoStr::constant("quire-marker")).expect("valid static label");
    let markers = document
        .introspector()
        .elements()
        .query(&Selector::Label(label));

    let mut starts: HashMap<NodeId, PagedPosition> = HashMap::new();
    let mut ends: HashMap<NodeId, PagedPosition> = HashMap::new();
    let mut order: Vec<NodeId> = Vec::new();
    let mut chapter_start_pages = std::collections::HashSet::new();
    let mut special_pages: Vec<SpecialPageMarker> = Vec::new();

    for content in &markers {
        let Some(meta) = content.to_packed::<MetadataElem>() else {
            continue;
        };
        let Some(loc) = content.location() else {
            continue;
        };
        let Some(pos) = document.introspector().position(loc) else {
            continue;
        };
        let Value::Dict(dict) = &meta.value else {
            continue;
        };
        let kind = dict.get("kind").ok().and_then(|v| match v {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        });
        let id = dict.get("id").ok().and_then(|v| match v {
            Value::Int(n) => u32::try_from(*n).ok().map(NodeId),
            _ => None,
        });
        let title_opt = dict.get("title").ok().and_then(|v| match v {
            Value::Str(s) => Some(s.as_str().to_string()),
            _ => None,
        });
        match kind {
            Some("chapter-start") => {
                if let Some(node_id) = id {
                    if !starts.contains_key(&node_id) {
                        order.push(node_id);
                    }
                    chapter_start_pages.insert(pos.page.get());
                    starts.insert(node_id, pos);
                }
            }
            Some("chapter-end") => {
                if let Some(node_id) = id {
                    ends.insert(node_id, pos);
                }
            }
            Some("title-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::TitlePage,
                    page: pos.page.get(),
                    node_id: None,
                    title: book.title.clone(),
                });
            }
            Some("divider-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::DividerPage,
                    page: pos.page.get(),
                    node_id: id,
                    title: title_opt.unwrap_or_else(|| "Section Divider".to_string()),
                });
            }
            Some("end-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::EndPage,
                    page: pos.page.get(),
                    node_id: None,
                    title: title_opt.unwrap_or_else(|| "End of Volume".to_string()),
                });
            }
            _ => {}
        }
    }
    special_pages.sort_by_key(|m| m.page);

    let mut blank_verso_pages = Vec::new();
    for (idx, page) in document.pages().iter().enumerate() {
        let mut all_text = Vec::new();
        collect_text_spans(
            &page.frame,
            Transform::identity(),
            f64::NEG_INFINITY,
            f64::INFINITY,
            &mut all_text,
        );
        if all_text.is_empty() && !has_visual_items(&page.frame) {
            blank_verso_pages.push(idx + 1);
        }
    }

    let mut chapters = Vec::with_capacity(order.len());
    let mut short_trailing_pages = Vec::new();

    for (idx_ord, &node_id) in order.iter().enumerate() {
        let Some(start_pos) = starts.get(&node_id) else {
            continue;
        };
        let end_pos = ends.get(&node_id).unwrap_or(start_pos);
        let start_page = start_pos.page.get();
        let end_page = end_pos.page.get();
        let page_span = end_page.saturating_sub(start_page) + 1;
        let shares_end_with_next = book.layout.chapter_start == ChapterStart::SamePage
            && order
                .get(idx_ord + 1)
                .and_then(|nid| starts.get(nid))
                .is_some_and(|next_start| next_start.page.get() == end_page);

        let (trailing_lines, trailing_fill_ratio) = if let Some(page) =
            document.pages().get(end_page.saturating_sub(1))
        {
            let min_y_pt = if start_page == end_page {
                start_pos.point.y.to_pt() - 1.0
            } else {
                book.layout.margin_top_mm * MM_TO_PT - 1.5
            };
            let max_y_pt = (end_pos.point.y.to_pt() + 2.0)
                .min((book.layout.trim_height_mm - book.layout.margin_bottom_mm) * MM_TO_PT + 3.0);
            measure_page_body_lines(&page.frame, &book.layout, min_y_pt, max_y_pt)
        } else {
            (0, 0.0)
        };

        let title = titles_by_id
            .get(&node_id)
            .cloned()
            .unwrap_or_else(|| format!("Node {}", node_id.0));

        let has_visual_on_end = document
            .pages()
            .get(end_page.saturating_sub(1))
            .is_some_and(|p| has_visual_items(&p.frame));

        if page_span > 1
            && !shares_end_with_next
            && (1..=4).contains(&trailing_lines)
            && !(has_visual_on_end && trailing_fill_ratio > 0.35)
        {
            short_trailing_pages.push(ShortTrailingPage {
                node_id,
                title: title.clone(),
                page: end_page,
                trailing_lines,
                trailing_fill_ratio,
            });
        }

        chapters.push(ChapterMetrics {
            node_id,
            title,
            start_page,
            end_page,
            page_span,
            trailing_lines,
            trailing_fill_ratio,
        });
    }

    let mut heading_texts = std::collections::HashSet::new();
    for node in nodes {
        let t = node.title.trim();
        if !t.is_empty() {
            heading_texts.insert(t.to_string());
        }
        collect_heading_texts(&node.blocks, &mut heading_texts);
    }
    let widows_and_orphans =
        detect_widows_and_orphans(document, &book.layout, &chapter_start_pages, &heading_texts);

    let mut referenced_images = Vec::new();
    for node in nodes {
        collect_node_images(&node.blocks, &mut referenced_images);
    }
    let image_warnings =
        inspect_referenced_images(&referenced_images, assets, image_overrides, &book.layout)
            .into_iter()
            .filter(|d| d.severity != DpiSeverity::Ok)
            .collect();

    let signature_plan = plan_signatures_for_document(total_pages, imposition);
    let full_sig_pages = imposition
        .sheets_per_signature
        .clamp(1, crate::impose::MAX_SHEETS_PER_SIGNATURE)
        * imposition.format.pages_per_sheet();
    let rem = signature_plan.logical_pages % full_sig_pages;
    let signature_overflow_pages = if signature_plan.logical_pages > full_sig_pages && rem > 0 {
        Some(rem)
    } else {
        None
    };
    let estimated_spine_mm =
        estimate_spine_thickness_mm(signature_plan.padded_pages, book.paper_caliper_mm);

    let mut warnings = initial_warnings;
    if let Some(ref raw_range) = imposition.page_range
        && !raw_range.trim().is_empty()
        && let Err(err) = parse_page_range(raw_range, total_pages)
    {
        warnings.push(err);
    }
    warnings.extend(imposition_plan_warnings(total_pages, imposition));
    if estimated_spine_mm > 40.0 {
        warnings.push(format!(
            "estimated spine thickness ({estimated_spine_mm:.1} mm) exceeds 40 mm hand-binding comfort limit; consider splitting into smaller physical volumes"
        ));
    }
    let min_safe_gutter_mm = (estimated_spine_mm * 0.35 + 4.0).max(8.0);
    if book.layout.margin_inner_mm < min_safe_gutter_mm {
        warnings.push(format!(
            "inner gutter margin ({:.1} mm) is narrow for a {:.1} mm spine (>= {:.1} mm recommended so text stays legible near the fold)",
            book.layout.margin_inner_mm, estimated_spine_mm, min_safe_gutter_mm
        ));
    }
    if book.layout.margin_outer_mm < 5.0
        || book.layout.margin_top_mm < 5.0
        || book.layout.margin_bottom_mm < 5.0
    {
        warnings.push(format!(
            "outer/top/bottom margins ({:.1}/{:.1}/{:.1} mm) are below 5.0 mm; text may reach the trim edge or unprintable printer dead zone",
            book.layout.margin_outer_mm, book.layout.margin_top_mm, book.layout.margin_bottom_mm
        ));
    }
    let (cell_avail_w, cell_avail_h) = imposition.cell_available_mm();
    if imposition.scaling_mode == crate::impose::ScalingMode::Original
        && (book.layout.trim_width_mm > cell_avail_w + 0.2
            || book.layout.trim_height_mm > cell_avail_h + 0.2)
    {
        let cell_desc = match imposition.format {
            crate::impose::ImpositionFormat::Folio => "half of the configured imposition sheet",
            crate::impose::ImpositionFormat::Quarto => {
                "a quarter of the configured Quarto sheet (2×2)"
            }
            crate::impose::ImpositionFormat::Octavo => {
                "an eighth of the configured Octavo sheet (4×2)"
            }
        };
        warnings.push(format!(
            "trim size ({:.1}×{:.1} mm) exceeds {cell_desc} ({cell_avail_w:.1}×{cell_avail_h:.1} mm); impose_pdf will scale pages down instead of printing 1:1",
            book.layout.trim_width_mm,
            book.layout.trim_height_mm,
        ));
    }
    for node in nodes {
        let low = node.title.trim().to_ascii_lowercase();
        if (low == "index" || low.starts_with("index ")) && node_looks_like_static_index(node) {
            warnings.push(format!(
                "node {} ('{}') appears to contain static page numbers from the source edition that will not match newly typeset pages; exclude it or update entries manually",
                node.id.0, node.title
            ));
        }
    }
    detect_line_overflows(document, &book.layout, &mut warnings);

    BookDiagnostics {
        total_pages,
        blank_verso_pages,
        estimated_spine_mm,
        chapters,
        special_pages,
        short_trailing_pages,
        widows_and_orphans,
        image_warnings,
        signature_plan,
        signature_overflow_pages,
        warnings,
    }
}

/// Returns a pre-impose oversize warning if the largest page in `pdf_info`, turned by
/// `source_rotation`, exceeds the configured imposition sheet cell under `ScalingMode::Original`.
pub fn pdf_oversize_warning(
    pdf_info: &PdfSourceInfo,
    imposition: &ImpositionSpec,
) -> Option<String> {
    if imposition.scaling_mode != crate::impose::ScalingMode::Original {
        return None;
    }
    let (cell_avail_w, cell_avail_h) = imposition.cell_available_mm();
    let (max_w, max_h) = imposition.placed_source_dims(
        pdf_info.effective_max_width_mm(),
        pdf_info.effective_max_height_mm(),
    );
    if max_w <= cell_avail_w + 0.2 && max_h <= cell_avail_h + 0.2 {
        return None;
    }
    let cell_desc = match imposition.format {
        crate::impose::ImpositionFormat::Folio => "half of the configured imposition sheet",
        crate::impose::ImpositionFormat::Quarto => "a quarter of the configured Quarto sheet (2×2)",
        crate::impose::ImpositionFormat::Octavo => "an eighth of the configured Octavo sheet (4×2)",
    };
    Some(format!(
        "PDF page size ({max_w:.1}×{max_h:.1} mm) exceeds {cell_desc} ({cell_avail_w:.1}×{cell_avail_h:.1} mm); impose_pdf will scale pages down instead of printing 1:1"
    ))
}

/// Computes exact imposition and spine diagnostics for an imported pre-typeset PDF without
/// running Typst typesetting.
pub fn analyze_pdf_document(
    pdf_info: &PdfSourceInfo,
    book: &PhysicalBook,
    imposition: &ImpositionSpec,
    import_warnings: &[String],
) -> BookDiagnostics {
    let total_pages = pdf_info.page_count;
    let signature_plan = plan_signatures_for_document(total_pages, imposition);
    let full_sig_pages = imposition
        .sheets_per_signature
        .clamp(1, crate::impose::MAX_SHEETS_PER_SIGNATURE)
        * imposition.format.pages_per_sheet();
    let rem = signature_plan.logical_pages % full_sig_pages;
    let signature_overflow_pages = if signature_plan.logical_pages > full_sig_pages && rem > 0 {
        Some(rem)
    } else {
        None
    };
    let estimated_spine_mm =
        estimate_spine_thickness_mm(signature_plan.padded_pages, book.paper_caliper_mm);

    let mut warnings = import_warnings.to_vec();
    if let Some(ref raw_range) = imposition.page_range
        && !raw_range.trim().is_empty()
        && let Err(err) = parse_page_range(raw_range, total_pages)
    {
        warnings.push(err);
    }
    warnings.extend(imposition_plan_warnings(total_pages, imposition));
    if estimated_spine_mm > 40.0 {
        warnings.push(format!(
            "estimated spine thickness ({estimated_spine_mm:.1} mm) exceeds 40 mm hand-binding comfort limit; use Page range in Impose Options to bind in smaller volumes"
        ));
    }
    if let Some(w) = pdf_oversize_warning(pdf_info, imposition) {
        warnings.push(w);
    }

    BookDiagnostics {
        total_pages,
        blank_verso_pages: Vec::new(),
        estimated_spine_mm,
        chapters: Vec::new(),
        special_pages: Vec::new(),
        short_trailing_pages: Vec::new(),
        widows_and_orphans: Vec::new(),
        image_warnings: Vec::new(),
        signature_plan,
        signature_overflow_pages,
        warnings,
    }
}

fn page_horizontal_margins_pt(page_num: usize, layout: &LayoutSpec) -> (f64, f64) {
    let inner = layout.margin_inner_mm * MM_TO_PT;
    let outer = layout.margin_outer_mm * MM_TO_PT;
    let is_odd = page_num % 2 == 1;
    match layout.page_direction {
        // Left-bound: odd pages have spine on LEFT, even pages have spine on RIGHT.
        PageDirection::Ltr => {
            if is_odd {
                (inner, outer)
            } else {
                (outer, inner)
            }
        }
        // Right-bound: odd pages have spine on RIGHT, even pages have spine on LEFT.
        PageDirection::Rtl => {
            if is_odd {
                (outer, inner)
            } else {
                (inner, outer)
            }
        }
    }
}

/// Flags any text line extending noticeably past the left or right page margin / trim edge.
pub(crate) fn detect_line_overflows(
    document: &PagedDocument,
    layout: &LayoutSpec,
    warnings: &mut Vec<String>,
) {
    let min_y = layout.margin_top_mm * MM_TO_PT - 1.5;
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 3.0;
    let trim_w_pt = layout.trim_width_mm * MM_TO_PT;
    const MAX_REPORTED: usize = 10;
    let mut reported = 0usize;
    let mut suppressed = 0usize;

    for (idx, page) in document.pages().iter().enumerate() {
        let page_num = idx + 1;
        let (left_margin_pt, right_margin_pt) = page_horizontal_margins_pt(page_num, layout);
        let allowed_min_x = left_margin_pt - 6.0;
        let allowed_max_x = trim_w_pt - right_margin_pt + 6.0;
        for line in extract_body_lines(&page.frame, min_y, max_y) {
            if line.max_x > allowed_max_x {
                if reported < MAX_REPORTED {
                    let over_mm = (line.max_x - (trim_w_pt - right_margin_pt)) / MM_TO_PT;
                    let clipped = if line.max_x > trim_w_pt {
                        " (clipped past trim edge)"
                    } else {
                        ""
                    };
                    warnings.push(format!(
                        "page {page_num}: line overflows right margin by {over_mm:.1} mm{clipped}: \"{}\"",
                        truncate_snippet(&line.text, 48)
                    ));
                    reported += 1;
                } else {
                    suppressed += 1;
                }
                break;
            }
            if line.min_x < allowed_min_x {
                if reported < MAX_REPORTED {
                    let over_mm = (left_margin_pt - line.min_x) / MM_TO_PT;
                    let clipped = if line.min_x < 0.0 {
                        " (clipped past trim edge)"
                    } else {
                        ""
                    };
                    warnings.push(format!(
                        "page {page_num}: line overflows left margin by {over_mm:.1} mm{clipped}: \"{}\"",
                        truncate_snippet(&line.text, 48)
                    ));
                    reported += 1;
                } else {
                    suppressed += 1;
                }
                break;
            }
        }
    }
    if suppressed > 0 {
        warnings.push(format!(
            "… and {suppressed} more page(s) with line overflows (showing first {MAX_REPORTED})"
        ));
    }
}

fn has_visual_items(frame: &Frame) -> bool {
    for (_, item) in frame.items() {
        match item {
            FrameItem::Image(_, _, _) | FrameItem::Shape(_, _) => return true,
            FrameItem::Group(g) if has_visual_items(&g.frame) => return true,
            _ => {}
        }
    }
    false
}

fn collect_heading_texts(blocks: &[Block], out: &mut std::collections::HashSet<String>) {
    for b in blocks {
        match b {
            Block::Heading { .. } => {
                let t = b.plain_text();
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    out.insert(trimmed.to_string());
                }
            }
            Block::BlockQuote(inner) => collect_heading_texts(inner, out),
            _ => {}
        }
    }
}

fn collect_node_images(blocks: &[Block], out: &mut Vec<(AssetId, bool)>) {
    for (idx, b) in blocks.iter().enumerate() {
        match b {
            Block::Image {
                asset_id, caption, ..
            } => {
                let has_inline_cap = caption.as_deref().is_some_and(|c| !c.trim().is_empty());
                let has_paired_cap = !has_inline_cap
                    && blocks.get(idx + 1).is_some_and(|next| {
                        matches!(next, Block::Paragraph(_))
                            && crate::typeset::is_short_figure_caption(&next.plain_text())
                    });
                out.push((asset_id.clone(), has_inline_cap || has_paired_cap));
            }
            Block::BlockQuote(inner) => collect_node_images(inner, out),
            _ => {}
        }
    }
}

#[derive(Debug)]
struct LineBox {
    y: f64,
    min_x: f64,
    max_x: f64,
    text: String,
}

/// Scans adjacent body pages for genuine single-line widows and orphans:
/// - **Widow:** top line of page `p` is unindented (continuing a paragraph from page `p-1`),
///   ends noticeably short, AND line 2 of page `p` starts a new indented paragraph.
/// - **Orphan:** bottom line of page `p` is indented (starts a new paragraph) AND the first
///   line of page `p+1` is unindented (proving the paragraph broke across the page boundary,
///   avoiding false positives on complete 1-line dialogue paragraphs).
fn detect_widows_and_orphans(
    document: &PagedDocument,
    layout: &LayoutSpec,
    chapter_start_pages: &std::collections::HashSet<usize>,
    heading_texts: &std::collections::HashSet<String>,
) -> Vec<WidowOrphanIssue> {
    let mut issues = Vec::new();
    // Without measurable paragraph first-line indentation, layout coordinates alone cannot
    // distinguish paragraph starts from continuations reliably (avoids false positives on
    // complete 1-line dialogue paragraphs when `indent_em == 0`).
    if layout.indent_em < 0.2 {
        return issues;
    }
    let min_y = layout.margin_top_mm * MM_TO_PT - 1.5;
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 3.0;
    let body_w =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm) * MM_TO_PT;
    let indent_pt = layout.indent_em * layout.font_size_pt;
    let indent_thresh = (indent_pt * 0.5).max(3.5);

    let all_lines: Vec<Vec<LineBox>> = document
        .pages()
        .iter()
        .map(|p| extract_body_lines(&p.frame, min_y, max_y))
        .collect();

    let trim_w_pt = layout.trim_width_mm * MM_TO_PT;
    let is_rtl_text = layout.text_direction == TextDirection::Rtl;
    let is_heading_line = |line: &LineBox| -> bool {
        let trimmed = line.text.trim();
        heading_texts.contains(trimmed)
    };
    let line_is_unindented = |line: &LineBox, page_num: usize| -> bool {
        let (left_m, right_m) = page_horizontal_margins_pt(page_num, layout);
        if is_rtl_text {
            let body_right = trim_w_pt - right_m;
            (body_right - line.max_x).abs() < 3.5
        } else {
            (line.min_x - left_m).abs() < 3.5
        }
    };
    let line_is_indented = |line: &LineBox, page_num: usize| -> bool {
        let (left_m, right_m) = page_horizontal_margins_pt(page_num, layout);
        if is_rtl_text {
            let body_right = trim_w_pt - right_m;
            line.max_x < body_right - indent_thresh
        } else {
            line.min_x > left_m + indent_thresh
        }
    };

    for idx in 0..all_lines.len() {
        let page_num = idx + 1;
        let lines = &all_lines[idx];
        if page_num <= 2 || lines.len() < 3 {
            continue;
        }

        // Widow check: requires continuing text from page_num - 1 and not a chapter open page.
        if !chapter_start_pages.contains(&page_num)
            && idx > 0
            && let Some(prev_last) = all_lines[idx - 1].last()
        {
            let prev_near_bottom = prev_last.y >= max_y - layout.leading_pt * 2.5;
            let first = &lines[0];
            let second = &lines[1];
            let first_w = (first.max_x - first.min_x).max(0.0);
            let first_unindented = line_is_unindented(first, page_num);
            let second_indented = line_is_indented(second, page_num);
            if prev_near_bottom
                && !is_heading_line(first)
                && !is_heading_line(prev_last)
                && first_unindented
                && second_indented
                && first_w > 0.0
                && first_w < body_w * 0.96
            {
                issues.push(WidowOrphanIssue {
                    page: page_num,
                    kind: BreakIssueKind::Widow,
                    snippet: truncate_snippet(&first.text, 64),
                });
            }
        }

        // Orphan check: bottom line starts a paragraph AND page_num + 1 begins unindented (continuation).
        let next_page_num = page_num + 1;
        if !chapter_start_pages.contains(&next_page_num)
            && idx + 1 < all_lines.len()
            && let Some(next_first) = all_lines[idx + 1].first()
        {
            let last = &lines[lines.len() - 1];
            let near_bottom = last.y >= max_y - layout.leading_pt * 2.2;
            let last_indented = line_is_indented(last, page_num);
            let next_unindented = line_is_unindented(next_first, next_page_num);
            // Also require the line to actually span most of the line width (not a short 1-line exclamation).
            let last_full_line = (last.max_x - last.min_x) > (body_w - indent_pt) * 0.78;
            if near_bottom
                && !is_heading_line(last)
                && !is_heading_line(next_first)
                && last_indented
                && last_full_line
                && next_unindented
            {
                issues.push(WidowOrphanIssue {
                    page: page_num,
                    kind: BreakIssueKind::Orphan,
                    snippet: truncate_snippet(&last.text, 64),
                });
            }
        }
    }

    issues
}

fn node_looks_like_static_index(node: &LiteraryNode) -> bool {
    let mut numeric_entries = 0usize;
    let mut checked_lines = 0usize;
    for b in node.blocks.iter().take(40) {
        let plain = b.plain_text();
        for line in plain.lines() {
            checked_lines += 1;
            if checked_lines > 80 {
                return false;
            }
            let trimmed = line.trim().trim_end_matches(['.', ',', ';', ')']);
            let last_tok = trimmed.split_whitespace().last().unwrap_or("");
            if !last_tok.is_empty()
                && last_tok.len() <= 9
                && last_tok.chars().any(|c| c.is_ascii_digit())
                && last_tok
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '-' | '–' | '—'))
            {
                numeric_entries += 1;
                if numeric_entries >= 3 {
                    return true;
                }
            }
        }
    }
    false
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn extract_body_lines(frame: &Frame, min_y_pt: f64, max_y_pt: f64) -> Vec<LineBox> {
    let mut spans: Vec<(f64, f64, f64, String)> = Vec::new();
    collect_text_spans(frame, Transform::identity(), min_y_pt, max_y_pt, &mut spans);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));

    let mut lines: Vec<LineBox> = Vec::new();
    for (y, x0, x1, txt) in spans {
        if let Some(prev) = lines.last_mut()
            && (y - prev.y).abs() <= 2.5
        {
            prev.min_x = prev.min_x.min(x0);
            prev.max_x = prev.max_x.max(x1);
            if !prev.text.is_empty() && !prev.text.ends_with(' ') && !txt.starts_with(' ') {
                prev.text.push(' ');
            }
            prev.text.push_str(&txt);
        } else {
            lines.push(LineBox {
                y,
                min_x: x0,
                max_x: x1,
                text: txt,
            });
        }
    }
    lines
}

fn measure_page_body_lines(
    frame: &Frame,
    layout: &LayoutSpec,
    min_y_pt: f64,
    max_y_pt: f64,
) -> (usize, f64) {
    let lines = extract_body_lines(frame, min_y_pt, max_y_pt);
    if lines.is_empty() {
        return (0, 0.0);
    }

    let body_top = layout.margin_top_mm * MM_TO_PT;
    let body_height = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        * MM_TO_PT)
        .max(1.0);
    let last_y = lines.last().map(|l| l.y).unwrap_or(body_top);
    let fill = ((last_y - body_top) / body_height).clamp(0.0, 1.0);
    (lines.len(), fill)
}

fn collect_text_spans(
    frame: &Frame,
    transform: Transform,
    min_y_pt: f64,
    max_y_pt: f64,
    out: &mut Vec<(f64, f64, f64, String)>,
) {
    for (pos, item) in frame.items() {
        let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                let child = local.pre_concat(group.transform);
                collect_text_spans(&group.frame, child, min_y_pt, max_y_pt, out);
            }
            FrameItem::Text(text) => {
                if text.text.trim().is_empty() {
                    continue;
                }
                let y = local.ty.to_pt();
                if y >= min_y_pt && y <= max_y_pt {
                    let x0 = local.tx.to_pt();
                    let width_pt: f64 = text
                        .glyphs
                        .iter()
                        .map(|g| g.x_advance.at(text.size).to_pt())
                        .sum();
                    out.push((y, x0, x0 + width_pt, text.text.to_string()));
                }
            }
            _ => {}
        }
    }
}
