use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

use quire_core::command::{
    default_one_usize, default_preview_max_pages, default_volume_id, reject_some,
};
use quire_core::error::SessionError;
use quire_core::export::{ExportManuscriptFormat, ExportScope};
use quire_core::importer::{CombineMode, StructurePolicy};
use quire_core::model::{AssetId, NodeId};
use quire_core::session::{
    ChromeAssetPolicy, ImpositionPatch, ReplaceImageConflictPolicy, ReplaceMatchDecision,
    TypographyPatch,
};
use quire_core::typeset::{PreviewFormat, PreviewPageKind};

// Shared binary file input fields flattened into every file-taking MCP tool.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct FileInputArg {
    /// Local file path.
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token from `POST /api/upload`.
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Raw base64-encoded file bytes.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Optional filename hint (e.g. `'book.epub'`).
    #[serde(default)]
    pub(super) filename: Option<String>,
}

impl FileInputArg {
    pub(super) fn has_source(&self) -> bool {
        self.path.is_some() || self.upload_id.is_some() || self.base64_data.is_some()
    }

    pub(super) fn has_any(&self) -> bool {
        self.has_source() || self.filename.is_some()
    }

    pub(super) fn reject_unexpected(&self, action_or_mode: &str) -> Result<(), SessionError> {
        reject_some(
            action_or_mode,
            &[
                ("path", self.path.is_some()),
                ("upload_id", self.upload_id.is_some()),
                ("base64_data", self.base64_data.is_some()),
                ("filename", self.filename.is_some()),
            ],
        )
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportSourceMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Ordered literary manuscripts to combine (`<= 200` files, `<= 256 MiB`).
    #[serde(default)]
    pub(super) files: Option<Vec<FileInputArg>>,
    /// Upload token for a Stored `.zip` combine batch (`0000-manifest.json` + files).
    #[serde(default)]
    pub(super) bundle_upload_id: Option<String>,
    /// Local path to a Stored `.zip` combine batch (`0000-manifest.json` + files).
    #[serde(default)]
    pub(super) bundle_path: Option<String>,
    /// Multi-file grouping mode (`files` or bundle only).
    #[serde(default)]
    pub(super) combine_mode: Option<CombineMode>,
    /// Combined book title override (`files` or bundle only).
    #[serde(default)]
    pub(super) title: Option<String>,
    /// Heading hierarchy policy (`auto`, `h1_parts_h2_chapters`, `h1_chapters`, `h2_chapters`, `single_chapter`).
    #[serde(default)]
    pub(super) structure_policy: Option<StructurePolicy>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AppendManuscriptMcpArgs {
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Grouping mode for appended chapters (default: `auto`).
    #[serde(default)]
    pub(super) combine_mode: Option<CombineMode>,
    /// 1-based physical volume ID to receive appended chapters (mutually exclusive with `new_volume_title`).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) target_volume_id: Option<u32>,
    /// Title for a new physical volume receiving appended chapters (mutually exclusive with `target_volume_id`).
    #[serde(default)]
    pub(super) new_volume_title: Option<String>,
    /// Heading hierarchy policy for the appended manuscript (default: `auto`).
    #[serde(default)]
    pub(super) structure_policy: Option<StructurePolicy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReplaceAssetBatchAction {
    Stage,
    Apply,
    Discard,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceBatchFileMcpArg {
    /// Original filename matched against illustration export names or stems.
    pub(super) filename: String,
    /// Optional MIME hint (content sniffing takes precedence).
    #[serde(default)]
    pub(super) mime: Option<String>,
    /// Local image path.
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token from `POST /api/upload`.
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Raw base64-encoded image bytes.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Declared byte size when an oversize file (`> 64 MiB`) was not transferred.
    #[serde(default)]
    pub(super) declared_size_bytes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceBookAssetMcpArgs {
    /// Book illustration ID to replace (single-asset mode; omitted with `batch_action`).
    #[serde(default)]
    pub(super) asset_id: Option<AssetId>,
    /// Staged multi-illustration batch step (`stage`, `apply`, `discard`).
    #[serde(default)]
    pub(super) batch_action: Option<ReplaceAssetBatchAction>,
    /// Named replacement files for `batch_action='stage'` (mutually exclusive with ZIP input).
    #[serde(default)]
    pub(super) files: Option<Vec<ReplaceBatchFileMcpArg>>,
    /// Staged batch ID (required for `apply`, optional for `discard`).
    #[serde(default)]
    pub(super) batch_id: Option<String>,
    /// Subset of matched `asset_id`s to apply (default: all matched).
    #[serde(default)]
    pub(super) selected_asset_ids: Option<Vec<AssetId>>,
    /// Optimistic `state_version` guard for `apply`.
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
    /// Optional MIME hint (sniffed from bytes when omitted).
    #[serde(default)]
    pub(super) mime: Option<String>,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// 1-based volume ID for DPI calculation.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportBookAssetsZipMcpArgs {
    /// Local output `.zip` path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetTypographyMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) patch: Option<TypographyPatch>,
    /// Preview page/blank impact without mutating state.
    #[serde(default)]
    pub(super) dry_run: Option<bool>,
    /// Optimistic `state_version` guard.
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
    /// Chapter node ID (defaults to first chapter in volume).
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    #[serde(default = "default_preview_max_pages")]
    #[schemars(range(min = 1, max = 20))]
    pub(super) max_pages: usize,
    /// Zero-based starting page offset.
    #[serde(default)]
    pub(super) page_offset: usize,
    /// Allow previewing an excluded/unassigned chapter.
    #[serde(default)]
    pub(super) allow_unassigned: bool,
    #[serde(default)]
    pub(super) format: PreviewFormat,
    /// Named special page (`title_page`, `divider_page`, `end_page`, `added_page`).
    #[serde(default)]
    pub(super) page_kind: Option<PreviewPageKind>,
    /// Added-page ID when `page_kind='added_page'`.
    #[serde(default)]
    pub(super) added_page_id: Option<String>,
    /// Local output file or directory path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// Return raw SVG XML inline in `svgs` instead of file tokens.
    #[serde(default)]
    pub(super) inline_svg: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CompileBookMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Optional local path to save the un-imposed reading PDF.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImposePdfMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Optional 1-based signature index to export alone.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) signature_index: Option<usize>,
    /// Bundle each signature as a separate PDF in one `.zip`.
    #[serde(default)]
    pub(super) all_signatures_zip: bool,
    /// Local output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportTestPrintMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Optional chapter node ID for a fast single-chapter sample.
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    /// 1-based page to sample (default: `1`).
    #[serde(default = "default_one_usize")]
    #[schemars(range(min = 1))]
    pub(super) page: usize,
    /// `true` = 1-sheet imposed sample; `false` = 1-page trim reading PDF.
    #[serde(default)]
    pub(super) imposed_sheet: bool,
    /// Local output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportManuscriptMcpArgs {
    /// Target format (`epub`, `docx`, `markdown`, `typst_bundle`).
    pub(super) format: ExportManuscriptFormat,
    /// `work` or `volume` (`typst_bundle` always exports one volume).
    #[serde(default)]
    pub(super) scope: ExportScope,
    /// 1-based volume ID when `scope='volume'` or `format='typst_bundle'`.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Include excluded chapters when `scope='work'` (default: `false`).
    #[serde(default)]
    pub(super) include_excluded: bool,
    /// Pack Markdown images into a `.zip` when images exist (default: `true`).
    #[serde(default = "default_true")]
    pub(super) bundle_images: bool,
    /// Bundle license-permitted OS fonts into `typst_bundle` (default: `true`).
    #[serde(default = "default_true")]
    pub(super) include_system_fonts: bool,
    /// Include hidden illustrations (default: `false`).
    #[serde(default)]
    pub(super) include_hidden_images: bool,
    /// Optional RFC 3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
    #[serde(default)]
    pub(super) modified_utc: Option<String>,
    /// Local output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GenerateCalibrationSheetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Local output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProjectArchiveAction {
    Save,
    Load,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectArchiveMcpArgs {
    pub(super) action: ProjectArchiveAction,
    // Load only: archive file input.
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Save only: local `.quire` output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// Save only: embed license-permitted native OS fonts (default: `true`).
    #[serde(default)]
    pub(super) include_system_fonts: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum BookshelfAction {
    List,
    Save,
    Open,
    Delete,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct BookshelfMcpArgs {
    pub(super) action: BookshelfAction,
    /// Project slug (`1..=80` ASCII `[A-Za-z0-9_-]`, not starting with `-`).
    #[serde(default)]
    pub(super) project_id: Option<String>,
    /// Optional checkpoint label on `save`.
    #[serde(default)]
    pub(super) label: Option<String>,
    /// Optional checkpoint filename from `list` on `open`.
    #[serde(default)]
    pub(super) checkpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum LocalAssetsAction {
    List,
    RegisterFont,
    RegisterAsset,
    Remove,
    ReenableFont,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum LocalAssetsCategory {
    Fonts,
    Initials,
    Ornaments,
    Pages,
}

impl LocalAssetsCategory {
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
pub(super) struct LocalAssetsMcpArgs {
    pub(super) action: LocalAssetsAction,
    #[serde(default)]
    pub(super) category: Option<LocalAssetsCategory>,
    #[serde(default)]
    pub(super) asset_id: Option<String>,
    /// Allow replacing an existing asset (default: `false`).
    #[serde(default)]
    pub(super) overwrite: Option<bool>,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum CraftPresetAction {
    Export,
    Apply,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CraftPresetMcpArgs {
    pub(super) action: CraftPresetAction,
    /// 1-based volume ID (`export` default: 1; `apply` omitted: all volumes).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Export only: preset display name.
    #[serde(default)]
    pub(super) name: Option<String>,
    /// Export only: short preset description.
    #[serde(default)]
    pub(super) description: Option<String>,
    /// Export only: include text/page direction (default: `false`).
    #[serde(default)]
    pub(super) include_direction: Option<bool>,
    /// Apply only: apply `preset.direction` if present (default: `false`).
    #[serde(default)]
    pub(super) apply_direction: Option<bool>,
    /// Apply only: inline `.quire-preset.json` string (`<= 256 KiB`).
    #[serde(default)]
    pub(super) preset_json: Option<String>,
    // Apply only: preset file input (mutually exclusive with `preset_json`).
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Export only: optional local `.quire-preset.json` output path.
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReplaceManuscriptAction {
    Stage,
    Apply,
    Discard,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceManuscriptSourceMcpArgs {
    pub(super) action: ReplaceManuscriptAction,
    /// Stage only: keep matched per-chapter nudges (default: `false`).
    #[serde(default)]
    pub(super) preserve_nudges: Option<bool>,
    /// Stage only: policy for previously replaced illustrations.
    #[serde(default)]
    pub(super) image_conflict_policy: Option<ReplaceImageConflictPolicy>,
    /// Stage only: policy for unmatched layout chrome assets.
    #[serde(default)]
    pub(super) chrome_asset_policy: Option<ChromeAssetPolicy>,
    /// Stage only: heading hierarchy policy (default: `auto`).
    #[serde(default)]
    pub(super) structure_policy: Option<StructurePolicy>,
    /// Stage only: row_id -> drop/keep review decisions.
    #[serde(default)]
    pub(super) match_overrides: Option<BTreeMap<String, ReplaceMatchDecision>>,
    #[serde(flatten)]
    pub(super) input: FileInputArg,
    /// Staged ID from `stage` (required for `apply`, optional for `discard`).
    #[serde(default)]
    pub(super) stage_id: Option<String>,
    /// Apply only: `state_version` returned by `stage`.
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
    /// Apply only: SHA-256 `source_digest` returned by `stage`.
    #[serde(default)]
    pub(super) source_digest: Option<String>,
}
