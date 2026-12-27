mod font_validate;
mod font_zip;
pub mod fonts;
pub mod markup;
mod preflight;
mod printed_code;
mod quarantine;
mod script_fonts;
mod text_bounds;
pub(crate) use text_bounds::run_crosses_trim;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use typst::foundations::{Label, Selector, Smart, Value};
use typst::introspection::MetadataElem;
use typst::layout::{Frame, FrameItem, PageRanges, Transform};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;
use typst_svg::SvgOptions;

use crate::diagnostics::{
    BookDiagnostics, StructuredWarning, WarningDetail, analyze_document_with_sources,
    detect_preview_warnings, edge_art_pages,
};
use crate::images::ImageRole;
use crate::impose::ImpositionSpec;
use crate::model::{
    AddedPage, AssetId, AssetStore, ChapterNumbers, ImageSpec, LayoutSpec, LiteraryNode, MM_TO_PT,
    NodeId, PhysicalBook, TextCase, Work,
};

pub use font_validate::{
    FontAdmissionError, FontAdmissionErrorCode, FontAdmissionRecord, FontColorFormat,
    FontOutlineKind,
};
use fonts::QuireWorld;
pub use fonts::{
    ExtractedFontFile, FontRegistry, FontZipExtraction, MAX_TTC_FACES, Os2EmbedPolicy,
    SystemFontEntry, admit_font_bytes, extract_fonts_from_zip, font_face_embed_policy,
    font_face_embedding_permitted, font_family_names, font_file_embed_policy, has_sfnt_fvar_table,
    is_zip_bytes, validate_font_container_bytes, validate_font_for_typst,
};
#[cfg(test)]
use markup::prepare_virtual_assets;
pub use markup::{
    EndPageLines, PreparedAsset, TitlePageLines, chapter_opening_letter,
    effective_chapter_break_space_mm, generate_typst_source, resolve_end_page_lines_for_work,
    resolve_title_page_lines,
};
use markup::{
    GlyphSources, PrintedBlocks, collect_needed_assets, collect_page_needed_assets,
    emit_added_page, emit_divider_page, emit_end_page, emit_title_page, page_artwork,
};
pub(crate) use markup::{
    PreparedAssetCache, collect_book_needed_assets, generate_typst_source_with_options,
    generate_typst_source_with_page_offset, generate_typst_source_with_preamble_text,
    prepare_virtual_assets_bytes, prepare_virtual_assets_with_prefix, unwrapped_ornament_height_mm,
    volume_zero_heading_tracking,
};
pub(crate) use preflight::{
    MissingGlyphTracker, push_divider_artwork_warnings, push_volume_ornament_warnings,
};
use preflight::{collect_content_warnings, collect_divider_warnings, push_ornament_warning};
pub use quarantine::{
    ActiveFontRef, FontDecision, FontQuarantineState, QuarantinedFontEntry, font_bytes_digest,
};
use script_fonts::is_cursive_joining_char;
pub(crate) use script_fonts::{
    FontScanSummary, FontScanText, SceneArtwork, is_ignorable_glyph_char,
    resolve_volume_font_stack, volume_archive_fallbacks,
};
pub use script_fonts::{
    font_family_hints_cjk, is_cjk_language, preset_json_cjk_requirements, project_needs_cjk_fonts,
    str_contains_cjk, typography_patch_needs_cjk_fonts,
};

/// Named special-page selector accepted by `preview_chapter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PreviewPageKind {
    TitlePage,
    DividerPage,
    AddedPage,
    EndPage,
}

/// Default pre-compile single-volume word ceiling for Balanced / Fast profiles.
pub const MAX_COMPILE_WORDS: usize = 450_000;
/// Default pre-compile estimated single-volume page ceiling for Balanced / Fast profiles.
pub const MAX_COMPILE_EST_PAGES: usize = 1_500;
/// Default pre-compile single-table cell ceiling protecting Native and 4 GiB wasm32 against
/// Typst's super-linear memory usage on a single giant multi-thousand-cell table.
pub const MAX_SINGLE_TABLE_CELLS: usize = 4_000;
/// Default pre-compile volume-wide total table-cell ceiling allowing books with many small
/// tables (e.g. 200 recipe tables) while bounding total table work.
pub const MAX_COMPILE_TABLE_CELLS: usize = 40_000;
/// Hard post-layout page cap protecting both native servers and the 4 GiB wasm32 heap
/// against pathological layout combinations that bypass pre-compile heuristics.
pub const MAX_ACTUAL_COMPILE_PAGES: usize = 2_200;
const LOW_MEMORY_MAX_ACTUAL_COMPILE_PAGES: usize = 750;
const MAX_PREVIEW_WORDS: usize = 25_000;
const MAX_PREVIEW_BLOCKS: usize = 500;
const MAX_PREVIEW_TABLE_CELLS: usize = 2_000;
/// Character and estimated-page ceilings for single-shot chapter preview so a tiny crafted EPUB
/// with giant whitespace-free words cannot bypass `MAX_PREVIEW_WORDS` and exhaust RAM/CPU.
const MAX_PREVIEW_CHARS: usize = 200_000;
const MAX_PREVIEW_EST_PAGES: f64 = 150.0;

/// User-configurable memory vs. speed profile for typesetting and layout caching.
///
/// - `LowMemory`: tighter single-volume ceiling (~500 est. / 750 actual pages) and aggressive
///   cache eviction after every compile/preview so low-RAM laptops and mobile browsers avoid OOM.
/// - `Balanced` (default): standard ~1,500 est. / 2,200 actual page ceiling with full cache eviction
///   between compiles so RAM stays flat across long sessions.
/// - `Fast`: keeps recent Typst `comemo` memoization frames alive across incremental edits for
///   faster re-previews and re-compiles at higher peak memory usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MemoryProfile {
    LowMemory,
    #[default]
    Balanced,
    Fast,
}

impl MemoryProfile {
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low_memory" | "low-memory" | "low" => Some(Self::LowMemory),
            "balanced" | "default" => Some(Self::Balanced),
            "fast" | "high_memory" | "high" => Some(Self::Fast),
            _ => None,
        }
    }

    pub const fn max_compile_words(self) -> usize {
        match self {
            Self::LowMemory => 150_000,
            Self::Balanced | Self::Fast => MAX_COMPILE_WORDS,
        }
    }

    pub const fn max_compile_est_pages(self) -> usize {
        match self {
            Self::LowMemory => 500,
            Self::Balanced | Self::Fast => MAX_COMPILE_EST_PAGES,
        }
    }

    pub fn max_single_table_cells(self) -> usize {
        match self {
            Self::LowMemory => 2_000,
            Self::Balanced | Self::Fast => MAX_SINGLE_TABLE_CELLS,
        }
    }

    pub fn max_compile_table_cells(self) -> usize {
        match self {
            Self::LowMemory => 16_000,
            Self::Balanced | Self::Fast => MAX_COMPILE_TABLE_CELLS,
        }
    }

    pub fn max_actual_compile_pages(self) -> usize {
        match self {
            Self::LowMemory => LOW_MEMORY_MAX_ACTUAL_COMPILE_PAGES,
            Self::Balanced | Self::Fast => MAX_ACTUAL_COMPILE_PAGES,
        }
    }

    pub fn evict_typst_cache(self) {
        match self {
            Self::LowMemory | Self::Balanced => comemo::evict(0),
            Self::Fast => comemo::evict(10),
        }
    }

    pub(crate) const fn max_prepared_asset_cache_bytes(self) -> usize {
        #[cfg(target_arch = "wasm32")]
        {
            match self {
                Self::LowMemory => 0,
                Self::Balanced => 48 * 1024 * 1024,
                Self::Fast => 128 * 1024 * 1024,
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match self {
                Self::LowMemory => 0,
                Self::Balanced => 128 * 1024 * 1024,
                Self::Fast => 256 * 1024 * 1024,
            }
        }
    }

    pub(crate) const fn max_compiled_cache_bytes(self) -> usize {
        match self {
            Self::LowMemory => 0,
            Self::Balanced => 64 * 1024 * 1024,
            Self::Fast => 192 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum TypesetError {
    #[error("no fonts loaded in font registry")]
    NoFonts,
    #[error("typst compile failed: {0}")]
    Compile(String),
    #[error("typst pdf export failed: {0}")]
    PdfExport(String),
    #[error(
        "compiled volume exceeds hard page ceiling ({pages} pages > {max_pages} max); split into smaller physical volumes or increase trim / reduce font size"
    )]
    PageLimitExceeded { pages: usize, max_pages: usize },
}

/// Evicts Typst's process-global `comemo` memoization cache so compiled frames do not
/// accumulate unboundedly across native HTTP sessions or exhaust wasm32's 4 GiB memory space.
pub fn evict_typst_cache() {
    comemo::evict(0);
}

/// Typst's own warnings are upstream text, not Quire prose, so this is the one place that reads
/// warning text: Typst reports skipped content as "... was ignored" and missing font families as
/// "unknown font family: <name>".
fn typst_warning(message: &str, loaded_fonts: &str) -> StructuredWarning {
    if message.ends_with(" was ignored")
        || message.contains("may not occur inside of a paragraph and was ignored")
    {
        return StructuredWarning::from(WarningDetail::DroppedContent {
            detail: message.to_string(),
        });
    }
    if let Some(rest) = message.strip_prefix("unknown font family:") {
        let requested = rest.trim();
        if !requested.is_empty() {
            return StructuredWarning::from(WarningDetail::FontFallback {
                requested_font: requested.to_string(),
                loaded_fonts: loaded_fonts.to_string(),
            });
        }
    }
    StructuredWarning::general(message.to_string())
}

fn push_typst_warnings(
    out: &mut Vec<StructuredWarning>,
    warnings: &[typst::diag::SourceDiagnostic],
    fonts: &FontRegistry,
) {
    let mut seen = HashSet::new();
    let mut loaded_fonts: Option<String> = None;
    for w in warnings {
        if !seen.insert(w.message.as_str()) {
            continue;
        }
        let loaded = loaded_fonts
            .get_or_insert_with(|| fonts.families().join(", "))
            .as_str();
        let classified = typst_warning(&w.message, loaded);
        // Avoid duplicating a font-fallback warning already raised by preflight for the same family.
        if let Some(WarningDetail::FontFallback {
            ref requested_font, ..
        }) = classified.detail
        {
            let already_reported = out.iter().any(|existing| match &existing.detail {
                Some(
                    WarningDetail::FontFallback {
                        requested_font: f, ..
                    }
                    | WarningDetail::ChapterHeadingFontFallback { requested_font: f }
                    | WarningDetail::DropCapFontFallback { requested_font: f }
                    | WarningDetail::MonospaceFontFallback { requested_font: f },
                ) => f.eq_ignore_ascii_case(requested_font),
                _ => false,
            });
            if already_reported {
                continue;
            }
        }
        out.push(classified);
    }
}

pub(crate) fn chapter_leading_warning(
    layout: &LayoutSpec,
    node_id: NodeId,
) -> Option<StructuredWarning> {
    let (requested, effective) = markup::chapter_leading_pt(layout, node_id);
    // Typst paragraph gaps are emitted to 0.001 pt. Ignore differences within that precision.
    (requested < effective - 0.001).then(|| {
        StructuredWarning::from(WarningDetail::ChapterLeadingLimited {
            node_id: node_id.0,
            requested_pt: requested,
            effective_pt: effective,
        })
    })
}

/// Post-compile checks for code blocks, running heads and chapter titles.
fn detect_craft_layout_warnings(
    document: &PagedDocument,
    layout: &LayoutSpec,
    fonts: &FontRegistry,
    window: std::ops::Range<usize>,
    page_base: usize,
    out: &mut Vec<StructuredWarning>,
) {
    printed_code::check(document, layout, fonts, window.clone(), page_base, out);

    // Running heads truncated with an ellipsis.
    let head_label = Label::new(typst::utils::PicoStr::intern("quire-head-truncated"))
        .expect("valid static label");
    let trunc_elems = document
        .introspector()
        .elements()
        .query(&Selector::Label(head_label));
    if !trunc_elems.is_empty() {
        let mut seen: HashSet<String> = HashSet::new();
        let mut first_sample: Option<String> = None;
        let mut first_page = None;
        for elem in &trunc_elems {
            if let Some(meta) = elem.to_packed::<MetadataElem>()
                && let Value::Str(s) = &meta.value
                && let Some(pos) = elem
                    .location()
                    .and_then(|loc| document.introspector().position(loc))
                && window.contains(&(pos.page.get() - 1))
            {
                let text = s.as_str().trim().to_string();
                if !text.is_empty() && seen.insert(text.clone()) && first_sample.is_none() {
                    first_sample = Some(text);
                    first_page = Some(page_base.saturating_add(pos.page.get()));
                }
            }
        }
        if let Some(sample) = first_sample {
            out.push(
                StructuredWarning::from(WarningDetail::RunningHeadTruncated {
                    count: seen.len(),
                    sample,
                })
                .on_page(first_page),
            );
        }
    }

    // Wrapped chapter titles exceeding the configured chapter top sink.
    let ch_label = Label::new(typst::utils::PicoStr::intern("quire-chapter-heading"))
        .expect("valid static label");
    let headings = document
        .introspector()
        .elements()
        .query(&Selector::Label(ch_label));
    if headings.is_empty() {
        return;
    }

    let title_size_pt = layout.chapter_title_size_pt.clamp(
        crate::model::bounds::CHAPTER_TITLE_SIZE_MIN_PT,
        crate::model::bounds::CHAPTER_TITLE_SIZE_MAX_PT,
    );
    let drawn_sc_pt = title_size_pt * 0.78;
    let margin_top_pt = layout.margin_top_mm * MM_TO_PT;
    let sink_mm = layout.chapter_top_space_mm.max(0.0);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(20.0);
    let effective_threshold_mm = if sink_mm > 0.0 {
        sink_mm + 0.5
    } else {
        body_h_mm * 0.35
    };
    let reported_sink_mm = if sink_mm > 0.0 {
        sink_mm
    } else {
        body_h_mm * 0.35
    };

    fn collect_title_runs(
        frame: &Frame,
        transform: Transform,
        min_y_pt: f64,
        title_size_pt: f64,
        drawn_sc_pt: f64,
        small_caps: bool,
        out: &mut Vec<(f64, usize)>,
    ) {
        for (pos, item) in frame.items() {
            let child_t = transform.pre_concat(Transform::translate(pos.x, pos.y));
            match item {
                FrameItem::Group(g) => {
                    let group_t = child_t.pre_concat(g.transform);
                    collect_title_runs(
                        &g.frame,
                        group_t,
                        min_y_pt,
                        title_size_pt,
                        drawn_sc_pt,
                        small_caps,
                        out,
                    );
                }
                FrameItem::Text(t) => {
                    let y_pt = child_t.ty.to_pt();
                    if y_pt < min_y_pt {
                        continue;
                    }
                    let size_pt = t.size.to_pt();
                    let matches_size = (size_pt - title_size_pt).abs() <= 0.6
                        || (small_caps && (size_pt - drawn_sc_pt).abs() <= 0.6);
                    if matches_size {
                        let non_ws = t.text.chars().filter(|c| !c.is_whitespace()).count();
                        if non_ws > 0 {
                            out.push((y_pt, non_ws));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let small_caps = layout.chapter_title_case == TextCase::SmallCaps;
    let mut exceed_count = 0usize;
    let mut worst: Option<(String, f64, usize)> = None;

    for heading in &headings {
        let Some(loc) = heading.location() else {
            continue;
        };
        let Some(pos) = document.introspector().position(loc) else {
            continue;
        };
        let page_idx = pos.page.get() - 1;
        if !window.contains(&page_idx) {
            continue;
        }
        let Some(page) = document.pages().get(page_idx) else {
            continue;
        };
        let plain_title = heading
            .to_packed::<typst::model::HeadingElem>()
            .map(|h| h.body.plain_text().trim().to_string())
            .unwrap_or_else(|| heading.plain_text().trim().to_string());
        let target_chars = plain_title.chars().filter(|c| !c.is_whitespace()).count();
        if target_chars == 0 {
            continue;
        }
        let min_y_pt = (pos.point.y.to_pt() - title_size_pt).max(margin_top_pt - 1.0);
        let mut runs: Vec<(f64, usize)> = Vec::new();
        collect_title_runs(
            &page.frame,
            Transform::identity(),
            min_y_pt,
            title_size_pt,
            drawn_sc_pt,
            small_caps,
            &mut runs,
        );
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut remaining = target_chars;
        let mut baselines: Vec<f64> = Vec::new();
        for (y_pt, chars) in runs {
            if remaining == 0 {
                break;
            }
            if baselines.last().is_none_or(|&prev| (y_pt - prev) > 2.0) {
                baselines.push(y_pt);
            }
            remaining = remaining.saturating_sub(chars);
        }
        if baselines.len() >= 2 {
            let min_y = baselines[0];
            let max_y = *baselines.last().unwrap_or(&min_y);
            let title_height_mm = ((max_y - min_y) + title_size_pt) / MM_TO_PT;
            let exceeds = title_height_mm > effective_threshold_mm
                && (title_size_pt >= 20.0 || title_height_mm > reported_sink_mm + 8.0);
            if exceeds {
                exceed_count += 1;
                if worst.as_ref().is_none_or(|(_, h, _)| title_height_mm > *h) {
                    worst = Some((plain_title, title_height_mm, pos.page.get()));
                }
            }
        }
    }

    if let Some((sample_title, title_height_mm, page)) = worst {
        out.push(
            StructuredWarning::chapter_title_exceeds_sink(
                exceed_count,
                sample_title,
                title_height_mm,
                reported_sink_mm,
            )
            .on_page(Some(page_base.saturating_add(page))),
        );
    }
}

/// Returns a process-wide reusable Typst standard library handle so sessions and compiles
/// avoid re-initializing or duplicating the stdlib.
pub fn shared_library() -> &'static LazyHash<Library> {
    static LIB: OnceLock<LazyHash<Library>> = OnceLock::new();
    LIB.get_or_init(|| LazyHash::new(Library::default()))
}

/// Builds a reusable Typst standard library handle so sessions avoid
/// re-initializing the stdlib on every compile or chapter preview.
pub fn new_library() -> LazyHash<Library> {
    shared_library().clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PreviewFormat {
    #[default]
    Svg,
    Pdf,
}

/// Fast single-chapter preview rendered with the active volume's exact typography settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterPreview {
    pub node_id: NodeId,
    pub title: String,
    pub format: PreviewFormat,
    /// Zero-based starting page offset of this preview window within the chapter.
    #[serde(default)]
    pub page_offset: usize,
    pub total_chapter_pages: usize,
    /// `true` when the chapter exceeded the preview budget, so `total_chapter_pages` is the
    /// core's page estimate (`structure::estimate_node_raw_pages`) instead of a typeset count.
    #[serde(default)]
    pub total_pages_estimated: bool,
    pub rendered_pages: usize,
    /// `true` when the chapter has more pages past this window or was truncated to fit preview budgets.
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub svgs: Vec<String>,
    /// Figure occurrences in the typeset slice, in one-based chapter preview coordinates.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub image_pages: BTreeMap<String, usize>,
    #[serde(skip)]
    pub pdf_bytes: Option<Vec<u8>>,
    /// Rendered pages, one-based from `page_offset`, whose artwork prints
    /// outside the text block, as `BookDiagnostics::edge_art_pages`.
    #[serde(skip)]
    pub edge_art_pages: Vec<usize>,
    /// `true` when the underlying preview slice stopped before the chapter's final block due to
    /// preview budgets (not merely because earlier blocks were skipped).
    #[serde(skip)]
    pub(crate) slice_clipped_tail: bool,
    /// `true` when any block in the preview slice was lossily truncated or dropped to fit preview
    /// budgets. Proof exports (`PreviewSliceMode::ExactProof`) reject lossy slices.
    #[serde(skip)]
    pub(crate) has_lossy_clip: bool,
    /// `true` when `slice_clipped_tail` is set and the returned window reaches the clipped final
    /// rendered page of the slice (which may differ from the unsliced layout because omitted
    /// following blocks were not laid out below it).
    #[serde(skip)]
    pub(crate) tail_clipped_in_window: bool,
    pub warnings: Vec<String>,
    /// Machine-readable counterpart to `warnings` with stable `WarningCode` tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Result of compiling a single physical book through Typst.
#[derive(Clone)]
pub struct CompiledBook {
    pub pdf_bytes: Vec<u8>,
    pub diagnostics: BookDiagnostics,
    pub warnings: Vec<String>,
    pub typst_compile_pages: usize,
}

/// Options controlling full-book compilation (reused Typst library, memory/speed profile,
/// optional page-cap override, and containers continued from earlier physical volumes).
pub struct CompileOptions<'a> {
    pub library: &'a LazyHash<Library>,
    pub memory_profile: MemoryProfile,
    /// `Some(0)` disables the actual-page ceiling; `Some(n)` overrides it; `None` uses the profile default.
    pub max_actual_pages_override: Option<usize>,
    /// Literary containers opened in an earlier physical volume whose half-title divider is suppressed here.
    pub continued_containers: &'a BTreeSet<NodeId>,
    /// Chapter numbers for the whole project, so a left-out chapter takes no number.
    pub chapter_numbers: &'a ChapterNumbers,
}

/// Compiles a `PhysicalBook` directly via embedded Rust `typst`, extracts exact
/// layout diagnostics from the `PagedDocument`, and exports PDF bytes.
pub fn compile_book(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    imposition: &ImpositionSpec,
) -> Result<CompiledBook, TypesetError> {
    let continued = BTreeSet::new();
    let numbers = work.whole_work_chapter_numbers();
    compile_book_with_options(
        work,
        book,
        fonts,
        extra_assets,
        &BTreeMap::new(),
        imposition,
        &CompileOptions {
            library: shared_library(),
            memory_profile: MemoryProfile::Balanced,
            max_actual_pages_override: None,
            continued_containers: &continued,
            chapter_numbers: &numbers,
        },
    )
}

fn remap_keep_with_next_indices(
    indices: &BTreeSet<usize>,
    slice_start_idx: usize,
    window_len: usize,
) -> BTreeSet<usize> {
    indices
        .iter()
        .filter_map(|&idx| {
            let rel = idx.checked_sub(slice_start_idx)?;
            (rel < window_len).then_some(rel)
        })
        .collect()
}

/// Fast single-chapter sliding-window preview starting at 0-based `page_offset`
/// and honoring the caller's `MemoryProfile` cache policy.
#[allow(clippy::too_many_arguments)]
pub fn preview_chapter_window(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    page_offset: usize,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    preview_chapter_window_with_cache(
        work,
        book,
        node,
        fonts,
        library,
        extra_assets,
        image_overrides,
        max_pages,
        page_offset,
        format,
        memory_profile,
        &work.whole_work_chapter_numbers(),
        None,
    )
}

/// Returns whether `node_id` literally opens physical page 1 of `book` under `continued_containers`,
/// sharing `structure::volume_openings` (the same divider-emission truth as full compilation and
/// DOCX export) and the exact front-page sequence emitted before body content in `build_typst_source`.
pub(crate) fn node_opens_physical_page_one(
    work: &Work,
    book: &PhysicalBook,
    node_id: NodeId,
    continued_containers: &BTreeSet<NodeId>,
) -> bool {
    let has_front_pages = book.layout.include_title_page
        || book.toc.enabled
        || book.layout.added_pages.iter().any(|p| {
            p.enabled
                && matches!(
                    p.position,
                    crate::model::AddedPagePosition::BeforeTitle
                        | crate::model::AddedPagePosition::AfterTitle
                        | crate::model::AddedPagePosition::BeforeContents
                        | crate::model::AddedPagePosition::AfterContents
                )
        });
    if has_front_pages {
        return false;
    }
    let node_map = work.node_map();
    let expanded = Work::expand_node_ids_with_map(&book.node_ids, &node_map).unwrap_or_default();
    if expanded.first().copied() != Some(node_id) {
        return false;
    }
    let nodes: Vec<&LiteraryNode> = expanded
        .iter()
        .filter_map(|id| node_map.get(id).copied())
        .collect();
    let ancestors = work.ancestor_containers_map();
    let openings = crate::structure::volume_openings(&nodes, &ancestors, continued_containers);
    !openings.dividers.iter().any(|divider| divider.before == 0)
}

/// The book a chapter preview typesets: `node_id` alone, in `book`'s settings. Resolves the real
/// volume's page-numbering anchor so pre-anchor chapters (for example a Preface before
/// `FirstChapter`) omit folios just like the full compiled volume while keeping running heads,
/// the anchor chapter begins at `page_number_first`, and later chapters show chapter-local folios.
/// The crash record of a preview reads its fonts from the same book, so it names every font the
/// preview can use.
pub(crate) fn chapter_preview_book(
    work: &Work,
    book: &PhysicalBook,
    node_id: NodeId,
    continued_containers: &BTreeSet<NodeId>,
) -> PhysicalBook {
    let mut layout = book.layout.clone();
    layout.include_title_page = false;
    layout.include_end_page = false;
    layout.added_pages.clear();
    if layout.page_number_position != crate::model::PageNumberPosition::None {
        let node_map = work.node_map();
        let printed: Vec<(NodeId, crate::model::NodeKind)> =
            Work::expand_node_ids_with_map(&book.node_ids, &node_map)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| node_map.get(&id).map(|n| (id, n.kind)))
                .collect();
        let anchor = crate::typeset::markup::resolve_page_number_anchor(
            layout.page_number_start,
            printed.iter().copied(),
        );
        match anchor {
            crate::typeset::markup::ResolvedPageNumberAnchor::AtNode(anchor_id) => {
                if node_id == anchor_id {
                    layout.page_number_start = crate::model::PageNumberStart::Chapter { node_id };
                } else {
                    let precedes = printed
                        .iter()
                        .position(|&(id, _)| id == node_id)
                        .zip(printed.iter().position(|&(id, _)| id == anchor_id))
                        .map(|(n_idx, a_idx)| n_idx < a_idx)
                        .unwrap_or_else(|| {
                            let order = work.reading_order_nodes();
                            order
                                .iter()
                                .position(|n| n.id == node_id)
                                .zip(order.iter().position(|n| n.id == anchor_id))
                                .is_some_and(|(n_idx, a_idx)| n_idx < a_idx)
                        });
                    if precedes {
                        layout.page_number_position = crate::model::PageNumberPosition::None;
                    } else {
                        layout.page_number_start = crate::model::PageNumberStart::FirstPage;
                        layout.page_number_first = 1;
                    }
                }
            }
            crate::typeset::markup::ResolvedPageNumberAnchor::FirstPage => {
                if !node_opens_physical_page_one(work, book, node_id, continued_containers) {
                    layout.page_number_first = 1;
                }
            }
        }
    }
    PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        subtitle_pattern: book.subtitle_pattern.clone(),
        author_line: book.author_line.clone(),
        node_ids: vec![node_id],
        toc: Default::default(),
        layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    }
}

/// Controls whether chapter window compilation may use estimated mid-chapter slicing and lossy
/// block truncation (fast interactive browsing) or must preserve exact physical pagination from
/// block 0 with lossless printable blocks (Test Print PDF proofs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewSliceMode {
    Interactive,
    ExactProof,
}

/// Cached compiled chapter preview document for instant spread paging without recompiling Typst.
pub(crate) struct CachedChapterPreviewDoc {
    pub(crate) state_version: u64,
    pub(crate) font_rev: u64,
    pub(crate) volume_id: u32,
    pub(crate) node_id: NodeId,
    pub(crate) title: String,
    pub(crate) layout: LayoutSpec,
    pub(crate) slice_start_idx: usize,
    pub(crate) approx_page_base: usize,
    /// Lowest chapter page offset that may reuse this cached document. Equals `0` when the slice
    /// starts at block 0, and `approx_page_base + 1` for shifted mid-chapter slices so the
    /// estimated boundary lead-in page never serves backward navigation or synthetic openers.
    pub(crate) reusable_start_page: usize,
    pub(crate) was_truncated: bool,
    /// `true` when blocks after this slice were omitted or clipped to stay within preview budgets.
    pub(crate) slice_clipped_tail: bool,
    /// `true` when a block inside this slice was lossily truncated to stay within preview budgets.
    pub(crate) has_lossy_clip: bool,
    pub(crate) stable_total_est: Option<usize>,
    pub(crate) total_chapter_pages: usize,
    pub(crate) document: PagedDocument,
    pub(crate) world_source: typst::syntax::Source,
    pub(crate) source_blocks: PrintedBlocks,
    pub(crate) base_warnings: Vec<StructuredWarning>,
    pub(crate) image_pages: BTreeMap<String, usize>,
}

impl CachedChapterPreviewDoc {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn covers(
        &self,
        state_version: u64,
        font_rev: u64,
        volume_id: u32,
        node_id: NodeId,
        page_offset: usize,
        max_pages: usize,
        slice_mode: PreviewSliceMode,
    ) -> bool {
        if self.state_version != state_version
            || self.font_rev != font_rev
            || self.volume_id != volume_id
            || self.node_id != node_id
        {
            return false;
        }
        if slice_mode == PreviewSliceMode::ExactProof
            && (self.slice_start_idx > 0 || self.has_lossy_clip)
        {
            return false;
        }
        if !self.was_truncated {
            return true;
        }
        if page_offset < self.reusable_start_page || (page_offset == 0 && self.slice_start_idx > 0)
        {
            return false;
        }
        let slice_end = self
            .approx_page_base
            .saturating_add(self.document.pages().len());
        let requested_end = page_offset.saturating_add(max_pages.clamp(1, 32));
        if !self.slice_clipped_tail {
            page_offset < slice_end
        } else {
            // Whenever later blocks were omitted or clipped, the slice's final page can be
            // incomplete regardless of why slicing stopped. Require at least one following
            // compiled page so neither ExactProof nor Interactive serves a partial trailing page.
            requested_end < slice_end
        }
    }

    pub(crate) fn render_window(
        &self,
        fonts: &FontRegistry,
        max_pages: usize,
        page_offset: usize,
        format: PreviewFormat,
    ) -> Result<ChapterPreview, TypesetError> {
        let target_pages_clamped = max_pages.clamp(1, 32);
        let slice_pages = self.document.pages().len();
        let local_offset = if slice_pages == 0 {
            0
        } else {
            page_offset
                .saturating_sub(self.approx_page_base)
                .min(slice_pages.saturating_sub(1))
        };
        let effective_offset = self.approx_page_base.saturating_add(local_offset);
        let remaining = slice_pages.saturating_sub(local_offset);
        let limit = target_pages_clamped.min(remaining.max(1));

        let mut structured_warnings = self.base_warnings.clone();
        if let Some(warning) = chapter_leading_warning(&self.layout, self.node_id) {
            let first_page = (!self.was_truncated && remaining > 0).then_some(local_offset + 1);
            structured_warnings.push(warning.on_page(first_page));
        }
        let window = local_offset..local_offset + limit;
        detect_craft_layout_warnings(
            &self.document,
            &self.layout,
            fonts,
            window.clone(),
            self.approx_page_base,
            &mut structured_warnings,
        );
        text_bounds::check_text_bounds(
            &self.document,
            &self.layout,
            window.clone(),
            self.approx_page_base,
            &mut structured_warnings,
        );
        detect_preview_warnings(
            &self.document,
            &self.layout,
            fonts,
            &GlyphSources {
                source: &self.world_source,
                blocks: &self.source_blocks,
                block_base: self.slice_start_idx,
            },
            window.clone(),
            self.approx_page_base,
            &mut structured_warnings,
        );
        let edge_art_pages = edge_art_pages(&self.document, &self.layout, window);

        let (svgs, pdf_bytes, rendered_pages) = match format {
            PreviewFormat::Svg => {
                let opts = SvgOptions::default();
                let pages: Vec<String> = self
                    .document
                    .pages()
                    .iter()
                    .skip(local_offset)
                    .take(limit)
                    .map(|page| typst_svg::svg(page, &opts))
                    .collect();
                let count = pages.len();
                (pages, None, count)
            }
            PreviewFormat::Pdf => {
                let start_1 = NonZeroUsize::new(local_offset + 1);
                let end_1 = NonZeroUsize::new((local_offset + limit).min(slice_pages.max(1)));
                let pdf_options = PdfOptions {
                    ident: Smart::Auto,
                    creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
                    page_ranges: Some(PageRanges::new(vec![start_1..=end_1])),
                    tagged: false,
                    ..PdfOptions::default()
                };
                let bytes = typst_pdf::pdf(&self.document, &pdf_options).map_err(|errs| {
                    let joined = errs
                        .into_iter()
                        .map(|e| e.message.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    TypesetError::PdfExport(joined)
                })?;
                (Vec::new(), Some(bytes), remaining.min(limit))
            }
        };

        let warnings = structured_warnings
            .iter()
            .map(|w| w.message.clone())
            .collect();

        Ok(ChapterPreview {
            node_id: self.node_id,
            title: self.title.clone(),
            format,
            page_offset: effective_offset,
            total_chapter_pages: self.total_chapter_pages,
            total_pages_estimated: self.stable_total_est.is_some(),
            rendered_pages,
            truncated: self.was_truncated
                || effective_offset.saturating_add(rendered_pages) < self.total_chapter_pages,
            image_pages: self.image_pages.clone(),
            svgs,
            pdf_bytes,
            edge_art_pages,
            slice_clipped_tail: self.slice_clipped_tail,
            has_lossy_clip: self.has_lossy_clip,
            tail_clipped_in_window: self.slice_clipped_tail
                && local_offset.saturating_add(rendered_pages) >= slice_pages,
            warnings,
            structured_warnings,
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_chapter_window_with_cache(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    page_offset: usize,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
    chapter_numbers: &ChapterNumbers,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<ChapterPreview, TypesetError> {
    preview_chapter_window_with_doc_cache(
        work,
        book,
        node,
        fonts,
        library,
        extra_assets,
        image_overrides,
        max_pages,
        page_offset,
        format,
        memory_profile,
        chapter_numbers,
        &BTreeSet::new(),
        asset_cache,
        None,
        0,
        0,
        PreviewSliceMode::Interactive,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_chapter_window_with_doc_cache(
    work: &Work,
    book: &PhysicalBook,
    node: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    max_pages: usize,
    page_offset: usize,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
    chapter_numbers: &ChapterNumbers,
    continued_containers: &BTreeSet<NodeId>,
    mut asset_cache: Option<&mut PreparedAssetCache>,
    doc_cache: Option<&mut Option<CachedChapterPreviewDoc>>,
    state_version: u64,
    font_rev: u64,
    slice_mode: PreviewSliceMode,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }

    if memory_profile != MemoryProfile::LowMemory
        && let Some(Some(cached)) = doc_cache.as_deref()
        && cached.covers(
            state_version,
            font_rev,
            book.id,
            node.id,
            page_offset,
            max_pages,
            slice_mode,
        )
    {
        return cached.render_window(fonts, max_pages, page_offset, format);
    }

    let mut preview_book = chapter_preview_book(work, book, node.id, continued_containers);

    // Guard against giant monolithic single-chapter EPUBs (e.g. a 2.7M-word XHTML or a paragraph
    // packed with 10,000-character words) so `preview_chapter` never OOMs, while preserving exact
    // stable page counts for normal chapters and sliding forward cleanly when browsed past opening
    // blocks. Up to 32 pages are permitted internally so Sextodecimo (16-up) test prints can build
    // a full 32-page sheet window.
    let target_pages_clamped = max_pages.clamp(1, 32);
    let end_target = page_offset.saturating_add(target_pages_clamped);
    let est_full_pages = crate::structure::estimate_node_raw_pages_with_images(
        node,
        &preview_book.layout,
        image_overrides,
    );
    let chapter_nested_blocks: usize = node
        .blocks
        .iter()
        .map(count_nested_blocks)
        .fold(0usize, usize::saturating_add);
    let chapter_chars: usize = node.blocks.iter().map(block_text_bytes).sum();
    let chapter_table_cells: usize = node
        .blocks
        .iter()
        .map(crate::structure::count_block_table_cells)
        .fold(0usize, usize::saturating_add);
    let exceeds_single_shot_budget = chapter_nested_blocks > MAX_PREVIEW_BLOCKS
        || node.own_word_count() > MAX_PREVIEW_WORDS
        || chapter_chars > MAX_PREVIEW_CHARS
        || chapter_table_cells > MAX_PREVIEW_TABLE_CELLS
        || est_full_pages > MAX_PREVIEW_EST_PAGES;
    let exact_proof = slice_mode == PreviewSliceMode::ExactProof;
    let body_h_pt = ((preview_book.layout.trim_height_mm
        - preview_book.layout.margin_top_mm
        - preview_book.layout.margin_bottom_mm)
        * (72.0 / 25.4))
        .max(12.0);
    let line_step = preview_book
        .layout
        .leading_pt
        .max(preview_book.layout.font_size_pt)
        .max(4.0);
    let lines_per_page = (body_h_pt / line_step).max(1.0);
    let orig_kwn = preview_book
        .layout
        .keep_with_next_blocks
        .get(&node.id)
        .cloned();
    let display_title =
        work.resolved_node_title(node.id, work.language_for(&book.layout), chapter_numbers);
    // Never spend preview pages on outer Volume/Part half-title dividers; preview the chapter itself.
    let zero_heading_tracking = volume_zero_heading_tracking(work, book)
        || display_title.chars().any(is_cursive_joining_char);

    let mut ignore_soft_line_budget = false;
    let (
        was_truncated,
        slice_clipped_tail,
        has_lossy_clip,
        slice_start_idx,
        approx_page_base,
        stable_total_est,
        document,
        world_source,
        source_blocks,
        structured_warnings,
    ) = loop {
        if let Some(ref orig) = orig_kwn {
            preview_book
                .layout
                .keep_with_next_blocks
                .insert(node.id, orig.clone());
        }
        let (
            sliced_node_owned,
            was_truncated,
            slice_clipped_tail,
            has_lossy_clip,
            stopped_at_soft_line_budget,
            slice_start_idx,
            approx_page_base,
            stable_total_est,
        ) = if exceeds_single_shot_budget {
            let (start_idx, page_base) = if exact_proof {
                (0, 0)
            } else {
                compute_preview_slice_origin(
                    node.id,
                    &node.blocks,
                    &preview_book.layout,
                    image_overrides,
                    page_offset,
                    lines_per_page,
                )
            };
            let window_pages = end_target.saturating_sub(page_base);
            let window_line_budget = (window_pages as f64 + 6.0) * lines_per_page;
            let window_char_budget = if exact_proof {
                MAX_PREVIEW_CHARS
            } else {
                window_pages
                    .saturating_add(6)
                    .saturating_mul(4_000)
                    .clamp(16_000, MAX_PREVIEW_CHARS)
            };

            let mut kept_blocks = Vec::new();
            let mut acc_blocks = 0usize;
            let mut acc_lines = 0.0f64;
            let mut acc_words = 0usize;
            let mut acc_chars = 0usize;
            let mut acc_table_cells = 0usize;
            let mut clipped_block = false;
            let mut stopped_soft_lines = false;
            for blk in &node.blocks[start_idx..] {
                let blk_blocks = count_nested_blocks(blk);
                let blk_chars = block_text_bytes(blk);
                let blk_words = blk.word_count();
                let blk_table_cells = crate::structure::count_block_table_cells(blk);
                if !kept_blocks.is_empty()
                    && (acc_blocks >= MAX_PREVIEW_BLOCKS || acc_words >= MAX_PREVIEW_WORDS)
                {
                    break;
                }
                if !ignore_soft_line_budget
                    && !kept_blocks.is_empty()
                    && acc_blocks >= 12
                    && acc_lines >= window_line_budget
                {
                    stopped_soft_lines = true;
                    break;
                }
                let exceeds_blocks = acc_blocks.saturating_add(blk_blocks) > MAX_PREVIEW_BLOCKS;
                let exceeds_chars = acc_chars.saturating_add(blk_chars) > window_char_budget;
                let exceeds_words = acc_words.saturating_add(blk_words) > MAX_PREVIEW_WORDS;
                let exceeds_cells =
                    acc_table_cells.saturating_add(blk_table_cells) > MAX_PREVIEW_TABLE_CELLS;
                if exceeds_blocks || exceeds_chars || exceeds_words || exceeds_cells {
                    if !exact_proof {
                        let mut budget = PreviewTruncateBudget {
                            rem_bytes: window_char_budget.saturating_sub(acc_chars),
                            rem_words: MAX_PREVIEW_WORDS.saturating_sub(acc_words),
                            rem_cells: MAX_PREVIEW_TABLE_CELLS.saturating_sub(acc_table_cells),
                            rem_blocks: MAX_PREVIEW_BLOCKS.saturating_sub(acc_blocks),
                            hit_limit: false,
                        };
                        if kept_blocks.is_empty() {
                            budget.rem_bytes = budget.rem_bytes.clamp(4_096, MAX_PREVIEW_CHARS);
                            budget.rem_words = budget.rem_words.max(1);
                            budget.rem_cells = budget.rem_cells.max(1);
                            budget.rem_blocks = budget.rem_blocks.max(1);
                        }
                        if (kept_blocks.is_empty()
                            || (acc_lines < window_line_budget && budget.rem_bytes >= 1_024))
                            && budget.rem_words > 0
                            && budget.rem_blocks > 0
                            && let Some(truncated_blk) =
                                truncate_block_for_preview(blk, &mut budget)
                        {
                            kept_blocks.push(truncated_blk);
                            clipped_block = true;
                        }
                    }
                    break;
                }
                acc_lines += crate::structure::estimate_block_lines_with_images(
                    blk,
                    &preview_book.layout,
                    image_overrides,
                );
                acc_blocks = acc_blocks.saturating_add(blk_blocks);
                acc_words = acc_words.saturating_add(blk_words);
                acc_chars = acc_chars.saturating_add(blk_chars);
                acc_table_cells = acc_table_cells.saturating_add(blk_table_cells);
                kept_blocks.push(blk.clone());
            }
            let clipped_tail = clipped_block || start_idx + kept_blocks.len() < node.blocks.len();
            let lossy_clip = clipped_block || (kept_blocks.is_empty() && !node.blocks.is_empty());
            let truncated = start_idx > 0 || clipped_tail;
            let stable_est = truncated.then(|| (est_full_pages.ceil() as usize).max(1));
            (
                Some(LiteraryNode {
                    id: node.id,
                    kind: node.kind,
                    title: node.title.clone(),
                    blocks: kept_blocks,
                    children: Vec::new(),
                }),
                truncated,
                clipped_tail,
                lossy_clip,
                stopped_soft_lines,
                start_idx,
                page_base,
                stable_est,
            )
        } else {
            (None, false, false, false, false, 0, 0, None)
        };
        let effective_node = sliced_node_owned.as_ref().unwrap_or(node);
        // Remap `keep_with_next_blocks` and per-occurrence image caption overrides into the sliced
        // preview window so a shifted window keeps the intended block sticky and captioned.
        if was_truncated
            && let Some(indices) = preview_book.layout.keep_with_next_blocks.get_mut(&node.id)
        {
            *indices =
                remap_keep_with_next_indices(indices, slice_start_idx, effective_node.blocks.len());
        }
        let remapped_image_overrides = if was_truncated
            && slice_start_idx > 0
            && image_overrides
                .values()
                .any(|s| !s.occurrence_caption_overrides.is_empty())
        {
            let mut cloned = image_overrides.clone();
            for spec in cloned.values_mut() {
                if spec.occurrence_caption_overrides.is_empty() {
                    continue;
                }
                let mut next_map = BTreeMap::new();
                for (key, val) in std::mem::take(&mut spec.occurrence_caption_overrides) {
                    if let Some((nid, mut path)) = ImageSpec::parse_occurrence_key(&key)
                        && nid == node.id
                    {
                        if let Some(first) = path.first_mut()
                            && *first >= slice_start_idx
                            && *first - slice_start_idx < effective_node.blocks.len()
                        {
                            *first -= slice_start_idx;
                            next_map.insert(ImageSpec::occurrence_key_path(nid, &path), val);
                        }
                    } else {
                        next_map.insert(key, val);
                    }
                }
                spec.occurrence_caption_overrides = next_map;
            }
            Some(cloned)
        } else {
            None
        };
        let effective_image_overrides =
            remapped_image_overrides.as_ref().unwrap_or(image_overrides);

        let needed = collect_needed_assets(effective_node, &preview_book.layout);
        let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_bytes(
            &work.assets,
            extra_assets,
            effective_image_overrides,
            &preview_book.layout,
            Some(&needed),
            asset_cache.as_deref_mut(),
            memory_profile != MemoryProfile::LowMemory,
        );

        let source = generate_typst_source_with_page_offset(
            work,
            &preview_book,
            &[effective_node],
            &prepared_assets,
            effective_image_overrides,
            false,
            Some(fonts),
            &BTreeSet::new(),
            zero_heading_tracking,
            chapter_numbers,
            approx_page_base,
            &[],
            // Always resolve the fallback font stack from the full chapter so sliced/shifted
            // preview windows render with the same typography and DA-11 attribution as page 1.
            Some((&[node], image_overrides)),
        );
        let world = QuireWorld::new_with_bytes(library, source.markup, fonts, virtual_files);
        let warned = typst::compile::<PagedDocument>(&world);
        let mut structured_warnings = collect_content_warnings(
            work,
            &preview_book,
            &[effective_node],
            false,
            fonts,
            effective_image_overrides,
            &prepared_assets,
            &bad_assets,
            &BTreeSet::new(),
            chapter_numbers,
        );
        structured_warnings.extend(source.warnings);
        if was_truncated {
            if slice_start_idx == 0 {
                structured_warnings.push(StructuredWarning::general(format!(
                    "chapter exceeded preview budget and was truncated to its opening {} blocks for fast preview",
                    effective_node.blocks.len()
                )));
            } else {
                structured_warnings.push(StructuredWarning::general(format!(
                    "chapter exceeded preview budget and is showing a window of {} blocks starting at block {} (around page {})",
                    effective_node.blocks.len(),
                    slice_start_idx + 1,
                    approx_page_base + 1,
                )));
            }
        }
        push_typst_warnings(&mut structured_warnings, &warned.warnings, fonts);
        let document = match warned.output {
            Ok(doc) => doc,
            Err(errs) => {
                evict_typst_cache();
                let joined = errs
                    .into_iter()
                    .map(|e| e.message.to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(TypesetError::Compile(joined));
            }
        };

        // If `ExactProof` stopped early solely on the soft line estimate before clearing the
        // requested proof window, retry once up to the hard preview ceilings so overestimates
        // (e.g., many compact images or short blocks) never cause cache-dependent proof failures.
        if exact_proof
            && !ignore_soft_line_budget
            && stopped_at_soft_line_budget
            && slice_clipped_tail
            && document.pages().len() <= end_target
        {
            drop(document);
            ignore_soft_line_budget = true;
            continue;
        }

        break (
            was_truncated,
            slice_clipped_tail,
            has_lossy_clip,
            slice_start_idx,
            approx_page_base,
            stable_total_est,
            document,
            world.source,
            source.blocks,
            structured_warnings,
        );
    };

    let slice_pages = document.pages().len();
    let image_pages =
        crate::diagnostics::preview_image_pages(&document, slice_start_idx, approx_page_base);
    let total_chapter_pages = stable_total_est
        .map(|est| est.max(approx_page_base.saturating_add(slice_pages)))
        .unwrap_or(slice_pages);
    let reusable_start_page = if slice_start_idx == 0 {
        0
    } else {
        approx_page_base.saturating_add(1)
    };
    let can_cache =
        !(exact_proof && (has_lossy_clip || (slice_clipped_tail && slice_pages <= end_target)));
    let cached_doc = CachedChapterPreviewDoc {
        state_version,
        font_rev,
        volume_id: book.id,
        node_id: node.id,
        title: display_title,
        layout: preview_book.layout,
        slice_start_idx,
        approx_page_base,
        reusable_start_page,
        was_truncated,
        slice_clipped_tail,
        has_lossy_clip,
        stable_total_est,
        total_chapter_pages,
        document,
        world_source,
        source_blocks,
        base_warnings: structured_warnings,
        image_pages,
    };
    let res = cached_doc.render_window(fonts, max_pages, page_offset, format);
    if can_cache
        && memory_profile != MemoryProfile::LowMemory
        && let Some(slot) = doc_cache
    {
        *slot = Some(cached_doc);
    } else {
        drop(cached_doc);
    }
    memory_profile.evict_typst_cache();
    res
}

/// Fast single-page preview of a literary container's printed half-title divider page
/// (Book / Part / Volume), honoring custom `divider_page_assets` when configured.
#[allow(clippy::too_many_arguments)]
pub fn preview_divider_page(
    work: &Work,
    book: &PhysicalBook,
    container: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    preview_divider_page_with_cache(
        work,
        book,
        container,
        fonts,
        library,
        extra_assets,
        image_overrides,
        format,
        1,
        memory_profile,
        &work.whole_work_chapter_numbers(),
        None,
    )
}

/// Shared preview book and resolved title for both `preview_divider_page_with_cache` and
/// `DA-11` crash-attribution font resolution.
pub(crate) fn divider_preview_book_and_text(
    work: &Work,
    book: &PhysicalBook,
    container: &LiteraryNode,
    chapter_numbers: &ChapterNumbers,
) -> (PhysicalBook, String) {
    let mut preview_layout = book.layout.clone();
    preview_layout.include_title_page = false;
    preview_layout.include_end_page = false;
    preview_layout.added_pages.clear();
    let preview_book = PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        subtitle_pattern: book.subtitle_pattern.clone(),
        author_line: book.author_line.clone(),
        node_ids: vec![container.id],
        toc: Default::default(),
        layout: preview_layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    };
    let title = work.resolved_node_title(
        container.id,
        work.language_for(&book.layout),
        chapter_numbers,
    );
    (preview_book, title)
}

/// Shared preview book and optional end-page lines for both `preview_special_page_with_cache`
/// and `DA-11` crash-attribution font resolution.
pub(crate) fn special_page_preview_book_and_text(
    work: &Work,
    book: &PhysicalBook,
    kind: PreviewPageKind,
) -> (PhysicalBook, Option<EndPageLines>) {
    let mut preview_layout = book.layout.clone();
    preview_layout.include_title_page = false;
    preview_layout.include_end_page = false;
    preview_layout.added_pages.clear();
    let preview_book = PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        subtitle_pattern: book.subtitle_pattern.clone(),
        author_line: book.author_line.clone(),
        node_ids: Vec::new(),
        toc: Default::default(),
        layout: preview_layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    };
    let end_lines = (kind == PreviewPageKind::EndPage)
        .then(|| resolve_end_page_lines_for_work(work, &preview_book));
    (preview_book, end_lines)
}

/// Shared preview book and rendered text lines for both `preview_added_page_with_cache` and
/// `DA-11` crash-attribution font resolution.
pub(crate) fn added_page_preview_book_and_text(
    book: &PhysicalBook,
    page: &AddedPage,
) -> (PhysicalBook, Vec<String>) {
    let mut preview_layout = book.layout.clone();
    preview_layout.include_title_page = false;
    preview_layout.include_end_page = false;
    preview_layout.added_pages.clear();
    let preview_book = PhysicalBook {
        id: book.id,
        title: book.title.clone(),
        subtitle: book.subtitle.clone(),
        subtitle_pattern: book.subtitle_pattern.clone(),
        author_line: book.author_line.clone(),
        node_ids: Vec::new(),
        toc: Default::default(),
        layout: preview_layout,
        imposition: book.imposition.clone(),
        paper_caliper_mm: book.paper_caliper_mm,
    };
    let mut extra = vec![page.name.clone()];
    if let Some(ref h) = page.heading {
        extra.push(h.clone());
    }
    if let Some(ref t) = page.text {
        extra.push(t.clone());
    }
    if let Some(ref s) = page.source {
        extra.push(s.clone());
    }
    (preview_book, extra)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_divider_page_with_cache(
    work: &Work,
    book: &PhysicalBook,
    container: &LiteraryNode,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    max_pages: usize,
    memory_profile: MemoryProfile,
    chapter_numbers: &ChapterNumbers,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let (preview_book, container_display_title) =
        divider_preview_book_and_text(work, book, container, chapter_numbers);

    let needed = collect_page_needed_assets(
        preview_book.layout.divider_page_assets.get(&container.id),
        &preview_book.layout.divider_ornament,
    );
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_bytes(
        &work.assets,
        extra_assets,
        image_overrides,
        &preview_book.layout,
        Some(&needed),
        asset_cache,
        memory_profile != MemoryProfile::LowMemory,
    );

    let depth = (work.ancestor_containers(container.id).len() + 1).min(2);
    let zero_heading_tracking = volume_zero_heading_tracking(work, book)
        || container_display_title.chars().any(is_cursive_joining_char);
    let mut markup = generate_typst_source_with_preamble_text(
        work,
        &preview_book,
        &[],
        &prepared_assets,
        image_overrides,
        false,
        Some(fonts),
        &BTreeSet::new(),
        zero_heading_tracking,
        chapter_numbers,
        &[container_display_title.as_str()],
    )
    .markup;
    emit_divider_page(
        &mut markup,
        container.id,
        &container_display_title,
        depth,
        false,
        &preview_book.layout,
        &prepared_assets,
        "",
    );

    let world = QuireWorld::new_with_bytes(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let mut structured_warnings = collect_divider_warnings(
        &preview_book.layout,
        container,
        &container_display_title,
        fonts,
        &prepared_assets,
        &bad_assets,
    );
    push_typst_warnings(&mut structured_warnings, &warned.warnings, fonts);
    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    render_named_preview(
        document,
        &book.layout,
        container.id,
        container_display_title,
        format,
        max_pages,
        structured_warnings,
        memory_profile,
    )
}

/// Fast single-page preview of a physical book's named special page (`TitlePage` or `EndPage`),
/// honoring custom artwork and framing even when the page is currently toggled off.
#[allow(clippy::too_many_arguments)]
pub fn preview_special_page(
    work: &Work,
    book: &PhysicalBook,
    kind: PreviewPageKind,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    preview_special_page_with_cache(
        work,
        book,
        kind,
        fonts,
        library,
        extra_assets,
        image_overrides,
        format,
        1,
        memory_profile,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_special_page_with_cache(
    work: &Work,
    book: &PhysicalBook,
    kind: PreviewPageKind,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    max_pages: usize,
    memory_profile: MemoryProfile,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let (preview_book, end_lines) = special_page_preview_book_and_text(work, book, kind);

    let layout = &preview_book.layout;
    let (artwork, artwork_role, ornament, ornament_role) = match kind {
        PreviewPageKind::TitlePage => (
            layout.title_page_asset.as_ref(),
            ImageRole::TitlePage,
            &layout.title_page_ornament,
            ImageRole::TitlePageOrnament,
        ),
        PreviewPageKind::EndPage => (
            layout.end_page_asset.as_ref(),
            ImageRole::EndPage,
            &layout.end_page_ornament,
            ImageRole::EndPageOrnament,
        ),
        PreviewPageKind::DividerPage | PreviewPageKind::AddedPage => {
            return Err(TypesetError::Compile(
                "preview_special_page requires title_page or end_page".into(),
            ));
        }
    };
    let needed = collect_page_needed_assets(artwork, ornament);
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_bytes(
        &work.assets,
        extra_assets,
        image_overrides,
        &preview_book.layout,
        Some(&needed),
        asset_cache,
        memory_profile != MemoryProfile::LowMemory,
    );

    let mut extra_scan_text: Vec<&str> = Vec::new();
    if let Some(ref lines) = end_lines {
        extra_scan_text.push(lines.title.as_str());
        if let Some(ref sub) = lines.subtitle {
            extra_scan_text.push(sub.as_str());
        }
    }
    let zero_heading_tracking = volume_zero_heading_tracking(work, book);
    let mut markup = generate_typst_source_with_preamble_text(
        work,
        &preview_book,
        &[],
        &prepared_assets,
        image_overrides,
        false,
        Some(fonts),
        &BTreeSet::new(),
        zero_heading_tracking,
        &ChapterNumbers::default(),
        &extra_scan_text,
    )
    .markup;
    let title = match kind {
        PreviewPageKind::TitlePage => {
            emit_title_page(&mut markup, work, &preview_book, &prepared_assets);
            preview_book.title.clone()
        }
        PreviewPageKind::EndPage => {
            emit_end_page(&mut markup, work, &preview_book, false, &prepared_assets);
            end_lines.expect("end_lines computed for EndPage").title
        }
        PreviewPageKind::DividerPage | PreviewPageKind::AddedPage => unreachable!(),
    };

    let world = QuireWorld::new_with_bytes(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let mut structured_warnings: Vec<StructuredWarning> = Vec::new();
    if let Some(aid) = artwork
        && let Some(reason) = bad_assets.get(aid)
    {
        structured_warnings.push(StructuredWarning::unreadable_layout_asset(
            artwork_role,
            aid.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if page_artwork(artwork, &prepared_assets).is_none() {
        push_ornament_warning(
            ornament_role,
            layout,
            &prepared_assets,
            &bad_assets,
            &mut structured_warnings,
        );
    }
    push_typst_warnings(&mut structured_warnings, &warned.warnings, fonts);
    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    render_named_preview(
        document,
        &book.layout,
        NodeId(0),
        title,
        format,
        max_pages,
        structured_warnings,
        memory_profile,
    )
}

/// Fast single-page preview of a user-added binder page, honoring custom artwork and
/// framing even when the page is currently toggled off.
#[allow(clippy::too_many_arguments)]
pub fn preview_added_page(
    work: &Work,
    book: &PhysicalBook,
    page: &AddedPage,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    preview_added_page_with_cache(
        work,
        book,
        page,
        fonts,
        library,
        extra_assets,
        image_overrides,
        format,
        1,
        memory_profile,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_added_page_with_cache(
    work: &Work,
    book: &PhysicalBook,
    page: &AddedPage,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    format: PreviewFormat,
    max_pages: usize,
    memory_profile: MemoryProfile,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<ChapterPreview, TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let (preview_book, extra_owned) = added_page_preview_book_and_text(book, page);
    let extra_scan_text: Vec<&str> = extra_owned.iter().map(String::as_str).collect();

    let mut needed = HashSet::new();
    if let Some(ref aid) = page.asset_id {
        needed.insert(aid.clone());
    }
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_bytes(
        &work.assets,
        extra_assets,
        image_overrides,
        &book.layout,
        Some(&needed),
        asset_cache,
        memory_profile != MemoryProfile::LowMemory,
    );

    let zero_heading_tracking = volume_zero_heading_tracking(work, book);
    let mut markup = generate_typst_source_with_preamble_text(
        work,
        &preview_book,
        &[],
        &prepared_assets,
        image_overrides,
        false,
        Some(fonts),
        &BTreeSet::new(),
        zero_heading_tracking,
        &ChapterNumbers::default(),
        &extra_scan_text,
    )
    .markup;
    emit_added_page(
        &mut markup,
        page,
        &book.title,
        false,
        &book.layout,
        &prepared_assets,
    );

    let world = QuireWorld::new_with_bytes(library, markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let mut structured_warnings: Vec<StructuredWarning> = Vec::new();
    if let Some(ref aid) = page.asset_id
        && let Some(reason) = bad_assets.get(aid)
    {
        structured_warnings.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::AddedPage,
            aid.0.clone(),
            None,
            None,
            reason,
        ));
    }
    push_typst_warnings(&mut structured_warnings, &warned.warnings, fonts);
    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    render_named_preview(
        document,
        &book.layout,
        NodeId(0),
        page.name.clone(),
        format,
        max_pages,
        structured_warnings,
        memory_profile,
    )
}

/// A title can wrap across pages on a small trim, and a blank leaf has two sides.
/// Named previews always start at the first page and report the whole typeset span.
#[allow(clippy::too_many_arguments)]
fn render_named_preview(
    document: PagedDocument,
    layout: &LayoutSpec,
    node_id: NodeId,
    title: String,
    format: PreviewFormat,
    max_pages: usize,
    mut structured_warnings: Vec<StructuredWarning>,
    memory_profile: MemoryProfile,
) -> Result<ChapterPreview, TypesetError> {
    let total_chapter_pages = document.pages().len();
    let rendered_pages = total_chapter_pages.min(max_pages);
    let edge_art_pages = edge_art_pages(&document, layout, 0..rendered_pages);
    text_bounds::check_text_bounds(
        &document,
        layout,
        0..rendered_pages,
        0,
        &mut structured_warnings,
    );

    let res = match format {
        PreviewFormat::Svg => {
            let opts = SvgOptions::default();
            let pages = document
                .pages()
                .iter()
                .take(rendered_pages)
                .map(|page| typst_svg::svg(page, &opts))
                .collect();
            Ok((pages, None))
        }
        PreviewFormat::Pdf => {
            let pdf_options = PdfOptions {
                ident: Smart::Auto,
                creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
                page_ranges: Some(PageRanges::new(vec![
                    NonZeroUsize::new(1)..=NonZeroUsize::new(rendered_pages),
                ])),
                tagged: false,
                ..PdfOptions::default()
            };
            typst_pdf::pdf(&document, &pdf_options)
                .map(|bytes| (Vec::new(), Some(bytes)))
                .map_err(|errs| {
                    let joined = errs
                        .into_iter()
                        .map(|e| e.message.to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    TypesetError::PdfExport(joined)
                })
        }
    };
    drop(document);
    memory_profile.evict_typst_cache();
    let (svgs, pdf_bytes) = res?;
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();
    Ok(ChapterPreview {
        node_id,
        title,
        format,
        page_offset: 0,
        total_chapter_pages,
        total_pages_estimated: false,
        rendered_pages,
        truncated: rendered_pages < total_chapter_pages,
        image_pages: BTreeMap::new(),
        svgs,
        pdf_bytes,
        edge_art_pages,
        slice_clipped_tail: false,
        has_lossy_clip: false,
        tail_clipped_in_window: false,
        warnings,
        structured_warnings,
    })
}

/// Full compilation entrypoint allowing an explicit actual-page ceiling override
/// (`Some(0)` = unlimited; `Some(n)` = cap at `n` pages; `None` = profile default).
/// `continued_containers` lists literary containers this book continues from an earlier
/// volume (see `Project::containers_continued_in`); their divider pages are not repeated.
#[allow(clippy::too_many_arguments)]
pub fn compile_book_with_options(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    options: &CompileOptions<'_>,
) -> Result<CompiledBook, TypesetError> {
    compile_book_with_cache(
        work,
        book,
        fonts,
        extra_assets,
        image_overrides,
        imposition,
        options,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_book_with_cache(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    options: &CompileOptions<'_>,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<CompiledBook, TypesetError> {
    let (document, diagnostics, warnings) = compile_document_with_cache(
        work,
        book,
        fonts,
        extra_assets,
        image_overrides,
        imposition,
        options,
        asset_cache,
    )?;
    encode_compiled_pdf(document, diagnostics, warnings, options.memory_profile)
}

pub(crate) fn encode_compiled_pdf(
    document: PagedDocument,
    diagnostics: BookDiagnostics,
    warnings: Vec<String>,
    memory_profile: MemoryProfile,
) -> Result<CompiledBook, TypesetError> {
    let pdf_options = PdfOptions {
        ident: Smart::Auto,
        creator: Smart::Custom(Some(format!("Quire {}", crate::model::QUIRE_VERSION))),
        tagged: false,
        ..PdfOptions::default()
    };
    let pdf_res = typst_pdf::pdf(&document, &pdf_options).map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::PdfExport(joined)
    });

    let typst_compile_pages = document.pages().len();
    drop(document);
    memory_profile.evict_typst_cache();
    let pdf_bytes = pdf_res?;
    Ok(CompiledBook {
        pdf_bytes,
        diagnostics,
        warnings,
        typst_compile_pages,
    })
}

/// Compiles a standalone Typst source document and its virtual files against an explicit
/// [`FontRegistry`] (used to verify exported Typst source bundles in complete isolation from host
/// OS fonts and bundled session fonts).
pub fn compile_typst_source_with_files(
    markup: String,
    fonts: &FontRegistry,
    virtual_files: HashMap<String, Vec<u8>>,
) -> Result<(PagedDocument, Vec<String>), TypesetError> {
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }
    let world = QuireWorld::new(shared_library(), markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);
    let warnings = warned
        .warnings
        .into_iter()
        .map(|w| w.message.to_string())
        .collect();
    let doc = warned.output.map_err(|errs| {
        let joined = errs
            .into_iter()
            .map(|e| e.message.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        TypesetError::Compile(joined)
    })?;
    Ok((doc, warnings))
}

/// Compiles to a Typst `PagedDocument` and runs frame diagnostics (also usable by tests to inspect
/// exact laid-out text baselines, coordinates, and spacing directly).
pub fn compile_document_with_library(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    library: &LazyHash<Library>,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    let continued = BTreeSet::new();
    let numbers = work.whole_work_chapter_numbers();
    compile_document_with_options(
        work,
        book,
        fonts,
        extra_assets,
        image_overrides,
        imposition,
        &CompileOptions {
            library,
            memory_profile: MemoryProfile::Balanced,
            max_actual_pages_override: None,
            continued_containers: &continued,
            chapter_numbers: &numbers,
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compile_document_with_options(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    options: &CompileOptions<'_>,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    compile_document_with_cache(
        work,
        book,
        fonts,
        extra_assets,
        image_overrides,
        imposition,
        options,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_document_with_cache(
    work: &Work,
    book: &PhysicalBook,
    fonts: &FontRegistry,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    imposition: &ImpositionSpec,
    options: &CompileOptions<'_>,
    asset_cache: Option<&mut PreparedAssetCache>,
) -> Result<(PagedDocument, BookDiagnostics, Vec<String>), TypesetError> {
    let library = options.library;
    let memory_profile = options.memory_profile;
    let max_actual_pages_override = options.max_actual_pages_override;
    let continued_containers = options.continued_containers;
    if fonts.face_count() == 0 {
        return Err(TypesetError::NoFonts);
    }

    let node_map = work.node_map();
    let resolved_titles = work.resolved_titles_for(&book.layout, options.chapter_numbers);
    let expanded_ids = crate::model::Work::expand_node_ids_with_map(&book.node_ids, &node_map)
        .unwrap_or_else(|_| book.node_ids.clone());
    let mut titles_by_id: HashMap<NodeId, String> = HashMap::with_capacity(expanded_ids.len());
    let mut nodes: Vec<&LiteraryNode> = Vec::with_capacity(expanded_ids.len());
    for id in expanded_ids {
        if let Some(&node) = node_map.get(&id) {
            let title = resolved_titles
                .get(&id)
                .cloned()
                .unwrap_or_else(|| node.title.clone());
            titles_by_id.insert(id, title);
            nodes.push(node);
        }
    }

    let needed_assets = collect_book_needed_assets(book, &nodes);
    let (virtual_files, prepared_assets, bad_assets) = prepare_virtual_assets_bytes(
        &work.assets,
        extra_assets,
        image_overrides,
        &book.layout,
        Some(&needed_assets),
        asset_cache,
        memory_profile != MemoryProfile::LowMemory,
    );

    let zero_heading_tracking = volume_zero_heading_tracking(work, book);
    let source = generate_typst_source_with_options(
        work,
        book,
        &nodes,
        &prepared_assets,
        image_overrides,
        true,
        Some(fonts),
        continued_containers,
        zero_heading_tracking,
        options.chapter_numbers,
    );
    let world = QuireWorld::new_with_bytes(library, source.markup, fonts, virtual_files);
    let warned = typst::compile::<PagedDocument>(&world);

    let mut structured_warnings = collect_content_warnings(
        work,
        book,
        &nodes,
        true,
        fonts,
        image_overrides,
        &prepared_assets,
        &bad_assets,
        continued_containers,
        options.chapter_numbers,
    );
    structured_warnings.extend(source.warnings);
    structured_warnings.extend(
        nodes
            .iter()
            .filter_map(|node| chapter_leading_warning(&book.layout, node.id)),
    );
    if source.blocks.verse_paragraphs > 0 {
        structured_warnings.push(StructuredWarning::from(WarningDetail::VerseParagraphsSet {
            count: source.blocks.verse_paragraphs,
        }));
    }
    push_typst_warnings(&mut structured_warnings, &warned.warnings, fonts);

    let document = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            evict_typst_cache();
            let joined = errs
                .into_iter()
                .map(|e| e.message.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(TypesetError::Compile(joined));
        }
    };

    let max_actual_pages = match max_actual_pages_override {
        Some(0) => usize::MAX,
        Some(limit) => limit,
        None => memory_profile.max_actual_compile_pages(),
    };
    if document.pages().len() > max_actual_pages {
        let pages = document.pages().len();
        drop(document);
        evict_typst_cache();
        return Err(TypesetError::PageLimitExceeded {
            pages,
            max_pages: max_actual_pages,
        });
    }

    detect_craft_layout_warnings(
        &document,
        &book.layout,
        fonts,
        0..document.pages().len(),
        0,
        &mut structured_warnings,
    );
    text_bounds::check_text_bounds(
        &document,
        &book.layout,
        0..document.pages().len(),
        0,
        &mut structured_warnings,
    );

    let initial_messages: Vec<String> = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();
    let diagnostics = analyze_document_with_sources(
        &document,
        Some(&GlyphSources {
            source: &world.source,
            blocks: &source.blocks,
            block_base: 0,
        }),
        book,
        &nodes,
        &titles_by_id,
        work,
        extra_assets,
        continued_containers,
        image_overrides,
        imposition,
        structured_warnings,
    );
    Ok((document, diagnostics, initial_messages))
}

fn block_text_bytes(block: &crate::model::Block) -> usize {
    fn inlines_bytes(inlines: &[crate::model::Inline]) -> usize {
        inlines
            .iter()
            .map(|i| match i {
                crate::model::Inline::Text(s)
                | crate::model::Inline::Superscript(s)
                | crate::model::Inline::Subscript(s) => s.len(),
                crate::model::Inline::Ruby { base, annotation } => {
                    base.len().saturating_add(annotation.len()).max(1)
                }
                crate::model::Inline::Emphasis(c) | crate::model::Inline::Strong(c) => {
                    inlines_bytes(c)
                }
                crate::model::Inline::Footnote(c) => inlines_bytes(c).saturating_add(2),
                crate::model::Inline::LineBreak => 1,
            })
            .sum()
    }
    match block {
        crate::model::Block::Paragraph { content, .. }
        | crate::model::Block::Heading { content, .. }
        | crate::model::Block::Preformatted { content, .. } => inlines_bytes(content),
        crate::model::Block::SceneBreak => 0,
        crate::model::Block::BlockQuote(children) => children.iter().map(block_text_bytes).sum(),
        crate::model::Block::List { items, .. } => items.iter().map(|i| inlines_bytes(i)).sum(),
        crate::model::Block::Table { headers, rows } => {
            headers.iter().map(|h| inlines_bytes(h)).sum::<usize>()
                + rows
                    .iter()
                    .flat_map(|r| r.iter())
                    .map(|c| inlines_bytes(c))
                    .sum::<usize>()
        }
        crate::model::Block::Image { alt, caption, .. } => {
            alt.len() + caption.as_ref().map_or(0, String::len)
        }
    }
}

/// Counts `block` plus nested `BlockQuote` children and `List` items so deeply or widely nested
/// containers cannot bypass `MAX_PREVIEW_BLOCKS`.
fn count_nested_blocks(block: &crate::model::Block) -> usize {
    match block {
        crate::model::Block::BlockQuote(children) => children
            .iter()
            .map(count_nested_blocks)
            .fold(1usize, usize::saturating_add),
        crate::model::Block::List { items, .. } => 1usize.saturating_add(items.len()),
        _ => 1,
    }
}

/// Chooses `(slice_start_idx, approx_page_base)` for a bounded mid-chapter interactive preview.
///
/// Guarantees:
/// - `approx_page_base.is_multiple_of(2)` so Typst physical recto/verso parity (`inside`/`outside`
///   margins and `calc.even(here().page())`) matches the unsliced chapter.
/// - `(approx_page_base == 0) == (slice_start_idx == 0)` so a shifted slice never advertises page 0.
/// - `slice_start_idx` never splits a visible image from its consumed paired caption paragraph.
/// - When `slice_start_idx > 0`, `approx_page_base <= page_offset.saturating_sub(2)` and
///   `|skipped_lines / lines_per_page - approx_page_base| <= 0.25` (never admitting 0.5-page ties).
fn compute_preview_slice_origin(
    node_id: NodeId,
    blocks: &[crate::model::Block],
    layout: &LayoutSpec,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    page_offset: usize,
    lines_per_page: f64,
) -> (usize, usize) {
    let skip_pages_goal = page_offset.saturating_sub(2) & !1;
    if skip_pages_goal == 0 || blocks.len() <= 1 {
        return (0, 0);
    }
    let max_skip_lines = (skip_pages_goal as f64 + 0.25) * lines_per_page;
    let mut skipped_lines = 0.0f64;
    let mut best: Option<(usize, usize, f64)> = None;
    let mut i = 0usize;
    while i < blocks.len() {
        let blk = &blocks[i];
        let consumed_caption = matches!(blk, crate::model::Block::Image { asset_id, .. }
            if image_overrides
                .get(asset_id)
                .unwrap_or(ImageSpec::default_ref())
                .printed_caption_at(node_id, &[], blocks, i)
                .1);
        let next_idx = i + if consumed_caption { 2 } else { 1 };
        if next_idx >= blocks.len() {
            break;
        }
        skipped_lines +=
            crate::structure::estimate_block_lines_with_images(blk, layout, image_overrides);
        if skipped_lines > max_skip_lines {
            break;
        }
        let ratio = skipped_lines / lines_per_page;
        let nearest = ratio.round() as usize;
        let err = (ratio - nearest as f64).abs();
        if nearest > 0
            && nearest.is_multiple_of(2)
            && nearest <= skip_pages_goal
            && err <= 0.25
            && best.is_none_or(|(_, best_page, best_err)| {
                nearest > best_page || (nearest == best_page && err < best_err)
            })
        {
            best = Some((next_idx, nearest, err));
        }
        i = next_idx;
    }
    best.map_or((0, 0), |(start_idx, page_base, _)| (start_idx, page_base))
}

struct PreviewTruncateBudget {
    rem_bytes: usize,
    rem_words: usize,
    rem_cells: usize,
    rem_blocks: usize,
    hit_limit: bool,
}

fn would_exceed_word_cap(
    mut candidate: crate::model::work::ScriptWordCounter,
    footnote_depth: usize,
    max_words: usize,
) -> bool {
    for _ in 0..footnote_depth {
        candidate.push("]");
    }
    candidate.finish() > max_words
}

fn truncate_str_bytes_only(s: &str, rem_bytes: &mut usize, hit_limit: &mut bool) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut end = 0usize;
    for ch in s.chars() {
        let ch_len = ch.len_utf8();
        if end.saturating_add(ch_len) > *rem_bytes {
            *hit_limit = true;
            break;
        }
        end += ch_len;
    }
    *rem_bytes = rem_bytes.saturating_sub(end);
    s[..end].to_string()
}

fn truncate_str_in_stream(
    s: &str,
    budget: &mut PreviewTruncateBudget,
    counter: &mut crate::model::work::ScriptWordCounter,
    footnote_depth: usize,
    max_words: usize,
) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let ch_len = ch.len_utf8();
        if end.saturating_add(ch_len) > budget.rem_bytes {
            budget.hit_limit = true;
            break;
        }
        let mut next = *counter;
        next.push(&s[idx..idx + ch_len]);
        if would_exceed_word_cap(next, footnote_depth, max_words) {
            budget.hit_limit = true;
            break;
        }
        *counter = next;
        end += ch_len;
    }
    budget.rem_bytes = budget.rem_bytes.saturating_sub(end);
    s[..end].to_string()
}

fn truncate_inlines_in_stream(
    inlines: &[crate::model::Inline],
    budget: &mut PreviewTruncateBudget,
    counter: &mut crate::model::work::ScriptWordCounter,
    footnote_depth: usize,
    max_words: usize,
) -> Vec<crate::model::Inline> {
    use crate::model::Inline;
    let mut out = Vec::new();
    for inline in inlines {
        if budget.hit_limit {
            break;
        }
        match inline {
            Inline::Text(s) => {
                let kept = truncate_str_in_stream(s, budget, counter, footnote_depth, max_words);
                if !kept.is_empty() || (!budget.hit_limit && s.is_empty()) {
                    out.push(Inline::Text(kept));
                }
            }
            Inline::Superscript(s) => {
                let kept = truncate_str_in_stream(s, budget, counter, footnote_depth, max_words);
                if !kept.is_empty() || (!budget.hit_limit && s.is_empty()) {
                    out.push(Inline::Superscript(kept));
                }
            }
            Inline::Subscript(s) => {
                let kept = truncate_str_in_stream(s, budget, counter, footnote_depth, max_words);
                if !kept.is_empty() || (!budget.hit_limit && s.is_empty()) {
                    out.push(Inline::Subscript(kept));
                }
            }
            Inline::Emphasis(children) => {
                let kept = truncate_inlines_in_stream(
                    children,
                    budget,
                    counter,
                    footnote_depth,
                    max_words,
                );
                if !kept.is_empty() {
                    out.push(Inline::Emphasis(kept));
                }
            }
            Inline::Strong(children) => {
                let kept = truncate_inlines_in_stream(
                    children,
                    budget,
                    counter,
                    footnote_depth,
                    max_words,
                );
                if !kept.is_empty() {
                    out.push(Inline::Strong(kept));
                }
            }
            Inline::Footnote(children) => {
                if budget.rem_bytes < 2 {
                    budget.hit_limit = true;
                    break;
                }
                let saved_counter = *counter;
                let mut open_counter = *counter;
                open_counter.push(" [");
                if would_exceed_word_cap(open_counter, footnote_depth + 1, max_words) {
                    budget.hit_limit = true;
                    break;
                }
                budget.rem_bytes -= 2;
                *counter = open_counter;
                let kept = truncate_inlines_in_stream(
                    children,
                    budget,
                    counter,
                    footnote_depth + 1,
                    max_words,
                );
                if !kept.is_empty() || !budget.hit_limit {
                    counter.push("]");
                    out.push(Inline::Footnote(kept));
                } else {
                    *counter = saved_counter;
                    budget.rem_bytes += 2;
                    break;
                }
            }
            Inline::Ruby { base, annotation } => {
                let needed_bytes = base.len().saturating_add(annotation.len()).max(1);
                if needed_bytes > budget.rem_bytes {
                    budget.hit_limit = true;
                    break;
                }
                let mut next = *counter;
                next.push(base);
                if would_exceed_word_cap(next, footnote_depth, max_words) {
                    budget.hit_limit = true;
                    break;
                }
                budget.rem_bytes -= needed_bytes;
                *counter = next;
                out.push(Inline::Ruby {
                    base: base.clone(),
                    annotation: annotation.clone(),
                });
            }
            Inline::LineBreak => {
                if budget.rem_bytes == 0 {
                    budget.hit_limit = true;
                    break;
                }
                let mut next = *counter;
                next.push(" ");
                if would_exceed_word_cap(next, footnote_depth, max_words) {
                    budget.hit_limit = true;
                    break;
                }
                budget.rem_bytes -= 1;
                *counter = next;
                out.push(Inline::LineBreak);
            }
        }
    }
    out
}

fn truncate_inlines_for_preview(
    inlines: &[crate::model::Inline],
    budget: &mut PreviewTruncateBudget,
) -> Vec<crate::model::Inline> {
    let max_words = budget.rem_words;
    let mut counter = crate::model::work::ScriptWordCounter::default();
    let kept = truncate_inlines_in_stream(inlines, budget, &mut counter, 0, max_words);
    let used_words = counter.finish();
    debug_assert!(used_words <= max_words);
    budget.rem_words = budget.rem_words.saturating_sub(used_words);
    kept
}

/// Recursively truncates an oversized block to a strict prefix for interactive preview while
/// preserving structured semantics (quotes, lists, tables, hidden/visible images, inline styles)
/// and enforcing Quire's canonical byte, nested-block, script-word, and rectangular table-cell
/// ceilings. Never synthesizes `[Image: ...]` text and never splices later siblings after hitting
/// a limit.
fn truncate_block_for_preview(
    block: &crate::model::Block,
    budget: &mut PreviewTruncateBudget,
) -> Option<crate::model::Block> {
    use crate::model::Block;
    if budget.hit_limit || budget.rem_blocks == 0 {
        budget.hit_limit = true;
        return None;
    }
    match block {
        Block::Paragraph { content, align } => {
            let kept = truncate_inlines_for_preview(content, budget);
            if !kept.is_empty() || !budget.hit_limit {
                budget.rem_blocks -= 1;
                Some(Block::Paragraph {
                    content: kept,
                    align: *align,
                })
            } else {
                None
            }
        }
        Block::Heading {
            level,
            content,
            align,
        } => {
            let kept = truncate_inlines_for_preview(content, budget);
            if !kept.is_empty() || !budget.hit_limit {
                budget.rem_blocks -= 1;
                Some(Block::Heading {
                    level: *level,
                    content: kept,
                    align: *align,
                })
            } else {
                None
            }
        }
        Block::Preformatted { content, language } => {
            let kept = truncate_inlines_for_preview(content, budget);
            if !kept.is_empty() || !budget.hit_limit {
                budget.rem_blocks -= 1;
                Some(Block::Preformatted {
                    content: kept,
                    language: language.clone(),
                })
            } else {
                None
            }
        }
        Block::SceneBreak => {
            budget.rem_blocks -= 1;
            Some(Block::SceneBreak)
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            budget.rem_blocks -= 1;
            let kept_caption = caption.as_deref().map(|cap| {
                let max_words = budget.rem_words;
                let mut counter = crate::model::work::ScriptWordCounter::default();
                let s = truncate_str_in_stream(cap, budget, &mut counter, 0, max_words);
                budget.rem_words = budget.rem_words.saturating_sub(counter.finish());
                s
            });
            let kept_alt =
                truncate_str_bytes_only(alt, &mut budget.rem_bytes, &mut budget.hit_limit);
            Some(Block::Image {
                asset_id: asset_id.clone(),
                alt: kept_alt,
                caption: kept_caption.filter(|c| !c.is_empty()),
            })
        }
        Block::BlockQuote(children) => {
            budget.rem_blocks -= 1;
            let mut kept = Vec::new();
            for child in children {
                if budget.hit_limit || budget.rem_blocks == 0 {
                    budget.hit_limit = true;
                    break;
                }
                if let Some(sub) = truncate_block_for_preview(child, budget) {
                    kept.push(sub);
                } else {
                    debug_assert!(budget.hit_limit);
                    break;
                }
                if budget.hit_limit {
                    break;
                }
            }
            if !kept.is_empty() || !budget.hit_limit {
                Some(Block::BlockQuote(kept))
            } else {
                budget.rem_blocks += 1;
                None
            }
        }
        Block::List {
            ordered,
            items,
            start,
            list_style,
        } => {
            budget.rem_blocks -= 1;
            let mut kept = Vec::new();
            for item in items {
                if budget.hit_limit || budget.rem_blocks == 0 {
                    budget.hit_limit = true;
                    break;
                }
                let sub = truncate_inlines_for_preview(item, budget);
                if !sub.is_empty() || !budget.hit_limit {
                    budget.rem_blocks -= 1;
                    kept.push(sub);
                }
                if budget.hit_limit {
                    break;
                }
            }
            if !kept.is_empty() || !budget.hit_limit {
                Some(Block::List {
                    ordered: *ordered,
                    items: kept,
                    start: *start,
                    list_style: *list_style,
                })
            } else {
                budget.rem_blocks += 1;
                None
            }
        }
        Block::Table { headers, rows } => {
            if headers.is_empty() && rows.is_empty() {
                budget.rem_blocks -= 1;
                return Some(Block::Table {
                    headers: Vec::new(),
                    rows: Vec::new(),
                });
            }
            if !headers.is_empty() && headers.len() > budget.rem_cells {
                budget.hit_limit = true;
                return None;
            }
            let mut kept_headers = Vec::new();
            for cell in headers {
                if budget.hit_limit {
                    break;
                }
                let kept_cell = truncate_inlines_for_preview(cell, budget);
                if !kept_cell.is_empty() || !budget.hit_limit {
                    kept_headers.push(kept_cell);
                }
            }
            let has_header = !kept_headers.is_empty();
            let mut max_cols = kept_headers.len();
            let mut kept_rows = Vec::new();
            for row in rows {
                if budget.hit_limit {
                    break;
                }
                let next_rows = kept_rows.len().saturating_add(1);
                let next_row_count = next_rows.saturating_add(usize::from(has_header));
                let next_max_cols = max_cols.max(row.len()).max(1);
                if next_row_count.saturating_mul(next_max_cols) > budget.rem_cells {
                    budget.hit_limit = true;
                    break;
                }
                let mut kept_row = Vec::with_capacity(row.len());
                for cell in row {
                    if budget.hit_limit {
                        break;
                    }
                    let kept_cell = truncate_inlines_for_preview(cell, budget);
                    if !kept_cell.is_empty() || !budget.hit_limit {
                        kept_row.push(kept_cell);
                    }
                }
                if !kept_row.is_empty() || !budget.hit_limit {
                    max_cols = max_cols.max(kept_row.len());
                    kept_rows.push(kept_row);
                }
            }
            if kept_headers.is_empty() && kept_rows.is_empty() {
                None
            } else {
                let (used_rows, used_cols) =
                    crate::structure::table_rendered_dims(&kept_headers, &kept_rows);
                let used_cells = used_rows.saturating_mul(used_cols);
                debug_assert!(used_cells <= budget.rem_cells);
                budget.rem_cells = budget.rem_cells.saturating_sub(used_cells);
                budget.rem_blocks -= 1;
                Some(Block::Table {
                    headers: kept_headers,
                    rows: kept_rows,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn typst_warnings_classify_dropped_content_and_unknown_font_families() {
        use crate::diagnostics::{WarningCode, WarningDetail};
        let dropped = super::typst_warning(
            "block may not occur inside of a paragraph and was ignored",
            "Liberation Serif",
        );
        assert_eq!(dropped.code, WarningCode::DroppedContent);
        assert!(matches!(
            dropped.detail,
            Some(WarningDetail::DroppedContent { .. })
        ));
        let unknown_font =
            super::typst_warning("unknown font family: Garamond Pro", "Liberation Serif");
        assert_eq!(unknown_font.code, WarningCode::General);
        assert_eq!(
            unknown_font.detail,
            Some(WarningDetail::FontFallback {
                requested_font: "Garamond Pro".into(),
                loaded_fonts: "Liberation Serif".into(),
            })
        );
        let other = super::typst_warning("layout did not converge within 5 attempts", "");
        assert_eq!(other.code, WarningCode::General);
        assert!(other.detail.is_none());
    }

    use super::script_fonts::{build_font_list_expr, collect_cjk_ext_b_chars};
    use super::*;
    use crate::model::{Block, Inline};

    #[test]
    fn font_fallback_skips_competing_same_script_families_when_primary_covers_script() {
        let mut reg = FontRegistry::new();
        let loaded_serif =
            std::fs::read("/usr/share/fonts/truetype/noto/NotoSerifThai-Regular.ttf")
                .map(|b| reg.add_font_bytes(b))
                .unwrap_or(0);
        let loaded_sans = std::fs::read("/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf")
            .or_else(|_| std::fs::read("/usr/share/fonts/truetype/noto/NotoLoopedThai-Regular.ttf"))
            .map(|b| reg.add_font_bytes(b))
            .unwrap_or(0);
        let loaded_latin =
            std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf")
                .map(|b| reg.add_font_bytes(b))
                .unwrap_or(0);
        if loaded_serif == 0 || loaded_sans == 0 || loaded_latin == 0 {
            return;
        }

        // Primary covers Thai -> competing Sans/Looped Thai fallback must NOT be appended.
        let expr_primary_thai =
            build_font_list_expr("Noto Serif Thai", Some("th"), Some(&reg), &[]);
        assert!(expr_primary_thai.contains("Noto Serif Thai"));
        assert!(
            !expr_primary_thai.contains("Noto Sans Thai")
                && !expr_primary_thai.contains("Noto Looped Thai"),
            "competing same-script fallback should not be appended when primary covers script: {expr_primary_thai}"
        );

        // Primary is Latin (lacks Thai) -> appends ONLY the first preferred Thai fallback, not multiple.
        let expr_latin = build_font_list_expr("Liberation Serif", Some("th"), Some(&reg), &[]);
        assert!(expr_latin.contains("Noto Serif Thai"));
        assert!(
            !expr_latin.contains("Noto Sans Thai") && !expr_latin.contains("Noto Looped Thai"),
            "fallback list should stop after first loaded same-script family: {expr_latin}"
        );
    }

    /// Rewrites a TrueType font's `cmap` table with a valid Format 12 subtable covering ASCII
    /// plus CJK Unified Ideographs Extension B (`U+20000..=U+2A6DF`) so `typst::text::Font`
    /// recognizes real Plane-2 coverage in tests without requiring external system Ext-B fonts.
    fn patch_ttf_with_ext_b_cmap(src: &[u8]) -> Option<Vec<u8>> {
        if src.len() < 12 {
            return None;
        }
        let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
        if src.len() < 12 + num_tables * 16 {
            return None;
        }
        let mut cmap_rec_offset = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if &src[rec..rec + 4] == b"cmap" {
                cmap_rec_offset = Some(rec);
                break;
            }
        }
        let rec = cmap_rec_offset?;

        // Build minimal cmap table: 1 encoding record (Platform 3, Encoding 10 = Windows UCS-4)
        // pointing to a Format 12 subtable with 2 groups: ASCII 0x20..=0x7E and Ext-B 0x20000..=0x2A6DF.
        let mut cmap = Vec::new();
        cmap.extend_from_slice(&0u16.to_be_bytes()); // version
        cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
        cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
        cmap.extend_from_slice(&10u16.to_be_bytes()); // encodingID = Unicode full repertoire
        cmap.extend_from_slice(&12u32.to_be_bytes()); // subtable offset = 12

        // Format 12 header (16 bytes) + 2 SequentialMapGroups (24 bytes) = 40 bytes
        cmap.extend_from_slice(&12u16.to_be_bytes()); // format = 12
        cmap.extend_from_slice(&0u16.to_be_bytes()); // reserved
        cmap.extend_from_slice(&40u32.to_be_bytes()); // length
        cmap.extend_from_slice(&0u32.to_be_bytes()); // language
        cmap.extend_from_slice(&2u32.to_be_bytes()); // numGroups
        // Group 1: ASCII
        cmap.extend_from_slice(&0x0020u32.to_be_bytes());
        cmap.extend_from_slice(&0x007Eu32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());
        // Group 2: CJK Extension B (U+20000..=U+2A6DF)
        cmap.extend_from_slice(&0x20000u32.to_be_bytes());
        cmap.extend_from_slice(&0x2A6DFu32.to_be_bytes());
        cmap.extend_from_slice(&1u32.to_be_bytes());

        let mut out = src.to_vec();
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let new_offset = out.len() as u32;
        let new_len = cmap.len() as u32;
        out.extend_from_slice(&cmap);
        out[rec + 8..rec + 12].copy_from_slice(&new_offset.to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&new_len.to_be_bytes());
        Some(out)
    }

    #[test]
    fn cjk_ext_b_fallback_appends_plane2_font_when_primary_lacks_ext_b() {
        let mut reg = FontRegistry::new();
        let Ok(latin_bytes) =
            std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf")
        else {
            return;
        };
        let Ok(dejavu_bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf")
        else {
            return;
        };
        assert!(reg.add_font_bytes(latin_bytes) > 0);
        let ext_b_bytes = patch_ttf_with_ext_b_cmap(&dejavu_bytes).expect("patched cmap");
        assert!(reg.add_font_bytes(ext_b_bytes) > 0);

        let has_noto_cjk = std::fs::read("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc")
            .map(|b| reg.add_font_bytes(b) > 0)
            .unwrap_or(false);

        assert!(!reg.family_covers_cjk_ext_b("Liberation Serif"));
        assert!(reg.family_covers_cjk_ext_b("DejaVu Serif"));

        // Non-CJK book with actual Plane-2 Ext-B glyph ('𠀀') dynamically pulls in the Ext-B family.
        let node = LiteraryNode {
            id: NodeId(1),
            kind: crate::model::NodeKind::Chapter,
            title: "Philology".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Rare glyph: \u{20000} and \u{20B9F}.".into(),
            )])],
            children: vec![],
        };
        let found_ext_b = collect_cjk_ext_b_chars(&[&node]);
        assert_eq!(found_ext_b, vec!['\u{20000}', '\u{20B9F}']);

        let en_with_ext_b =
            build_font_list_expr("Liberation Serif", Some("en"), Some(&reg), &found_ext_b);
        assert!(
            en_with_ext_b.contains("DejaVu Serif"),
            "expected Ext-B covering family in fallback tuple: {en_with_ext_b}"
        );

        if has_noto_cjk {
            // Noto Serif CJK covers U+20B9F but NOT full Ext-B (U+20000..U+2A000).
            assert!(
                !reg.family_covers_cjk_ext_b("Noto Serif CJK SC"),
                "BMP Noto Serif CJK must not be mistaken for full Ext-B coverage"
            );
            // zh-HK prefers Noto Serif CJK HK and still appends the Ext-B fallback family.
            let hk_expr = build_font_list_expr("Liberation Serif", Some("zh-HK"), Some(&reg), &[]);
            assert!(
                hk_expr.contains("Noto Serif CJK HK") && hk_expr.contains("DejaVu Serif"),
                "zh-HK stack should prioritize Noto Serif CJK HK + Ext-B fallback: {hk_expr}"
            );
        }
    }

    #[test]
    fn prepare_virtual_assets_respects_filter_and_work_asset_precedence() {
        let mut work_assets = AssetStore::default();
        let mut extra_assets = AssetStore::default();
        let work_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#;
        let extra_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="99" height="99"></svg>"#;

        let shared_id = work_assets.insert("shared-fig", "image/svg+xml", work_svg.to_vec());
        extra_assets.insert("shared-fig", "image/svg+xml", extra_svg.to_vec());
        let unused_corrupt_id =
            work_assets.insert("other-vol-bad", "image/png", b"not-a-valid-png".to_vec());
        let extra_only_id = extra_assets.insert("ornament-1", "image/svg+xml", extra_svg.to_vec());

        let mut filter = HashSet::new();
        filter.insert(shared_id.clone());
        filter.insert(extra_only_id.clone());

        let (vfiles, prepared, bad) = prepare_virtual_assets(
            &work_assets,
            &extra_assets,
            &BTreeMap::new(),
            &crate::model::LayoutSpec::default(),
            Some(&filter),
        );

        assert!(
            !bad.contains_key(&unused_corrupt_id),
            "filtered-out assets in other volumes must not be decoded or flagged as bad"
        );
        assert!(prepared.contains_key(&shared_id));
        assert!(prepared.contains_key(&extra_only_id));
        let shared_bytes = &vfiles[&prepared[&shared_id].vpath];
        assert_eq!(
            shared_bytes.as_slice(),
            work_svg,
            "work_assets must take precedence over extra_assets, matching QuireSession::get_asset"
        );
    }

    #[test]
    fn hidden_inline_image_still_prints_as_title_page_artwork() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#;
        let mut work = Work::default();
        let plate = work.assets.insert("plate", "image/svg+xml", svg.to_vec());
        let other = work.assets.insert("other", "image/svg+xml", svg.to_vec());
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            kind: crate::model::NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::Image {
                asset_id: plate.clone(),
                alt: String::new(),
                caption: None,
            }],
            children: Vec::new(),
        }];
        let hidden = crate::model::ImageSpec {
            placement: crate::model::ImagePlacement::Hidden,
            ..Default::default()
        };
        let mut overrides = BTreeMap::from([
            (plate.clone(), hidden.clone()),
            (other.clone(), hidden.clone()),
        ]);
        let mut book = crate::model::Project::from_work(work.clone()).volumes[0].clone();
        let ornament = work.assets.insert("orn", "image/svg+xml", svg.to_vec());
        let woodcut = work.assets.insert("wc-o", "image/svg+xml", svg.to_vec());
        let override_dc = work.assets.insert("ch-dc", "image/svg+xml", svg.to_vec());
        overrides.insert(ornament.clone(), hidden.clone());
        overrides.insert(woodcut.clone(), hidden.clone());
        overrides.insert(override_dc.clone(), hidden);
        book.layout.title_page_asset = Some(plate.clone());
        book.layout.scene_break_asset = Some(ornament.clone());
        book.layout.drop_cap = crate::model::DropCapStyle::WoodcutImages {
            assets_by_letter: BTreeMap::from([('O', woodcut.clone())]),
            lines: 3,
            gap_mm: 2.0,
        };
        book.layout.chapter_overrides.insert(
            NodeId(1),
            crate::model::ChapterOverride {
                drop_cap_asset: Some(override_dc.clone()),
                ..Default::default()
            },
        );

        let nodes: Vec<&LiteraryNode> = work.tree.iter().collect();
        let needed = collect_book_needed_assets(&book, &nodes);
        let (_, prepared, _) = prepare_virtual_assets(
            &work.assets,
            &AssetStore::default(),
            &overrides,
            &book.layout,
            Some(&needed),
        );
        assert!(prepared.contains_key(&plate));
        assert!(prepared.contains_key(&ornament));
        assert!(prepared.contains_key(&woodcut));
        assert!(prepared.contains_key(&override_dc));
        assert!(!prepared.contains_key(&other));

        let src = generate_typst_source(&work, &book, &nodes, &prepared, &overrides);
        assert!(
            src.contains("#quire-full-page-art(") && src.contains(prepared[&plate].vpath.as_str()),
            "title page must print the artwork:\n{src}"
        );
        assert_eq!(
            src.matches(prepared[&plate].vpath.as_str()).count(),
            1,
            "the hidden inline copy must stay hidden:\n{src}"
        );
    }

    #[test]
    fn preview_chapter_truncates_giant_single_block_within_char_budget() {
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_test_font("LiberationSerif-Regular.ttf"));
        // 1,000 words of 10,000 ASCII chars each (10 MB in 1 block) must truncate cleanly
        // rather than handing 10 MB to Typst.
        let giant_word = "a".repeat(10_000);
        let giant_para = vec![giant_word; 1_000].join(" ");
        let work = Work {
            metadata: crate::model::WorkMetadata {
                title: "Giant Block".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: crate::model::NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(giant_para)])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let project = crate::model::Project::from_work(work.clone());
        let library = new_library();
        let preview = preview_chapter_window(
            &work,
            &project.volumes[0],
            &work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            1,
            0,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("giant single-block preview must succeed within budget");
        assert_eq!(preview.rendered_pages, 1);
        assert!(preview.total_pages_estimated);
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("exceeded preview budget") && w.contains("opening")),
            "expected opening-blocks truncation warning at page_offset=0, got: {:?}",
            preview.warnings
        );

        // Shifted preview window (page_offset > 0) reports the block window start rather than
        // claiming it shows the chapter's opening blocks.
        let many_blocks: Vec<Block> = (0..620)
            .map(|i| {
                Block::paragraph(vec![Inline::Text(format!(
                    "Paragraph {i}: The quick brown fox jumps over the lazy dog repeatedly to fill pages cleanly in this long chapter."
                ))])
            })
            .collect();
        let long_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: crate::model::NodeKind::Chapter,
                title: "Long Ch".into(),
                blocks: many_blocks,
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let long_project = crate::model::Project::from_work(long_work.clone());
        let shifted = preview_chapter_window(
            &long_work,
            &long_project.volumes[0],
            &long_work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            2,
            12,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("shifted preview window succeeds");
        assert!(
            shifted.warnings.iter().any(|w| {
                w.contains("exceeded preview budget")
                    && w.contains("starting at block")
                    && !w.contains("opening")
            }),
            "shifted preview window must not claim opening blocks: {:?}",
            shifted.warnings
        );
    }

    fn load_bundled_test_font(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts")
            .join(name);
        std::fs::read(&p).unwrap_or_else(|e| panic!("read bundled font {}: {e}", p.display()))
    }

    /// Injects a valid OpenType `fvar` table (1 `wght` axis) into a static TrueType font
    /// while keeping the table directory sorted so `typst::text::Font::iter` still parses it.
    fn synthesize_variable_ttf(src: &[u8]) -> Vec<u8> {
        assert!(src.len() >= 12);
        let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
        let old_dir_end = 12 + num_tables * 16;
        assert!(src.len() >= old_dir_end);

        let mut records: Vec<([u8; 4], u32, u32, u32)> = Vec::with_capacity(num_tables + 1);
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag: [u8; 4] = src[rec..rec + 4].try_into().unwrap();
            let checksum = u32::from_be_bytes(src[rec + 4..rec + 8].try_into().unwrap());
            let offset = u32::from_be_bytes(src[rec + 8..rec + 12].try_into().unwrap());
            let length = u32::from_be_bytes(src[rec + 12..rec + 16].try_into().unwrap());
            records.push((tag, checksum, offset + 16, length));
        }

        // Minimal OpenType fvar table: 16-byte header + one 20-byte `wght` axis = 36 bytes.
        let mut fvar = Vec::with_capacity(36);
        fvar.extend_from_slice(&1u16.to_be_bytes()); // majorVersion
        fvar.extend_from_slice(&0u16.to_be_bytes()); // minorVersion
        fvar.extend_from_slice(&16u16.to_be_bytes()); // axesArrayOffset
        fvar.extend_from_slice(&2u16.to_be_bytes()); // reserved
        fvar.extend_from_slice(&1u16.to_be_bytes()); // axisCount
        fvar.extend_from_slice(&20u16.to_be_bytes()); // axisSize
        fvar.extend_from_slice(&0u16.to_be_bytes()); // instanceCount
        fvar.extend_from_slice(&4u16.to_be_bytes()); // instanceSize
        fvar.extend_from_slice(b"wght");
        fvar.extend_from_slice(&(400u32 << 16).to_be_bytes()); // minValue
        fvar.extend_from_slice(&(400u32 << 16).to_be_bytes()); // defaultValue
        fvar.extend_from_slice(&(700u32 << 16).to_be_bytes()); // maxValue
        fvar.extend_from_slice(&0u16.to_be_bytes()); // flags
        fvar.extend_from_slice(&256u16.to_be_bytes()); // axisNameID

        let new_num = (num_tables + 1) as u16;
        let mut out = Vec::with_capacity(src.len() + 16 + fvar.len() + 4);
        out.extend_from_slice(&src[..4]);
        out.extend_from_slice(&new_num.to_be_bytes());
        let entry_selector = (new_num as u32).ilog2() as u16;
        let search_range = (1u16 << entry_selector) * 16;
        let range_shift = new_num * 16 - search_range;
        out.extend_from_slice(&search_range.to_be_bytes());
        out.extend_from_slice(&entry_selector.to_be_bytes());
        out.extend_from_slice(&range_shift.to_be_bytes());

        let mut body_tail = src[old_dir_end..].to_vec();
        while !body_tail.len().is_multiple_of(4) {
            body_tail.push(0);
        }
        let fvar_offset = (12 + (new_num as usize) * 16 + body_tail.len()) as u32;
        records.push((*b"fvar", 0, fvar_offset, fvar.len() as u32));
        records.sort_by_key(|r| r.0);

        for (tag, checksum, offset, length) in records {
            out.extend_from_slice(&tag);
            out.extend_from_slice(&checksum.to_be_bytes());
            out.extend_from_slice(&offset.to_be_bytes());
            out.extend_from_slice(&length.to_be_bytes());
        }
        out.extend_from_slice(&body_tail);
        out.extend_from_slice(&fvar);
        out
    }

    fn build_zip(entries: &[(&str, &[u8], zip::CompressionMethod)]) -> Vec<u8> {
        use std::io::Write;
        let mut cur = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut cur);
            for (name, bytes, method) in entries {
                let opts = zip::write::SimpleFileOptions::default().compression_method(*method);
                w.start_file(*name, opts).unwrap();
                w.write_all(bytes).unwrap();
            }
            w.finish().unwrap();
        }
        cur.into_inner()
    }

    #[test]
    fn sfnt_fvar_detection_handles_static_variable_ttc_and_corrupt_buffers() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let variable = synthesize_variable_ttf(&regular);

        assert!(!has_sfnt_fvar_table(&regular));
        assert!(has_sfnt_fvar_table(&variable));
        assert!(!has_sfnt_fvar_table(&[]));
        assert!(!has_sfnt_fvar_table(b"not a font"));
        assert!(!has_sfnt_fvar_table(
            b"ttcf\x00\x01\x00\x00\x00\x00\x00\x99"
        ));

        // Build minimal TTC wrapper around [regular, variable].
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&1u16.to_be_bytes());
        ttc.extend_from_slice(&0u16.to_be_bytes());
        ttc.extend_from_slice(&2u32.to_be_bytes());
        let off0 = 20u32;
        let off1 = off0 + regular.len() as u32;
        ttc.extend_from_slice(&off0.to_be_bytes());
        ttc.extend_from_slice(&off1.to_be_bytes());
        ttc.extend_from_slice(&regular);
        ttc.extend_from_slice(&variable);
        assert!(has_sfnt_fvar_table(&ttc));

        // TTC containing only static faces reports false.
        let mut static_ttc = Vec::new();
        static_ttc.extend_from_slice(b"ttcf");
        static_ttc.extend_from_slice(&1u16.to_be_bytes());
        static_ttc.extend_from_slice(&0u16.to_be_bytes());
        static_ttc.extend_from_slice(&1u32.to_be_bytes());
        static_ttc.extend_from_slice(&16u32.to_be_bytes());
        static_ttc.extend_from_slice(&regular);
        assert!(!has_sfnt_fvar_table(&static_ttc));
    }

    #[test]
    fn extract_fonts_from_zip_prefers_static_over_variable_and_ignores_junk() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let bold = load_bundled_test_font("LiberationSerif-Bold.ttf");
        let variable = synthesize_variable_ttf(&regular);

        let zip_bytes = build_zip(&[
            (
                "OFL.txt",
                b"SIL Open Font License",
                zip::CompressionMethod::Stored,
            ),
            (
                "__MACOSX/static/._BookSerif-Regular.ttf",
                &regular,
                zip::CompressionMethod::Stored,
            ),
            (
                "static/.hidden.ttf",
                &regular,
                zip::CompressionMethod::Stored,
            ),
            (
                "BookSerif-VariableFont_wght.ttf",
                &variable,
                zip::CompressionMethod::Stored,
            ),
            (
                "BookSerif-AxisOnly.ttf",
                &variable,
                zip::CompressionMethod::Stored,
            ),
            (
                "static/BookSerif-Bold.ttf",
                &bold,
                zip::CompressionMethod::Stored,
            ),
            (
                "static/BookSerif-Regular.ttf",
                &regular,
                zip::CompressionMethod::Stored,
            ),
            (
                "corrupt.ttf",
                b"not-actually-a-font",
                zip::CompressionMethod::Stored,
            ),
        ]);

        assert!(is_zip_bytes(&zip_bytes));
        assert!(!is_zip_bytes(&regular));

        let extracted = extract_fonts_from_zip(&zip_bytes).expect("extract google-fonts zip");
        assert_eq!(extracted.skipped_variable_count, 2);
        let names: Vec<&str> = extracted
            .fonts
            .iter()
            .map(|f| f.filename.as_str())
            .collect();
        assert_eq!(names, vec!["BookSerif-Bold.ttf", "BookSerif-Regular.ttf"]);
        assert_eq!(extracted.fonts[0].bytes, bold);
        assert_eq!(extracted.fonts[1].bytes, regular);
    }

    #[test]
    fn extract_fonts_from_zip_keeps_variable_only_archives_and_resolves_collisions() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let bold = load_bundled_test_font("LiberationSerif-Bold.ttf");
        let variable = synthesize_variable_ttf(&regular);

        // Variable-only archive keeps the variable font with skipped_variable_count = 0.
        let var_only_zip = build_zip(&[(
            "OnlyVar-VariableFont_wght.ttf",
            &variable,
            zip::CompressionMethod::Stored,
        )]);
        let extracted = extract_fonts_from_zip(&var_only_zip).expect("variable-only zip");
        assert_eq!(extracted.skipped_variable_count, 0);
        assert_eq!(extracted.fonts.len(), 1);
        assert_eq!(extracted.fonts[0].filename, "OnlyVar-VariableFont_wght.ttf");

        // Collision preferring `static/` over root copy, plus disambiguating two non-static folders.
        let collision_zip = build_zip(&[
            ("SameName.ttf", &bold, zip::CompressionMethod::Stored),
            (
                "static/SameName.ttf",
                &regular,
                zip::CompressionMethod::Stored,
            ),
            ("dir_a/Pair.ttf", &regular, zip::CompressionMethod::Stored),
            ("dir_b/Pair.ttf", &bold, zip::CompressionMethod::Stored),
        ]);
        let col = extract_fonts_from_zip(&collision_zip).expect("collision zip");
        let names: Vec<&str> = col.fonts.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(names, vec!["Pair-2.ttf", "Pair.ttf", "SameName.ttf"]);
        let same = col
            .fonts
            .iter()
            .find(|f| f.filename == "SameName.ttf")
            .unwrap();
        assert_eq!(
            same.bytes, regular,
            "static/ entry must win basename collision against root entry"
        );
    }

    #[test]
    fn extract_fonts_from_zip_rejects_empty_non_font_traversal_and_zip_bombs() {
        // Empty / non-font zip rejected.
        let empty_zip = build_zip(&[("README.txt", b"hello", zip::CompressionMethod::Stored)]);
        assert!(extract_fonts_from_zip(&empty_zip).is_err());

        // Non-zip bytes rejected.
        assert!(extract_fonts_from_zip(b"plain bytes").is_err());

        // Path traversal rejected (both `..` and absolute paths).
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        for bad_path in [
            "../../etc/evil.ttf",
            "static/../../evil.ttf",
            "/etc/evil.ttf",
            r"C:\Windows\Fonts\evil.ttf",
        ] {
            let bad_zip = build_zip(&[(bad_path, &regular, zip::CompressionMethod::Stored)]);
            let err = extract_fonts_from_zip(&bad_zip)
                .expect_err(&format!("expected path traversal error for {bad_path}"));
            assert!(err.contains("unsafe path"), "unexpected error: {err}");
        }

        // Single-entry zip bomb (> 32 MiB decompressed from tiny deflated zeros) rejected.
        let bomb_payload = vec![0u8; 33 * 1024 * 1024];
        let bomb_zip = build_zip(&[("bomb.ttf", &bomb_payload, zip::CompressionMethod::Deflated)]);
        let bomb_err = extract_fonts_from_zip(&bomb_zip).expect_err("zip bomb must be rejected");
        assert!(
            bomb_err.contains("exceeds maximum size"),
            "unexpected zip-bomb error: {bomb_err}"
        );

        // Over 64 font files rejected.
        let owned_names: Vec<String> = (0..65).map(|i| format!("f{i}.ttf")).collect();
        let many_entries: Vec<(&str, &[u8], zip::CompressionMethod)> = owned_names
            .iter()
            .map(|n| {
                (
                    n.as_str(),
                    regular.as_slice(),
                    zip::CompressionMethod::Stored,
                )
            })
            .collect();
        let too_many_fonts = build_zip(&many_entries);
        let many_err =
            extract_fonts_from_zip(&too_many_fonts).expect_err("65 font files must be rejected");
        assert!(
            many_err.contains("exceeding the maximum of 64"),
            "unexpected too-many-fonts error: {many_err}"
        );

        // Over 512 total entries rejected.
        let txt_names: Vec<String> = (0..513).map(|i| format!("doc{i}.txt")).collect();
        let many_txt: Vec<(&str, &[u8], zip::CompressionMethod)> = txt_names
            .iter()
            .map(|n| (n.as_str(), b"x".as_slice(), zip::CompressionMethod::Stored))
            .collect();
        let too_many_entries = build_zip(&many_txt);
        let entry_err =
            extract_fonts_from_zip(&too_many_entries).expect_err("513 entries must be rejected");
        assert!(
            entry_err.contains("exceeding the maximum of 512"),
            "unexpected too-many-entries error: {entry_err}"
        );
    }

    #[test]
    fn font_family_names_extracts_display_family_and_ignores_invalid_bytes() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let bold = load_bundled_test_font("LiberationSerif-Bold.ttf");

        assert_eq!(font_family_names(&regular), vec!["Liberation Serif"]);
        assert_eq!(font_family_names(&bold), vec!["Liberation Serif"]);
        assert!(font_family_names(&[]).is_empty());
        assert!(font_family_names(b"not a valid font").is_empty());
    }

    #[test]
    fn shifted_preview_remaps_keep_with_next_indices_into_preview_window() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let mut fonts = FontRegistry::new();
        assert!(fonts.add_font_bytes(regular) > 0);
        let library = new_library();

        // Build a >500-block chapter that exceeds `MAX_PREVIEW_BLOCKS` so `preview_chapter_window`
        // slices a shifted window (`was_truncated == true && slice_start_idx > 0`).
        let filler = "Bookbinding typography aligns baseline grids across recto and verso spreads with calm editorial proportion. ".repeat(3);
        let mut blocks = Vec::new();
        for i in 0..550 {
            if i == 120 {
                blocks.push(Block::Heading {
                    level: 2,
                    content: vec![Inline::Text("Shifted Window Anchor Heading".into())],
                    align: None,
                });
            } else {
                blocks.push(Block::paragraph(vec![Inline::Text(format!(
                    "Block {i:03}: {filler}"
                ))]));
            }
        }
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: crate::model::NodeKind::Chapter,
                title: "Long Chapter".into(),
                blocks,
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let book = crate::model::Project::from_work(work.clone()).volumes[0].clone();
        // Baseline shifted preview with NO keep_with_next pins.
        let baseline = preview_chapter_window(
            &work,
            &book,
            &work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            4,
            25,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("baseline shifted preview");
        assert!(
            baseline.truncated && baseline.page_offset > 0,
            "test setup must exercise a shifted truncated window: offset={}, truncated={}",
            baseline.page_offset,
            baseline.truncated
        );
        let start_block_1based: usize = baseline
            .warnings
            .iter()
            .find_map(|w| {
                let after = w.split("starting at block ").nth(1)?;
                let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().ok()
            })
            .expect("parse shifted window start block");
        let slice_start = start_block_1based - 1;
        assert!(
            slice_start > 2 && slice_start < 500,
            "expected shifted slice_start inside chapter, got {slice_start}"
        );

        // Pinning blocks BEFORE the window (0..25) must leave the shifted preview SVG
        // byte-for-byte identical to the baseline. Without remapping, indices 0..25 would
        // stick blocks inside the shifted window together and alter the rendered pages.
        let mut book_out_of_window = book.clone();
        let before_pins: BTreeSet<usize> = (0..25).chain(std::iter::once(549)).collect();
        book_out_of_window
            .layout
            .keep_with_next_blocks
            .insert(NodeId(1), before_pins);
        let preview_out_of_window = preview_chapter_window(
            &work,
            &book_out_of_window,
            &work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            4,
            25,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("shifted preview with out-of-window pins");
        assert_eq!(
            preview_out_of_window.svgs, baseline.svgs,
            "out-of-window keep_with_next pins must not affect the shifted preview window"
        );

        // Conversely, pinning blocks INSIDE the shifted window (`slice_start..slice_start+25`)
        // MUST alter the live `preview_chapter_window` SVG output (proving the production window
        // remaps those indices down into `0..window_len` instead of missing them as out-of-range).
        let mut book_in_window = book.clone();
        let in_window_pins: BTreeSet<usize> = (slice_start..slice_start + 25).collect();
        book_in_window
            .layout
            .keep_with_next_blocks
            .insert(NodeId(1), in_window_pins);
        let preview_in_window = preview_chapter_window(
            &work,
            &book_in_window,
            &work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            4,
            25,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("shifted preview with in-window pins");
        assert_ne!(
            preview_in_window.svgs, baseline.svgs,
            "in-window keep_with_next pins must remap into the shifted window and change layout"
        );

        // Direct invariant check on `remap_keep_with_next_indices`.
        let target_block = slice_start + 5;
        let remapped =
            remap_keep_with_next_indices(&BTreeSet::from([1, target_block, 549]), slice_start, 25);
        assert_eq!(remapped, BTreeSet::from([5]));
    }

    /// Typst numbers a sliced preview's pages from 1, whatever book page the
    /// window starts at, so each page's text block follows that number. A figure
    /// as wide as the text block then never counts as edge art.
    #[test]
    fn sliced_preview_reads_each_page_text_block_from_its_own_page_number() {
        let regular = load_bundled_test_font("LiberationSerif-Regular.ttf");
        let mut fonts = FontRegistry::new();
        assert!(fonts.add_font_bytes(regular) > 0);
        let library = new_library();

        let figure = br#"<svg xmlns="http://www.w3.org/2000/svg" width="3000" height="600"><rect width="3000" height="600" fill="black"/></svg>"#;
        let mut work = Work::default();
        let asset_id = work
            .assets
            .insert("figure", "image/svg+xml", figure.to_vec());
        let filler =
            "Bookbinding typography aligns baseline grids across recto and verso spreads. "
                .repeat(3);
        // Over `MAX_PREVIEW_BLOCKS` blocks, so a later window is a slice.
        let blocks = (0..550)
            .map(|i| {
                if i % 6 == 0 {
                    Block::Image {
                        asset_id: asset_id.clone(),
                        alt: "Figure".into(),
                        caption: None,
                    }
                } else {
                    Block::paragraph(vec![Inline::Text(format!("Block {i:03}: {filler}"))])
                }
            })
            .collect();
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            kind: crate::model::NodeKind::Chapter,
            title: "Long Chapter".into(),
            blocks,
            children: Vec::new(),
        }];
        let mut book = crate::model::Project::from_work(work.clone()).volumes[0].clone();
        book.layout.margin_inner_mm = 30.0;
        book.layout.margin_outer_mm = 10.0;
        let preview = |page_offset| {
            preview_chapter_window(
                &work,
                &book,
                &work.tree[0],
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                4,
                page_offset,
                PreviewFormat::Svg,
                MemoryProfile::Balanced,
            )
            .expect("sliced preview")
        };
        // Neighbouring offsets start their slices on book pages of both parities.
        for page_offset in [20, 21, 22, 23] {
            let window = preview(page_offset);
            assert!(window.truncated, "offset {page_offset} must slice");
            assert!(
                !window.image_pages.is_empty(),
                "offset {page_offset} shows figures"
            );
            assert_eq!(
                window.edge_art_pages,
                Vec::<usize>::new(),
                "offset {page_offset}"
            );
        }
    }

    #[test]
    fn volume_zero_heading_tracking_scopes_to_volume_and_matches_preview_markup() {
        use crate::model::{LayoutSpec, NodeKind, WorkMetadata};

        let work = Work {
            metadata: WorkMetadata {
                title: "Two Volume Mixed".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(10),
                    kind: NodeKind::Part,
                    title: "Part One".into(),
                    blocks: Vec::new(),
                    children: vec![
                        LiteraryNode {
                            id: NodeId(1),
                            kind: NodeKind::Chapter,
                            title: "الفصل الأول".into(),
                            blocks: vec![Block::paragraph(vec![Inline::Text("A.".into())])],
                            children: Vec::new(),
                        },
                        LiteraryNode {
                            id: NodeId(2),
                            kind: NodeKind::Chapter,
                            title: "Chapter Two".into(),
                            blocks: vec![Block::paragraph(vec![Inline::Text("B.".into())])],
                            children: Vec::new(),
                        },
                    ],
                },
                LiteraryNode {
                    id: NodeId(20),
                    kind: NodeKind::Part,
                    title: "Part Two".into(),
                    blocks: Vec::new(),
                    children: vec![LiteraryNode {
                        id: NodeId(3),
                        kind: NodeKind::Chapter,
                        title: "Chapter Three".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("C.".into())])],
                        children: Vec::new(),
                    }],
                },
            ],
            ..Default::default()
        };
        let vol1 = PhysicalBook {
            id: 1,
            title: "Volume 1".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2)],
            toc: Default::default(),
            layout: LayoutSpec::default(),
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: 0.105,
        };
        let vol2 = PhysicalBook {
            id: 2,
            title: "Volume 2".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(3)],
            toc: Default::default(),
            layout: LayoutSpec::default(),
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: 0.105,
        };

        assert!(
            volume_zero_heading_tracking(&work, &vol1),
            "vol1 contains an Arabic chapter so volume-wide tracking must be zero"
        );
        assert!(
            !volume_zero_heading_tracking(&work, &vol2),
            "vol2 has only Latin headings and must keep positive tracking"
        );

        let latin_ch2 = &work.tree[0].children[1];
        let preview_markup = generate_typst_source_with_options(
            &work,
            &vol1,
            &[latin_ch2],
            &HashMap::new(),
            &BTreeMap::new(),
            false,
            None,
            &BTreeSet::new(),
            volume_zero_heading_tracking(&work, &vol1),
            &work.whole_work_chapter_numbers(),
        )
        .markup;
        let rules_start = preview_markup
            .find("#show heading.where(outlined: true):")
            .unwrap();
        let rules_end = preview_markup
            .find("#show heading.where(level: 2, outlined: false):")
            .unwrap();
        let rules = &preview_markup[rules_start..rules_end];
        assert!(
            rules.contains("tracking: 0pt") && !rules.contains("tracking: 0.0"),
            "single-chapter preview of Latin Ch2 in mixed-script vol1 must emit tracking: 0pt:\n{rules}"
        );
    }

    #[test]
    fn font_zip_extraction_reports_corrupt_entries_alongside_valid_fonts() {
        let Ok(ttf_bytes) =
            std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf")
        else {
            return;
        };
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("valid/LiberationSerif-Regular.ttf", opts)
                .unwrap();
            std::io::Write::write_all(&mut zip, &ttf_bytes).unwrap();
            zip.start_file("broken/corrupt.ttf", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"not a valid font payload").unwrap();
            zip.finish().unwrap();
        }
        let extracted = extract_fonts_from_zip(cursor.get_ref()).expect("extract mixed zip");
        assert_eq!(extracted.fonts.len(), 1);
        assert_eq!(extracted.skipped_corrupt_count, 1);
        assert_eq!(extracted.skipped_corrupt_names, vec!["corrupt.ttf"]);
    }

    #[test]
    fn push_typst_warnings_deduplicates_unknown_font_family_against_preflight() {
        let fonts = FontRegistry::new();
        let mut out = vec![StructuredWarning::from(WarningDetail::FontFallback {
            requested_font: "NoSuchBody".into(),
            loaded_fonts: String::new(),
        })];
        let diag = typst::diag::SourceDiagnostic::warning(
            typst::syntax::Span::detached(),
            "unknown font family: nosuchbody",
        );
        let extra = typst::diag::SourceDiagnostic::warning(
            typst::syntax::Span::detached(),
            "unknown font family: AnotherMissing",
        );
        push_typst_warnings(&mut out, &[diag, extra], &fonts);
        assert_eq!(
            out.len(),
            2,
            "duplicate body fallback must be suppressed while distinct unknown family is classified: {out:?}"
        );
        assert_eq!(
            out[1].detail,
            Some(WarningDetail::FontFallback {
                requested_font: "AnotherMissing".into(),
                loaded_fonts: String::new(),
            })
        );
    }

    #[test]
    fn resolve_volume_font_stack_filters_unloaded_optional_fonts() {
        let mut work = Work::default();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: crate::model::NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Hello.".into())])],
            children: Vec::new(),
        });
        let mut book = crate::model::Project::from_work(work.clone()).volumes[0].clone();
        book.layout.chapter_heading_font = Some("Unloaded Heading".into());
        book.layout.monospace_font = Some("Unloaded Mono".into());
        book.layout.drop_cap = crate::model::DropCapStyle::Typographic {
            font_family: Some("Unloaded Drop".into()),
            lines: 3,
            gap_mm: 2.0,
        };
        let fonts = FontRegistry::new();
        let nodes = work.reading_order_nodes();
        let stack = resolve_volume_font_stack(
            &super::FontScanText::new(
                &work,
                &work.resolved_titles(),
                &BTreeMap::new(),
                true,
                super::SceneArtwork::Prepared(&Default::default()),
                &work.whole_work_chapter_numbers(),
            ),
            &book,
            &nodes,
            Some(&fonts),
            &[],
        );
        assert!(stack.printed_layout.chapter_heading_font.is_none());
        assert!(stack.printed_layout.monospace_font.is_none());
        assert!(matches!(
            stack.printed_layout.drop_cap,
            crate::model::DropCapStyle::Typographic {
                font_family: None,
                ..
            }
        ));
        assert!(
            !stack.all_families.iter().any(|f| f.starts_with("Unloaded")),
            "unloaded optional fonts must be filtered out of all_families: {:?}",
            stack.all_families
        );
    }

    /// The number a chapter heading prints: its label line, or the generated title of an untitled
    /// chapter, which prints no separate label.
    fn printed_chapter_numbers(markup: &str) -> Vec<usize> {
        /// The markup from the start of `text` up to its closing bracket.
        fn until_bracket(text: &str) -> &str {
            text.split_once(']').map_or(text, |(inside, _)| inside)
        }
        fn trailing_number(text: &str) -> usize {
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            digits
                .parse()
                .unwrap_or_else(|_| panic!("heading {text:?} prints no number"))
        }
        markup
            .lines()
            .filter(|line| line.starts_with("#heading(") && line.contains("<quire-chapter-heading"))
            .map(|line| match line.split_once("supplement: [") {
                Some((_, label)) => trailing_number(until_bracket(label)),
                None => trailing_number(until_bracket(line.split_once(")[").expect("title").1)),
            })
            .collect()
    }

    /// The print-correction edge check reads a page's head and foot strips as
    /// blank. Every glyph a running head or folio prints stays out of them.
    #[test]
    fn running_heads_and_folios_print_inside_their_clearance() {
        use crate::model::{NodeKind, PageNumberPosition, Project};
        use typst::layout::{Frame, FrameItem, Transform};
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_test_font("LiberationSerif-Regular.ttf"));
        let paragraph = "Quietly, the tide filled the harbour's deep channels by nightfall.";
        let chapter = |id: u32, title: &str| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(paragraph.repeat(40))]); 4],
            children: Vec::new(),
        };
        let work = Work {
            metadata: crate::model::WorkMetadata {
                title: "Lights of Bygone Days".into(),
                ..Default::default()
            },
            // Each chapter runs to a recto past its opening, so each title
            // prints as a running head. An accented capital rises past the cap height.
            tree: vec![
                chapter(1, "Fjord"),
                chapter(2, "Gypsy Moth"),
                chapter(3, "Écluse"),
            ],
            ..Default::default()
        };
        let library = new_library();
        for (size, folio_size, position) in [
            (8.0, 8.5, PageNumberPosition::BottomCenter),
            (11.0, 12.0, PageNumberPosition::TopOuter),
            (11.0, 8.5, PageNumberPosition::None),
        ] {
            let mut book = Project::from_work(work.clone()).volumes.remove(0);
            book.layout.running_head_size_pt = size;
            book.layout.page_number_size_pt = folio_size;
            book.layout.page_number_position = position;
            let (doc, _, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile");
            let l = &book.layout;
            let (top, bottom) = markup::marginal_clearance_mm(l);
            let (head_edge, foot_edge) = (top * MM_TO_PT, (l.trim_height_mm - bottom) * MM_TO_PT);
            // The highest and lowest ink in each margin, in pt from the trim's top.
            let (mut head, mut foot) = (f64::INFINITY, f64::NEG_INFINITY);
            fn walk(frame: &Frame, ts: Transform, ink: &mut impl FnMut(f64, f64)) {
                for (pos, item) in frame.items() {
                    let local = ts.pre_concat(Transform::translate(pos.x, pos.y));
                    match item {
                        FrameItem::Group(g) => walk(&g.frame, local.pre_concat(g.transform), ink),
                        FrameItem::Text(run) => {
                            let unit = run.size.to_pt() / run.font.units_per_em();
                            for glyph in &run.glyphs {
                                if let Some(b) = run
                                    .font
                                    .ttf()
                                    .glyph_bounding_box(ttf_parser::GlyphId(glyph.id))
                                {
                                    let baseline = local.ty.to_pt();
                                    ink(
                                        baseline - f64::from(b.y_max) * unit,
                                        baseline - f64::from(b.y_min) * unit,
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            let (margin_top, margin_bottom) = (
                l.margin_top_mm * MM_TO_PT,
                (l.trim_height_mm - l.margin_bottom_mm) * MM_TO_PT,
            );
            for page in doc.pages() {
                walk(&page.frame, Transform::identity(), &mut |y0, y1| {
                    if y1 <= margin_top {
                        head = head.min(y0);
                    } else if y0 >= margin_bottom {
                        foot = foot.max(y1);
                    }
                });
            }
            let ctx = format!("{size} pt heads, {folio_size} pt folios, {position:?}");
            assert!(head.is_finite(), "{ctx}");
            assert!(
                head >= head_edge,
                "{ctx}: head ink at {head} pt, edge {head_edge} pt"
            );
            if position == PageNumberPosition::None {
                assert!(
                    !foot.is_finite(),
                    "{ctx}: unexpected footer ink at {foot} pt"
                );
                assert_eq!(bottom, l.margin_bottom_mm, "{ctx}");
            } else {
                assert!(foot.is_finite(), "{ctx}");
                assert!(
                    foot <= foot_edge,
                    "{ctx}: folio ink at {foot} pt, edge {foot_edge} pt"
                );
            }
        }
    }

    #[test]
    fn page_numbering_controls_print_honest_folios_parity_sizes_and_toc() {
        use crate::model::{ChapterStart, NodeKind, PageNumberPosition, PageNumberStart, Project};
        use typst::foundations::{Label, Selector, Value};
        use typst::introspection::MetadataElem;
        use typst::layout::{Frame, FrameItem, Transform};

        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_test_font("LiberationSerif-Regular.ttf"));
        let library = new_library();

        let para = "The sea mist drifted steadily across the harbour wall before sunrise. ";
        let long_blocks =
            |count: usize| vec![Block::paragraph(vec![Inline::Text(para.repeat(24))]); count];
        let work = Work {
            metadata: crate::model::WorkMetadata {
                title: "Tide Tables".into(),
                authors: vec!["Ada Lovelace".into()],
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::FrontMatter,
                    title: "Preface".into(),
                    blocks: long_blocks(7),
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Prologue".into(),
                    blocks: long_blocks(3),
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Chapter,
                    title: "First Crossing".into(),
                    blocks: long_blocks(7),
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(4),
                    kind: NodeKind::Chapter,
                    title: "Second Crossing".into(),
                    blocks: long_blocks(3),
                    children: Vec::new(),
                },
            ],
            ..Default::default()
        };

        let collect_folios = |doc: &PagedDocument| -> Vec<(usize, String)> {
            let label = Label::new(typst::utils::PicoStr::constant("quire-folio")).unwrap();
            let intro = doc.introspector();
            let mut out: Vec<(usize, String)> = intro
                .elements()
                .query(&Selector::Label(label))
                .iter()
                .filter_map(|elem| {
                    let meta = elem.to_packed::<MetadataElem>()?;
                    let Value::Str(num) = &meta.value else {
                        return None;
                    };
                    let pos = intro.position(elem.location()?)?;
                    Some((pos.page.get(), num.as_str().to_owned()))
                })
                .collect();
            out.sort_by_key(|(pg, _)| *pg);
            out
        };

        fn collect_text_runs(frame: &Frame, ts: Transform, out: &mut Vec<(String, f64, f64, f64)>) {
            for (pos, item) in frame.items() {
                let local = ts.pre_concat(Transform::translate(pos.x, pos.y));
                match item {
                    FrameItem::Group(g) => {
                        collect_text_runs(&g.frame, local.pre_concat(g.transform), out);
                    }
                    FrameItem::Text(run) => {
                        out.push((
                            run.text.to_string(),
                            local.tx.to_pt(),
                            local.ty.to_pt(),
                            run.size.to_pt(),
                        ));
                    }
                    _ => {}
                }
            }
        }

        // 1. PageNumberPosition::None omits all folios & TOC page numbers while keeping headers.
        {
            let mut book = Project::from_work(work.clone()).volumes.remove(0);
            book.toc.enabled = true;
            book.layout.running_headers = true;
            book.layout.page_number_position = PageNumberPosition::None;
            let (doc, diag, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile None");
            assert!(
                collect_folios(&doc).is_empty(),
                "None must print zero folios"
            );
            assert!(diag.first_folio.is_none());
            // TOC page (physical page 3) lists titles with zero page digits.
            let mut toc_runs = Vec::new();
            collect_text_runs(&doc.pages()[2].frame, Transform::identity(), &mut toc_runs);
            let toc_text: String = toc_runs.iter().map(|(s, ..)| s.as_str()).collect();
            assert!(toc_text.contains("First Crossing"), "toc: {toc_text}");
            assert!(
                !toc_runs
                    .iter()
                    .any(|(s, ..)| s.trim().chars().all(|c| c.is_ascii_digit())
                        && !s.trim().is_empty()),
                "TOC under PageNumberPosition::None must omit page numbers: {toc_runs:?}"
            );
            // Running head still prints on Preface page 2 (body page after opener).
            let preface_start = diag
                .chapters
                .iter()
                .find(|c| c.node_id == NodeId(1))
                .unwrap()
                .start_page;
            let mut body_runs = Vec::new();
            collect_text_runs(
                &doc.pages()[preface_start].frame,
                Transform::identity(),
                &mut body_runs,
            );
            let margin_top_pt = book.layout.margin_top_mm * MM_TO_PT;
            assert!(
                body_runs
                    .iter()
                    .any(|(s, _, y, _)| *y < margin_top_pt && s.contains("Ada")),
                "running header must still print when page numbers are None: {body_runs:?}"
            );
        }

        // 2. FirstChapter starts printed folio 1 at Prologue (skipping Title, TOC, Preface)
        //    across Recto, NextPage, and SamePage, while physical chapter start_page stays physical.
        for chapter_start in [
            ChapterStart::Recto,
            ChapterStart::NextPage,
            ChapterStart::SamePage,
        ] {
            let mut book = Project::from_work(work.clone()).volumes.remove(0);
            book.toc.enabled = true;
            book.layout.running_headers = true;
            book.layout.chapter_start = chapter_start;
            book.layout.page_number_position = PageNumberPosition::TopOuter;
            book.layout.page_number_start = PageNumberStart::FirstChapter;
            book.layout.page_number_first = 1;
            book.layout.running_head_size_pt = 7.0;
            book.layout.page_number_size_pt = 11.5;

            let (doc, diag, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile FirstChapter");
            let preface_ch = diag
                .chapters
                .iter()
                .find(|c| c.node_id == NodeId(1))
                .unwrap();
            let prologue_ch = diag
                .chapters
                .iter()
                .find(|c| c.node_id == NodeId(2))
                .unwrap();
            assert!(
                prologue_ch.start_page > preface_ch.end_page,
                "{chapter_start:?}: anchor chapter must start on a fresh page after unnumbered Preface (preface end {}, prologue start {})",
                preface_ch.end_page,
                prologue_ch.start_page
            );
            let folios = collect_folios(&doc);
            assert!(!folios.is_empty(), "{chapter_start:?}");
            assert_eq!(
                folios[0],
                (prologue_ch.start_page, "1".to_string()),
                "{chapter_start:?}: first printed folio must be 1 on Prologue's physical page {}",
                prologue_ch.start_page
            );
            assert!(
                folios.iter().all(|(pg, _)| *pg >= prologue_ch.start_page),
                "{chapter_start:?}: no page before anchor may print a folio: {folios:?}"
            );
            // Physical page after Prologue's opener prints folio "2" at 11.5pt alongside 7.0pt running head!
            let ch3 = diag
                .chapters
                .iter()
                .find(|c| c.node_id == NodeId(3))
                .unwrap();
            let ch3_body_pg = ch3.start_page + 1;
            let expected_folio = folios
                .iter()
                .find(|(pg, _)| *pg == ch3_body_pg)
                .map(|(_, f)| f.as_str())
                .expect("ch3 body folio");
            let mut runs = Vec::new();
            collect_text_runs(
                &doc.pages()[ch3_body_pg - 1].frame,
                Transform::identity(),
                &mut runs,
            );
            let margin_top_pt = book.layout.margin_top_mm * MM_TO_PT;
            let header_runs: Vec<_> = runs
                .iter()
                .filter(|(_, _, y, _)| *y < margin_top_pt)
                .collect();
            let folio_run = header_runs
                .iter()
                .find(|(s, ..)| s.trim() == expected_folio)
                .unwrap_or_else(|| panic!("{chapter_start:?}: missing TopOuter folio {expected_folio} in {header_runs:?}"));
            assert!(
                (folio_run.3 - 11.5).abs() < 0.05,
                "{chapter_start:?}: TopOuter folio must use page_number_size_pt (11.5), got {}",
                folio_run.3
            );
            let head_run = header_runs
                .iter()
                .find(|(s, ..)| s.contains("Ada") || s.contains("First"))
                .unwrap_or_else(|| {
                    panic!("{chapter_start:?}: missing running head in {header_runs:?}")
                });
            assert!(
                (head_run.3 - 7.0).abs() < 0.05,
                "{chapter_start:?}: running head must keep running_head_size_pt (7.0), got {}",
                head_run.3
            );

            // Preface page 2 (pre-anchor) keeps its running head without a folio beside it.
            let mut pref_runs = Vec::new();
            collect_text_runs(
                &doc.pages()[preface_ch.start_page].frame,
                Transform::identity(),
                &mut pref_runs,
            );
            let pref_head: Vec<_> = pref_runs
                .iter()
                .filter(|(_, _, y, _)| *y < margin_top_pt)
                .collect();
            assert!(
                pref_head
                    .iter()
                    .any(|(s, ..)| s.contains("Ada") || s.contains("Preface")),
                "{chapter_start:?}: pre-anchor Preface body page must still show running head: {pref_head:?}"
            );

            // TOC omits a page number for Preface and prints "1" for Prologue.
            let mut toc_runs = Vec::new();
            collect_text_runs(&doc.pages()[2].frame, Transform::identity(), &mut toc_runs);
            let toc_by_y = |needle: &str| -> Vec<&(String, f64, f64, f64)> {
                let y = toc_runs
                    .iter()
                    .find(|(s, ..)| s.contains(needle))
                    .unwrap()
                    .2;
                toc_runs
                    .iter()
                    .filter(|(_, _, ry, _)| (*ry - y).abs() < 2.0)
                    .collect()
            };
            let pref_row = toc_by_y("Preface");
            assert!(
                !pref_row
                    .iter()
                    .any(|(s, ..)| s.trim().chars().all(|c| c.is_ascii_digit())
                        && !s.trim().is_empty()),
                "{chapter_start:?}: pre-anchor Preface row in TOC must not print a page number: {pref_row:?}"
            );
            let prol_row = toc_by_y("Prologue");
            assert!(
                prol_row.iter().any(|(s, ..)| s.trim() == "1"),
                "{chapter_start:?}: Prologue row in TOC must print folio 1: {prol_row:?}"
            );
        }

        // 3. Specific Chapter anchor + EVEN first number (240) under Recto + BottomOuter:
        //    - Prologue stays unnumbered.
        //    - First Crossing lands on physical ODD (recto) page with printed folio "240".
        //    - Its BottomOuter folio stands on the RIGHT (physical recto outer edge), NOT left!
        //    - Next physical EVEN (verso) page prints "241" on the LEFT outer edge!
        {
            let mut book = Project::from_work(work.clone()).volumes.remove(0);
            book.layout.chapter_start = ChapterStart::Recto;
            book.layout.page_number_position = PageNumberPosition::BottomOuter;
            book.layout.page_number_start = PageNumberStart::Chapter { node_id: NodeId(3) };
            book.layout.page_number_first = 240;

            let (doc, diag, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile Specific Chapter 240");
            let ch3 = diag
                .chapters
                .iter()
                .find(|c| c.node_id == NodeId(3))
                .unwrap();
            assert_eq!(
                ch3.start_page % 2,
                1,
                "ChapterStart::Recto must still open on physical odd page even with even folio 240 (got {})",
                ch3.start_page
            );
            let folios = collect_folios(&doc);
            assert_eq!(folios[0], (ch3.start_page, "240".to_string()));
            assert_eq!(folios[1], (ch3.start_page + 1, "241".to_string()));

            let half_w = book.layout.trim_width_mm * MM_TO_PT / 2.0;
            let margin_bottom_pt =
                (book.layout.trim_height_mm - book.layout.margin_bottom_mm) * MM_TO_PT;
            let folio_x = |phys_page: usize, label: &str| -> f64 {
                let mut runs = Vec::new();
                collect_text_runs(
                    &doc.pages()[phys_page - 1].frame,
                    Transform::identity(),
                    &mut runs,
                );
                runs.into_iter()
                    .find(|(s, _, y, _)| *y > margin_bottom_pt && s.trim() == label)
                    .unwrap_or_else(|| panic!("missing folio {label} on physical page {phys_page}"))
                    .1
            };
            assert!(
                folio_x(ch3.start_page, "240") > half_w,
                "even folio 240 on physical recto must sit on RIGHT outer edge"
            );
            assert!(
                folio_x(ch3.start_page + 1, "241") < half_w,
                "odd folio 241 on physical verso must sit on LEFT outer edge"
            );
        }

        // 4. FirstPage + page_number_first = 241 (Volume 2 blind-folio continuation).
        {
            let mut book = Project::from_work(work.clone()).volumes.remove(0);
            book.toc.enabled = true;
            book.layout.page_number_start = PageNumberStart::FirstPage;
            book.layout.page_number_first = 241;
            let (doc, _, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile FirstPage 241");
            let folios = collect_folios(&doc);
            // Physical page 1 is Title, page 2 is blank verso, page 3 is Contents -> folio 243!
            assert_eq!(folios[0], (3, "243".to_string()));
        }

        // 5. Graceful degradation: FirstChapter on a FrontMatter-only volume falls back to FirstPage.
        {
            let fm_work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::FrontMatter,
                    title: "Only Preface".into(),
                    blocks: long_blocks(2),
                    children: Vec::new(),
                }],
                ..Default::default()
            };
            let mut book = Project::from_work(fm_work.clone()).volumes.remove(0);
            book.layout.page_number_start = PageNumberStart::FirstChapter;
            let (doc, _, _) = compile_document_with_library(
                &fm_work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile FrontMatter-only fallback");
            let folios = collect_folios(&doc);
            assert!(
                !folios.is_empty(),
                "FrontMatter-only book must degrade to FirstPage"
            );
        }
    }

    #[test]
    fn printed_chapters_read_one_to_n_across_books_whatever_is_left_out() {
        use crate::model::{ChapterLabelMode, NodeKind, Project};
        crate::testkit::run_seeded("chapter_numbers_skip_left_out", 64, |_, rng| {
            let mut next_id = 1u32;
            let mut chapter = |rng: &mut crate::testkit::SeededRng| {
                let id = NodeId(next_id);
                next_id += 1;
                LiteraryNode {
                    id,
                    kind: NodeKind::Chapter,
                    // Untitled chapters print their number in the generated title instead.
                    title: if rng.bool_pct(50) {
                        String::new()
                    } else {
                        "The Storm".into()
                    },
                    blocks: vec![Block::paragraph(vec![Inline::Text("Text.".into())])],
                    children: Vec::new(),
                }
            };
            let mut tree = Vec::new();
            for _ in 0..1 + rng.range(6) {
                if rng.bool_pct(40) {
                    let children = (0..1 + rng.range(3)).map(|_| chapter(rng)).collect();
                    tree.push(LiteraryNode {
                        id: NodeId(1000 + tree.len() as u32),
                        kind: NodeKind::Part,
                        title: String::new(),
                        blocks: Vec::new(),
                        children,
                    });
                } else {
                    tree.push(chapter(rng));
                }
            }
            let work = Work {
                tree,
                ..Default::default()
            };
            let mut project = Project::from_work(work.clone());
            let mut template = project.volumes[0].clone();
            template.layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
            template.layout.language = Some("en".into());

            // Leave out single chapters and whole parts, then split what prints into books.
            let mut printed: Vec<NodeId> = Vec::new();
            for node in &work.tree {
                let part_left_out = !node.children.is_empty() && rng.bool_pct(25);
                for leaf in work.expand_node_ids(&[node.id]).unwrap() {
                    if !part_left_out && !rng.bool_pct(30) {
                        printed.push(leaf);
                    }
                }
            }
            if printed.is_empty() {
                printed.push(work.reading_order_nodes()[0].id);
            }
            let books = 1 + rng.range(printed.len().min(3));
            let mut cuts: Vec<usize> = (1..printed.len()).collect();
            rng.shuffle(&mut cuts);
            let mut cuts: Vec<usize> = cuts.into_iter().take(books - 1).collect();
            cuts.sort_unstable();
            cuts.insert(0, 0);
            cuts.push(printed.len());
            project.volumes = cuts
                .windows(2)
                .enumerate()
                .map(|(i, range)| PhysicalBook {
                    id: i as u32 + 1,
                    node_ids: printed[range[0]..range[1]].to_vec(),
                    ..template.clone()
                })
                .collect();

            let numbers = project.chapter_numbers();
            let across = work.resolved_titles_across(&project.volumes);
            let mut read = Vec::new();
            for book in &project.volumes {
                let nodes: Vec<&LiteraryNode> = book
                    .node_ids
                    .iter()
                    .map(|id| work.find_node(*id).unwrap())
                    .collect();
                let markup = generate_typst_source_with_options(
                    &work,
                    book,
                    &nodes,
                    &HashMap::new(),
                    &BTreeMap::new(),
                    true,
                    None,
                    &project.containers_continued_in(book.id),
                    false,
                    &numbers,
                )
                .markup;
                read.extend(printed_chapter_numbers(&markup));
                // The Studio tree names each untitled chapter as the book prints it.
                for node in &nodes {
                    if node.title.is_empty() {
                        assert_eq!(
                            across[&node.id],
                            format!("Chapter {}", numbers.get(node.id).unwrap())
                        );
                    }
                }
            }
            assert_eq!(read, (1..=printed.len()).collect::<Vec<_>>());
            // Parts follow the same rule: one with nothing in print takes no number.
            let mut parts = 0;
            for part in work.tree.iter().filter(|n| n.kind == NodeKind::Part) {
                let label = if part.children.iter().any(|c| printed.contains(&c.id)) {
                    parts += 1;
                    format!("Part {parts}")
                } else {
                    "Part".into()
                };
                assert_eq!(across[&part.id], label);
            }
        });
    }

    #[test]
    fn chapter_preview_respects_volume_page_number_anchor() {
        use crate::model::{NodeKind, PageNumberPosition, PageNumberStart, Project};

        let mut work = Work::default();
        work.metadata.title = "Anchored".into();
        let long = "Sentence about binding and typography. ".repeat(120);
        work.tree = vec![
            LiteraryNode {
                id: NodeId(1),
                title: "Preface".into(),
                kind: NodeKind::FrontMatter,
                blocks: vec![Block::paragraph(vec![Inline::Text(long.clone())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                title: "One".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text(long.clone())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                title: "Two".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text(long)])],
                children: Vec::new(),
            },
        ];
        let mut project = Project::from_work(work.clone());
        {
            let l = &mut project.volumes[0].layout;
            l.include_title_page = false;
            l.include_end_page = false;
            l.running_headers = true;
            l.page_number_position = PageNumberPosition::BottomCenter;
            l.page_number_start = PageNumberStart::FirstChapter;
            l.page_number_first = 241;
        }
        let book = &project.volumes[0];

        let empty = BTreeSet::new();

        // Pre-anchor Preface suppresses folios while keeping running heads.
        let pref_book = chapter_preview_book(&work, book, NodeId(1), &empty);
        assert_eq!(
            pref_book.layout.page_number_position,
            PageNumberPosition::None
        );
        assert!(pref_book.layout.running_headers);

        // Anchor Chapter One keeps page_number_first = 241.
        let anchor_book = chapter_preview_book(&work, book, NodeId(2), &empty);
        assert_eq!(
            anchor_book.layout.page_number_position,
            PageNumberPosition::BottomCenter
        );
        assert_eq!(
            anchor_book.layout.page_number_start,
            PageNumberStart::Chapter { node_id: NodeId(2) }
        );
        assert_eq!(anchor_book.layout.page_number_first, 241);

        // Post-anchor Chapter Two uses chapter-local folios (1), not 241.
        let later_book = chapter_preview_book(&work, book, NodeId(3), &empty);
        assert_eq!(
            later_book.layout.page_number_position,
            PageNumberPosition::BottomCenter
        );
        assert_eq!(
            later_book.layout.page_number_start,
            PageNumberStart::FirstPage
        );
        assert_eq!(later_book.layout.page_number_first, 1);

        // Under FirstPage + page_number_first = 241 with no front pages: only the very first
        // printed chapter keeps 241; later chapters reset to chapter-local numbering (1).
        let mut fp_project = project.clone();
        fp_project.volumes[0].layout.page_number_start = PageNumberStart::FirstPage;
        fp_project.volumes[0].layout.page_number_first = 241;
        let fp_book = &fp_project.volumes[0];
        assert_eq!(
            chapter_preview_book(&work, fp_book, NodeId(1), &empty)
                .layout
                .page_number_first,
            241
        );
        assert_eq!(
            chapter_preview_book(&work, fp_book, NodeId(2), &empty)
                .layout
                .page_number_first,
            1
        );
        assert_eq!(
            chapter_preview_book(&work, fp_book, NodeId(3), &empty)
                .layout
                .page_number_first,
            1
        );

        // Container-divider invariants under FirstPage + page_number_first = 241:
        // (a) A Part with introduction prose opens its own divider on physical page 1, so the
        //     intro text starts after page 1 and chapter preview must reset to 1.
        // (b) A Part [A, B] split across Volume 1 and Volume 2 continues in Volume 2 with no
        //     second divider, so B opens physical page 1 of Volume 2 and keeps 241.
        let mut part_work = work.clone();
        part_work.tree = vec![LiteraryNode {
            id: NodeId(10),
            title: "Part I".into(),
            kind: NodeKind::Part,
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Part intro prose.".into(),
            )])],
            children: vec![
                LiteraryNode {
                    id: NodeId(11),
                    title: "A".into(),
                    kind: NodeKind::Chapter,
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Chapter A prose.".into(),
                    )])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(12),
                    title: "B".into(),
                    kind: NodeKind::Chapter,
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Chapter B prose.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }];
        let mut part_proj = Project::from_work(part_work.clone());
        for vol in &mut part_proj.volumes {
            vol.layout.include_title_page = false;
            vol.layout.include_end_page = false;
            vol.layout.page_number_position = PageNumberPosition::BottomCenter;
            vol.layout.page_number_start = PageNumberStart::FirstPage;
            vol.layout.page_number_first = 241;
        }
        // Part intro is first printed node, yet opens its own divider on physical page 1 -> resets.
        assert!(
            !node_opens_physical_page_one(&part_work, &part_proj.volumes[0], NodeId(10), &empty),
            "Part intro prints after its own divider and does not open physical page 1"
        );
        assert_eq!(
            chapter_preview_book(&part_work, &part_proj.volumes[0], NodeId(10), &empty)
                .layout
                .page_number_first,
            1
        );
        // Split Part [intro+A] in Vol 1, [B] in Vol 2: Part is continued in Vol 2, so B opens
        // physical page 1 of Vol 2 and must keep 241.
        let mut vol2 = part_proj.volumes[0].clone();
        vol2.id = 2;
        part_proj.volumes[0].node_ids = vec![NodeId(10), NodeId(11)];
        vol2.node_ids = vec![NodeId(12)];
        part_proj.volumes.push(vol2);
        let vol2_continued = part_proj.containers_continued_in(2);
        assert!(vol2_continued.contains(&NodeId(10)));
        assert!(
            node_opens_physical_page_one(
                &part_work,
                &part_proj.volumes[1],
                NodeId(12),
                &vol2_continued
            ),
            "Chapter B in continued Part opens physical page 1 of Volume 2"
        );
        assert_eq!(
            chapter_preview_book(
                &part_work,
                &part_proj.volumes[1],
                NodeId(12),
                &vol2_continued
            )
            .layout
            .page_number_first,
            241
        );
        // Without continued_containers (e.g. if Part opened fresh in Vol 1), B follows a divider.
        assert!(
            !node_opens_physical_page_one(&part_work, &part_proj.volumes[1], NodeId(12), &empty),
            "fresh Part emits a divider before Chapter B"
        );
    }

    #[test]
    fn sliced_long_chapter_preview_preserves_folio_origin_across_cold_and_cached_paths() {
        use crate::model::{NodeKind, PageNumberPosition, PageNumberStart, Project};
        use typst::foundations::{Label, Selector, Value};
        use typst::introspection::MetadataElem;

        let collect_folios = |doc: &PagedDocument| -> Vec<(usize, String)> {
            let label = Label::new(typst::utils::PicoStr::constant("quire-folio")).unwrap();
            let intro = doc.introspector();
            let mut out: Vec<(usize, String)> = intro
                .elements()
                .query(&Selector::Label(label))
                .iter()
                .filter_map(|elem| {
                    let meta = elem.to_packed::<MetadataElem>()?;
                    let Value::Str(num) = &meta.value else {
                        return None;
                    };
                    let pos = intro.position(elem.location()?)?;
                    Some((pos.page.get(), num.as_str().to_owned()))
                })
                .collect();
            out.sort_by_key(|(pg, _)| *pg);
            out
        };

        let mut work = Work::default();
        work.metadata.title = "Long Chapter".into();
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            title: "Chapter 1".into(),
            kind: NodeKind::Chapter,
            blocks: (0..1_000)
                .map(|i| Block::paragraph(vec![Inline::Text(format!("Short line {i}."))]))
                .collect(),
            children: Vec::new(),
        }];
        let mut project = Project::from_work(work.clone());
        {
            let l = &mut project.volumes[0].layout;
            l.include_title_page = false;
            l.include_end_page = false;
            l.trim_height_mm = 210.0;
            l.margin_top_mm = 16.0;
            l.margin_bottom_mm = 18.0;
            l.font_size_pt = 10.0;
            l.leading_pt = 13.5;
            l.page_number_position = PageNumberPosition::BottomCenter;
            l.page_number_start = PageNumberStart::FirstChapter;
            l.page_number_first = 241;
        }
        let book = &project.volumes[0];
        let node = &work.tree[0];
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_test_font("LiberationSerif-Regular.ttf"));
        let library = new_library();
        let numbers = work.whole_work_chapter_numbers();
        let empty = BTreeSet::new();

        // Cold sliced preview starting at page 8 (0-based offset 7) exercises a genuine non-zero
        // even `approx_page_base` slice, while page 6 (offset 5) also checks the earlier window.
        for target_offset in [5usize, 7usize] {
            let expected_folio = (241 + target_offset).to_string();
            let mut cold_cache: Option<CachedChapterPreviewDoc> = None;
            let cold = preview_chapter_window_with_doc_cache(
                &work,
                book,
                node,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                1,
                target_offset,
                PreviewFormat::Svg,
                MemoryProfile::Balanced,
                &numbers,
                &empty,
                None,
                Some(&mut cold_cache),
                1,
                1,
                PreviewSliceMode::Interactive,
            )
            .expect("cold sliced preview");
            let cold_doc = cold_cache.as_ref().expect("cold doc cached");
            assert!(cold_doc.approx_page_base.is_multiple_of(2));
            if target_offset == 7 {
                assert!(
                    cold_doc.approx_page_base > 0,
                    "offset 7 must exercise a non-zero slice base"
                );
            }
            let cold_local_idx = target_offset.saturating_sub(cold_doc.approx_page_base);
            let cold_folios = collect_folios(&cold_doc.document);
            let cold_folio = cold_folios
                .iter()
                .find(|(p, _)| *p == cold_local_idx + 1)
                .map(|(_, f)| f.as_str());

            // Warm cached opening window (pages 1..=target_offset+1).
            let mut warm_cache: Option<CachedChapterPreviewDoc> = None;
            let _opening = preview_chapter_window_with_doc_cache(
                &work,
                book,
                node,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                target_offset + 1,
                0,
                PreviewFormat::Svg,
                MemoryProfile::Balanced,
                &numbers,
                &empty,
                None,
                Some(&mut warm_cache),
                1,
                1,
                PreviewSliceMode::Interactive,
            )
            .expect("warm opening preview");
            let warm_doc = warm_cache.as_ref().expect("warm doc cached");
            assert_eq!(warm_doc.approx_page_base, 0);
            let warm_folios = collect_folios(&warm_doc.document);
            let warm_folio = warm_folios
                .iter()
                .find(|(p, _)| *p == target_offset + 1)
                .map(|(_, f)| f.as_str());

            assert_eq!(cold.rendered_pages, 1);
            assert_eq!(cold_folio, Some(expected_folio.as_str()));
            assert_eq!(warm_folio, Some(expected_folio.as_str()));
        }
    }

    #[test]
    fn slice_origin_solver_preserves_even_parity_and_zero_origin_invariant() {
        let layout = LayoutSpec {
            trim_height_mm: 210.0,
            margin_top_mm: 16.0,
            margin_bottom_mm: 18.0,
            font_size_pt: 10.0,
            leading_pt: 13.5,
            ..LayoutSpec::default()
        };
        let body_h_pt = (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
            * (72.0 / 25.4);
        let lines_per_page = body_h_pt / layout.leading_pt;

        let short_blocks: Vec<Block> = (0..1_000)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Short line {i}."))]))
            .collect();
        let multi_page_blocks: Vec<Block> = (0..40)
            .map(|i| {
                let text = format!("Long block {i} ").repeat(120);
                Block::paragraph(vec![Inline::Text(text)])
            })
            .collect();
        let mixed_blocks: Vec<Block> = (0..200)
            .map(|i| {
                if i % 11 == 0 {
                    Block::paragraph(vec![Inline::Text(format!("Wide {i} ").repeat(180))])
                } else {
                    Block::paragraph(vec![Inline::Text(format!("Line {i}."))])
                }
            })
            .collect();

        let plate_heavy: Vec<Block> = (0..30)
            .map(|i| Block::Image {
                asset_id: AssetId(format!("p{i}")),
                alt: String::new(),
                caption: None,
            })
            .collect();
        let empty_overrides = BTreeMap::new();
        let mut hidden_overrides = BTreeMap::new();
        for i in 0..16 {
            hidden_overrides.insert(
                AssetId(format!("p{i}")),
                ImageSpec {
                    placement: crate::model::ImagePlacement::Hidden,
                    ..ImageSpec::default()
                },
            );
        }

        for (blocks, overrides) in [
            (&short_blocks, &empty_overrides),
            (&multi_page_blocks, &empty_overrides),
            (&mixed_blocks, &empty_overrides),
            (&plate_heavy, &empty_overrides),
            (&plate_heavy, &hidden_overrides),
        ] {
            for offset in 0..=20 {
                let (start_idx, page_base) = compute_preview_slice_origin(
                    NodeId(1),
                    blocks,
                    &layout,
                    overrides,
                    offset,
                    lines_per_page,
                );
                assert!(
                    page_base.is_multiple_of(2),
                    "offset={offset}: page_base={page_base} must be even"
                );
                assert_eq!(
                    page_base == 0,
                    start_idx == 0,
                    "offset={offset}: zero base iff zero start_idx (start={start_idx}, base={page_base})"
                );
                assert!(start_idx < blocks.len());
                if start_idx > 0 {
                    assert!(
                        page_base <= offset.saturating_sub(2),
                        "offset={offset}: page_base={page_base} must preserve lead-in"
                    );
                    let skipped: f64 = blocks[..start_idx]
                        .iter()
                        .map(|b| {
                            crate::structure::estimate_block_lines_with_images(
                                b, &layout, overrides,
                            )
                        })
                        .sum();
                    let ratio = skipped / lines_per_page;
                    assert!(
                        (ratio - page_base as f64).abs() <= 0.25 + 1e-6,
                        "offset={offset}: strict <=0.25 page drift bound violated (ratio={ratio} vs page_base={page_base})"
                    );
                }
            }
        }
    }

    #[test]
    fn preview_block_truncation_enforces_all_ceilings_and_prefix_invariant() {
        let new_budget = |rem_bytes, rem_words, rem_cells, rem_blocks| PreviewTruncateBudget {
            rem_bytes,
            rem_words,
            rem_cells,
            rem_blocks,
            hit_limit: false,
        };

        // 1. CJK canonical word ceiling.
        let cjk_block = Block::paragraph(vec![Inline::Text("漢".repeat(60_000))]);
        let mut budget = new_budget(
            151_995,
            MAX_PREVIEW_WORDS - 1,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped = truncate_block_for_preview(&cjk_block, &mut budget).expect("clipped CJK");
        assert!(clipped.word_count() < MAX_PREVIEW_WORDS);
        assert!(block_text_bytes(&clipped) <= 151_995);

        // 2. Spaced Footnotes cannot exceed MAX_PREVIEW_WORDS via wrapper tokens (" [" + "]").
        let footnote_para = Block::paragraph(
            (0..15_000)
                .map(|_| Inline::Footnote(vec![Inline::Text(" a ".into())]))
                .collect(),
        );
        let mut fn_budget = new_budget(
            MAX_PREVIEW_CHARS,
            MAX_PREVIEW_WORDS,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped_fn =
            truncate_block_for_preview(&footnote_para, &mut fn_budget).expect("clipped footnotes");
        assert!(
            clipped_fn.word_count() <= MAX_PREVIEW_WORDS,
            "footnote truncation must obey MAX_PREVIEW_WORDS, got {}",
            clipped_fn.word_count()
        );

        // 3. Oversized alt text on an image is byte-capped without synthesizing "[Image: ...]".
        let big_alt = Block::Image {
            asset_id: AssetId("a".into()),
            alt: "X".repeat(300_000),
            caption: Some("Caption".into()),
        };
        let mut alt_budget = new_budget(4_096, 500, 100, 10);
        let clipped_alt = truncate_block_for_preview(&big_alt, &mut alt_budget).expect("image");
        assert!(block_text_bytes(&clipped_alt) <= 4_096);
        assert!(alt_budget.hit_limit);
        match &clipped_alt {
            Block::Image { alt, caption, .. } => {
                assert_eq!(caption.as_deref(), Some("Caption"));
                assert!(alt.len() <= 4_096 - "Caption".len());
            }
            other => panic!("expected Image, got {other:?}"),
        }

        // 4. Nested BlockQuote / List floods obey MAX_PREVIEW_BLOCKS.
        let nested_flood = Block::BlockQuote(vec![Block::SceneBreak; 5_000]);
        let mut flood_budget = new_budget(50_000, 5_000, 100, MAX_PREVIEW_BLOCKS);
        let clipped_flood =
            truncate_block_for_preview(&nested_flood, &mut flood_budget).expect("clipped quote");
        assert!(count_nested_blocks(&clipped_flood) <= MAX_PREVIEW_BLOCKS);

        let list_flood = Block::List {
            ordered: false,
            items: (0..5_000).map(|_| vec![Inline::Text("x".into())]).collect(),
            start: None,
            list_style: None,
        };
        let mut list_budget = new_budget(50_000, 5_000, 100, MAX_PREVIEW_BLOCKS);
        let clipped_list =
            truncate_block_for_preview(&list_flood, &mut list_budget).expect("clipped list");
        assert!(count_nested_blocks(&clipped_list) <= MAX_PREVIEW_BLOCKS);

        // 5. Strict prefix preservation: oversized Ruby inside BlockQuote must NOT splice a
        //    subsequent Image into child index 0, and oversized CJK Emphasis must NOT splice "x".
        let ruby_quote = Block::BlockQuote(vec![
            Block::paragraph(vec![Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            }]),
            Block::Image {
                asset_id: AssetId("fig".into()),
                alt: "Fig".into(),
                caption: None,
            },
        ]);
        let mut ruby_budget = new_budget(4, 100, 100, 100);
        assert!(
            truncate_block_for_preview(&ruby_quote, &mut ruby_budget).is_none(),
            "oversized Ruby must halt before splicing trailing Image into index 0"
        );
        assert!(ruby_budget.hit_limit);

        let cjk_emphasis = Block::paragraph(vec![
            Inline::Emphasis(vec![Inline::Text("漢".into())]),
            Inline::Text("x".into()),
        ]);
        let mut cjk_em_budget = new_budget(1, 100, 100, 100);
        assert!(
            truncate_block_for_preview(&cjk_emphasis, &mut cjk_em_budget).is_none(),
            "1-byte remaining budget must not skip CJK Emphasis and splice trailing ASCII 'x'"
        );

        // 6. Ragged and all-empty-row tables respect rendered rectangular footprint
        //    (`row_count * max_cols.max(1)`).
        let mut ragged_rows = vec![vec![vec![Inline::Text("c".into())]; 64]];
        ragged_rows.extend((0..2_000).map(|_| vec![vec![Inline::Text("v".into())]]));
        let ragged = Block::Table {
            headers: Vec::new(),
            rows: ragged_rows,
        };
        let mut ragged_budget = new_budget(
            MAX_PREVIEW_CHARS,
            MAX_PREVIEW_WORDS,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped_ragged =
            truncate_block_for_preview(&ragged, &mut ragged_budget).expect("clipped ragged table");
        assert!(
            crate::structure::count_block_table_cells(&clipped_ragged) <= MAX_PREVIEW_TABLE_CELLS
        );

        let empty_rows_table = Block::Table {
            headers: Vec::new(),
            rows: vec![Vec::new(); 2_001],
        };
        assert_eq!(
            crate::structure::count_block_table_cells(&empty_rows_table),
            2_001
        );
        let mut empty_tbl_budget = new_budget(
            MAX_PREVIEW_CHARS,
            MAX_PREVIEW_WORDS,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped_empty_tbl =
            truncate_block_for_preview(&empty_rows_table, &mut empty_tbl_budget)
                .expect("clipped empty-row table");
        assert_eq!(
            crate::structure::count_block_table_cells(&clipped_empty_tbl),
            MAX_PREVIEW_TABLE_CELLS
        );

        // 7. Empty structural siblings before images never shift nested figure paths, and empty
        //    Ruby / Footnote floods obey byte and word caps.
        let empty_prefix_quote = Block::BlockQuote(vec![
            Block::BlockQuote(Vec::new()),
            Block::Image {
                asset_id: AssetId("a".into()),
                alt: "First".into(),
                caption: None,
            },
            Block::Image {
                asset_id: AssetId("b".into()),
                alt: "Second".into(),
                caption: None,
            },
            Block::List {
                ordered: false,
                items: (0..600).map(|_| vec![Inline::Text("i".into())]).collect(),
                start: None,
                list_style: None,
            },
        ]);
        let mut ep_budget = new_budget(
            MAX_PREVIEW_CHARS,
            MAX_PREVIEW_WORDS,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped_ep =
            truncate_block_for_preview(&empty_prefix_quote, &mut ep_budget).expect("quote");
        let Block::BlockQuote(children) = &clipped_ep else {
            panic!("expected BlockQuote");
        };
        assert!(matches!(
            &children[1],
            Block::Image { asset_id, .. } if asset_id.0 == "a"
        ));
        assert!(matches!(
            &children[2],
            Block::Image { asset_id, .. } if asset_id.0 == "b"
        ));

        let empty_ruby_flood = Block::paragraph(
            (0..500)
                .map(|_| Inline::Ruby {
                    base: String::new(),
                    annotation: String::new(),
                })
                .collect(),
        );
        let mut er_budget = new_budget(32, 100, 100, 10);
        let clipped_er = truncate_block_for_preview(&empty_ruby_flood, &mut er_budget).expect("er");
        assert!(block_text_bytes(&clipped_er) <= 32);

        // 8. ScriptWordCounter must be chunk-invariant even with vertical tab (`\x0B`) mixed with
        //    non-ASCII text.
        let vt_mixed = format!("é{}", "\u{000B}a".repeat(25_000));
        let vt_para = Block::paragraph(vec![Inline::Text(vt_mixed.clone())]);
        assert_eq!(vt_para.word_count(), 25_001);
        let mut vt_budget = new_budget(
            MAX_PREVIEW_CHARS,
            MAX_PREVIEW_WORDS,
            MAX_PREVIEW_TABLE_CELLS,
            MAX_PREVIEW_BLOCKS,
        );
        let clipped_vt = truncate_block_for_preview(&vt_para, &mut vt_budget).expect("vt");
        assert!(clipped_vt.word_count() <= MAX_PREVIEW_WORDS);

        // 9. Randomized property test across nested blocks and inlines (including empty rows,
        //    empty containers, empty Ruby/Footnote, and vertical-tab whitespace) proving all 4
        //    ceilings, exact rendered table footprint, chunk-invariant word counting, and exact
        //    figure occurrence-path prefix preservation hold simultaneously.
        let mut rng = crate::testkit::SeededRng::new(0x5072_6576_6965_7754);
        fn collect_image_paths(
            block: &Block,
            path: &mut Vec<usize>,
            out: &mut Vec<(Vec<usize>, String)>,
        ) {
            match block {
                Block::Image { asset_id, .. } => out.push((path.clone(), asset_id.0.clone())),
                Block::BlockQuote(children) => {
                    for (idx, child) in children.iter().enumerate() {
                        path.push(idx);
                        collect_image_paths(child, path, out);
                        path.pop();
                    }
                }
                _ => {}
            }
        }
        fn gen_inlines(rng: &mut crate::testkit::SeededRng, depth: usize) -> Vec<Inline> {
            let count = (rng.next_u64() % 5) as usize;
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                let kind = rng.next_u64() % if depth >= 2 { 5 } else { 8 };
                let item = match kind {
                    0 => Inline::Text(match rng.next_u64() % 6 {
                        0 => "word ".into(),
                        1 => "漢字".into(),
                        2 => "é\u{000B}a\u{000B}b".into(),
                        3 => " ".into(),
                        4 => "a".repeat(1 + (rng.next_u64() % 8) as usize),
                        _ => String::new(),
                    }),
                    1 => Inline::Superscript("1".into()),
                    2 => Inline::Subscript("2".into()),
                    3 => {
                        if rng.next_u64().is_multiple_of(3) {
                            Inline::Ruby {
                                base: String::new(),
                                annotation: String::new(),
                            }
                        } else {
                            Inline::Ruby {
                                base: "漢".into(),
                                annotation: "かん".into(),
                            }
                        }
                    }
                    4 => Inline::LineBreak,
                    5 => Inline::Emphasis(gen_inlines(rng, depth + 1)),
                    6 => Inline::Strong(gen_inlines(rng, depth + 1)),
                    _ => Inline::Footnote(gen_inlines(rng, depth + 1)),
                };
                out.push(item);
            }
            out
        }
        fn gen_block(rng: &mut crate::testkit::SeededRng, depth: usize) -> Block {
            let kind = rng.next_u64() % if depth >= 2 { 5 } else { 7 };
            match kind {
                0 => Block::paragraph(gen_inlines(rng, 0)),
                1 => Block::heading(2, gen_inlines(rng, 0)),
                2 => Block::SceneBreak,
                3 => Block::Image {
                    asset_id: AssetId(format!("img{}", rng.next_u64() % 4)),
                    alt: "alt ".repeat((rng.next_u64() % 6) as usize),
                    caption: (rng.next_u64().is_multiple_of(2))
                        .then(|| "cap word ".repeat((rng.next_u64() % 4) as usize)),
                },
                4 => Block::Table {
                    headers: (0..(rng.next_u64() % 4))
                        .map(|_| gen_inlines(rng, 1))
                        .collect(),
                    rows: (0..(rng.next_u64() % 6))
                        .map(|_| {
                            (0..(rng.next_u64() % 5))
                                .map(|_| gen_inlines(rng, 1))
                                .collect()
                        })
                        .collect(),
                },
                5 => Block::List {
                    ordered: rng.next_u64().is_multiple_of(2),
                    items: (0..(rng.next_u64() % 6))
                        .map(|_| gen_inlines(rng, 0))
                        .collect(),
                    start: None,
                    list_style: None,
                },
                _ => Block::BlockQuote(
                    (0..(rng.next_u64() % 5))
                        .map(|_| gen_block(rng, depth + 1))
                        .collect(),
                ),
            }
        }

        for _ in 0..2_500 {
            let blk = gen_block(&mut rng, 0);
            let max_bytes = (rng.next_u64() % 40) as usize;
            let max_words = (rng.next_u64() % 12) as usize;
            let max_cells = (rng.next_u64() % 16) as usize;
            let max_blocks = (rng.next_u64() % 8) as usize;
            let mut b = new_budget(max_bytes, max_words, max_cells, max_blocks);
            if let Some(out) = truncate_block_for_preview(&blk, &mut b) {
                assert!(
                    block_text_bytes(&out) <= max_bytes,
                    "bytes {} > {max_bytes} for {out:?}",
                    block_text_bytes(&out)
                );
                assert!(
                    out.word_count() <= max_words,
                    "words {} > {max_words} for {out:?}",
                    out.word_count()
                );
                assert!(
                    crate::structure::count_block_table_cells(&out) <= max_cells,
                    "cells {} > {max_cells} for {out:?}",
                    crate::structure::count_block_table_cells(&out)
                );
                assert!(
                    count_nested_blocks(&out) <= max_blocks,
                    "blocks {} > {max_blocks} for {out:?}",
                    count_nested_blocks(&out)
                );
                let mut orig_imgs = Vec::new();
                let mut out_imgs = Vec::new();
                collect_image_paths(&blk, &mut Vec::new(), &mut orig_imgs);
                collect_image_paths(&out, &mut Vec::new(), &mut out_imgs);
                assert!(
                    orig_imgs.starts_with(&out_imgs),
                    "figure occurrence paths shifted: orig={orig_imgs:?} out={out_imgs:?}"
                );
            }
        }

        // 10. Arbitrary UTF-8 chunk partitions of mixed whitespace + CJK + Thai strings must match
        //     `count_script_words` identically.
        let samples = [
            "é\u{000B}a\u{000B}b",
            "hello\u{000B}world\t\n\x0C\r 漢字 กขคงจ",
            "\u{000B}alpha\u{000B}ébeta\u{000B}漢\u{000B}",
        ];
        for sample in samples {
            let whole = crate::model::work::count_script_words(sample);
            let mut by_char = crate::model::work::ScriptWordCounter::default();
            for (idx, ch) in sample.char_indices() {
                by_char.push(&sample[idx..idx + ch.len_utf8()]);
            }
            assert_eq!(
                by_char.finish(),
                whole,
                "char-by-char mismatch on {sample:?}"
            );
        }
    }

    #[test]
    fn empty_inlines_and_empty_tables_preserve_opening_lead_in_and_zero_phantom_lines() {
        use crate::model::NodeKind;
        // 1. Empty Ruby / Superscript / Subscript must neither shift a 2-word opening lead-in
        //    nor emit stray empty markup in prose or preformatted code.
        let mut work = Work::default();
        work.metadata.title = "Lead In".into();
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![
                Block::paragraph(vec![
                    Inline::Ruby {
                        base: String::new(),
                        annotation: String::new(),
                    },
                    Inline::Superscript(String::new()),
                    Inline::Subscript(String::new()),
                    Inline::Text("Alpha ".into()),
                    Inline::Superscript(" ".into()),
                    Inline::Subscript(" ".into()),
                    Inline::Ruby {
                        base: " ".into(),
                        annotation: " ".into(),
                    },
                    Inline::Text(" beta gamma".into()),
                ]),
                Block::paragraph(vec![
                    Inline::Text("Hello ".into()),
                    Inline::Emphasis(vec![Inline::Ruby {
                        base: " ".into(),
                        annotation: " ".into(),
                    }]),
                ]),
                Block::Preformatted {
                    content: vec![
                        Inline::Text("code ".into()),
                        Inline::Ruby {
                            base: " ".into(),
                            annotation: " ".into(),
                        },
                        Inline::Text(format!(
                            "aaaaaa...{} {}",
                            "b".repeat(80),
                            ".".repeat(32_768)
                        )),
                    ],
                    language: None,
                },
            ],
            children: Vec::new(),
        }];
        let mut book = PhysicalBook {
            id: 1,
            title: "Lead In".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            toc: Default::default(),
            layout: LayoutSpec {
                include_title_page: false,
                include_end_page: false,
                opening_lead_in: crate::model::OpeningLeadIn::Words,
                opening_lead_in_words: 2,
                ..LayoutSpec::default()
            },
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: crate::model::DEFAULT_PAPER_CALIPER_MM,
        };
        let src = generate_typst_source_with_options(
            &work,
            &book,
            &[&work.tree[0]],
            &HashMap::new(),
            &BTreeMap::new(),
            false,
            None,
            &BTreeSet::new(),
            false,
            &ChapterNumbers::default(),
        );
        assert!(
            !src.markup.contains("#quire-ruby[][]"),
            "empty Ruby must never emit #quire-ruby[][]:\n{}",
            src.markup
        );
        assert!(
            !src.markup.contains("#super[]") && !src.markup.contains("#sub[]"),
            "empty Superscript/Subscript must not emit markup:\n{}",
            src.markup
        );
        assert!(
            !src.markup.contains("#emph[]"),
            "Emphasis wrapping only empty Ruby must not emit #emph[]:\n{}",
            src.markup
        );
        assert!(
            src.markup.contains("((\"Alpha\", [#\"Alpha\";], false, []), (\"beta\", [#\"beta\";], true, []), (\"gamma\","),
            "empty/whitespace Ruby/Sup/Sub must not insert a phantom token before Alpha and beta:\n{}",
            src.markup
        );
        // Short 3-dot ellipsis straddling an 8-cluster boundary stays intact while a 32,768-dot
        // leader breaks cleanly into 8-dot pieces in linear time.
        assert!(
            src.markup.contains("\"aaaaaa...\""),
            "short 3-dot ellipsis must stay intact inside code fitting"
        );

        // Whitespace-only leading Superscript/Subscript/Ruby — both inline and as a separate
        // leading invisible paragraph — must not suppress chapter drop caps.
        let ws_open = LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "Two".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Superscript(" ".into())]),
                Block::paragraph(vec![
                    Inline::Superscript(" ".into()),
                    Inline::Ruby {
                        base: " ".into(),
                        annotation: " ".into(),
                    },
                    Inline::Text("Alpha".into()),
                ]),
            ],
            children: Vec::new(),
        };
        assert!(!crate::model::inlines_have_visible_content(&[
            Inline::Ruby {
                base: " ".into(),
                annotation: " ".into(),
            }
        ]));
        assert_eq!(
            crate::typeset::chapter_opening_letter(&ws_open).as_deref(),
            Some("A")
        );

        // Whitespace-only styled leading code line must trim cleanly without emitting phantom `~`.
        let ws_code_lines =
            crate::model::trim_blank_edge_lines(crate::model::split_inline_lines(&[
                Inline::Superscript(" ".into()),
                Inline::LineBreak,
                Inline::Text("x".into()),
            ]));
        assert_eq!(ws_code_lines.len(), 1);
        assert_eq!(ws_code_lines[0], vec![Inline::Text("x".into())]);

        // 2. Invisible blocks (empty tables top-level/quoted, empty-Ruby paragraphs, invisible
        //    headings, empty preformatted blocks, and hidden quoted images) charge 0 estimated
        //    body lines, never starving interactive previews or inflating compile page ceilings.
        let empty_tbl = Block::Table {
            headers: Vec::new(),
            rows: Vec::new(),
        };
        let empty_quoted_tbl = Block::BlockQuote(vec![empty_tbl.clone()]);
        let empty_ruby_para = Block::paragraph(vec![Inline::Ruby {
            base: String::new(),
            annotation: String::new(),
        }]);
        let empty_heading = Block::heading(2, vec![Inline::Text("   ".into())]);
        let empty_quoted_heading = Block::BlockQuote(vec![empty_heading.clone()]);
        let empty_code = Block::Preformatted {
            content: vec![Inline::Superscript(" ".into()), Inline::LineBreak],
            language: None,
        };
        let empty_overrides = BTreeMap::new();
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_tbl,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_quoted_tbl,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_ruby_para,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_heading,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_quoted_heading,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &empty_code,
                &book.layout,
                &empty_overrides,
            ),
            0.0
        );
        let mut hidden_overrides = BTreeMap::new();
        hidden_overrides.insert(
            AssetId("h.png".into()),
            ImageSpec {
                placement: crate::model::ImagePlacement::Hidden,
                ..ImageSpec::default()
            },
        );
        let hidden_quoted_imgs = Block::BlockQuote(vec![
            Block::Image {
                asset_id: AssetId("h.png".into()),
                alt: String::new(),
                caption: None,
            };
            3_400
        ]);
        assert_eq!(
            crate::structure::estimate_block_lines_with_images(
                &hidden_quoted_imgs,
                &book.layout,
                &hidden_overrides,
            ),
            0.0
        );
        let mut hidden_work = work.clone();
        hidden_work.tree[0].blocks = vec![
            Block::paragraph(vec![Inline::Text("Opening prose.".into())]),
            hidden_quoted_imgs,
        ];
        let hidden_vol_est = crate::structure::estimate_volume_pagination_with_images(
            &hidden_work,
            &book,
            1.0,
            &BTreeSet::new(),
            &ChapterNumbers::default(),
            &hidden_overrides,
        );
        assert!(
            hidden_vol_est.estimated_pages < 5,
            "3,400 hidden quoted images must not inflate volume compile page guard, got {}",
            hidden_vol_est.estimated_pages
        );
        let mut table_blocks = Vec::with_capacity(560);
        for _ in 0..30 {
            table_blocks.push(empty_tbl.clone());
            table_blocks.push(empty_quoted_tbl.clone());
            table_blocks.push(empty_ruby_para.clone());
            table_blocks.push(empty_heading.clone());
            table_blocks.push(empty_quoted_heading.clone());
            table_blocks.push(empty_code.clone());
        }
        table_blocks.push(Block::paragraph(vec![Inline::Text(
            "VISIBLE_AFTER_EMPTY_TABLES".into(),
        )]));
        table_blocks
            .extend((0..360).map(|i| {
                Block::paragraph(vec![Inline::Text(format!("Following paragraph {i}."))])
            }));
        work.tree[0].blocks = table_blocks;
        book.layout.opening_lead_in = crate::model::OpeningLeadIn::None;
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(load_bundled_test_font("LiberationSerif-Regular.ttf"));
        let lib = shared_library();
        let mut cached: Option<CachedChapterPreviewDoc> = None;
        let preview = preview_chapter_window_with_doc_cache(
            &work,
            &book,
            &work.tree[0],
            &fonts,
            lib,
            &AssetStore::default(),
            &BTreeMap::new(),
            1,
            0,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
            &ChapterNumbers::default(),
            &BTreeSet::new(),
            None,
            Some(&mut cached),
            1,
            1,
            PreviewSliceMode::Interactive,
        )
        .expect("interactive preview after 150 empty tables");
        assert_eq!(preview.rendered_pages, 1);
        let compiled_src = cached.as_ref().expect("cached doc").world_source.text();
        assert!(
            compiled_src.contains("VISIBLE_AFTER_EMPTY_TABLES"),
            "first interactive page must reach prose past 150 empty tables"
        );
    }
}
