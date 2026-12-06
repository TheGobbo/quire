use schemars::JsonSchema;
use serde::Deserialize;

use quire_core::command::{default_one_usize, default_preview_max_pages, default_volume_id};
use quire_core::model::{AssetId, NodeId};
use quire_core::session::{ImpositionPatch, TypographyPatch};
use quire_core::typeset::{PreviewFormat, PreviewPageKind};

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
    /// Filename hint (e.g. `'book.epub'` or `'book.pdf'`) when using `base64_data`.
    #[serde(default)]
    pub(super) filename: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplaceBookAssetMcpArgs {
    /// Book illustration asset_id from `inspect_images` to replace.
    pub(super) asset_id: AssetId,
    /// Optional MIME type hint (e.g. `'image/png'`, `'image/jpeg'`, `'image/webp'`, `'image/svg+xml'`); inferred from bytes/filename when omitted.
    #[serde(default)]
    pub(super) mime: Option<String>,
    /// Local image file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP).
    #[serde(default)]
    pub(super) upload_id: Option<String>,
    /// Base64-encoded image bytes for remote replacement without HTTP upload.
    #[serde(default)]
    pub(super) base64_data: Option<String>,
    /// Optional filename hint (e.g. `'plate-01.png'`) when using `base64_data`.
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
    /// Optional named special-page selector (`title_page`, `divider_page`, `end_page`).
    #[serde(default)]
    pub(super) page_kind: Option<PreviewPageKind>,
    /// Local file/dir path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    pub(super) output_path: Option<String>,
    /// When `format='svg'`, include raw SVG XML inline in JSON (defaults to false when HTTP download URLs or `output_path` are used).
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
