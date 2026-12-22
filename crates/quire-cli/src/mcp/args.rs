use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use quire_core::command::{
    EditTextCommand, OrganizeLiteraryCommand, PhysicalSplitsCommand, ReplaceTextArgs,
    SmartTypographyArgs, default_one_usize, default_preview_max_pages, default_volume_id,
};
use quire_core::edit::{
    BlockAlignPatch, ChangeOccurrence, MAX_SAMPLE_LIMIT, ReplaceOptions, SampleWindow, SmartRule,
    SmartTypographyOptions, TextFormat,
};
use quire_core::export::{ExportManuscriptFormat, ExportScope};
use quire_core::importer::{CombineMode, StructurePolicy};
use quire_core::model::{AssetId, NodeId, NodeKind};
use quire_core::session::{
    ChromeAssetPolicy, ImpositionPatch, ReplaceImageConflictPolicy, ReplaceMatchDecision,
    TypographyPatch,
};
use quire_core::structure::PhysicalSplitSpec;
use quire_core::typeset::{PreviewFormat, PreviewPageKind};

// Binary file input fields flattened into every file-taking MCP tool. The server instructions
// explain `path`, `upload_id`, `base64_data`, and `filename` once instead of in every tool schema.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FileInputArg {
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    #[serde(default)]
    pub(super) filename: Option<String>,
}

impl FileInputArg {
    pub(super) fn has_source(&self) -> bool {
        self.path.is_some() || self.upload_id.is_some() || self.base64_data.is_some()
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportSourceMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    #[serde(default)]
    #[schemars(extend("default" = StructurePolicy::default()))]
    pub(super) structure_policy: Option<StructurePolicy>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportManuscriptsMcpArgs {
    /// Ordered, `<= 200` files, `<= 256 MiB`.
    #[serde(default)]
    pub(super) files: Option<Vec<FileInputArg>>,
    /// Stored `.zip` batch (`0000-manifest.json` + files).
    #[serde(default)]
    pub(super) bundle_upload_id: Option<String>,
    /// Stored `.zip` batch (`0000-manifest.json` + files).
    #[serde(default)]
    pub(super) bundle_path: Option<String>,
    #[serde(default)]
    #[schemars(extend("default" = CombineMode::default()))]
    pub(super) combine_mode: Option<CombineMode>,
    #[serde(default)]
    pub(super) title: Option<String>,
    #[serde(default)]
    #[schemars(extend("default" = StructurePolicy::default()))]
    pub(super) structure_policy: Option<StructurePolicy>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AppendManuscriptMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    #[serde(default)]
    #[schemars(extend("default" = CombineMode::default()))]
    pub(super) combine_mode: Option<CombineMode>,
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) target_volume_id: Option<u32>,
    /// New volume for the chapters.
    #[serde(default)]
    pub(super) new_volume_title: Option<String>,
    #[serde(default)]
    #[schemars(extend("default" = StructurePolicy::default()))]
    pub(super) structure_policy: Option<StructurePolicy>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct StageReplaceManuscriptMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Keep matched per-chapter nudges.
    #[serde(default)]
    pub(super) preserve_nudges: Option<bool>,
    /// Previously replaced illustrations.
    #[serde(default)]
    pub(super) image_conflict_policy: Option<ReplaceImageConflictPolicy>,
    /// Unmatched layout chrome assets.
    #[serde(default)]
    pub(super) chrome_asset_policy: Option<ChromeAssetPolicy>,
    #[serde(default)]
    #[schemars(extend("default" = StructurePolicy::default()))]
    pub(super) structure_policy: Option<StructurePolicy>,
    /// `row_id` -> decision.
    #[serde(default)]
    pub(super) match_overrides: Option<BTreeMap<String, ReplaceMatchDecision>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum StagedKind {
    Manuscript,
    AssetBatch,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DiscardStagedMcpArgs {
    pub(super) kind: StagedKind,
    /// Only this `stage_id`/`batch_id`.
    #[serde(default)]
    pub(super) id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GroupNodesMcpArgs {
    #[schemars(schema_with = "NodeKind::container_schema")]
    pub(super) kind: NodeKind,
    pub(super) title: String,
    pub(super) member_ids: Vec<NodeId>,
}

impl From<GroupNodesMcpArgs> for OrganizeLiteraryCommand {
    fn from(a: GroupNodesMcpArgs) -> Self {
        Self::Group {
            kind: a.kind,
            title: a.title,
            member_ids: a.member_ids,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct NodeRefMcpArgs {
    pub(super) node_id: NodeId,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateNodeMcpArgs {
    pub(super) node_id: NodeId,
    #[serde(default)]
    pub(super) title: Option<String>,
    #[serde(default)]
    pub(super) kind: Option<NodeKind>,
    /// Exclude from print volumes.
    #[serde(default)]
    pub(super) excluded: Option<bool>,
}

impl From<UpdateNodeMcpArgs> for OrganizeLiteraryCommand {
    fn from(a: UpdateNodeMcpArgs) -> Self {
        Self::Update {
            node_id: a.node_id,
            title: a.title,
            kind: a.kind,
            excluded: a.excluded,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SplitChapterMcpArgs {
    pub(super) node_id: NodeId,
    #[schemars(length(min = 1, max = quire_core::policy::MAX_SPLIT_CANDIDATES))]
    pub(super) block_indices: Vec<usize>,
    pub(super) expected_state_version: u64,
    #[serde(default)]
    pub(super) keep_blocks: bool,
}

impl From<SplitChapterMcpArgs> for OrganizeLiteraryCommand {
    fn from(a: SplitChapterMcpArgs) -> Self {
        Self::SplitAt(quire_core::command::SplitAtArgs {
            points: a
                .block_indices
                .into_iter()
                .map(|block_index| quire_core::structure::SplitPoint {
                    node_id: a.node_id,
                    block_index,
                    keep_block: a.keep_blocks,
                })
                .collect(),
            expected_state_version: Some(a.expected_state_version),
            dry_run: false,
        })
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetExplicitSplitsMcpArgs {
    pub(super) splits: Vec<PhysicalSplitSpec>,
    /// Fills `{n}`/`{total}`/`{volume}`.
    #[serde(default)]
    pub(super) subtitle_pattern: Option<String>,
    #[serde(default)]
    pub(super) dry_run: bool,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<SetExplicitSplitsMcpArgs> for PhysicalSplitsCommand {
    fn from(a: SetExplicitSplitsMcpArgs) -> Self {
        Self::Explicit {
            splits: a.splits,
            subtitle_pattern: a.subtitle_pattern,
            dry_run: a.dry_run,
            expected_state_version: a.expected_state_version,
        }
    }
}

fn default_target_pages() -> usize {
    300
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AutoSplitBooksMcpArgs {
    /// Nodes or containers (default: printed chapters).
    #[serde(default)]
    pub(super) node_ids: Option<Vec<NodeId>>,
    #[serde(default = "default_target_pages")]
    #[schemars(range(min = 24, max = 1200))]
    pub(super) target_pages: usize,
    /// Default: book title.
    #[serde(default)]
    pub(super) title_prefix: Option<String>,
    /// Fills `{n}`/`{total}`/`{volume}`.
    #[serde(default)]
    pub(super) subtitle_pattern: Option<String>,
    /// Keep top-level Part/Volume containers whole.
    #[serde(default)]
    pub(super) respect_containers: bool,
    #[serde(default)]
    pub(super) dry_run: bool,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<AutoSplitBooksMcpArgs> for PhysicalSplitsCommand {
    fn from(a: AutoSplitBooksMcpArgs) -> Self {
        Self::Auto {
            node_ids: a.node_ids,
            target_pages: a.target_pages,
            title_prefix: a.title_prefix,
            subtitle_pattern: a.subtitle_pattern,
            respect_containers: a.respect_containers,
            dry_run: a.dry_run,
            expected_state_version: a.expected_state_version,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct HistoryMcpArgs {
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct EditBlockMcpArgs {
    pub(super) node_id: NodeId,
    pub(super) block_index: usize,
    #[serde(default)]
    pub(super) new_text: Option<String>,
    /// Requires `new_text`.
    #[serde(default)]
    pub(super) format: Option<TextFormat>,
    #[serde(default)]
    pub(super) align: Option<BlockAlignPatch>,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<EditBlockMcpArgs> for EditTextCommand {
    fn from(a: EditBlockMcpArgs) -> Self {
        Self::EditBlock {
            node_id: a.node_id,
            block_index: a.block_index,
            new_text: a.new_text,
            format: a.format,
            align: a.align,
            expected_state_version: a.expected_state_version,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct DeleteBlocksMcpArgs {
    pub(super) node_id: NodeId,
    pub(super) block_indices: Vec<usize>,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<DeleteBlocksMcpArgs> for EditTextCommand {
    fn from(a: DeleteBlocksMcpArgs) -> Self {
        Self::DeleteBlocks {
            node_id: a.node_id,
            block_indices: a.block_indices,
            expected_state_version: a.expected_state_version,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_sample_limit() -> usize {
    SampleWindow::default().limit
}

/// The items of a report by their place in it. The Studio also pages inside an item.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(description = "")]
#[serde(deny_unknown_fields)]
pub(super) struct SampleWindowMcpArgs {
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    #[serde(default)]
    pub(super) offset: usize,
    #[serde(default = "default_sample_limit")]
    #[schemars(range(min = 0, max = MAX_SAMPLE_LIMIT))]
    pub(super) limit: usize,
    /// Inclusive.
    #[serde(default)]
    pub(super) block_start: Option<usize>,
    /// Exclusive.
    #[serde(default)]
    pub(super) block_end: Option<usize>,
}

impl From<SampleWindowMcpArgs> for SampleWindow {
    fn from(a: SampleWindowMcpArgs) -> Self {
        Self {
            node_id: a.node_id,
            offset: a.offset,
            limit: a.limit,
            block_start: a.block_start,
            block_end: a.block_end,
            occurrence_offset: 0,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceTextMcpArgs {
    pub(super) find: String,
    /// Required unless dry_run is true. An empty string deletes matches.
    #[serde(default)]
    pub(super) replace: Option<String>,
    /// Subtrees (default: manuscript).
    #[serde(default)]
    pub(super) scope_node_ids: Option<Vec<NodeId>>,
    #[serde(default = "default_true")]
    pub(super) case_sensitive: bool,
    #[serde(default)]
    pub(super) whole_word: bool,
    /// Rust regex. In `replace`, $1 is a group and $$ is $.
    #[serde(default)]
    pub(super) regex: bool,
    #[serde(default)]
    pub(super) include_titles: bool,
    /// Edit shared captions per placement.
    #[serde(default)]
    pub(super) caption_placements: bool,
    #[serde(default)]
    pub(super) samples: Option<SampleWindowMcpArgs>,
    /// Omit these hits. Never with `only`.
    #[serde(default)]
    pub(super) skip: Option<Vec<ChangeOccurrence>>,
    /// Only these hits. Never with `skip`.
    #[serde(default)]
    pub(super) only: Option<Vec<ChangeOccurrence>>,
    #[serde(default)]
    pub(super) dry_run: bool,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<ReplaceTextMcpArgs> for EditTextCommand {
    fn from(a: ReplaceTextMcpArgs) -> Self {
        Self::Replace(ReplaceTextArgs {
            scope_node_ids: a.scope_node_ids,
            find: a.find,
            replace: a.replace,
            options: ReplaceOptions {
                case_sensitive: a.case_sensitive,
                include_titles: a.include_titles,
                whole_word: a.whole_word,
                regex: a.regex,
                caption_placements: a.caption_placements,
                own_only: false,
                samples: a.samples.map(Into::into).unwrap_or_default(),
                skip: a.skip,
                only: a.only,
            },
            dry_run: a.dry_run,
            expected_state_version: a.expected_state_version,
        })
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SmartTypographyMcpArgs {
    /// Subtrees (default: manuscript).
    #[serde(default)]
    pub(super) scope_node_ids: Option<Vec<NodeId>>,
    /// Default: all.
    #[serde(default)]
    pub(super) rules: Option<Vec<SmartRule>>,
    /// Edit shared captions per placement.
    #[serde(default)]
    pub(super) caption_placements: bool,
    #[serde(default)]
    pub(super) samples: Option<SampleWindowMcpArgs>,
    /// Omit these hits. Never with `only`.
    #[serde(default)]
    pub(super) skip: Option<Vec<ChangeOccurrence>>,
    /// Only these hits. Never with `skip`.
    #[serde(default)]
    pub(super) only: Option<Vec<ChangeOccurrence>>,
    #[serde(default)]
    pub(super) dry_run: bool,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

impl From<SmartTypographyMcpArgs> for EditTextCommand {
    fn from(a: SmartTypographyMcpArgs) -> Self {
        Self::SmartTypography(SmartTypographyArgs {
            scope_node_ids: a.scope_node_ids,
            options: SmartTypographyOptions {
                rules: a.rules,
                caption_placements: a.caption_placements,
                own_only: false,
                samples: a.samples.map(Into::into).unwrap_or_default(),
                skip: a.skip,
                only: a.only,
            },
            dry_run: a.dry_run,
            expected_state_version: a.expected_state_version,
        })
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceBookAssetMcpArgs {
    pub(super) asset_id: AssetId,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Hint (default: sniffed).
    #[serde(default)]
    pub(super) mime: Option<String>,
    /// Volume for the DPI check.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct BatchFileMcpArg {
    /// Matched to `export_name` or its stem.
    pub(super) filename: String,
    /// Hint (content wins).
    #[serde(default)]
    pub(super) mime: Option<String>,
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token from `POST /api/upload`.
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Size of an unsent file `> 64 MiB`.
    #[serde(default)]
    pub(super) declared_size_bytes: Option<usize>,
    #[serde(default)]
    pub(super) byte_offset: Option<usize>,
    #[serde(default)]
    pub(super) byte_len: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct StageAssetBatchMcpArgs {
    /// Exclusive with a ZIP input.
    #[serde(default)]
    pub(super) files: Option<Vec<BatchFileMcpArg>>,
    /// One raw upload for contiguous files[].byte_offset and byte_len ranges. Omit for all-empty ranges.
    #[serde(default)]
    pub(super) bundle_upload_id: Option<String>,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Gallery book. Global DPI.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyAssetBatchMcpArgs {
    pub(super) batch_id: String,
    #[serde(default)]
    pub(super) dry_run: bool,
    /// All matches if omitted.
    #[serde(default)]
    pub(super) selected_asset_ids: Option<Vec<AssetId>>,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct OutputPathMcpArgs {
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportBookAssetMcpArgs {
    pub(super) asset_id: AssetId,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ImpositionPreviewView {
    #[default]
    Front,
    Back,
    LightTable,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewImpositionMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    #[serde(default)]
    pub(super) sheet_index: Option<usize>,
    #[serde(default)]
    pub(super) sig_index: Option<usize>,
    #[serde(default)]
    pub(super) sheet_target: Option<quire_core::impose::PreviewSheetTarget>,
    #[serde(default)]
    pub(super) view: Option<ImpositionPreviewView>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetTypographyMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// `null` clears an asset.
    #[serde(default)]
    pub(super) patch: Option<TypographyPatch>,
    #[serde(default)]
    pub(super) dry_run: Option<bool>,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetImpositionMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) patch: Option<ImpositionPatch>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewChapterMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Chapter (default: first in volume).
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    #[serde(default = "default_preview_max_pages")]
    #[schemars(range(min = 1, max = 20))]
    pub(super) max_pages: usize,
    /// Zero-based.
    #[serde(default)]
    pub(super) page_offset: usize,
    /// Allow an excluded chapter.
    #[serde(default)]
    pub(super) allow_unassigned: bool,
    #[serde(default)]
    pub(super) format: PreviewFormat,
    /// Special page instead of a chapter.
    #[serde(default)]
    pub(super) page_kind: Option<PreviewPageKind>,
    /// For `page_kind='added_page'`.
    #[serde(default)]
    pub(super) added_page_id: Option<String>,
    /// File or directory.
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// Raw XML in `svgs`.
    #[serde(default)]
    pub(super) inline_svg: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CompileBookMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    #[serde(default)]
    pub(super) proof: bool,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImposePdfMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    #[serde(default)]
    pub(super) proof: bool,
    /// One signature.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) signature_index: Option<usize>,
    /// One PDF per signature.
    #[serde(default)]
    pub(super) all_signatures_zip: bool,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportTestPrintMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Chapter for a fast single-chapter sample.
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    /// 1-based.
    #[serde(default = "default_one_usize")]
    #[schemars(range(min = 1))]
    pub(super) page: usize,
    /// `false`: one trim page.
    #[serde(default)]
    pub(super) imposed_sheet: bool,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportManuscriptMcpArgs {
    /// Output format.
    #[schemars(description = "")]
    pub(super) format: ExportManuscriptFormat,
    /// `typst_bundle` is always one volume.
    #[serde(default)]
    pub(super) scope: ExportScope,
    /// For `scope='volume'` or `typst_bundle`.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Include excluded chapters in `work` scope.
    #[serde(default)]
    pub(super) include_excluded: bool,
    /// Zip Markdown with its images.
    #[serde(default = "default_true")]
    pub(super) bundle_images: bool,
    /// Bundle license-permitted OS fonts in `typst_bundle`.
    #[serde(default = "default_true")]
    pub(super) include_system_fonts: bool,
    #[serde(default)]
    pub(super) include_hidden_images: bool,
    /// RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`).
    #[serde(default)]
    pub(super) modified_utc: Option<String>,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GenerateCalibrationSheetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportPresetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) description: Option<String>,
    #[serde(default)]
    pub(super) include_direction: bool,
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyPresetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) apply_direction: bool,
    /// Up to 256 KiB.
    #[serde(default)]
    pub(super) preset_json: Option<String>,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveProjectArchiveMcpArgs {
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// Embed license-permitted OS fonts.
    #[serde(default = "default_true")]
    pub(super) include_system_fonts: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FileOnlyMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveToBookshelfMcpArgs {
    /// Open project's slug or a new slug.
    #[serde(default)]
    pub(super) project_id: Option<String>,
    /// Checkpoint label.
    #[serde(default)]
    pub(super) label: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenFromBookshelfMcpArgs {
    pub(super) project_id: String,
    /// From `list_bookshelf`.
    pub(super) book_key: Option<String>,
    /// Filename from `list_bookshelf`.
    #[serde(default)]
    pub(super) checkpoint: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectIdMcpArgs {
    pub(super) project_id: String,
    /// From `list_bookshelf`.
    pub(super) book_key: Option<String>,
}

// Omitting the comparison is allowed for direct installs. Sending null
// instead of the listing token must never silently request an unconditional write.
fn library_revision<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RegisterFontMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    #[serde(default)]
    pub(super) overwrite: bool,
    #[serde(default, deserialize_with = "library_revision")]
    #[schemars(with = "String")]
    pub(super) expected_library_revision: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum CraftAssetCategory {
    Initials,
    Ornaments,
    Pages,
}

impl CraftAssetCategory {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Initials => "initials",
            Self::Ornaments => "ornaments",
            Self::Pages => "pages",
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RegisterLocalAssetMcpArgs {
    pub(super) category: CraftAssetCategory,
    pub(super) asset_id: String,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    #[serde(default)]
    pub(super) overwrite: bool,
    #[serde(default, deserialize_with = "library_revision")]
    #[schemars(with = "String")]
    pub(super) expected_library_revision: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum LocalAssetCategory {
    Fonts,
    Initials,
    Ornaments,
    Pages,
}

impl LocalAssetCategory {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Fonts => "fonts",
            Self::Initials => "initials",
            Self::Ornaments => "ornaments",
            Self::Pages => "pages",
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoveFontsMcpArgs {
    #[schemars(length(min = 1), extend("uniqueItems" = true))]
    pub(super) filenames: Vec<String>,
    pub(super) expected_library_revision: String,
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoveLocalAssetMcpArgs {
    pub(super) category: LocalAssetCategory,
    pub(super) asset_id: String,
    #[serde(default, deserialize_with = "library_revision")]
    #[schemars(with = "String")]
    pub(super) expected_library_revision: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AssetIdMcpArgs {
    pub(super) asset_id: String,
    #[serde(default, deserialize_with = "library_revision")]
    #[schemars(with = "String")]
    pub(super) expected_library_revision: Option<String>,
}
