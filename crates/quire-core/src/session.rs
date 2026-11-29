use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::{Cursor, Write as _};

use serde::{Deserialize, Serialize};
use typst::Library;
use typst::utils::LazyHash;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::archive::{export_project_archive_with_stores, import_project_archive};
use crate::diagnostics::{
    BookDiagnostics, StructuredWarning, WarningCode, analyze_pdf_document, classify_warnings,
    refresh_imposition_diagnostics,
};
use crate::edit::{
    BoilerplateCandidate, ChapterView, EditBlockResult, ReplaceOptions, ReplaceReport,
    SampleWindow, SmartTypographyOptions, TypographyCleanReport, apply_smart_typography,
    delete_block, delete_blocks, detect_boilerplate, edit_block_text, read_chapter, replace_text,
};
use crate::error::SessionError;
use crate::images::{ImageDiagnostic, inspect_image_with_caption, validate_image_bytes};
use crate::importer::Importer;
use crate::impose::{
    BlankPlacement, DuplexMode, FlipEdge, ImposedResult, ImpositionFormat, ImpositionSpec,
    ImpositionSummary, MarkLineStyle, MarkTone, PagePositioning, ScalingMode, SewingMarkStyle,
    SewingMarksMode, SignaturePlan, SourceRotation, compute_imposition_summary, extract_pdf_pages,
    generate_calibration_sheet_pdf, impose_loaded_pdf_with_options, impose_pdf_with_options,
    imposition_plan_warnings, inspect_pdf, load_pdf_for_imposition, parse_page_range,
    plan_signatures_for_document, sheet_size_slug,
};
use crate::model::{
    AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DropCapStyle, FolioPosition,
    ImagePlacement, ImageSpec, ImageSpecPatch, LayoutSpec, LiteraryNode, NodeId, NodeKind,
    PageDirection, PdfSourceInfo, PhysicalBook, Project, QUIRE_VERSION, SourceKind,
    SourceWritingMode, TextDirection, TocConfig, TocStyle, is_cjk_traditionally_vertical_language,
    is_rtl_language,
};
use crate::structure::{
    PhysicalSplitSpec, VolumeEstimate, auto_split_physical_books, estimate_volume_metrics,
    group_literary_nodes, set_physical_splits, summarize_volumes, unassigned_non_boilerplate_nodes,
    ungroup_literary_node, update_node_metadata,
};
use crate::trace::{DiagnosticBundle, Stopwatch, TraceBuffer};
use crate::typeset::{
    ChapterPreview, CompiledBook, FontRegistry, MemoryProfile, PreviewFormat,
    compile_book_with_library_limits, evict_typst_cache, is_short_figure_caption, new_library,
    preview_chapter_window_with_profile, preview_divider_page_with_profile,
};

/// Single-volume compile guardrails to prevent runaway OOM when a user accidentally
/// compiles an entire unsplit 2.7M-word webnovel as one 8,000-page book.
pub const MAX_COMPILE_WORDS: usize = 450_000;
pub const MAX_COMPILE_EST_PAGES: usize = 1_500;
pub const MAX_READ_CHAPTER_BLOCKS: usize = 200;
const MAX_UNDO_DEPTH: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSummary {
    pub id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub word_count: usize,
    pub block_count: usize,
    pub children: Vec<NodeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructureReport {
    pub quire_version: &'static str,
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_source: Option<PdfSourceInfo>,
    pub title: String,
    pub authors: Vec<String>,
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_page_direction: Option<PageDirection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_writing_mode: Option<SourceWritingMode>,
    pub total_nodes: usize,
    pub chapter_count: usize,
    pub total_words: usize,
    pub asset_count: usize,
    pub asset_bytes: usize,
    pub loaded_font_families: Vec<String>,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub volumes: Vec<VolumeEstimate>,
    pub boilerplate_candidates: Vec<BoilerplateCandidate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub tree_truncated: bool,
    pub tree: Vec<NodeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSettingsView {
    pub volume_id: u32,
    pub title: String,
    pub subtitle: Option<String>,
    pub author_line: Option<String>,
    pub chapter_count: usize,
    pub node_count: usize,
    pub toc: TocConfig,
    pub layout: LayoutSpec,
    pub imposition: ImpositionSpec,
    pub paper_caliper_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
    /// Precomputed imposition geometry summary so UI controls read engine truth directly.
    pub imposition_summary: ImpositionSummary,
    /// Signature plan of the compiled book under the current imposition, from the compiled page
    /// count. A PDF project always has one (its source page count is exact); an EPUB volume has
    /// `None` until it is compiled, and callers then fall back to the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiled_signature_plan: Option<SignaturePlan>,
    /// Spine thickness for `compiled_signature_plan` at the current paper caliper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiled_spine_mm: Option<f64>,
    /// The compiled book's diagnostics warnings with the imposition-dependent ones (page range,
    /// custom signatures, spine, oversize) refreshed for the current imposition. Same presence rule
    /// as `compiled_signature_plan`; callers replace their compiled warnings with this list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiled_warnings: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiled_structured_warnings: Option<Vec<StructuredWarning>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoReport {
    pub reverted_action: String,
    pub remaining_undo_depth: usize,
    pub redo_depth: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedoReport {
    pub reapplied_action: String,
    pub undo_depth: usize,
    pub remaining_redo_depth: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TocPatch {
    pub enabled: Option<bool>,
    pub title: Option<String>,
    pub style: Option<TocStyle>,
    pub depth: Option<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypographyPatch {
    pub trim_width_mm: Option<f64>,
    pub trim_height_mm: Option<f64>,
    pub margin_inner_mm: Option<f64>,
    pub margin_outer_mm: Option<f64>,
    pub margin_top_mm: Option<f64>,
    pub margin_bottom_mm: Option<f64>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f64>,
    pub leading_pt: Option<f64>,
    pub indent_em: Option<f64>,
    /// Base horizontal text direction (`"ltr"` or `"rtl"`).
    pub text_direction: Option<TextDirection>,
    /// Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
    /// Kept synchronized with `imposition.page_direction`.
    pub page_direction: Option<PageDirection>,
    /// Controls how chapters start: `"recto"` (odd page), `"next_page"`, or `"same_page"`.
    pub chapter_start: Option<ChapterStart>,
    pub chapter_break_space_mm: Option<f64>,
    pub chapter_top_space_mm: Option<f64>,
    pub chapter_heading_style: Option<ChapterHeadingStyle>,
    pub include_title_page: Option<bool>,
    pub justify: Option<bool>,
    pub hyphenate: Option<bool>,
    pub widow_orphan_control: Option<bool>,
    pub running_headers: Option<bool>,
    pub folio_position: Option<FolioPosition>,
    /// Shorthand for `toc.enabled`.
    pub include_toc: Option<bool>,
    /// Full TOC customization (`enabled`, `title`, `style`, `depth`).
    pub toc: Option<TocPatch>,
    pub scene_break_glyph: Option<String>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub scene_break_asset: Option<Option<AssetId>>,
    pub scene_break_height_mm: Option<f64>,
    /// Optional volume metadata updates (applied to the PhysicalBook's title page & headers).
    pub title: Option<String>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub subtitle: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub author_line: Option<Option<String>>,
    /// Full-page custom artwork replacing the auto-generated Title page (`null` clears).
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub title_page_asset: Option<Option<AssetId>>,
    /// Map of container `NodeId` -> full-page custom divider artwork (`null` clears that divider).
    #[serde(default)]
    pub divider_page_assets: BTreeMap<NodeId, Option<AssetId>>,
    /// Toggle optional End-of-Volume / Colophon closing page.
    pub include_end_page: Option<bool>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub end_page_title: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub end_page_subtitle: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub end_page_asset: Option<Option<AssetId>>,
    pub drop_cap: Option<DropCapStyle>,
    /// Clears all existing `chapter_overrides` before applying any new entries below.
    #[serde(default)]
    pub clear_chapter_overrides: Option<bool>,
    /// Per-chapter nudges merged into `layout.chapter_overrides` (`null` removes an entry; omitted fields keep prior values).
    #[serde(default)]
    pub chapter_overrides: BTreeMap<NodeId, Option<ChapterOverridePatch>>,
    /// Per-chapter block indices kept attached to the following block (`null` or `[]` clears that node).
    #[serde(default)]
    pub keep_with_next_blocks: BTreeMap<NodeId, Option<Vec<usize>>>,
}

/// Partial patch merged onto an existing `ChapterOverride` entry (omitted fields stay unchanged).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChapterOverridePatch {
    pub leading_delta_pt: Option<f64>,
    pub tracking_em: Option<f64>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub drop_cap_asset: Option<Option<AssetId>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SewingMarksPatch {
    pub mode: Option<SewingMarksMode>,
    pub stations: Option<usize>,
    pub margin_mm: Option<f64>,
    pub tape_width_mm: Option<f64>,
    pub style: Option<SewingMarkStyle>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpositionPatch {
    pub sheet_width_mm: Option<f64>,
    pub sheet_height_mm: Option<f64>,
    pub format: Option<ImpositionFormat>,
    pub sheets_per_signature: Option<usize>,
    pub balance_signatures: Option<bool>,
    pub uniform_signatures: Option<bool>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub custom_signatures: Option<Option<Vec<usize>>>,
    pub flip_edge: Option<FlipEdge>,
    pub duplex_mode: Option<DuplexMode>,
    pub reverse_manual_backs: Option<bool>,
    pub creep_mm: Option<f64>,
    pub back_offset_x_mm: Option<f64>,
    pub back_offset_y_mm: Option<f64>,
    pub sheet_margin_mm: Option<f64>,
    pub scaling_mode: Option<ScalingMode>,
    pub page_positioning: Option<PagePositioning>,
    pub fold_marks: Option<bool>,
    pub trim_marks: Option<bool>,
    pub collation_marks: Option<bool>,
    pub spine_bounds_marks: Option<bool>,
    pub mark_tone: Option<MarkTone>,
    pub mark_line_style: Option<MarkLineStyle>,
    pub sewing_marks: Option<SewingMarksPatch>,
    /// Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
    /// Kept synchronized with `layout.page_direction`.
    pub page_direction: Option<PageDirection>,
    pub blank_placement: Option<BlankPlacement>,
    pub front_flyleaves: Option<usize>,
    pub back_flyleaves: Option<usize>,
    #[serde(default, deserialize_with = "crate::model::deserialize_double_option")]
    pub page_range: Option<Option<String>>,
    /// Quarter turn for imported PDF source pages (ignored for EPUB projects).
    pub source_rotation: Option<SourceRotation>,
    pub paper_caliper_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NudgeAction {
    pub node_id: NodeId,
    pub title: String,
    pub before_trailing_lines: usize,
    pub leading_delta_pt: f64,
    pub tracking_em: f64,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NudgeReport {
    pub dry_run: bool,
    pub volume_id: u32,
    pub before_pages: usize,
    pub after_pages: usize,
    pub before_short_trailing: usize,
    pub after_short_trailing: usize,
    pub before_sheets: usize,
    pub after_sheets: usize,
    pub actions: Vec<NudgeAction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Delta-compressed literary tree delta so non-text edits (typography, imposition, splits,
/// image overrides, nudges) clone zero bytes of book text and single-chapter edits clone only
/// the modified node.
enum TreeSnapshot {
    Unchanged,
    Nodes(Vec<(NodeId, LiteraryNode)>),
    Full(Vec<LiteraryNode>),
}

/// Lightweight project state snapshot for undo (omits binary `AssetStore` buffers and unchanged text).
struct ProjectSnapshot {
    action: String,
    tree: TreeSnapshot,
    volumes: Vec<PhysicalBook>,
    image_overrides: BTreeMap<AssetId, ImageSpec>,
}

/// User-registered font buffer tracked separately from system/bundled fallback fonts
/// so `.quire` archives embed ONLY referenced user fonts for Native ↔ Browser WASM portability.
struct UserFontEntry {
    mime: String,
    face_count: usize,
    families_lower: Vec<String>,
    bytes: Vec<u8>,
}

/// Layer 2 stateful command bus serving MCP, CLI, tests, and the browser WASM worker.
/// Zero duplicated domain logic across presentation layers.
pub struct QuireSession {
    project: Option<Project>,
    /// Every face Typst can use: `base_fonts` followed by `archive_fonts` of the active project.
    fonts: FontRegistry,
    /// System, bundled, and user-library faces. These survive project replacement.
    base_fonts: FontRegistry,
    /// User-library fonts (host font folder or uploads). Embedded on export when referenced.
    user_fonts: BTreeMap<String, UserFontEntry>,
    /// Fonts embedded in the active `.quire` archive that the user library does not already
    /// hold. Evicted when another project replaces the active one.
    archive_fonts: BTreeMap<String, UserFontEntry>,
    library: LazyHash<Library>,
    compiled_cache: BTreeMap<u32, CompiledBook>,
    memory_profile: MemoryProfile,
    /// Optional user override for the single-volume page ceiling (`None` = profile default,
    /// `Some(0)` = unlimited at user's own risk, `Some(n)` = cap at `n` estimated pages).
    max_compile_pages_override: Option<usize>,
    undo_stack: VecDeque<ProjectSnapshot>,
    redo_stack: VecDeque<ProjectSnapshot>,
    traces: TraceBuffer,
}

impl Default for QuireSession {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for QuireSession {
    fn drop(&mut self) {
        if !self.compiled_cache.is_empty() || self.project.is_some() {
            self.compiled_cache.clear();
            evict_typst_cache();
        }
    }
}

impl QuireSession {
    pub fn new() -> Self {
        Self {
            project: None,
            fonts: FontRegistry::new(),
            base_fonts: FontRegistry::new(),
            user_fonts: BTreeMap::new(),
            archive_fonts: BTreeMap::new(),
            library: new_library(),
            compiled_cache: BTreeMap::new(),
            memory_profile: MemoryProfile::Balanced,
            max_compile_pages_override: None,
            undo_stack: VecDeque::with_capacity(MAX_UNDO_DEPTH),
            redo_stack: VecDeque::with_capacity(MAX_UNDO_DEPTH),
            traces: TraceBuffer::default(),
        }
    }

    pub fn memory_profile(&self) -> MemoryProfile {
        self.memory_profile
    }

    pub fn set_memory_profile(&mut self, profile: MemoryProfile) {
        self.memory_profile = profile;
        if profile == MemoryProfile::LowMemory {
            self.compiled_cache.clear();
        }
        profile.evict_typst_cache();
    }

    pub fn max_compile_pages_override(&self) -> Option<usize> {
        self.max_compile_pages_override
    }

    /// Sets an opt-in single-volume page ceiling override (`None` = profile default,
    /// `Some(0)` = unlimited, `Some(n)` = raise ceiling to at least `n` estimated pages,
    /// never lowering below the active memory profile's default ceiling).
    pub fn set_max_compile_pages_override(&mut self, max_pages: Option<usize>) {
        self.max_compile_pages_override = max_pages;
    }

    /// Returns the effective `(max_words, max_est_pages)` compile guard currently enforced
    /// for this session (`usize::MAX` when unlimited).
    pub fn effective_compile_limits_info(&self) -> (usize, usize) {
        let (words, pages, _) = self.effective_compile_limits();
        (words, pages)
    }

    fn effective_compile_limits(&self) -> (usize, usize, Option<usize>) {
        let base_words = self.memory_profile.max_compile_words();
        let base_pages = self.memory_profile.max_compile_est_pages();
        match self.max_compile_pages_override {
            None => (base_words, base_pages, None),
            Some(0) => (usize::MAX, usize::MAX, Some(0)),
            Some(n) => {
                let est_pages = n.max(base_pages);
                let max_words = est_pages.saturating_mul(350).max(base_words);
                let actual_pages = est_pages
                    .saturating_mul(3)
                    .saturating_div(2)
                    .max(est_pages.saturating_add(500));
                (max_words, est_pages, Some(actual_pages))
            }
        }
    }

    pub fn set_verbose_logging(&mut self, enabled: bool) {
        self.traces.set_verbose_stderr(enabled);
    }

    pub fn is_verbose_logging(&self) -> bool {
        self.traces.is_verbose_stderr()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    /// Returns `true` if a project is currently loaded in this session.
    pub fn has_project(&self) -> bool {
        self.project.is_some()
    }

    /// Looks up raw binary asset bytes (imported EPUB image or custom initial/ornament)
    /// by `AssetId`, returning `(mime, bytes)` for thumbnail previews and client inspection.
    pub fn get_asset(&self, id: &AssetId) -> Option<(&str, &[u8])> {
        let project = self.project.as_ref()?;
        project
            .work
            .assets
            .get(id)
            .or_else(|| project.custom_assets.get(id))
            .map(|a| (a.mime.as_str(), a.bytes.as_slice()))
    }

    /// Returns the sorted list of custom craft asset IDs (initials/ornaments) available
    /// in the active project.
    pub fn custom_asset_ids(&self) -> Vec<String> {
        let Some(project) = self.project.as_ref() else {
            return Vec::new();
        };
        project
            .custom_assets
            .items
            .keys()
            .map(|id| id.0.clone())
            .collect()
    }

    /// Inserts a reusable craft asset into the active project only if that `AssetId`
    /// is not already present (used to make persistent local initials/ornaments available
    /// across projects without clobbering archive-embedded custom assets).
    pub fn ensure_custom_asset(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) {
        if let Some(project) = self.project.as_mut() {
            if project.is_pdf() {
                return;
            }
            let key = AssetId(id.into());
            if project.custom_assets.get(&key).is_none() {
                project.custom_assets.insert(key.0, mime, bytes);
            }
        }
    }

    /// Removes a custom craft asset from the active project if present and invalidates
    /// compiled caches so subsequent previews/compiles reflect the removal.
    pub fn remove_custom_asset(&mut self, id: &AssetId) -> bool {
        let Some(project) = self.project.as_mut() else {
            return false;
        };
        let removed = project.custom_assets.items.remove(id).is_some();
        if removed {
            self.compiled_cache.clear();
        }
        removed
    }

    /// Records a host-level validation or pre-parse failure into the privacy-safe trace buffer
    /// (e.g. non-EPUB upload rejection before calling `import_source`).
    pub fn record_trace_error(&mut self, op: &str, err: &SessionError) {
        self.traces.record_err(op, None, "failed", err);
    }

    /// Exports a privacy-safe diagnostic bundle (version, target, font count, project counts/settings,
    /// and recent trace events — ZERO book text, titles, or file paths).
    pub fn export_trace_report(&self) -> DiagnosticBundle {
        self.traces
            .build_bundle(self.fonts.face_count(), self.project.as_ref())
    }

    pub fn clear_traces(&mut self) {
        self.traces.clear();
    }

    /// Registers a system or bundled fallback font (never embedded inside `.quire` archives).
    pub fn add_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        self.compiled_cache.clear();
        let mut parsed = FontRegistry::new();
        let added = parsed.add_font_bytes(bytes);
        self.add_base_fonts(&parsed);
        if added > 0 {
            self.traces.record_ok(
                "add_font_bytes",
                None,
                format!("registered {added} font face(s)"),
            );
        }
        added
    }

    /// Registers a shared pre-parsed system/fallback `FontRegistry` using cheap `Arc` clones
    /// (zero extra font buffer allocation across concurrent HTTP sessions; never embedded in `.quire`).
    pub fn add_shared_fonts(&mut self, shared: &FontRegistry) -> usize {
        self.compiled_cache.clear();
        let added = self.add_base_fonts(shared);
        if added > 0 {
            self.traces.record_ok(
                "add_shared_fonts",
                None,
                format!("attached {added} shared system font face(s)"),
            );
        }
        added
    }

    /// Clears all loaded fonts (both user and shared system fonts) and invalidates compiled caches,
    /// allowing the host to reload the current font library cleanly after removing a user font.
    /// Fonts embedded in the active project's archive stay registered.
    pub fn clear_fonts(&mut self) {
        self.compiled_cache.clear();
        self.user_fonts.clear();
        self.base_fonts = FontRegistry::new();
        self.rebuild_fonts();
    }

    /// Appends faces to the persistent base set and to the active registry. Shares the
    /// `Arc`-backed font buffers, so no font bytes are copied.
    fn add_base_fonts(&mut self, parsed: &FontRegistry) -> usize {
        self.base_fonts.extend_from(parsed);
        self.fonts.extend_from(parsed)
    }

    /// Rebuilds the active registry from the base set plus the active archive's fonts.
    fn rebuild_fonts(&mut self) {
        let mut fonts = self.base_fonts.clone();
        for entry in self.archive_fonts.values() {
            fonts.add_font_bytes(entry.bytes.clone());
        }
        self.fonts = fonts;
    }

    /// Each volume's containers continued from an earlier volume, keyed by volume id.
    fn continuation_snapshot(project: &Project) -> Vec<(u32, BTreeSet<NodeId>)> {
        project
            .volumes
            .iter()
            .map(|v| (v.id, project.containers_continued_in(v.id)))
            .collect()
    }

    /// Drops cached compiles of volumes whose continued containers differ from `before`.
    fn evict_changed_continuations(&mut self, before: &[(u32, BTreeSet<NodeId>)]) {
        let Some(project) = self.project.as_ref() else {
            return;
        };
        for (vid, continued) in before {
            if project.containers_continued_in(*vid) != *continued {
                self.compiled_cache.remove(vid);
            }
        }
    }

    /// Makes `project` the active project. Fonts embedded in the previous archive are evicted,
    /// and `embedded_fonts` (from the new archive, if any) are registered in their place.
    fn replace_project(&mut self, project: Project, embedded_fonts: AssetStore) {
        self.project = Some(project);
        self.compiled_cache.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        if self.archive_fonts.is_empty() && embedded_fonts.items.is_empty() {
            return;
        }
        self.archive_fonts.clear();
        for (id, font_asset) in embedded_fonts.items {
            // A font the user library already holds is used from there.
            if self
                .user_fonts
                .values()
                .any(|e| e.bytes == font_asset.bytes)
                || self
                    .archive_fonts
                    .values()
                    .any(|e| e.bytes == font_asset.bytes)
            {
                continue;
            }
            let mut probe = FontRegistry::new();
            let (face_count, families_lower) =
                probe.add_font_bytes_with_families(font_asset.bytes.clone());
            if face_count > 0 {
                self.archive_fonts.insert(
                    id.0,
                    UserFontEntry {
                        mime: font_asset.mime,
                        face_count,
                        families_lower,
                        bytes: font_asset.bytes,
                    },
                );
            }
        }
        self.rebuild_fonts();
    }

    /// Registers a user-supplied font file (`.ttf`/`.otf`/`.ttc`). When exporting a `.quire`
    /// archive, any user font whose family is referenced by a volume's typography is embedded
    /// automatically so the archive stays self-contained across Native and Browser WASM.
    pub fn add_user_font_bytes(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> usize {
        let name = name.into();
        if let Some(existing) = self.user_fonts.get(&name)
            && existing.bytes == bytes
        {
            return existing.face_count;
        }
        // Deduplicate identical font payloads across filenames so duplicate files on disk
        // never register redundant faces into Typst's `FontBook`.
        if let Some(existing) = self.user_fonts.values().find(|e| e.bytes == bytes) {
            let face_count = existing.face_count;
            let families_lower = existing.families_lower.clone();
            let mime = guess_font_mime(&name).to_string();
            self.user_fonts.insert(
                name,
                UserFontEntry {
                    mime,
                    face_count,
                    families_lower,
                    bytes,
                },
            );
            return face_count;
        }
        self.compiled_cache.clear();
        let mut parsed = FontRegistry::new();
        let (added, families_lower) = parsed.add_font_bytes_with_families(bytes.clone());
        self.add_base_fonts(&parsed);
        if added > 0 {
            // The library now owns this font; drop the archive copy so its faces aren't doubled.
            let archive_len = self.archive_fonts.len();
            self.archive_fonts.retain(|_, e| e.bytes != bytes);
            if self.archive_fonts.len() != archive_len {
                self.rebuild_fonts();
            }
            let mime = guess_font_mime(&name).to_string();
            self.user_fonts.insert(
                name,
                UserFontEntry {
                    mime,
                    face_count: added,
                    families_lower,
                    bytes,
                },
            );
            self.traces.record_ok(
                "add_user_font_bytes",
                None,
                format!("registered {added} user font face(s)"),
            );
        }
        added
    }

    pub fn font_families(&self) -> Vec<String> {
        self.fonts.families()
    }

    pub fn project(&self) -> Result<&Project, SessionError> {
        self.project.as_ref().ok_or(SessionError::NoProject)
    }

    fn project_mut(&mut self) -> Result<&mut Project, SessionError> {
        self.project.as_mut().ok_or(SessionError::NoProject)
    }

    fn require_editable_work(&self, op: &'static str) -> Result<(), SessionError> {
        if self.project()?.is_pdf() {
            return Err(SessionError::UnsupportedForPdf(op));
        }
        Ok(())
    }

    fn capture_meta_snapshot(&self, action: impl Into<String>) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        Some(ProjectSnapshot {
            action: action.into(),
            tree: TreeSnapshot::Unchanged,
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
        })
    }

    fn capture_node_snapshot(
        &self,
        action: impl Into<String>,
        node_id: NodeId,
    ) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        let tree = match p.work.find_node(node_id) {
            Some(node) => TreeSnapshot::Nodes(vec![(node_id, node.clone())]),
            None => TreeSnapshot::Unchanged,
        };
        Some(ProjectSnapshot {
            action: action.into(),
            tree,
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
        })
    }

    fn capture_full_snapshot(&self, action: impl Into<String>) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        Some(ProjectSnapshot {
            action: action.into(),
            tree: TreeSnapshot::Full(p.work.tree.clone()),
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
        })
    }

    fn push_snapshot(&mut self, snap: ProjectSnapshot) {
        if self.undo_stack.len() == MAX_UNDO_DEPTH {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(snap);
        self.redo_stack.clear();
    }

    fn swap_snapshot(
        &mut self,
        snap: ProjectSnapshot,
    ) -> Result<(String, ProjectSnapshot), SessionError> {
        let project = self.project.as_mut().ok_or(SessionError::NoProject)?;
        let action = snap.action;
        let inverse_tree = match snap.tree {
            TreeSnapshot::Unchanged => TreeSnapshot::Unchanged,
            TreeSnapshot::Nodes(saved_nodes) => {
                let mut inv = Vec::with_capacity(saved_nodes.len());
                for (nid, saved_node) in saved_nodes {
                    if let Some(slot) = project.work.find_node_mut(nid) {
                        let prev = std::mem::replace(slot, saved_node);
                        inv.push((nid, prev));
                    }
                }
                TreeSnapshot::Nodes(inv)
            }
            TreeSnapshot::Full(saved_tree) => {
                TreeSnapshot::Full(std::mem::replace(&mut project.work.tree, saved_tree))
            }
        };
        let inverse_volumes = std::mem::replace(&mut project.volumes, snap.volumes);
        let inverse_images = std::mem::replace(&mut project.image_overrides, snap.image_overrides);
        self.compiled_cache.clear();
        Ok((
            action.clone(),
            ProjectSnapshot {
                action,
                tree: inverse_tree,
                volumes: inverse_volumes,
                image_overrides: inverse_images,
            },
        ))
    }

    /// Reverts the most recent mutating text, structure, split, typography, imposition, or image edit.
    pub fn undo(&mut self) -> Result<UndoReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if self.project.is_none() {
                return Err(SessionError::NoProject);
            }
            let snap = self
                .undo_stack
                .pop_back()
                .ok_or(SessionError::NothingToUndo)?;
            let (action, redo_snap) = self.swap_snapshot(snap)?;
            if self.redo_stack.len() == MAX_UNDO_DEPTH {
                self.redo_stack.pop_front();
            }
            self.redo_stack.push_back(redo_snap);
            Ok(UndoReport {
                reverted_action: action,
                remaining_undo_depth: self.undo_stack.len(),
                redo_depth: self.redo_stack.len(),
            })
        })();
        self.record_result("undo", &sw, res, |r| {
            format!(
                "reverted={} remaining={}",
                r.reverted_action, r.remaining_undo_depth
            )
        })
    }

    /// Reapplies the most recently undone edit.
    pub fn redo(&mut self) -> Result<RedoReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if self.project.is_none() {
                return Err(SessionError::NoProject);
            }
            let snap = self
                .redo_stack
                .pop_back()
                .ok_or(SessionError::NothingToRedo)?;
            let (action, undo_snap) = self.swap_snapshot(snap)?;
            if self.undo_stack.len() == MAX_UNDO_DEPTH {
                self.undo_stack.pop_front();
            }
            self.undo_stack.push_back(undo_snap);
            Ok(RedoReport {
                reapplied_action: action,
                undo_depth: self.undo_stack.len(),
                remaining_redo_depth: self.redo_stack.len(),
            })
        })();
        self.record_result("redo", &sw, res, |r| {
            format!(
                "reapplied={} remaining={}",
                r.reapplied_action, r.remaining_redo_depth
            )
        })
    }

    fn record_result<T>(
        &mut self,
        op: &str,
        sw: &Stopwatch,
        res: Result<T, SessionError>,
        ok_summary: impl FnOnce(&T) -> String,
    ) -> Result<T, SessionError> {
        let elapsed = sw.elapsed_ms();
        match &res {
            Ok(val) => self.traces.record_ok(op, elapsed, ok_summary(val)),
            Err(err) => self.traces.record_err(op, elapsed, "failed", err),
        }
        res
    }

    pub fn add_custom_asset(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<AssetId, SessionError> {
        let sw = Stopwatch::start();
        let byte_len = bytes.len();
        let mime = mime.into();
        let res = (|| {
            self.require_editable_work("add_custom_asset")?;
            validate_image_bytes(&mime, &bytes).map_err(SessionError::InvalidInput)?;
            let project = self.project_mut()?;
            let aid = project.custom_assets.insert(id, mime, bytes);
            self.compiled_cache.clear();
            Ok(aid)
        })();
        self.record_result("add_custom_asset", &sw, res, |_| {
            format!("stored custom asset ({byte_len} bytes)")
        })
    }

    pub fn import_source(
        &mut self,
        importer: &dyn Importer,
        bytes: &[u8],
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let format_id = importer.format_id();
        let input_bytes = bytes.len();
        let res = (|| {
            let work = importer.import(bytes)?;
            self.replace_project(Project::from_work(work), AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_source", &sw, res, |r| {
            format!(
                "format={format_id} input={input_bytes}B chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Imports a pre-typeset PDF directly for signature imposition without re-typesetting.
    pub fn import_pdf(
        &mut self,
        filename: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            let inspected = inspect_pdf(&bytes, filename).map_err(SessionError::PdfImport)?;
            let project = Project::from_pdf(
                inspected.title,
                inspected.authors,
                inspected.page_direction,
                inspected.warnings,
                inspected.info,
                bytes,
            );
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_pdf", &sw, res, |r| {
            let (pages, w, h) = r.pdf_source.as_ref().map_or((0, 0.0, 0.0), |p| {
                (p.page_count, p.page_width_mm, p.page_height_mm)
            });
            format!("input={input_bytes}B pages={pages} size={w:.1}x{h:.1}mm")
        })
    }

    pub fn load_project_archive(&mut self, bytes: &[u8]) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            let mut project = import_project_archive(bytes)?;
            for vol in &mut project.volumes {
                vol.layout.drop_cap.normalize_keys();
            }
            if project.is_pdf() {
                let pdf_bytes = project.source_pdf.as_deref().ok_or(SessionError::Archive(
                    crate::archive::ArchiveError::MissingSourcePdf,
                ))?;
                let inspected = inspect_pdf(pdf_bytes, Some(&project.work.metadata.title))
                    .map_err(SessionError::PdfImport)?;
                project.pdf_source = Some(inspected.info);
                project.work.import_warnings = inspected.warnings;
                if let Some(vol) = project.volumes.first()
                    && let Some(raw_range) = vol.imposition.page_range.as_deref()
                    && !raw_range.trim().is_empty()
                    && let Some(ref info) = project.pdf_source
                {
                    parse_page_range(raw_range, info.page_count)
                        .map_err(SessionError::InvalidInput)?;
                }
            }
            project.validate().map_err(SessionError::InvalidInput)?;
            let embedded_fonts = std::mem::take(&mut project.custom_fonts);
            self.replace_project(project, embedded_fonts);
            self.inspect_structure(0, 40)
        })();
        self.record_result("load_project_archive", &sw, res, |r| {
            format!(
                "archive={input_bytes}B volumes={} chapters={} words={}",
                r.volumes.len(),
                r.chapter_count,
                r.total_words
            )
        })
    }

    pub fn export_project_archive(&mut self) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            let ref_assets = project.referenced_custom_asset_ids();
            let mut filtered_custom_assets = AssetStore::default();
            for (id, asset) in &project.custom_assets.items {
                if ref_assets.contains(id) {
                    filtered_custom_assets.insert(
                        id.0.clone(),
                        asset.mime.clone(),
                        asset.bytes.clone(),
                    );
                }
            }

            let ref_families = project.referenced_font_families();
            let mut embedded_fonts = AssetStore::default();
            for (fname, entry) in self.user_fonts.iter().chain(&self.archive_fonts) {
                if entry
                    .families_lower
                    .iter()
                    .any(|fam| ref_families.contains(fam))
                {
                    embedded_fonts.insert(fname.clone(), entry.mime.clone(), entry.bytes.clone());
                }
            }

            Ok(export_project_archive_with_stores(
                project,
                &filtered_custom_assets,
                &embedded_fonts,
            )?)
        })();
        self.record_result("export_project_archive", &sw, res, |b| {
            format!("exported {} bytes", b.len())
        })
    }

    pub fn inspect_structure(
        &self,
        tree_offset: usize,
        tree_limit: usize,
    ) -> Result<StructureReport, SessionError> {
        let project = self.project()?;
        let work = &project.work;
        let total_top = work.tree.len();
        let slice_end = tree_offset.saturating_add(tree_limit).min(total_top);
        let slice = if tree_offset >= total_top {
            &[][..]
        } else {
            &work.tree[tree_offset..slice_end]
        };

        let mut warnings = Vec::new();
        let any_vol_is_ltr_cjk = project.volumes.iter().any(|v| {
            v.layout.page_direction == PageDirection::Ltr
                && v.layout.text_direction == TextDirection::Ltr
        });
        if !project.is_pdf() {
            let unassigned = unassigned_non_boilerplate_nodes(project);
            if !unassigned.is_empty() {
                let sample: Vec<String> = unassigned.iter().take(5).map(u32::to_string).collect();
                warnings.push(format!(
                    "{} non-boilerplate chapter(s) are not assigned to any physical volume (e.g. node_id: {})",
                    unassigned.len(),
                    sample.join(", ")
                ));
            }
        }

        let eff_lang = work.effective_language().unwrap_or("");
        if !project.is_pdf() && is_rtl_language(eff_lang) {
            for vol in &project.volumes {
                if vol.layout.text_direction == TextDirection::Ltr
                    || vol.layout.page_direction == PageDirection::Ltr
                {
                    warnings.push(format!(
                        "book language '{eff_lang}' is right-to-left, but volume {} is set to text_direction='{}', page_direction='{}'; update with set_typography if loaded from an older archive",
                        vol.id,
                        if vol.layout.text_direction == TextDirection::Rtl { "rtl" } else { "ltr" },
                        if vol.layout.page_direction == PageDirection::Rtl { "rtl" } else { "ltr" },
                    ));
                }
            }
        }
        if !project.is_pdf()
            && is_cjk_traditionally_vertical_language(eff_lang)
            && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
            && work.source_page_direction.is_none()
            && any_vol_is_ltr_cjk
        {
            warnings.push(format!(
                "book language '{eff_lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout — set page_direction: 'rtl' if you prefer right-bound pages"
            ));
        }

        let import_warnings: Vec<String> = work
            .import_warnings
            .iter()
            .filter(|w| {
                !(w.contains("has no OPF page-progression-direction") && !any_vol_is_ltr_cjk)
            })
            .cloned()
            .collect();

        let pdf_bytes = project.source_pdf.as_ref().map_or(0, Vec::len);

        Ok(StructureReport {
            quire_version: QUIRE_VERSION,
            source_kind: project.source_kind,
            pdf_source: project.pdf_source.clone(),
            title: work.metadata.title.clone(),
            authors: work.metadata.authors.clone(),
            language: work.metadata.language.clone(),
            detected_language: work.detected_language.clone(),
            source_page_direction: work.source_page_direction,
            source_writing_mode: work.source_writing_mode,
            total_nodes: work.total_nodes(),
            chapter_count: work.chapter_nodes().len(),
            total_words: work.total_words(),
            asset_count: work.assets.len(),
            asset_bytes: work.assets.total_bytes().saturating_add(pdf_bytes),
            loaded_font_families: self.fonts.families(),
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            volumes: summarize_volumes(project),
            boilerplate_candidates: if project.is_pdf() {
                Vec::new()
            } else {
                detect_boilerplate(work)
            },
            import_warnings,
            warnings,
            tree_truncated: slice_end < total_top,
            tree: slice.iter().map(summarize_node).collect(),
        })
    }

    pub fn get_volume_settings(&self, volume_id: u32) -> Result<VolumeSettingsView, SessionError> {
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        let expanded = project
            .work
            .expand_node_ids(&vol.node_ids)
            .unwrap_or_else(|_| vol.node_ids.clone());
        let chapter_count = expanded
            .iter()
            .filter_map(|&id| project.work.find_node(id))
            .filter(|n| n.kind == NodeKind::Chapter)
            .count();
        let compiled = self.compiled_cache.get(&volume_id);
        let page_basis = if let Some(ref pdf_info) = project.pdf_source {
            pdf_info.page_count
        } else {
            compiled
                .map(|c| c.diagnostics.total_pages)
                .unwrap_or_else(|| estimate_volume_metrics(&project.work, vol, 1.0).1)
        };
        let mut warnings = imposition_plan_warnings(page_basis, &vol.imposition);
        if let Some(ref pdf_info) = project.pdf_source
            && let Some(w) = crate::diagnostics::pdf_oversize_warning(pdf_info, &vol.imposition)
        {
            warnings.push(w);
        }
        // A PDF source is its own compiled book: its page count is exact, so its diagnostics are
        // known without a compile (the same ones `compile_and_inspect` reports for it).
        let (
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
        ) = match project.pdf_source {
            Some(ref pdf_info) => {
                let diag = analyze_pdf_document(
                    pdf_info,
                    vol,
                    &vol.imposition,
                    &project.work.import_warnings,
                );
                (
                    Some(diag.signature_plan),
                    Some(diag.estimated_spine_mm),
                    Some(diag.warnings),
                    Some(diag.structured_warnings),
                )
            }
            None => (
                compiled.map(|c| c.diagnostics.signature_plan.clone()),
                compiled.map(|c| c.diagnostics.estimated_spine_mm),
                compiled.map(|c| c.diagnostics.warnings.clone()),
                compiled.map(|c| c.diagnostics.structured_warnings.clone()),
            ),
        };
        let active_plan = compiled_signature_plan
            .clone()
            .unwrap_or_else(|| plan_signatures_for_document(page_basis, &vol.imposition));
        let max_sheets_in_sig = active_plan
            .sheets_per_sig
            .iter()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1);
        let (source_page_mm, upright_source) = match project.pdf_source {
            Some(ref pdf_info) => (
                Some((pdf_info.page_width_mm, pdf_info.page_height_mm)),
                false,
            ),
            None => (
                Some((vol.layout.trim_width_mm, vol.layout.trim_height_mm)),
                true,
            ),
        };
        let imposition_summary = compute_imposition_summary(
            &vol.imposition,
            source_page_mm,
            upright_source,
            vol.paper_caliper_mm,
            max_sheets_in_sig,
        );
        let structured_warnings = classify_warnings(&warnings);
        Ok(VolumeSettingsView {
            volume_id: vol.id,
            title: vol.title.clone(),
            subtitle: vol.subtitle.clone(),
            author_line: vol.author_line.clone(),
            chapter_count,
            node_count: expanded.len(),
            toc: vol.toc.clone(),
            layout: vol.layout.clone(),
            imposition: vol.imposition.clone(),
            paper_caliper_mm: vol.paper_caliper_mm,
            warnings,
            structured_warnings,
            imposition_summary,
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
        })
    }

    pub fn group_literary(
        &mut self,
        kind: NodeKind,
        title: String,
        member_ids: &[NodeId],
    ) -> Result<NodeId, SessionError> {
        let sw = Stopwatch::start();
        let count = member_ids.len();
        let snap = self.capture_full_snapshot("group_literary");
        let res = (|| {
            self.require_editable_work("group_literary")?;
            let project = self.project_mut()?;
            let id = group_literary_nodes(&mut project.work, kind, title, member_ids)
                .map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(id)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("group_literary", &sw, res, |id| {
            format!("grouped {count} nodes into node {}", id.0)
        })
    }

    pub fn ungroup_literary(&mut self, container_id: NodeId) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_full_snapshot("ungroup_literary");
        let res = (|| {
            self.require_editable_work("ungroup_literary")?;
            let project = self.project_mut()?;
            let restored = ungroup_literary_node(&mut project.work, container_id)
                .map_err(SessionError::InvalidInput)?;
            for vol in &mut project.volumes {
                vol.layout.divider_page_assets.remove(&container_id);
            }
            self.compiled_cache.clear();
            Ok(restored)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("ungroup_literary", &sw, res, |n| {
            format!("ungrouped node {} ({n} children restored)", container_id.0)
        })
    }

    pub fn update_node(
        &mut self,
        node_id: NodeId,
        title: Option<String>,
        kind: Option<NodeKind>,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_node_snapshot("update_node", node_id);
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("update_node")?;
            let project = self.project_mut()?;
            changed = update_node_metadata(&mut project.work, node_id, title, kind)
                .map_err(SessionError::InvalidInput)?;
            if changed {
                self.compiled_cache.clear();
            }
            Ok(())
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("update_node", &sw, res, |_| {
            format!("updated node {}", node_id.0)
        })
    }

    pub fn set_physical_splits(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("set_physical_splits");
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            let project = self.project_mut()?;
            let before_vols = project.volumes.clone();
            let out = set_physical_splits(project, specs).map_err(SessionError::InvalidInput)?;
            changed = project.volumes != before_vols;
            if changed {
                self.compiled_cache.clear();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_physical_splits", &sw, res, |vols| {
            format!("configured {} physical volume(s)", vols.len())
        })
    }

    /// Toggles whether a single leaf chapter `node_id` is excluded from print.
    ///
    /// Uses the canonical document reading order in `project.work`, preserves every surviving
    /// physical volume's own layout/imposition/TOC/caliper settings (never shifting Volume 2's
    /// settings onto Volume 1), and refuses to exclude the last printed chapter in the book.
    /// Returns `Ok(true)` if the chapter is now excluded, `Ok(false)` if re-included.
    pub fn toggle_node_excluded(&mut self, node_id: NodeId) -> Result<bool, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("toggle_node_excluded");
        let res = (|| {
            self.require_editable_work("toggle_node_excluded")?;
            let project = self.project_mut()?;
            let Some(target) = project.work.find_node(node_id) else {
                return Err(SessionError::NodeNotFound(node_id.0));
            };
            if !target.children.is_empty() {
                return Err(SessionError::InvalidInput(format!(
                    "node {} is a container; toggle exclusion on individual leaf chapters",
                    node_id.0
                )));
            }

            let all_leaves: Vec<NodeId> = project
                .work
                .reading_order_nodes()
                .into_iter()
                .map(|n| n.id)
                .collect();
            let order_pos: HashMap<NodeId, usize> = all_leaves
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, i))
                .collect();
            let Some(&target_pos) = order_pos.get(&node_id) else {
                return Err(SessionError::NodeNotFound(node_id.0));
            };

            // Expand every volume's node_ids to canonical leaf lists.
            let mut vol_leaves: Vec<Vec<NodeId>> = Vec::with_capacity(project.volumes.len());
            for vol in &project.volumes {
                let expanded = project
                    .work
                    .expand_node_ids(&vol.node_ids)
                    .map_err(SessionError::InvalidInput)?;
                vol_leaves.push(expanded);
            }
            let continued_before = Self::continuation_snapshot(project);

            let owner_idx = vol_leaves.iter().position(|ids| ids.contains(&node_id));
            let now_excluded = if let Some(v_idx) = owner_idx {
                let total_assigned: usize = vol_leaves.iter().map(Vec::len).sum();
                if total_assigned <= 1 {
                    return Err(SessionError::InvalidInput(
                        "cannot exclude the only printed chapter in the book".into(),
                    ));
                }
                vol_leaves[v_idx].retain(|&id| id != node_id);
                if vol_leaves[v_idx].is_empty() {
                    // Drop the emptied volume cleanly while preserving each surviving volume's
                    // exact settings, then re-number IDs sequentially 1..=N.
                    project.volumes.remove(v_idx);
                    for (idx, vol) in project.volumes.iter_mut().enumerate() {
                        vol.id = (idx + 1) as u32;
                    }
                    self.compiled_cache.clear();
                } else {
                    let vol = &mut project.volumes[v_idx];
                    vol.node_ids = vol_leaves[v_idx].clone();
                    let vid = vol.id;
                    self.compiled_cache.remove(&vid);
                }
                true
            } else {
                if project.volumes.is_empty() {
                    return Err(SessionError::InvalidInput(
                        "no physical volumes available to include chapter".into(),
                    ));
                }
                // Pick the last volume whose first leaf starts at or before `target_pos`
                // so volumes remain strictly monotonically ordered in reading order.
                let mut dest_idx = 0usize;
                for (i, ids) in vol_leaves.iter().enumerate() {
                    if let Some(min_pos) = ids.iter().filter_map(|id| order_pos.get(id)).min()
                        && *min_pos <= target_pos
                    {
                        dest_idx = i;
                    }
                }
                let mut next_ids = vol_leaves[dest_idx].clone();
                next_ids.push(node_id);
                next_ids.sort_by_key(|id| order_pos.get(id).copied().unwrap_or(usize::MAX));
                next_ids.dedup();
                let vol = &mut project.volumes[dest_idx];
                vol.node_ids = next_ids;
                let vid = vol.id;
                self.compiled_cache.remove(&vid);
                false
            };
            // Moving a chapter can change which volume opens a Volume/Part in a neighbour.
            self.evict_changed_continuations(&continued_before);

            Ok(now_excluded)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("toggle_node_excluded", &sw, res, |excluded| {
            format!(
                "node {} {}",
                node_id.0,
                if *excluded { "excluded" } else { "included" }
            )
        })
    }

    /// Auto-splits into balanced physical books targeting `target_pages` each using
    /// the layout-aware page estimator (zero sample-compile overhead or giant-chapter OOM risk).
    /// With `node_ids: None`, splits the chapters the volumes print now, so manual exclusions and
    /// re-inclusions survive a re-split; the default chapter set is used only when none are.
    pub fn auto_split_volumes(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
        respect_containers: bool,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("auto_split_volumes");
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("auto_split_volumes")?;
            let project = self.project_mut()?;
            let before_vols = project.volumes.clone();
            let raw_ids = node_ids.unwrap_or_else(|| {
                let included = project.included_leaf_ids();
                if included.is_empty() {
                    project.work.default_book_node_ids()
                } else {
                    included
                }
            });
            let ids = project
                .work
                .expand_node_ids(&raw_ids)
                .map_err(SessionError::InvalidInput)?;
            let out = auto_split_physical_books(
                project,
                &ids,
                target_pages,
                title_prefix,
                subtitle_pattern,
                None,
                respect_containers,
            )
            .map_err(SessionError::InvalidInput)?;
            changed = project.volumes != before_vols;
            if changed {
                self.compiled_cache.clear();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("auto_split_volumes", &sw, res, |vols| {
            format!(
                "target={target_pages}pp respect_containers={respect_containers} -> {} physical volume(s)",
                vols.len()
            )
        })
    }

    pub fn read_chapter(
        &self,
        node_id: NodeId,
        offset: usize,
        limit: usize,
    ) -> Result<ChapterView, SessionError> {
        self.require_editable_work("read_chapter")?;
        if limit > MAX_READ_CHAPTER_BLOCKS {
            return Err(SessionError::InvalidInput(format!(
                "read_chapter limit must be <= {MAX_READ_CHAPTER_BLOCKS} blocks per call (got {limit}; paginate with offset)"
            )));
        }
        let project = self.project()?;
        read_chapter(&project.work, node_id, offset, limit)
            .ok_or(SessionError::NodeNotFound(node_id.0))
    }

    pub fn edit_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
        new_text: String,
    ) -> Result<EditBlockResult, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_node_snapshot("edit_block", node_id);
        let res = (|| {
            self.require_editable_work("edit_block")?;
            let project = self.project_mut()?;
            let edit_res = edit_block_text(&mut project.work, node_id, block_index, new_text)
                .map_err(SessionError::InvalidInput)?;
            if edit_res.changed {
                self.compiled_cache.clear();
            }
            Ok(edit_res)
        })();
        if let Ok(ref edit_res) = res
            && edit_res.changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("edit_block", &sw, res, |r| {
            format!(
                "edited node {} block {block_index} (changed={})",
                node_id.0, r.changed
            )
        })
    }

    pub fn delete_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_node_snapshot("delete_block", node_id);
        let res = (|| {
            self.require_editable_work("delete_block")?;
            let project = self.project_mut()?;
            delete_block(&mut project.work, node_id, block_index)
                .map_err(SessionError::InvalidInput)?;
            remap_keep_with_next_after_delete(&mut project.volumes, node_id, &[block_index]);
            self.compiled_cache.clear();
            Ok(())
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("delete_block", &sw, res, |_| {
            format!("deleted node {} block {block_index}", node_id.0)
        })
    }

    pub fn delete_blocks(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
    ) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_node_snapshot("delete_blocks", node_id);
        let res = (|| {
            self.require_editable_work("delete_blocks")?;
            let project = self.project_mut()?;
            let n = delete_blocks(&mut project.work, node_id, block_indices)
                .map_err(SessionError::InvalidInput)?;
            remap_keep_with_next_after_delete(&mut project.volumes, node_id, block_indices);
            self.compiled_cache.clear();
            Ok(n)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("delete_blocks", &sw, res, |n| {
            format!("deleted {n} block(s) from node {}", node_id.0)
        })
    }

    pub fn replace_text(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        dry_run: bool,
        include_titles: bool,
    ) -> Result<ReplaceReport, SessionError> {
        let opts = ReplaceOptions {
            case_sensitive,
            include_titles,
            whole_word: false,
            samples: SampleWindow::default(),
        };
        self.replace_text_with(scope, find, replace, &opts, dry_run)
    }

    /// Find & Replace with every option: whole-word matching and a sample window.
    pub fn replace_text_with(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        dry_run: bool,
    ) -> Result<ReplaceReport, SessionError> {
        let sw = Stopwatch::start();
        let snap = if dry_run {
            None
        } else {
            self.capture_full_snapshot("replace_text")
        };
        let res = (|| {
            self.require_editable_work("replace_text")?;
            let project = self.project_mut()?;
            if opts.case_sensitive && find == replace {
                return Ok(ReplaceReport {
                    dry_run,
                    replacements: 0,
                    affected_nodes: Vec::new(),
                    by_node: Vec::new(),
                    samples_total: 0,
                    samples: Vec::new(),
                });
            }
            let report = replace_text(&mut project.work, scope, find, replace, opts, dry_run)
                .map_err(SessionError::InvalidInput)?;
            if !dry_run && report.replacements > 0 {
                self.compiled_cache.clear();
            }
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && r.replacements > 0
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("replace_text", &sw, res, |r| {
            format!(
                "dry_run={dry_run} replacements={} affected_nodes={}",
                r.replacements,
                r.affected_nodes.len()
            )
        })
    }

    pub fn apply_smart_typography(
        &mut self,
        scope: Option<&[NodeId]>,
        dry_run: bool,
    ) -> Result<TypographyCleanReport, SessionError> {
        self.apply_smart_typography_with(scope, dry_run, &SmartTypographyOptions::default())
    }

    /// Smart Typography with every option: a rules filter and a sample window.
    pub fn apply_smart_typography_with(
        &mut self,
        scope: Option<&[NodeId]>,
        dry_run: bool,
        opts: &SmartTypographyOptions,
    ) -> Result<TypographyCleanReport, SessionError> {
        let sw = Stopwatch::start();
        let snap = if dry_run {
            None
        } else {
            self.capture_full_snapshot("apply_smart_typography")
        };
        let res = (|| {
            self.require_editable_work("apply_smart_typography")?;
            let project = self.project_mut()?;
            let report = apply_smart_typography(&mut project.work, scope, dry_run, opts)
                .map_err(SessionError::InvalidInput)?;
            if !dry_run && (report.blocks_modified > 0 || report.titles_modified > 0) {
                self.compiled_cache.clear();
            }
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && (r.blocks_modified > 0 || r.titles_modified > 0)
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("apply_smart_typography", &sw, res, |r| {
            format!(
                "dry_run={dry_run} titles={} blocks={} substitutions={}",
                r.titles_modified, r.blocks_modified, r.substitutions
            )
        })
    }

    pub fn inspect_images(&self, volume_id: u32) -> Result<Vec<ImageDiagnostic>, SessionError> {
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        if project.is_pdf() {
            return Ok(Vec::new());
        }

        // Track whether each image renders with an inline or paired figure caption so the
        // inline height budget matches `compile_book` identically.
        let mut has_caption_by_id: HashMap<AssetId, bool> = HashMap::new();
        fn collect_captions(
            blocks: &[Block],
            overrides: &BTreeMap<AssetId, ImageSpec>,
            out: &mut HashMap<AssetId, bool>,
        ) {
            for (bi, block) in blocks.iter().enumerate() {
                match block {
                    Block::Image {
                        asset_id, caption, ..
                    } => {
                        let spec = overrides.get(asset_id);
                        let hidden = spec.is_some_and(|s| s.placement == ImagePlacement::Hidden);
                        let has_inline_cap =
                            caption.as_deref().is_some_and(|c| !c.trim().is_empty());
                        let has_ov_cap = spec
                            .and_then(|s| s.caption_override.as_deref())
                            .is_some_and(|c| !c.trim().is_empty());
                        let has_paired_cap = !hidden
                            && !has_inline_cap
                            && !has_ov_cap
                            && blocks.get(bi + 1).is_some_and(|next| {
                                matches!(next, Block::Paragraph(_))
                                    && is_short_figure_caption(&next.plain_text())
                            });
                        if has_inline_cap || has_ov_cap || has_paired_cap {
                            out.insert(asset_id.clone(), true);
                        }
                    }
                    Block::BlockQuote(inner) => collect_captions(inner, overrides, out),
                    _ => {}
                }
            }
        }
        let expanded = project
            .work
            .expand_node_ids(&vol.node_ids)
            .unwrap_or_else(|_| vol.node_ids.clone());
        for nid in expanded {
            if let Some(node) = project.work.find_node(nid) {
                collect_captions(
                    &node.blocks,
                    &project.image_overrides,
                    &mut has_caption_by_id,
                );
            }
        }

        let mut out = Vec::with_capacity(project.work.assets.len());
        for (id, asset) in &project.work.assets.items {
            let spec = project.image_overrides.get(id).cloned().unwrap_or_default();
            let block_has_caption = has_caption_by_id.get(id).copied().unwrap_or(false);
            out.push(inspect_image_with_caption(
                id,
                asset,
                &spec,
                &vol.layout,
                block_has_caption,
            ));
        }
        Ok(out)
    }

    /// Merges a partial `ImageSpecPatch` into the asset's existing print configuration
    /// and validates all bounds before committing.
    pub fn configure_image(
        &mut self,
        asset_id: AssetId,
        patch: ImageSpecPatch,
    ) -> Result<ImageSpec, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("configure_image");
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("configure_image")?;
            let project = self.project_mut()?;
            if project.work.assets.get(&asset_id).is_none()
                && project.custom_assets.get(&asset_id).is_none()
            {
                return Err(SessionError::AssetNotFound(asset_id.0));
            }
            let current = project
                .image_overrides
                .get(&asset_id)
                .cloned()
                .unwrap_or_default();
            let mut merged = current.clone();
            merged.apply_patch(patch);
            merged.validate().map_err(SessionError::InvalidInput)?;
            if merged != current {
                project.image_overrides.insert(asset_id, merged.clone());
                self.compiled_cache.clear();
                changed = true;
            }
            Ok(merged)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("configure_image", &sw, res, |_| {
            "updated image print spec".to_string()
        })
    }

    pub fn set_typography(
        &mut self,
        volume_id: u32,
        patch: TypographyPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("set_typography");
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("set_typography")?;
            {
                let project = self.project_mut()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;

                let mut next_title = vol.title.clone();
                let mut next_subtitle = vol.subtitle.clone();
                let mut next_author_line = vol.author_line.clone();
                let mut next_layout = vol.layout.clone();
                let mut next_toc = vol.toc.clone();

                if let Some(v) = patch.title {
                    let trimmed = v.trim().to_string();
                    if trimmed.is_empty() || trimmed.chars().count() > 300 {
                        return Err(SessionError::InvalidInput(
                            "volume title must be between 1 and 300 characters".into(),
                        ));
                    }
                    if trimmed.chars().any(|c| c.is_control()) {
                        return Err(SessionError::InvalidInput(
                            "volume title must not contain control characters".into(),
                        ));
                    }
                    next_title = trimmed;
                }
                if let Some(v) = patch.subtitle {
                    let cleaned = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                    if let Some(ref s) = cleaned
                        && (s.chars().count() > 500 || s.chars().any(|c| c.is_control()))
                    {
                        return Err(SessionError::InvalidInput(
                            "volume subtitle must be <= 500 non-control characters".into(),
                        ));
                    }
                    next_subtitle = cleaned;
                }
                if let Some(v) = patch.author_line {
                    let cleaned = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                    if let Some(ref s) = cleaned
                        && (s.chars().count() > 300 || s.chars().any(|c| c.is_control()))
                    {
                        return Err(SessionError::InvalidInput(
                            "volume author_line must be <= 300 non-control characters".into(),
                        ));
                    }
                    next_author_line = cleaned;
                }

                if let Some(v) = patch.trim_width_mm {
                    next_layout.trim_width_mm = v;
                }
                if let Some(v) = patch.trim_height_mm {
                    next_layout.trim_height_mm = v;
                }
                if let Some(v) = patch.margin_inner_mm {
                    next_layout.margin_inner_mm = v;
                }
                if let Some(v) = patch.margin_outer_mm {
                    next_layout.margin_outer_mm = v;
                }
                if let Some(v) = patch.margin_top_mm {
                    next_layout.margin_top_mm = v;
                }
                if let Some(v) = patch.margin_bottom_mm {
                    next_layout.margin_bottom_mm = v;
                }
                if let Some(v) = patch.font_family {
                    next_layout.font_family = v.trim().to_string();
                }
                if let Some(v) = patch.font_size_pt {
                    next_layout.font_size_pt = v;
                }
                if let Some(v) = patch.leading_pt {
                    next_layout.leading_pt = v;
                }
                if let Some(v) = patch.indent_em {
                    next_layout.indent_em = v;
                }
                if let Some(v) = patch.text_direction {
                    next_layout.text_direction = v;
                }
                if let Some(v) = patch.page_direction {
                    next_layout.page_direction = v;
                }
                if let Some(v) = patch.chapter_start {
                    next_layout.chapter_start = v;
                }
                if let Some(v) = patch.chapter_break_space_mm {
                    next_layout.chapter_break_space_mm = v;
                }
                if let Some(v) = patch.chapter_top_space_mm {
                    next_layout.chapter_top_space_mm = v;
                }
                if let Some(v) = patch.chapter_heading_style {
                    next_layout.chapter_heading_style = v;
                }
                if let Some(v) = patch.include_title_page {
                    next_layout.include_title_page = v;
                }
                if let Some(v) = patch.justify {
                    next_layout.justify = v;
                }
                if let Some(v) = patch.hyphenate {
                    next_layout.hyphenate = v;
                }
                if let Some(v) = patch.widow_orphan_control {
                    next_layout.widow_orphan_control = v;
                }
                if let Some(v) = patch.running_headers {
                    next_layout.running_headers = v;
                }
                if let Some(v) = patch.folio_position {
                    next_layout.folio_position = v;
                }
                if let Some(v) = patch.include_toc {
                    next_toc.enabled = v;
                }
                if let Some(tp) = patch.toc {
                    if let Some(e) = tp.enabled {
                        next_toc.enabled = e;
                    }
                    if let Some(t) = tp.title {
                        next_toc.title = t;
                    }
                    if let Some(s) = tp.style {
                        next_toc.style = s;
                    }
                    if let Some(d) = tp.depth {
                        next_toc.depth = d;
                    }
                }
                if let Some(v) = patch.scene_break_glyph {
                    next_layout.scene_break_glyph = v;
                }
                if let Some(v) = patch.scene_break_asset {
                    next_layout.scene_break_asset = v;
                }
                if let Some(v) = patch.scene_break_height_mm {
                    next_layout.scene_break_height_mm = v;
                }
                if let Some(v) = patch.title_page_asset {
                    next_layout.title_page_asset = v;
                }
                for (nid, maybe_asset) in patch.divider_page_assets {
                    if project.work.find_node(nid).is_none() {
                        return Err(SessionError::NodeNotFound(nid.0));
                    }
                    match maybe_asset {
                        Some(aid) => {
                            next_layout.divider_page_assets.insert(nid, aid);
                        }
                        None => {
                            next_layout.divider_page_assets.remove(&nid);
                        }
                    }
                }
                if let Some(v) = patch.include_end_page {
                    next_layout.include_end_page = v;
                }
                if let Some(v) = patch.end_page_title {
                    next_layout.end_page_title =
                        v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                }
                if let Some(v) = patch.end_page_subtitle {
                    next_layout.end_page_subtitle =
                        v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                }
                if let Some(v) = patch.end_page_asset {
                    next_layout.end_page_asset = v;
                }
                if let Some(mut v) = patch.drop_cap {
                    v.normalize_keys();
                    if let DropCapStyle::Typographic {
                        ref mut font_family,
                        ..
                    } = v
                        && let Some(f) = font_family.as_mut()
                    {
                        let trimmed = f.trim().to_string();
                        if trimmed.is_empty() {
                            *font_family = None;
                        } else {
                            *f = trimmed;
                        }
                    }
                    next_layout.drop_cap = v;
                }
                if patch.clear_chapter_overrides == Some(true) {
                    next_layout.chapter_overrides.clear();
                }
                for (nid, maybe_ov) in patch.chapter_overrides {
                    if project.work.find_node(nid).is_none() {
                        return Err(SessionError::NodeNotFound(nid.0));
                    }
                    match maybe_ov {
                        Some(ov_patch) => {
                            let mut merged = next_layout
                                .chapter_overrides
                                .get(&nid)
                                .cloned()
                                .unwrap_or_default();
                            if let Some(ld) = ov_patch.leading_delta_pt {
                                merged.leading_delta_pt = ld;
                            }
                            if let Some(tr) = ov_patch.tracking_em {
                                merged.tracking_em = tr;
                            }
                            if let Some(dc) = ov_patch.drop_cap_asset {
                                merged.drop_cap_asset = dc;
                            }
                            let is_noop = merged.leading_delta_pt.abs() < 1e-9
                                && merged.tracking_em.abs() < 1e-9
                                && merged.drop_cap_asset.is_none();
                            if is_noop {
                                next_layout.chapter_overrides.remove(&nid);
                            } else {
                                next_layout.chapter_overrides.insert(nid, merged);
                            }
                        }
                        None => {
                            next_layout.chapter_overrides.remove(&nid);
                        }
                    }
                }
                for (nid, maybe_indices) in patch.keep_with_next_blocks {
                    let Some(node) = project.work.find_node(nid) else {
                        return Err(SessionError::NodeNotFound(nid.0));
                    };
                    match maybe_indices {
                        Some(indices) if !indices.is_empty() => {
                            let mut set = BTreeSet::new();
                            for idx in indices {
                                let Some(blk) = node.blocks.get(idx) else {
                                    return Err(SessionError::InvalidInput(format!(
                                        "keep_with_next block index {idx} out of bounds for node {} (len {})",
                                        nid.0,
                                        node.blocks.len()
                                    )));
                                };
                                if !matches!(
                                    blk,
                                    Block::Paragraph(_)
                                        | Block::Heading { .. }
                                        | Block::SceneBreak
                                        | Block::Image { .. }
                                ) {
                                    return Err(SessionError::InvalidInput(format!(
                                        "keep_with_next block index {idx} on node {} must be a paragraph, heading, scene break, or image",
                                        nid.0
                                    )));
                                }
                                set.insert(idx);
                            }
                            next_layout.keep_with_next_blocks.insert(nid, set);
                        }
                        _ => {
                            next_layout.keep_with_next_blocks.remove(&nid);
                        }
                    }
                }

                // Validate candidate settings strictly BEFORE mutating live volume.
                next_toc.validate().map_err(SessionError::InvalidInput)?;
                next_layout
                    .validate(Some(&project.work.assets), Some(&project.custom_assets))
                    .map_err(SessionError::InvalidInput)?;

                let vol_mut = project
                    .volume_mut(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let imp_dir_sync = patch.page_direction.is_some()
                    && vol_mut.imposition.page_direction != next_layout.page_direction;
                if vol_mut.title != next_title
                    || vol_mut.subtitle != next_subtitle
                    || vol_mut.author_line != next_author_line
                    || vol_mut.layout != next_layout
                    || vol_mut.toc != next_toc
                    || imp_dir_sync
                {
                    if patch.page_direction.is_some() {
                        vol_mut.imposition.page_direction = next_layout.page_direction;
                    }
                    vol_mut.title = next_title;
                    vol_mut.subtitle = next_subtitle;
                    vol_mut.author_line = next_author_line;
                    vol_mut.layout = next_layout;
                    vol_mut.toc = next_toc;
                    changed = true;
                }
            }

            if changed {
                self.compiled_cache.remove(&volume_id);
            }
            self.get_volume_settings(volume_id)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_typography", &sw, res, |v| {
            format!(
                "vol={} size={}pt leading={}pt",
                v.volume_id, v.layout.font_size_pt, v.layout.leading_pt
            )
        })
    }

    pub fn set_imposition(
        &mut self,
        volume_id: u32,
        patch: ImpositionPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let snap = self.capture_meta_snapshot("set_imposition");
        let mut changed = false;
        let mut invalidate_pdf = false;
        let res = (|| {
            let mut updated_imposition: Option<(ImpositionSpec, f64)> = None;
            let compiled_total_pages = self
                .project
                .as_ref()
                .and_then(|p| p.pdf_source.as_ref().map(|i| i.page_count))
                .or_else(|| {
                    self.compiled_cache
                        .get(&volume_id)
                        .map(|c| c.diagnostics.total_pages)
                });
            {
                let project = self.project_mut()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let mut next_imp = vol.imposition.clone();
                let mut next_caliper = vol.paper_caliper_mm;

                if let Some(v) = patch.sheet_width_mm {
                    next_imp.sheet_width_mm = v;
                }
                if let Some(v) = patch.sheet_height_mm {
                    next_imp.sheet_height_mm = v;
                }
                if let Some(v) = patch.format {
                    next_imp.format = v;
                }
                if let Some(v) = patch.sheets_per_signature {
                    next_imp.sheets_per_signature = v;
                }
                if let Some(v) = patch.balance_signatures {
                    next_imp.balance_signatures = v;
                }
                if let Some(v) = patch.uniform_signatures {
                    next_imp.uniform_signatures = v;
                }
                if let Some(v) = patch.custom_signatures {
                    next_imp.custom_signatures = v;
                }
                if let Some(v) = patch.flip_edge {
                    next_imp.flip_edge = v;
                }
                if let Some(v) = patch.duplex_mode {
                    next_imp.duplex_mode = v;
                }
                if let Some(v) = patch.reverse_manual_backs {
                    next_imp.reverse_manual_backs = v;
                }
                if let Some(v) = patch.creep_mm {
                    next_imp.creep_mm = v;
                }
                if let Some(v) = patch.back_offset_x_mm {
                    next_imp.back_offset_x_mm = v;
                }
                if let Some(v) = patch.back_offset_y_mm {
                    next_imp.back_offset_y_mm = v;
                }
                if let Some(v) = patch.sheet_margin_mm {
                    next_imp.sheet_margin_mm = v;
                }
                if let Some(v) = patch.scaling_mode {
                    next_imp.scaling_mode = v;
                }
                if let Some(v) = patch.page_positioning {
                    next_imp.page_positioning = v;
                }
                if let Some(v) = patch.fold_marks {
                    next_imp.fold_marks = v;
                }
                if let Some(v) = patch.trim_marks {
                    next_imp.trim_marks = v;
                }
                if let Some(v) = patch.collation_marks {
                    next_imp.collation_marks = v;
                }
                if let Some(v) = patch.spine_bounds_marks {
                    next_imp.spine_bounds_marks = v;
                }
                if let Some(v) = patch.mark_tone {
                    next_imp.mark_tone = v;
                }
                if let Some(v) = patch.mark_line_style {
                    next_imp.mark_line_style = v;
                }
                if let Some(sm) = patch.sewing_marks {
                    if let Some(m) = sm.mode {
                        next_imp.sewing_marks.mode = m;
                    }
                    if let Some(s) = sm.stations {
                        next_imp.sewing_marks.stations = s;
                    }
                    if let Some(mm) = sm.margin_mm {
                        next_imp.sewing_marks.margin_mm = mm;
                    }
                    if let Some(tw) = sm.tape_width_mm {
                        next_imp.sewing_marks.tape_width_mm = tw;
                    }
                    if let Some(st) = sm.style {
                        next_imp.sewing_marks.style = st;
                    }
                }
                if let Some(v) = patch.page_direction {
                    next_imp.page_direction = v;
                }
                if let Some(v) = patch.blank_placement {
                    next_imp.blank_placement = v;
                }
                if let Some(v) = patch.front_flyleaves {
                    next_imp.front_flyleaves = v;
                }
                if let Some(v) = patch.back_flyleaves {
                    next_imp.back_flyleaves = v;
                }
                if let Some(v) = patch.page_range {
                    next_imp.page_range = v.and_then(|s| {
                        let t = s.trim().to_string();
                        (!t.is_empty()).then_some(t)
                    });
                }
                if let Some(v) = patch.source_rotation {
                    next_imp.source_rotation = v;
                }
                if let Some(v) = patch.paper_caliper_mm {
                    if !v.is_finite() || !(0.04..=0.4).contains(&v) {
                        return Err(SessionError::InvalidInput(format!(
                            "paper_caliper_mm must be between 0.04 and 0.4 mm (got {v})"
                        )));
                    }
                    next_caliper = v;
                }

                next_imp.validate().map_err(SessionError::InvalidInput)?;
                if let (Some(raw_range), Some(total_pages)) =
                    (next_imp.page_range.as_deref(), compiled_total_pages)
                {
                    parse_page_range(raw_range, total_pages).map_err(SessionError::InvalidInput)?;
                }

                let is_pdf = project.is_pdf();
                let vol_mut = project
                    .volume_mut(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let layout_dir_sync = patch.page_direction.is_some()
                    && vol_mut.layout.page_direction != next_imp.page_direction;
                if vol_mut.imposition != next_imp
                    || (vol_mut.paper_caliper_mm - next_caliper).abs() > 1e-9
                    || layout_dir_sync
                {
                    if patch.page_direction.is_some() {
                        vol_mut.layout.page_direction = next_imp.page_direction;
                    }
                    vol_mut.imposition = next_imp.clone();
                    vol_mut.paper_caliper_mm = next_caliper;
                    changed = true;
                    invalidate_pdf = layout_dir_sync && !is_pdf;
                    updated_imposition = Some((next_imp, next_caliper));
                }
            }

            if changed {
                if invalidate_pdf {
                    self.compiled_cache.remove(&volume_id);
                } else if let (Some(cached), Some((imp, caliper))) =
                    (self.compiled_cache.get_mut(&volume_id), updated_imposition)
                    && let Some(project) = self.project.as_ref()
                    && let Some(vol) = project.volume(volume_id)
                {
                    refresh_imposition_diagnostics(
                        &mut cached.diagnostics,
                        &vol.layout,
                        project.pdf_source.as_ref(),
                        &imp,
                        caliper,
                    );
                }
            }
            self.get_volume_settings(volume_id)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_imposition", &sw, res, |v| {
            format!(
                "vol={} sig_sheets={} creep={}mm",
                v.volume_id, v.imposition.sheets_per_signature, v.imposition.creep_mm
            )
        })
    }

    /// Explicit, reversible helper that applies subtle per-chapter `leading_delta_pt` / `tracking_em`
    /// overrides strictly to chapters flagged with 1–4 line trailing pages, re-compiles to verify
    /// exact impact, keeps ONLY overrides that actually resolved their chapter, and leaves live
    /// state completely untouched on `dry_run = true` or compile error.
    pub fn nudge_trailing_pages(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
    ) -> Result<NudgeReport, SessionError> {
        let sw = Stopwatch::start();
        let snap = if dry_run {
            None
        } else {
            self.capture_meta_snapshot("nudge_trailing_pages")
        };
        let mut committed_any = false;
        let res = (|| {
            self.require_editable_work("nudge_trailing_pages")?;
            if !max_leading_delta_pt.is_finite() || !(0.0..=3.0).contains(&max_leading_delta_pt) {
                return Err(SessionError::InvalidInput(format!(
                    "max_leading_delta_pt must be between 0.0 and 3.0 (got {max_leading_delta_pt})"
                )));
            }
            if !max_tracking_em.is_finite() || !(0.0..=0.05).contains(&max_tracking_em) {
                return Err(SessionError::InvalidInput(format!(
                    "max_tracking_em must be between 0.0 and 0.05 (got {max_tracking_em})"
                )));
            }
            let before = self.compile_and_inspect(volume_id)?;
            let is_same_page = self
                .project()?
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?
                .layout
                .chapter_start
                == ChapterStart::SamePage;

            let max_lead = max_leading_delta_pt.abs().clamp(0.0, 1.2);
            let max_track = max_tracking_em.abs().clamp(0.0, 0.025);

            // Look up chapter page lengths so long chapters receive a proportionally gentler nudge.
            let pages_by_chapter: BTreeMap<NodeId, usize> = before
                .chapters
                .iter()
                .map(|c| (c.node_id, c.end_page.saturating_sub(c.start_page) + 1))
                .collect();

            let mut planned: Vec<(NodeId, String, usize, f64, f64)> = Vec::new();
            if max_lead > 1e-6 || max_track > 1e-6 {
                for stp in &before.short_trailing_pages {
                    let ch_pages = pages_by_chapter
                        .get(&stp.node_id)
                        .copied()
                        .unwrap_or(4)
                        .max(2) as f64;
                    let raw_lead = (stp.trailing_lines as f64 * 0.65) / ch_pages;
                    let (lead_delta, frac) = if max_lead > 1e-6 {
                        let min_lead = 0.12_f64.min(max_lead);
                        let needed_lead = raw_lead.clamp(min_lead, max_lead);
                        let f = (needed_lead / max_lead).clamp(0.25, 1.0);
                        (-((needed_lead * 100.0).round() / 100.0), f)
                    } else {
                        (0.0, (raw_lead / 0.5).clamp(0.25, 1.0))
                    };
                    let track_delta = -((max_track * frac * 10000.0).round() / 10000.0);
                    if lead_delta.abs() > 1e-6 || track_delta.abs() > 1e-6 {
                        planned.push((
                            stp.node_id,
                            stp.title.clone(),
                            stp.trailing_lines,
                            lead_delta,
                            track_delta,
                        ));
                    }
                }
            }

            if planned.is_empty() {
                return Ok(NudgeReport {
                    dry_run,
                    volume_id,
                    before_pages: before.total_pages,
                    after_pages: before.total_pages,
                    before_short_trailing: before.short_trailing_pages.len(),
                    after_short_trailing: before.short_trailing_pages.len(),
                    before_sheets: before.signature_plan.total_sheets,
                    after_sheets: before.signature_plan.total_sheets,
                    actions: Vec::new(),
                    warnings: Vec::new(),
                });
            }

            let compiled_candidate = {
                let project = self.project()?;
                let mut candidate_vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?
                    .clone();
                for &(nid, _, _, ld, td) in &planned {
                    let entry = candidate_vol
                        .layout
                        .chapter_overrides
                        .entry(nid)
                        .or_default();
                    entry.leading_delta_pt = ld;
                    entry.tracking_em = td;
                }
                let (_, _, max_actual_pages_override) = self.effective_compile_limits();
                compile_book_with_library_limits(
                    &project.work,
                    &candidate_vol,
                    &self.fonts,
                    &self.library,
                    &project.custom_assets,
                    &project.image_overrides,
                    &candidate_vol.imposition,
                    self.memory_profile,
                    max_actual_pages_override,
                    &project.containers_continued_in(volume_id),
                )?
            };

            let after_pass1 = compiled_candidate.diagnostics.clone();
            let remaining_ids: std::collections::HashSet<NodeId> = after_pass1
                .short_trailing_pages
                .iter()
                .map(|s| s.node_id)
                .collect();

            let mut actions: Vec<NudgeAction> = planned
                .iter()
                .map(|(nid, title, lines, ld, td)| NudgeAction {
                    node_id: *nid,
                    title: title.clone(),
                    before_trailing_lines: *lines,
                    leading_delta_pt: *ld,
                    tracking_em: *td,
                    resolved: !remaining_ids.contains(nid),
                })
                .collect();

            let mut warnings = Vec::new();
            // Under `chapter_start = same_page`, tightening earlier chapters reflows downstream chapters
            // and can create as many new short pages as it removes. Guard against non-improving churn.
            let same_page_no_net_gain = is_same_page
                && after_pass1.short_trailing_pages.len() >= before.short_trailing_pages.len();
            if same_page_no_net_gain {
                warnings.push(format!(
                    "chapter_start is 'same_page' and nudging did not reduce total short trailing pages ({} -> {}); skipped committing overrides to avoid reshuffling downstream chapters",
                    before.short_trailing_pages.len(),
                    after_pass1.short_trailing_pages.len()
                ));
                for act in &mut actions {
                    act.resolved = false;
                }
            }

            let resolved_actions: Vec<&NudgeAction> =
                actions.iter().filter(|a| a.resolved).collect();
            let had_unresolved = resolved_actions.len() < actions.len();

            // Commit ONLY overrides that actually resolved a short trailing page (never leave useless no-op overrides).
            let final_after = if !dry_run {
                if !resolved_actions.is_empty() {
                    let project = self.project_mut()?;
                    let vol = project
                        .volume_mut(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    for act in &resolved_actions {
                        let entry = vol.layout.chapter_overrides.entry(act.node_id).or_default();
                        entry.leading_delta_pt = act.leading_delta_pt;
                        entry.tracking_em = act.tracking_em;
                    }
                    committed_any = true;
                    if had_unresolved {
                        self.compiled_cache.remove(&volume_id);
                        self.compile_and_inspect(volume_id)?
                    } else {
                        self.compiled_cache.insert(volume_id, compiled_candidate);
                        after_pass1
                    }
                } else {
                    before.clone()
                }
            } else if same_page_no_net_gain {
                before.clone()
            } else {
                after_pass1
            };

            Ok(NudgeReport {
                dry_run,
                volume_id,
                before_pages: before.total_pages,
                after_pages: final_after.total_pages,
                before_short_trailing: before.short_trailing_pages.len(),
                after_short_trailing: final_after.short_trailing_pages.len(),
                before_sheets: before.signature_plan.total_sheets,
                after_sheets: final_after.signature_plan.total_sheets,
                actions,
                warnings,
            })
        })();
        if res.is_ok()
            && !dry_run
            && committed_any
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("nudge_trailing_pages", &sw, res, |r| {
            format!(
                "vol={volume_id} dry_run={dry_run} pages={}->{} short={}->{}",
                r.before_pages, r.after_pages, r.before_short_trailing, r.after_short_trailing
            )
        })
    }

    /// Fast single-chapter preview (default 1st chapter of `volume_id`, up to `max_pages` pages)
    /// rendered with the active volume's exact layout settings for rapid visual iteration.
    pub fn preview_chapter(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        format: PreviewFormat,
    ) -> Result<ChapterPreview, SessionError> {
        self.preview_chapter_window(volume_id, node_id, max_pages, 0, false, format)
    }

    /// Sliding-window single-chapter preview starting at 0-based `page_offset`.
    /// When `allow_unassigned` is `true`, excluded/boilerplate chapters can also be previewed
    /// using `volume_id`'s typography settings.
    pub fn preview_chapter_window(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        format: PreviewFormat,
    ) -> Result<ChapterPreview, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("preview_chapter")?;
            if !(1..=20).contains(&max_pages) {
                return Err(SessionError::InvalidInput(format!(
                    "max_pages must be between 1 and 20 (got {max_pages})"
                )));
            }
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let vol_expanded = project
                .work
                .expand_node_ids(&vol.node_ids)
                .map_err(SessionError::InvalidInput)?;
            let container = node_id.and_then(|id| {
                project
                    .work
                    .find_node(id)
                    .filter(|n| !n.children.is_empty() && n.blocks.is_empty())
                    .map(|n| (id, n))
            });
            // A container continued from an earlier book prints no divider here (compile
            // suppresses it), so its first chapter in this book is previewed instead.
            let mut continued_leaf = None;
            if let Some((id, raw_node)) = container {
                let expanded = project
                    .work
                    .expand_node_ids(&[id])
                    .map_err(SessionError::InvalidInput)?;
                if project.containers_continued_in(volume_id).contains(&id) {
                    continued_leaf = expanded
                        .iter()
                        .copied()
                        .find(|leaf| vol_expanded.contains(leaf));
                }
                if continued_leaf.is_none() {
                    if !allow_unassigned && !expanded.iter().any(|leaf| vol_expanded.contains(leaf))
                    {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not assigned to physical volume {volume_id}",
                            id.0
                        )));
                    }
                    let preview = preview_divider_page_with_profile(
                        &project.work,
                        vol,
                        raw_node,
                        &self.fonts,
                        &self.library,
                        &project.custom_assets,
                        &project.image_overrides,
                        format,
                        self.memory_profile,
                    )?;
                    return Ok(preview);
                }
            }
            let target_id = match continued_leaf.or(node_id) {
                Some(id) => {
                    let expanded = project
                        .work
                        .expand_node_ids(&[id])
                        .map_err(SessionError::InvalidInput)?;
                    let first = *expanded.first().ok_or(SessionError::NodeNotFound(id.0))?;
                    if !allow_unassigned && !vol_expanded.contains(&first) {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not assigned to physical volume {volume_id}",
                            id.0
                        )));
                    }
                    first
                }
                None => *vol_expanded
                    .first()
                    .ok_or(SessionError::EmptyVolume(volume_id))?,
            };
            let node = project
                .work
                .find_node(target_id)
                .ok_or(SessionError::NodeNotFound(target_id.0))?;

            let preview = preview_chapter_window_with_profile(
                &project.work,
                vol,
                node,
                &self.fonts,
                &self.library,
                &project.custom_assets,
                &project.image_overrides,
                max_pages,
                page_offset,
                format,
                self.memory_profile,
            )?;
            Ok(preview)
        })();
        self.record_result("preview_chapter", &sw, res, |p| {
            format!(
                "vol={volume_id} node={} offset={} format={:?} pages={}/{}",
                p.node_id.0, p.page_offset, p.format, p.rendered_pages, p.total_chapter_pages
            )
        })
    }

    pub fn compile_and_inspect(&mut self, volume_id: u32) -> Result<BookDiagnostics, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let (max_words, max_pages, max_actual_pages_override) = self.effective_compile_limits();
            let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;

            vol.imposition
                .validate()
                .map_err(SessionError::InvalidInput)?;

            if project.is_pdf() {
                let pdf_info = project.pdf_source.as_ref().ok_or_else(|| {
                    SessionError::InvalidInput("missing pdf_source metadata".into())
                })?;
                return Ok(analyze_pdf_document(
                    pdf_info,
                    vol,
                    &vol.imposition,
                    &project.work.import_warnings,
                ));
            }

            vol.layout
                .validate(Some(&project.work.assets), Some(&project.custom_assets))
                .map_err(SessionError::InvalidInput)?;
            vol.toc.validate().map_err(SessionError::InvalidInput)?;

            // Pre-compile memory/size guardrail using the exact same volume estimator as `inspect_structure`
            // so compiling an unsplit 2.7M-word webnovel or pathological trim/font returns an actionable error.
            let (total_words, est_pages_rounded, _, _) =
                estimate_volume_metrics(&project.work, vol, 1.0);
            if total_words > max_words || est_pages_rounded > max_pages {
                return Err(SessionError::VolumeTooLarge {
                    volume_id,
                    words: total_words,
                    estimated_pages: est_pages_rounded,
                    max_words,
                    max_pages,
                });
            }

            if self.memory_profile == MemoryProfile::LowMemory {
                // Keep at most the active volume's compiled PDF in memory under LowMemory mode.
                self.compiled_cache.clear();
            }

            let mut compiled = compile_book_with_library_limits(
                &project.work,
                vol,
                &self.fonts,
                &self.library,
                &project.custom_assets,
                &project.image_overrides,
                &vol.imposition,
                self.memory_profile,
                max_actual_pages_override,
                &project.containers_continued_in(volume_id),
            )?;

            let unassigned = unassigned_non_boilerplate_nodes(project);
            if !unassigned.is_empty() {
                let sample: Vec<String> = unassigned.iter().take(5).map(u32::to_string).collect();
                compiled.diagnostics.push_warning(
                    WarningCode::General,
                    format!(
                        "{} non-boilerplate chapter(s) are not assigned to any physical volume (e.g. node_id: {})",
                        unassigned.len(),
                        sample.join(", ")
                    ),
                );
            }

            let diag = compiled.diagnostics.clone();
            self.compiled_cache.insert(volume_id, compiled);
            Ok(diag)
        })();
        self.record_result("compile_book", &sw, res, |d| {
            format!(
                "vol={volume_id} pages={} sheets={} blank_versos={} short_trailing={} widows={}",
                d.total_pages,
                d.signature_plan.total_sheets,
                d.blank_verso_pages.len(),
                d.short_trailing_pages.len(),
                d.widows_and_orphans.len()
            )
        })
    }

    pub fn compiled_pdf(&self, volume_id: u32) -> Option<&[u8]> {
        if let Some(project) = self.project.as_ref()
            && project.is_pdf()
        {
            return project.volume(volume_id).and(project.source_pdf.as_deref());
        }
        self.compiled_cache
            .get(&volume_id)
            .map(|c| c.pdf_bytes.as_slice())
    }

    pub fn impose_volume(&mut self, volume_id: u32) -> Result<ImposedResult, SessionError> {
        self.impose_volume_signature(volume_id, None)
    }

    pub fn impose_volume_signature(
        &mut self,
        volume_id: u32,
        signature_index: Option<usize>,
    ) -> Result<ImposedResult, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let is_pdf = self.project()?.is_pdf();
            if is_pdf {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let imp_spec = vol.imposition.clone();
                imp_spec.validate().map_err(SessionError::InvalidInput)?;
                let raw_pdf = project
                    .source_pdf
                    .as_deref()
                    .ok_or_else(|| SessionError::InvalidInput("missing source PDF bytes".into()))?;
                return Ok(impose_pdf_with_options(
                    raw_pdf,
                    &imp_spec,
                    signature_index,
                )?);
            }

            if !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, margin_inner_mm) = {
                let vol = self
                    .project()?
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                (
                    engine_imposition(&vol.imposition, false),
                    vol.layout.margin_inner_mm,
                )
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;
            let raw_pdf = &self
                .compiled_cache
                .get(&volume_id)
                .ok_or_else(|| SessionError::InvalidInput("missing compiled book in cache".into()))?
                .pdf_bytes;

            let mut imposed = impose_pdf_with_options(raw_pdf, &imp_spec, signature_index)?;
            if imp_spec.creep_mm > 0.0 && imp_spec.creep_mm >= margin_inner_mm - 2.0 {
                imposed.warnings.push(format!(
                    "creep_mm ({:.1} mm) approaches or exceeds margin_inner_mm ({:.1} mm); innermost sheets are clipped at the spine fold and text near the gutter may clip",
                    imp_spec.creep_mm, margin_inner_mm
                ));
            }
            Ok(imposed)
        })();
        self.record_result("impose_pdf", &sw, res, |r| {
            format!(
                "vol={volume_id} sig={:?} sides={} sheets={} bytes={}",
                signature_index,
                r.output_pdf_pages,
                r.plan.total_sheets,
                r.pdf_bytes.len()
            )
        })
    }

    pub fn generate_calibration_sheet(
        &mut self,
        volume_id: Option<u32>,
    ) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let spec = match (&self.project, volume_id) {
                (Some(p), Some(vid)) => p
                    .volume(vid)
                    .ok_or(SessionError::VolumeNotFound(vid))?
                    .imposition
                    .clone(),
                (None, Some(vid)) => return Err(SessionError::VolumeNotFound(vid)),
                (Some(p), None) => p
                    .volumes
                    .first()
                    .map(|v| v.imposition.clone())
                    .unwrap_or_default(),
                (None, None) => Default::default(),
            };
            spec.validate().map_err(SessionError::InvalidInput)?;
            Ok(generate_calibration_sheet_pdf(&spec)?)
        })();
        self.record_result("generate_calibration_sheet", &sw, res, |b| {
            format!("generated {} bytes (2 pages)", b.len())
        })
    }

    /// Exports every individual signature of `volume_id` as separate zero-padded PDF files
    /// bundled into a single uncompressed (Stored) ZIP archive for one-click batch printing.
    pub fn export_all_signatures_zip(
        &mut self,
        volume_id: u32,
    ) -> Result<(Vec<u8>, usize), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let is_pdf = self.project()?.is_pdf();
            if !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, title_slug) = {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let slug = ascii_slug(&vol.title);
                (engine_imposition(&vol.imposition, is_pdf), slug)
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;

            let loaded = {
                let raw_pdf: &[u8] = if is_pdf {
                    self.project()?.source_pdf.as_deref().ok_or_else(|| {
                        SessionError::InvalidInput("missing source PDF bytes".into())
                    })?
                } else {
                    self.compiled_cache
                        .get(&volume_id)
                        .ok_or_else(|| {
                            SessionError::InvalidInput("missing compiled book in cache".into())
                        })?
                        .pdf_bytes
                        .as_slice()
                };
                load_pdf_for_imposition(raw_pdf)?
            };

            let plan = plan_signatures_for_document(loaded.page_count(), &imp_spec);
            let num_sigs = plan.sheets_per_sig.len().max(1);
            let pad_w = num_sigs.to_string().len().max(2);
            let sheet_tag = sheet_size_slug(&imp_spec);

            let mut cursor = Cursor::new(Vec::new());
            {
                let mut writer = ZipWriter::new(&mut cursor);
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                for sig in 1..=num_sigs {
                    let imposed = impose_loaded_pdf_with_options(&loaded, &imp_spec, Some(sig))?;
                    let fname = format!(
                        "{title_slug}-vol{volume_id}-sig-{sig:0pad_w$}-of-{num_sigs:0pad_w$}-{sheet_tag}.pdf"
                    );
                    writer
                        .start_file(fname, opts)
                        .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
                    writer
                        .write_all(&imposed.pdf_bytes)
                        .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
                }
                writer
                    .finish()
                    .map_err(|e| SessionError::InvalidInput(format!("zip finalize error: {e}")))?;
            }
            Ok((cursor.into_inner(), num_sigs))
        })();
        self.record_result("export_all_signatures_zip", &sw, res, |(b, n)| {
            format!("vol={volume_id} sigs={n} bytes={}", b.len())
        })
    }

    /// Exports a fast 1-page (trim-size) or 1-sheet (imposed 1:1 on the configured print sheet)
    /// test-print PDF for checking font size, margins, and paper feel without printing a full book.
    ///
    /// Mode rules:
    /// - When `node_id` is `Some(nid)`, `page_1based` is explicitly interpreted as a 1-based page
    ///   within that chapter (works for both included and excluded chapters, never silently
    ///   redirected to the compiled volume cache).
    /// - When `node_id` is `None` and the project is a PDF or `volume_id` is compiled,
    ///   `page_1based` is a 1-based page of the volume/PDF.
    /// - When `imposed_sheet` is `true`, pages are aligned to the sheet boundary
    ///   `((page - 1) / pages_per_sheet) * pages_per_sheet + 1` so recto/verso margin parity is
    ///   preserved across Folio (4 pp), Quarto (8 pp), Octavo (16 pp), and Sextodecimo (32 pp).
    pub fn export_test_print_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if page_1based == 0 {
                return Err(SessionError::InvalidInput(
                    "test print page number must be >= 1".into(),
                ));
            }
            let is_pdf = self.project()?.is_pdf();
            if is_pdf && node_id.is_some() {
                return Err(SessionError::InvalidInput(
                    "node_id cannot be specified for PDF-imported projects".into(),
                ));
            }
            let (imp_spec, real_max_sheets) = {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let imp = engine_imposition(&vol.imposition, is_pdf);
                let real_max = self
                    .compiled_cache
                    .get(&volume_id)
                    .map(|c| c.diagnostics.signature_plan.sheets_per_sig.clone())
                    .or_else(|| {
                        project.pdf_source.as_ref().map(|p| {
                            plan_signatures_for_document(p.page_count, &imp).sheets_per_sig
                        })
                    })
                    .and_then(|sigs| sigs.into_iter().max())
                    .unwrap_or_else(|| {
                        imp.custom_signatures
                            .as_ref()
                            .and_then(|c| c.iter().copied().max())
                            .unwrap_or(imp.sheets_per_signature)
                    })
                    .max(1);
                (imp, real_max)
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;

            // Scale creep for the single-sheet test print so its nested bifolia match the
            // outer sheet of the real signature instead of absorbing the full book's creep.
            let layers = imp_spec.format.spine_fold_layers();
            let real_bifolia = real_max_sheets * layers;
            let mut test_imp = imp_spec.clone();
            test_imp.sheets_per_signature = 1;
            test_imp.creep_mm = if layers > 1 && real_bifolia > 1 {
                imp_spec.creep_mm * (layers - 1) as f64 / (real_bifolia - 1) as f64
            } else {
                0.0
            };
            test_imp.balance_signatures = false;
            test_imp.uniform_signatures = false;
            test_imp.custom_signatures = None;
            test_imp.front_flyleaves = 0;
            test_imp.back_flyleaves = 0;
            test_imp.page_range = None;

            let pps = test_imp.format.pages_per_sheet();

            // Explicit `node_id` ALWAYS renders that chapter directly (even if the volume is
            // compiled), preventing excluded-chapter test prints from exporting the wrong page.
            if node_id.is_none() && (is_pdf || self.compiled_cache.contains_key(&volume_id)) {
                let raw_pdf: &[u8] = if is_pdf {
                    self.project()?.source_pdf.as_deref().ok_or_else(|| {
                        SessionError::InvalidInput("missing source PDF bytes".into())
                    })?
                } else {
                    self.compiled_cache
                        .get(&volume_id)
                        .ok_or_else(|| {
                            SessionError::InvalidInput("missing compiled book in cache".into())
                        })?
                        .pdf_bytes
                        .as_slice()
                };
                let total = inspect_pdf(raw_pdf, None)?.info.page_count;
                if page_1based > total {
                    return Err(SessionError::InvalidInput(format!(
                        "page {page_1based} is out of bounds for volume {volume_id} ({total} page(s))"
                    )));
                }
                if !imposed_sheet {
                    return Ok(extract_pdf_pages(raw_pdf, &[page_1based])?);
                }
                // Align to sheet boundary so odd pages always land on recto and even pages on verso.
                let sheet_start = ((page_1based - 1) / pps) * pps + 1;
                let end = sheet_start.saturating_add(pps - 1).min(total);
                let pages: Vec<usize> = (sheet_start..=end).collect();
                let subset = extract_pdf_pages(raw_pdf, &pages)?;
                return Ok(impose_pdf_with_options(&subset, &test_imp, None)?.pdf_bytes);
            }

            // Explicit chapter or uncompiled EPUB: typeset ONLY the parity-aligned chapter window.
            let (start_page, sample_count) = if imposed_sheet {
                (((page_1based - 1) / pps) * pps + 1, pps)
            } else {
                (page_1based, 1)
            };
            let preview = self.preview_chapter_window(
                volume_id,
                node_id,
                sample_count,
                start_page.saturating_sub(1),
                true,
                PreviewFormat::Pdf,
            )?;
            if page_1based > preview.total_chapter_pages {
                return Err(SessionError::InvalidInput(format!(
                    "page {page_1based} is out of bounds for chapter {} ({} page(s))",
                    preview.node_id.0, preview.total_chapter_pages
                )));
            }
            let preview_pdf = preview.pdf_bytes.ok_or_else(|| {
                SessionError::InvalidInput("preview did not produce PDF bytes".into())
            })?;
            if !imposed_sheet {
                Ok(preview_pdf)
            } else {
                Ok(impose_pdf_with_options(&preview_pdf, &test_imp, None)?.pdf_bytes)
            }
        })();
        self.record_result("export_test_print_pdf", &sw, res, |b| {
            format!(
                "vol={volume_id} node={node_id:?} page={page_1based} imposed_sheet={imposed_sheet} bytes={}",
                b.len()
            )
        })
    }
}

/// The imposition spec handed to the engine. `source_rotation` turns imported PDF pages only;
/// EPUB pages are typeset upright, so their value is ignored rather than rejected.
fn engine_imposition(spec: &ImpositionSpec, is_pdf: bool) -> ImpositionSpec {
    let mut spec = spec.clone();
    if !is_pdf {
        spec.source_rotation = SourceRotation::None;
    }
    spec
}

fn ascii_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-').to_string();
    if trimmed.is_empty() {
        "quire".to_string()
    } else {
        trimmed
    }
}

fn remap_keep_with_next_after_delete(
    volumes: &mut [PhysicalBook],
    node_id: NodeId,
    deleted: &[usize],
) {
    if deleted.is_empty() {
        return;
    }
    let mut sorted_deleted: Vec<usize> = deleted.to_vec();
    sorted_deleted.sort_unstable();
    sorted_deleted.dedup();
    for vol in volumes {
        let Some(existing) = vol.layout.keep_with_next_blocks.get(&node_id) else {
            continue;
        };
        let mut next = BTreeSet::new();
        for &idx in existing {
            if sorted_deleted.binary_search(&idx).is_ok() {
                continue;
            }
            let shift = sorted_deleted.partition_point(|&d| d < idx);
            next.insert(idx - shift);
        }
        if next.is_empty() {
            vol.layout.keep_with_next_blocks.remove(&node_id);
        } else {
            vol.layout.keep_with_next_blocks.insert(node_id, next);
        }
    }
}

fn guess_font_mime(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".otf") {
        "font/otf"
    } else if lower.ends_with(".ttc") {
        "font/collection"
    } else {
        "font/ttf"
    }
}

fn summarize_node(node: &LiteraryNode) -> NodeSummary {
    NodeSummary {
        id: node.id,
        kind: node.kind,
        title: node.title.clone(),
        word_count: node.word_count(),
        block_count: node.blocks.len(),
        children: node.children.iter().map(summarize_node).collect(),
    }
}
