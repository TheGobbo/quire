mod asset_replacements;
mod changes;
#[cfg(test)]
mod chapter_boundaries;
mod defaults;
#[cfg(test)]
mod edit_capacity;
pub mod editing;
mod font_library;
mod image_specs;
pub mod import_export;
pub mod layout_ops;
mod nudge;
pub mod patches;
pub mod replace_source;
pub mod spell_ops;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::command::SessionLimitsReport;
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::edit::{ChangeOccurrence, nodes_in_scope};
use crate::error::SessionError;
use crate::images::validate_and_decode_image_asset;
use crate::impose::{ImpositionSpec, LoadedPdf, SourceRotation};
use crate::model::{
    Asset, AssetId, AssetStore, Block, ChapterExclusions, ChapterNumbers, ImageSpec, Inline,
    LiteraryNode, NodeId, PageDirection, PhysicalBook, Project, SourceFormat, SourceWritingMode,
    WorkMetadata,
};
use crate::structure::seams::SeamDelta;
use crate::trace::{DiagnosticBundle, Stopwatch, TraceBuffer};
use crate::typeset::fonts::{FontShadowState, font_mime_for_name};
use crate::typeset::{
    ActiveFontRef, CompiledBook, FontRegistry, MemoryProfile, PreparedAssetCache,
    evict_typst_cache, font_bytes_digest,
};
pub use crate::typeset::{MAX_COMPILE_EST_PAGES, MAX_COMPILE_WORDS};

pub use crate::replace_plan::{
    ApplyReplaceManuscriptArgs, ChromeAssetAction, ChromeAssetMigrationItem, ChromeAssetPolicy,
    ReplaceImageConflict, ReplaceImageConflictPolicy, ReplaceManuscriptStageOptions,
    ReplaceManuscriptStageReport, ReplaceMatchDecision, ReplaceMatchEvidence,
    ReplaceMatchReviewKind, ReplaceMatchReviewRow, SplitsMigrationStatus,
};
pub use defaults::{book_defaults, resettable_settings};
pub use font_library::FontRemoval;
use font_library::{BookFontKey, BookFontTier};
pub use image_specs::ImageDpiCapsReport;
pub use import_export::ArchiveExportResult;
pub use patches::{
    ChapterOverridePatch, HistoryScope, ImpositionPatch, LiteraryMergeReport, MarginsHeld,
    NodeSummary, NudgeAction, NudgeReport, RedoReport, SettingFields, SewingMarksPatch,
    SplitChapterFact, SplitLiteraryResult, StructureReport, TocPatch, TrimPresetFit,
    TypographyPatch, TypographyPreviewReport, UndoReport, VolumeChapterRef, VolumeSettingsView,
};
pub use spell_ops::AcceptedWordsReport;

pub const MAX_READ_CHAPTER_BLOCKS: usize = 200;
use crate::policy::MAX_UNDO_DEPTH;
/// Cap binary image bytes retained across undo + redo stacks (128 MiB) so repeated
/// large illustration replacements cannot exhaust Browser WASM memory.
const MAX_UNDO_ASSET_BYTES: usize = 128 * 1024 * 1024;
/// Cap cloned literary-tree text bytes retained across undo + redo stacks (64 MiB) so repeated
/// whole-book find/replace or smart-typography passes cannot grow unboundedly in WASM RAM.
const MAX_UNDO_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// Delta-compressed literary tree delta so non-text edits (typography, imposition, splits,
/// image overrides, nudges) clone zero bytes of book text, single-chapter edits clone only
/// the modified node, and chapter merges and splits keep only their boundary blocks.
pub(super) enum TreeSnapshot {
    Unchanged,
    Nodes(Vec<(NodeId, LiteraryNode)>),
    Full(Vec<LiteraryNode>),
    /// Restoring splits these seams (undoing a merge, or redoing a split).
    Split(SeamDelta),
    /// Restoring merges these seams (undoing a split, or redoing a merge).
    Merge(SeamDelta),
}

/// Snapshot of `Work` metadata and warning fields swapped across append/replace undo transitions
/// without ever decreasing `work.next_node_id` (preserving monotonic IDs).
pub(super) struct WorkMetadataSnapshot {
    pub(super) metadata: WorkMetadata,
    pub(super) cover: Option<AssetId>,
    pub(super) source_format: Option<SourceFormat>,
    pub(super) source_page_direction: Option<PageDirection>,
    pub(super) source_writing_mode: Option<SourceWritingMode>,
    pub(super) detected_language: Option<String>,
    pub(super) import_warnings: Vec<String>,
    pub(super) structured_import_warnings: Vec<StructuredWarning>,
    pub(super) replaced_asset_ids: BTreeSet<AssetId>,
    pub(super) replaced_asset_source_hashes: BTreeMap<AssetId, String>,
    pub(super) structure_decision: Option<Box<crate::importer::StructureDecision>>,
}

/// Reversible delta for book and custom assets.
///
/// Applying this snapshot removes `remove_asset_ids` / `custom_assets_added` (moving them into the
/// inverse snapshot's `restore_*` lists) and restores `restore_assets` / `restore_custom_assets`
/// (recording overwritten entries in `restore_*` and newly inserted entries in `remove_*`).
#[derive(Default)]
pub(super) struct AssetDeltaSnapshot {
    pub(super) restore_assets: Vec<(AssetId, Asset)>,
    pub(super) remove_asset_ids: Vec<AssetId>,
    pub(super) custom_assets_added: Vec<AssetId>,
    pub(super) restore_custom_assets: Vec<(AssetId, Asset)>,
}

impl AssetDeltaSnapshot {
    pub(super) fn from_replaced_book_assets(assets: Vec<(AssetId, Asset)>) -> Self {
        Self {
            restore_assets: assets,
            ..Self::default()
        }
    }

    pub(super) fn asset_bytes(&self) -> usize {
        let book: usize = self.restore_assets.iter().map(|(_, a)| a.bytes.len()).sum();
        let custom: usize = self
            .restore_custom_assets
            .iter()
            .map(|(_, a)| a.bytes.len())
            .sum();
        book.saturating_add(custom)
    }
}

/// Symmetric Undo/Redo delta for `Work.replaced_asset_ids` and `Work.replaced_asset_source_hashes`.
pub(super) struct ReplacedAssetMetaDelta {
    pub(super) asset_id: AssetId,
    pub(super) was_replaced: bool,
    pub(super) prev_source_hash: Option<String>,
}

/// Lightweight project state snapshot for undo (omits unchanged text and only stores the
/// swapped binary assets or added-asset removal keys).
pub(super) struct ProjectSnapshot {
    pub(super) action: String,
    pub(super) scope: HistoryScope,
    pub(super) tree: TreeSnapshot,
    pub(super) volumes: Vec<PhysicalBook>,
    pub(super) image_overrides: BTreeMap<AssetId, ImageSpec>,
    pub(super) work_meta: Option<WorkMetadataSnapshot>,
    pub(super) asset_delta: AssetDeltaSnapshot,
    pub(super) replaced_asset_ids_delta: Vec<ReplacedAssetMetaDelta>,
    pub(super) accepted_words: Option<BTreeSet<String>>,
}

impl ProjectSnapshot {
    /// Returns `true` if restoring this undo/redo snapshot would reference `id` in any volume
    /// layout artwork (`title_page_asset`, `end_page_asset`, `chapter_heading_ornament_asset`,
    /// the title, divider and end page ornaments, `scene_break_asset`, woodcut drop caps,
    /// `added_pages`, `divider_page_assets`, `chapter_overrides`), `image_overrides`, or snapshotted tree blocks.
    fn references_asset_id(&self, id: &AssetId) -> bool {
        fn blocks_reference(blocks: &[Block], id: &AssetId) -> bool {
            blocks.iter().any(|b| match b {
                Block::Image { asset_id, .. } => asset_id == id,
                Block::BlockQuote(inner) => blocks_reference(inner, id),
                _ => false,
            })
        }
        fn nodes_reference(nodes: &[LiteraryNode], id: &AssetId) -> bool {
            nodes
                .iter()
                .any(|n| blocks_reference(&n.blocks, id) || nodes_reference(&n.children, id))
        }
        if self.image_overrides.contains_key(id) {
            return true;
        }
        if self
            .volumes
            .iter()
            .any(|vol| vol.layout.layout_artwork_assets().contains(&id))
        {
            return true;
        }
        match &self.tree {
            TreeSnapshot::Unchanged => false,
            TreeSnapshot::Nodes(nodes) => nodes
                .iter()
                .any(|(_, n)| blocks_reference(&n.blocks, id) || nodes_reference(&n.children, id)),
            TreeSnapshot::Full(nodes) => nodes_reference(nodes, id),
            TreeSnapshot::Split(seams) | TreeSnapshot::Merge(seams) => seams
                .blocks()
                .any(|b| blocks_reference(std::slice::from_ref(b), id)),
        }
    }
}

struct HistoryEntry {
    snap: ProjectSnapshot,
    exclusions: ChapterExclusions,
    cached_asset_bytes: usize,
    cached_text_bytes: usize,
}

impl HistoryEntry {
    fn new(snap: ProjectSnapshot, exclusions: ChapterExclusions) -> Self {
        let cached_asset_bytes = snap.asset_delta.asset_bytes();
        let cached_text_bytes = estimate_tree_snapshot_bytes(&snap.tree);
        Self {
            snap,
            exclusions,
            cached_asset_bytes,
            cached_text_bytes,
        }
    }
}

/// One staged replacement candidate held inside the active `StagedAssetBatch`.
pub(super) struct StagedBatchReplacement {
    pub(super) asset_id: AssetId,
    pub(super) asset: Asset,
    pub(super) source_hash: Option<String>,
}

/// At most one staged bulk illustration replacement batch held in session memory (`L8`).
/// Replaced by any subsequent stage call and cleared on apply, discard, project close/replace, or drop.
pub(super) struct StagedAssetBatch {
    pub(super) batch_id: String,
    pub(super) volume_id: u32,
    pub(super) state_version: u64,
    pub(super) replacements: Vec<StagedBatchReplacement>,
}

/// User-library or archive-embedded font buffer paired with its pre-parsed `Arc`-backed faces so
/// `rebuild_fonts` enforces `user_fonts > archive_fonts > system_fonts` variant priority
/// without re-parsing or copying font bytes.
#[derive(Clone)]
struct UserFontEntry {
    mime: String,
    digest: String,
    face_count: usize,
    families_lower: Vec<String>,
    parsed: FontRegistry,
    bytes: typst::foundations::Bytes,
}

fn volume_font_nodes<'a>(
    book: &PhysicalBook,
    node_map: &HashMap<NodeId, &'a LiteraryNode>,
) -> Vec<&'a LiteraryNode> {
    crate::model::Work::expand_node_ids_with_map(&book.node_ids, node_map)
        .unwrap_or_else(|_| book.node_ids.clone())
        .iter()
        .filter_map(|id| node_map.get(id).copied())
        .collect()
}

fn extend_archive_fallbacks(
    work: &crate::model::Work,
    volumes: &[PhysicalBook],
    overrides: &BTreeMap<AssetId, ImageSpec>,
    artwork: crate::typeset::SceneArtwork<'_>,
    summary: Option<&crate::typeset::FontScanSummary<'_>>,
    fonts: &FontRegistry,
    families: &mut HashSet<String>,
) {
    let node_map = work.node_map();
    let numbers = work.chapter_numbers_in(volumes);
    let titles = work.resolved_titles_across(volumes);
    let text = crate::typeset::FontScanText::new(work, &titles, overrides, true, artwork, &numbers);
    for book in volumes {
        let nodes = volume_font_nodes(book, &node_map);
        let fallbacks =
            crate::typeset::volume_archive_fallbacks(&text, book, &nodes, fonts, summary);
        families.extend(fallbacks.into_iter().map(|family| family.to_lowercase()));
    }
}

struct CachedFontRefs {
    state_version: u64,
    font_rev: u64,
    volume_id: Option<u32>,
    chapter: Option<NodeId>,
    page_kind: Option<crate::typeset::PreviewPageKind>,
    refs: Vec<ActiveFontRef>,
}

/// Per-node derived metrics reused across `inspect_structure`, `summarize_volumes`,
/// `LeafEstimateTable`, and `EditCapacity`. Keyed by `work_gen` with per-node invalidation on
/// single-block edits so 3,000-chapter books never re-walk unchanged chapters.
#[derive(Debug, Clone)]
pub(super) struct CachedNodeMetrics {
    pub(super) own_word_count: usize,
    pub(super) auto_exclusion_reason: Option<&'static str>,
    pub(super) suspected_boilerplate_reason: Option<&'static str>,
    pub(super) skip_in_bulk_exclusion: bool,
    pub(super) raw_pages: Option<(crate::structure::LeafMetricsLayoutKey, f64, f64)>,
}

#[derive(Default)]
pub(super) struct WorkMetricsCache {
    pub(super) work_gen: u64,
    pub(super) nodes: HashMap<NodeId, CachedNodeMetrics>,
    pub(super) work_json_bytes: Option<i64>,
}

impl WorkMetricsCache {
    pub(super) fn sync_gen(&mut self, work_gen: u64) {
        if self.work_gen != work_gen {
            self.work_gen = work_gen;
            self.nodes.clear();
            self.work_json_bytes = None;
        }
    }

    pub(super) fn populate_missing(&mut self, work: &crate::model::Work) {
        fn walk(
            nodes: &[LiteraryNode],
            map: &mut HashMap<NodeId, CachedNodeMetrics>,
            sample_buf: &mut String,
        ) {
            for node in nodes {
                map.entry(node.id).or_insert_with(|| {
                    let own_word_count = node.own_word_count();
                    let (auto_exclusion_reason, suspected_boilerplate_reason) =
                        crate::edit::classify_node_boilerplate(node, sample_buf);
                    let skip_in_bulk_exclusion = crate::model::is_title_page_title(&node.title);
                    CachedNodeMetrics {
                        own_word_count,
                        auto_exclusion_reason,
                        suspected_boilerplate_reason,
                        skip_in_bulk_exclusion,
                        raw_pages: None,
                    }
                });
                if !node.children.is_empty() {
                    walk(&node.children, map, sample_buf);
                }
            }
        }
        let mut sample_buf = String::new();
        walk(&work.tree, &mut self.nodes, &mut sample_buf);
    }

    pub(super) fn raw_pages_for(
        &mut self,
        node: &LiteraryNode,
        layout: &crate::model::LayoutSpec,
    ) -> (f64, f64) {
        let key = crate::structure::LeafMetricsLayoutKey::from_layout(layout);
        if let Some(entry) = self.nodes.get(&node.id)
            && let Some((ref cached_key, w, n)) = entry.raw_pages
            && *cached_key == key
        {
            return (w, n);
        }
        let pair = crate::structure::estimate_node_raw_pages_pair_for_layout(node, layout);
        if let Some(entry) = self.nodes.get_mut(&node.id) {
            entry.raw_pages = Some((key, pair.0, pair.1));
        }
        pair
    }
}

/// Layer 2 stateful command bus serving MCP, CLI, tests, and the browser WASM worker.
/// Zero duplicated domain logic across presentation layers.
pub struct QuireSession {
    project: Option<Project>,
    /// Working copy for reading and print, present only when the active PDF
    /// needed a successful repair. The project keeps the original for saves.
    repaired_pdf: Option<Vec<u8>>,
    /// Active registry with resolved variant shadows and portable fallback order.
    fonts: FontRegistry,
    /// Bundled and OS system faces. Survives project replacement and always yields to same-family
    /// faces supplied by `user_fonts` or the active `.quire` archive.
    system_fonts: FontRegistry,
    /// User-library fonts (host font folder or uploads). Embedded on export when referenced.
    user_fonts: BTreeMap<String, UserFontEntry>,
    /// Fonts embedded in or retained for the active book. Take priority over OS system fonts for
    /// cross-system reproducibility and are evicted when another project replaces the active one.
    archive_fonts: BTreeMap<BookFontKey, UserFontEntry>,
    /// Lowercase SHA-256 digests of non-bundled fonts quarantined after an earlier compile crash.
    quarantined_font_digests: HashSet<String>,
    /// Monotonic revision bumped whenever `rebuild_fonts()` updates `self.fonts`.
    font_rev: u64,
    /// Cached `referenced_active_font_refs` for `extra_families.is_empty()`, keyed by
    /// `(state_version, font_rev, volume_id, chapter)` so repeated previews and exports of the same
    /// text skip the scan.
    font_refs_cache: std::sync::Mutex<Option<CachedFontRefs>>,
    /// Cached `referenced_custom_font_bytes` (exact non-shadowed local archive font footprint),
    /// keyed by `(state_version, font_rev)` so repeated `inspect_structure` calls stay O(1).
    archive_font_bytes_cache: std::sync::Mutex<Option<(u64, u64, usize)>>,
    compiled_cache: BTreeMap<u32, CompiledBook>,
    /// `compile_limits_rev` active when each `compiled_cache` entry passed pre-compile guardrails.
    compiled_limits_rev: BTreeMap<u32, u64>,
    /// Monotonic revision bumped whenever `memory_profile` or `max_compile_pages_override` changes.
    compile_limits_rev: u64,
    /// Bounded cache for print-prepared/faded image `Bytes` across repeated compiles and previews.
    prepared_asset_cache: PreparedAssetCache,
    /// Cached parsed `LoadedPdf` for the active volume (`(volume_id, is_source_pdf)`) so repeated
    /// imposition tweaks and multi-signature exports avoid re-parsing multi-megabyte PDFs.
    loaded_pdf_cache: Option<((u32, bool), Arc<LoadedPdf>)>,
    state_version: u64,
    /// Last revision that may have changed manuscript matches or their ownership.
    review_version: u64,
    next_batch_seq: u64,
    staged_asset_batch: Option<StagedAssetBatch>,
    staged_replace: Option<crate::replace_plan::StagedReplacePlan>,
    nudge_cache: Option<nudge::CachedNudgePreview>,
    /// Reuse the serialized baseline across sample pages of the same edit preview.
    edit_capacity: std::sync::OnceLock<crate::archive::EditCapacity>,
    /// Monotonic generation bumped whenever `project.source` (`Work`) may have been mutated.
    work_gen: u64,
    /// Per-node derived word counts, boilerplate flags, page estimates, and serialized `Work` byte
    /// length cached across `inspect_structure`, split planning/apply, and `EditCapacity`.
    work_metrics_cache: std::sync::Mutex<WorkMetricsCache>,
    /// Cached compiled chapter preview document for instant page flips within the open chapter.
    chapter_preview_cache: Option<crate::typeset::CachedChapterPreviewDoc>,
    leaf_estimate_cache: Option<(u64, crate::structure::LeafEstimateTable)>,
    memory_profile: MemoryProfile,
    /// Optional user override for the single-volume page ceiling (`None` = profile default,
    /// `Some(0)` = unlimited at user's own risk, `Some(n)` = cap at `n` estimated pages).
    max_compile_pages_override: Option<usize>,
    /// Leaf nodes explicitly excluded by the user (distinct from chapters left unassigned by a
    /// partial manual split plan so deliberate exclusions never raise `unassigned_chapters`).
    exclusions: ChapterExclusions,
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: VecDeque<HistoryEntry>,
    max_undo_asset_bytes: usize,
    archive_total_limit_bytes: usize,
    /// At most one parsed Hunspell dictionary cached in session memory for Review Words.
    active_dictionary: Option<crate::spell::LoadedDictionary>,
    /// Bounded Review Words scan & dictionary-check cache (evicted on project/dictionary changes).
    word_review_cache: std::sync::Mutex<crate::spell::review::WordReviewCache>,
    traces: TraceBuffer,
}

impl Default for QuireSession {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for QuireSession {
    fn drop(&mut self) {
        let had_state =
            !self.compiled_cache.is_empty() || self.nudge_cache.is_some() || self.project.is_some();
        self.compiled_cache.clear();
        self.compiled_limits_rev.clear();
        self.prepared_asset_cache.clear();
        self.loaded_pdf_cache = None;
        self.staged_asset_batch = None;
        self.staged_replace = None;
        self.nudge_cache = None;
        self.chapter_preview_cache = None;
        self.leaf_estimate_cache = None;
        self.lock_word_review_cache().clear_all();
        if had_state {
            evict_typst_cache();
        }
    }
}

impl QuireSession {
    pub fn new() -> Self {
        Self {
            project: None,
            repaired_pdf: None,
            fonts: FontRegistry::new(),
            system_fonts: FontRegistry::new(),
            user_fonts: BTreeMap::new(),
            archive_fonts: BTreeMap::new(),
            quarantined_font_digests: HashSet::new(),
            font_rev: 0,
            font_refs_cache: std::sync::Mutex::new(None),
            archive_font_bytes_cache: std::sync::Mutex::new(None),
            compiled_cache: BTreeMap::new(),
            compiled_limits_rev: BTreeMap::new(),
            compile_limits_rev: 0,
            prepared_asset_cache: PreparedAssetCache::new(
                MemoryProfile::Balanced.max_prepared_asset_cache_bytes(),
            ),
            loaded_pdf_cache: None,
            state_version: 0,
            review_version: 0,
            next_batch_seq: 0,
            staged_asset_batch: None,
            staged_replace: None,
            nudge_cache: None,
            edit_capacity: Default::default(),
            work_gen: 0,
            work_metrics_cache: std::sync::Mutex::new(WorkMetricsCache::default()),
            chapter_preview_cache: None,
            leaf_estimate_cache: None,
            memory_profile: MemoryProfile::Balanced,
            max_compile_pages_override: None,
            exclusions: ChapterExclusions::default(),
            undo_stack: VecDeque::with_capacity(MAX_UNDO_DEPTH),
            redo_stack: VecDeque::with_capacity(MAX_UNDO_DEPTH),
            max_undo_asset_bytes: MAX_UNDO_ASSET_BYTES,
            archive_total_limit_bytes: crate::policy::runtime_max_archive_total_bytes(),
            active_dictionary: None,
            word_review_cache: std::sync::Mutex::new(
                crate::spell::review::WordReviewCache::default(),
            ),
            traces: TraceBuffer::default(),
        }
    }

    /// Configures the session's aggregate archive/edit byte ceiling (used by `quire-wasm` to
    /// enforce the Browser WASM 256 MiB cap even when tested on 64-bit native hosts).
    pub fn with_archive_total_limit(mut self, limit_bytes: usize) -> Self {
        self.archive_total_limit_bytes = limit_bytes;
        self
    }

    pub(crate) fn lock_word_review_cache(
        &self,
    ) -> std::sync::MutexGuard<'_, crate::spell::review::WordReviewCache> {
        match self.word_review_cache.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                guard.clear_all();
                guard
            }
        }
    }

    pub fn state_version(&self) -> u64 {
        self.state_version
    }

    /// Checks a caller's revision before an adapter prepares a guarded command.
    pub fn check_expected_state_version(&self, expected: Option<u64>) -> Result<(), SessionError> {
        if let Some(exp) = expected
            && exp != self.state_version
        {
            return Err(SessionError::StalePreview {
                expected: exp,
                actual: self.state_version,
            });
        }
        Ok(())
    }

    pub(super) fn ensure_leaf_estimate_table(
        &mut self,
    ) -> Result<&crate::structure::LeafEstimateTable, SessionError> {
        let ver = self.state_version;
        let cache_hit = self
            .leaf_estimate_cache
            .as_ref()
            .is_some_and(|(cached_ver, _)| *cached_ver == ver);
        if !cache_hit {
            let project = self.project()?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("set_physical_splits"))?;
            let layout = project
                .volumes
                .first()
                .map(|v| v.layout.clone())
                .unwrap_or_default();
            let chapter_numbers = project.chapter_numbers();
            let work_gen = self.work_gen;
            let table = if let Ok(mut cache) = self.work_metrics_cache.lock() {
                cache.sync_gen(work_gen);
                cache.populate_missing(work);
                crate::structure::LeafEstimateTable::build_with_metrics(
                    work,
                    &layout,
                    &chapter_numbers,
                    |node| {
                        let (raw_with, raw_no) = cache.raw_pages_for(node, &layout);
                        let (words, is_bp) = cache.nodes.get(&node.id).map_or_else(
                            || {
                                (
                                    node.own_word_count(),
                                    crate::model::is_auto_excluded_boilerplate(node),
                                )
                            },
                            |m| (m.own_word_count, m.auto_exclusion_reason.is_some()),
                        );
                        (words, is_bp, raw_with, raw_no)
                    },
                )
            } else {
                crate::structure::LeafEstimateTable::build(work, &layout, &chapter_numbers)
            };
            self.leaf_estimate_cache = Some((ver, table));
        }
        Ok(&self
            .leaf_estimate_cache
            .as_ref()
            .expect("populated leaf_estimate_cache")
            .1)
    }

    pub(super) fn bump_work_gen(&mut self) {
        self.work_gen = self.work_gen.wrapping_add(1);
    }

    /// Invalidates cached metrics for a single edited node (plus any ancestor containers) and
    /// adjusts the cached `work_json_bytes` by `work_json_delta` (skipped when `keep_work_json`
    /// is `true` because a fallback-verify pass already cached the exact post-edit size).
    pub(super) fn invalidate_node_metrics(
        &mut self,
        node_id: NodeId,
        work_json_delta: Option<i64>,
        keep_work_json: bool,
    ) {
        let work_gen = self.work_gen;
        let container_ids: Vec<NodeId> = self
            .project
            .as_ref()
            .and_then(Project::work)
            .map(|work| {
                fn collect(nodes: &[LiteraryNode], out: &mut Vec<NodeId>) {
                    for n in nodes {
                        if !n.children.is_empty() {
                            out.push(n.id);
                            collect(&n.children, out);
                        }
                    }
                }
                let mut out = Vec::new();
                collect(&work.tree, &mut out);
                out
            })
            .unwrap_or_default();
        if let Ok(mut cache) = self.work_metrics_cache.lock()
            && cache.work_gen == work_gen
        {
            cache.nodes.remove(&node_id);
            for cid in container_ids {
                cache.nodes.remove(&cid);
            }
            if !keep_work_json {
                match (cache.work_json_bytes, work_json_delta) {
                    (Some(prev), Some(delta)) => cache.work_json_bytes = Some(prev + delta),
                    _ => cache.work_json_bytes = None,
                }
            }
        }
    }

    pub(super) fn bump_state_version(&mut self) {
        self.edit_capacity.take();
        self.state_version = self.state_version.wrapping_add(1);
        self.leaf_estimate_cache = None;
        self.staged_replace = None;
    }

    pub(super) fn invalidate_nudge_volume(&mut self, volume_id: u32) {
        self.bump_state_version();
        if self
            .nudge_cache
            .as_ref()
            .is_some_and(|c| c.report.volume_id == volume_id)
        {
            self.nudge_cache = None;
        }
    }

    pub(super) fn invalidate_compiled_all(&mut self) {
        self.invalidate_rendering();
        self.review_version = self.state_version;
    }

    // Fonts and library artwork change rendered pages without moving any
    // text occurrences. Keep the write fence and retire all output caches.
    fn invalidate_rendering(&mut self) {
        self.compiled_cache.clear();
        self.compiled_limits_rev.clear();
        self.loaded_pdf_cache = None;
        self.chapter_preview_cache = None;
        self.staged_asset_batch = None;
        self.staged_replace = None;
        self.nudge_cache = None;
        self.bump_state_version();
    }

    pub(super) fn invalidate_compiled_volume(&mut self, volume_id: u32) {
        self.compiled_cache.remove(&volume_id);
        self.compiled_limits_rev.remove(&volume_id);
        if self
            .chapter_preview_cache
            .as_ref()
            .is_some_and(|c| c.volume_id == volume_id)
        {
            self.chapter_preview_cache = None;
        }
        if self
            .loaded_pdf_cache
            .as_ref()
            .is_some_and(|((vid, is_pdf), _)| !is_pdf && *vid == volume_id)
        {
            self.loaded_pdf_cache = None;
        }
        self.invalidate_nudge_volume(volume_id);
    }

    pub(super) fn insert_compiled_book(&mut self, volume_id: u32, compiled: CompiledBook) {
        let max_bytes = self.memory_profile.max_compiled_cache_bytes();
        if max_bytes == 0 {
            self.compiled_cache.clear();
            self.compiled_limits_rev.clear();
        } else {
            self.compiled_cache.remove(&volume_id);
            self.compiled_limits_rev.remove(&volume_id);
            let incoming = compiled.pdf_bytes.len();
            let mut total: usize = self
                .compiled_cache
                .values()
                .map(|c| c.pdf_bytes.len())
                .sum();
            let other_ids: Vec<u32> = self.compiled_cache.keys().copied().collect();
            for evict_id in other_ids {
                if total.saturating_add(incoming) <= max_bytes {
                    break;
                }
                if let Some(old) = self.compiled_cache.remove(&evict_id) {
                    total = total.saturating_sub(old.pdf_bytes.len());
                    self.compiled_limits_rev.remove(&evict_id);
                    if self
                        .loaded_pdf_cache
                        .as_ref()
                        .is_some_and(|((vid, is_pdf), _)| !is_pdf && *vid == evict_id)
                    {
                        self.loaded_pdf_cache = None;
                    }
                }
            }
        }
        if self
            .loaded_pdf_cache
            .as_ref()
            .is_some_and(|((vid, is_pdf), _)| !is_pdf && *vid == volume_id)
        {
            self.loaded_pdf_cache = None;
        }
        self.compiled_cache.insert(volume_id, compiled);
        self.compiled_limits_rev
            .insert(volume_id, self.compile_limits_rev);
    }

    pub fn memory_profile(&self) -> MemoryProfile {
        self.memory_profile
    }

    pub fn set_memory_profile(&mut self, profile: MemoryProfile) {
        if self.memory_profile != profile {
            self.nudge_cache = None;
            self.compile_limits_rev = self.compile_limits_rev.wrapping_add(1);
        }
        self.memory_profile = profile;
        self.prepared_asset_cache
            .set_max_bytes(profile.max_prepared_asset_cache_bytes());
        if profile == MemoryProfile::LowMemory {
            self.compiled_cache.clear();
            self.compiled_limits_rev.clear();
            self.loaded_pdf_cache = None;
            self.chapter_preview_cache = None;
            self.nudge_cache = None;
        }
        profile.evict_typst_cache();
    }

    pub fn max_compile_pages_override(&self) -> Option<usize> {
        self.max_compile_pages_override
    }

    /// Sets an opt-in single-volume page ceiling override (`None` = profile default,
    /// `Some(0)` = unlimited, `Some(n)` = cap at `n` estimated pages and scale word / actual-page
    /// ceilings proportionally against the active memory profile's defaults).
    pub fn set_max_compile_pages_override(&mut self, max_pages: Option<usize>) {
        if self.max_compile_pages_override != max_pages {
            self.compile_limits_rev = self.compile_limits_rev.wrapping_add(1);
        }
        self.max_compile_pages_override = max_pages;
        self.nudge_cache = None;
    }

    /// Returns the effective `(max_words, max_est_pages)` compile guard currently enforced
    /// for this session (`usize::MAX` when unlimited).
    pub fn effective_compile_limits_info(&self) -> (usize, usize) {
        let (words, pages, _) = self.effective_compile_limits();
        (words, pages)
    }

    /// Applies a session limit patch (`None` keeps a field) and reports the resulting limits.
    /// Both fields are already valid once parsed, so the patch applies whole or not at all.
    pub fn set_session_limits(
        &mut self,
        memory_profile: Option<MemoryProfile>,
        max_compile_pages: Option<Option<usize>>,
    ) -> SessionLimitsReport {
        if let Some(profile) = memory_profile {
            self.set_memory_profile(profile);
        }
        if let Some(max_pages) = max_compile_pages {
            self.set_max_compile_pages_override(max_pages);
        }
        let (words, pages) = self.effective_compile_limits_info();
        SessionLimitsReport {
            memory_profile: self.memory_profile,
            max_compile_pages: self.max_compile_pages_override,
            effective_max_pages: (pages != usize::MAX).then_some(pages),
            effective_max_words: (words != usize::MAX).then_some(words),
        }
    }

    fn effective_compile_limits(&self) -> (usize, usize, Option<usize>) {
        let base_words = self.memory_profile.max_compile_words();
        let base_pages = self.memory_profile.max_compile_est_pages();
        let base_actual = self.memory_profile.max_actual_compile_pages();
        match self.max_compile_pages_override {
            None => (base_words, base_pages, None),
            Some(0) => (usize::MAX, usize::MAX, Some(0)),
            Some(n) => {
                let denom = base_pages.max(1) as u128;
                let max_words = (n as u128)
                    .saturating_mul(base_words as u128)
                    .div_ceil(denom)
                    .min(usize::MAX as u128) as usize;
                let actual_pages = (n as u128)
                    .saturating_mul(base_actual as u128)
                    .div_ceil(denom)
                    .max(n as u128)
                    .min(usize::MAX as u128) as usize;
                (max_words, n, Some(actual_pages))
            }
        }
    }

    pub fn set_verbose_logging(&mut self, enabled: bool) {
        self.traces.set_verbose_stderr(enabled);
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

    /// Closes the active project and frees its compiled PDFs, preview caches, undo/redo stacks,
    /// and archive-only fonts, while preserving session-level fonts, memory profile, and compile
    /// limit settings. Calling this when no project is loaded is a no-op.
    pub fn close_project(&mut self) {
        let had_state =
            self.project.is_some() || !self.compiled_cache.is_empty() || self.nudge_cache.is_some();
        let had_project = self.project.take().is_some();
        self.repaired_pdf = None;
        self.prepared_asset_cache.clear();
        if let Ok(mut guard) = self.archive_font_bytes_cache.lock() {
            *guard = None;
        }
        self.lock_word_review_cache().clear_all();
        self.bump_work_gen();
        self.staged_asset_batch = None;
        self.staged_replace = None;
        self.invalidate_compiled_all();
        self.exclusions = ChapterExclusions::default();
        self.undo_stack.clear();
        self.redo_stack.clear();
        if !self.archive_fonts.is_empty() {
            self.archive_fonts.clear();
            self.rebuild_fonts();
        }
        if had_state {
            evict_typst_cache();
        }
        if had_project {
            self.traces
                .record_ok("close_project", None, "closed active project");
        }
    }

    /// Looks up raw binary asset bytes (imported EPUB image or custom initial/ornament)
    /// by `AssetId`, returning `(mime, bytes)` for thumbnail previews and client inspection.
    pub fn get_asset(&self, id: &AssetId) -> Option<(&str, &[u8])> {
        let project = self.project.as_ref()?;
        project
            .work()
            .and_then(|w| w.assets.get(id))
            .or_else(|| project.custom_assets.get(id))
            .map(|a| (a.mime.as_str(), a.bytes.as_slice()))
    }

    /// Zero-copy counterpart to [`Self::get_asset`] returning an `Arc`-backed [`SharedBytes`]
    /// handle so HTTP asset routes can release the session lock immediately without copying
    /// multi-megabyte images.
    pub fn get_asset_shared(&self, id: &AssetId) -> Option<(&str, crate::model::SharedBytes)> {
        let project = self.project.as_ref()?;
        project
            .work()
            .and_then(|w| w.assets.get(id))
            .or_else(|| project.custom_assets.get(id))
            .map(|a| (a.mime.as_str(), a.bytes.clone()))
    }

    /// Returns whether the active project currently holds a custom craft asset with `id`
    /// (embedded in the opened `.quire` archive or synced from the local library).
    pub fn has_custom_asset(&self, id: &str) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| p.custom_assets.get(&AssetId(id.to_string())).is_some())
    }

    /// A library upload changes the saved book only when it replaces bytes the archive
    /// includes. Print diagnostics omit some assignments, including excluded chapters.
    pub fn craft_upload_changes_project(&self, id: &str, bytes: &[u8]) -> bool {
        let Some(project) = self.project.as_ref().filter(|p| !p.is_pdf()) else {
            return false;
        };
        let id = AssetId(id.to_owned());
        project.custom_assets.get(&id).is_some_and(|current| {
            current.bytes.as_slice() != bytes && project.referenced_custom_asset_ids().contains(&id)
        })
    }

    /// Inserts a reusable craft asset into the active project only if that `AssetId`
    /// is not already present (used to make persistent local initials/ornaments available
    /// across projects without clobbering archive-embedded custom assets).
    /// Returns `true` if inserted, or `false` when no editable EPUB project is loaded or
    /// the project already holds a custom asset with the same `AssetId`.
    pub fn ensure_custom_asset(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) -> bool {
        let key = AssetId(id.into());
        let already_present_or_blocked = match self.project.as_ref() {
            Some(project) if !project.is_pdf() => project.custom_assets.get(&key).is_some(),
            _ => true,
        };
        if already_present_or_blocked {
            return false;
        }
        let Ok((canonical_mime, dims)) = validate_and_decode_image_asset(&mime.into(), &bytes)
        else {
            return false;
        };
        if self
            .check_craft_upload_capacity(&key, canonical_mime, bytes.len())
            .is_err()
        {
            return false;
        }
        let Some(project) = self.project.as_mut() else {
            return false;
        };
        project
            .custom_assets
            .insert_with_dims(key.0, canonical_mime, bytes, Ok(dims));
        self.invalidate_rendering();
        true
    }

    /// Removes an unreferenced custom craft asset from the active project if present and
    /// invalidates compiled caches so subsequent previews/compiles reflect the removal.
    ///
    /// If the active project OR any undo/redo snapshot still references `id` (in any volume
    /// layout chrome, added page, divider artwork, woodcut drop cap, chapter override, image
    /// override, or inline image) and `work.assets` does not supply `id`, the bytes stay pinned
    /// in `project.custom_assets` so removing an item from the host library never breaks an open
    /// book, an undo/redo step, or a `.quire` save.
    pub fn remove_custom_asset(&mut self, id: &AssetId) -> bool {
        let Some(project) = self.project.as_ref() else {
            return false;
        };
        if !project.custom_assets.items.contains_key(id) {
            return false;
        }
        let supplied_by_work = project.work().is_some_and(|w| w.assets.get(id).is_some());
        if !supplied_by_work {
            let referenced_live = project.referenced_custom_asset_ids().contains(id);
            let referenced_history = self
                .undo_stack
                .iter()
                .chain(self.redo_stack.iter())
                .any(|entry| entry.snap.references_asset_id(id));
            if referenced_live || referenced_history {
                return false;
            }
        }
        let Some(project) = self.project.as_mut() else {
            return false;
        };
        let removed = project.custom_assets.items.remove(id).is_some();
        if removed {
            self.invalidate_rendering();
        }
        removed
    }

    /// Records a host-level validation or pre-parse failure into the privacy-safe trace buffer
    /// (e.g. non-EPUB upload rejection before calling `import_source`).
    pub fn record_trace_error(&mut self, op: &str, err: &SessionError) {
        self.traces.record_err(op, None, "failed", err);
    }

    /// Exports a privacy-safe diagnostic bundle (version, target, font count, project counts/settings,
    /// and recent trace events, with no book text, titles, or file paths).
    pub fn export_trace_report(&self) -> DiagnosticBundle {
        self.traces
            .build_bundle(self.fonts.face_count(), self.project.as_ref())
    }

    pub fn clear_traces(&mut self) {
        self.traces.clear();
    }

    /// Registers a bundled fallback font (never embedded inside `.quire` archives).
    pub fn add_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        let mut parsed = FontRegistry::new();
        let added = parsed.add_font_bytes(bytes);
        if added > 0 {
            self.invalidate_rendering();
            self.system_fonts.extend_from(&parsed);
            self.rebuild_fonts();
            self.traces.record_ok(
                "add_font_bytes",
                None,
                format!("registered {added} font face(s)"),
            );
        }
        added
    }

    /// Attaches a shared [`FontRegistry`] (for example discovered OS system fonts) via cheap
    /// `Arc`-backed clones. Referenced non-bundled system fonts are embedded into portable `.quire`
    /// exports when OpenType `OS/2.fsType` permits embedding.
    pub fn add_shared_fonts(&mut self, shared: &FontRegistry) -> usize {
        let added = self.system_fonts.extend_from(shared);
        if added > 0 {
            self.invalidate_rendering();
            self.rebuild_fonts();
            self.traces.record_ok(
                "add_shared_fonts",
                None,
                format!("attached {added} shared system font face(s)"),
            );
        }
        added
    }

    /// Registers a non-bundled native system font file whose faces may be embedded into portable
    /// `.quire` exports when referenced and permitted by OpenType `OS/2.fsType`.
    pub fn add_system_font_bytes(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> usize {
        let mut parsed = FontRegistry::new();
        let added = parsed.add_system_font_bytes(name, bytes);
        if added > 0 {
            self.invalidate_rendering();
            self.system_fonts.extend_from(&parsed);
            self.rebuild_fonts();
        }
        added
    }

    /// Returns `true` when the lowercase SHA-256 `digest` is currently quarantined.
    pub(super) fn is_font_quarantined(&self, digest: &str) -> bool {
        self.quarantined_font_digests.contains(digest)
    }

    /// Updates the set of quarantined font SHA-256 digests, skipping matching user and archive
    /// fonts on subsequent compiles and invalidating cached compiles when the set changes.
    pub fn set_quarantined_font_digests(&mut self, digests: HashSet<String>) -> bool {
        let normalized: HashSet<String> = digests
            .into_iter()
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        if self.quarantined_font_digests == normalized {
            return false;
        }
        self.quarantined_font_digests = normalized;
        // Hydrate any archive-embedded fonts that were stored unparsed while quarantined and are
        // now re-enabled, dropping entries that fail validation/parsing.
        let mut drop_unparseable = Vec::new();
        for (id, entry) in &mut self.archive_fonts {
            if self.quarantined_font_digests.contains(&entry.digest) {
                // A mid-session quarantine owns the same inert bytes as an
                // archive opened with this face already turned off. A fallback
                // disappears from active family selection while it is disabled.
                entry.face_count = 0;
                entry.families_lower.clear();
                entry.parsed = FontRegistry::new();
            } else if entry.face_count == 0 {
                let mut parsed = FontRegistry::new();
                let (face_count, families_lower) =
                    parsed.add_font_bytes_with_families(entry.bytes.as_slice().to_vec());
                if face_count > 0 {
                    entry.bytes = parsed.fonts()[0].data().clone();
                    entry.face_count = face_count;
                    entry.families_lower = families_lower;
                    entry.parsed = parsed;
                } else {
                    drop_unparseable.push(id.clone());
                }
            }
        }
        for id in drop_unparseable {
            self.archive_fonts.remove(&id);
        }
        self.invalidate_rendering();
        self.rebuild_fonts();
        true
    }

    fn archive_font_families(&self, project: &Project) -> HashSet<String> {
        self.archive_font_families_for(
            project,
            &project.volumes,
            crate::typeset::SceneArtwork::Project(&project.custom_assets),
        )
    }

    fn archive_font_families_for(
        &self,
        project: &Project,
        volumes: &[PhysicalBook],
        artwork: crate::typeset::SceneArtwork<'_>,
    ) -> HashSet<String> {
        self.archive_font_families_for_with(project, volumes, artwork, &self.archive_fonts, true)
    }

    fn archive_font_families_for_with(
        &self,
        project: &Project,
        volumes: &[PhysicalBook],
        artwork: crate::typeset::SceneArtwork<'_>,
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
        use_live_registry: bool,
    ) -> HashSet<String> {
        let mut families = project.referenced_font_families_for(volumes);
        if self.user_fonts.is_empty() && archive_fonts.is_empty() {
            return families;
        }
        // Only scan the manuscript for script fallbacks when an active custom or archive font
        // belongs to a family not already referenced by volume typography.
        let has_unconfigured_custom = self
            .user_fonts
            .values()
            .chain(archive_fonts.values())
            .filter(|entry| entry.face_count > 0 && !self.is_font_quarantined(&entry.digest))
            .any(|entry| {
                entry
                    .families_lower
                    .iter()
                    .any(|family| !families.contains(family))
            });
        if !has_unconfigured_custom {
            return families;
        }
        let Some(work) = project.work() else {
            return families;
        };
        let registry = if use_live_registry {
            self.fonts.without_system_fonts()
        } else {
            std::borrow::Cow::Owned(self.resolved_fonts_for(archive_fonts, false))
        };
        extend_archive_fallbacks(
            work,
            volumes,
            &project.image_overrides,
            artwork,
            None,
            &registry,
            &mut families,
        );
        families
    }

    /// Lists active (non-quarantined) non-bundled fonts (`user_fonts`, `archive_fonts`, and OS
    /// `system_fonts`) actually referenced by the target volume's font stack (including resolved
    /// script fallbacks and any optional `extra_families` being previewed in a dry run).
    /// Returns an empty list when no editable manuscript project is open (e.g. PDF imposition).
    pub fn referenced_active_font_refs(
        &self,
        volume_id: Option<u32>,
        extra_families: &[&str],
    ) -> Vec<ActiveFontRef> {
        self.active_font_refs(volume_id, None, None, extra_families)
    }

    /// [`referenced_active_font_refs`](Self::referenced_active_font_refs) for a chapter preview.
    /// The preview typesets only that chapter, so a long book's other chapters are not read again
    /// after every edit. A title, divider or unnamed chapter keeps the whole volume's fonts.
    pub fn preview_active_font_refs(
        &self,
        volume_id: u32,
        node_id: Option<NodeId>,
    ) -> Vec<ActiveFontRef> {
        self.preview_active_font_refs_for(volume_id, node_id, None)
    }

    /// Selector-aware [`preview_active_font_refs`](Self::preview_active_font_refs): honors
    /// explicit `PreviewPageKind` selectors (`DividerPage`, `EndPage`, `AddedPage`, `TitlePage`)
    /// so an explicit divider preview of a Part with intro blocks still attributes its printed
    /// divider title, and disabled special/added pages still attribute their previewed text.
    pub fn preview_active_font_refs_for(
        &self,
        volume_id: u32,
        node_id: Option<NodeId>,
        page_kind: Option<crate::typeset::PreviewPageKind>,
    ) -> Vec<ActiveFontRef> {
        self.active_font_refs(Some(volume_id), node_id, page_kind, &[])
    }

    fn active_font_refs(
        &self,
        volume_id: Option<u32>,
        chapter: Option<NodeId>,
        page_kind: Option<crate::typeset::PreviewPageKind>,
        extra_families: &[&str],
    ) -> Vec<ActiveFontRef> {
        use crate::typeset::PreviewPageKind;
        let Some(project) = self.project.as_ref() else {
            return Vec::new();
        };
        let Some(work) = project.work() else {
            return Vec::new();
        };
        if extra_families.is_empty()
            && let Ok(guard) = self.font_refs_cache.lock()
            && let Some(cached) = guard.as_ref()
            && cached.state_version == self.state_version
            && cached.font_rev == self.font_rev
            && cached.volume_id == volume_id
            && cached.chapter == chapter
            && cached.page_kind == page_kind
        {
            return cached.refs.clone();
        }
        let mut target_volumes: Vec<&PhysicalBook> = match volume_id {
            Some(vid) => project.volumes.iter().filter(|v| v.id == vid).collect(),
            None => project.volumes.iter().collect(),
        };
        if target_volumes.is_empty() {
            return Vec::new();
        }

        let mut needed: HashSet<String> = HashSet::new();
        let node_map = work.node_map();
        let numbers = project.chapter_numbers();
        let mut extra_owned: Vec<String> = Vec::new();
        let mut divider_only = false;
        let previewed = match page_kind {
            None => chapter
                .filter(|id| node_map.get(id).is_some_and(|node| !node.blocks.is_empty()))
                .map(|id| {
                    let continued = project.containers_continued_in(target_volumes[0].id);
                    crate::typeset::chapter_preview_book(work, target_volumes[0], id, &continued)
                }),
            Some(PreviewPageKind::DividerPage) => {
                if let Some(cid) = chapter.filter(|id| node_map.contains_key(id)) {
                    let vol = target_volumes[0];
                    extra_owned.push(work.resolved_node_title(
                        cid,
                        work.language_for(&vol.layout),
                        &numbers,
                    ));
                    divider_only = true;
                    let mut preview_layout = vol.layout.clone();
                    preview_layout.include_title_page = false;
                    preview_layout.include_end_page = false;
                    Some(PhysicalBook {
                        id: vol.id,
                        title: vol.title.clone(),
                        subtitle: vol.subtitle.clone(),
                        subtitle_pattern: vol.subtitle_pattern.clone(),
                        author_line: vol.author_line.clone(),
                        node_ids: vec![cid],
                        toc: Default::default(),
                        layout: preview_layout,
                        imposition: vol.imposition.clone(),
                        paper_caliper_mm: vol.paper_caliper_mm,
                    })
                } else {
                    None
                }
            }
            Some(PreviewPageKind::EndPage) => {
                let end_lines =
                    crate::typeset::resolve_end_page_lines_for_work(work, target_volumes[0]);
                extra_owned.push(end_lines.title);
                if let Some(sub) = end_lines.subtitle {
                    extra_owned.push(sub);
                }
                None
            }
            Some(PreviewPageKind::AddedPage) => {
                for page in &target_volumes[0].layout.added_pages {
                    extra_owned.push(page.name.clone());
                    if let Some(ref h) = page.heading {
                        extra_owned.push(h.clone());
                    }
                    if let Some(ref t) = page.text {
                        extra_owned.push(t.clone());
                    }
                    if let Some(ref s) = page.source {
                        extra_owned.push(s.clone());
                    }
                }
                None
            }
            Some(PreviewPageKind::TitlePage) => None,
        };
        if let Some(book) = &previewed {
            target_volumes = vec![book];
        }
        // A preview prints generated titles in its volume's language, even for a chapter that no
        // volume holds.
        let titles = match &previewed {
            Some(book) => work.resolved_titles_for(&book.layout, &numbers),
            None => work.resolved_titles_across(&project.volumes),
        };
        let extra_refs: Vec<&str> = extra_owned.iter().map(String::as_str).collect();
        let text = crate::typeset::FontScanText::new(
            work,
            &titles,
            &project.image_overrides,
            // A chapter preview prints no divider pages.
            previewed.is_none(),
            crate::typeset::SceneArtwork::Project(&project.custom_assets),
            &numbers,
        )
        .with_extra_text(&extra_refs);
        for book in target_volumes {
            let nodes = if divider_only {
                Vec::new()
            } else {
                volume_font_nodes(book, &node_map)
            };
            let stack = crate::typeset::resolve_volume_font_stack(
                &text,
                book,
                &nodes,
                Some(&self.fonts),
                extra_families,
            );
            for fam in stack.all_families {
                needed.insert(fam.to_lowercase());
            }
        }
        if needed.is_empty() {
            return Vec::new();
        }

        let mut by_digest: HashMap<String, ActiveFontRef> = HashMap::new();
        let mut insert_ref = |digest: &str, name: &str, is_system_font: bool| {
            by_digest
                .entry(digest.to_string())
                .and_modify(|existing| {
                    if existing.is_system_font && !is_system_font {
                        existing.is_system_font = false;
                        existing.name = name.to_string();
                    }
                })
                .or_insert_with(|| ActiveFontRef {
                    digest: digest.to_string(),
                    name: name.to_string(),
                    is_system_font,
                });
        };

        for (name, entry) in self.named_custom_fonts() {
            if self.is_font_quarantined(&entry.digest) {
                continue;
            }
            if entry.families_lower.iter().any(|f| needed.contains(f)) {
                insert_ref(&entry.digest, name, false);
            }
        }
        for entry in self.fonts.system_fonts() {
            if self.is_font_quarantined(&entry.digest) {
                continue;
            }
            if entry.families_lower.iter().any(|f| needed.contains(f)) {
                insert_ref(&entry.digest, &entry.name, true);
            }
        }

        let mut out: Vec<ActiveFontRef> = by_digest.into_values().collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.digest.cmp(&b.digest)));
        if extra_families.is_empty()
            && let Ok(mut guard) = self.font_refs_cache.lock()
        {
            *guard = Some(CachedFontRefs {
                state_version: self.state_version,
                font_rev: self.font_rev,
                volume_id,
                chapter,
                page_kind,
                refs: out.clone(),
            });
        }
        out
    }

    /// Drops any archive-embedded font matching `digest` from the active session (used when the
    /// user chooses Remove on a quarantined archive-embedded font).
    pub fn remove_archive_font_by_digest(&mut self, digest: &str) -> bool {
        let needle = digest.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        let before = self.archive_fonts.len();
        self.archive_fonts
            .retain(|_, entry| !entry.digest.eq_ignore_ascii_case(&needle));
        if self.archive_fonts.len() == before {
            return false;
        }
        self.invalidate_rendering();
        self.rebuild_fonts();
        true
    }

    /// Clears all loaded fonts (both user and shared system fonts) and invalidates compiled caches,
    /// allowing the host to reload the current font library cleanly after removing a user font.
    /// Fonts embedded in the active project's archive stay registered.
    pub fn clear_fonts(&mut self) {
        self.invalidate_rendering();
        self.user_fonts.clear();
        self.system_fonts = FontRegistry::new();
        self.rebuild_fonts();
    }

    /// Resolves font variants in deterministic priority order:
    /// 1. `user_fonts` (single-face before collections, committed as one tier),
    /// 2. retained library tiers, then embedded tiers (`0` explicit, `1` `~sys-`,
    ///    `2` `~sys2-`, ...; single-face before collections within each rank, committed at each
    ///    rank boundary),
    /// 3. `system_fonts` (bundled + OS system faces).
    ///
    /// Shadowing is checked ONLY against higher committed tiers (`committed`) and merged at each
    /// tier/rank boundary so a static face and a variable face inside the SAME tier (whether
    /// single-face or inside a `.ttc`) never shadow each other, while higher tiers strictly shadow
    /// lower tiers even against variable fonts with different default weights.
    fn resolved_fonts(&self) -> FontRegistry {
        self.resolved_fonts_for(&self.archive_fonts, true)
    }

    fn resolved_fonts_for(
        &self,
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
        include_system_fonts: bool,
    ) -> FontRegistry {
        let mut fonts = FontRegistry::new();
        let mut committed = FontShadowState::default();
        let mut seen = HashSet::new();

        // Removing a library file moves it into the book. Break ties between
        // unrelated automatic families in the same order they reopen at rank 0,
        // independently of the tier shadows that choose each family's variants.
        let mut fallback_files = Vec::new();
        let mut user_stage = FontShadowState::default();
        for (_, name, entry) in self.active_library_fonts_for(archive_fonts) {
            seen.insert(&entry.digest);
            let start = fonts.face_count();
            fonts.extend_from_unshadowed(&entry.parsed, &committed, &mut user_stage);
            if !archive_fonts.is_empty() {
                fallback_files.push((entry.face_count != 1, name, start..fonts.face_count()));
            }
        }
        committed.merge(user_stage);

        // A whole tier commits together, including mixed collections.
        for (tier, entries) in Self::book_font_tiers_from(archive_fonts) {
            let mut rank_stage = FontShadowState::default();
            for single_face_pass in [true, false] {
                for &(name, entry) in &entries {
                    if self.is_font_quarantined(&entry.digest)
                        || (entry.face_count == 1) != single_face_pass
                    {
                        continue;
                    }
                    if seen.insert(&entry.digest) {
                        let start = fonts.face_count();
                        fonts.extend_from_unshadowed(&entry.parsed, &committed, &mut rank_stage);
                        if tier <= BookFontTier::Embedded(0) {
                            fallback_files.push((
                                !single_face_pass,
                                name.to_owned(),
                                start..fonts.face_count(),
                            ));
                        }
                    }
                }
            }
            committed.merge(rank_stage);
        }

        fallback_files.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        fonts.order_custom_families(
            fallback_files
                .into_iter()
                .flat_map(|(_, _, range)| range)
                .collect(),
        );

        // Tier 3: system_fonts (bundled + OS system faces, or bundled-only when resolving
        // candidate archive fallbacks without OS system faces).
        let mut system_stage = FontShadowState::default();
        if include_system_fonts {
            fonts.extend_from_unshadowed_excluding_digests(
                &self.system_fonts,
                &committed,
                &mut system_stage,
                &self.quarantined_font_digests,
            );
        } else {
            let bundled = self.system_fonts.without_system_fonts();
            fonts.extend_from_unshadowed_excluding_digests(
                &bundled,
                &committed,
                &mut system_stage,
                &self.quarantined_font_digests,
            );
        }
        fonts
    }

    fn rebuild_fonts(&mut self) {
        self.fonts = self.resolved_fonts();
        self.font_rev = self.font_rev.wrapping_add(1);
        if let Ok(mut guard) = self.font_refs_cache.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.archive_font_bytes_cache.lock() {
            *guard = None;
        }
    }

    /// Each volume's containers continued from an earlier volume, keyed by volume id.
    fn continuation_snapshot(project: &Project) -> Vec<(u32, BTreeSet<NodeId>)> {
        let mut all = project.containers_continued_all();
        project
            .volumes
            .iter()
            .map(|v| (v.id, all.remove(&v.id).unwrap_or_default()))
            .collect()
    }

    /// Drops cached compiles of volumes whose continued containers differ from `before`.
    fn evict_changed_continuations(&mut self, before: &[(u32, BTreeSet<NodeId>)]) {
        let changed: Vec<u32> = {
            let Some(project) = self.project.as_ref() else {
                return;
            };
            let after = project.containers_continued_all();
            let empty = BTreeSet::new();
            before
                .iter()
                .filter_map(|(vid, continued)| {
                    (after.get(vid).unwrap_or(&empty) != continued).then_some(*vid)
                })
                .collect()
        };
        for vid in changed {
            self.invalidate_compiled_volume(vid);
        }
    }

    /// Drops cached compiles of volumes that print a chapter or part whose number differs from
    /// `before`, in its contents, its label, its divider, or a running head.
    fn evict_renumbered_volumes(&mut self, before: &ChapterNumbers) {
        let changed: Vec<u32> = {
            let Some(project) = self.project.as_ref() else {
                return;
            };
            let Some(work) = project.work() else {
                return;
            };
            let after = project.chapter_numbers();
            let node_map = work.node_map();
            let ancestors = work.ancestor_containers_map();
            let renumbered = |id: &NodeId| before.of_any_kind(*id) != after.of_any_kind(*id);
            project
                .volumes
                .iter()
                .filter(|vol| {
                    crate::model::Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                        .unwrap_or_else(|_| vol.node_ids.clone())
                        .iter()
                        .any(|leaf| {
                            renumbered(leaf)
                                || ancestors
                                    .get(leaf)
                                    .is_some_and(|trail| trail.iter().any(|(id, _)| renumbered(id)))
                        })
                })
                .map(|vol| vol.id)
                .collect()
        };
        for vid in changed {
            self.invalidate_compiled_volume(vid);
        }
    }

    /// Makes `project` the active project. Fonts embedded in the previous archive are evicted,
    /// and `embedded_fonts` (from the new archive, if any) are registered in their place.
    fn replace_project(&mut self, project: Project, embedded_fonts: AssetStore) {
        self.replace_project_with_repair(project, embedded_fonts, None);
    }

    fn parse_embedded_archive_fonts(
        &self,
        embedded_fonts: AssetStore,
    ) -> BTreeMap<BookFontKey, UserFontEntry> {
        let mut parsed_fonts: BTreeMap<BookFontKey, UserFontEntry> = BTreeMap::new();
        for (id, font_asset) in embedded_fonts.items {
            // Keep archive-embedded fonts even if the user library currently holds identical
            // bytes (shadowed by `rebuild_fonts`), so removing the font from the library later
            // never strips an embedded font from an open self-contained archive.
            if parsed_fonts
                .values()
                .any(|e| e.bytes.as_slice() == font_asset.bytes.as_slice())
            {
                continue;
            }
            let digest = font_bytes_digest(&font_asset.bytes);
            // Skip parsing and probing quarantined archive fonts on open, preserving their raw
            // bytes so `.quire` saves stay lossless and Re-enable can hydrate them later.
            if self.is_font_quarantined(&digest) {
                parsed_fonts.insert(
                    BookFontKey::embedded(id.0),
                    UserFontEntry {
                        mime: font_asset.mime,
                        digest,
                        face_count: 0,
                        families_lower: Vec::new(),
                        parsed: FontRegistry::new(),
                        bytes: font_asset.bytes.into_typst_bytes(),
                    },
                );
                continue;
            }
            if let Some(entry) =
                self.parsed_font_entry(font_asset.mime, font_asset.bytes.to_vec(), digest)
            {
                parsed_fonts.insert(BookFontKey::embedded(id.0), entry);
            }
        }
        parsed_fonts
    }

    fn replace_project_with_repair(
        &mut self,
        project: Project,
        embedded_fonts: AssetStore,
        repaired_pdf: Option<Vec<u8>>,
    ) {
        let parsed_fonts = self.parse_embedded_archive_fonts(embedded_fonts);
        self.replace_project_with_parsed_fonts(project, parsed_fonts, repaired_pdf);
    }

    fn replace_project_with_parsed_fonts(
        &mut self,
        project: Project,
        parsed_fonts: BTreeMap<BookFontKey, UserFontEntry>,
        repaired_pdf: Option<Vec<u8>>,
    ) {
        self.project = Some(project);
        self.repaired_pdf = repaired_pdf;
        self.prepared_asset_cache.clear();
        if let Ok(mut guard) = self.archive_font_bytes_cache.lock() {
            *guard = None;
        }
        self.lock_word_review_cache().clear_snapshot();
        self.bump_work_gen();
        self.staged_asset_batch = None;
        self.staged_replace = None;
        self.invalidate_compiled_all();
        self.exclusions = ChapterExclusions::default();
        self.undo_stack.clear();
        self.redo_stack.clear();
        if self.archive_fonts.is_empty() && parsed_fonts.is_empty() {
            return;
        }
        self.archive_fonts = parsed_fonts;
        self.rebuild_fonts();
    }

    fn user_font_entry(&self, name: &str, bytes: Vec<u8>) -> Option<UserFontEntry> {
        crate::typeset::validate_font_for_typst(&bytes).ok()?;
        let digest = font_bytes_digest(&bytes);
        self.parsed_font_entry(font_mime_for_name(name).to_owned(), bytes, digest)
    }

    fn parsed_font_entry(
        &self,
        mime: String,
        bytes: Vec<u8>,
        digest: String,
    ) -> Option<UserFontEntry> {
        if let Some(existing) = self
            .user_fonts
            .values()
            .chain(self.archive_fonts.values())
            .find(|entry| entry.face_count > 0 && entry.digest == digest)
        {
            return Some(UserFontEntry {
                mime,
                ..existing.clone()
            });
        }
        let mut parsed = FontRegistry::new();
        let (face_count, families_lower) = parsed.add_font_bytes_with_families(bytes);
        // The parsed faces already share the entire file, including every
        // face of a collection. Aliases and the book keep the same buffer.
        let bytes = parsed.fonts().first()?.data().clone();
        Some(UserFontEntry {
            mime,
            digest,
            face_count,
            families_lower,
            parsed,
            bytes,
        })
    }

    /// Registers a user-supplied font file (`.ttf`/`.otf`/`.ttc`). When exporting a `.quire`
    /// archive, any user font whose family is referenced by a volume's typography is embedded
    /// automatically so the archive stays self-contained across Native and Browser WASM.
    pub fn add_user_font_bytes(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> usize {
        let name = name.into();
        if let Some(existing) = self.user_fonts.get(&name)
            && existing.bytes.as_slice() == bytes
        {
            return existing.face_count;
        }
        let Some(entry) = self.user_font_entry(&name, bytes) else {
            return 0;
        };
        let added = entry.face_count;
        // An alias can change both the first file in the registry and its archived name.
        self.invalidate_rendering();
        self.user_fonts.insert(name, entry);
        self.rebuild_fonts();
        self.traces.record_ok(
            "add_user_font_bytes",
            None,
            format!("registered {added} user font face(s)"),
        );
        added
    }

    pub fn font_families(&self) -> Vec<String> {
        self.fonts.families()
    }

    pub fn project(&self) -> Result<&Project, SessionError> {
        self.project.as_ref().ok_or(SessionError::NoProject)
    }

    fn project_mut(&mut self) -> Result<&mut Project, SessionError> {
        self.bump_work_gen();
        self.project.as_mut().ok_or(SessionError::NoProject)
    }

    /// Mutable access for mutations that only touch `project.volumes`, `image_overrides`, or
    /// `custom_assets` (or that manually invalidate `work_metrics_cache`) without rewriting `work`.
    pub(super) fn project_mut_preserving_work(&mut self) -> Result<&mut Project, SessionError> {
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
            scope: HistoryScope::default(),
            tree: TreeSnapshot::Unchanged,
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
            work_meta: None,
            asset_delta: AssetDeltaSnapshot::default(),
            replaced_asset_ids_delta: Vec::new(),
            accepted_words: None,
        })
    }

    fn capture_node_snapshot(
        &self,
        action: impl Into<String>,
        node_id: NodeId,
    ) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        let tree = match p.work().and_then(|w| w.find_node(node_id)) {
            Some(node) => TreeSnapshot::Nodes(vec![(node_id, node.clone())]),
            None => TreeSnapshot::Unchanged,
        };
        Some(ProjectSnapshot {
            action: action.into(),
            scope: HistoryScope::nodes(vec![node_id]),
            tree,
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
            work_meta: None,
            asset_delta: AssetDeltaSnapshot::default(),
            replaced_asset_ids_delta: Vec::new(),
            accepted_words: None,
        })
    }

    /// Captures a `Nodes` delta when `scope` targets a strict subset of pure leaf nodes (no
    /// children), falling back to `capture_full_snapshot` for whole-book or container scopes. The
    /// caller narrows the history scope to the nodes its report says changed.
    fn capture_scoped_text_snapshot(
        &self,
        action: impl Into<String>,
        scope: Option<&[NodeId]>,
        own_only: bool,
        only: Option<&[ChangeOccurrence]>,
    ) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        let work = p.work()?;
        // An occurrence identifies its exact owner. Expanding a part without prose would
        // capture its children but leave the edited part title out of Undo.
        let targets = match only {
            Some(occurrences) => Some(occurrences.iter().map(|o| o.node_id).collect()),
            None => nodes_in_scope(work, scope, own_only).ok().flatten(),
        };
        if let Some(ids) = targets {
            let node_map = work.node_map();
            let mut seen = HashSet::with_capacity(ids.len());
            let mut saved = Vec::with_capacity(ids.len());
            let mut all_leaves = true;
            for id in ids {
                if !seen.insert(id) {
                    continue;
                }
                match node_map.get(&id).copied() {
                    Some(node) if node.children.is_empty() => saved.push((id, node.clone())),
                    _ => {
                        all_leaves = false;
                        break;
                    }
                }
            }
            if all_leaves && saved.len() < node_map.len() {
                return Some(ProjectSnapshot {
                    action: action.into(),
                    scope: HistoryScope::whole_book(),
                    tree: TreeSnapshot::Nodes(saved),
                    volumes: p.volumes.clone(),
                    image_overrides: p.image_overrides.clone(),
                    work_meta: None,
                    asset_delta: AssetDeltaSnapshot::default(),
                    replaced_asset_ids_delta: Vec::new(),
                    accepted_words: None,
                });
            }
        }
        self.capture_full_snapshot(action)
    }

    fn capture_full_snapshot(&self, action: impl Into<String>) -> Option<ProjectSnapshot> {
        let p = self.project.as_ref()?;
        let tree = match p.work() {
            Some(w) => TreeSnapshot::Full(w.tree.clone()),
            None => TreeSnapshot::Unchanged,
        };
        Some(ProjectSnapshot {
            action: action.into(),
            scope: HistoryScope::whole_book(),
            tree,
            volumes: p.volumes.clone(),
            image_overrides: p.image_overrides.clone(),
            work_meta: None,
            asset_delta: AssetDeltaSnapshot::default(),
            replaced_asset_ids_delta: Vec::new(),
            accepted_words: None,
        })
    }

    pub(super) fn capture_work_meta_snapshot(&self) -> Option<WorkMetadataSnapshot> {
        let work = self.project.as_ref()?.work()?;
        Some(WorkMetadataSnapshot {
            metadata: work.metadata.clone(),
            cover: work.assets.cover.clone(),
            source_format: work.source_format,
            source_page_direction: work.source_page_direction,
            source_writing_mode: work.source_writing_mode,
            detected_language: work.detected_language.clone(),
            import_warnings: work.import_warnings.clone(),
            structured_import_warnings: work.structured_import_warnings.clone(),
            replaced_asset_ids: work.replaced_asset_ids.clone(),
            replaced_asset_source_hashes: work.replaced_asset_source_hashes.clone(),
            structure_decision: work.structure_decision.clone(),
        })
    }

    /// Pushes `snap` onto the undo stack, clearing redo and strictly enforcing
    /// `max_undo_asset_bytes`. Returns `true` when the snapshot exceeded the
    /// asset memory budget and history had to be dropped cleanly.
    pub(super) fn push_snapshot(&mut self, snap: ProjectSnapshot) -> bool {
        let prev_excluded = self.exclusions.clone();
        self.push_snapshot_with_meta(snap, prev_excluded)
    }

    pub(super) fn push_snapshot_with_meta(
        &mut self,
        snap: ProjectSnapshot,
        exclusions: ChapterExclusions,
    ) -> bool {
        if snap.asset_delta.asset_bytes() > self.max_undo_asset_bytes {
            self.undo_stack.clear();
            self.redo_stack.clear();
            return true;
        }
        if self.undo_stack.len() == MAX_UNDO_DEPTH {
            self.undo_stack.pop_front();
        }
        self.undo_stack
            .push_back(HistoryEntry::new(snap, exclusions));
        self.redo_stack.clear();
        self.trim_history_budgets();
        false
    }

    pub(super) fn prune_structural_metadata(&mut self) {
        let Some(project) = self.project.as_ref() else {
            self.exclusions = ChapterExclusions::default();
            return;
        };
        let Some(work) = project.work() else {
            self.exclusions = ChapterExclusions::default();
            return;
        };
        if self.exclusions.ids.is_empty() {
            return;
        }
        let node_map = work.node_map();
        self.exclusions.prune(project, &node_map);
    }

    #[cfg(test)]
    pub(crate) fn set_max_undo_asset_bytes(&mut self, limit: usize) {
        self.max_undo_asset_bytes = limit;
    }

    fn trim_history_budgets(&mut self) {
        self.trim_asset_history_with_limit(self.max_undo_asset_bytes);
        self.trim_text_history_with_limit(MAX_UNDO_TEXT_BYTES);
    }

    fn trim_asset_history_with_limit(&mut self, max_bytes: usize) {
        self.trim_budget_with_limit(max_bytes, |e| e.cached_asset_bytes);
    }

    fn total_history_asset_bytes(&self) -> usize {
        self.undo_stack
            .iter()
            .chain(self.redo_stack.iter())
            .map(|e| e.cached_asset_bytes)
            .fold(0usize, usize::saturating_add)
    }

    fn trim_text_history_with_limit(&mut self, max_bytes: usize) {
        self.trim_budget_with_limit(max_bytes, |e| e.cached_text_bytes);
    }

    fn trim_budget_with_limit(
        &mut self,
        max_bytes: usize,
        measure: impl Fn(&HistoryEntry) -> usize,
    ) {
        let mut total: usize = self
            .undo_stack
            .iter()
            .chain(self.redo_stack.iter())
            .map(&measure)
            .sum();
        // Drop the oldest contiguous prefix through each evicted heavy snapshot so delta chains
        // never lose an interior transition, while keeping at least the newest undo/redo step.
        while total > max_bytes {
            if let Some(idx) = self
                .undo_stack
                .iter()
                .enumerate()
                .take(self.undo_stack.len().saturating_sub(1))
                .find_map(|(i, s)| (measure(s) > 0).then_some(i))
            {
                for removed in self.undo_stack.drain(..=idx) {
                    total = total.saturating_sub(measure(&removed));
                }
                continue;
            }
            if let Some(idx) = self
                .redo_stack
                .iter()
                .enumerate()
                .take(self.redo_stack.len().saturating_sub(1))
                .find_map(|(i, s)| (measure(s) > 0).then_some(i))
            {
                for removed in self.redo_stack.drain(..=idx) {
                    total = total.saturating_sub(measure(&removed));
                }
                continue;
            }
            break;
        }
    }

    pub(super) fn apply_snapshot_to_project(
        &mut self,
        snap: ProjectSnapshot,
    ) -> Result<(String, ProjectSnapshot), SessionError> {
        let mutates_work = !matches!(snap.tree, TreeSnapshot::Unchanged)
            || !snap.asset_delta.remove_asset_ids.is_empty()
            || !snap.asset_delta.restore_assets.is_empty()
            || snap.work_meta.is_some()
            || !snap.replaced_asset_ids_delta.is_empty();
        if mutates_work {
            self.bump_work_gen();
        }
        let project = self.project.as_mut().ok_or(SessionError::NoProject)?;
        let action = snap.action;
        let inverse_tree = match snap.tree {
            TreeSnapshot::Unchanged => TreeSnapshot::Unchanged,
            TreeSnapshot::Nodes(saved_nodes) => {
                let mut inv = Vec::with_capacity(saved_nodes.len());
                if let Some(work) = project.work_mut() {
                    if saved_nodes.len() <= 1 {
                        for (nid, saved_node) in saved_nodes {
                            if let Some(slot) = work.find_node_mut(nid) {
                                let prev = std::mem::replace(slot, saved_node);
                                inv.push((nid, prev));
                            }
                        }
                    } else {
                        let mut pending: HashMap<NodeId, LiteraryNode> =
                            saved_nodes.into_iter().collect();
                        fn swap_walk(
                            nodes: &mut [LiteraryNode],
                            pending: &mut HashMap<NodeId, LiteraryNode>,
                            inv: &mut Vec<(NodeId, LiteraryNode)>,
                        ) {
                            for node in nodes {
                                if pending.is_empty() {
                                    return;
                                }
                                if let Some(saved_node) = pending.remove(&node.id) {
                                    let nid = node.id;
                                    let prev = std::mem::replace(node, saved_node);
                                    inv.push((nid, prev));
                                } else if !node.children.is_empty() {
                                    swap_walk(&mut node.children, pending, inv);
                                }
                            }
                        }
                        swap_walk(&mut work.tree, &mut pending, &mut inv);
                    }
                }
                TreeSnapshot::Nodes(inv)
            }
            TreeSnapshot::Full(saved_tree) => match project.work_mut() {
                Some(work) => {
                    let prev = std::mem::replace(&mut work.tree, saved_tree);
                    // Preserve monotonic `next_node_id` high-water mark (never revert downward).
                    fn max_id(nodes: &[LiteraryNode]) -> u32 {
                        nodes
                            .iter()
                            .map(|n| n.id.0.max(max_id(&n.children)))
                            .max()
                            .unwrap_or(0)
                    }
                    // Text-only history allocates no IDs. Materializing an absent
                    // high-water mark would make Undo grow a full archive.
                    let restored = max_id(&work.tree);
                    if restored != max_id(&prev) {
                        let needed = restored.saturating_add(1);
                        if needed > work.next_node_id.unwrap_or(0) {
                            work.next_node_id = Some(needed);
                        }
                    }
                    TreeSnapshot::Full(prev)
                }
                None => TreeSnapshot::Unchanged,
            },
            TreeSnapshot::Split(seams) => match project.work_mut() {
                Some(work) => {
                    seams.split(work);
                    TreeSnapshot::Merge(seams)
                }
                None => TreeSnapshot::Unchanged,
            },
            TreeSnapshot::Merge(seams) => match project.work_mut() {
                Some(work) => {
                    seams.merge(work);
                    TreeSnapshot::Split(seams)
                }
                None => TreeSnapshot::Unchanged,
            },
        };
        let mut inverse_delta = AssetDeltaSnapshot::default();
        if let Some(work) = project.work_mut() {
            // 1. Remove added book assets (moving removed bytes into inverse.restore_assets).
            for aid in snap.asset_delta.remove_asset_ids {
                if let Some(removed) = work.assets.items.remove(&aid) {
                    inverse_delta.restore_assets.push((aid, removed));
                }
            }
            // 2. Restore overwritten or removed book assets.
            for (aid, saved_asset) in snap.asset_delta.restore_assets {
                match work.assets.items.insert(aid.clone(), saved_asset) {
                    Some(prev) => inverse_delta.restore_assets.push((aid, prev)),
                    None => inverse_delta.remove_asset_ids.push(aid),
                }
            }
        }
        // 3. Symmetric custom asset delta (for promoted chrome assets / future Replace Source).
        for aid in snap.asset_delta.custom_assets_added {
            if let Some(removed) = project.custom_assets.items.remove(&aid) {
                inverse_delta.restore_custom_assets.push((aid, removed));
            }
        }
        for (aid, saved_asset) in snap.asset_delta.restore_custom_assets {
            match project.custom_assets.items.insert(aid.clone(), saved_asset) {
                Some(prev) => inverse_delta.restore_custom_assets.push((aid, prev)),
                None => inverse_delta.custom_assets_added.push(aid),
            }
        }
        // 4. Swap `Work` metadata/warnings without ever decreasing `work.next_node_id`.
        let inverse_work_meta = match (snap.work_meta, project.work_mut()) {
            (Some(saved_meta), Some(work)) => Some(WorkMetadataSnapshot {
                metadata: std::mem::replace(&mut work.metadata, saved_meta.metadata),
                cover: std::mem::replace(&mut work.assets.cover, saved_meta.cover),
                source_format: std::mem::replace(&mut work.source_format, saved_meta.source_format),
                source_page_direction: std::mem::replace(
                    &mut work.source_page_direction,
                    saved_meta.source_page_direction,
                ),
                source_writing_mode: std::mem::replace(
                    &mut work.source_writing_mode,
                    saved_meta.source_writing_mode,
                ),
                detected_language: std::mem::replace(
                    &mut work.detected_language,
                    saved_meta.detected_language,
                ),
                import_warnings: std::mem::replace(
                    &mut work.import_warnings,
                    saved_meta.import_warnings,
                ),
                structured_import_warnings: std::mem::replace(
                    &mut work.structured_import_warnings,
                    saved_meta.structured_import_warnings,
                ),
                replaced_asset_ids: std::mem::replace(
                    &mut work.replaced_asset_ids,
                    saved_meta.replaced_asset_ids,
                ),
                replaced_asset_source_hashes: std::mem::replace(
                    &mut work.replaced_asset_source_hashes,
                    saved_meta.replaced_asset_source_hashes,
                ),
                structure_decision: std::mem::replace(
                    &mut work.structure_decision,
                    saved_meta.structure_decision,
                ),
            }),
            _ => None,
        };
        // 5. Symmetrically swap lightweight `replaced_asset_ids` + original source-hash deltas.
        let mut inverse_replaced_delta = Vec::with_capacity(snap.replaced_asset_ids_delta.len());
        if let Some(work) = project.work_mut() {
            for delta in snap.replaced_asset_ids_delta {
                let cur_present = work.replaced_asset_ids.contains(&delta.asset_id);
                let cur_hash = work
                    .replaced_asset_source_hashes
                    .get(&delta.asset_id)
                    .cloned();
                if delta.was_replaced {
                    work.replaced_asset_ids.insert(delta.asset_id.clone());
                } else {
                    work.replaced_asset_ids.remove(&delta.asset_id);
                }
                match delta.prev_source_hash {
                    Some(h) => {
                        work.replaced_asset_source_hashes
                            .insert(delta.asset_id.clone(), h);
                    }
                    None => {
                        work.replaced_asset_source_hashes.remove(&delta.asset_id);
                    }
                }
                inverse_replaced_delta.push(ReplacedAssetMetaDelta {
                    asset_id: delta.asset_id,
                    was_replaced: cur_present,
                    prev_source_hash: cur_hash,
                });
            }
        }
        let inverse_volumes = std::mem::replace(&mut project.volumes, snap.volumes);
        let inverse_images = std::mem::replace(&mut project.image_overrides, snap.image_overrides);
        let inverse_accepted_words = snap
            .accepted_words
            .map(|prev| std::mem::replace(&mut project.accepted_words, prev));
        Ok((
            action.clone(),
            ProjectSnapshot {
                action,
                scope: snap.scope,
                tree: inverse_tree,
                volumes: inverse_volumes,
                image_overrides: inverse_images,
                work_meta: inverse_work_meta,
                asset_delta: inverse_delta,
                replaced_asset_ids_delta: inverse_replaced_delta,
                accepted_words: inverse_accepted_words,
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
            let (action, redo_entry) = self.step_history(changes::HistoryStep::Undo)?;
            let scope = redo_entry.snap.scope.clone();
            let mut structured_warnings = Vec::new();
            // Strictly bound combined undo + redo asset bytes <= max_undo_asset_bytes.
            if redo_entry.snap.asset_delta.asset_bytes() > self.max_undo_asset_bytes {
                self.redo_stack.clear();
                structured_warnings
                    .push(StructuredWarning::from(WarningDetail::UndoBudgetExceeded));
            } else {
                if self.redo_stack.len() == MAX_UNDO_DEPTH {
                    self.redo_stack.pop_front();
                }
                self.redo_stack.push_back(redo_entry);
                self.trim_history_budgets();
                if self.total_history_asset_bytes() > self.max_undo_asset_bytes {
                    self.redo_stack.clear();
                    structured_warnings
                        .push(StructuredWarning::from(WarningDetail::UndoBudgetExceeded));
                }
            }
            let warnings = structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();
            Ok(UndoReport {
                reverted_action: action,
                scope,
                remaining_undo_depth: self.undo_stack.len(),
                redo_depth: self.redo_stack.len(),
                warnings,
                structured_warnings,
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
            let (action, undo_entry) = self.step_history(changes::HistoryStep::Redo)?;
            let scope = undo_entry.snap.scope.clone();
            let mut structured_warnings = Vec::new();
            if undo_entry.snap.asset_delta.asset_bytes() > self.max_undo_asset_bytes {
                self.undo_stack.clear();
                structured_warnings
                    .push(StructuredWarning::from(WarningDetail::UndoBudgetExceeded));
            } else {
                if self.undo_stack.len() == MAX_UNDO_DEPTH {
                    self.undo_stack.pop_front();
                }
                self.undo_stack.push_back(undo_entry);
                self.trim_history_budgets();
                if self.total_history_asset_bytes() > self.max_undo_asset_bytes {
                    self.undo_stack.clear();
                    structured_warnings
                        .push(StructuredWarning::from(WarningDetail::UndoBudgetExceeded));
                }
            }
            let warnings = structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();
            Ok(RedoReport {
                reapplied_action: action,
                scope,
                undo_depth: self.undo_stack.len(),
                remaining_redo_depth: self.redo_stack.len(),
                warnings,
                structured_warnings,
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

    /// Computes remaining project archive headroom (bytes) below the active runtime archive ceiling
    /// after accounting for book assets, referenced custom assets, referenced fonts, and a 4 MiB
    /// manifest reserve.
    pub fn project_archive_headroom_bytes(&self) -> Result<i64, SessionError> {
        let project = self.project()?;
        let book_bytes = project.work().map_or_else(
            || project.source_pdf_bytes().map_or(0, <[u8]>::len),
            |w| w.assets.total_bytes(),
        );
        let ref_custom = project.referenced_custom_asset_ids();
        let custom_bytes: usize = project
            .custom_assets
            .items
            .iter()
            .filter(|(id, _)| ref_custom.contains(*id))
            .map(|(_, a)| a.bytes.len())
            .sum();
        let font_bytes = self.referenced_custom_font_bytes(project);
        let manifest_headroom: usize = 4 * 1024 * 1024;
        let framing_excess = project
            .work()
            .map_or(0, |work| {
                crate::archive::estimate_zip_framing_bytes(
                    false,
                    work,
                    &project.custom_assets,
                    &project.custom_fonts,
                    self.archive_total_limit_bytes > 2 * 1024 * 1024 * 1024,
                )
            })
            .saturating_sub(crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES);
        let used = book_bytes
            .saturating_add(custom_bytes)
            .saturating_add(font_bytes)
            .saturating_add(manifest_headroom)
            .saturating_add(framing_excess);
        Ok(self.archive_total_limit_bytes as i64 - used as i64)
    }

    /// Validates that adding `delta_bytes` to the active project stays within the active runtime
    /// archive ceiling (returns remaining headroom after delta).
    pub(super) fn check_project_archive_headroom(
        &self,
        delta_bytes: i64,
    ) -> Result<i64, SessionError> {
        let headroom = self.project_archive_headroom_bytes()?;
        if delta_bytes > headroom {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: self.archive_total_limit_bytes / (1024 * 1024),
            });
        }
        Ok(headroom - delta_bytes)
    }

    /// Validates that storing `new_bytes` for custom asset `id` stays within
    /// `MAX_ARCHIVE_TOTAL_BYTES`, subtracting any currently referenced bytes for `id` that
    /// would be replaced.
    pub fn check_custom_asset_headroom(
        &self,
        id: &AssetId,
        new_bytes: usize,
    ) -> Result<(), SessionError> {
        self.check_custom_asset_delta(id, new_bytes).map(drop)
    }

    /// Library items retain the usual asset allowance. Only items in the archive
    /// also need to account for their serialized ID and MIME type.
    fn check_custom_asset_delta(
        &self,
        id: &AssetId,
        new_bytes: usize,
    ) -> Result<Option<i64>, SessionError> {
        let project = self.project()?;
        let referenced = project.image_overrides.contains_key(id)
            || project.referenced_custom_asset_ids().contains(id);
        let old_bytes = project
            .custom_assets
            .get(id)
            .filter(|_| referenced)
            .map_or(0, |a| a.bytes.len());
        let delta = new_bytes as i64 - old_bytes as i64;
        self.check_project_archive_headroom(delta)?;
        Ok(referenced.then_some(delta))
    }

    pub fn add_custom_asset(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<AssetId, SessionError> {
        let sw = Stopwatch::start();
        let byte_len = bytes.len();
        let raw_mime = mime.into();
        let key_str = id.into();
        let res = (|| {
            self.require_editable_work("add_custom_asset")?;
            let (canonical_mime, dims) = validate_and_decode_image_asset(&raw_mime, &bytes)?;
            let check_id = AssetId(key_str.clone());
            self.check_craft_upload_capacity(&check_id, canonical_mime, byte_len)?;
            let project = self.project_mut()?;
            let aid =
                project
                    .custom_assets
                    .insert_with_dims(key_str, canonical_mime, bytes, Ok(dims));
            self.invalidate_rendering();
            Ok(aid)
        })();
        self.record_result("add_custom_asset", &sw, res, |_| {
            format!("stored custom asset ({byte_len} bytes)")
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

fn estimate_inline_bytes(inline: &Inline) -> usize {
    let base = std::mem::size_of::<Inline>();
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => base + s.len(),
        Inline::Ruby {
            base: b,
            annotation,
        } => base + b.len() + annotation.len(),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            base + children.iter().map(estimate_inline_bytes).sum::<usize>()
        }
        Inline::LineBreak => base,
    }
}

fn estimate_block_bytes(block: &Block) -> usize {
    let base = std::mem::size_of::<Block>();
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            base + content.iter().map(estimate_inline_bytes).sum::<usize>()
        }
        Block::Preformatted { content, language } => {
            base + content.iter().map(estimate_inline_bytes).sum::<usize>()
                + language.as_ref().map_or(0, String::len)
        }
        Block::SceneBreak => base,
        Block::BlockQuote(children) => {
            base + children.iter().map(estimate_block_bytes).sum::<usize>()
        }
        Block::List { items, .. } => {
            base + items
                .iter()
                .flat_map(|item| item.iter())
                .map(estimate_inline_bytes)
                .sum::<usize>()
        }
        Block::Table { headers, rows } => {
            base + headers
                .iter()
                .flat_map(|cell| cell.iter())
                .map(estimate_inline_bytes)
                .sum::<usize>()
                + rows
                    .iter()
                    .flat_map(|row| row.iter())
                    .flat_map(|cell| cell.iter())
                    .map(estimate_inline_bytes)
                    .sum::<usize>()
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => base + asset_id.0.len() + alt.len() + caption.as_ref().map_or(0, String::len),
    }
}

fn estimate_node_bytes(node: &LiteraryNode) -> usize {
    std::mem::size_of::<LiteraryNode>()
        + node.title.len()
        + node.blocks.iter().map(estimate_block_bytes).sum::<usize>()
        + node.children.iter().map(estimate_node_bytes).sum::<usize>()
}

fn estimate_tree_snapshot_bytes(tree: &TreeSnapshot) -> usize {
    match tree {
        TreeSnapshot::Unchanged => 0,
        TreeSnapshot::Nodes(nodes) => nodes.iter().map(|(_, n)| estimate_node_bytes(n)).sum(),
        TreeSnapshot::Full(nodes) => nodes.iter().map(estimate_node_bytes).sum(),
        TreeSnapshot::Split(seams) | TreeSnapshot::Merge(seams) => {
            seams.blocks().map(estimate_block_bytes).sum::<usize>()
                + seams.title_bytes()
                + seams.guest_count() * std::mem::size_of::<crate::structure::seams::Seam>()
        }
    }
}

fn ascii_slug(raw: &str) -> String {
    let slug = crate::slugify_ascii(raw, 40);
    if slug.is_empty() {
        "quire".to_string()
    } else {
        slug
    }
}

fn prune_occurrence_caption_overrides_for_node(
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    node_id: NodeId,
) {
    for spec in image_overrides.values_mut() {
        if spec.occurrence_caption_overrides.is_empty() {
            continue;
        }
        spec.occurrence_caption_overrides.retain(|key, _| {
            match ImageSpec::parse_occurrence_key(key) {
                Some((nid, _)) => nid != node_id,
                None => true,
            }
        });
    }
}

fn summarize_siblings(
    nodes: &[LiteraryNode],
    preceding_sibling: Option<&LiteraryNode>,
    owner_volumes: &HashMap<NodeId, usize>,
    resolved_titles: &HashMap<NodeId, String>,
    own_words: &HashMap<NodeId, usize>,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> Vec<NodeSummary> {
    nodes
        .iter()
        .enumerate()
        .map(|(idx, node)| {
            let prev = if idx == 0 {
                preceding_sibling
            } else {
                nodes.get(idx - 1)
            };
            let can_merge = crate::structure::can_merge_with_previous(node, prev, owner_volumes);
            let display_title = node
                .title
                .trim()
                .is_empty()
                .then(|| resolved_titles.get(&node.id).cloned())
                .flatten();
            let children = summarize_siblings(
                &node.children,
                None,
                owner_volumes,
                resolved_titles,
                own_words,
                image_overrides,
            );
            NodeSummary {
                id: node.id,
                kind: node.kind,
                title: node.title.clone(),
                display_title,
                word_count: own_words.get(&node.id).copied().unwrap_or(0)
                    + children.iter().map(|child| child.word_count).sum::<usize>(),
                block_count: node.blocks.len(),
                opening_letter: crate::typeset::markup::opening_letter(node, image_overrides)
                    .map(|ch| ch.to_string()),
                can_merge_with_previous: can_merge,
                children,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::export_project_archive;
    use crate::model::{Block, Inline, NodeKind, Work, WorkMetadata};

    #[test]
    fn history_scope_above_the_node_limit_reports_the_whole_book() {
        let limit = crate::policy::MAX_HISTORY_SCOPE_NODES;
        let ids = |n: usize| (1..=n as u32).map(NodeId).collect::<Vec<_>>();
        assert_eq!(
            HistoryScope::nodes(ids(limit)).node_ids.map(|v| v.len()),
            Some(limit)
        );
        assert_eq!(
            HistoryScope::nodes(ids(limit + 1)),
            HistoryScope::whole_book()
        );
        assert!(!HistoryScope::nodes(Vec::new()).affects_text);
    }

    fn make_svg(size: u32) -> Vec<u8> {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='{size}' height='{size}'><rect width='{size}' height='{size}'/></svg>"
        )
        .into_bytes()
    }

    fn make_session_with_asset(
        initial_text: &str,
        asset_id: &str,
        asset_bytes: Vec<u8>,
    ) -> QuireSession {
        let mut assets = AssetStore::default();
        assets.insert(asset_id, "image/svg+xml", asset_bytes);
        let work = Work {
            metadata: WorkMetadata {
                title: "Undo History Integrity".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text(initial_text.into())]),
                    Block::Image {
                        asset_id: AssetId(asset_id.into()),
                        alt: "fig".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();
        let mut session = QuireSession::new();
        session.load_project_archive(&archive).unwrap();
        session
    }

    /// One reading of the text feeds the book total, the volume estimates and the tree.
    #[test]
    fn structure_report_word_counts_match_the_manuscript() {
        let chapter = |id: u32, words: usize, children: Vec<LiteraryNode>| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: format!("Chapter {id}"),
            blocks: vec![Block::paragraph(vec![Inline::Text("word ".repeat(words))])],
            children,
        };
        let work = Work {
            tree: vec![
                chapter(
                    1,
                    40,
                    vec![chapter(2, 30, Vec::new()), chapter(3, 7, Vec::new())],
                ),
                chapter(4, 25, Vec::new()),
            ],
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(work), AssetStore::default());
        session
            .set_physical_splits(
                [vec![NodeId(1), NodeId(2), NodeId(3)], vec![NodeId(4)]]
                    .into_iter()
                    .map(|node_ids| crate::structure::PhysicalSplitSpec {
                        title: "Book".into(),
                        subtitle: None,
                        author_line: None,
                        node_ids,
                        include_toc: None,
                        toc: None,
                    })
                    .collect(),
            )
            .unwrap();

        for words in [25usize, 60] {
            if words != 25 {
                session
                    .edit_block(NodeId(4), 0, "word ".repeat(words))
                    .unwrap();
            }
            let report = session.inspect_structure(0, 10).unwrap();
            let work = session.project().unwrap().work().unwrap();
            assert_eq!(report.total_words, 77 + words);
            assert_eq!(report.total_words, work.total_words());
            let tree: Vec<_> = report.tree.iter().map(|n| n.word_count).collect();
            assert_eq!(tree, [77, words]);
            let children: Vec<_> = report.tree[0]
                .children
                .iter()
                .map(|n| n.word_count)
                .collect();
            assert_eq!(children, [30, 7]);
            let volumes: Vec<_> = report.volumes.iter().map(|v| v.word_count).collect();
            assert_eq!(volumes, [77, words]);
        }
    }

    #[test]
    fn review_targets_survive_rendering_changes_but_never_hide_a_manuscript_edit() {
        let mut book = make_session_with_asset("A... B...", "fig", make_svg(12));
        let initial = book.state_version();
        for justify in [false, true, false] {
            book.set_typography(
                1,
                TypographyPatch {
                    justify: Some(justify),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        assert!(book.ensure_custom_asset("leaf", "image/svg+xml", make_svg(20)));
        let report = book.inspect_structure(0, 0).unwrap();
        assert!(report.state_version > initial);
        assert_eq!(report.review_version, initial);
        assert!(book.check_expected_state_version(Some(initial)).is_err());

        for action in ["edit", "undo", "redo", "title"] {
            match action {
                "edit" => {
                    book.replace_text(None, "A...", "A!", true, false, false)
                        .unwrap();
                }
                "undo" => {
                    book.undo().unwrap();
                }
                "redo" => {
                    book.redo().unwrap();
                }
                _ => book
                    .update_node(NodeId(1), Some("New title".into()), None, None)
                    .unwrap(),
            }
            let changed = book.state_version();
            assert_eq!(
                book.inspect_structure(0, 0).unwrap().review_version,
                changed
            );
            book.clear_fonts();
            let viewed = book.inspect_structure(0, 0).unwrap();
            assert!(viewed.state_version > changed);
            assert_eq!(viewed.review_version, changed);
        }
    }

    #[test]
    fn exclusion_only_update_keeps_no_node_text_in_history() {
        let work = Work {
            tree: (1..=3)
                .map(|i| LiteraryNode {
                    id: NodeId(i),
                    kind: NodeKind::Chapter,
                    title: format!("Chapter {i}"),
                    blocks: vec![Block::paragraph(vec![Inline::Text("x".repeat(4096))])],
                    children: Vec::new(),
                })
                .collect(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();
        let mut session = QuireSession::new();
        session.load_project_archive(&archive).unwrap();

        session
            .update_node(NodeId(2), None, None, Some(true))
            .unwrap();
        let step = &session.undo_stack.back().unwrap().snap;
        assert_eq!(step.action, "set_node_excluded");
        assert_eq!(estimate_tree_snapshot_bytes(&step.tree), 0);

        session
            .update_node(NodeId(1), Some("Renamed".into()), None, None)
            .unwrap();
        assert!(estimate_tree_snapshot_bytes(&session.undo_stack.back().unwrap().snap.tree) > 0);

        // A title that already matches leaves an exclusion-only step.
        session
            .update_node(NodeId(3), Some("Chapter 3".into()), None, Some(true))
            .unwrap();
        let step = &session.undo_stack.back().unwrap().snap;
        assert_eq!(step.action, "set_node_excluded");
        assert_eq!(estimate_tree_snapshot_bytes(&step.tree), 0);

        session.undo().unwrap();
        session.undo().unwrap();
        session.undo().unwrap();
        let volumes = &session.project().unwrap().volumes;
        assert!(volumes.iter().any(|v| v.node_ids.contains(&NodeId(2))));
    }

    /// The markup each book prints, by book id.
    fn printed_markup(session: &QuireSession) -> BTreeMap<u32, String> {
        let project = session.project().unwrap();
        let work = project.work().unwrap();
        let numbers = project.chapter_numbers();
        project
            .volumes
            .iter()
            .map(|book| {
                let nodes: Vec<&LiteraryNode> = work
                    .expand_node_ids(&book.node_ids)
                    .unwrap()
                    .iter()
                    .map(|id| work.find_node(*id).unwrap())
                    .collect();
                let markup = crate::typeset::markup::generate_typst_source_with_options(
                    work,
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
                (book.id, markup)
            })
            .collect()
    }

    #[test]
    fn leaving_out_a_chapter_drops_every_cached_book_whose_print_changes() {
        crate::testkit::run_seeded("exclusion_cache_follows_numbers", 32, |_, rng| {
            let mut next_id = 1u32;
            let mut tree = Vec::new();
            for _ in 0..2 + rng.range(5) {
                let mut chapter = || {
                    next_id += 1;
                    LiteraryNode {
                        id: NodeId(next_id),
                        kind: NodeKind::Chapter,
                        // An untitled chapter prints its number in its title.
                        title: String::new(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("Text.".into())])],
                        children: Vec::new(),
                    }
                };
                if rng.bool_pct(30) {
                    let children = vec![chapter(), chapter()];
                    tree.push(LiteraryNode {
                        id: NodeId(1000 + tree.len() as u32),
                        kind: NodeKind::Part,
                        title: "A Part".into(),
                        blocks: Vec::new(),
                        children,
                    });
                } else {
                    tree.push(chapter());
                }
            }
            let work = Work {
                tree,
                ..Default::default()
            };
            let leaves: Vec<NodeId> = work.reading_order_nodes().iter().map(|n| n.id).collect();
            let mut project = Project::from_work(work);
            let template = project.volumes[0].clone();
            let cut = 1 + rng.range(leaves.len() - 1);
            project.volumes = [&leaves[..cut], &leaves[cut..]]
                .iter()
                .enumerate()
                .map(|(i, ids)| PhysicalBook {
                    id: i as u32 + 1,
                    node_ids: ids.to_vec(),
                    ..template.clone()
                })
                .collect();
            let archive = export_project_archive(&project).unwrap();
            let mut session = QuireSession::new();
            session.load_project_archive(&archive).unwrap();

            for _ in 0..4 {
                let before = printed_markup(&session);
                // Stand in for a compiled book in each slot; eviction clears both maps together.
                for id in before.keys() {
                    session.compiled_limits_rev.insert(*id, 0);
                }
                let node = *rng.choose(&leaves);
                let excluded = rng.bool_pct(60);
                let _ = session.update_node(node, None, None, Some(excluded));
                let after = printed_markup(&session);
                for (id, markup) in &before {
                    if after.get(id) != Some(markup) {
                        assert!(
                            !session.compiled_limits_rev.contains_key(id),
                            "book {id} kept a stale compile after node {} became excluded={excluded}",
                            node.0
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn trim_asset_history_drops_contiguous_prefix_to_preserve_delta_undo_and_redo_consistency() {
        let fig = AssetId("OEBPS/fig1.svg".into());
        let svg_v0 = make_svg(10);
        let svg_v1 = make_svg(20);
        let svg_v2 = make_svg(30);

        let mut session = make_session_with_asset("text-v0", &fig.0, svg_v0.clone());

        session.edit_block(NodeId(1), 0, "text-v1".into()).unwrap();
        session
            .set_typography(
                1,
                TypographyPatch {
                    title: Some("Vol Title 1".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        session
            .replace_book_asset(&fig, "image/svg+xml", svg_v1.clone())
            .unwrap();
        session.edit_block(NodeId(1), 0, "text-v2".into()).unwrap();
        session
            .replace_book_asset(&fig, "image/svg+xml", svg_v2.clone())
            .unwrap();
        session.edit_block(NodeId(1), 0, "text-v3".into()).unwrap();
        assert_eq!(session.undo_stack.len(), 6);

        // Trim budget to fit one asset snapshot: drains undo[0..=2] so earlier text/volume deltas
        // cannot survive past the evicted asset delta.
        session.trim_asset_history_with_limit(svg_v1.len());
        assert_eq!(session.undo_stack.len(), 3);

        let state = |s: &QuireSession| -> (String, String, Vec<u8>) {
            let txt = s.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
                .text
                .clone();
            let vol_title = s.project().unwrap().volume(1).unwrap().title.clone();
            let bytes = s.get_asset(&fig).unwrap().1.to_vec();
            (txt, vol_title, bytes)
        };

        assert_eq!(
            state(&session),
            ("text-v3".into(), "Vol Title 1".into(), svg_v2.clone())
        );

        session.undo().unwrap();
        assert_eq!(
            state(&session),
            ("text-v2".into(), "Vol Title 1".into(), svg_v2.clone())
        );

        session.undo().unwrap();
        assert_eq!(
            state(&session),
            ("text-v2".into(), "Vol Title 1".into(), svg_v1.clone())
        );

        session.undo().unwrap();
        assert_eq!(
            state(&session),
            ("text-v1".into(), "Vol Title 1".into(), svg_v1.clone())
        );

        assert!(matches!(session.undo(), Err(SessionError::NothingToUndo)));
        assert_eq!(
            state(&session),
            ("text-v1".into(), "Vol Title 1".into(), svg_v1.clone())
        );

        // Symmetric redo-stack prefix trim: furthest future entries past the evicted asset delta
        // are dropped together while keeping the next contiguous redo transitions intact.
        let mut redo_session = make_session_with_asset("r-v0", &fig.0, svg_v0.clone());
        redo_session
            .replace_book_asset(&fig, "image/svg+xml", svg_v1.clone())
            .unwrap();
        redo_session
            .edit_block(NodeId(1), 0, "r-v1".into())
            .unwrap();
        redo_session
            .replace_book_asset(&fig, "image/svg+xml", svg_v2.clone())
            .unwrap();
        redo_session
            .edit_block(NodeId(1), 0, "r-v2".into())
            .unwrap();
        for _ in 0..4 {
            redo_session.undo().unwrap();
        }
        assert_eq!(redo_session.redo_stack.len(), 4);
        assert_eq!(state(&redo_session).0, "r-v0");
        assert_eq!(state(&redo_session).2, svg_v0);

        redo_session.trim_asset_history_with_limit(svg_v1.len());
        assert_eq!(redo_session.redo_stack.len(), 2);

        redo_session.redo().unwrap();
        assert_eq!(state(&redo_session).0, "r-v0");
        assert_eq!(state(&redo_session).2, svg_v1);

        redo_session.redo().unwrap();
        assert_eq!(state(&redo_session).0, "r-v1");
        assert_eq!(state(&redo_session).2, svg_v1);

        assert!(matches!(
            redo_session.redo(),
            Err(SessionError::NothingToRedo)
        ));
    }

    #[test]
    fn close_project_clears_book_state_while_preserving_session_fonts_and_settings() {
        use std::path::PathBuf;

        use crate::command::{CoreCommand, CoreOutput, InspectStructureArgs};

        let fig = AssetId("fig.svg".into());
        let mut session = make_session_with_asset("Hello world.", &fig.0, make_svg(120));

        // Register a real user font (from the workspace's bundled Liberation Serif) and tune
        // session-level settings that must survive closing the book.
        let font_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        let font_bytes = std::fs::read(&font_path).expect("read LiberationSerif-Regular.ttf");
        let added_faces = session.add_user_font_bytes("LiberationSerif-Regular.ttf", font_bytes);
        assert!(added_faces > 0);
        let families_before = session.font_families();
        assert!(!families_before.is_empty());

        session.set_memory_profile(MemoryProfile::Fast);
        session.set_max_compile_pages_override(Some(2500));

        // Populate undo/redo stacks and compile cache.
        session
            .edit_block(NodeId(1), 0, "Edited text.".into())
            .unwrap();
        session
            .edit_block(NodeId(1), 0, "Edited twice.".into())
            .unwrap();
        session.undo().unwrap();
        assert_eq!(session.undo_depth(), 1);
        assert_eq!(session.redo_depth(), 1);

        session.compile_and_inspect(1).unwrap();
        assert!(session.compiled_pdf(1).is_some());
        assert!(session.has_project());

        // Execute close via the Layer 2 CoreCommand bus.
        let out = session.execute(CoreCommand::CloseProject).unwrap();
        assert!(matches!(out, CoreOutput::Closed));

        assert!(!session.has_project());
        assert_eq!(session.undo_depth(), 0);
        assert_eq!(session.redo_depth(), 0);
        assert!(session.compiled_pdf(1).is_none());
        assert!(session.compiled_cache.is_empty());
        assert!(session.nudge_cache.is_none());
        assert!(session.archive_fonts.is_empty());
        assert!(session.get_asset(&fig).is_none());
        assert!(!session.has_custom_asset("orn-1"));

        // Session-level fonts and settings remain intact.
        assert_eq!(session.font_families(), families_before);
        assert_eq!(session.user_fonts.len(), 1);
        assert_eq!(session.memory_profile(), MemoryProfile::Fast);
        assert_eq!(session.max_compile_pages_override(), Some(2500));

        // Subsequent project commands fail cleanly with SessionError::NoProject.
        assert!(matches!(
            session.execute(CoreCommand::InspectStructure(
                InspectStructureArgs::default()
            )),
            Err(SessionError::NoProject)
        ));
        assert!(matches!(session.undo(), Err(SessionError::NoProject)));
        assert!(matches!(session.redo(), Err(SessionError::NoProject)));
        assert!(matches!(
            session.compile_and_inspect(1),
            Err(SessionError::NoProject)
        ));

        // Closing again when idle is an idempotent no-op.
        session.close_project();
        assert!(!session.has_project());
        assert_eq!(session.font_families(), families_before);
    }

    #[test]
    fn custom_asset_registration_sanitizes_crlf_mime_inputs() {
        let fig = AssetId("fig.svg".into());
        let mut session = make_session_with_asset("Hello.", &fig.0, make_svg(100));
        let svg = make_svg(64);
        let injected_svg_mime = "image/svg+xml\r\nX-Injected: yes\r\nSet-Cookie: pwn=1";

        let aid = session
            .add_custom_asset("orn-1", injected_svg_mime, svg.clone())
            .expect("valid SVG with poisoned MIME sanitizes cleanly");
        let (stored_mime, _) = session.get_asset(&aid).unwrap();
        assert_eq!(stored_mime, "image/svg+xml");

        assert!(session.ensure_custom_asset("orn-2", injected_svg_mime, svg));
        let (ensured_mime, _) = session.get_asset(&AssetId("orn-2".into())).unwrap();
        assert_eq!(ensured_mime, "image/svg+xml");
    }

    #[test]
    fn scoped_replace_uses_node_delta_and_text_history_respects_byte_budget() {
        let mut tree = Vec::new();
        for i in 1..=10u32 {
            tree.push(LiteraryNode {
                id: NodeId(i),
                kind: NodeKind::Chapter,
                title: format!("Chapter {i}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                    "alpha token in chapter {i} {}",
                    "x".repeat(400)
                ))])],
                children: Vec::new(),
            });
        }
        let work = Work {
            metadata: WorkMetadata {
                title: "Multi".into(),
                ..Default::default()
            },
            tree,
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(work), AssetStore::default());

        // Single-chapter replace captures a lightweight Nodes delta (1 node), not Full (10 nodes).
        let r = session
            .replace_text(Some(&[NodeId(1)]), "alpha", "beta", false, false, true)
            .expect("scoped replace");
        assert_eq!(r.replacements, 1);
        assert!(matches!(
            session.undo_stack.back().map(|e| &e.snap.tree),
            Some(TreeSnapshot::Nodes(nodes)) if nodes.len() == 1 && nodes[0].0 == NodeId(1)
        ));

        // Undo + redo round-trip restores chapter 1 accurately.
        session.undo().expect("undo scoped replace");
        assert!(
            session.project().unwrap().work().unwrap().tree[0].blocks[0]
                .plain_text()
                .contains("alpha")
        );
        session.redo().expect("redo scoped replace");
        assert!(
            session.project().unwrap().work().unwrap().tree[0].blocks[0]
                .plain_text()
                .contains("beta")
        );

        // Whole-book replace captures Full snapshots, and trimming enforces a byte budget while
        // preserving at least the newest undo step.
        for step in 0..5u32 {
            let from = if step == 0 {
                "token".to_string()
            } else {
                format!("tok{}", step - 1)
            };
            let _ = session
                .replace_text(None, &from, &format!("tok{step}"), false, false, true)
                .expect("whole-book replace");
        }
        let before = session.undo_stack.len();
        assert!(before >= 4);
        session.trim_text_history_with_limit(5_000);
        assert!(session.undo_stack.len() < before);
        assert!(!session.undo_stack.is_empty());
    }

    #[test]
    fn three_thousand_chapter_tree_operations_complete_and_match_continuations() {
        use crate::structure::{auto_split_physical_books, summarize_volumes};

        let mut tree = Vec::with_capacity(30);
        let mut next_id = 1u32;
        let mut all_leaves = Vec::with_capacity(3000);
        for v in 1..=30u32 {
            let vol_id = NodeId(next_id);
            next_id += 1;
            let mut chapters = Vec::with_capacity(100);
            for c in 1..=100u32 {
                let cid = NodeId(next_id);
                next_id += 1;
                all_leaves.push(cid);
                chapters.push(LiteraryNode {
                    id: cid,
                    kind: NodeKind::Chapter,
                    title: format!("Vol {v} Ch {c}"),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "The quick brown fox jumps over the lazy dog.".into(),
                    )])],
                    children: Vec::new(),
                });
            }
            tree.push(LiteraryNode {
                id: vol_id,
                kind: NodeKind::Volume,
                title: format!("Volume {v}"),
                blocks: Vec::new(),
                children: chapters,
            });
        }
        let work = Work {
            metadata: WorkMetadata {
                title: "Chronicle 3000".into(),
                ..Default::default()
            },
            tree,
            ..Default::default()
        };
        let mut project = Project::from_work(work);

        // Split into physical volumes spanning container boundaries to exercise continuations.
        let estimates =
            auto_split_physical_books(&mut project, &all_leaves, 120, None, None, None, false)
                .expect("auto_split on 3000 chapters");
        assert!(!estimates.is_empty());

        let summary = summarize_volumes(&project);
        assert_eq!(summary.len(), estimates.len());
        let total_chapters: usize = summary.iter().map(|v| v.chapter_count).sum();
        assert_eq!(total_chapters, 3000);

        // Exact equivalence: batch `containers_continued_all` matches single-volume `containers_continued_in`.
        let all_cont = project.containers_continued_all();
        for vol in &project.volumes {
            assert_eq!(
                all_cont.get(&vol.id).cloned().unwrap_or_default(),
                project.containers_continued_in(vol.id),
                "continued containers mismatch for volume {}",
                vol.id
            );
        }
    }

    #[test]
    fn export_test_print_supports_sextodecimo_single_chapter() {
        let mut session =
            make_session_with_asset("Hello Sextodecimo test print.", "fig", make_svg(32));
        let font_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        session.add_user_font_bytes(
            "LiberationSerif-Regular.ttf",
            std::fs::read(&font_path).expect("read bundled LiberationSerif"),
        );
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    format: Some(crate::model::ImpositionFormat::Sextodecimo),
                    ..Default::default()
                },
            )
            .expect("set Sextodecimo format");
        let pdf = session
            .export_test_print_pdf(1, Some(NodeId(1)), 1, true)
            .expect("Sextodecimo single-chapter imposed test print must succeed (32-page window)");
        assert!(pdf.starts_with(b"%PDF-"));
        // External preview_chapter_window still enforces the 1..=20 cap.
        assert!(
            session
                .preview_chapter_window(
                    1,
                    Some(NodeId(1)),
                    32,
                    0,
                    false,
                    crate::typeset::PreviewFormat::Svg,
                )
                .is_err()
        );
    }

    #[test]
    fn append_manuscript_undo_redo_preserves_node_ids_assets_and_enforces_asset_budget() {
        assert_eq!(MAX_UNDO_ASSET_BYTES, 128 * 1024 * 1024);

        let registry = crate::importer::ImporterRegistry::new().with_builtin_text_importers();
        let mut session = QuireSession::new();
        let base_md = "---\ntitle: Base\nlang: en\n---\n\n# Chapter One\n\nOpening paragraph.\n\n# Chapter Two\n\nSecond paragraph.\n";
        session
            .import_with_registry(&registry, Some("base.md"), base_md.as_bytes().to_vec())
            .expect("import base");

        // Attach NodeId-keyed layout bindings and divider assets to existing chapters.
        let project = session.project.as_mut().expect("project");
        project
            .work_mut()
            .unwrap()
            .assets
            .insert("custom/div", "image/svg+xml", make_svg(32));
        let existing_ids: Vec<NodeId> = project.work().unwrap().default_book_node_ids();
        assert_eq!(existing_ids.len(), 2);
        let first_id = existing_ids[0];
        let second_id = existing_ids[1];
        project.volumes[0].layout.chapter_overrides.insert(
            second_id,
            crate::model::ChapterOverride {
                leading_delta_pt: 0.5,
                ..Default::default()
            },
        );
        project.volumes[0]
            .layout
            .keep_with_next_blocks
            .insert(first_id, std::collections::BTreeSet::from([0]));
        project.volumes[0]
            .layout
            .divider_page_assets
            .insert(first_id, AssetId("custom/div".to_string()));
        let pre_next_id = project.work().unwrap().next_node_id;
        let pre_assets_len = project.work().unwrap().assets.len();

        // Append a Markdown file with a new chapter.
        let appended_md = "# Appended Tale\n\nNew words at the end.\n";
        let report = session
            .append_manuscript_with_registry(
                &registry,
                Some("bonus.md"),
                appended_md.as_bytes().to_vec(),
                crate::importer::AppendOptions {
                    mode: crate::importer::CombineMode::WrapAsParts,
                    target_volume_id: Some(1),
                    new_volume_title: None,
                    ..Default::default()
                },
            )
            .expect("append succeeds");
        assert_eq!(report.chapter_count, 3);

        {
            let proj = session.project.as_ref().unwrap();
            let work = proj.work().unwrap();
            let all_ids = work.default_book_node_ids();
            assert_eq!(all_ids.len(), 3);
            assert_eq!(all_ids[..2], existing_ids[..]);
            assert!(!existing_ids.contains(&all_ids[2]));
            assert!(
                proj.volumes[0]
                    .layout
                    .chapter_overrides
                    .contains_key(&second_id)
            );
            assert_eq!(
                proj.volumes[0].layout.keep_with_next_blocks.get(&first_id),
                Some(&std::collections::BTreeSet::from([0]))
            );
            assert_eq!(
                proj.volumes[0].layout.divider_page_assets.get(&first_id),
                Some(&AssetId("custom/div".to_string()))
            );
            assert!(work.next_node_id > pre_next_id);
        }
        let post_append_next_id = session
            .project
            .as_ref()
            .unwrap()
            .work()
            .unwrap()
            .next_node_id;

        // Undo removes appended nodes and assets without ever decreasing `next_node_id`.
        let undo_report = session.undo().expect("undo append");
        assert!(!undo_report.reverted_action.is_empty());
        assert!(undo_report.warnings.is_empty());
        {
            let proj = session.project.as_ref().unwrap();
            let work = proj.work().unwrap();
            assert_eq!(work.default_book_node_ids(), existing_ids);
            assert_eq!(work.assets.len(), pre_assets_len);
            assert_eq!(work.next_node_id, post_append_next_id);
            assert!(
                proj.volumes[0]
                    .layout
                    .chapter_overrides
                    .contains_key(&second_id)
            );
        }

        // Redo restores appended nodes cleanly.
        let redo_report = session.redo().expect("redo append");
        assert!(!redo_report.reapplied_action.is_empty());
        assert_eq!(
            session
                .project
                .as_ref()
                .unwrap()
                .work()
                .unwrap()
                .default_book_node_ids()
                .len(),
            3
        );

        // Verify combined undo/redo asset budget: when an appended asset exceeds `max_undo_asset_bytes`,
        // undo removes the asset cleanly, drops the oversized redo entry, and emits UndoBudgetExceeded.
        let mut session_budget = make_session_with_asset("Base text.", "img-base", make_svg(64));
        session_budget.set_max_undo_asset_bytes(256);

        let mut big_svg = make_svg(64);
        big_svg.extend_from_slice(&vec![b' '; 400]);
        assert!(big_svg.len() > 256);
        let mut incoming_assets = crate::model::AssetStore::default();
        incoming_assets.insert("img-base", "image/svg+xml", big_svg);
        let incoming_work = Work {
            metadata: WorkMetadata {
                title: "Big Bonus".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Bonus".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("img-base".into()),
                    alt: "Bonus".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            assets: incoming_assets,
            ..Default::default()
        };

        // Push append snapshot manually via `append_into` + `push_snapshot` (the exact path used by
        // `append_manuscript_with_registry`).
        let pre_snap = session_budget.capture_work_meta_snapshot();
        let prev_tree = session_budget
            .project
            .as_ref()
            .unwrap()
            .work()
            .unwrap()
            .tree
            .clone();
        let prev_volumes = session_budget.project.as_ref().unwrap().volumes.clone();
        let prev_overrides = session_budget
            .project
            .as_ref()
            .unwrap()
            .image_overrides
            .clone();
        let append_delta = crate::importer::append_into(
            session_budget.project.as_mut().unwrap(),
            incoming_work,
            crate::importer::AppendOptions::default(),
            Some("bonus.epub"),
        )
        .expect("append with colliding big asset");
        assert_eq!(append_delta.added_asset_ids.len(), 1);
        assert!(append_delta.added_asset_ids[0].0.starts_with("appended-"));

        // Forward undo snapshot stores only the asset key (0 asset bytes!).
        let dropped_push = session_budget.push_snapshot(ProjectSnapshot {
            action: "Append manuscript".into(),
            scope: HistoryScope::default(),
            tree: TreeSnapshot::Full(prev_tree),
            volumes: prev_volumes,
            image_overrides: prev_overrides,
            work_meta: pre_snap,
            asset_delta: AssetDeltaSnapshot {
                remove_asset_ids: append_delta.added_asset_ids.clone(),
                ..AssetDeltaSnapshot::default()
            },
            replaced_asset_ids_delta: Vec::new(),
            accepted_words: None,
        });
        assert!(!dropped_push);
        assert_eq!(session_budget.total_history_asset_bytes(), 0);

        // Undoing removes the 600-byte asset from `work.assets`; the inverse redo snapshot would
        // hold > 256 bytes, so the combined asset budget drops the redo entry and emits UndoBudgetExceeded.
        let undo_big = session_budget.undo().expect("undo big append");
        assert!(
            undo_big.structured_warnings.iter().any(|w| matches!(
                w.detail,
                Some(crate::warning_classify::WarningDetail::UndoBudgetExceeded)
            )),
            "expected UndoBudgetExceeded warning, got {:?}",
            undo_big.structured_warnings
        );
        assert!(
            session_budget.redo_stack.is_empty(),
            "oversized redo entry must be dropped cleanly"
        );
        assert!(
            session_budget.total_history_asset_bytes() <= 256,
            "combined undo + redo asset bytes must never exceed limit"
        );
        assert_eq!(
            session_budget
                .project
                .as_ref()
                .unwrap()
                .work()
                .unwrap()
                .assets
                .len(),
            1,
            "zero orphan assets may remain in work.assets after undo"
        );
    }

    #[test]
    fn replace_book_asset_emits_undo_budget_warning_on_history_wipe() {
        let mut assets = AssetStore::default();
        let svg_v1 = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100"/></svg>"#.to_vec();
        let svg_v2 = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><circle cx="100" cy="100" r="80"/></svg>"#.to_vec();
        assets.insert("fig1.svg", "image/svg+xml", svg_v1.clone());
        let work = Work {
            metadata: WorkMetadata {
                title: "Budget Replace".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("fig1.svg".into()),
                    alt: "Fig 1".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(work), AssetStore::default());
        // Tiny budget so replacing `fig1.svg` exceeds max_undo_asset_bytes and wipes history.
        session.set_max_undo_asset_bytes(32);

        let diag = session
            .replace_book_asset(&AssetId("fig1.svg".into()), "image/svg+xml", svg_v2)
            .expect("replace book asset");
        assert!(
            diag.structured_warnings.iter().any(|w| matches!(
                w.detail,
                Some(crate::warning_classify::WarningDetail::UndoBudgetExceeded)
            )),
            "push_snapshot history wipe must emit UndoBudgetExceeded instead of wiping silently: {:?}",
            diag.structured_warnings
        );
        assert_eq!(session.undo_depth(), 0);
    }

    #[test]
    fn append_into_validation_failure_rolls_back_project_cleanly() {
        let mut work = Work {
            metadata: WorkMetadata {
                title: "Base".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("First.".into())])],
                children: Vec::new(),
            }],
            next_node_id: Some(2),
            ..Default::default()
        };
        work.assets.insert("base.png", "image/png", vec![1, 2, 3]);
        let mut project = Project::from_work(work);
        // Corrupt a volume field so `project.validate()` returns Err after append mutations.
        project.volumes[0].paper_caliper_mm = f64::NAN;

        let mut incoming = Work {
            metadata: WorkMetadata {
                title: "Extra".into(),
                authors: vec!["New Author".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Two".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Second.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        incoming
            .assets
            .insert("extra.png", "image/png", vec![4, 5, 6]);

        let err = crate::importer::append_into(
            &mut project,
            incoming,
            crate::importer::AppendOptions::default(),
            Some("extra.md"),
        )
        .expect_err("invalid project must fail validate()");
        assert!(err.to_string().contains("paper_caliper_mm") || !err.to_string().is_empty());

        // Project must be completely rolled back: zero extra nodes, assets, authors, or volume node IDs.
        let w = project.work().unwrap();
        assert_eq!(w.tree.len(), 1);
        assert_eq!(w.assets.len(), 1);
        assert!(w.assets.get(&AssetId("extra.png".into())).is_none());
        assert!(w.metadata.authors.is_empty());
        assert_eq!(w.next_node_id, Some(2));
        assert_eq!(project.volumes[0].node_ids, vec![NodeId(1)]);
    }

    #[test]
    fn failed_append_rollback_preserves_state_version_staged_batch_and_single_trace() {
        let fig = AssetId("OEBPS/fig1.svg".into());
        let mut session = make_session_with_asset("Opening prose.", &fig.0, make_svg(24));
        let font_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        let font_bytes = std::fs::read(&font_path).expect("read LiberationSerif-Regular.ttf");
        session.add_font_bytes(font_bytes);
        session.compile_and_inspect(1).unwrap();
        let stage = session
            .stage_book_asset_batch(
                crate::images::AssetBatchPayload::Files(vec![
                    crate::images::StagedBatchFileInput {
                        filename: "fig1.svg".into(),
                        bytes: make_svg(48),
                        mime: Some("image/svg+xml".into()),
                        declared_size_bytes: None,
                    },
                ]),
                Some(1),
            )
            .expect("stage replacement batch");
        assert_eq!(stage.matched_count, 1);

        let ver_before = session.state_version();
        assert!(session.staged_asset_batch.is_some());
        assert!(session.compiled_pdf(1).is_some());

        let registry = crate::importer::ImporterRegistry::new().with_builtin_text_importers();

        // 1. Failed append inside `append_into` (missing target volume) must roll back
        // without bumping `state_version`, dropping `compiled_cache`, or clearing `staged_asset_batch`.
        let err = session
            .append_manuscript_with_registry(
                &registry,
                Some("extra.md"),
                b"# Bonus Chapter\n\nAppended text.\n".to_vec(),
                crate::importer::AppendOptions {
                    target_volume_id: Some(999),
                    ..Default::default()
                },
            )
            .expect_err("nonexistent target volume must fail append");
        assert!(matches!(err, SessionError::VolumeNotFound(999)));
        assert_eq!(session.state_version(), ver_before);
        assert!(session.staged_asset_batch.is_some());
        assert!(session.compiled_pdf(1).is_some());
        assert_eq!(session.undo_depth(), 0);

        // 2. Sniff rejection during append must emit exactly ONE privacy-safe trace record.
        session.clear_traces();
        let sniff_err = session
            .append_manuscript_with_registry(
                &registry,
                Some("secret-draft.doc"),
                vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1],
                crate::importer::AppendOptions::default(),
            )
            .expect_err("legacy .doc must fail sniff");
        assert_eq!(sniff_err.code(), crate::error::ErrorCode::InvalidInput);
        let traces = session.export_trace_report().traces;
        assert_eq!(
            traces.len(),
            1,
            "append sniff rejection must record exactly one trace, got: {traces:?}"
        );
        assert!(!traces[0].summary.contains("secret-draft"));
        assert_eq!(session.state_version(), ver_before);
        assert!(session.staged_asset_batch.is_some());
    }

    #[test]
    fn craft_replacements_follow_archive_references_even_for_excluded_initials() {
        let mut session = make_session_with_asset("Introduction.", "cover", make_svg(16));
        let first = make_svg(32);
        let changed = make_svg(48);
        let id = session
            .add_custom_asset("initial", "image/svg+xml", first.clone())
            .unwrap();
        assert!(!session.craft_upload_changes_project("initial", &changed));
        let project = session.project_mut().unwrap();
        let work = project.work_mut().unwrap();
        let mut chapter = work.tree[0].clone();
        chapter.id = NodeId(2);
        work.tree.push(chapter);
        let volume = &mut project.volumes[0];
        volume.node_ids.push(NodeId(2));
        volume
            .layout
            .chapter_overrides
            .entry(NodeId(2))
            .or_default()
            .drop_cap_asset = Some(id);
        for excluded in [false, true] {
            if excluded {
                session
                    .update_node(NodeId(2), None, None, Some(true))
                    .unwrap();
            }
            assert!(!session.craft_upload_changes_project("initial", &first));
            assert!(session.craft_upload_changes_project("initial", &changed));
        }
    }

    #[test]
    fn remove_custom_asset_pins_bytes_while_referenced_in_undo_or_redo_history() {
        assert_history_pins_ornament(|asset| TypographyPatch {
            chapter_heading_ornament_asset: Some(asset),
            ..Default::default()
        });
        let on_page = |asset| {
            Some(crate::model::PageOrnamentPatch {
                asset: Some(asset),
                ..Default::default()
            })
        };
        assert_history_pins_ornament(|asset| TypographyPatch {
            title_page_ornament: on_page(asset),
            ..Default::default()
        });
        assert_history_pins_ornament(|asset| TypographyPatch {
            divider_ornament: on_page(asset),
            ..Default::default()
        });
        assert_history_pins_ornament(|asset| TypographyPatch {
            include_end_page: Some(true),
            end_page_ornament: on_page(asset),
            ..Default::default()
        });
    }

    /// Sets and clears one ornament slot through `slot`, checking that its file stays in the
    /// library while only the undo or the redo history still needs it.
    fn assert_history_pins_ornament(slot: impl Fn(Option<AssetId>) -> TypographyPatch) {
        let mut session = make_session_with_asset(
            "Opening prose for ornament pin test.",
            "inline.svg",
            make_svg(16),
        );
        let font_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        let font_bytes = std::fs::read(&font_path).expect("read LiberationSerif-Regular.ttf");
        session.add_font_bytes(font_bytes.clone());

        let fleuron = AssetId("fleuron".into());
        session
            .add_custom_asset(fleuron.0.clone(), "image/svg+xml", make_svg(32))
            .expect("register fleuron ornament");

        // 1. Set ornament -> unlink -> remove from library -> Undo -> compile + save + load succeed.
        session
            .set_typography(1, slot(Some(fleuron.clone())))
            .expect("set ornament");
        session
            .set_typography(1, slot(None))
            .expect("unlink ornament");

        assert!(
            !session.remove_custom_asset(&fleuron),
            "ornament referenced in undo_stack must remain pinned in project.custom_assets"
        );
        assert!(session.has_custom_asset(&fleuron.0));

        session.undo().expect("undo unlink");
        session
            .compile_and_inspect(1)
            .expect("compile after undo succeeds");
        let saved = session
            .export_project_archive_with_options(false)
            .expect("export_project_archive after undo succeeds");

        let mut fresh = QuireSession::new();
        fresh.add_font_bytes(font_bytes);
        fresh
            .load_project_archive(&saved.bytes)
            .expect("load_project_archive succeeds cleanly");
        fresh
            .compile_and_inspect(1)
            .expect("compile reloaded archive succeeds");

        // 2. Also verify redo_stack pinning: Undo back to initial state (ornament only in redo_stack).
        session.undo().expect("undo setting ornament");
        assert!(
            !session.remove_custom_asset(&fleuron),
            "ornament referenced in redo_stack must remain pinned in project.custom_assets"
        );
        session.redo().expect("redo setting ornament");
        session
            .compile_and_inspect(1)
            .expect("compile after redo succeeds");
        let saved_redo = session
            .export_project_archive_with_options(false)
            .expect("export_project_archive after redo succeeds");
        fresh
            .load_project_archive(&saved_redo.bytes)
            .expect("reload archive after redo succeeds");
    }

    #[test]
    fn max_compile_pages_override_lowers_below_default_and_scales_words_proportionally() {
        for profile in [
            MemoryProfile::LowMemory,
            MemoryProfile::Balanced,
            MemoryProfile::Fast,
        ] {
            let mut session = QuireSession::new();
            session.set_memory_profile(profile);

            let base_words = profile.max_compile_words();
            let base_pages = profile.max_compile_est_pages();
            let base_actual = profile.max_actual_compile_pages();

            // Profile default when unset.
            assert_eq!(
                session.effective_compile_limits(),
                (base_words, base_pages, None)
            );

            // Setting override equal to the profile default must NOT bump words or actual pages.
            session.set_max_compile_pages_override(Some(base_pages));
            assert_eq!(
                session.effective_compile_limits(),
                (base_words, base_pages, Some(base_actual)),
                "override equal to default for {profile:?} must match profile limits exactly"
            );

            // Setting override below default actually lowers both page and word caps proportionally.
            let lower_pages = base_pages / 5;
            session.set_max_compile_pages_override(Some(lower_pages));
            let (low_words, low_est, low_actual) = session.effective_compile_limits();
            assert_eq!(low_est, lower_pages);
            assert_eq!(low_words, base_words / 5);
            assert!(low_words < base_words);
            assert!(
                low_actual.unwrap() >= lower_pages && low_actual.unwrap() < base_actual,
                "lowered actual-page cap must stay between est cap and base actual cap for {profile:?}"
            );

            // Raising override above default scales proportionally.
            let higher_pages = base_pages * 2;
            session.set_max_compile_pages_override(Some(higher_pages));
            assert_eq!(
                session.effective_compile_limits(),
                (base_words * 2, higher_pages, Some(base_actual * 2))
            );

            // Some(0) is unlimited and None restores defaults.
            session.set_max_compile_pages_override(Some(0));
            assert_eq!(
                session.effective_compile_limits(),
                (usize::MAX, usize::MAX, Some(0))
            );
            session.set_max_compile_pages_override(None);
            assert_eq!(
                session.effective_compile_limits(),
                (base_words, base_pages, None)
            );
        }
    }
}
