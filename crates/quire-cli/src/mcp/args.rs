use schemars::JsonSchema;
use serde::Deserialize;

use quire_core::command::{default_one_usize, default_preview_max_pages, default_volume_id};
use quire_core::export::{ExportManuscriptFormat, ExportScope};
use quire_core::importer::CombineMode;
use quire_core::model::{AssetId, NodeId};
use quire_core::session::{
    ChromeAssetPolicy, ImpositionPatch, ReplaceImageConflictPolicy, TypographyPatch,
};
use quire_core::typeset::{PreviewFormat, PreviewPageKind};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportFileMcpArg {
    /// Local file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded file contents for remote import without HTTP upload.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Filename hint (e.g. `'part-01.docx'`, `'02-chapter.md'`) used for format detection and warnings.
    #[serde(default)]
    pub(super) filename: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportSourceMcpArgs {
    /// Local file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded file contents for remote import without HTTP upload.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Filename hint (e.g. `'book.epub'`, `'draft.docx'`, or `'book.pdf'`) when using `base64_data`.
    #[serde(default)]
    pub(super) filename: Option<String>,
    /// Ordered list of literary manuscript files (`.epub`, `.docx`, `.html`/`.xhtml`, `.md`, `.txt`) to combine into one project (`<= 200` files, `<= 256 MiB` total). Mutually exclusive with single-file inputs and `bundle_*`.
    #[serde(default)]
    pub(super) files: Option<Vec<ImportFileMcpArg>>,
    /// HTTP upload token (`POST /api/upload`) for a Stored `.zip` combine batch containing `0000-manifest.json` + ordered files. Mutually exclusive with single-file inputs and `files`.
    #[serde(default)]
    pub(super) bundle_upload_id: Option<String>,
    /// Local path to a Stored `.zip` combine batch containing `0000-manifest.json` + ordered files (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) bundle_path: Option<String>,
    /// How to group multi-file combine inputs (`auto`, `wrap_as_parts`, `wrap_as_books`, `wrap_as_volumes`, `flat`). Valid only with `files`, `bundle_upload_id`, or `bundle_path`.
    #[serde(default)]
    pub(super) combine_mode: Option<CombineMode>,
    /// Optional combined book title override. Valid only with `files`, `bundle_upload_id`, or `bundle_path`.
    #[serde(default)]
    pub(super) title: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct AppendManuscriptMcpArgs {
    /// Local file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded manuscript bytes.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Filename hint (e.g. `'bonus-chapter.docx'` or `'epilogue.md'`).
    #[serde(default)]
    pub(super) filename: Option<String>,
    /// How to group the appended manuscript's nodes (`auto`, `wrap_as_parts`, `wrap_as_books`, `wrap_as_volumes`, `flat`; default: `auto`).
    #[serde(default)]
    pub(super) mode: Option<CombineMode>,
    /// Optional 1-based physical volume ID to receive the appended chapters (mutually exclusive with `new_volume_title`; defaults to the last volume).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) target_volume_id: Option<u32>,
    /// Optional title for a newly created physical volume receiving the appended chapters (mutually exclusive with `target_volume_id`).
    #[serde(default)]
    pub(super) new_volume_title: Option<String>,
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
    /// Original filename used to match against book illustration export names or stems.
    pub(super) filename: String,
    /// Optional MIME type hint; content sniffing always takes precedence.
    #[serde(default)]
    pub(super) mime: Option<String>,
    /// Local image file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded image bytes.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Optional declared byte size when the caller skipped transferring an oversize file (>64 MiB).
    #[serde(default)]
    pub(super) declared_size_bytes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceBookAssetMcpArgs {
    /// Book illustration asset_id from `inspect_images` to replace (required for single-asset replacement; omitted when `batch_action` is set).
    #[serde(default)]
    pub(super) asset_id: Option<AssetId>,
    /// Optional staged batch action (`stage`, `apply`, `discard`) for replacing multiple book illustrations atomically in one undo step.
    #[serde(default)]
    pub(super) batch_action: Option<ReplaceAssetBatchAction>,
    /// Loose named replacement files for `batch_action: "stage"` (mutually exclusive with ZIP input `path`/`upload_id`/`base64_data`).
    #[serde(default)]
    pub(super) files: Option<Vec<ReplaceBatchFileMcpArg>>,
    /// Staged batch identifier returned by `batch_action: "stage"` (required for `"apply"`, optional for `"discard"`).
    #[serde(default)]
    pub(super) batch_id: Option<String>,
    /// Optional subset of matched `asset_id` values to apply during `batch_action: "apply"` (defaults to all matched rows).
    #[serde(default)]
    pub(super) selected_asset_ids: Option<Vec<AssetId>>,
    /// Optional `state_version` guard for `batch_action: "apply"`; fails with `stale_preview` if project state changed since staging.
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
    /// Optional MIME type hint (e.g. `'image/png'`, `'image/jpeg'`, `'image/webp'`, `'image/svg+xml'`); inferred from bytes/filename when omitted.
    #[serde(default)]
    pub(super) mime: Option<String>,
    /// Local image or `.zip` file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded image or `.zip` bytes for remote replacement without HTTP upload.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Optional filename hint (e.g. `'plate-01.png'` or `'plates.zip'`) when using `base64_data`.
    #[serde(default)]
    pub(super) filename: Option<String>,
    /// Optional 1-based physical volume ID whose trim/margins are used to compute the returned print DPI (defaults to the first volume referencing this image).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportBookAssetsZipMcpArgs {
    /// Local output `.zip` path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    pub(super) write_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SetTypographyMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    #[serde(default)]
    pub(super) patch: Option<TypographyPatch>,
    /// When `true`, compute estimated page and blank-verso impact without mutating project state.
    #[serde(default)]
    pub(super) dry_run: Option<bool>,
    /// Optional project `state_version` guard; rejects with `stale_preview` if state changed.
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
    /// Optional chapter `node_id` (defaults to the first chapter in the volume).
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    #[serde(default = "default_preview_max_pages")]
    #[schemars(range(min = 1, max = 20))]
    pub(super) max_pages: usize,
    /// Zero-based starting page offset for sliding-window browsing through longer chapters.
    #[serde(default)]
    pub(super) page_offset: usize,
    /// Allow previewing an excluded/unassigned chapter using the volume's typography settings.
    #[serde(default)]
    pub(super) allow_unassigned: bool,
    #[serde(default)]
    pub(super) format: PreviewFormat,
    /// Optional named special-page selector (`title_page`, `divider_page`, `end_page`, `added_page`).
    #[serde(default)]
    pub(super) page_kind: Option<PreviewPageKind>,
    /// Stable ID of an added binder page when `page_kind` is `"added_page"`.
    #[serde(default)]
    pub(super) added_page_id: Option<String>,
    /// Local file/dir path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// When `format='svg'`, return raw SVG XML inline in JSON (`svgs`) without allocating HTTP `page_download_urls` file tokens (defaults to false over HTTP or when `output_path` is set).
    #[serde(default)]
    pub(super) inline_svg: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct CompileBookMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Local path to save the un-imposed reading PDF (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) write_raw_pdf_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImposePdfMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Optional 1-based signature number to export just that signature while keeping global page numbers and collation step.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) signature_index: Option<usize>,
    /// Export every individual signature as separate PDFs bundled into one `.zip` archive.
    #[serde(default)]
    pub(super) all_signatures_zip: bool,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportTestPrintMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    pub(super) volume_id: u32,
    /// Optional chapter `node_id` for a fast single-chapter EPUB test print. When omitted, `page` counts from page 1 of the full volume (compiled if needed) or of the imported PDF.
    #[serde(default)]
    pub(super) node_id: Option<NodeId>,
    /// 1-based starting page to sample (default: `1`).
    #[serde(default = "default_one_usize")]
    #[schemars(range(min = 1))]
    pub(super) page: usize,
    /// If `true`, impose a 1-sheet physical sample using the volume's imposition settings; if `false`, emit a 1-page trim-size reading PDF.
    #[serde(default)]
    pub(super) imposed_sheet: bool,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExportManuscriptMcpArgs {
    /// Target export format (`epub`, `docx`, `markdown`, or `typst_bundle`).
    pub(super) format: ExportManuscriptFormat,
    /// Export scope (`work` or `volume`; `typst_bundle` always exports a single physical volume).
    #[serde(default)]
    pub(super) scope: ExportScope,
    /// Optional 1-based physical volume ID (used when `scope == "volume"` or `format == "typst_bundle"`; defaults to volume 1).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Include chapters excluded from physical print volumes when `scope == "work"` (default: `false`).
    #[serde(default)]
    pub(super) include_excluded: bool,
    /// Bundle Markdown illustrations into a `.zip` (`manuscript.md` + `images/*`) when images exist (default: `true`).
    #[serde(default = "default_true")]
    pub(super) bundle_images: bool,
    /// Bundle referenced OS system fonts permitted by OpenType `OS/2.fsType` (`<= Editable`) into Typst `.zip` exports (default: `true`).
    #[serde(default = "default_true")]
    pub(super) include_system_fonts: bool,
    /// Include illustrations marked `ImagePlacement::Hidden` in manuscript exports (default: `false`).
    #[serde(default)]
    pub(super) include_hidden_images: bool,
    /// Optional RFC 3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for package metadata; defaults to current UTC time.
    #[serde(default)]
    pub(super) modified_utc: Option<String>,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    pub(super) output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct GenerateCalibrationSheetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Local output path (required in stdio mode; disabled over HTTP).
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
    /// Local archive path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    #[serde(default)]
    pub(super) filename: Option<String>,
    /// Save only (rejected on `load`): whether `save` embeds referenced non-bundled native system
    /// fonts permitted by OpenType `OS/2.fsType` (defaults to `true`; pass `false` for
    /// same-machine draft snapshots).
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
    /// Stable project slug (1..=80 ASCII alphanumeric, `-`, `_`, not starting with `-`; defaults to active bookshelf project or slug of book title on save).
    #[serde(default)]
    pub(super) project_id: Option<String>,
    /// Optional short checkpoint tag to snapshot the saved state under.
    #[serde(default)]
    pub(super) label: Option<String>,
    /// Optional checkpoint filename from `list` to restore an earlier revision on `open`.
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
    /// Allow replacing an existing asset with the same id/filename (default: `false`).
    #[serde(default)]
    pub(super) overwrite: Option<bool>,
    /// Local path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    #[serde(default)]
    pub(super) filename: Option<String>,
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
    /// Action to perform: `export` a reusable `.quire-preset.json` or `apply` one to this project.
    pub(super) action: CraftPresetAction,
    /// Optional 1-based physical volume ID (on `export`, defaults to volume 1; on `apply`, omitted applies to all volumes in one undo step).
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub(super) volume_id: Option<u32>,
    /// Export only: display name stored inside the preset JSON.
    #[serde(default)]
    pub(super) name: Option<String>,
    /// Export only: optional short description stored inside the preset JSON.
    #[serde(default)]
    pub(super) description: Option<String>,
    /// Export only: opt-in to include `text_direction` and `page_direction` (default: `false`).
    #[serde(default)]
    pub(super) include_direction: Option<bool>,
    /// Apply only: opt-in to apply `preset.direction` when present (default: `false`).
    #[serde(default)]
    pub(super) apply_direction: Option<bool>,
    /// Apply only: inline `.quire-preset.json` content (<= 256 KiB; mutually exclusive with `path`/`upload_id`).
    #[serde(default)]
    pub(super) preset_json: Option<String>,
    /// Apply only: local preset file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Apply only: HTTP upload token (`POST /api/upload`) containing a `.quire-preset.json` file.
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Export only: optional local `.quire-preset.json` output path (stdio mode only; disabled over HTTP).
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
    /// Lifecycle step: `stage` (dry-run and stage), `apply` (commit exact staged plan), or `discard` (free staged memory).
    pub(super) action: ReplaceManuscriptAction,
    /// Stage only: keep per-chapter leading/tracking nudges on matched chapters (default: `false`).
    #[serde(default)]
    pub(super) preserve_nudges: Option<bool>,
    /// Stage only: conflict policy for illustrations previously replaced in Quire (`preserve_quire_replaced` or `overwrite_with_incoming`).
    #[serde(default)]
    pub(super) image_conflict_policy: Option<ReplaceImageConflictPolicy>,
    /// Stage only: policy for layout chrome slots pointing to unmatched old book assets (`promote_to_custom` or `clear_unmatched`).
    #[serde(default)]
    pub(super) chrome_asset_policy: Option<ChromeAssetPolicy>,
    /// Stage only: local manuscript path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Stage only: HTTP upload token (`POST /api/upload`).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Stage only: base64-encoded replacement manuscript bytes.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Stage only: filename hint (e.g. `'manuscript-v2.docx'` or `'draft.md'`).
    #[serde(default)]
    pub(super) filename: Option<String>,
    /// Apply (required) or Discard (optional): staged identifier returned by `action: "stage"`. When provided on `discard`, only clears the staged replacement if its `stage_id` matches.
    #[serde(default)]
    pub(super) stage_id: Option<String>,
    /// Apply only: project `state_version` returned by `action: "stage"` (`stale_preview` on mismatch).
    #[serde(default)]
    pub(super) expected_state_version: Option<u64>,
    /// Apply only: SHA-256 `source_digest` returned by `action: "stage"`.
    #[serde(default)]
    pub(super) source_digest: Option<String>,
}
