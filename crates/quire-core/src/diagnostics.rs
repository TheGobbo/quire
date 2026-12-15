use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use typst::foundations::{Dict, Label, Selector, Value};
use typst::introspection::{MetadataElem, PagedPosition};
use typst::layout::{Frame, FrameItem, Transform};
use typst_layout::PagedDocument;

use crate::images::{
    DpiSeverity, ImageDiagnostic, PrintedDecorations, collect_image_occurrences_with_title,
    collect_image_usages, collect_source_captions, inspect_image_with_occurrences,
    inspect_placed_artwork,
};
use crate::impose::{
    ImpositionSpec, PageSource, SignaturePlan, book_print_warnings, plan_signatures_for_document,
    recommended_gutter_mm,
};
use crate::model::{
    AssetId, AssetStore, Block, ChapterStart, ImageSpec, LayoutSpec, LiteraryNode, MM_TO_PT,
    NodeId, PageDirection, PdfSourceInfo, PhysicalBook, TextDirection, Work,
};
use crate::structure::estimate_spine_thickness_mm;
use crate::typeset::markup::GlyphSources;
use crate::typeset::{FontRegistry, MissingGlyphTracker};

pub use crate::warning_classify::{
    ImportSplitRule, OverflowSide, PageRangeErrorKind, SignatureMargin, SourceBlock,
    StructuredWarning, SystemFontSkipReason, TypstFontSkipReason, WarningCode, WarningDetail,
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
    /// Uppercased opening drop-cap letter of this chapter's first eligible paragraph.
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
    /// Chapter node owning this page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub node_id: Option<NodeId>,
    /// Block index inside `node_id` matching the stranded line.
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
            | WarningCode::UniformSignaturePadding
            | WarningCode::EmptySignaturePass
            | WarningCode::SheetOrientationMismatch
            | WarningCode::PagesScaledDown
            | WarningCode::SpineThick
            | WarningCode::InnerGutterNarrow
            | WarningCode::CreepExcessive
            | WarningCode::TrimMarksSuppressed
            | WarningCode::MixedSizeMarksSuppressed
            | WarningCode::MixedPageSizes
            | WarningCode::SpineBoundsSuppressed
            | WarningCode::BackPageClipped
            | WarningCode::CreepClipsPage
            | WarningCode::CreepLimited
            | WarningCode::PageSidesSwapped
            | WarningCode::SewingTapeIgnored
            | WarningCode::BackMarksClipped
            | WarningCode::CollationMarksDense
            | WarningCode::CollationMarksObscured
            | WarningCode::SewingMarksSuppressed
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
    /// Printed pages of chapter figures, keyed by ImageSpec occurrence rather than shared asset.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub image_pages: BTreeMap<String, usize>,
    pub signature_plan: SignaturePlan,
    /// If present, the final signature of `signature_plan` carries only 1..=4 placed pages.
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
    /// without re-parsing its English prose, keeping non-imposition warnings ordered ahead of
    /// imposition-dependent warnings so fresh compiles and `refresh_imposition_diagnostics`
    /// always emit the exact same deterministic order.
    pub(crate) fn push_structured_warning(&mut self, structured: StructuredWarning) {
        if is_imposition_dependent_warning(structured.code) {
            self.warnings.push(structured.message.clone());
            self.structured_warnings.push(structured);
        } else {
            let insert_at = self
                .structured_warnings
                .iter()
                .position(|w| is_imposition_dependent_warning(w.code))
                .unwrap_or(self.structured_warnings.len());
            let msg = structured.message.clone();
            self.structured_warnings.insert(insert_at, structured);
            if insert_at <= self.warnings.len() {
                self.warnings.insert(insert_at, msg);
            } else {
                self.warnings = self
                    .structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();
            }
        }
    }
}

/// Returns `Some(n)` (`1..=4`) when a multi-signature plan's final signature carries only `1..=4`
/// placed pages past the preceding signatures in `plan.sheets_per_sig`.
fn compute_signature_overflow_pages(plan: &SignaturePlan) -> Option<usize> {
    if plan.sheets_per_sig.len() <= 1 || plan.pages_per_sheet == 0 {
        return None;
    }
    // Flyleaves are on the outside of the block. Padding can be on either
    // side of the text, so the total number of placed pages is not its end.
    let last_capacity = plan.sheets_per_sig.last()? * plan.pages_per_sheet;
    let start = plan.padded_pages.saturating_sub(last_capacity);
    let text_start = plan.content_start();
    let text_end = text_start + plan.logical_pages;
    let trailing = plan.front_flyleaf_pages.saturating_sub(start)
        + text_end.saturating_sub(start.max(text_start))
        + plan.back_flyleaf_pages.min(last_capacity);
    (1..=4).contains(&trailing).then_some(trailing)
}

/// Emits all imposition-dependent structured warnings in one canonical order shared by
/// `analyze_document`, `analyze_pdf_document`, and `refresh_imposition_diagnostics`.
fn collect_imposition_structured_warnings(
    total_pages: usize,
    source: PageSource<'_>,
    imposition: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_plan: &SignaturePlan,
) -> Vec<StructuredWarning> {
    let mut out = book_print_warnings(
        total_pages,
        imposition,
        paper_caliper_mm,
        signature_plan,
        source,
    );
    if let (Some((inner, _)), Some((width, height))) = (source.margins, source.nominal) {
        // The reading file has the full sequence, independent of the press selection or padding.
        let reading_spine = estimate_spine_thickness_mm(total_pages, paper_caliper_mm);
        if reading_spine > crate::policy::SPINE_THICKNESS_WARNING_MM {
            out.push(StructuredWarning::reading_spine_thick(
                reading_spine,
                crate::policy::SPINE_THICKNESS_WARNING_MM,
            ));
        }
        let recommended = recommended_gutter_mm(reading_spine);
        if inner < recommended {
            out.push(StructuredWarning::inner_gutter_narrow(
                inner,
                reading_spine,
                recommended,
            ));
        }
        let (cell_avail_w, cell_avail_h) = imposition.cell_available_mm();
        if imposition.scaling_mode == crate::impose::ScalingMode::Original
            && (width > cell_avail_w + 0.2 || height > cell_avail_h + 0.2)
        {
            out.push(StructuredWarning::pages_scaled_down_layout(
                width,
                height,
                cell_avail_w,
                cell_avail_h,
                imposition.format,
            ));
        }
    }
    out
}

fn visit_markers(
    document: &PagedDocument,
    mut visit: impl FnMut(Option<&str>, &Dict, PagedPosition),
) {
    let label =
        Label::new(typst::utils::PicoStr::constant("quire-marker")).expect("valid static label");
    let markers = document
        .introspector()
        .elements()
        .query(&Selector::Label(label));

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
        visit(kind, dict, pos);
    }
}

/// A window can begin in the middle of a chapter. Restore manuscript block indices
/// before returning its markers to the caller.
pub(crate) fn preview_image_pages(
    document: &PagedDocument,
    block_base: usize,
    page_base: usize,
) -> BTreeMap<String, usize> {
    let mut pages = BTreeMap::new();
    visit_markers(document, |kind, dict, pos| {
        if kind != Some("image") {
            return;
        }
        let Ok(Value::Str(key)) = dict.get("occurrence") else {
            return;
        };
        let key = if block_base == 0 {
            key.as_str().to_owned()
        } else {
            let Some((node, mut path)) = ImageSpec::parse_occurrence_key(key.as_str()) else {
                return;
            };
            let Some(first) = path.first_mut() else {
                return;
            };
            *first += block_base;
            ImageSpec::occurrence_key_path(node, &path)
        };
        pages.entry(key).or_insert(page_base + pos.page.get());
    });
    pages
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
    analyze_document_with_sources(
        document,
        None,
        book,
        nodes,
        titles_by_id,
        work,
        extra_assets,
        continued_containers,
        image_overrides,
        imposition,
        initial_warnings,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn analyze_document_with_sources(
    document: &PagedDocument,
    sources: Option<&GlyphSources<'_>>,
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
    let mut starts: HashMap<NodeId, PagedPosition> = HashMap::new();
    let mut ends: HashMap<NodeId, PagedPosition> = HashMap::new();
    let mut order: Vec<NodeId> = Vec::new();
    let mut chapter_start_pages = std::collections::HashSet::new();
    let mut special_pages: Vec<SpecialPageMarker> = Vec::new();
    let mut decorations = PrintedDecorations::default();
    let mut image_first_page: HashMap<AssetId, usize> = HashMap::new();
    let mut image_pages = BTreeMap::new();

    visit_markers(document, |kind, dict, pos| {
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
            Some("heading-ornament") => {
                decorations.heading.get_or_insert(pos.page.get());
            }
            Some("scene-ornament") => {
                decorations.scene.get_or_insert(pos.page.get());
            }
            Some("illustrated-initial") => {
                if let Ok(Value::Str(asset)) = dict.get("asset")
                    && let Ok(Value::Int(lines)) = dict.get("lines")
                    && let Ok(lines) = u8::try_from(*lines)
                {
                    decorations.record_initial(
                        id,
                        AssetId(asset.as_str().to_owned()),
                        lines,
                        pos.page.get(),
                    );
                }
            }
            Some("image") => {
                if let Ok(Value::Str(key)) = dict.get("occurrence") {
                    image_pages
                        .entry(key.as_str().to_string())
                        .or_insert(pos.page.get());
                }
                if let Some(asset) = dict.get("asset").ok().and_then(|v| match v {
                    Value::Str(s) => Some(AssetId(s.as_str().to_string())),
                    _ => None,
                }) {
                    image_first_page.entry(asset).or_insert(pos.page.get());
                }
            }
            _ => {}
        }
    });
    special_pages.sort_by_key(|m| m.page);

    let body_min_y = book.layout.margin_top_mm * MM_TO_PT - 1.5;
    let body_max_y = (book.layout.trim_height_mm - book.layout.margin_bottom_mm) * MM_TO_PT + 3.0;
    let mut structured_warnings = initial_warnings;
    for warning in &mut structured_warnings {
        match &warning.detail {
            Some(WarningDetail::UnreadableImage { asset_id, .. }) => {
                warning.page = image_first_page.get(&AssetId(asset_id.clone())).copied();
            }
            Some(
                WarningDetail::ChapterLeadingLimited { node_id, .. }
                | WarningDetail::DropCapSkipped { node_id, .. },
            ) => {
                warning.page = starts.get(&NodeId(*node_id)).map(|pos| pos.page.get());
            }
            _ => {}
        }
    }
    let page_summaries = summarize_pages(
        document,
        &book.layout,
        0..total_pages,
        0,
        None,
        sources,
        &mut structured_warnings,
    );

    let blank_verso_pages: Vec<usize> = page_summaries
        .iter()
        .enumerate()
        .filter_map(|(idx, summary)| {
            (!summary.has_any_text && !summary.has_visual).then_some(idx + 1)
        })
        .collect();

    let nodes_by_id: HashMap<NodeId, &LiteraryNode> = nodes.iter().map(|n| (n.id, *n)).collect();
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

        let end_page_idx = end_page.saturating_sub(1);
        let (trailing_lines, trailing_fill_ratio) =
            if let Some(summary) = page_summaries.get(end_page_idx) {
                let min_y_pt = if start_page == end_page {
                    start_pos.point.y.to_pt() - 1.0
                } else {
                    body_min_y
                };
                let max_y_pt = (end_pos.point.y.to_pt() + 2.0).min(body_max_y);
                if min_y_pt >= body_min_y {
                    measure_lines_in_range(&summary.body_lines, &book.layout, min_y_pt, max_y_pt)
                } else if let Some(page) = document.pages().get(end_page_idx) {
                    measure_page_body_lines(&page.frame, &book.layout, min_y_pt, max_y_pt)
                } else {
                    (0, 0.0)
                }
            } else {
                (0, 0.0)
            };

        let title = titles_by_id
            .get(&node_id)
            .cloned()
            .unwrap_or_else(|| format!("Node {}", node_id.0));

        let has_visual_on_end = page_summaries
            .get(end_page_idx)
            .is_some_and(|s| s.has_visual);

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

        let opening_letter = nodes_by_id
            .get(&node_id)
            .and_then(|n| crate::typeset::markup::opening_letter(n, image_overrides))
            .map(|ch| ch.to_string());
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
    let mut widows_and_orphans = detect_widows_and_orphans_from_summaries(
        &page_summaries,
        &book.layout,
        &chapter_start_pages,
        &heading_texts,
    );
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
    let export_names: HashMap<AssetId, String> =
        crate::images::compute_book_asset_export_names(work)
            .into_iter()
            .collect();
    let mut image_warnings: Vec<_> = referenced_images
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
            diag.locate_illustration(&image_pages);
            Some(diag)
        })
        .chain(
            inspect_placed_artwork(
                work,
                extra_assets,
                book,
                nodes,
                continued_containers,
                Some(&decorations),
            )
            .into_iter()
            .map(|mut diag| {
                diag.page = match diag.role {
                    crate::images::ImageRole::TitlePage => title_page_num,
                    crate::images::ImageRole::EndPage => end_page_num,
                    crate::images::ImageRole::DividerPage => diag
                        .node_id
                        .and_then(|nid| divider_page_nums.get(&nid).copied()),
                    crate::images::ImageRole::AddedPage => diag
                        .added_page_id
                        .as_deref()
                        .and_then(|id| added_page_nums.get(id).copied()),
                    crate::images::ImageRole::ChapterHeadingOrnament
                    | crate::images::ImageRole::SceneBreak
                    | crate::images::ImageRole::DropCap
                    | crate::images::ImageRole::Illustration => diag.page,
                };
                diag
            }),
        )
        .filter(|d| d.severity != DpiSeverity::Ok)
        .collect();
    image_warnings.sort_by_key(|d| d.page.unwrap_or(usize::MAX));

    let signature_plan = plan_signatures_for_document(total_pages, imposition);
    let signature_overflow_pages = compute_signature_overflow_pages(&signature_plan);
    let estimated_spine_mm =
        estimate_spine_thickness_mm(signature_plan.padded_pages, book.paper_caliper_mm);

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
    for node in nodes {
        let low = node.title.trim().to_ascii_lowercase();
        if (low == "index" || low.starts_with("index ")) && node_looks_like_static_index(node) {
            structured_warnings.push(
                StructuredWarning::static_index_pages(node.id.0, node.title.clone())
                    .on_page(starts.get(&node.id).map(|pos| pos.page.get())),
            );
        }
    }
    detect_line_overflows_from_summaries(
        &page_summaries,
        &book.layout,
        0..total_pages,
        0,
        &mut structured_warnings,
    );
    crate::impose::locate_text_warnings(&mut structured_warnings, imposition, &signature_plan);
    structured_warnings.extend(collect_imposition_structured_warnings(
        total_pages,
        PageSource::for_manuscript(&book.layout, &blank_verso_pages),
        imposition,
        book.paper_caliper_mm,
        &signature_plan,
    ));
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
        image_pages,
        signature_plan,
        signature_overflow_pages,
        warnings,
        structured_warnings,
    }
}

/// Computes exact imposition and spine diagnostics for an imported pre-typeset PDF without
/// running Typst typesetting.
pub fn analyze_pdf_document(
    pdf_info: &PdfSourceInfo,
    book: &PhysicalBook,
    imposition: &ImpositionSpec,
    import_warnings: &[StructuredWarning],
) -> BookDiagnostics {
    let total_pages = pdf_info.page_count;
    let signature_plan = plan_signatures_for_document(total_pages, imposition);
    let signature_overflow_pages = compute_signature_overflow_pages(&signature_plan);
    let estimated_spine_mm =
        estimate_spine_thickness_mm(signature_plan.padded_pages, book.paper_caliper_mm);

    // The import report describes the whole PDF. Its selected pages can have a different size range.
    let mut structured_warnings: Vec<_> = import_warnings
        .iter()
        .filter(|w| w.code != WarningCode::MixedPageSizes)
        .cloned()
        .collect();
    structured_warnings.extend(collect_imposition_structured_warnings(
        total_pages,
        PageSource::for_pdf(pdf_info),
        imposition,
        book.paper_caliper_mm,
        &signature_plan,
    ));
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
        image_pages: BTreeMap::new(),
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
    diag.signature_overflow_pages = compute_signature_overflow_pages(&plan);
    diag.estimated_spine_mm = estimate_spine_thickness_mm(plan.padded_pages, paper_caliper_mm);
    diag.signature_plan = plan;

    diag.structured_warnings
        .retain(|w| !is_imposition_dependent_warning(w.code));
    crate::impose::locate_text_warnings(
        &mut diag.structured_warnings,
        imposition,
        &diag.signature_plan,
    );
    diag.structured_warnings
        .extend(collect_imposition_structured_warnings(
            total_pages,
            pdf_source.map_or_else(
                || PageSource::for_manuscript(layout, &diag.blank_verso_pages),
                PageSource::for_pdf,
            ),
            imposition,
            paper_caliper_mm,
            &diag.signature_plan,
        ));
    diag.warnings = diag
        .structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();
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

/// Use the shaped runs that actually printed. A font on the fallback list may
/// never be used, and a character count alone cannot locate a page after reflow.
#[derive(Default)]
struct PrintedFonts<'a> {
    sources: Option<&'a GlyphSources<'a>>,
    first_missing: Option<(usize, Option<SourceBlock>)>,
    preview_missing: Option<(&'a FontRegistry, MissingGlyphTracker)>,
    fallbacks: BTreeMap<String, (usize, String, Option<SourceBlock>)>,
}

impl PrintedFonts<'_> {
    fn observe(&mut self, layout: &LayoutSpec, page: usize, run: &typst::text::TextItem) {
        let family = run.font.info().family.as_str();
        let visible = |glyph: &typst::text::Glyph| {
            run.text.get(glyph.range()).is_some_and(|s| {
                s.chars()
                    .any(|ch| !crate::typeset::is_ignorable_glyph_char(ch))
            })
        };
        let locate = |glyph| self.sources.and_then(|s| s.locate(run, glyph));
        if self.first_missing.is_none() || self.preview_missing.is_some() {
            for glyph in run.glyphs.iter().filter(|g| g.id == 0 && visible(g)) {
                if let Some((fonts, missing)) = &mut self.preview_missing
                    && !missing.scan_str(fonts, &run.text[glyph.range()])
                {
                    continue;
                }
                self.first_missing
                    .get_or_insert_with(|| (page, locate(glyph)));
                if self.preview_missing.is_none() {
                    break;
                }
            }
        }
        if layout
            .selected_fonts()
            .any(|f| f.eq_ignore_ascii_case(family))
            || self.fallbacks.contains_key(family)
        {
            return;
        }
        if let Some(g) = run.glyphs.iter().find(|g| g.id != 0 && visible(g)) {
            let sample = run.text[g.range()].chars().take(8).collect();
            self.fallbacks
                .insert(family.into(), (page, sample, locate(g)));
        }
    }
}

fn summarize_pages(
    document: &PagedDocument,
    layout: &LayoutSpec,
    window: std::ops::Range<usize>,
    page_base: usize,
    preview_fonts: Option<&FontRegistry>,
    sources: Option<&GlyphSources<'_>>,
    warnings: &mut Vec<StructuredWarning>,
) -> Vec<PageFrameSummary> {
    let clipped_pages: BTreeSet<_> = warnings
        .iter()
        .filter(|w| w.code == WarningCode::TextOutsideTrim)
        .filter_map(|w| w.page)
        .collect();
    let min_y = layout.margin_top_mm * MM_TO_PT - 1.5;
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 3.0;
    // Preflight scans the whole source slice, including lead-in and trailing pages.
    // In a preview, count and sample missing glyphs only where they actually print.
    let mut fonts = PrintedFonts {
        sources,
        preview_missing: preview_fonts
            .filter(|_| {
                warnings
                    .iter()
                    .any(|w| w.code == WarningCode::MissingGlyphs)
            })
            .map(|fonts| (fonts, MissingGlyphTracker::new(0))),
        ..Default::default()
    };
    let summaries = document
        .pages()
        .iter()
        .enumerate()
        .take(window.end)
        .skip(window.start)
        .map(|(i, page)| {
            let page_number = page_base.saturating_add(i + 1);
            let clipped = clipped_pages.contains(&page_number);
            extract_page_summary(&page.frame, min_y, max_y, &mut |run, local| {
                fonts.observe(layout, page_number, run);
                clipped
                    && crate::typeset::run_crosses_trim(run, local, page.frame.size().to_point())
            })
        })
        .collect();
    if let Some((_, missing)) = fonts.preview_missing {
        warnings.retain(|w| w.code != WarningCode::MissingGlyphs);
        if let Some(warning) = missing.into_warning() {
            warnings.push(warning);
        }
    }
    for warning in warnings.iter_mut() {
        if warning.code == WarningCode::MissingGlyphs {
            warning.page = fonts.first_missing.map(|(page, _)| page);
            warning.source_block = fonts.first_missing.and_then(|(_, block)| block);
        }
    }
    for (family, (page, sample, block)) in fonts.fallbacks {
        warnings.push(
            StructuredWarning::fallback_font_used(family, sample, page).with_source_block(block),
        );
    }
    summaries
}

pub(crate) fn detect_preview_warnings(
    document: &PagedDocument,
    layout: &LayoutSpec,
    fonts: &FontRegistry,
    sources: &GlyphSources<'_>,
    window: std::ops::Range<usize>,
    page_base: usize,
    warnings: &mut Vec<StructuredWarning>,
) {
    let summaries = summarize_pages(
        document,
        layout,
        window.clone(),
        page_base,
        Some(fonts),
        Some(sources),
        warnings,
    );
    detect_line_overflows_from_summaries(&summaries, layout, window, page_base, warnings);
}

fn detect_line_overflows_from_summaries(
    summaries: &[PageFrameSummary],
    layout: &LayoutSpec,
    window: std::ops::Range<usize>,
    page_base: usize,
    warnings: &mut Vec<StructuredWarning>,
) {
    let trim_w_pt = layout.trim_width_mm * MM_TO_PT;
    const MAX_REPORTED: usize = 10;
    let mut reported = 0usize;
    let mut suppressed = 0usize;

    // Margins follow the actual frame parity, even when the estimated chapter
    // offset has the opposite parity. Only reported locations need the offset.
    for (idx, summary) in window.zip(summaries) {
        let (left, right_margin) = page_horizontal_margins_pt(idx + 1, layout);
        let right = trim_w_pt - right_margin;
        for line in &summary.body_lines {
            // Advances measure the text block. Only glyph ink can establish
            // trim loss, which already has its own print-blocking warning.
            let (side, excess) = if !line.right_clipped && line.max_x > right + 6.0 {
                (OverflowSide::Right, line.max_x - right)
            } else if !line.left_clipped && line.min_x < left - 6.0 {
                (OverflowSide::Left, left - line.min_x)
            } else {
                continue;
            };
            if reported < MAX_REPORTED {
                warnings.push(StructuredWarning::line_overflow(
                    page_base.saturating_add(idx + 1),
                    excess / MM_TO_PT,
                    false,
                    side,
                    truncate_snippet(&line.text, 48),
                ));
                reported += 1;
            } else {
                suppressed += 1;
            }
            break;
        }
    }
    if suppressed > 0 {
        warnings.push(StructuredWarning::line_overflow_summary(
            suppressed,
            MAX_REPORTED,
        ));
    }
}

struct PageFrameSummary {
    has_any_text: bool,
    has_visual: bool,
    body_lines: Vec<LineBox>,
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
    left_clipped: bool,
    right_clipped: bool,
    text: String,
}

/// Scans adjacent body pages for genuine single-line widows and orphans:
/// - **Widow:** top line of page `p` is unindented (continuing a paragraph from page `p-1`),
///   ends noticeably short, AND line 2 of page `p` starts a new indented paragraph.
/// - **Orphan:** bottom line of page `p` is indented (starts a new paragraph) AND the first
///   line of page `p+1` is unindented (proving the paragraph broke across the page boundary,
///   avoiding false positives on complete 1-line dialogue paragraphs).
fn detect_widows_and_orphans_from_summaries(
    summaries: &[PageFrameSummary],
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
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 3.0;
    let body_w =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm) * MM_TO_PT;
    let indent_pt = layout.indent_em * layout.font_size_pt;
    let indent_thresh = (indent_pt * 0.5).max(3.5);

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

    for idx in 0..summaries.len() {
        let page_num = idx + 1;
        let lines = &summaries[idx].body_lines;
        if page_num <= 2 || lines.len() < 3 {
            continue;
        }

        // Widow check: requires continuing text from page_num - 1 and not a chapter open page.
        if !chapter_start_pages.contains(&page_num)
            && idx > 0
            && let Some(prev_last) = summaries[idx - 1].body_lines.last()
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
            && idx + 1 < summaries.len()
            && let Some(next_first) = summaries[idx + 1].body_lines.first()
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

/// Resolves each widow/orphan issue's owning chapter `node_id` and paragraph `block_index`.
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
    let mut normalized_paras_cache: HashMap<NodeId, Vec<(usize, String)>> = HashMap::new();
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
            let Some(&node) = nodes_by_id.get(&ch.node_id) else {
                continue;
            };
            let paras = normalized_paras_cache.entry(ch.node_id).or_insert_with(|| {
                node.blocks
                    .iter()
                    .enumerate()
                    .filter_map(|(bi, block)| {
                        if !matches!(block, Block::Paragraph { .. }) {
                            return None;
                        }
                        let hay = normalize_ws_for_match(&block.plain_text());
                        (!hay.is_empty()).then_some((bi, hay))
                    })
                    .collect()
            });
            for (bi, hay) in paras {
                let exact_edge = match issue.kind {
                    BreakIssueKind::Widow => hay.ends_with(&needle),
                    BreakIssueKind::Orphan => hay.starts_with(&needle),
                };
                if exact_edge {
                    exact_matches.push((ch.node_id, *bi));
                } else if hay.contains(&needle) {
                    fallback_matches.push((ch.node_id, *bi));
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

/// Matches an alphanumeric section.item e-book locator such as `bm7.1`, `ch3.12`, or `pt1.2.3`.
fn is_alphanumeric_index_locator_part(part: &str) -> bool {
    if part.is_empty() || part.len() > 14 {
        return false;
    }
    let mut segs = part.split('.');
    let Some(first) = segs.next() else {
        return false;
    };
    let Some(second) = segs.next() else {
        return false;
    };
    let alpha_len = first.bytes().take_while(u8::is_ascii_alphabetic).count();
    let digits = &first[alpha_len..];
    if !(1..=4).contains(&alpha_len)
        || !(1..=4).contains(&digits.len())
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let mut seg_count = 1usize;
    for seg in std::iter::once(second).chain(segs) {
        seg_count += 1;
        if seg_count > 4
            || !(1..=4).contains(&seg.len())
            || !seg.bytes().all(|b| b.is_ascii_digit())
        {
            return false;
        }
    }
    true
}

fn is_numeric_locator_tail(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 9
        && part
            .split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
}

fn token_looks_like_index_locator(raw_tok: &str) -> bool {
    let tok = raw_tok
        .trim_start_matches(['(', '['])
        .trim_end_matches(['.', ',', ';', ')', ']']);
    if tok.is_empty() {
        return false;
    }
    if tok.len() <= 9
        && tok.chars().any(|c| c.is_ascii_digit())
        && tok
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '\u{2013}' | '\u{2014}'))
    {
        return true;
    }
    if tok.len() > 24 {
        return false;
    }
    let mut range_parts = tok.split(['-', '\u{2013}', '\u{2014}']);
    let Some(start) = range_parts.next() else {
        return false;
    };
    match (range_parts.next(), range_parts.next()) {
        (None, None) => is_alphanumeric_index_locator_part(start),
        (Some(end), None) => {
            is_alphanumeric_index_locator_part(start)
                && (is_alphanumeric_index_locator_part(end) || is_numeric_locator_tail(end))
        }
        _ => false,
    }
}

fn node_looks_like_static_index(node: &LiteraryNode) -> bool {
    let mut locator_entries = 0usize;
    let mut checked_lines = 0usize;
    for b in node.blocks.iter().take(40) {
        let plain = b.plain_text();
        for line in plain.lines() {
            checked_lines += 1;
            if checked_lines > 80 {
                return false;
            }
            let last_tok = line.split_whitespace().last().unwrap_or("");
            if token_looks_like_index_locator(last_tok) {
                locator_entries += 1;
                if locator_entries >= 3 {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn truncate_snippet(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

struct BodySpan<'a> {
    y: f64,
    x0: f64,
    x1: f64,
    text: &'a str,
    clipped: bool,
}

fn group_spans_into_lines(mut spans: Vec<BodySpan<'_>>) -> Vec<LineBox> {
    spans.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x0.total_cmp(&b.x0)));

    let mut lines: Vec<LineBox> = Vec::new();
    for BodySpan {
        y,
        x0,
        x1,
        text,
        clipped,
    } in spans
    {
        if let Some(prev) = lines.last_mut()
            && (y - prev.y).abs() <= 2.5
        {
            if x0 < prev.min_x {
                prev.min_x = x0;
                prev.left_clipped = clipped;
            }
            if x1 > prev.max_x {
                prev.max_x = x1;
                prev.right_clipped = clipped;
            }
            if !prev.text.is_empty() && !prev.text.ends_with(' ') && !text.starts_with(' ') {
                prev.text.push(' ');
            }
            prev.text.push_str(text);
        } else {
            lines.push(LineBox {
                y,
                min_x: x0,
                max_x: x1,
                left_clipped: clipped,
                right_clipped: clipped,
                text: text.to_string(),
            });
        }
    }
    lines
}

fn extract_page_summary(
    frame: &Frame,
    min_y_pt: f64,
    max_y_pt: f64,
    observe: &mut impl FnMut(&typst::text::TextItem, Transform) -> bool,
) -> PageFrameSummary {
    let mut spans = Vec::new();
    let mut has_any_text = false;
    let mut has_visual = false;
    collect_page_summary_items(
        frame,
        Transform::identity(),
        min_y_pt,
        max_y_pt,
        &mut has_any_text,
        &mut has_visual,
        &mut spans,
        observe,
    );
    PageFrameSummary {
        has_any_text,
        has_visual,
        body_lines: group_spans_into_lines(spans),
    }
}

fn measure_lines_in_range(
    lines: &[LineBox],
    layout: &LayoutSpec,
    min_y_pt: f64,
    max_y_pt: f64,
) -> (usize, f64) {
    let mut count = 0usize;
    let mut last_y = None;
    for line in lines {
        if line.y >= min_y_pt && line.y <= max_y_pt {
            count += 1;
            last_y = Some(line.y);
        }
    }
    if count == 0 {
        return (0, 0.0);
    }
    let body_top = layout.margin_top_mm * MM_TO_PT;
    let body_height = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        * MM_TO_PT)
        .max(1.0);
    let fill = ((last_y.unwrap_or(body_top) - body_top) / body_height).clamp(0.0, 1.0);
    (count, fill)
}

fn measure_page_body_lines(
    frame: &Frame,
    layout: &LayoutSpec,
    min_y_pt: f64,
    max_y_pt: f64,
) -> (usize, f64) {
    let summary = extract_page_summary(frame, min_y_pt, max_y_pt, &mut |_, _| false);
    measure_lines_in_range(&summary.body_lines, layout, min_y_pt, max_y_pt)
}

#[allow(clippy::too_many_arguments)]
fn collect_page_summary_items<'a>(
    frame: &'a Frame,
    transform: Transform,
    min_y_pt: f64,
    max_y_pt: f64,
    has_any_text: &mut bool,
    has_visual: &mut bool,
    out: &mut Vec<BodySpan<'a>>,
    observe: &mut impl FnMut(&typst::text::TextItem, Transform) -> bool,
) {
    for (pos, item) in frame.items() {
        let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                let child = local.pre_concat(group.transform);
                collect_page_summary_items(
                    &group.frame,
                    child,
                    min_y_pt,
                    max_y_pt,
                    has_any_text,
                    has_visual,
                    out,
                    observe,
                );
            }
            FrameItem::Image(_, _, _) | FrameItem::Shape(_, _) => {
                *has_visual = true;
            }
            FrameItem::Text(text) => {
                if text.text.trim().is_empty() {
                    continue;
                }
                *has_any_text = true;
                let clipped = observe(text, local);
                let y = local.ty.to_pt();
                if y >= min_y_pt && y <= max_y_pt {
                    let x0 = local.tx.to_pt();
                    let width_pt: f64 = text
                        .glyphs
                        .iter()
                        .map(|g| g.x_advance.at(text.size).to_pt())
                        .sum();
                    out.push(BodySpan {
                        y,
                        x0,
                        x1: x0 + width_pt,
                        text: text.text.as_str(),
                        clipped,
                    });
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

    #[test]
    fn signature_overflow_pages_reflects_actual_signature_plan_and_bounds_to_four() {
        let balanced_default = ImpositionSpec::default();
        // A balanced 299-page Folio plan (4 sheets/sig) places 11 pages in the final 3-sheet
        // signature, so it must never report a 1..=4 page overflow.
        let plan_299 = plan_signatures_for_document(299, &balanced_default);
        assert_eq!(compute_signature_overflow_pages(&plan_299), None);

        // Balancing a 289-page plan spreads sheets into [4; 16, 3, 3, 3] (9 pages in the last
        // signature), so there is no 1..=4 page stub signature.
        let plan_289_balanced = plan_signatures_for_document(289, &balanced_default);
        assert_eq!(compute_signature_overflow_pages(&plan_289_balanced), None);

        // Unbalanced 289..=292-page plans leave 1..=4 trailing pages in a 1-sheet final signature;
        // 293 pages crosses into a 2-sheet signature (5 pages) and returns None.
        let unbalanced = ImpositionSpec {
            balance_signatures: false,
            ..Default::default()
        };
        for overflow in 1..=4 {
            let plan = plan_signatures_for_document(288 + overflow, &unbalanced);
            assert_eq!(
                compute_signature_overflow_pages(&plan),
                Some(overflow),
                "expected Some({overflow}) for unbalanced {} pages",
                288 + overflow
            );
        }
        assert_eq!(
            compute_signature_overflow_pages(&plan_signatures_for_document(293, &unbalanced)),
            None
        );

        // Even with signature balancing enabled, a 2-sheet target with 17..=20 pages produces
        // [2, 2, 1], leaving 1..=4 trailing pages in the final signature.
        let balanced_two_sheet = ImpositionSpec {
            sheets_per_signature: 2,
            balance_signatures: true,
            ..Default::default()
        };
        for overflow in 1..=4 {
            let plan = plan_signatures_for_document(16 + overflow, &balanced_two_sheet);
            assert_eq!(compute_signature_overflow_pages(&plan), Some(overflow));
        }

        // Single-signature books and oversized custom signatures never report overflow.
        assert_eq!(
            compute_signature_overflow_pages(&plan_signatures_for_document(3, &balanced_default)),
            None
        );
        let custom_extra = ImpositionSpec {
            custom_signatures: Some(vec![4, 4, 4]),
            ..Default::default()
        };
        assert_eq!(
            compute_signature_overflow_pages(&plan_signatures_for_document(28, &custom_extra)),
            None
        );
        let custom_spill = ImpositionSpec {
            custom_signatures: Some(vec![4, 4, 2]),
            ..Default::default()
        };
        assert_eq!(
            compute_signature_overflow_pages(&plan_signatures_for_document(35, &custom_spill)),
            Some(3)
        );

        // Flyleaves count toward placed pages in the final signature.
        let with_flyleaves = ImpositionSpec {
            balance_signatures: false,
            front_flyleaves: 2,
            ..Default::default()
        };
        assert_eq!(
            compute_signature_overflow_pages(&plan_signatures_for_document(13, &with_flyleaves)),
            Some(1)
        );
    }

    #[test]
    fn overflow_counts_only_the_occupied_slots_of_the_final_gathering() {
        use crate::impose::{BlankPlacement::*, ImpositionFormat::*, build_sheet_sides};
        for format in [Folio, Quarto, Octavo, Sextodecimo] {
            let capacity = 4 * format.pages_per_sheet();
            for blank_placement in [AllAtBack, MoreInBack, Split, MoreInFront, AllAtFront] {
                for (front, back) in [(0, 0), (1, 0), (0, 1), (2, 2), (5, 8)] {
                    let spec = ImpositionSpec {
                        format,
                        uniform_signatures: true,
                        sheets_per_signature: 4,
                        blank_placement,
                        front_flyleaves: front,
                        back_flyleaves: back,
                        ..Default::default()
                    };
                    for pages in capacity + 1..=capacity + 5 {
                        let plan = plan_signatures_for_document(pages, &spec);
                        let text = build_sheet_sides(&plan, format, spec.page_direction)
                            .iter()
                            .filter(|side| side.sig_index + 1 == plan.sheets_per_sig.len())
                            .flat_map(|side| &side.cells)
                            .filter(|cell| cell.page.is_some())
                            .count();
                        let placed = text + back * 2;
                        assert_eq!(
                            compute_signature_overflow_pages(&plan),
                            (1..=4).contains(&placed).then_some(placed),
                            "{format:?} {blank_placement:?} {plan:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn static_index_detection_catches_ebook_locators_without_false_positives_on_prose() {
        use crate::model::{Inline, NodeKind};

        let make_index = |lines: &[&str]| LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::BackMatter,
            title: "Index".into(),
            blocks: lines
                .iter()
                .map(|l| Block::paragraph(vec![Inline::Text((*l).into())]))
                .collect(),
            children: Vec::new(),
        };

        // Classic numeric page numbers and ranges still match.
        assert!(node_looks_like_static_index(&make_index(&[
            "Bookbinding, 12",
            "Caliper, 44-48",
            "Creep, 102–108",
        ])));

        // Alphanumeric e-book locators (single, ranges, multi-segment, parenthesized) match.
        assert!(node_looks_like_static_index(&make_index(&[
            "Architecture, bm7.1",
            "Binding, ch3.12-ch3.14",
            "Colophon (ap2.1.3)",
        ])));
        assert!(node_looks_like_static_index(&make_index(&[
            "Alpha, bm7.1, bm7.4",
            "Beta, bm7.1–3",
            "Gamma, sec4.2-4.5",
        ])));

        // Ordinary prose, decimals, filenames, URLs, and fewer than 3 locator lines do not match.
        assert!(!node_looks_like_static_index(&make_index(&[
            "This index lists key themes in the book.",
            "The golden ratio is approximately 1.618.",
            "Illustrations are stored in plate1.png.",
            "Visit https://example.com/ch1.2 for errata.",
            "Model A380 and version 2.0 are discussed in text.",
        ])));
        assert!(!node_looks_like_static_index(&make_index(&[
            "Alpha, bm7.1",
            "Beta, bm7.2",
            "Ordinary closing sentence without a locator.",
        ])));
    }

    #[test]
    fn reading_binding_uses_all_source_leaves_independent_of_print_selection_and_padding() {
        let layout = LayoutSpec {
            margin_inner_mm: 10.0,
            ..LayoutSpec::default()
        };
        for (pages, spine, minimum) in [(187, 23.5, 12.3), (188, 23.5, 12.3), (400, 50.0, 21.5)] {
            for (range, signatures) in [
                (None, None),
                (Some("3-10"), None),
                (Some("7,7,1"), Some(vec![64; 5])),
            ] {
                let spec = ImpositionSpec {
                    page_range: range.map(str::to_owned),
                    custom_signatures: signatures,
                    ..ImpositionSpec::default()
                };
                let plan = plan_signatures_for_document(pages, &spec);
                let warnings = collect_imposition_structured_warnings(
                    pages,
                    PageSource::for_manuscript(&layout, &[]),
                    &spec,
                    0.25,
                    &plan,
                );
                assert!(warnings.iter().any(|w| w.detail
                    == Some(WarningDetail::InnerGutterNarrow {
                        inner_mm: 10.0,
                        spine_mm: spine,
                        recommended_mm: minimum,
                    })));
                assert_eq!(
                    warnings.iter().any(|w| matches!(
                        w.detail,
                        Some(WarningDetail::SpineThick { is_pdf: false, .. })
                    )),
                    spine > crate::policy::SPINE_THICKNESS_WARNING_MM,
                );
            }
        }
    }

    #[test]
    fn push_structured_warning_keeps_non_imposition_warnings_before_imposition_warnings() {
        let layout = LayoutSpec {
            margin_outer_mm: 3.0,
            margin_inner_mm: 4.0,
            ..LayoutSpec::default()
        };
        let imp = ImpositionSpec::default();
        let plan = plan_signatures_for_document(400, &imp);
        let spine = estimate_spine_thickness_mm(plan.padded_pages, 0.12);

        let mut fresh = BookDiagnostics {
            total_pages: 400,
            blank_verso_pages: Vec::new(),
            estimated_spine_mm: spine,
            chapters: Vec::new(),
            special_pages: Vec::new(),
            short_trailing_pages: Vec::new(),
            widows_and_orphans: Vec::new(),
            image_warnings: Vec::new(),
            image_pages: BTreeMap::new(),
            signature_plan: plan.clone(),
            signature_overflow_pages: compute_signature_overflow_pages(&plan),
            warnings: Vec::new(),
            structured_warnings: Vec::new(),
        };
        fresh.push_structured_warning(StructuredWarning::outer_margins_narrow(
            3.0, 16.0, 18.0, 5.0,
        ));
        for w in collect_imposition_structured_warnings(
            400,
            PageSource::for_manuscript(&layout, &[]),
            &imp,
            0.12,
            &plan,
        ) {
            fresh.push_structured_warning(w);
        }
        // Late non-imposition warning (as appended by compile_and_inspect) inserts before imposition warnings.
        fresh.push_structured_warning(StructuredWarning::unassigned_chapters(1, &[2]));

        let mut refreshed = fresh.clone();
        refresh_imposition_diagnostics(&mut refreshed, &layout, None, &imp, 0.12);
        assert_eq!(fresh.structured_warnings, refreshed.structured_warnings);
        assert_eq!(fresh.warnings, refreshed.warnings);
    }
}
