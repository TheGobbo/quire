//! Layer 2 typed command bus for `QuireSession`.
//!
//! Centralizes request validation, dispatch, and typed outputs so MCP (`quire mcp` /
//! `quire serve`), HTTP REST routes, and tests share one authoritative command boundary.

use serde::{Deserialize, Serialize};

use crate::diagnostics::{BookDiagnostics, StructuredWarning};
use crate::edit::{
    BlockAlignPatch, ChangeOccurrence, ChapterView, EditBlockResult, ReadChapterOptions,
    ReplaceOptions, ReplaceReport, SampleWindow, SmartRule, SmartTypographyOptions, TextFormat,
    TypographyCleanReport,
};
use crate::error::SessionError;
pub use crate::export::{
    ApplyPresetArgs, ExportManuscriptArgs, ExportManuscriptFormat, ExportPresetArgs, ExportScope,
    ManuscriptExportReport, ManuscriptExportResult, PresetApplied, PresetExported,
};
use crate::images::{
    AssetBatchApplyReport, AssetBatchPayload, AssetBatchStageReport, ImageDiagnostic,
};
use crate::impose::{
    ImposedResult, ImpositionPreviewQuery, ImpositionPreviewResult, ImpositionSpec,
    preview_imposition,
};
use crate::model::{AssetId, ImageSpec, ImageSpecPatch, NodeId, NodeKind};
use crate::session::{
    ApplyReplaceManuscriptArgs, ImpositionPatch, LiteraryMergeReport, LiterarySplitReport,
    NudgeReport, QuireSession, RedoReport, StructureReport, TypographyPatch,
    TypographyPreviewReport, UndoReport, VolumeSettingsView,
};
use crate::structure::{PhysicalSplitSpec, SplitPreviewReport, VolumeEstimate};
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

pub fn reject_some(action_or_mode: &str, fields: &[(&str, bool)]) -> Result<(), SessionError> {
    let unexpected: Vec<&str> = fields
        .iter()
        .filter_map(|(name, is_some)| is_some.then_some(*name))
        .collect();
    if !unexpected.is_empty() {
        return Err(SessionError::InvalidInput(format!(
            "unexpected argument(s) for {action_or_mode}: {}",
            unexpected.join(", ")
        )));
    }
    Ok(())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OrganizeLiteraryAction {
    Group,
    Ungroup,
    Update,
    MergeWithPrevious,
    SplitAtHeading,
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
    },
    MergeWithPrevious {
        node_id: NodeId,
    },
    SplitAtHeading {
        node_id: NodeId,
        block_index: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    Explicit,
    Auto,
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
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ToggleNodeExcludedArgs {
    /// Literary node ID to exclude from (or restore into) physical print volumes.
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Content node ID to toggle.")
    )]
    pub node_id: NodeId,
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
    #[cfg_attr(feature = "schemars", schemars(description = "plain or markup."))]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub format: TextFormat,
    /// Include structured `inlines` (and nested blockquote/list/table inline data) for visual rendering (default: `false`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Include structured inline AST.")
    )]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_inlines: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EditTextAction {
    EditBlock,
    DeleteBlock,
    DeleteBlocks,
    Replace,
    SmartTypography,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EditTextCommand {
    EditBlock {
        node_id: NodeId,
        block_index: usize,
        new_text: Option<String>,
        #[serde(default)]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        format: TextFormat,
        align: Option<BlockAlignPatch>,
    },
    DeleteBlock {
        node_id: NodeId,
        block_index: usize,
    },
    DeleteBlocks {
        node_id: NodeId,
        block_indices: Vec<usize>,
    },
    Replace {
        scope_node_ids: Option<Vec<NodeId>>,
        find: String,
        replace: String,
        options: ReplaceOptions,
        dry_run: bool,
        expected_state_version: Option<u64>,
    },
    SmartTypography {
        scope_node_ids: Option<Vec<NodeId>>,
        options: SmartTypographyOptions,
        dry_run: bool,
        expected_state_version: Option<u64>,
    },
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PreviewImpositionArgs {
    pub spec: ImpositionSpec,
    #[serde(default)]
    pub query: ImpositionPreviewQuery,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetMemoryProfileArgs {
    /// Memory vs. speed profile (`low_memory`, `balanced`, or `fast`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub profile: MemoryProfile,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SetCompileLimitArgs {
    /// Estimated page ceiling override: `null` resets to profile default, `0` disables the ceiling (at user's own risk), or a positive integer raises the cap.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Page cap: null resets default, 0 disables, positive sets cap.")
    )]
    pub max_pages: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct GetTracesArgs {
    /// Clear the ring buffer after returning the report.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Clear trace buffer after reading.")
    )]
    pub clear: bool,
}

/// Flat helper payload used by MCP clients for `organize_literary`, validated into `OrganizeLiteraryCommand`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[serde(deny_unknown_fields)]
pub struct OrganizeLiteraryMcpArgs {
    pub action: OrganizeLiteraryAction,
    #[serde(default)]
    pub kind: Option<NodeKind>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub member_ids: Option<Vec<NodeId>>,
    #[serde(default)]
    pub node_id: Option<NodeId>,
    #[serde(default)]
    pub block_index: Option<usize>,
}

impl TryFrom<OrganizeLiteraryMcpArgs> for OrganizeLiteraryCommand {
    type Error = SessionError;

    fn try_from(args: OrganizeLiteraryMcpArgs) -> Result<Self, Self::Error> {
        match args.action {
            OrganizeLiteraryAction::Group => {
                reject_some(
                    "action 'group'",
                    &[
                        ("node_id", args.node_id.is_some()),
                        ("block_index", args.block_index.is_some()),
                    ],
                )?;
                let kind = args.kind.ok_or_else(|| {
                    SessionError::InvalidInput("missing required field 'kind'".into())
                })?;
                let title = args.title.ok_or_else(|| {
                    SessionError::InvalidInput("missing required string field 'title'".into())
                })?;
                let member_ids = args.member_ids.ok_or_else(|| {
                    SessionError::InvalidInput("missing required field 'member_ids'".into())
                })?;
                Ok(Self::Group {
                    kind,
                    title,
                    member_ids,
                })
            }
            OrganizeLiteraryAction::Ungroup => {
                reject_some(
                    "action 'ungroup'",
                    &[
                        ("kind", args.kind.is_some()),
                        ("title", args.title.is_some()),
                        ("member_ids", args.member_ids.is_some()),
                        ("block_index", args.block_index.is_some()),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                Ok(Self::Ungroup { node_id })
            }
            OrganizeLiteraryAction::Update => {
                reject_some(
                    "action 'update'",
                    &[
                        ("member_ids", args.member_ids.is_some()),
                        ("block_index", args.block_index.is_some()),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                Ok(Self::Update {
                    node_id,
                    title: args.title,
                    kind: args.kind,
                })
            }
            OrganizeLiteraryAction::MergeWithPrevious => {
                reject_some(
                    "action 'merge_with_previous'",
                    &[
                        ("kind", args.kind.is_some()),
                        ("title", args.title.is_some()),
                        ("member_ids", args.member_ids.is_some()),
                        ("block_index", args.block_index.is_some()),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                Ok(Self::MergeWithPrevious { node_id })
            }
            OrganizeLiteraryAction::SplitAtHeading => {
                reject_some(
                    "action 'split_at_heading'",
                    &[
                        ("kind", args.kind.is_some()),
                        ("title", args.title.is_some()),
                        ("member_ids", args.member_ids.is_some()),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                let block_index = args.block_index.ok_or_else(|| {
                    SessionError::InvalidInput(
                        "missing required integer field 'block_index'".into(),
                    )
                })?;
                Ok(Self::SplitAtHeading {
                    node_id,
                    block_index,
                })
            }
        }
    }
}

/// Flat helper payload used by MCP clients for `set_physical_splits`, validated into `PhysicalSplitsCommand`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[serde(deny_unknown_fields)]
pub struct SetPhysicalSplitsMcpArgs {
    pub mode: SplitMode,
    #[serde(default)]
    pub splits: Option<Vec<PhysicalSplitSpec>>,
    /// Optional list of node or container IDs to split (`mode='auto'` only; omitted keeps currently included chapters).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Auto-mode subset of node IDs.")
    )]
    pub node_ids: Option<Vec<NodeId>>,
    /// Target estimated pages per physical volume in `mode='auto'` (default: `300`, range `24..=1200`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            range(min = 24, max = 1200),
            description = "Auto-mode target pages per book."
        )
    )]
    pub target_pages: Option<usize>,
    /// Base title for generated volumes in `mode='auto'` (defaults to book title).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Auto-mode base volume title.")
    )]
    pub title_prefix: Option<String>,
    /// Subtitle template supporting `{n}`, `{total}`, and `{volume}` placeholders (default: `"Book {n}"`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Subtitle pattern with {n}/{total}/{volume}.")
    )]
    pub subtitle_pattern: Option<String>,
    /// Keep top-level Part/Volume containers intact when auto-splitting (default: `false`; packs whole groups up to `target_pages`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Auto-mode: keep containers intact.")
    )]
    pub respect_containers: Option<bool>,
    /// Preview split estimates and suggestions without mutating the project (default: `false`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Preview without mutating.")
    )]
    pub dry_run: Option<bool>,
    /// Optional optimistic lock matching `state_version` from a prior dry run (`StalePreview` on mismatch).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Optimistic state_version guard.")
    )]
    pub expected_state_version: Option<u64>,
}

impl TryFrom<SetPhysicalSplitsMcpArgs> for PhysicalSplitsCommand {
    type Error = SessionError;

    fn try_from(args: SetPhysicalSplitsMcpArgs) -> Result<Self, Self::Error> {
        match args.mode {
            SplitMode::Explicit => {
                if args.node_ids.is_some() {
                    return Err(SessionError::InvalidInput(
                        "mode 'explicit' expects 'splits: [{ title, node_ids }]' (pass mode: 'auto' to auto-split top-level 'node_ids')"
                            .into(),
                    ));
                }
                reject_some(
                    "mode 'explicit'",
                    &[
                        ("target_pages", args.target_pages.is_some()),
                        ("title_prefix", args.title_prefix.is_some()),
                        ("respect_containers", args.respect_containers.is_some()),
                    ],
                )?;
                let splits = args.splits.ok_or_else(|| {
                    SessionError::InvalidInput("missing required field 'splits'".into())
                })?;
                Ok(Self::Explicit {
                    splits,
                    subtitle_pattern: args.subtitle_pattern,
                    dry_run: args.dry_run.unwrap_or(false),
                    expected_state_version: args.expected_state_version,
                })
            }
            SplitMode::Auto => {
                reject_some("mode 'auto'", &[("splits", args.splits.is_some())])?;
                Ok(Self::Auto {
                    node_ids: args.node_ids,
                    target_pages: args.target_pages.unwrap_or(300),
                    title_prefix: args.title_prefix,
                    subtitle_pattern: args.subtitle_pattern,
                    respect_containers: args.respect_containers.unwrap_or(false),
                    dry_run: args.dry_run.unwrap_or(false),
                    expected_state_version: args.expected_state_version,
                })
            }
        }
    }
}

/// Flat helper payload used by MCP clients for `edit_text`, validated into `EditTextCommand`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[serde(deny_unknown_fields)]
pub struct EditTextMcpArgs {
    pub action: EditTextAction,
    #[serde(default)]
    pub node_id: Option<NodeId>,
    #[serde(default)]
    pub block_index: Option<usize>,
    /// Block indices for atomic multi-block deletion (`delete_blocks`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Block indices for delete_blocks.")
    )]
    pub block_indices: Option<Vec<usize>>,
    #[serde(default)]
    pub new_text: Option<String>,
    /// Input text format for `edit_block`: `plain` (default) or `markup` (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "edit_block format: plain or canonical markup.")
    )]
    pub format: Option<TextFormat>,
    /// Semantic block alignment update for `edit_block` on paragraphs/headings (`inherit` clears override, or `left`, `center`, `right`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "edit_block alignment (inherit/left/center/right).")
    )]
    pub align: Option<BlockAlignPatch>,
    /// Optional node or container IDs to scope `replace` / `smart_typography`.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Scope node IDs for replace/smart_typography.")
    )]
    pub scope_node_ids: Option<Vec<NodeId>>,
    #[serde(default)]
    pub find: Option<String>,
    #[serde(default)]
    pub replace: Option<String>,
    /// Case-sensitive `replace` matching (default: `true`).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Case-sensitive match."))]
    pub case_sensitive: Option<bool>,
    /// Match `replace` only where the find text does not continue a word on either edge (default: `false`).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Whole-word matching."))]
    pub whole_word: Option<bool>,
    /// Also apply `replace` to chapter/node titles (default: `false`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Include titles in replace.")
    )]
    pub include_titles: Option<bool>,
    /// `smart_typography` rules to run (omit for all).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Rules subset (omit for all).")
    )]
    pub rules: Option<Vec<SmartRule>>,
    /// Which changed items to return as samples (default: first 20 of the scope).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "Sample paging window."))]
    pub samples: Option<SampleWindow>,
    /// Specific change occurrences to exclude from `replace` or `smart_typography`.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Change occurrences to exclude.")
    )]
    pub skip: Option<Vec<ChangeOccurrence>>,
    /// Apply ONLY these specific change occurrences in `replace` or `smart_typography`.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Apply only these change occurrences.")
    )]
    pub only: Option<Vec<ChangeOccurrence>>,
    /// Preview `replace` or `smart_typography` diffs without modifying text (default: `false`).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Preview without mutating.")
    )]
    pub dry_run: Option<bool>,
    /// Optional optimistic lock matching `state_version` from a prior dry run (`StalePreview` on mismatch).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "Optimistic state_version guard.")
    )]
    pub expected_state_version: Option<u64>,
}

impl TryFrom<EditTextMcpArgs> for EditTextCommand {
    type Error = SessionError;

    fn try_from(args: EditTextMcpArgs) -> Result<Self, Self::Error> {
        match args.action {
            EditTextAction::EditBlock => {
                reject_some(
                    "action 'edit_block'",
                    &[
                        ("block_indices", args.block_indices.is_some()),
                        ("scope_node_ids", args.scope_node_ids.is_some()),
                        ("find", args.find.is_some()),
                        ("replace", args.replace.is_some()),
                        ("case_sensitive", args.case_sensitive.is_some()),
                        ("whole_word", args.whole_word.is_some()),
                        ("include_titles", args.include_titles.is_some()),
                        ("rules", args.rules.is_some()),
                        ("samples", args.samples.is_some()),
                        ("skip", args.skip.is_some()),
                        ("only", args.only.is_some()),
                        ("dry_run", args.dry_run.is_some()),
                        (
                            "expected_state_version",
                            args.expected_state_version.is_some(),
                        ),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                let block_index = args.block_index.ok_or_else(|| {
                    SessionError::InvalidInput(
                        "missing required integer field 'block_index'".into(),
                    )
                })?;
                if args.format.is_some() && args.new_text.is_none() {
                    return Err(SessionError::InvalidInput(
                        "field 'format' requires 'new_text'".into(),
                    ));
                }
                if args.new_text.is_none() && args.align.is_none() {
                    return Err(SessionError::InvalidInput(
                        "missing required string field 'new_text' (or 'align')".into(),
                    ));
                }
                Ok(Self::EditBlock {
                    node_id,
                    block_index,
                    new_text: args.new_text,
                    format: args.format.unwrap_or_default(),
                    align: args.align,
                })
            }
            EditTextAction::DeleteBlock => {
                reject_some(
                    "action 'delete_block'",
                    &[
                        ("block_indices", args.block_indices.is_some()),
                        ("new_text", args.new_text.is_some()),
                        ("format", args.format.is_some()),
                        ("align", args.align.is_some()),
                        ("scope_node_ids", args.scope_node_ids.is_some()),
                        ("find", args.find.is_some()),
                        ("replace", args.replace.is_some()),
                        ("case_sensitive", args.case_sensitive.is_some()),
                        ("whole_word", args.whole_word.is_some()),
                        ("include_titles", args.include_titles.is_some()),
                        ("rules", args.rules.is_some()),
                        ("samples", args.samples.is_some()),
                        ("skip", args.skip.is_some()),
                        ("only", args.only.is_some()),
                        ("dry_run", args.dry_run.is_some()),
                        (
                            "expected_state_version",
                            args.expected_state_version.is_some(),
                        ),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                let block_index = args.block_index.ok_or_else(|| {
                    SessionError::InvalidInput(
                        "missing required integer field 'block_index'".into(),
                    )
                })?;
                Ok(Self::DeleteBlock {
                    node_id,
                    block_index,
                })
            }
            EditTextAction::DeleteBlocks => {
                reject_some(
                    "action 'delete_blocks'",
                    &[
                        ("block_index", args.block_index.is_some()),
                        ("new_text", args.new_text.is_some()),
                        ("format", args.format.is_some()),
                        ("align", args.align.is_some()),
                        ("scope_node_ids", args.scope_node_ids.is_some()),
                        ("find", args.find.is_some()),
                        ("replace", args.replace.is_some()),
                        ("case_sensitive", args.case_sensitive.is_some()),
                        ("whole_word", args.whole_word.is_some()),
                        ("include_titles", args.include_titles.is_some()),
                        ("rules", args.rules.is_some()),
                        ("samples", args.samples.is_some()),
                        ("skip", args.skip.is_some()),
                        ("only", args.only.is_some()),
                        ("dry_run", args.dry_run.is_some()),
                        (
                            "expected_state_version",
                            args.expected_state_version.is_some(),
                        ),
                    ],
                )?;
                let node_id = args.node_id.ok_or_else(|| {
                    SessionError::InvalidInput("missing required integer field 'node_id'".into())
                })?;
                let block_indices = args.block_indices.ok_or_else(|| {
                    SessionError::InvalidInput("missing required field 'block_indices'".into())
                })?;
                Ok(Self::DeleteBlocks {
                    node_id,
                    block_indices,
                })
            }
            EditTextAction::Replace => {
                reject_some(
                    "action 'replace'",
                    &[
                        ("node_id", args.node_id.is_some()),
                        ("block_index", args.block_index.is_some()),
                        ("block_indices", args.block_indices.is_some()),
                        ("new_text", args.new_text.is_some()),
                        ("format", args.format.is_some()),
                        ("align", args.align.is_some()),
                        ("rules", args.rules.is_some()),
                    ],
                )?;
                let find = args.find.ok_or_else(|| {
                    SessionError::InvalidInput("missing required string field 'find'".into())
                })?;
                let replace = args.replace.ok_or_else(|| {
                    SessionError::InvalidInput("missing required string field 'replace'".into())
                })?;
                Ok(Self::Replace {
                    scope_node_ids: args.scope_node_ids,
                    find,
                    replace,
                    options: ReplaceOptions {
                        case_sensitive: args.case_sensitive.unwrap_or(true),
                        include_titles: args.include_titles.unwrap_or(false),
                        whole_word: args.whole_word.unwrap_or(false),
                        samples: args.samples.unwrap_or_default(),
                        skip: args.skip,
                        only: args.only,
                    },
                    dry_run: args.dry_run.unwrap_or(false),
                    expected_state_version: args.expected_state_version,
                })
            }
            EditTextAction::SmartTypography => {
                reject_some(
                    "action 'smart_typography'",
                    &[
                        ("node_id", args.node_id.is_some()),
                        ("block_index", args.block_index.is_some()),
                        ("block_indices", args.block_indices.is_some()),
                        ("new_text", args.new_text.is_some()),
                        ("format", args.format.is_some()),
                        ("align", args.align.is_some()),
                        ("find", args.find.is_some()),
                        ("replace", args.replace.is_some()),
                        ("case_sensitive", args.case_sensitive.is_some()),
                        ("whole_word", args.whole_word.is_some()),
                        ("include_titles", args.include_titles.is_some()),
                    ],
                )?;
                Ok(Self::SmartTypography {
                    scope_node_ids: args.scope_node_ids,
                    options: SmartTypographyOptions {
                        rules: args.rules,
                        samples: args.samples.unwrap_or_default(),
                        skip: args.skip,
                        only: args.only,
                    },
                    dry_run: args.dry_run.unwrap_or(false),
                    expected_state_version: args.expected_state_version,
                })
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToggleExcludeReport {
    pub node_id: NodeId,
    pub excluded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryProfileReport {
    pub profile: MemoryProfile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompileLimitReport {
    pub max_pages: Option<usize>,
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
    SetPhysicalSplits(PhysicalSplitsCommand),
    ToggleNodeExcluded(ToggleNodeExcludedArgs),
    ReadChapter(ReadChapterArgs),
    EditText(EditTextCommand),
    Undo,
    Redo,
    InspectImages(InspectImagesArgs),
    ConfigureImage(ConfigureImageArgs),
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
    ApplyPreset(ApplyPresetArgs),
    ApplyReplaceManuscript(ApplyReplaceManuscriptArgs),
    DiscardReplaceManuscript(DiscardReplaceManuscriptArgs),
    SetTypography(Box<SetTypographyArgs>),
    SetImposition(Box<SetImpositionArgs>),
    PreviewImposition(Box<PreviewImpositionArgs>),
    NudgeTrailingPages(NudgeTrailingPagesArgs),
    PreviewChapter(PreviewChapterArgs),
    CompileBook(CompileBookArgs),
    ImposePdf(ImposePdfArgs),
    #[serde(skip)]
    ExportTestPrint(ExportTestPrintArgs),
    #[serde(skip)]
    GenerateCalibrationSheet(GenerateCalibrationSheetArgs),
    SetMemoryProfile(SetMemoryProfileArgs),
    SetCompileLimit(SetCompileLimitArgs),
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
    },
    LiteraryUpdated {
        node_id: NodeId,
    },
    LiteraryMerged(LiteraryMergeReport),
    LiterarySplit(LiterarySplitReport),
    PhysicalSplits(Vec<VolumeEstimate>),
    PhysicalSplitsPreview(Box<SplitPreviewReport>),
    ToggleExcluded(ToggleExcludeReport),
    Chapter(ChapterView),
    BlockEdited(EditBlockResult),
    BlockDeleted,
    BlocksDeleted {
        deleted: usize,
    },
    TextReplaced(ReplaceReport),
    SmartTypography(TypographyCleanReport),
    Undone(UndoReport),
    Redone(RedoReport),
    Images(Vec<ImageDiagnostic>),
    ImageConfigured {
        asset_id: AssetId,
        spec: ImageSpec,
    },
    BookAssetReplaced(ImageDiagnostic),
    BookAssetBatchStaged(AssetBatchStageReport),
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
    },
    #[serde(skip_serializing)]
    TestPrintPdf {
        pdf_bytes: Vec<u8>,
    },
    #[serde(skip_serializing)]
    CalibrationSheetPdf {
        pdf_bytes: Vec<u8>,
    },
    MemoryProfileSet(MemoryProfileReport),
    CompileLimitSet(CompileLimitReport),
    Traces(DiagnosticBundle),
    Closed,
}

/// Executes a stateless imposition geometry preview with full validation.
pub fn execute_preview_imposition(
    args: &PreviewImpositionArgs,
) -> Result<ImpositionPreviewResult, SessionError> {
    preview_imposition(&args.spec, &args.query).map_err(SessionError::InvalidInput)
}

impl QuireSession {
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
                    let restored_children = self.ungroup_literary(node_id)?;
                    Ok(CoreOutput::LiteraryUngrouped {
                        node_id,
                        restored_children,
                    })
                }
                OrganizeLiteraryCommand::Update {
                    node_id,
                    title,
                    kind,
                } => {
                    self.update_node(node_id, title, kind)?;
                    Ok(CoreOutput::LiteraryUpdated { node_id })
                }
                OrganizeLiteraryCommand::MergeWithPrevious { node_id } => Ok(
                    CoreOutput::LiteraryMerged(self.merge_literary_with_previous(node_id)?),
                ),
                OrganizeLiteraryCommand::SplitAtHeading {
                    node_id,
                    block_index,
                } => Ok(CoreOutput::LiterarySplit(
                    self.split_literary_at_heading(node_id, block_index)?,
                )),
            },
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
            CoreCommand::ToggleNodeExcluded(args) => {
                let excluded = self.toggle_node_excluded(args.node_id)?;
                Ok(CoreOutput::ToggleExcluded(ToggleExcludeReport {
                    node_id: args.node_id,
                    excluded,
                }))
            }
            CoreCommand::ReadChapter(args) => Ok(CoreOutput::Chapter(self.read_chapter_with(
                args.node_id,
                args.offset,
                args.limit,
                ReadChapterOptions {
                    format: args.format,
                    include_inlines: args.include_inlines,
                },
            )?)),
            CoreCommand::EditText(sub) => match sub {
                EditTextCommand::EditBlock {
                    node_id,
                    block_index,
                    new_text,
                    format,
                    align,
                } => Ok(CoreOutput::BlockEdited(self.edit_block_with(
                    node_id,
                    block_index,
                    new_text,
                    format,
                    align,
                )?)),
                EditTextCommand::DeleteBlock {
                    node_id,
                    block_index,
                } => {
                    self.delete_block(node_id, block_index)?;
                    Ok(CoreOutput::BlockDeleted)
                }
                EditTextCommand::DeleteBlocks {
                    node_id,
                    block_indices,
                } => {
                    let deleted = self.delete_blocks(node_id, &block_indices)?;
                    Ok(CoreOutput::BlocksDeleted { deleted })
                }
                EditTextCommand::Replace {
                    scope_node_ids,
                    find,
                    replace,
                    options,
                    dry_run,
                    expected_state_version,
                } => Ok(CoreOutput::TextReplaced(self.replace_text_with_version(
                    scope_node_ids.as_deref(),
                    &find,
                    &replace,
                    &options,
                    dry_run,
                    expected_state_version,
                )?)),
                EditTextCommand::SmartTypography {
                    scope_node_ids,
                    options,
                    dry_run,
                    expected_state_version,
                } => Ok(CoreOutput::SmartTypography(
                    self.apply_smart_typography_with_version(
                        scope_node_ids.as_deref(),
                        dry_run,
                        &options,
                        expected_state_version,
                    )?,
                )),
            },
            CoreCommand::Undo => Ok(CoreOutput::Undone(self.undo()?)),
            CoreCommand::Redo => Ok(CoreOutput::Redone(self.redo()?)),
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
            CoreCommand::PreviewImposition(args) => Ok(CoreOutput::ImpositionPreview(Box::new(
                execute_preview_imposition(&args)?,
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
                    let (zip_bytes, signature_count) = self.export_all_signatures_zip(vid)?;
                    Ok(CoreOutput::ImposedSignaturesZip {
                        zip_bytes,
                        signature_count,
                    })
                } else {
                    Ok(CoreOutput::ImposedPdf(Box::new(
                        self.impose_volume_signature(vid, args.signature_index)?,
                    )))
                }
            }
            CoreCommand::ExportTestPrint(args) => {
                let vid = require_positive_volume_id(args.volume_id)?;
                let pdf_bytes =
                    self.export_test_print_pdf(vid, args.node_id, args.page, args.imposed_sheet)?;
                Ok(CoreOutput::TestPrintPdf { pdf_bytes })
            }
            CoreCommand::GenerateCalibrationSheet(args) => {
                if let Some(vid) = args.volume_id {
                    require_positive_volume_id(vid)?;
                }
                let pdf_bytes = self.generate_calibration_sheet(args.volume_id)?;
                Ok(CoreOutput::CalibrationSheetPdf { pdf_bytes })
            }
            CoreCommand::SetMemoryProfile(args) => {
                self.set_memory_profile(args.profile);
                Ok(CoreOutput::MemoryProfileSet(MemoryProfileReport {
                    profile: args.profile,
                }))
            }
            CoreCommand::SetCompileLimit(args) => {
                self.set_max_compile_pages_override(args.max_pages);
                let (eff_words, eff_pages) = self.effective_compile_limits_info();
                Ok(CoreOutput::CompileLimitSet(CompileLimitReport {
                    max_pages: args.max_pages,
                    effective_max_pages: (eff_pages != usize::MAX).then_some(eff_pages),
                    effective_max_words: (eff_words != usize::MAX).then_some(eff_words),
                }))
            }
            CoreCommand::GetTraces(args) => {
                let bundle = self.export_trace_report();
                if args.clear {
                    self.clear_traces();
                }
                Ok(CoreOutput::Traces(bundle))
            }
            CoreCommand::CloseProject => {
                self.close_project();
                Ok(CoreOutput::Closed)
            }
        }
    }
}
