use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use typst::foundations::{Label, Selector, Value};
use typst::introspection::{MetadataElem, PagedPosition};
use typst::layout::{Frame, FrameItem, Transform};
use typst_layout::PagedDocument;

use crate::images::{
    DpiSeverity, ImageDiagnostic, collect_image_occurrences_with_title, collect_image_usages,
    collect_source_captions, inspect_image_with_occurrences, inspect_layout_artwork,
};
use crate::impose::{
    ImpositionSpec, SignaturePlan, creep_excessive_structured_warning,
    imposition_plan_structured_warnings, parse_page_range_structured, plan_signatures_for_document,
    sheet_orientation_mismatch_structured_warning,
};
use crate::model::{
    AssetId, AssetStore, Block, ChapterStart, ImageSpec, LayoutSpec, LiteraryNode, MM_TO_PT,
    NodeId, PageDirection, PdfSourceInfo, PhysicalBook, TextDirection, Work,
};
use crate::structure::estimate_spine_thickness_mm;

pub use crate::warning_classify::{
    ImportSplitRule, OverflowSide, PageRangeErrorKind, StructuredWarning, SystemFontSkipReason,
    TypstFontSkipReason, WarningCode, WarningDetail, classify_warning, classify_warnings,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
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
    /// Uppercased opening drop-cap letter of this chapter's first eligible paragraph (`CI-6`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub opening_letter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ShortTrailingPage {
    pub node_id: NodeId,
    pub title: String,
    pub page: usize,
    pub trailing_lines: usize,
    pub trailing_fill_ratio: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BreakIssueKind {
    /// Last line of a paragraph stranded alone at the top of a page.
    Widow,
    /// First indented line of a multi-line paragraph stranded alone at the bottom of a page.
    Orphan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct WidowOrphanIssue {
    pub page: usize,
    pub kind: BreakIssueKind,
    pub snippet: String,
    /// Chapter node owning this page (`CI-4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub node_id: Option<NodeId>,
    /// Block index inside `node_id` matching the stranded line (`CI-4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SpecialPageKind {
    TitlePage,
    ContentsPage,
    DividerPage,
    AddedPage,
    EndPage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SpecialPageMarker {
    pub kind: SpecialPageKind,
    pub page: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub added_page_id: Option<String>,
    pub title: String,
}

/// Returns `true` for warnings that depend on the active `ImpositionSpec` / `paper_caliper_mm`
/// and must be refreshed whenever `set_imposition` runs without a full Typst recompile.
fn is_imposition_dependent_warning(code: WarningCode) -> bool {
    matches!(
        code,
        WarningCode::PageRangeApplied
            | WarningCode::PageRangeInvalid
            | WarningCode::CustomSignaturesMismatch
            | WarningCode::LeadingBlanksVersoStart
            | WarningCode::SheetOrientationMismatch
            | WarningCode::PagesScaledDown
            | WarningCode::SpineThick
            | WarningCode::InnerGutterNarrow
            | WarningCode::CreepExcessive
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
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
    /// Illustrations and layout artwork with low or critical effective print DPI (< 200 DPI).
    pub image_warnings: Vec<ImageDiagnostic>,
    pub signature_plan: SignaturePlan,
    /// If non-zero, the book spills past an exact multiple of full signatures by 1..=4 pages.
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub signature_overflow_pages: Option<usize>,
    /// Actionable layout, font, overflow, and binding-thickness warnings surfaced during compilation.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Machine-readable counterpart to `warnings` with stable `WarningCode` tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

impl BookDiagnostics {
    /// Appends a pre-structured warning to both `warnings` and `structured_warnings` directly
    /// without re-parsing its English prose.
    pub(crate) fn push_structured_warning(&mut self, structured: StructuredWarning) {
        self.warnings.push(structured.message.clone());
        self.structured_warnings.push(structured);
    }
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
    work: &Work,
    extra_assets: &AssetStore,
    continued_containers: &BTreeSet<NodeId>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    initial_warnings: Vec<StructuredWarning>,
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
    let mut image_first_page: HashMap<AssetId, usize> = HashMap::new();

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
                    added_page_id: None,
                    title: book.title.clone(),
                });
            }
            Some("contents-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::ContentsPage,
                    page: pos.page.get(),
                    node_id: None,
                    added_page_id: None,
                    title: title_opt.unwrap_or_else(|| book.toc.title.clone()),
                });
            }
            Some("divider-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::DividerPage,
                    page: pos.page.get(),
                    node_id: id,
                    added_page_id: None,
                    title: title_opt.unwrap_or_else(|| "Section Divider".to_string()),
                });
            }
            Some("added-page") => {
                let page_id = dict.get("added_id").ok().and_then(|v| match v {
                    Value::Str(s) => Some(s.as_str().to_string()),
                    _ => None,
                });
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::AddedPage,
                    page: pos.page.get(),
                    node_id: None,
                    added_page_id: page_id,
                    title: title_opt.unwrap_or_else(|| "Added Page".to_string()),
                });
            }
            Some("end-page") => {
                special_pages.push(SpecialPageMarker {
                    kind: SpecialPageKind::EndPage,
                    page: pos.page.get(),
                    node_id: None,
                    added_page_id: None,
                    title: title_opt.unwrap_or_else(|| "End of Volume".to_string()),
                });
            }
            Some("image") => {
                if let Some(asset) = dict.get("asset").ok().and_then(|v| match v {
                    Value::Str(s) => Some(AssetId(s.as_str().to_string())),
                    _ => None,
                }) {
                    image_first_page.entry(asset).or_insert(pos.page.get());
                }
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

        let opening_letter = nodes
            .iter()
            .find(|n| n.id == node_id)
            .and_then(|n| crate::typeset::chapter_opening_letter(n));
        chapters.push(ChapterMetrics {
            node_id,
            title,
            start_page,
            end_page,
            page_span,
            trailing_lines,
            trailing_fill_ratio,
            opening_letter,
        });
    }

    let mut heading_texts = std::collections::HashSet::new();
    for node in nodes {
        let resolved = titles_by_id
            .get(&node.id)
            .map(String::as_str)
            .unwrap_or(&node.title);
        let t = resolved.trim();
        if !t.is_empty() {
            heading_texts.insert(t.to_string());
        }
        collect_heading_texts(&node.blocks, &mut heading_texts);
    }
    let mut widows_and_orphans =
        detect_widows_and_orphans(document, &book.layout, &chapter_start_pages, &heading_texts);
    attach_widow_orphan_locations(&mut widows_and_orphans, &chapters, nodes);

    let mut referenced_images = BTreeMap::new();
    let mut image_usages = BTreeMap::new();
    let mut image_occurrences = BTreeMap::new();
    for node in nodes {
        let resolved = titles_by_id
            .get(&node.id)
            .map(String::as_str)
            .unwrap_or(&node.title);
        collect_source_captions(&node.blocks, &mut referenced_images);
        collect_image_usages(node.id, &node.blocks, &mut image_usages);
        collect_image_occurrences_with_title(
            node,
            resolved,
            image_overrides,
            &mut image_occurrences,
        );
    }
    let title_page_num = special_pages
        .iter()
        .find(|p| p.kind == SpecialPageKind::TitlePage)
        .map(|p| p.page);
    let end_page_num = special_pages
        .iter()
        .find(|p| p.kind == SpecialPageKind::EndPage)
        .map(|p| p.page);
    let divider_page_nums: HashMap<NodeId, usize> = special_pages
        .iter()
        .filter(|p| p.kind == SpecialPageKind::DividerPage)
        .filter_map(|p| p.node_id.map(|nid| (nid, p.page)))
        .collect();
    let added_page_nums: HashMap<&str, usize> = special_pages
        .iter()
        .filter(|p| p.kind == SpecialPageKind::AddedPage)
        .filter_map(|p| p.added_page_id.as_deref().map(|id| (id, p.page)))
        .collect();
    let chapter_start_map: HashMap<NodeId, usize> =
        chapters.iter().map(|c| (c.node_id, c.start_page)).collect();
    let export_names: HashMap<AssetId, String> =
        crate::images::compute_book_asset_export_names(work)
            .into_iter()
            .collect();
    let image_warnings = referenced_images
        .iter()
        .filter_map(|(id, source_caption)| {
            let asset = work.assets.get(id)?;
            let spec = image_overrides
                .get(id)
                .unwrap_or(crate::model::ImageSpec::default_ref());
            let occurrences = image_occurrences.remove(id).unwrap_or_default();
            let mut diag = inspect_image_with_occurrences(
                id,
                asset,
                spec,
                &book.layout,
                source_caption.clone(),
                occurrences,
            );
            if let Some(node_ids) = image_usages.remove(&diag.asset_id) {
                diag.used_in_node_ids = node_ids;
            }
            diag.export_name = export_names.get(&diag.asset_id).cloned();
            diag.page = image_first_page.get(&diag.asset_id).copied();
            Some(diag)
        })
        .chain(
            inspect_layout_artwork(work, extra_assets, book, nodes, continued_containers)
                .into_iter()
                .map(|mut diag| {
                    diag.page = match diag.role {
                        crate::images::ImageRole::TitlePage => title_page_num,
                        crate::images::ImageRole::EndPage => end_page_num,
                        crate::images::ImageRole::DividerPage => diag
                            .node_id
                            .and_then(|nid| divider_page_nums.get(&nid).copied()),
                        crate::images::ImageRole::DropCap => diag
                            .node_id
                            .and_then(|nid| chapter_start_map.get(&nid).copied())
                            .or_else(|| chapters.first().map(|c| c.start_page)),
                        crate::images::ImageRole::AddedPage => diag
                            .added_page_id
                            .as_deref()
                            .and_then(|id| added_page_nums.get(id).copied()),
                        crate::images::ImageRole::ChapterHeadingOrnament => {
                            chapters.first().map(|c| c.start_page)
                        }
                        crate::images::ImageRole::SceneBreak
                        | crate::images::ImageRole::Illustration => {
                            image_first_page.get(&diag.asset_id).copied()
                        }
                    };
                    diag
                }),
        )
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

    let mut structured_warnings = initial_warnings;
    if let Some(ref raw_range) = imposition.page_range
        && !raw_range.trim().is_empty()
        && let Err(warn) = parse_page_range_structured(raw_range, total_pages)
    {
        structured_warnings.push(warn);
    }
    structured_warnings.extend(imposition_plan_structured_warnings(total_pages, imposition));
    structured_warnings.extend(sheet_orientation_mismatch_structured_warning(
        imposition,
        Some((book.layout.trim_width_mm, book.layout.trim_height_mm)),
        true,
    ));
    if estimated_spine_mm > 40.0 {
        structured_warnings.push(StructuredWarning::spine_thick(
            estimated_spine_mm,
            40.0,
            false,
        ));
    }
    structured_warnings.extend(creep_excessive_structured_warning(
        imposition,
        book.paper_caliper_mm,
        &signature_plan,
        book.layout.margin_inner_mm,
    ));
    let min_safe_gutter_mm = (estimated_spine_mm * 0.35 + 4.0).max(8.0);
    if book.layout.margin_inner_mm < min_safe_gutter_mm {
        structured_warnings.push(StructuredWarning::inner_gutter_narrow(
            book.layout.margin_inner_mm,
            estimated_spine_mm,
            min_safe_gutter_mm,
        ));
    }
    if book.layout.margin_outer_mm < 5.0
        || book.layout.margin_top_mm < 5.0
        || book.layout.margin_bottom_mm < 5.0
    {
        structured_warnings.push(StructuredWarning::outer_margins_narrow(
            book.layout.margin_outer_mm,
            book.layout.margin_top_mm,
            book.layout.margin_bottom_mm,
            5.0,
        ));
    }
    let (cell_avail_w, cell_avail_h) = imposition.cell_available_mm();
    if imposition.scaling_mode == crate::impose::ScalingMode::Original
        && (book.layout.trim_width_mm > cell_avail_w + 0.2
            || book.layout.trim_height_mm > cell_avail_h + 0.2)
    {
        structured_warnings.push(StructuredWarning::pages_scaled_down_layout(
            book.layout.trim_width_mm,
            book.layout.trim_height_mm,
            cell_avail_w,
            cell_avail_h,
            imposition.format,
        ));
    }
    for node in nodes {
        let low = node.title.trim().to_ascii_lowercase();
        if (low == "index" || low.starts_with("index ")) && node_looks_like_static_index(node) {
            structured_warnings.push(StructuredWarning::static_index_pages(
                node.id.0,
                node.title.clone(),
            ));
        }
    }
    detect_line_overflows(document, &book.layout, &mut structured_warnings);
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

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
        structured_warnings,
    }
}

/// Returns a structured pre-impose oversize warning if the largest page in `pdf_info`, turned by
/// `source_rotation`, exceeds the configured imposition sheet cell under `ScalingMode::Original`.
pub(crate) fn pdf_oversize_structured_warning(
    pdf_info: &PdfSourceInfo,
    imposition: &ImpositionSpec,
) -> Option<StructuredWarning> {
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
    Some(StructuredWarning::pages_scaled_down_pdf(
        max_w,
        max_h,
        cell_avail_w,
        cell_avail_h,
        imposition.format,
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

    let mut structured_warnings = classify_warnings(import_warnings);
    if let Some(ref raw_range) = imposition.page_range
        && !raw_range.trim().is_empty()
        && let Err(warn) = parse_page_range_structured(raw_range, total_pages)
    {
        structured_warnings.push(warn);
    }
    structured_warnings.extend(imposition_plan_structured_warnings(total_pages, imposition));
    structured_warnings.extend(sheet_orientation_mismatch_structured_warning(
        imposition,
        Some((pdf_info.page_width_mm, pdf_info.page_height_mm)),
        false,
    ));
    if estimated_spine_mm > 40.0 {
        structured_warnings.push(StructuredWarning::spine_thick(
            estimated_spine_mm,
            40.0,
            true,
        ));
    }
    if let Some(w) = pdf_oversize_structured_warning(pdf_info, imposition) {
        structured_warnings.push(w);
    }
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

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
        structured_warnings,
    }
}

/// Refreshes all imposition-dependent fields (`signature_plan`, `signature_overflow_pages`,
/// `estimated_spine_mm`, imposition warnings, and `structured_warnings`) on a cached
/// `BookDiagnostics` when `set_imposition` changes without requiring a full Typst recompile.
pub fn refresh_imposition_diagnostics(
    diag: &mut BookDiagnostics,
    layout: &LayoutSpec,
    pdf_source: Option<&PdfSourceInfo>,
    imposition: &ImpositionSpec,
    paper_caliper_mm: f64,
) {
    let total_pages = diag.total_pages;
    let plan = plan_signatures_for_document(total_pages, imposition);
    let full_sig_pages = imposition
        .sheets_per_signature
        .clamp(1, crate::impose::MAX_SHEETS_PER_SIGNATURE)
        * imposition.format.pages_per_sheet();
    let rem = plan.logical_pages % full_sig_pages;
    diag.signature_overflow_pages = if plan.logical_pages > full_sig_pages && rem > 0 {
        Some(rem)
    } else {
        None
    };
    diag.estimated_spine_mm = estimate_spine_thickness_mm(plan.padded_pages, paper_caliper_mm);
    diag.signature_plan = plan;

    // Retain non-imposition warnings by their stored structured codes when available, so
    // arbitrary text in General/Typst warnings is never misclassified and dropped on refresh.
    if diag.structured_warnings.len() == diag.warnings.len() {
        let mut kept_w = Vec::with_capacity(diag.warnings.len());
        let mut kept_sw = Vec::with_capacity(diag.structured_warnings.len());
        for (w, sw) in diag
            .warnings
            .drain(..)
            .zip(diag.structured_warnings.drain(..))
        {
            if !is_imposition_dependent_warning(sw.code) {
                kept_w.push(w);
                kept_sw.push(sw);
            }
        }
        diag.warnings = kept_w;
        diag.structured_warnings = kept_sw;
    } else {
        diag.warnings
            .retain(|w| !is_imposition_dependent_warning(classify_warning(w).code));
        diag.structured_warnings = classify_warnings(&diag.warnings);
    }

    if let Some(ref raw_range) = imposition.page_range
        && !raw_range.trim().is_empty()
        && let Err(warn) = parse_page_range_structured(raw_range, total_pages)
    {
        diag.push_structured_warning(warn);
    }
    for w in imposition_plan_structured_warnings(total_pages, imposition) {
        diag.push_structured_warning(w);
    }
    let orientation_source = match pdf_source {
        Some(pdf_info) => (
            Some((pdf_info.page_width_mm, pdf_info.page_height_mm)),
            false,
        ),
        None => (Some((layout.trim_width_mm, layout.trim_height_mm)), true),
    };
    if let Some(w) = sheet_orientation_mismatch_structured_warning(
        imposition,
        orientation_source.0,
        orientation_source.1,
    ) {
        diag.push_structured_warning(w);
    }

    if diag.estimated_spine_mm > 40.0 {
        diag.push_structured_warning(StructuredWarning::spine_thick(
            diag.estimated_spine_mm,
            40.0,
            pdf_source.is_some(),
        ));
    }

    if let Some(pdf_info) = pdf_source {
        if let Some(w) = pdf_oversize_structured_warning(pdf_info, imposition) {
            diag.push_structured_warning(w);
        }
    } else {
        if let Some(w) = creep_excessive_structured_warning(
            imposition,
            paper_caliper_mm,
            &diag.signature_plan,
            layout.margin_inner_mm,
        ) {
            diag.push_structured_warning(w);
        }
        let min_safe_gutter_mm = (diag.estimated_spine_mm * 0.35 + 4.0).max(8.0);
        if layout.margin_inner_mm < min_safe_gutter_mm {
            diag.push_structured_warning(StructuredWarning::inner_gutter_narrow(
                layout.margin_inner_mm,
                diag.estimated_spine_mm,
                min_safe_gutter_mm,
            ));
        }
        let (cell_avail_w, cell_avail_h) = imposition.cell_available_mm();
        if imposition.scaling_mode == crate::impose::ScalingMode::Original
            && (layout.trim_width_mm > cell_avail_w + 0.2
                || layout.trim_height_mm > cell_avail_h + 0.2)
        {
            diag.push_structured_warning(StructuredWarning::pages_scaled_down_layout(
                layout.trim_width_mm,
                layout.trim_height_mm,
                cell_avail_w,
                cell_avail_h,
                imposition.format,
            ));
        }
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
    warnings: &mut Vec<StructuredWarning>,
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
                    warnings.push(StructuredWarning::line_overflow(
                        page_num,
                        over_mm,
                        line.max_x > trim_w_pt,
                        OverflowSide::Right,
                        truncate_snippet(&line.text, 48),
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
                    warnings.push(StructuredWarning::line_overflow(
                        page_num,
                        over_mm,
                        line.min_x < 0.0,
                        OverflowSide::Left,
                        truncate_snippet(&line.text, 48),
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
        warnings.push(StructuredWarning::line_overflow_summary(
            suppressed,
            MAX_REPORTED,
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
                    node_id: None,
                    block_index: None,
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
                    node_id: None,
                    block_index: None,
                });
            }
        }
    }

    issues
}

fn normalize_ws_for_match(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Resolves each widow/orphan issue's owning chapter `node_id` and paragraph `block_index` (`CI-4`).
/// Checks every chapter overlapping the page (supporting `SamePage` chapter starts) and leaves
/// `block_index` as `None` whenever more than one paragraph matches an ambiguous snippet.
fn attach_widow_orphan_locations(
    issues: &mut [WidowOrphanIssue],
    chapters: &[ChapterMetrics],
    nodes: &[&LiteraryNode],
) {
    if issues.is_empty() || chapters.is_empty() {
        return;
    }
    let nodes_by_id: HashMap<NodeId, &LiteraryNode> = nodes.iter().map(|n| (n.id, *n)).collect();
    for issue in issues.iter_mut() {
        let overlapping: Vec<&ChapterMetrics> = chapters
            .iter()
            .filter(|c| issue.page >= c.start_page && issue.page <= c.end_page)
            .collect();
        let candidates: Vec<&ChapterMetrics> = if !overlapping.is_empty() {
            overlapping
        } else if let Some(last) = chapters.iter().rfind(|c| c.start_page <= issue.page) {
            vec![last]
        } else {
            continue;
        };

        let fallback_owner = match issue.kind {
            BreakIssueKind::Widow => candidates.first().map(|c| c.node_id),
            BreakIssueKind::Orphan => candidates.last().map(|c| c.node_id),
        };
        issue.node_id = fallback_owner;

        let clean_snippet = issue.snippet.trim_end_matches('…').trim();
        let needle = normalize_ws_for_match(clean_snippet);
        if needle.is_empty() {
            continue;
        }

        let mut exact_matches: Vec<(NodeId, usize)> = Vec::new();
        let mut fallback_matches: Vec<(NodeId, usize)> = Vec::new();
        for ch in &candidates {
            let Some(node) = nodes_by_id.get(&ch.node_id) else {
                continue;
            };
            for (bi, block) in node.blocks.iter().enumerate() {
                if !matches!(block, Block::Paragraph { .. }) {
                    continue;
                }
                let hay = normalize_ws_for_match(&block.plain_text());
                if hay.is_empty() {
                    continue;
                }
                let exact_edge = match issue.kind {
                    BreakIssueKind::Widow => hay.ends_with(&needle),
                    BreakIssueKind::Orphan => hay.starts_with(&needle),
                };
                if exact_edge {
                    exact_matches.push((ch.node_id, bi));
                } else if hay.contains(&needle) {
                    fallback_matches.push((ch.node_id, bi));
                }
            }
        }

        if exact_matches.len() == 1 {
            let (nid, bi) = exact_matches[0];
            issue.node_id = Some(nid);
            issue.block_index = Some(bi);
        } else if exact_matches.is_empty() && fallback_matches.len() == 1 {
            let (nid, bi) = fallback_matches[0];
            issue.node_id = Some(nid);
            issue.block_index = Some(bi);
        } else {
            // Multiple matches (or zero): never guess an ambiguous paragraph index.
            issue.block_index = None;
        }
    }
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
                    .all(|c| c.is_ascii_digit() || matches!(c, '-' | '\u{2013}' | '\u{2014}'))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_warning_respects_fixed_prefixes_over_embedded_book_text() {
        let overflow = classify_warning(
            "page 12: line overflows right margin by 3.2 mm: \"creep_mm scaled down trim_marks is enabled\"",
        );
        assert_eq!(overflow.code, WarningCode::LineOverflow);

        let index = classify_warning(
            "node 7 ('Creep_mm & Scaled Down Index') appears to contain static page numbers from the source edition that will not match newly typeset pages",
        );
        assert_eq!(index.code, WarningCode::StaticIndexPages);

        let range_too_big = classify_warning("page_range selects more than 10000 pages");
        assert_eq!(range_too_big.code, WarningCode::PageRangeInvalid);

        let range_dups = classify_warning(
            "page_range selects 2 duplicate page(s) (e.g. p. 3, p. 4) which will print more than once",
        );
        assert_eq!(range_dups.code, WarningCode::PageRangeApplied);

        let overflow_summary =
            classify_warning("… and 4 more page(s) with line overflows (showing first 10)");
        assert_eq!(overflow_summary.code, WarningCode::LineOverflow);
        assert_eq!(
            overflow_summary.detail,
            Some(WarningDetail::LineOverflowSummary {
                additional_pages: 4
            })
        );

        let creep = classify_warning(
            "creep (6.00 mm) approaches or exceeds margin_inner_mm (8.0 mm); innermost sheets are clipped at the spine fold and text near the gutter may clip",
        );
        assert_eq!(creep.code, WarningCode::CreepExcessive);

        let font_scaled = classify_warning(
            "requested font 'Scaled Down Sans' is not loaded (loaded: Liberation Serif); Typst fell back to another font",
        );
        assert_eq!(font_scaled.code, WarningCode::General);

        let font_trim = classify_warning(
            "requested font 'trim_marks is enabled' is not loaded (loaded: Liberation Serif); Typst fell back to another font",
        );
        assert_eq!(font_trim.code, WarningCode::General);
    }

    #[test]
    fn attach_widow_orphan_locations_resolves_node_and_block_index() {
        use crate::model::{Inline, NodeKind};

        let nodes = [
            LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Chapter,
                title: "First".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text(
                        "Opening paragraph of chapter one.".into(),
                    )]),
                    Block::paragraph(vec![Inline::Text(
                        "Trailing solitary widow sentence at the top of page three.".into(),
                    )]),
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(20),
                kind: NodeKind::Chapter,
                title: "Second".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Orphan line opening chapter two on page six.".into(),
                )])],
                children: Vec::new(),
            },
        ];
        let chapters = vec![
            ChapterMetrics {
                node_id: NodeId(10),
                title: "First".into(),
                start_page: 1,
                end_page: 4,
                page_span: 4,
                trailing_lines: 3,
                trailing_fill_ratio: 0.2,
                opening_letter: Some("O".into()),
            },
            ChapterMetrics {
                node_id: NodeId(20),
                title: "Second".into(),
                start_page: 5,
                end_page: 8,
                page_span: 4,
                trailing_lines: 8,
                trailing_fill_ratio: 0.4,
                opening_letter: Some("O".into()),
            },
        ];
        let mut issues = vec![
            WidowOrphanIssue {
                kind: BreakIssueKind::Widow,
                page: 3,
                snippet: "solitary widow sentence".into(),
                node_id: None,
                block_index: None,
            },
            WidowOrphanIssue {
                kind: BreakIssueKind::Orphan,
                page: 6,
                snippet: "Orphan line opening chapter two".into(),
                node_id: None,
                block_index: None,
            },
        ];
        let node_refs: Vec<&LiteraryNode> = nodes.iter().collect();
        attach_widow_orphan_locations(&mut issues, &chapters, &node_refs);
        assert_eq!(issues[0].node_id, Some(NodeId(10)));
        assert_eq!(issues[0].block_index, Some(1));
        assert_eq!(issues[1].node_id, Some(NodeId(20)));
        assert_eq!(issues[1].block_index, Some(0));
    }

    #[test]
    fn attach_widow_orphan_locations_handles_same_page_overlap_and_ambiguous_snippets() {
        use crate::model::{Inline, NodeKind};

        let nodes = [
            LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Chapter,
                title: "First".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("She nodded and said yes.".into())]),
                    Block::paragraph(vec![Inline::Text("He smiled and said yes.".into())]),
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(20),
                kind: NodeKind::Chapter,
                title: "Second".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Distinct opening line of the same-page continuation chapter.".into(),
                )])],
                children: Vec::new(),
            },
        ];
        // Both chapters overlap page 4 (SamePage chapter start).
        let chapters = vec![
            ChapterMetrics {
                node_id: NodeId(10),
                title: "First".into(),
                start_page: 1,
                end_page: 4,
                page_span: 4,
                trailing_lines: 6,
                trailing_fill_ratio: 0.3,
                opening_letter: Some("S".into()),
            },
            ChapterMetrics {
                node_id: NodeId(20),
                title: "Second".into(),
                start_page: 4,
                end_page: 7,
                page_span: 4,
                trailing_lines: 8,
                trailing_fill_ratio: 0.4,
                opening_letter: Some("D".into()),
            },
        ];
        let mut issues = vec![
            // Ambiguous short widow snippet matching both paragraphs in chapter 10.
            WidowOrphanIssue {
                kind: BreakIssueKind::Widow,
                page: 4,
                snippet: "said yes.".into(),
                node_id: None,
                block_index: None,
            },
            // Orphan on page 4 belonging to chapter 20 (second chapter overlapping page 4).
            WidowOrphanIssue {
                kind: BreakIssueKind::Orphan,
                page: 4,
                snippet: "Distinct opening line of the same-page".into(),
                node_id: None,
                block_index: None,
            },
        ];
        let node_refs: Vec<&LiteraryNode> = nodes.iter().collect();
        attach_widow_orphan_locations(&mut issues, &chapters, &node_refs);

        assert_eq!(issues[0].node_id, Some(NodeId(10)));
        assert_eq!(
            issues[0].block_index, None,
            "ambiguous short snippet must not guess a block_index"
        );
        assert_eq!(
            issues[1].node_id,
            Some(NodeId(20)),
            "same-page continuation chapter overlapping page 4 must be matched"
        );
        assert_eq!(issues[1].block_index, Some(0));
    }
}
