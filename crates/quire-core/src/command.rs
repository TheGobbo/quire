//! Layer 2 typed command bus for `QuireSession`.
//!
//! Centralizes request validation, dispatch, and typed outputs so MCP (`quire mcp` /
//! `quire serve`), HTTP REST routes, and tests share one authoritative command boundary.

use serde::{Deserialize, Serialize};

use crate::diagnostics::{BookDiagnostics, StructuredWarning};
use crate::edit::repair::BlockRepair;
use crate::edit::{
    BlockAlignPatch, ChapterView, EditBlockResult, ReadChapterOptions, ReplaceOptions,
    ReplaceReport, SmartTypographyOptions, TextFormat, TypographyCleanReport,
};
use crate::error::SessionError;
pub use crate::export::{
    ApplyPresetArgs, ExportManuscriptArgs, ExportManuscriptFormat, ExportPresetArgs, ExportScope,
    InspectPresetArgs, ManuscriptExportReport, ManuscriptExportResult, PresetApplied,
    PresetExported, PresetInspection,
};
use crate::images::{
    AssetBatchApplyReport, AssetBatchPayload, AssetBatchSelectionReport, AssetBatchStageReport,
    ImageDiagnostic,
};
use crate::impose::{
    ImposedResult, ImpositionPreviewQuery, ImpositionPreviewResult, ImpositionSpec,
    preview_imposition,
};
use crate::model::{AssetId, ImageSpec, ImageSpecPatch, NodeId, NodeKind};
use crate::session::{
    AcceptedWordsReport, ApplyReplaceManuscriptArgs, ImpositionPatch, LiteraryMergeReport,
    NudgeReport, QuireSession, RedoReport, SplitLiteraryResult, StructureReport, TypographyPatch,
    TypographyPreviewReport, UndoReport, VolumeSettingsView,
};
use crate::spell::{
    WordOccurrencesReport, WordReviewOptions, WordReviewReason, WordReviewReport,
    review::{SegmentScanOptions, default_true, default_word_occurrences_limit},
};
use crate::structure::{
    ChapterBreakReport, FindChapterBreaksArgs, PhysicalSplitSpec, SplitPoint, SplitPreviewReport,
    VolumeEstimate,
};
use crate::trace::DiagnosticBundle;
use crate::typeset::{ChapterPreview, MemoryProfile, PreviewFormat, PreviewPageKind};

fn default_tree_limit() -> usize {
    50
}

pub fn default_volume_id() -> u32 {
    1
}

fn default_read_limit() -> usize {
    40
}

fn default_max_leading_delta_pt() -> f64 {
    crate::model::bounds::NUDGE_DEFAULT_LEADING_PT
}

fn default_max_tracking_em() -> f64 {
    crate::model::bounds::NUDGE_DEFAULT_TRACKING_EM
}

pub fn default_preview_max_pages() -> usize {
    crate::model::bounds::PREVIEW_PAGES_DEFAULT
}

pub fn default_one_usize() -> usize {
    1
}

fn require_positive_volume_id(volume_id: u32) -> Result<u32, SessionError> {
    if volume_id == 0 {
        return Err(SessionError::InvalidInput(
            "invalid 'volume_id': must be >= 1".into(),
        ));
    }
    Ok(volume_id)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EmptyArgs {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InspectStructureArgs {
    #[serde(default)]
    pub tree_offset: usize,
    #[serde(default = "default_tree_limit")]
    pub tree_limit: usize,
}

impl Default for InspectStructureArgs {
    fn default() -> Self {
        Self {
            tree_offset: 0,
            tree_limit: default_tree_limit(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GetVolumeSettingsArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
}

impl Default for GetVolumeSettingsArgs {
    fn default() -> Self {
        Self { volume_id: 1 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum OrganizeLiteraryCommand {
    Group {
        kind: NodeKind,
        title: String,
        member_ids: Vec<NodeId>,
    },
    Ungroup {
        node_id: NodeId,
    },
    Update {
        node_id: NodeId,
        title: Option<String>,
        kind: Option<NodeKind>,
        excluded: Option<bool>,
    },
    MergeWithPrevious {
        node_id: NodeId,
    },
    SplitAt(SplitAtArgs),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SplitParagraphArgs {
    pub node_id: NodeId,
    pub block_index: usize,
    pub char_offset: usize,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct JoinParagraphArgs {
    pub node_id: NodeId,
    pub block_index: usize,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct MoveFigureArgs {
    pub node_id: NodeId,
    pub block_index: usize,
    pub direction: MoveDirection,
    pub expected_state_version: Option<u64>,
}

/// The moved block and the exact history step an immediate undo may revert.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BlockRepairResult {
    pub block_index: usize,
    pub state_version: u64,
}

/// Splits chapters at chosen blocks in one undo step (`DA-09`).
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SplitAtArgs {
    /// Blocks that open chapters, at most 5,000.
    pub points: Vec<SplitPoint>,
    /// Required with more than one point: the `state_version` the points were chosen at.
    pub expected_state_version: Option<u64>,
    /// Report the chapters the split would leave without changing anything.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PhysicalSplitsCommand {
    Explicit {
        splits: Vec<PhysicalSplitSpec>,
        subtitle_pattern: Option<String>,
        dry_run: bool,
        expected_state_version: Option<u64>,
    },
    Auto {
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<String>,
        subtitle_pattern: Option<String>,
        respect_containers: bool,
        dry_run: bool,
        expected_state_version: Option<u64>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ReadChapterArgs {
    pub node_id: NodeId,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_read_limit")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 200)))]
    pub limit: usize,
    /// Block text format: `plain` (default) or `markup` (populates lossless canonical `markup` alongside plain `text`).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub format: TextFormat,
    /// Include structured `inlines` (and nested blockquote/list/table inline data) for visual rendering (default: `false`).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Structured inline AST."))]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_inlines: bool,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_neighbors: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EditTextCommand {
    EditBlock {
        node_id: NodeId,
        block_index: usize,
        new_text: Option<String>,
        format: Option<TextFormat>,
        align: Option<BlockAlignPatch>,
        expected_state_version: Option<u64>,
    },
    DeleteBlocks {
        node_id: NodeId,
        block_indices: Vec<usize>,
        expected_state_version: Option<u64>,
    },
    Replace(ReplaceTextArgs),
    SmartTypography(SmartTypographyArgs),
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ReplaceTextArgs {
    pub scope_node_ids: Option<Vec<NodeId>>,
    pub find: String,
    /// Left out, this is a search: the report lists every match, and `dry_run` must be set.
    pub replace: Option<String>,
    pub options: ReplaceOptions,
    pub dry_run: bool,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SmartTypographyArgs {
    pub scope_node_ids: Option<Vec<NodeId>>,
    pub options: SmartTypographyOptions,
    pub dry_run: bool,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ListWordOccurrencesArgs {
    #[serde(default)]
    pub scope_node_ids: Option<Vec<NodeId>>,
    pub key: String,
    pub reason: WordReviewReason,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_artifacts: bool,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_source_markers: bool,
    #[serde(default = "default_true")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_unknown_words: bool,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub offset: usize,
    #[serde(default = "default_word_occurrences_limit")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub limit: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct AcceptWordsArgs {
    pub words: Vec<String>,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InspectImagesArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
}

impl Default for InspectImagesArgs {
    fn default() -> Self {
        Self { volume_id: 1 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ConfigureImageArgs {
    pub asset_id: AssetId,
    pub spec: ImageSpecPatch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetImageDpiCapsArgs {
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct ReplaceBookAssetCommand {
    pub asset_id: AssetId,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub volume_id: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct StageBookAssetBatchCommand {
    pub payload: AssetBatchPayload,
    pub volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ApplyBookAssetBatchCommand {
    pub batch_id: String,
    pub dry_run: Option<bool>,
    pub selected_asset_ids: Option<Vec<AssetId>>,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct DiscardBookAssetBatchCommand {
    pub batch_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetTypographyArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    #[serde(default)]
    pub patch: TypographyPatch,
    /// Preview page-count, sheet, blank, and book-pages impact without mutating state.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Preview without mutating.")
    )]
    pub dry_run: bool,
    /// Optional optimistic lock matching `state_version` (`StalePreview` on mismatch).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Optimistic state_version guard.")
    )]
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetImpositionArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    #[serde(default)]
    pub patch: ImpositionPatch,
}

/// Puts the named settings back to the book's defaults, as listed in
/// `VolumeSettingsView.non_default`, in one undo step.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ResetSettingsArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    // Field names of `set_typography` and `set_imposition` patches. The tool description names
    // `non_default`, which lists them, so the schema spends no bytes repeating it.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(type = "Array<keyof TypographyPatch>"))]
    pub typography: Vec<String>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(type = "Array<keyof ImpositionPatch>"))]
    pub imposition: Vec<String>,
    // Optimistic lock on `state_version` (`StalePreview` on mismatch).
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PreviewImpositionArgs {
    pub spec: ImpositionSpec,
    #[serde(default)]
    pub query: ImpositionPreviewQuery,
    // Resolve page boxes and blanks from this book. Its paper thickness is the trial default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub source_volume_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NudgeTrailingPagesArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    #[serde(default = "default_max_leading_delta_pt")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 1.2)))]
    pub max_leading_delta_pt: f64,
    #[serde(default = "default_max_tracking_em")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 0.025)))]
    pub max_tracking_em: f64,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub expected_state_version: Option<u64>,
}

impl Default for NudgeTrailingPagesArgs {
    fn default() -> Self {
        Self {
            volume_id: 1,
            max_leading_delta_pt: default_max_leading_delta_pt(),
            max_tracking_em: default_max_tracking_em(),
            dry_run: false,
            expected_state_version: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PreviewChapterArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    /// Optional chapter `node_id` (defaults to the first chapter in the volume).
    #[serde(default)]
    pub node_id: Option<NodeId>,
    #[serde(default = "default_preview_max_pages")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 20)))]
    pub max_pages: usize,
    /// Zero-based starting page offset for sliding-window browsing through longer chapters.
    #[serde(default)]
    pub page_offset: usize,
    /// Allow previewing an excluded/unassigned chapter using the volume's typography settings.
    #[serde(default)]
    pub allow_unassigned: bool,
    #[serde(default)]
    pub format: PreviewFormat,
    /// Optional named special-page selector (`title_page`, `divider_page`, `added_page`, `end_page`).
    #[serde(default)]
    pub page_kind: Option<PreviewPageKind>,
    /// Required when `page_kind == "added_page"`: ID of the user-added binder page to preview.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Added-page ID when page_kind='added_page'.")
    )]
    pub added_page_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CompileBookArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ImposePdfArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    /// Optional 1-based signature number to export just that signature while keeping global page numbers and collation step.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub signature_index: Option<usize>,
    /// Export every individual signature as separate PDFs bundled into one `.zip` archive.
    #[serde(default)]
    pub all_signatures_zip: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ExportTestPrintArgs {
    #[serde(default = "default_volume_id")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: u32,
    /// Optional chapter `node_id` for a fast single-chapter EPUB test print. When omitted, `page` counts from page 1 of the full volume (compiled if needed) or of the imported PDF.
    #[serde(default)]
    pub node_id: Option<NodeId>,
    /// 1-based starting page to sample (default: `1`).
    #[serde(default = "default_one_usize")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub page: usize,
    /// If `true`, impose a 1-sheet physical sample using the volume's imposition settings; if `false`, emit a 1-page trim-size reading PDF.
    #[serde(default)]
    pub imposed_sheet: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GenerateCalibrationSheetArgs {
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    pub volume_id: Option<u32>,
}

/// Session limit patch: an absent field keeps its current value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetSessionLimitsArgs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_profile: Option<MemoryProfile>,
    /// Estimated page ceiling override: `null` resets to the profile default, `0` disables the
    /// ceiling at the user's own risk, and a positive integer raises the cap.
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            with = "Option<usize>",
            description = "`null`: profile default; `0`: no cap."
        )
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "number | null"))]
    pub max_compile_pages: Option<Option<usize>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GetTracesArgs {
    /// Clear the ring buffer after returning the report.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "After reading."))]
    pub clear: bool,
}

/// Session limits after a `set_session_limits` command. The effective ceilings are `null` when
/// the page cap is disabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SessionLimitsReport {
    pub memory_profile: MemoryProfile,
    pub max_compile_pages: Option<usize>,
    pub effective_max_pages: Option<usize>,
    pub effective_max_words: Option<usize>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct DiscardReplaceManuscriptArgs {
    /// Discards only when the staged plan has this ID, so a late cancel keeps a newer stage.
    pub stage_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetNodesExcludedArgs {
    pub node_ids: Vec<NodeId>,
    pub excluded: bool,
    pub expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ListAcceptedWordsArgs {
    #[serde(default)]
    pub filter: Option<String>,
}

/// Complete typed Layer 2 command enum executed by `QuireSession::execute`.
///
/// The JSON wire form is externally tagged: `{"<snake_case variant>": {...}}`, or the bare
/// variant name for a unit variant. Adjacent or internal tagging buffers through serde's
/// `Content` and costs WASM size. Variants that carry file bytes in or out are skipped on the
/// wire: adapters reach them through binary channels.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CoreCommand {
    InspectStructure(InspectStructureArgs),
    GetVolumeSettings(GetVolumeSettingsArgs),
    OrganizeLiterary(OrganizeLiteraryCommand),
    FindChapterBreaks(FindChapterBreaksArgs),
    SetPhysicalSplits(PhysicalSplitsCommand),
    SetNodesExcluded(SetNodesExcludedArgs),
    ReadChapter(ReadChapterArgs),
    SplitParagraph(SplitParagraphArgs),
    JoinParagraph(JoinParagraphArgs),
    MoveFigure(MoveFigureArgs),
    EditText(EditTextCommand),
    ReviewWords(WordReviewOptions),
    ListWordOccurrences(ListWordOccurrencesArgs),
    AcceptWords(AcceptWordsArgs),
    RemoveAcceptedWords(AcceptWordsArgs),
    ListAcceptedWords(ListAcceptedWordsArgs),
    Undo,
    Redo,
    UndoAt(u64),
    RedoAt(u64),
    InspectImages(InspectImagesArgs),
    ConfigureImage(ConfigureImageArgs),
    SetImageDpiCaps(SetImageDpiCapsArgs),
    #[serde(skip)]
    ReplaceBookAsset(ReplaceBookAssetCommand),
    #[serde(skip)]
    StageBookAssetBatch(StageBookAssetBatchCommand),
    ApplyBookAssetBatch(ApplyBookAssetBatchCommand),
    DiscardBookAssetBatch(DiscardBookAssetBatchCommand),
    #[serde(skip)]
    ExportBookAssetsZip,
    #[serde(skip)]
    ExportManuscript(ExportManuscriptArgs),
    ExportPreset(ExportPresetArgs),
    InspectPreset(InspectPresetArgs),
    ApplyPreset(ApplyPresetArgs),
    ApplyReplaceManuscript(ApplyReplaceManuscriptArgs),
    DiscardReplaceManuscript(DiscardReplaceManuscriptArgs),
    SetTypography(Box<SetTypographyArgs>),
    SetImposition(Box<SetImpositionArgs>),
    ResetSettings(ResetSettingsArgs),
    PreviewImposition(Box<PreviewImpositionArgs>),
    NudgeTrailingPages(NudgeTrailingPagesArgs),
    PreviewChapter(PreviewChapterArgs),
    CompileBook(CompileBookArgs),
    ImposePdf(ImposePdfArgs),
    #[serde(skip)]
    ExportTestPrint(ExportTestPrintArgs),
    #[serde(skip)]
    GenerateCalibrationSheet(GenerateCalibrationSheetArgs),
    SetSessionLimits(SetSessionLimitsArgs),
    GetTraces(GetTracesArgs),
    CloseProject,
}

impl CoreCommand {
    /// Whether the output carries file bytes that a JSON transport cannot send. `impose_pdf` with
    /// `all_signatures_zip` is the one such command that also parses from JSON, so a JSON adapter
    /// rejects it before running it.
    pub fn returns_bytes(&self) -> bool {
        match self {
            Self::ImposePdf(args) => args.all_signatures_zip,
            Self::ExportBookAssetsZip
            | Self::ExportManuscript(_)
            | Self::ExportTestPrint(_)
            | Self::GenerateCalibrationSheet(_) => true,
            _ => false,
        }
    }
}

/// Typed result payload returned by `QuireSession::execute`.
///
/// Serializes as the bare payload; byte-carrying variants refuse to serialize.
#[derive(Serialize)]
#[serde(untagged)]
pub enum CoreOutput {
    Structure(Box<StructureReport>),
    VolumeSettings(Box<VolumeSettingsView>),
    LiteraryGrouped {
        created_node_id: NodeId,
    },
    LiteraryUngrouped {
        node_id: NodeId,
        restored_children: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        structured_warnings: Vec<StructuredWarning>,
    },
    LiteraryUpdated {
        node_id: NodeId,
        #[serde(skip_serializing_if = "Option::is_none")]
        excluded: Option<bool>,
    },
    LiteraryMerged(LiteraryMergeReport),
    LiterarySplit(SplitLiteraryResult),
    ChapterBreaks(Box<ChapterBreakReport>),
    PhysicalSplits(Vec<VolumeEstimate>),
    PhysicalSplitsPreview(Box<SplitPreviewReport>),
    NodesExcluded {
        updated: usize,
    },
    Chapter(ChapterView),
    BlockRepaired(BlockRepairResult),
    BlockEdited(EditBlockResult),
    BlocksDeleted {
        deleted: usize,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        warnings: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        structured_warnings: Vec<StructuredWarning>,
    },
    TextReplaced(ReplaceReport),
    SmartTypography(TypographyCleanReport),
    WordsReviewed(Box<WordReviewReport>),
    WordOccurrences(Box<WordOccurrencesReport>),
    AcceptedWords(AcceptedWordsReport),
    Undone(UndoReport),
    Redone(RedoReport),
    Images(Vec<ImageDiagnostic>),
    ImageConfigured {
        asset_id: AssetId,
        spec: ImageSpec,
    },
    ImageDpiCapsSet(crate::session::ImageDpiCapsReport),
    BookAssetReplaced(ImageDiagnostic),
    BookAssetBatchStaged(AssetBatchStageReport),
    BookAssetBatchPreview(AssetBatchSelectionReport),
    BookAssetBatchApplied(AssetBatchApplyReport),
    BookAssetBatchDiscarded {
        discarded: bool,
    },
    TypographyPreview(Box<TypographyPreviewReport>),
    ImpositionPreview(Box<ImpositionPreviewResult>),
    ReplaceManuscriptDiscarded {
        discarded: bool,
    },
    #[serde(skip_serializing)]
    BookAssetsZip {
        zip_bytes: Vec<u8>,
        asset_count: usize,
    },
    #[serde(skip_serializing)]
    ManuscriptExported {
        format: ExportManuscriptFormat,
        bytes: Vec<u8>,
        filename_ext: String,
        mime_type: String,
        hidden_images_omitted: usize,
        warnings: Vec<String>,
        structured_warnings: Vec<StructuredWarning>,
    },
    PresetExported(PresetExported),
    PresetInspected(Box<PresetInspection>),
    PresetApplied(PresetApplied),
    Nudged(NudgeReport),
    ChapterPreview(ChapterPreview),
    BookCompiled(BookDiagnostics),
    /// Serializes without `pdf_bytes`.
    ImposedPdf(Box<ImposedResult>),
    #[serde(skip_serializing)]
    ImposedSignaturesZip {
        zip_bytes: Vec<u8>,
        signature_count: usize,
        structured_warnings: Vec<StructuredWarning>,
    },
    #[serde(skip_serializing)]
    TestPrintPdf {
        pdf_bytes: Vec<u8>,
        structured_warnings: Vec<StructuredWarning>,
    },
    #[serde(skip_serializing)]
    CalibrationSheetPdf {
        pdf_bytes: Vec<u8>,
    },
    SessionLimitsSet(SessionLimitsReport),
    Traces(DiagnosticBundle),
    Closed,
}

/// A standalone preview accepts only explicit geometry. A source-bound request
/// must resolve its book inside its own session.
pub fn execute_preview_imposition(
    args: &PreviewImpositionArgs,
) -> Result<ImpositionPreviewResult, SessionError> {
    if args.source_volume_id.is_some() {
        return Err(SessionError::NoProject);
    }
    preview_imposition(&args.spec, &args.query).map_err(SessionError::InvalidInput)
}

impl QuireSession {
    fn preview_imposition(
        &self,
        args: &PreviewImpositionArgs,
    ) -> Result<ImpositionPreviewResult, SessionError> {
        let Some(volume_id) = args.source_volume_id else {
            return execute_preview_imposition(args);
        };
        let id = require_positive_volume_id(volume_id)?;
        let project = self.project()?;
        let volume = project.volume(id).ok_or(SessionError::VolumeNotFound(id))?;
        let query = ImpositionPreviewQuery {
            caliper_mm: Some(args.query.caliper_mm.unwrap_or(volume.paper_caliper_mm)),
            ..args.query.clone()
        };
        use crate::impose::PageSource;
        let (total, source) = if let Some(pdf) = project.pdf_source() {
            (pdf.page_count, PageSource::for_pdf(pdf))
        } else if let Some(diag) = self.compiled_diagnostics(id) {
            (
                diag.total_pages,
                PageSource::for_manuscript(
                    &volume.layout,
                    &diag.blank_verso_pages,
                    Some(&diag.edge_art_pages),
                ),
            )
        } else {
            // An intervening edit may have invalidated the compile.
            return preview_imposition(&args.spec, &query).map_err(SessionError::InvalidInput);
        };
        crate::impose::preview_imposition_for_source(&args.spec, &query, total, source)
            .map_err(SessionError::InvalidInput)
    }

    /// Executes a typed Layer 2 command against this session, validating arguments and returning
    /// a strongly typed `CoreOutput`.
    pub fn execute(&mut self, cmd: CoreCommand) -> Result<CoreOutput, SessionError> {
        match cmd {
            CoreCommand::InspectStructure(args) => Ok(CoreOutput::Structure(Box::new(
                self.inspect_structure(args.tree_offset, args.tree_limit)?,
            ))),
            CoreCommand::GetVolumeSettings(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::VolumeSettings(Box::new(
                    self.get_volume_settings(vid)?,
                )))
            }
            CoreCommand::OrganizeLiterary(sub) => match sub {
                OrganizeLiteraryCommand::Group {
                    kind,
                    title,
                    member_ids,
                } => {
                    let created_node_id = self.group_literary(kind, title, &member_ids)?;
                    Ok(CoreOutput::LiteraryGrouped { created_node_id })
                }
                OrganizeLiteraryCommand::Ungroup { node_id } => {
                    let (restored_children, structured_warnings) =
                        self.ungroup_literary_with_warnings(node_id)?;
                    let warnings = structured_warnings
                        .iter()
                        .map(|w| w.message.clone())
                        .collect();
                    Ok(CoreOutput::LiteraryUngrouped {
                        node_id,
                        restored_children,
                        warnings,
                        structured_warnings,
                    })
                }
                OrganizeLiteraryCommand::Update {
                    node_id,
                    title,
                    kind,
                    excluded,
                } => {
                    self.update_node(node_id, title, kind, excluded)?;
                    Ok(CoreOutput::LiteraryUpdated { node_id, excluded })
                }
                OrganizeLiteraryCommand::MergeWithPrevious { node_id } => Ok(
                    CoreOutput::LiteraryMerged(self.merge_literary_with_previous(node_id)?),
                ),
                OrganizeLiteraryCommand::SplitAt(args) => {
                    Ok(CoreOutput::LiterarySplit(if args.dry_run {
                        self.preview_split_literary_at(&args.points, args.expected_state_version)?
                    } else {
                        self.split_literary_at(&args.points, args.expected_state_version)?
                    }))
                }
            },
            CoreCommand::FindChapterBreaks(args) => Ok(CoreOutput::ChapterBreaks(Box::new(
                self.find_chapter_breaks(&args)?,
            ))),
            CoreCommand::SetPhysicalSplits(sub) => match sub {
                PhysicalSplitsCommand::Explicit {
                    splits,
                    subtitle_pattern,
                    dry_run,
                    expected_state_version,
                } => {
                    if dry_run {
                        Ok(CoreOutput::PhysicalSplitsPreview(Box::new(
                            self.preview_physical_splits_with_version(
                                splits,
                                subtitle_pattern.as_deref(),
                                expected_state_version,
                            )?,
                        )))
                    } else {
                        Ok(CoreOutput::PhysicalSplits(
                            self.set_physical_splits_with_options(
                                splits,
                                subtitle_pattern.as_deref(),
                                expected_state_version,
                            )?,
                        ))
                    }
                }
                PhysicalSplitsCommand::Auto {
                    node_ids,
                    target_pages,
                    title_prefix,
                    subtitle_pattern,
                    respect_containers,
                    dry_run,
                    expected_state_version,
                } => {
                    if dry_run {
                        Ok(CoreOutput::PhysicalSplitsPreview(Box::new(
                            self.preview_auto_splits_with_version(
                                node_ids,
                                target_pages,
                                title_prefix.as_deref(),
                                subtitle_pattern.as_deref(),
                                respect_containers,
                                expected_state_version,
                            )?,
                        )))
                    } else {
                        Ok(CoreOutput::PhysicalSplits(
                            self.auto_split_volumes_with_version(
                                node_ids,
                                target_pages,
                                title_prefix.as_deref(),
                                subtitle_pattern.as_deref(),
                                respect_containers,
                                expected_state_version,
                            )?,
                        ))
                    }
                }
            },
            CoreCommand::SetNodesExcluded(args) => Ok(CoreOutput::NodesExcluded {
                updated: self.set_nodes_excluded(
                    args.node_ids,
                    args.excluded,
                    args.expected_state_version,
                )?,
            }),
            CoreCommand::ReadChapter(args) => Ok(CoreOutput::Chapter(self.read_chapter_with(
                args.node_id,
                args.offset,
                args.limit,
                ReadChapterOptions {
                    format: args.format,
                    include_inlines: args.include_inlines,
                    include_neighbors: args.include_neighbors,
                },
            )?)),
            CoreCommand::SplitParagraph(args) => Ok(CoreOutput::BlockRepaired(self.repair_block(
                args.node_id,
                args.block_index,
                BlockRepair::Split(args.char_offset),
                args.expected_state_version,
            )?)),
            CoreCommand::JoinParagraph(args) => Ok(CoreOutput::BlockRepaired(self.repair_block(
                args.node_id,
                args.block_index,
                BlockRepair::Join,
                args.expected_state_version,
            )?)),
            CoreCommand::MoveFigure(args) => Ok(CoreOutput::BlockRepaired(self.repair_block(
                args.node_id,
                args.block_index,
                BlockRepair::Move(args.direction),
                args.expected_state_version,
            )?)),
            CoreCommand::EditText(sub) => match sub {
                EditTextCommand::EditBlock {
                    node_id,
                    block_index,
                    new_text,
                    format,
                    align,
                    expected_state_version,
                } => {
                    if format.is_some() && new_text.is_none() {
                        return Err(SessionError::InvalidInput(
                            "field 'format' requires 'new_text'".into(),
                        ));
                    }
                    Ok(CoreOutput::BlockEdited(self.edit_block_with_version(
                        node_id,
                        block_index,
                        new_text,
                        format.unwrap_or_default(),
                        align,
                        expected_state_version,
                    )?))
                }
                EditTextCommand::DeleteBlocks {
                    node_id,
                    block_indices,
                    expected_state_version,
                } => {
                    let (deleted, structured_warnings) = self.delete_blocks_with_warnings(
                        node_id,
                        &block_indices,
                        expected_state_version,
                    )?;
                    let warnings = structured_warnings
                        .iter()
                        .map(|w| w.message.clone())
                        .collect();
                    Ok(CoreOutput::BlocksDeleted {
                        deleted,
                        warnings,
                        structured_warnings,
                    })
                }
                EditTextCommand::Replace(ReplaceTextArgs {
                    scope_node_ids,
                    find,
                    replace,
                    options,
                    dry_run,
                    expected_state_version,
                }) => {
                    let scope = scope_node_ids.as_deref();
                    let version = expected_state_version;
                    let report = match replace {
                        Some(text) => self.replace_text_with_version(
                            scope, &find, &text, &options, dry_run, version,
                        ),
                        None if dry_run => self.search_text(scope, &find, &options, version),
                        None => Err(SessionError::InvalidInput(
                            "replace is required unless dry_run is true".into(),
                        )),
                    };
                    Ok(CoreOutput::TextReplaced(report?))
                }
                EditTextCommand::SmartTypography(args) => Ok(CoreOutput::SmartTypography(
                    self.apply_smart_typography_with_version(
                        args.scope_node_ids.as_deref(),
                        args.dry_run,
                        &args.options,
                        args.expected_state_version,
                    )?,
                )),
            },
            CoreCommand::Undo | CoreCommand::UndoAt(_) => {
                if let CoreCommand::UndoAt(version) = cmd {
                    self.check_expected_state_version(Some(version))?;
                }
                Ok(CoreOutput::Undone(self.undo()?))
            }
            CoreCommand::Redo | CoreCommand::RedoAt(_) => {
                if let CoreCommand::RedoAt(version) = cmd {
                    self.check_expected_state_version(Some(version))?;
                }
                Ok(CoreOutput::Redone(self.redo()?))
            }
            CoreCommand::InspectImages(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::Images(self.inspect_images(vid)?))
            }
            CoreCommand::ConfigureImage(args) => {
                let spec = self.configure_image(args.asset_id.clone(), args.spec)?;
                Ok(CoreOutput::ImageConfigured {
                    asset_id: args.asset_id,
                    spec,
                })
            }
            CoreCommand::SetImageDpiCaps(args) => Ok(CoreOutput::ImageDpiCapsSet(
                self.set_image_dpi_caps(args.enabled)?,
            )),
            CoreCommand::ReplaceBookAsset(args) => Ok(CoreOutput::BookAssetReplaced(
                self.replace_book_asset_for_volume(
                    &args.asset_id,
                    &args.mime,
                    args.bytes,
                    args.volume_id,
                )?,
            )),
            CoreCommand::StageBookAssetBatch(args) => Ok(CoreOutput::BookAssetBatchStaged(
                self.stage_book_asset_batch(args.payload, args.volume_id)?,
            )),
            CoreCommand::ApplyBookAssetBatch(args) if args.dry_run == Some(true) => Ok(
                CoreOutput::BookAssetBatchPreview(self.preview_book_asset_batch(
                    &args.batch_id,
                    args.selected_asset_ids.as_deref(),
                    args.expected_state_version,
                )?),
            ),
            CoreCommand::ApplyBookAssetBatch(args) => Ok(CoreOutput::BookAssetBatchApplied(
                self.apply_book_asset_batch(
                    &args.batch_id,
                    args.selected_asset_ids.as_deref(),
                    args.expected_state_version,
                )?,
            )),
            CoreCommand::DiscardBookAssetBatch(args) => Ok(CoreOutput::BookAssetBatchDiscarded {
                discarded: self.discard_book_asset_batch(args.batch_id.as_deref()),
            }),
            CoreCommand::ExportBookAssetsZip => {
                let zip_bytes = self.export_book_assets_zip()?;
                let asset_count = self
                    .project()
                    .ok()
                    .and_then(|p| p.work())
                    .map_or(0, |w| w.assets.len());
                Ok(CoreOutput::BookAssetsZip {
                    zip_bytes,
                    asset_count,
                })
            }
            CoreCommand::ExportManuscript(args) => {
                let res = self.export_manuscript(&args)?;
                Ok(CoreOutput::ManuscriptExported {
                    format: res.format,
                    bytes: res.bytes,
                    filename_ext: res.filename_ext,
                    mime_type: res.mime_type,
                    hidden_images_omitted: res.hidden_images_omitted,
                    warnings: res.warnings,
                    structured_warnings: res.structured_warnings,
                })
            }
            CoreCommand::ExportPreset(args) => {
                Ok(CoreOutput::PresetExported(self.export_preset(&args)?))
            }
            CoreCommand::InspectPreset(args) => {
                let inspection = crate::export::preset::inspect_craft_preset_for(
                    self.project()?,
                    &args.preset_json,
                )?;
                Ok(CoreOutput::PresetInspected(Box::new(inspection)))
            }
            CoreCommand::ApplyPreset(args) => {
                Ok(CoreOutput::PresetApplied(self.apply_preset(&args)?))
            }
            CoreCommand::ApplyReplaceManuscript(args) => Ok(CoreOutput::Structure(Box::new(
                self.apply_replace_manuscript(args)?,
            ))),
            CoreCommand::DiscardReplaceManuscript(args) => {
                Ok(CoreOutput::ReplaceManuscriptDiscarded {
                    discarded: self.discard_replace_manuscript_matching(args.stage_id.as_deref()),
                })
            }
            CoreCommand::SetTypography(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                if args.dry_run {
                    Ok(CoreOutput::TypographyPreview(Box::new(
                        self.preview_typography_impact(
                            vid,
                            args.patch,
                            args.expected_state_version,
                        )?,
                    )))
                } else {
                    Ok(CoreOutput::VolumeSettings(Box::new(
                        self.set_typography_with_version(
                            vid,
                            args.patch,
                            args.expected_state_version,
                        )?,
                    )))
                }
            }
            CoreCommand::SetImposition(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::VolumeSettings(Box::new(
                    self.set_imposition(vid, args.patch)?,
                )))
            }
            CoreCommand::ResetSettings(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::VolumeSettings(Box::new(self.reset_settings(
                    vid,
                    &args.typography,
                    &args.imposition,
                    args.expected_state_version,
                )?)))
            }
            CoreCommand::PreviewImposition(args) => Ok(CoreOutput::ImpositionPreview(Box::new(
                self.preview_imposition(&args)?,
            ))),
            CoreCommand::NudgeTrailingPages(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::Nudged(self.nudge_trailing_pages_with_version(
                    vid,
                    args.max_leading_delta_pt,
                    args.max_tracking_em,
                    args.dry_run,
                    args.expected_state_version,
                )?))
            }
            CoreCommand::PreviewChapter(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::ChapterPreview(
                    self.preview_chapter_with_selector(
                        vid,
                        args.node_id,
                        args.max_pages,
                        args.page_offset,
                        args.allow_unassigned,
                        args.format,
                        args.page_kind,
                        args.added_page_id.as_deref(),
                    )?,
                ))
            }
            CoreCommand::CompileBook(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                Ok(CoreOutput::BookCompiled(self.compile_and_inspect(vid)?))
            }
            CoreCommand::ImposePdf(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                if args.all_signatures_zip && args.signature_index.is_some() {
                    return Err(SessionError::InvalidInput(
                        "cannot combine all_signatures_zip with signature_index".into(),
                    ));
                }
                if args.all_signatures_zip {
                    let (file, signature_count) = self.export_signatures_with_warnings(vid)?;
                    Ok(CoreOutput::ImposedSignaturesZip {
                        zip_bytes: file.bytes,
                        signature_count,
                        structured_warnings: file.structured_warnings,
                    })
                } else {
                    Ok(CoreOutput::ImposedPdf(Box::new(
                        self.impose_volume_signature(vid, args.signature_index)?,
                    )))
                }
            }
            CoreCommand::ExportTestPrint(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                let file = self.export_test_print_with_warnings(
                    vid,
                    args.node_id,
                    args.page,
                    args.imposed_sheet,
                )?;
                Ok(CoreOutput::TestPrintPdf {
                    pdf_bytes: file.bytes,
                    structured_warnings: file.structured_warnings,
                })
            }
            CoreCommand::GenerateCalibrationSheet(args) => {
                if let Some(vid) = args.volume_id {
                    require_positive_volume_id(vid)?;
                }
                let pdf_bytes = self.generate_calibration_sheet(args.volume_id)?;
                Ok(CoreOutput::CalibrationSheetPdf { pdf_bytes })
            }
            CoreCommand::SetSessionLimits(args) => Ok(CoreOutput::SessionLimitsSet(
                self.set_session_limits(args.memory_profile, args.max_compile_pages),
            )),
            CoreCommand::GetTraces(args) => {
                let bundle = self.export_trace_report();
                if args.clear {
                    self.clear_traces();
                }
                Ok(CoreOutput::Traces(bundle))
            }
            CoreCommand::ReviewWords(args) => Ok(CoreOutput::WordsReviewed(Box::new(
                self.review_words(&args)?,
            ))),
            CoreCommand::ListWordOccurrences(args) => Ok(CoreOutput::WordOccurrences(Box::new(
                self.list_word_occurrences(
                    args.scope_node_ids.as_deref(),
                    &args.key,
                    args.reason,
                    SegmentScanOptions {
                        include_artifacts: args.include_artifacts,
                        include_source_markers: args.include_source_markers,
                        include_unknown_words: args.include_unknown_words,
                    },
                    args.offset,
                    args.limit,
                )?,
            ))),
            CoreCommand::AcceptWords(args) => Ok(CoreOutput::AcceptedWords(
                self.accept_words(&args.words, args.expected_state_version)?,
            )),
            CoreCommand::RemoveAcceptedWords(args) => Ok(CoreOutput::AcceptedWords(
                self.remove_accepted_words(&args.words, args.expected_state_version)?,
            )),
            CoreCommand::ListAcceptedWords(args) => Ok(CoreOutput::AcceptedWords(
                self.list_accepted_words_filtered(args.filter.as_deref())?,
            )),
            CoreCommand::CloseProject => {
                self.close_project();
                Ok(CoreOutput::Closed)
            }
        }
    }
}
