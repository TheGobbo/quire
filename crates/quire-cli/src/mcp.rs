use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use quire_core::command::{
    CompileBookArgs, ConfigureImageArgs, CoreCommand, CoreOutput, EditTextCommand, EditTextMcpArgs,
    EmptyArgs, ExportTestPrintArgs, GenerateCalibrationSheetArgs, GetTracesArgs,
    GetVolumeSettingsArgs, ImposePdfArgs, InspectImagesArgs, InspectStructureArgs,
    NudgeTrailingPagesArgs, OrganizeLiteraryCommand, OrganizeLiteraryMcpArgs,
    PhysicalSplitsCommand, PreviewChapterArgs, ReadChapterArgs, ReplaceBookAssetCommand,
    SetCompileLimitArgs, SetImpositionArgs, SetMemoryProfileArgs, SetPhysicalSplitsMcpArgs,
    SetTypographyArgs, ToggleNodeExcludedArgs, default_one_usize, default_preview_max_pages,
    default_volume_id,
};
use quire_core::error::{SessionError, StructuredError, format_error_chain};
use quire_core::importer::ImporterRegistry;
use quire_core::model::{AssetId, NodeId, QUIRE_VERSION, format_f64_compact};
use quire_core::session::{ImpositionPatch, QuireSession, TypographyPatch};
use quire_core::typeset::PreviewFormat;
use quire_import_epub::EpubImporter;

use crate::files::FileStore;
use crate::host::HostServices;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

const MCP_INSTRUCTIONS: &str = "\
Quire is a local-first craft bookbinding engine that turns books (EPUB or pre-typeset PDF) into \
imposed, print-ready Folio, Quarto, Octavo, or Sextodecimo signature PDFs.

Recommended workflow:
1. Import a book with `import_source` (.epub for full typesetting, or .pdf for direct signature imposition; stdio: local `path` or `base64_data`; HTTP: `upload_id` from `POST /api/upload` or `base64_data` + `filename`), or resume a saved book from the local `bookshelf` (`list`/`open`).
2. Inspect structure & boilerplate with `inspect_structure` and `get_volume_settings`. Note: for imported PDFs (`source_kind: 'pdf'`), skip steps 3–6 and configure imposition directly with `set_imposition`, `compile_book`, and `impose_pdf`.
3. Optionally group/ungroup chapters into literary containers (`organize_literary`: `group`, `ungroup`, `update`), exclude/restore individual leaf nodes (`toggle_node_excluded`), and split into bindable physical books (`set_physical_splits`: `explicit` expands container IDs and enforces reading order; `auto` uses layout-aware page estimates and supports `respect_containers: true`).
4. Clean text (`edit_text`: `edit_block`, `delete_block`, `delete_blocks`, `replace` with `dry_run`/`include_titles`/`whole_word`, or `smart_typography` with `dry_run: true` and optional `rules`; page samples per chapter with `samples`) and inspect, configure, export, or replace book illustrations (`inspect_images`, `configure_image`, `replace_book_asset`, `export_book_assets_zip`). Revert or reapply edits anytime with `undo` / `redo`.
5. Customize craft typography (`set_typography`: `text_direction` = ltr|rtl, `page_direction` = ltr|rtl for left/right-bound books, `chapter_start` = recto|next_page|same_page, `toc`, `chapter_heading_style`, `page_number_position`, margins, fonts, `drop_cap`, `clear_chapter_overrides`) and imposition (`set_imposition`: `page_direction`, creep, flip_edge, marks, calibration offsets).
6. For instant before/after typography checks, use `preview_chapter` (compiles only 1 chapter, 1..=20 pages as vector SVG or compact PDF) or `export_test_print` (1-page trim-size reading PDF or 1-sheet physical sample) before compiling the full volume.
7. Compile & diagnose (`compile_book`) for exact pages, spine thickness, blank versos, short 1-4 line trailing pages, layout/glyph/gutter warnings, and signature fit. Tune memory/cache behavior with `set_memory_profile` (and host-only `set_compile_limit` if needed). Use `nudge_trailing_pages` (supports `dry_run: true`) to pull back short trailing pages cleanly.
8. Export imposed sheets with `impose_pdf` (returns `scale_factor` & `warnings`) and a 1-sheet registration test with `generate_calibration_sheet`. Over HTTP (`quire serve`), host filesystem paths are disabled and outputs include direct `download_url` links.
9. Persist work across restarts on the local `bookshelf` (`save`/`open`/`list`/`delete` with rolling checkpoints), export a portable `.quire` archive via `project_archive`, and inspect privacy-safe execution traces via `get_traces`.

All tool arguments and patch/config objects reject unknown keys and wrong types strictly; check `tools/list` schemas or `get_volume_settings` for exact field names.";

pub fn env_verbose_enabled() -> bool {
    env::var("QUIRE_LOG")
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "debug" | "trace" | "verbose" | "info"
            )
        })
        .unwrap_or(false)
}

#[derive(Debug)]
struct McpToolError {
    message: String,
    structured: Option<StructuredError>,
}

impl McpToolError {
    fn from_session(err: SessionError) -> Self {
        Self {
            message: format_error_chain(&err),
            structured: Some(err.to_structured()),
        }
    }

    fn invalid_input(msg: impl Into<String>) -> Self {
        Self::from_session(SessionError::InvalidInput(msg.into()))
    }

    #[cfg(test)]
    fn contains(&self, pat: &str) -> bool {
        self.message.contains(pat)
    }
}

impl From<SessionError> for McpToolError {
    fn from(err: SessionError) -> Self {
        Self::from_session(err)
    }
}

impl From<String> for McpToolError {
    fn from(message: String) -> Self {
        Self {
            message,
            structured: None,
        }
    }
}

impl From<&str> for McpToolError {
    fn from(message: &str) -> Self {
        Self {
            message: message.to_string(),
            structured: None,
        }
    }
}

/// Optional HTTP transport context allowing LAN upload/download without server filesystem paths.
#[derive(Clone)]
pub struct HttpContext {
    pub base_url: String,
    pub session_id: String,
    pub files: Arc<FileStore>,
    /// Whether `set_compile_limit` is permitted (true for loopback/host; false for remote LAN peers).
    pub can_override_compile_limit: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportSourceMcpArgs {
    /// Local file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP/LAN).
    #[serde(default)]
    upload_id: Option<String>,
    /// Base64-encoded file contents for remote import without HTTP upload.
    #[serde(default)]
    base64_data: Option<String>,
    /// Filename hint (e.g. `'book.epub'` or `'book.pdf'`) when using `base64_data`.
    #[serde(default)]
    filename: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReplaceBookAssetMcpArgs {
    /// Book illustration asset_id from `inspect_images` to replace.
    asset_id: AssetId,
    /// Optional MIME type hint (e.g. `'image/png'`, `'image/jpeg'`, `'image/webp'`, `'image/svg+xml'`); inferred from bytes/filename when omitted.
    #[serde(default)]
    mime: Option<String>,
    /// Local image file path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    path: Option<String>,
    /// Token returned by `POST /api/upload` (recommended over HTTP/LAN).
    #[serde(default)]
    upload_id: Option<String>,
    /// Base64-encoded image bytes for remote replacement without HTTP upload.
    #[serde(default)]
    base64_data: Option<String>,
    /// Optional filename hint (e.g. `'plate-01.png'`) when using `base64_data`.
    #[serde(default)]
    filename: Option<String>,
    /// Optional 1-based physical volume ID whose trim/margins are used to compute the returned print DPI (defaults to the first volume referencing this image).
    #[serde(default)]
    #[schemars(range(min = 1))]
    volume_id: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportBookAssetsZipMcpArgs {
    /// Local output `.zip` path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    write_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetTypographyMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    volume_id: Option<u32>,
    #[serde(default)]
    patch: Option<TypographyPatch>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SetImpositionMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    volume_id: Option<u32>,
    #[serde(default)]
    patch: Option<ImpositionPatch>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewChapterMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    volume_id: u32,
    /// Optional chapter `node_id` (defaults to the first chapter in the volume).
    #[serde(default)]
    node_id: Option<NodeId>,
    #[serde(default = "default_preview_max_pages")]
    #[schemars(range(min = 1, max = 20))]
    max_pages: usize,
    /// Zero-based starting page offset for sliding-window browsing through longer chapters.
    #[serde(default)]
    page_offset: usize,
    /// Allow previewing an excluded/unassigned chapter using the volume's typography settings.
    #[serde(default)]
    allow_unassigned: bool,
    #[serde(default)]
    format: PreviewFormat,
    /// Local file/dir path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    output_path: Option<String>,
    /// When `format='svg'`, include raw SVG XML inline in JSON (defaults to false when HTTP download URLs or `output_path` are used).
    #[serde(default)]
    inline_svg: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CompileBookMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    volume_id: u32,
    /// Local path to save the un-imposed reading PDF (stdio mode only; disabled over HTTP).
    #[serde(default)]
    write_raw_pdf_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImposePdfMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    volume_id: u32,
    /// Optional 1-based signature number to export just that signature while keeping global page numbers and collation step.
    #[serde(default)]
    #[schemars(range(min = 1))]
    signature_index: Option<usize>,
    /// Export every individual signature as separate PDFs bundled into one `.zip` archive.
    #[serde(default)]
    all_signatures_zip: bool,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportTestPrintMcpArgs {
    #[serde(default = "default_volume_id")]
    #[schemars(range(min = 1))]
    volume_id: u32,
    /// Optional chapter `node_id` for a fast single-chapter EPUB test print. When omitted, `page` counts from page 1 of the full volume (compiled if needed) or of the imported PDF.
    #[serde(default)]
    node_id: Option<NodeId>,
    /// 1-based starting page to sample (default: `1`).
    #[serde(default = "default_one_usize")]
    #[schemars(range(min = 1))]
    page: usize,
    /// If `true`, impose a 1-sheet physical sample using the volume's imposition settings; if `false`, emit a 1-page trim-size reading PDF.
    #[serde(default)]
    imposed_sheet: bool,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    output_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GenerateCalibrationSheetMcpArgs {
    #[serde(default)]
    #[schemars(range(min = 1))]
    volume_id: Option<u32>,
    /// Local output path (required in stdio mode; disabled over HTTP).
    #[serde(default)]
    output_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ProjectArchiveAction {
    Save,
    Load,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectArchiveMcpArgs {
    action: ProjectArchiveAction,
    /// Local archive path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    upload_id: Option<String>,
    #[serde(default)]
    base64_data: Option<String>,
    #[serde(default)]
    filename: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BookshelfAction {
    List,
    Save,
    Open,
    Delete,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BookshelfMcpArgs {
    action: BookshelfAction,
    /// Stable project slug (1..=80 ASCII alphanumeric, `-`, `_`, not starting with `-`; defaults to active bookshelf project or slug of book title on save).
    #[serde(default)]
    project_id: Option<String>,
    /// Optional short checkpoint tag when overwriting an existing saved project.
    #[serde(default)]
    label: Option<String>,
    /// Optional checkpoint filename from `list` to restore an earlier revision on `open`.
    #[serde(default)]
    checkpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LocalAssetsAction {
    List,
    RegisterFont,
    RegisterAsset,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LocalAssetsCategory {
    Fonts,
    Initials,
    Ornaments,
    Pages,
}

impl LocalAssetsCategory {
    const fn as_str(self) -> &'static str {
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
struct LocalAssetsMcpArgs {
    action: LocalAssetsAction,
    #[serde(default)]
    category: Option<LocalAssetsCategory>,
    #[serde(default)]
    asset_id: Option<String>,
    /// Allow replacing an existing asset with the same id/filename (default: `false`).
    #[serde(default)]
    overwrite: Option<bool>,
    /// Local path (stdio mode only; disabled over HTTP).
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    upload_id: Option<String>,
    #[serde(default)]
    base64_data: Option<String>,
    #[serde(default)]
    filename: Option<String>,
}

/// Headless MCP Server wrapping a single `QuireSession` command bus.
/// Shared identically by stdio (`quire mcp`) and Streamable HTTP (`quire serve`, isolated per session).
pub struct McpServer {
    pub session: QuireSession,
    host: Arc<HostServices>,
    synced_font_rev: u64,
    synced_craft_rev: u64,
    /// Craft asset IDs injected into `self.session` from the shared local library (as opposed to
    /// archive-embedded custom assets belonging to the open book). Only these IDs may be updated
    /// or removed when syncing sibling sessions' library mutations.
    library_craft_ids: HashSet<String>,
    active_bookshelf_id: Option<String>,
    /// Cached HTTP file-store token `(fnv1a_hash, byte_len, token)` for the active PDF project's
    /// immutable source bytes so repeated `compile_book` calls do not duplicate large PDFs on disk.
    cached_source_pdf_token: Option<(u64, usize, String)>,
}

impl McpServer {
    pub fn new() -> Self {
        Self::new_with_verbose(env_verbose_enabled())
    }

    pub fn new_with_verbose(verbose: bool) -> Self {
        Self::with_host(Arc::new(HostServices::from_env()), verbose)
    }

    pub fn with_host(host: Arc<HostServices>, verbose: bool) -> Self {
        let mut session = QuireSession::new();
        session.set_verbose_logging(verbose);
        let synced_font_rev = host.assets().load_fonts_into(&mut session).unwrap_or(0);
        let synced_craft_rev = host.assets().craft_revision();
        Self {
            session,
            host,
            synced_font_rev,
            synced_craft_rev,
            library_craft_ids: HashSet::new(),
            active_bookshelf_id: None,
            cached_source_pdf_token: None,
        }
    }

    /// Synchronizes this session's fonts and local craft assets with any installations, overwrites,
    /// or removals performed by sibling sessions sharing the same `HostServices`.
    /// Fast path is two lock-free atomic loads when nothing changed.
    pub fn sync_library(&mut self) {
        let assets = self.host.assets();
        let latest_font_rev = assets.font_revision();
        if self.synced_font_rev != latest_font_rev
            && let Ok(rev) = assets.reload_fonts_into(&mut self.session)
        {
            self.synced_font_rev = rev;
        }
        let latest_craft_rev = assets.craft_revision();
        if self.synced_craft_rev != latest_craft_rev {
            self.synced_craft_rev = assets.sync_craft_assets_into(
                &mut self.session,
                &mut self.library_craft_ids,
                self.synced_craft_rev,
            );
        }
    }

    /// Processes a single JSON-RPC 2.0 request string. Returns `None` for notifications.
    pub fn handle_message(&mut self, raw: &str, http_ctx: Option<&HttpContext>) -> Option<Value> {
        let req: Value = match serde_json::from_str(raw) {
            Ok(v) => v,
            Err(e) => {
                return Some(json_rpc_error(
                    Value::Null,
                    -32700,
                    &format!("parse error: {e}"),
                ));
            }
        };
        self.handle_parsed_value(req, http_ctx)
    }

    /// Processes an already-parsed JSON-RPC 2.0 request `Value` (avoiding double parsing over HTTP).
    /// Returns `None` for notifications. Any unexpected panic inside tool dispatch is caught and
    /// converted to a JSON-RPC `-32603` internal error so neither stdio nor HTTP sessions crash.
    pub fn handle_parsed_value(
        &mut self,
        req: Value,
        http_ctx: Option<&HttpContext>,
    ) -> Option<Value> {
        if !req.is_object() {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                "invalid request: expected a single JSON-RPC object (batch arrays are not supported)",
            ));
        }

        let id = req.get("id").cloned();
        let Some(method) = req.get("method").and_then(Value::as_str) else {
            return id.map(|i| json_rpc_error(i, -32600, "invalid request: missing method"));
        };
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        let id = id?;

        match method {
            "initialize" => Some(json_rpc_ok(
                id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "quire",
                        "version": QUIRE_VERSION
                    },
                    "instructions": MCP_INSTRUCTIONS
                }),
            )),
            "ping" => Some(json_rpc_ok(id, json!({}))),
            "tools/list" => Some(json_rpc_ok(id, json!({ "tools": tool_definitions() }))),
            "tools/call" => {
                if !params.is_object() {
                    return Some(json_rpc_error(
                        id,
                        -32602,
                        "invalid params: expected JSON object with string field 'name'",
                    ));
                }
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(json_rpc_error(
                        id,
                        -32602,
                        "invalid params: missing required string field 'name'",
                    ));
                };
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(v) if v.is_object() => v.clone(),
                    Some(_) => {
                        let se =
                            SessionError::InvalidInput("arguments must be a JSON object".into())
                                .to_structured();
                        return Some(json_rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": se.message }],
                                "isError": true,
                                "_meta": { "quire_error": se }
                            }),
                        ));
                    }
                };
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    self.dispatch_tool(name, &args, http_ctx)
                }));
                match outcome {
                    Ok(Ok(payload)) => {
                        let text = serde_json::to_string_pretty(&payload)
                            .unwrap_or_else(|_| payload.to_string());
                        Some(json_rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": text }],
                                "isError": false
                            }),
                        ))
                    }
                    Ok(Err(err)) => {
                        let mut result = json!({
                            "content": [{ "type": "text", "text": err.message }],
                            "isError": true
                        });
                        if let Some(structured) = err.structured
                            && let Some(obj) = result.as_object_mut()
                        {
                            obj.insert("_meta".into(), json!({ "quire_error": structured }));
                        }
                        Some(json_rpc_ok(id, result))
                    }
                    Err(panic_payload) => {
                        let detail = panic_payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| panic_payload.downcast_ref::<String>().map(String::as_str))
                            .unwrap_or("unexpected internal error");
                        Some(json_rpc_error(
                            id,
                            -32603,
                            &format!("internal error during '{name}': {detail}"),
                        ))
                    }
                }
            }
            other => Some(json_rpc_error(
                id,
                -32601,
                &format!("method not found: {other}"),
            )),
        }
    }

    fn volume_download_slug(&self, volume_id: u32, suffix: &str) -> String {
        let title = self
            .session
            .project()
            .ok()
            .and_then(|p| {
                p.volumes
                    .iter()
                    .find(|v| v.id == volume_id)
                    .map(|v| {
                        if let Some(sub) = &v.subtitle
                            && !sub.trim().is_empty()
                        {
                            format!("{}-{}", v.title, sub)
                        } else {
                            v.title.clone()
                        }
                    })
                    .or_else(|| Some(p.title().to_string()))
            })
            .unwrap_or_else(|| format!("book-{volume_id}"));
        slug_download_name(&title, suffix)
    }

    fn project_download_slug(&self, suffix: &str) -> String {
        let title = self
            .session
            .project()
            .ok()
            .map(|p| p.title())
            .unwrap_or("project");
        slug_download_name(title, suffix)
    }

    fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        self.sync_library();
        match name {
            "import_source" => {
                let parsed: ImportSourceMcpArgs = parse_args(args)?;
                let (filename_opt, bytes) = resolve_input_bytes_opt(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    None,
                )?;
                let registry = ImporterRegistry::new().with_importer(EpubImporter);
                let report =
                    self.session
                        .import_with_registry(&registry, filename_opt.as_deref(), bytes)?;
                self.active_bookshelf_id = None;
                self.cached_source_pdf_token = None;
                let (_, craft_rev) = self
                    .host
                    .assets()
                    .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
                self.synced_craft_rev = craft_rev;
                to_json(report)
            }
            "inspect_structure" => {
                let parsed: InspectStructureArgs = parse_args(args)?;
                match self
                    .session
                    .execute(CoreCommand::InspectStructure(parsed))?
                {
                    CoreOutput::Structure(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "get_volume_settings" => {
                let parsed: GetVolumeSettingsArgs = parse_args(args)?;
                match self
                    .session
                    .execute(CoreCommand::GetVolumeSettings(parsed))?
                {
                    CoreOutput::VolumeSettings(view) => to_json(*view),
                    _ => unreachable!(),
                }
            }
            "organize_literary" => {
                let parsed: OrganizeLiteraryMcpArgs = parse_args(args)?;
                let cmd = OrganizeLiteraryCommand::try_from(parsed)?;
                match self.session.execute(CoreCommand::OrganizeLiterary(cmd))? {
                    CoreOutput::LiteraryGrouped { created_node_id } => {
                        Ok(json!({ "created_node_id": created_node_id.0 }))
                    }
                    CoreOutput::LiteraryUngrouped {
                        node_id,
                        restored_children,
                    } => Ok(json!({
                        "ungrouped": node_id.0,
                        "restored_children": restored_children
                    })),
                    CoreOutput::LiteraryUpdated { node_id } => Ok(json!({ "updated": node_id.0 })),
                    _ => unreachable!(),
                }
            }
            "set_physical_splits" => {
                let parsed: SetPhysicalSplitsMcpArgs = parse_args(args)?;
                let cmd = PhysicalSplitsCommand::try_from(parsed)?;
                match self.session.execute(CoreCommand::SetPhysicalSplits(cmd))? {
                    CoreOutput::PhysicalSplits(summary) => to_json(summary),
                    _ => unreachable!(),
                }
            }
            "toggle_node_excluded" => {
                let parsed: ToggleNodeExcludedArgs = parse_args(args)?;
                match self
                    .session
                    .execute(CoreCommand::ToggleNodeExcluded(parsed))?
                {
                    CoreOutput::ToggleExcluded(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "read_chapter" => {
                let parsed: ReadChapterArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::ReadChapter(parsed))? {
                    CoreOutput::Chapter(view) => to_json(view),
                    _ => unreachable!(),
                }
            }
            "edit_text" => {
                let parsed: EditTextMcpArgs = parse_args(args)?;
                let cmd = EditTextCommand::try_from(parsed)?;
                match self.session.execute(CoreCommand::EditText(cmd))? {
                    CoreOutput::BlockEdited(res) => {
                        let mut out = json!({ "ok": true, "changed": res.changed });
                        if !res.warnings.is_empty()
                            && let Some(obj) = out.as_object_mut()
                        {
                            obj.insert("warnings".into(), json!(res.warnings));
                        }
                        Ok(out)
                    }
                    CoreOutput::BlockDeleted => Ok(json!({ "ok": true })),
                    CoreOutput::BlocksDeleted { deleted } => Ok(json!({ "deleted": deleted })),
                    CoreOutput::TextReplaced(report) => to_json(report),
                    CoreOutput::SmartTypography(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "undo" => {
                let _: EmptyArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::Undo)? {
                    CoreOutput::Undone(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "redo" => {
                let _: EmptyArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::Redo)? {
                    CoreOutput::Redone(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "inspect_images" => {
                let parsed: InspectImagesArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::InspectImages(parsed))? {
                    CoreOutput::Images(imgs) => to_json(imgs),
                    _ => unreachable!(),
                }
            }
            "configure_image" => {
                let parsed: ConfigureImageArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::ConfigureImage(parsed))? {
                    CoreOutput::ImageConfigured { asset_id, spec } => {
                        Ok(json!({ "configured": asset_id.0, "spec": spec }))
                    }
                    _ => unreachable!(),
                }
            }
            "replace_book_asset" => {
                let parsed: ReplaceBookAssetMcpArgs = parse_args(args)?;
                if parsed.path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'path' is disabled over HTTP for security. Upload your image via POST /api/upload and pass the returned 'upload_id', or pass 'base64_data'.",
                    ));
                }
                let (filename_opt, bytes) = resolve_input_bytes_opt(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    None,
                )?;
                let mime = parsed
                    .mime
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        filename_opt
                            .as_deref()
                            .and_then(guess_image_mime_from_filename)
                            .map(ToString::to_string)
                    })
                    .unwrap_or_default();
                match self.session.execute(CoreCommand::ReplaceBookAsset(
                    ReplaceBookAssetCommand {
                        asset_id: parsed.asset_id,
                        mime,
                        bytes,
                        volume_id: parsed.volume_id,
                    },
                ))? {
                    CoreOutput::BookAssetReplaced(diag) => to_json(diag),
                    _ => unreachable!(),
                }
            }
            "export_book_assets_zip" => {
                let parsed: ExportBookAssetsZipMcpArgs = parse_args(args)?;
                let write_path = parsed.write_path.as_deref();
                if write_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'write_path' is disabled over HTTP; download via returned download_url",
                    ));
                }
                if write_path.is_none() && http_ctx.is_none() {
                    return Err(McpToolError::invalid_input(
                        "write_path is required in stdio mode",
                    ));
                }
                let (zip_bytes, asset_count) =
                    match self.session.execute(CoreCommand::ExportBookAssetsZip)? {
                        CoreOutput::BookAssetsZip {
                            zip_bytes,
                            asset_count,
                        } => (zip_bytes, asset_count),
                        _ => unreachable!(),
                    };
                if let Some(path) = write_path {
                    ensure_parent_dir(path)?;
                    fs::write(path, &zip_bytes).map_err(|e| format!("write '{path}': {e}"))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let fname = self.project_download_slug("illustrations.zip");
                    let (token, _) =
                        ctx.files
                            .put(&ctx.session_id, &fname, "application/zip", &zip_bytes)?;
                    Some(format!("{}/api/files/{token}", ctx.base_url))
                } else {
                    None
                };
                Ok(json!({
                    "write_path": write_path,
                    "download_url": download_url,
                    "bytes": zip_bytes.len(),
                    "asset_count": asset_count
                }))
            }
            "set_typography" => {
                let parsed: SetTypographyMcpArgs = parse_args(args)?;
                let volume_id = parsed.volume_id.unwrap_or_else(default_volume_id);
                let patch = parsed.patch.unwrap_or_default();
                match self.session.execute(CoreCommand::SetTypography(Box::new(
                    SetTypographyArgs { volume_id, patch },
                )))? {
                    CoreOutput::VolumeSettings(updated) => to_json(*updated),
                    _ => unreachable!(),
                }
            }
            "set_imposition" => {
                let parsed: SetImpositionMcpArgs = parse_args(args)?;
                let volume_id = parsed.volume_id.unwrap_or_else(default_volume_id);
                let patch = parsed.patch.unwrap_or_default();
                match self.session.execute(CoreCommand::SetImposition(Box::new(
                    SetImpositionArgs { volume_id, patch },
                )))? {
                    CoreOutput::VolumeSettings(updated) => to_json(*updated),
                    _ => unreachable!(),
                }
            }
            "nudge_trailing_pages" => {
                let parsed: NudgeTrailingPagesArgs = parse_args(args)?;
                match self
                    .session
                    .execute(CoreCommand::NudgeTrailingPages(parsed))?
                {
                    CoreOutput::Nudged(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "preview_chapter" => {
                let parsed: PreviewChapterMcpArgs = parse_args(args)?;
                if parsed.output_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url / page_download_urls",
                    ));
                }
                let inline_svg = parsed
                    .inline_svg
                    .unwrap_or(http_ctx.is_none() && parsed.output_path.is_none());
                let format = parsed.format;
                let volume_id = parsed.volume_id;
                let output_path = parsed.output_path.as_deref();

                let preview =
                    match self
                        .session
                        .execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
                            volume_id,
                            node_id: parsed.node_id,
                            max_pages: parsed.max_pages,
                            page_offset: parsed.page_offset,
                            allow_unassigned: parsed.allow_unassigned,
                            format,
                        }))? {
                        CoreOutput::ChapterPreview(preview) => preview,
                        _ => unreachable!(),
                    };

                match format {
                    PreviewFormat::Pdf => {
                        let bytes = preview
                            .pdf_bytes
                            .as_deref()
                            .ok_or_else(|| "preview did not produce PDF bytes".to_string())?;
                        if let Some(path) = output_path {
                            ensure_parent_dir(path)?;
                            fs::write(path, bytes).map_err(|e| format!("write '{path}': {e}"))?;
                        }
                        let download_url = if let Some(ctx) = http_ctx {
                            let fname = self.volume_download_slug(
                                volume_id,
                                &format!("preview-n{}.pdf", preview.node_id.0),
                            );
                            let (token, _) =
                                ctx.files
                                    .put(&ctx.session_id, &fname, "application/pdf", bytes)?;
                            Some(format!("{}/api/files/{token}", ctx.base_url))
                        } else {
                            None
                        };
                        Ok(json!({
                            "node_id": preview.node_id.0,
                            "title": preview.title,
                            "format": "pdf",
                            "page_offset": preview.page_offset,
                            "total_chapter_pages": preview.total_chapter_pages,
                            "total_pages_estimated": preview.total_pages_estimated,
                            "rendered_pages": preview.rendered_pages,
                            "truncated": preview.truncated,
                            "bytes": bytes.len(),
                            "output_path": output_path,
                            "download_url": download_url,
                            "warnings": preview.warnings
                        }))
                    }
                    PreviewFormat::Svg => {
                        let mut written_paths = Vec::new();
                        if let Some(path) = output_path {
                            let base = Path::new(path);
                            if base.is_dir() || path.ends_with('/') {
                                fs::create_dir_all(base)
                                    .map_err(|e| format!("create dir '{path}': {e}"))?;
                                for (idx, svg) in preview.svgs.iter().enumerate() {
                                    let p = base.join(format!("page-{}.svg", idx + 1));
                                    fs::write(&p, svg)
                                        .map_err(|e| format!("write '{}': {e}", p.display()))?;
                                    written_paths.push(p.display().to_string());
                                }
                            } else {
                                ensure_parent_dir(path)?;
                                let stem = path.strip_suffix(".svg").unwrap_or(path);
                                for (idx, svg) in preview.svgs.iter().enumerate() {
                                    let p = if preview.svgs.len() == 1 {
                                        format!("{stem}.svg")
                                    } else {
                                        format!("{stem}-p{}.svg", idx + 1)
                                    };
                                    fs::write(&p, svg).map_err(|e| format!("write '{p}': {e}"))?;
                                    written_paths.push(p);
                                }
                            }
                        }
                        let page_download_urls = if let Some(ctx) = http_ctx {
                            let mut urls = Vec::with_capacity(preview.svgs.len());
                            for (idx, svg) in preview.svgs.iter().enumerate() {
                                let fname = self.volume_download_slug(
                                    volume_id,
                                    &format!("preview-n{}-p{}.svg", preview.node_id.0, idx + 1),
                                );
                                let (token, _) = ctx.files.put(
                                    &ctx.session_id,
                                    &fname,
                                    "image/svg+xml",
                                    svg.as_bytes(),
                                )?;
                                urls.push(format!("{}/api/files/{token}", ctx.base_url));
                            }
                            Some(urls)
                        } else {
                            None
                        };
                        let svg_byte_lengths: Vec<usize> =
                            preview.svgs.iter().map(String::len).collect();
                        let mut out = json!({
                            "node_id": preview.node_id.0,
                            "title": preview.title,
                            "format": "svg",
                            "page_offset": preview.page_offset,
                            "total_chapter_pages": preview.total_chapter_pages,
                            "total_pages_estimated": preview.total_pages_estimated,
                            "rendered_pages": preview.rendered_pages,
                            "truncated": preview.truncated,
                            "svg_byte_lengths": svg_byte_lengths,
                            "written_paths": written_paths,
                            "page_download_urls": page_download_urls,
                            "warnings": preview.warnings
                        });
                        if inline_svg && let Some(obj) = out.as_object_mut() {
                            obj.insert("svgs".into(), json!(preview.svgs));
                        }
                        Ok(out)
                    }
                }
            }
            "compile_book" => {
                let parsed: CompileBookMcpArgs = parse_args(args)?;
                let volume_id = parsed.volume_id;
                let write_raw_pdf_path = parsed.write_raw_pdf_path.as_deref();
                // Fail fast before compiling if HTTP client requests a server filesystem path.
                if write_raw_pdf_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'write_raw_pdf_path' is disabled over HTTP; use the returned reading_pdf_download_url",
                    ));
                }
                let diag = match self
                    .session
                    .execute(CoreCommand::CompileBook(CompileBookArgs { volume_id }))?
                {
                    CoreOutput::BookCompiled(diag) => diag,
                    _ => unreachable!(),
                };
                let mut val = to_json(&diag)?;
                if let Some(pdf) = self.session.compiled_pdf(volume_id) {
                    if let Some(out_path) = write_raw_pdf_path {
                        ensure_parent_dir(out_path)?;
                        fs::write(out_path, pdf).map_err(|e| format!("write '{out_path}': {e}"))?;
                    }
                    if let Some(ctx) = http_ctx {
                        let is_pdf = self.session.project().is_ok_and(|p| p.is_pdf());
                        let token = if is_pdf {
                            let hash = fnv1a_64(pdf);
                            let reused = self.cached_source_pdf_token.as_ref().and_then(
                                |(cached_hash, cached_len, tok)| {
                                    (*cached_hash == hash
                                        && *cached_len == pdf.len()
                                        && ctx.files.touch_for_session(tok, &ctx.session_id))
                                    .then(|| tok.clone())
                                },
                            );
                            if let Some(tok) = reused {
                                tok
                            } else {
                                let fname = self.volume_download_slug(volume_id, "source.pdf");
                                let (tok, _) = ctx.files.put(
                                    &ctx.session_id,
                                    &fname,
                                    "application/pdf",
                                    pdf,
                                )?;
                                self.cached_source_pdf_token = Some((hash, pdf.len(), tok.clone()));
                                tok
                            }
                        } else {
                            let fname = self.volume_download_slug(volume_id, "reading-a5.pdf");
                            let (tok, _) =
                                ctx.files
                                    .put(&ctx.session_id, &fname, "application/pdf", pdf)?;
                            tok
                        };
                        if let Some(obj) = val.as_object_mut() {
                            obj.insert(
                                "reading_pdf_download_url".into(),
                                json!(format!("{}/api/files/{token}", ctx.base_url)),
                            );
                        }
                    }
                }
                Ok(val)
            }
            "impose_pdf" => {
                let parsed: ImposePdfMcpArgs = parse_args(args)?;
                let volume_id = parsed.volume_id;
                let output_path = parsed.output_path.as_deref();
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url",
                    ));
                }
                if output_path.is_none() && http_ctx.is_none() {
                    return Err(McpToolError::invalid_input(
                        "output_path is required in stdio mode",
                    ));
                }
                match self.session.execute(CoreCommand::ImposePdf(ImposePdfArgs {
                    volume_id,
                    signature_index: parsed.signature_index,
                    all_signatures_zip: parsed.all_signatures_zip,
                }))? {
                    CoreOutput::ImposedSignaturesZip {
                        zip_bytes,
                        signature_count,
                    } => {
                        if let Some(path) = output_path {
                            ensure_parent_dir(path)?;
                            fs::write(path, &zip_bytes)
                                .map_err(|e| format!("write '{path}': {e}"))?;
                        }
                        let download_url = if let Some(ctx) = http_ctx {
                            let fname = self.volume_download_slug(volume_id, "signatures.zip");
                            let (token, _) = ctx.files.put(
                                &ctx.session_id,
                                &fname,
                                "application/zip",
                                &zip_bytes,
                            )?;
                            Some(format!("{}/api/files/{token}", ctx.base_url))
                        } else {
                            None
                        };
                        Ok(json!({
                            "output_path": output_path,
                            "download_url": download_url,
                            "bytes": zip_bytes.len(),
                            "signature_count": signature_count
                        }))
                    }
                    CoreOutput::ImposedPdf {
                        imposed,
                        structured_warnings,
                    } => {
                        if let Some(path) = output_path {
                            ensure_parent_dir(path)?;
                            fs::write(path, &imposed.pdf_bytes)
                                .map_err(|e| format!("write '{path}': {e}"))?;
                        }
                        let download_url = if let Some(ctx) = http_ctx {
                            let sheet_tag = self
                                .session
                                .get_volume_settings(volume_id)
                                .map(|v| quire_core::impose::sheet_size_slug(&v.imposition))
                                .unwrap_or_else(|_| "a4".into());
                            let suffix = match parsed.signature_index {
                                Some(sig) => format!("imposed-sig-{sig}-{sheet_tag}.pdf"),
                                None => format!("imposed-{sheet_tag}.pdf"),
                            };
                            let fname = self.volume_download_slug(volume_id, &suffix);
                            let (token, _) = ctx.files.put(
                                &ctx.session_id,
                                &fname,
                                "application/pdf",
                                &imposed.pdf_bytes,
                            )?;
                            Some(format!("{}/api/files/{token}", ctx.base_url))
                        } else {
                            None
                        };
                        Ok(json!({
                            "output_path": output_path,
                            "download_url": download_url,
                            "bytes": imposed.pdf_bytes.len(),
                            "output_pdf_pages": imposed.output_pdf_pages,
                            "scale_factor": imposed.scale_factor,
                            "warnings": imposed.warnings,
                            "structured_warnings": structured_warnings,
                            "plan": imposed.plan
                        }))
                    }
                    _ => unreachable!(),
                }
            }
            "export_test_print" => {
                let parsed: ExportTestPrintMcpArgs = parse_args(args)?;
                let output_path = parsed.output_path.as_deref();
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url",
                    ));
                }
                if output_path.is_none() && http_ctx.is_none() {
                    return Err(McpToolError::invalid_input(
                        "output_path is required in stdio mode",
                    ));
                }
                let volume_id = parsed.volume_id;
                let imposed_sheet = parsed.imposed_sheet;
                let pdf_bytes = match self.session.execute(CoreCommand::ExportTestPrint(
                    ExportTestPrintArgs {
                        volume_id,
                        node_id: parsed.node_id,
                        page: parsed.page,
                        imposed_sheet,
                    },
                ))? {
                    CoreOutput::TestPrintPdf { pdf_bytes } => pdf_bytes,
                    _ => unreachable!(),
                };
                if let Some(path) = output_path {
                    ensure_parent_dir(path)?;
                    fs::write(path, &pdf_bytes).map_err(|e| format!("write '{path}': {e}"))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let suffix = if imposed_sheet {
                        "test-sheet.pdf"
                    } else {
                        "test-page.pdf"
                    };
                    let fname = self.volume_download_slug(volume_id, suffix);
                    let (token, _) =
                        ctx.files
                            .put(&ctx.session_id, &fname, "application/pdf", &pdf_bytes)?;
                    Some(format!("{}/api/files/{token}", ctx.base_url))
                } else {
                    None
                };
                Ok(json!({
                    "output_path": output_path,
                    "download_url": download_url,
                    "bytes": pdf_bytes.len(),
                    "imposed_sheet": imposed_sheet
                }))
            }
            "generate_calibration_sheet" => {
                let parsed: GenerateCalibrationSheetMcpArgs = parse_args(args)?;
                let volume_id = parsed.volume_id;
                let output_path = parsed.output_path.as_deref();
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url",
                    ));
                }
                if output_path.is_none() && http_ctx.is_none() {
                    return Err(McpToolError::invalid_input(
                        "output_path is required in stdio mode",
                    ));
                }
                let pdf = match self.session.execute(CoreCommand::GenerateCalibrationSheet(
                    GenerateCalibrationSheetArgs { volume_id },
                ))? {
                    CoreOutput::CalibrationSheetPdf { pdf_bytes } => pdf_bytes,
                    _ => unreachable!(),
                };
                if let Some(path) = output_path {
                    ensure_parent_dir(path)?;
                    fs::write(path, &pdf).map_err(|e| format!("write '{path}': {e}"))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let sheet_tag = volume_id
                        .and_then(|vid| self.session.get_volume_settings(vid).ok())
                        .or_else(|| self.session.get_volume_settings(1).ok())
                        .map(|v| quire_core::impose::sheet_size_slug(&v.imposition))
                        .unwrap_or_else(|| "a4".into());
                    let cal_name = format!("quire-calibration-{sheet_tag}.pdf");
                    let (token, _) =
                        ctx.files
                            .put(&ctx.session_id, &cal_name, "application/pdf", &pdf)?;
                    Some(format!("{}/api/files/{token}", ctx.base_url))
                } else {
                    None
                };
                Ok(json!({
                    "output_path": output_path,
                    "download_url": download_url,
                    "bytes": pdf.len(),
                    "pages": 2
                }))
            }
            "set_memory_profile" => {
                let parsed: SetMemoryProfileArgs = parse_args(args)?;
                match self
                    .session
                    .execute(CoreCommand::SetMemoryProfile(parsed))?
                {
                    CoreOutput::MemoryProfileSet(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "set_compile_limit" => {
                if let Some(ctx) = http_ctx
                    && !ctx.can_override_compile_limit
                {
                    return Err(
                        "Compile-limit override is restricted to the host machine in --lan mode."
                            .into(),
                    );
                }
                let parsed: SetCompileLimitArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::SetCompileLimit(parsed))? {
                    CoreOutput::CompileLimitSet(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            "project_archive" => {
                let parsed: ProjectArchiveMcpArgs = parse_args(args)?;
                match parsed.action {
                    ProjectArchiveAction::Save => {
                        reject_some_mcp(
                            "action 'save'",
                            &[
                                ("upload_id", parsed.upload_id.is_some()),
                                ("base64_data", parsed.base64_data.is_some()),
                                ("filename", parsed.filename.is_some()),
                            ],
                        )?;
                        let path = parsed.path.as_deref();
                        if path.is_some() && http_ctx.is_some() {
                            return Err(McpToolError::invalid_input(
                                "server filesystem 'path' is disabled over HTTP; use the returned download_url",
                            ));
                        }
                        if path.is_none() && http_ctx.is_none() {
                            return Err(McpToolError::invalid_input(
                                "path is required in stdio mode",
                            ));
                        }
                        let bytes = self.session.export_project_archive()?;
                        if let Some(p) = path {
                            ensure_parent_dir(p)?;
                            fs::write(p, &bytes).map_err(|e| format!("write '{p}': {e}"))?;
                        }
                        let download_url = if let Some(ctx) = http_ctx {
                            let fname = self.project_download_slug("project.quire");
                            let (token, _) = ctx.files.put(
                                &ctx.session_id,
                                &fname,
                                "application/octet-stream",
                                &bytes,
                            )?;
                            Some(format!("{}/api/files/{token}", ctx.base_url))
                        } else {
                            None
                        };
                        Ok(json!({
                            "saved_path": path,
                            "download_url": download_url,
                            "bytes": bytes.len()
                        }))
                    }
                    ProjectArchiveAction::Load => {
                        let (_, bytes) = resolve_input_bytes(
                            parsed.path.as_deref(),
                            parsed.upload_id.as_deref(),
                            parsed.base64_data.as_deref(),
                            parsed.filename.as_deref(),
                            http_ctx,
                            "project.quire",
                        )?;
                        let report = self.session.load_project_archive(&bytes)?;
                        self.active_bookshelf_id = None;
                        self.cached_source_pdf_token = None;
                        let (_, craft_rev) = self
                            .host
                            .assets()
                            .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
                        self.synced_craft_rev = craft_rev;
                        to_json(report)
                    }
                }
            }
            "bookshelf" => {
                let parsed: BookshelfMcpArgs = parse_args(args)?;
                let shelf = self.host.bookshelf();
                match parsed.action {
                    BookshelfAction::List => {
                        reject_some_mcp(
                            "action 'list'",
                            &[
                                ("project_id", parsed.project_id.is_some()),
                                ("label", parsed.label.is_some()),
                                ("checkpoint", parsed.checkpoint.is_some()),
                            ],
                        )?;
                        let entries = shelf.list();
                        Ok(json!({ "projects": entries }))
                    }
                    BookshelfAction::Save => {
                        reject_some_mcp(
                            "action 'save'",
                            &[("checkpoint", parsed.checkpoint.is_some())],
                        )?;
                        let effective_id = parsed
                            .project_id
                            .as_deref()
                            .or(self.active_bookshelf_id.as_deref());
                        let entry =
                            shelf.save(&mut self.session, effective_id, parsed.label.as_deref())?;
                        self.active_bookshelf_id = Some(entry.project_id.clone());
                        to_json(entry)
                    }
                    BookshelfAction::Open => {
                        reject_some_mcp("action 'open'", &[("label", parsed.label.is_some())])?;
                        let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                            McpToolError::invalid_input(
                                "missing required string field 'project_id'",
                            )
                        })?;
                        let report = shelf.open(
                            &mut self.session,
                            project_id,
                            parsed.checkpoint.as_deref(),
                        )?;
                        self.active_bookshelf_id = Some(project_id.to_string());
                        self.cached_source_pdf_token = None;
                        let (_, craft_rev) = self
                            .host
                            .assets()
                            .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
                        self.synced_craft_rev = craft_rev;
                        to_json(report)
                    }
                    BookshelfAction::Delete => {
                        reject_some_mcp(
                            "action 'delete'",
                            &[
                                ("label", parsed.label.is_some()),
                                ("checkpoint", parsed.checkpoint.is_some()),
                            ],
                        )?;
                        let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                            McpToolError::invalid_input(
                                "missing required string field 'project_id'",
                            )
                        })?;
                        let deleted = shelf.delete(project_id)?;
                        if deleted && self.active_bookshelf_id.as_deref() == Some(project_id) {
                            self.active_bookshelf_id = None;
                        }
                        Ok(json!({ "project_id": project_id, "deleted": deleted }))
                    }
                }
            }
            "local_assets" => {
                let parsed: LocalAssetsMcpArgs = parse_args(args)?;
                let assets = self.host.assets();
                match parsed.action {
                    LocalAssetsAction::List => {
                        reject_some_mcp(
                            "action 'list'",
                            &[
                                ("category", parsed.category.is_some()),
                                ("asset_id", parsed.asset_id.is_some()),
                                ("overwrite", parsed.overwrite.is_some()),
                                ("path", parsed.path.is_some()),
                                ("upload_id", parsed.upload_id.is_some()),
                                ("base64_data", parsed.base64_data.is_some()),
                                ("filename", parsed.filename.is_some()),
                            ],
                        )?;
                        let listing = assets.list();
                        let library = if http_ctx.is_some() {
                            json!({
                                "fonts": listing.fonts,
                                "initials": listing.initials,
                                "ornaments": listing.ornaments,
                                "pages": listing.pages
                            })
                        } else {
                            to_json(listing)?
                        };
                        Ok(json!({
                            "library": library,
                            "loaded_font_families": self.session.font_families()
                        }))
                    }
                    LocalAssetsAction::RegisterFont => {
                        reject_some_mcp(
                            "action 'register_font'",
                            &[("asset_id", parsed.asset_id.is_some())],
                        )?;
                        if let Some(cat) = parsed.category
                            && cat != LocalAssetsCategory::Fonts
                        {
                            return Err(McpToolError::invalid_input(
                                "category must be 'fonts' for action 'register_font'",
                            ));
                        }
                        let overwrite = parsed.overwrite.unwrap_or(false);
                        let (saved_first, report) = if http_ctx.is_some() {
                            let (filename, bytes) = resolve_input_bytes(
                                parsed.path.as_deref(),
                                parsed.upload_id.as_deref(),
                                parsed.base64_data.as_deref(),
                                parsed.filename.as_deref(),
                                http_ctx,
                                "font.ttf",
                            )?;
                            let report = assets.install_font_upload(
                                &mut self.session,
                                &filename,
                                bytes,
                                overwrite,
                            )?;
                            (None, report)
                        } else {
                            let path_str = parsed.path.as_deref().ok_or_else(|| {
                                McpToolError::invalid_input("missing required string field 'path'")
                            })?;
                            let report = assets.install_font_upload_from_path(
                                &mut self.session,
                                Path::new(path_str),
                                overwrite,
                            )?;
                            let saved_first = report.saved_paths.first().cloned();
                            (saved_first, report)
                        };
                        if report.font_rev == self.synced_font_rev.wrapping_add(1) {
                            self.synced_font_rev = report.font_rev;
                        } else {
                            self.sync_library();
                        }
                        let first_filename = report.filenames.first().cloned();
                        Ok(json!({
                            "saved_path": saved_first,
                            "filename": first_filename,
                            "filenames": report.filenames,
                            "faces_added": report.faces_added,
                            "skipped_variable_count": report.skipped_variable_count,
                            "loaded_font_families": self.session.font_families()
                        }))
                    }
                    LocalAssetsAction::RegisterAsset => {
                        let category = parsed
                            .category
                            .ok_or_else(|| {
                                McpToolError::invalid_input(
                                    "missing required string field 'category'",
                                )
                            })?
                            .as_str();
                        let asset_id = parsed.asset_id.as_deref().ok_or_else(|| {
                            McpToolError::invalid_input("missing required string field 'asset_id'")
                        })?;
                        let overwrite = parsed.overwrite.unwrap_or(false);
                        let (saved, new_rev) = if http_ctx.is_some() {
                            let (filename, bytes) = resolve_input_bytes(
                                parsed.path.as_deref(),
                                parsed.upload_id.as_deref(),
                                parsed.base64_data.as_deref(),
                                parsed.filename.as_deref(),
                                http_ctx,
                                "asset.png",
                            )?;
                            let (_, new_rev) = assets.install_craft_asset_bytes(
                                &mut self.session,
                                &mut self.library_craft_ids,
                                category,
                                asset_id,
                                &filename,
                                bytes,
                                overwrite,
                            )?;
                            (None, new_rev)
                        } else {
                            let path_str = parsed.path.as_deref().ok_or_else(|| {
                                McpToolError::invalid_input("missing required string field 'path'")
                            })?;
                            let (saved, new_rev) = assets.install_craft_asset_from_path(
                                &mut self.session,
                                &mut self.library_craft_ids,
                                category,
                                asset_id,
                                Path::new(path_str),
                                overwrite,
                            )?;
                            (Some(saved), new_rev)
                        };
                        if new_rev == self.synced_craft_rev.wrapping_add(1) {
                            self.synced_craft_rev = new_rev;
                        } else {
                            self.sync_library();
                        }
                        Ok(json!({ "saved_path": saved, "asset_id": asset_id }))
                    }
                    LocalAssetsAction::Remove => {
                        reject_some_mcp(
                            "action 'remove'",
                            &[
                                ("overwrite", parsed.overwrite.is_some()),
                                ("path", parsed.path.is_some()),
                                ("upload_id", parsed.upload_id.is_some()),
                                ("base64_data", parsed.base64_data.is_some()),
                                ("filename", parsed.filename.is_some()),
                            ],
                        )?;
                        let category = parsed
                            .category
                            .ok_or_else(|| {
                                McpToolError::invalid_input(
                                    "missing required string field 'category'",
                                )
                            })?
                            .as_str();
                        let asset_id = parsed.asset_id.as_deref().ok_or_else(|| {
                            McpToolError::invalid_input("missing required string field 'asset_id'")
                        })?;
                        let (removed, rev) = assets.remove_asset(
                            &mut self.session,
                            &mut self.library_craft_ids,
                            category,
                            asset_id,
                        )?;
                        if removed {
                            if category == "fonts" {
                                self.synced_font_rev = rev;
                            } else if rev == self.synced_craft_rev.wrapping_add(1) {
                                self.synced_craft_rev = rev;
                            } else {
                                self.sync_library();
                            }
                        }
                        let mut out = json!({
                            "category": category,
                            "asset_id": asset_id,
                            "removed": removed
                        });
                        if category == "fonts"
                            && let Some(obj) = out.as_object_mut()
                        {
                            obj.insert(
                                "loaded_font_families".into(),
                                json!(self.session.font_families()),
                            );
                        }
                        Ok(out)
                    }
                }
            }
            "get_traces" => {
                let parsed: GetTracesArgs = parse_args(args)?;
                match self.session.execute(CoreCommand::GetTraces(parsed))? {
                    CoreOutput::Traces(bundle) => to_json(bundle),
                    _ => unreachable!(),
                }
            }
            other => Err(McpToolError::invalid_input(format!(
                "unknown tool: {other}"
            ))),
        }
    }
}

impl Default for McpServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Runs the MCP server over newline-delimited JSON-RPC 2.0 on stdin/stdout.
pub fn run_stdio(verbose: bool) -> Result<(), String> {
    let mut server = McpServer::new_with_verbose(verbose);
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut out = stdout.lock();
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("stdin read: {e}"))?;
        if n == 0 {
            break;
        }
        let reply = match std::str::from_utf8(&buf) {
            Ok(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                server.handle_message(trimmed, None)
            }
            Err(_) => Some(json_rpc_error(
                Value::Null,
                -32700,
                "parse error: invalid UTF-8 input",
            )),
        };
        if let Some(reply) = reply {
            let encoded = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
            writeln!(out, "{encoded}").map_err(|e| format!("stdout write: {e}"))?;
            out.flush().map_err(|e| format!("stdout flush: {e}"))?;
        }
    }
    Ok(())
}

fn to_json<T: serde::Serialize>(val: T) -> Result<Value, McpToolError> {
    serde_json::to_value(val).map_err(|e| McpToolError::from(e.to_string()))
}

fn cached_validation_schema<T: JsonSchema + 'static>() -> Arc<Value> {
    use std::any::TypeId;
    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};

    static CACHE: OnceLock<RwLock<HashMap<TypeId, Arc<Value>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let key = TypeId::of::<T>();
    if let Ok(guard) = cache.read()
        && let Some(schema) = guard.get(&key)
    {
        return Arc::clone(schema);
    }
    let built = Arc::new(schema_for_validation::<T>());
    if let Ok(mut guard) = cache.write() {
        guard.insert(key, Arc::clone(&built));
    }
    built
}

fn parse_args<T: serde::de::DeserializeOwned + JsonSchema + 'static>(
    args: &Value,
) -> Result<T, McpToolError> {
    if !args.is_object() {
        return Err(McpToolError::invalid_input(
            "arguments must be a JSON object",
        ));
    }
    let schema = cached_validation_schema::<T>();
    validate_json_against_schema(args, &schema, "").map_err(McpToolError::invalid_input)?;
    serde_json::from_value(args.clone())
        .map_err(|e| McpToolError::invalid_input(sanitize_serde_error(&e.to_string())))
}

fn join_arg_path(base: &str, segment: &str) -> String {
    if base.is_empty() {
        segment.to_string()
    } else {
        format!("{base}.{segment}")
    }
}

fn format_arg_error(path: &str, detail: &str) -> String {
    if path.is_empty() {
        format!("invalid arguments: {detail}")
    } else {
        format!("invalid argument '{path}': {detail}")
    }
}

fn format_json_number_compact(num: &serde_json::Number) -> String {
    if let Some(u) = num.as_u64() {
        u.to_string()
    } else if let Some(i) = num.as_i64() {
        i.to_string()
    } else if let Some(f) = num.as_f64() {
        format_f64_compact(f)
    } else {
        num.to_string()
    }
}

fn format_json_scalar_compact(val: &Value) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => format_json_number_compact(n),
        Value::String(s) => {
            const MAX_LEN: usize = 48;
            if s.chars().count() > MAX_LEN {
                let prefix: String = s.chars().take(MAX_LEN).collect();
                format!("\"{prefix}...\"")
            } else {
                serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
            }
        }
        Value::Array(_) => "array".to_string(),
        Value::Object(_) => "object".to_string(),
    }
}

fn describe_json_value_type(val: &Value, include_number_value: bool) -> String {
    match val {
        Value::Null => "null".to_string(),
        Value::Bool(_) => "boolean".to_string(),
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "integer".to_string()
            } else if include_number_value {
                format!("number ({})", format_json_number_compact(n))
            } else {
                "number".to_string()
            }
        }
        Value::String(_) => "string".to_string(),
        Value::Array(_) => "array".to_string(),
        Value::Object(_) => "object".to_string(),
    }
}

fn format_expected_types(allowed: &[&str]) -> String {
    let non_null: Vec<&str> = allowed.iter().copied().filter(|&t| t != "null").collect();
    if non_null.is_empty() {
        "null".to_string()
    } else {
        non_null.join(" or ")
    }
}

fn json_matches_type(val: &Value, ty: &str) -> bool {
    match ty {
        "null" => val.is_null(),
        "boolean" => val.is_boolean(),
        "integer" => matches!(val, Value::Number(n) if n.is_i64() || n.is_u64()),
        "number" => val.is_number(),
        "string" => val.is_string(),
        "array" => val.is_array(),
        "object" => val.is_object(),
        _ => true,
    }
}

fn compare_json_numbers(
    a: &serde_json::Number,
    b: &serde_json::Number,
) -> Option<std::cmp::Ordering> {
    if let (Some(au), Some(bu)) = (a.as_u64(), b.as_u64()) {
        return Some(au.cmp(&bu));
    }
    if let (Some(ai), Some(bi)) = (a.as_i64(), b.as_i64()) {
        return Some(ai.cmp(&bi));
    }
    if a.is_i64() && !a.is_u64() && b.is_u64() {
        return Some(std::cmp::Ordering::Less);
    }
    if a.is_u64() && b.is_i64() && !b.is_u64() {
        return Some(std::cmp::Ordering::Greater);
    }
    let af = a.as_f64()?;
    let bf = b.as_f64()?;
    af.partial_cmp(&bf)
}

fn validate_number_bounds(
    num: &serde_json::Number,
    schema_obj: &Map<String, Value>,
    path: &str,
) -> Result<(), String> {
    let min_num = schema_obj.get("minimum").and_then(Value::as_number);
    let max_num = schema_obj.get("maximum").and_then(Value::as_number);
    let below_min = min_num.is_some_and(|lo| {
        compare_json_numbers(num, lo).is_none_or(|ord| ord == std::cmp::Ordering::Less)
    });
    let above_max = max_num.is_some_and(|hi| {
        compare_json_numbers(num, hi).is_none_or(|ord| ord == std::cmp::Ordering::Greater)
    });
    if below_min || above_max {
        let got = format_json_number_compact(num);
        let detail = match (min_num, max_num) {
            (Some(lo), Some(hi)) => format!(
                "must be between {} and {} (got {got})",
                format_json_number_compact(lo),
                format_json_number_compact(hi)
            ),
            (Some(lo), None) => format!(
                "must be at least {} (got {got})",
                format_json_number_compact(lo)
            ),
            (None, Some(hi)) => format!(
                "must be at most {} (got {got})",
                format_json_number_compact(hi)
            ),
            (None, None) => format!("out of range (got {got})"),
        };
        return Err(format_arg_error(path, &detail));
    }

    if let Some(ex_lo) = schema_obj
        .get("exclusiveMinimum")
        .and_then(Value::as_number)
        && compare_json_numbers(num, ex_lo).is_none_or(|ord| ord != std::cmp::Ordering::Greater)
    {
        return Err(format_arg_error(
            path,
            &format!(
                "must be greater than {} (got {})",
                format_json_number_compact(ex_lo),
                format_json_number_compact(num)
            ),
        ));
    }
    if let Some(ex_hi) = schema_obj
        .get("exclusiveMaximum")
        .and_then(Value::as_number)
        && compare_json_numbers(num, ex_hi).is_none_or(|ord| ord != std::cmp::Ordering::Less)
    {
        return Err(format_arg_error(
            path,
            &format!(
                "must be less than {} (got {})",
                format_json_number_compact(ex_hi),
                format_json_number_compact(num)
            ),
        ));
    }

    if let Some(fmt) = schema_obj.get("format").and_then(Value::as_str) {
        let fmt_max: Option<u64> = match fmt {
            "uint8" => Some(u64::from(u8::MAX)),
            "uint16" => Some(u64::from(u16::MAX)),
            "uint32" => Some(u64::from(u32::MAX)),
            "uint" => Some(usize::MAX as u64),
            _ => None,
        };
        if let Some(hi) = fmt_max
            && num.as_u64().is_none_or(|v| v > hi)
        {
            let got = format_json_number_compact(num);
            let lo_str = min_num
                .map(format_json_number_compact)
                .unwrap_or_else(|| "0".to_string());
            return Err(format_arg_error(
                path,
                &format!("must be between {lo_str} and {hi} (got {got})"),
            ));
        }
    }
    Ok(())
}

fn match_pattern_property<'a>(
    key: &str,
    pat_props: &'a Map<String, Value>,
    reject_unmatched: bool,
    child_path: &str,
) -> Result<Option<&'a Value>, String> {
    for (pattern, subschema) in pat_props {
        let matched = match pattern.as_str() {
            "^[0-9]+$" | r"^\d+$" => {
                if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) {
                    if key.parse::<u32>().is_err() {
                        return Err(format_arg_error(child_path, "integer key out of range"));
                    }
                    true
                } else {
                    false
                }
            }
            "^-?[0-9]+$" => {
                let digits = key.strip_prefix('-').unwrap_or(key);
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }
            "^.$" => key.chars().count() == 1,
            _ => true,
        };
        if matched {
            return Ok(Some(subschema));
        }
    }
    if reject_unmatched {
        if pat_props.contains_key("^[0-9]+$") || pat_props.contains_key(r"^\d+$") {
            return Err(format_arg_error(
                child_path,
                "key must be a non-negative integer",
            ));
        }
        if pat_props.contains_key("^.$") {
            return Err(format_arg_error(
                child_path,
                "key must be a single character",
            ));
        }
    }
    Ok(None)
}

fn validate_property_name(
    key: &str,
    prop_names: &Map<String, Value>,
    child_path: &str,
) -> Result<(), String> {
    let char_len = key.chars().count() as u64;
    let min_len = prop_names.get("minLength").and_then(Value::as_u64);
    let max_len = prop_names.get("maxLength").and_then(Value::as_u64);
    if let (Some(1), Some(1)) = (min_len, max_len)
        && char_len != 1
    {
        return Err(format_arg_error(
            child_path,
            "key must be a single character",
        ));
    }
    if let Some(lo) = min_len
        && char_len < lo
    {
        return Err(format_arg_error(
            child_path,
            &format!("key must be at least {lo} character(s)"),
        ));
    }
    if let Some(hi) = max_len
        && char_len > hi
    {
        return Err(format_arg_error(
            child_path,
            &format!("key must be at most {hi} character(s)"),
        ));
    }
    Ok(())
}

fn extract_tagged_object_variants(variants: &[Value]) -> Option<(&str, Vec<(&str, &Value)>)> {
    let objects: Vec<&Map<String, Value>> = variants
        .iter()
        .map(Value::as_object)
        .collect::<Option<Vec<_>>>()?;
    if objects.is_empty()
        || objects.iter().any(|o| {
            o.get("type").and_then(Value::as_str) != Some("object")
                || !o.get("properties").is_some_and(Value::is_object)
        })
    {
        return None;
    }

    let first_props = objects[0].get("properties")?.as_object()?;
    let tag_key = first_props.keys().find(|k| {
        objects.iter().all(|o| {
            o.get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get(*k))
                .and_then(Value::as_object)
                .is_some_and(|prop| {
                    prop.get("type").and_then(Value::as_str) == Some("string")
                        && prop
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.len() == 1 && a[0].is_string())
                })
        })
    })?;

    let mut out = Vec::with_capacity(variants.len());
    for (variant, obj) in variants.iter().zip(objects.iter()) {
        let tag_val = obj
            .get("properties")?
            .as_object()?
            .get(tag_key)?
            .get("enum")?
            .as_array()?
            .first()?
            .as_str()?;
        out.push((tag_val, variant));
    }
    Some((tag_key.as_str(), out))
}

fn validate_json_against_schema(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let Some(schema_obj) = schema.as_object() else {
        return Ok(());
    };

    // Unwrap nullable 2-branch `anyOf` (retained in validation mode for `Option<tagged oneOf>`).
    if let Some(Value::Array(branches)) = schema_obj.get("anyOf")
        && branches.len() == 2
    {
        let is_null_branch = |v: &Value| {
            v.as_object().is_some_and(|o| {
                o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("null")
            })
        };
        let inner = if is_null_branch(&branches[0]) {
            Some(&branches[1])
        } else if is_null_branch(&branches[1]) {
            Some(&branches[0])
        } else {
            None
        };
        if let Some(inner_schema) = inner {
            if value.is_null() {
                return Ok(());
            }
            return validate_json_against_schema(value, inner_schema, path);
        }
    }

    // Validate tagged-object `oneOf` unions (e.g. `DropCapStyle`) against the selected variant.
    if let Some(Value::Array(variants)) = schema_obj.get("oneOf")
        && let Some((tag_key, variant_entries)) = extract_tagged_object_variants(variants)
    {
        let Some(obj) = value.as_object() else {
            return Err(format_arg_error(
                path,
                &format!(
                    "expected object, got {}",
                    describe_json_value_type(value, false)
                ),
            ));
        };
        let tag_path = join_arg_path(path, tag_key);
        let Some(tag_val) = obj.get(tag_key) else {
            return Err(format!("missing required argument '{tag_path}'"));
        };
        let Some(tag_str) = tag_val.as_str() else {
            return Err(format_arg_error(
                &tag_path,
                &format!(
                    "expected string, got {}",
                    describe_json_value_type(tag_val, false)
                ),
            ));
        };
        if let Some((_, matched_variant)) = variant_entries.iter().find(|(tag, _)| *tag == tag_str)
        {
            return validate_json_against_schema(value, matched_variant, path);
        }
        let allowed: Vec<String> = variant_entries
            .iter()
            .map(|(tag, _)| format_json_scalar_compact(&Value::String((*tag).to_string())))
            .collect();
        return Err(format_arg_error(
            &tag_path,
            &format!(
                "expected one of {}, got {}",
                allowed.join(", "),
                format_json_scalar_compact(tag_val)
            ),
        ));
    }

    if let Some(type_val) = schema_obj.get("type") {
        let allowed_types: Vec<&str> = match type_val {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !allowed_types.is_empty() {
            if value.is_null() {
                if allowed_types.contains(&"null") {
                    return Ok(());
                }
                return Err(format_arg_error(
                    path,
                    &format!(
                        "expected {}, got null",
                        format_expected_types(&allowed_types)
                    ),
                ));
            }
            if !allowed_types.iter().any(|&ty| json_matches_type(value, ty)) {
                let expects_integer =
                    allowed_types.contains(&"integer") && !allowed_types.contains(&"number");
                return Err(format_arg_error(
                    path,
                    &format!(
                        "expected {}, got {}",
                        format_expected_types(&allowed_types),
                        describe_json_value_type(value, expects_integer)
                    ),
                ));
            }
        }
    }

    if let Some(Value::Array(enum_vals)) = schema_obj.get("enum")
        && !enum_vals.iter().any(|allowed| allowed == value)
    {
        let allowed: Vec<String> = enum_vals
            .iter()
            .filter(|v| !v.is_null())
            .map(format_json_scalar_compact)
            .collect();
        return Err(format_arg_error(
            path,
            &format!(
                "expected one of {}, got {}",
                allowed.join(", "),
                format_json_scalar_compact(value)
            ),
        ));
    }

    if let Value::Number(num) = value {
        validate_number_bounds(num, schema_obj, path)?;
    }

    if let Value::String(s) = value {
        let char_len = s.chars().count() as u64;
        let min_len = schema_obj.get("minLength").and_then(Value::as_u64);
        let max_len = schema_obj.get("maxLength").and_then(Value::as_u64);
        if let (Some(1), Some(1)) = (min_len, max_len)
            && char_len != 1
        {
            return Err(format_arg_error(
                path,
                &format!("expected a single character, got string of length {char_len}"),
            ));
        }
    }

    if let Value::Array(arr) = value {
        let min_items = schema_obj.get("minItems").and_then(Value::as_u64);
        let max_items = schema_obj.get("maxItems").and_then(Value::as_u64);
        let len = arr.len() as u64;
        if let (Some(lo), Some(hi)) = (min_items, max_items)
            && (len < lo || len > hi)
        {
            return Err(format_arg_error(
                path,
                &format!("must contain between {lo} and {hi} items (got {len})"),
            ));
        } else if let Some(lo) = min_items
            && len < lo
        {
            return Err(format_arg_error(
                path,
                &format!("must contain at least {lo} item(s) (got {len})"),
            ));
        } else if let Some(hi) = max_items
            && len > hi
        {
            return Err(format_arg_error(
                path,
                &format!("must contain at most {hi} item(s) (got {len})"),
            ));
        }
        if let Some(items_schema) = schema_obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                let item_path = if path.is_empty() {
                    format!("[{idx}]")
                } else {
                    format!("{path}[{idx}]")
                };
                validate_json_against_schema(item, items_schema, &item_path)?;
            }
        }
    }

    if let Value::Object(obj) = value {
        if let Some(Value::Array(required)) = schema_obj.get("required") {
            for req in required {
                if let Some(req_key) = req.as_str()
                    && !obj.contains_key(req_key)
                {
                    return Err(format!(
                        "missing required argument '{}'",
                        join_arg_path(path, req_key)
                    ));
                }
            }
        }

        let props = schema_obj.get("properties").and_then(Value::as_object);
        let pat_props = schema_obj
            .get("patternProperties")
            .and_then(Value::as_object);
        let add_props = schema_obj.get("additionalProperties");
        let prop_names = schema_obj.get("propertyNames").and_then(Value::as_object);
        let reject_additional = add_props == Some(&Value::Bool(false));

        for (k, v) in obj {
            let child_path = join_arg_path(path, k);
            if let Some(prop_schema) = props.and_then(|p| p.get(k)) {
                validate_json_against_schema(v, prop_schema, &child_path)?;
                continue;
            }
            if let Some(pp) = pat_props
                && let Some(val_schema) =
                    match_pattern_property(k, pp, reject_additional, &child_path)?
            {
                validate_json_against_schema(v, val_schema, &child_path)?;
                continue;
            }
            if let Some(pn) = prop_names {
                validate_property_name(k, pn, &child_path)?;
            }
            match add_props {
                Some(Value::Bool(false)) => {
                    return Err(format!("unknown argument '{child_path}'"));
                }
                Some(add_schema @ Value::Object(_)) => {
                    validate_json_against_schema(v, add_schema, &child_path)?;
                }
                _ => {}
            }
        }
    }

    Ok(())
}

/// Defense-in-depth fallback sanitizer so raw serde errors never expose Rust type/struct names
/// or 300-digit float expansions if a payload slips past schema validation.
fn sanitize_serde_error(raw: &str) -> String {
    let mut out = compact_long_numeric_tokens(raw);

    // Strip Rust nominal type phrases (`expected struct Foo with N elements`, `tuple struct Foo`,
    // `newtype struct Foo`, `internally tagged enum Foo`).
    for (prefix, replacement) in [
        ("expected struct ", "expected object"),
        ("expected tuple struct ", "expected value"),
        ("expected newtype struct ", "expected value"),
        ("tuple struct ", "value"),
        ("newtype struct ", "value"),
        ("internally tagged enum ", "tagged object"),
    ] {
        while let Some(idx) = out.find(prefix) {
            let rest = &out[idx + prefix.len()..];
            let name_end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            let after_name = &rest[name_end..];
            let mut total_consumed = prefix.len() + name_end;
            if let Some(after_with) = after_name.strip_prefix(" with ") {
                let digits_len = after_with
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let after_digits = &after_with[digits_len..];
                if digits_len > 0 {
                    if after_digits.starts_with(" elements") {
                        total_consumed += " with ".len() + digits_len + " elements".len();
                    } else if after_digits.starts_with(" element") {
                        total_consumed += " with ".len() + digits_len + " element".len();
                    }
                }
            }
            out.replace_range(idx..idx + total_consumed, replacement);
        }
    }

    for (rust_ty, json_ty) in [
        ("usize", "integer"),
        ("isize", "integer"),
        ("u128", "integer"),
        ("i128", "integer"),
        ("u64", "integer"),
        ("i64", "integer"),
        ("u32", "integer"),
        ("i32", "integer"),
        ("u16", "integer"),
        ("i16", "integer"),
        ("u8", "integer"),
        ("i8", "integer"),
        ("f64", "number"),
        ("f32", "number"),
    ] {
        out = replace_whole_word(&out, rust_ty, json_ty);
    }

    out = out.replace("expected a character", "expected a single character");
    if let Some(pos) = out.rfind(" at line ") {
        out.truncate(pos);
    }
    const MAX_CHARS: usize = 200;
    if out.chars().count() > MAX_CHARS {
        let prefix: String = out.chars().take(MAX_CHARS - 3).collect();
        format!("{prefix}...")
    } else {
        out
    }
}

fn compact_long_numeric_tokens(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len().min(256));
    let mut i = 0;
    while i < bytes.len() {
        let is_neg = bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit();
        if bytes[i].is_ascii_digit() || is_neg {
            let start = i;
            if is_neg {
                i += 1;
            }
            let int_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let int_digits = i - int_start;
            let mut frac_digits = 0;
            if i < bytes.len()
                && bytes[i] == b'.'
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
            {
                i += 1;
                let frac_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                frac_digits = i - frac_start;
            }
            let tok = &s[start..i];
            if int_digits >= 12 || frac_digits >= 12 {
                if let Ok(v) = tok.parse::<f64>() {
                    out.push_str(&format_f64_compact(v));
                } else {
                    out.push_str("<number>");
                }
            } else {
                out.push_str(tok);
            }
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn replace_whole_word(s: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    let mut prev_is_ident = false;
    while let Some(pos) = rest.find(needle) {
        let before = &rest[..pos];
        let before_ident = before
            .chars()
            .next_back()
            .map(|c| c.is_ascii_alphanumeric() || c == '_')
            .unwrap_or(prev_is_ident);
        let after = &rest[pos + needle.len()..];
        let after_ident = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(before);
        if !before_ident && !after_ident {
            out.push_str(replacement);
            prev_is_ident = replacement
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        } else {
            out.push_str(needle);
            prev_is_ident = needle
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn reject_some_mcp(action: &str, fields: &[(&str, bool)]) -> Result<(), McpToolError> {
    let unexpected: Vec<&str> = fields
        .iter()
        .filter_map(|(name, is_some)| is_some.then_some(*name))
        .collect();
    if !unexpected.is_empty() {
        return Err(McpToolError::invalid_input(format!(
            "unexpected argument(s) for {action}: {}",
            unexpected.join(", ")
        )));
    }
    Ok(())
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Resolves binary input from `upload_id` (HTTP `POST /api/upload`), `base64_data`, or server `path`.
fn resolve_input_bytes(
    path: Option<&str>,
    upload_id: Option<&str>,
    base64_data: Option<&str>,
    filename: Option<&str>,
    http_ctx: Option<&HttpContext>,
    default_filename: &str,
) -> Result<(String, Vec<u8>), McpToolError> {
    let (fname_opt, bytes) = resolve_input_bytes_opt(
        path,
        upload_id,
        base64_data,
        filename,
        http_ctx,
        Some(default_filename),
    )?;
    Ok((
        fname_opt.unwrap_or_else(|| default_filename.to_string()),
        bytes,
    ))
}

fn resolve_input_bytes_opt(
    path: Option<&str>,
    upload_id: Option<&str>,
    base64_data: Option<&str>,
    filename: Option<&str>,
    http_ctx: Option<&HttpContext>,
    default_filename: Option<&str>,
) -> Result<(Option<String>, Vec<u8>), McpToolError> {
    let filename_override = filename.map(str::trim).filter(|s| !s.is_empty());

    if let Some(upload_id) = upload_id {
        let ctx = http_ctx.ok_or_else(|| {
            McpToolError::invalid_input(
                "upload_id is only available when connected via HTTP (`quire serve`)",
            )
        })?;
        let (entry, bytes) = ctx
            .files
            .read_bytes_for_session(upload_id, &ctx.session_id)?;
        let fname = filename_override
            .map(ToString::to_string)
            .unwrap_or(entry.filename);
        return Ok((Some(fname), bytes));
    }

    if let Some(b64) = base64_data {
        let trimmed = b64.trim();
        if trimmed.is_empty() {
            return Err(McpToolError::invalid_input("base64_data must not be empty"));
        }
        if trimmed
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"))
        {
            return Err(McpToolError::invalid_input(
                "base64_data must be raw base64 bytes (strip any 'data:...;base64,' URI prefix)",
            ));
        }
        let bytes = decode_base64(trimmed).map_err(McpToolError::invalid_input)?;
        if bytes.is_empty() {
            return Err(McpToolError::invalid_input(
                "base64_data decoded to 0 bytes",
            ));
        }
        let fname = filename_override
            .or(default_filename)
            .map(ToString::to_string);
        return Ok((fname, bytes));
    }

    if let Some(path) = path {
        if let Some(ctx) = http_ctx {
            let hint = default_filename.unwrap_or("book.epub");
            return Err(McpToolError::invalid_input(format!(
                "server filesystem 'path' is disabled over HTTP for security. Upload your file via `POST {}/api/upload?filename={hint}` and pass the returned `upload_id`, or pass `base64_data`.",
                ctx.base_url
            )));
        }
        let bytes = fs::read(path).map_err(|e| format!("read '{path}': {e}"))?;
        let fname = filename_override.unwrap_or(path).to_string();
        return Ok((Some(fname), bytes));
    }

    if http_ctx.is_some() {
        Err(McpToolError::invalid_input(
            "provide 'upload_id' (from POST /api/upload) or 'base64_data' (+ optional 'filename')",
        ))
    } else {
        Err(McpToolError::invalid_input(
            "provide one of: 'path' (local file path) or 'base64_data' (+ optional 'filename')",
        ))
    }
}

fn guess_image_mime_from_filename(filename: &str) -> Option<&'static str> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

fn slug_download_name(title: &str, suffix: &str) -> String {
    let mut stem = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            stem.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !stem.is_empty() {
            stem.push('-');
            prev_dash = true;
        }
        if stem.len() >= 48 {
            break;
        }
    }
    let clean = stem.trim_matches('-');
    if clean.is_empty() {
        format!("quire-{suffix}")
    } else {
        format!("{clean}-{suffix}")
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err(format!("invalid base64 byte: 0x{b:02x}")),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn ensure_parent_dir(path: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir '{}': {e}", parent.display()))?;
    }
    Ok(())
}

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn json_rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

/// Normalizes schemars Draft-07 output into the universal subset supported by every MCP client:
/// - Converts single-string `const` into `{ type: "string", enum: [...] }`.
/// - Collapses `oneOf` of string constants into a plain `{ type: "string", enum: [...] }`.
/// - When `flatten_for_wire` is true, collapses tagged-object `oneOf` unions (e.g. `DropCapStyle`)
///   into one flat object schema with discriminator `enum`, and rewrites `patternProperties` +
///   `additionalProperties: false` (from `BTreeMap<NodeId, V>`) into plain `additionalProperties: V`.
/// - Unwraps 2-branch nullable `anyOf: [T, { type: "null" }]` into `type: [t, "null"]`.
/// - Ensures every nullable `enum` schema includes `null` in its `enum` array.
fn normalize_mcp_schema_with_mode(val: &mut Value, flatten_for_wire: bool) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                normalize_mcp_schema_with_mode(item, flatten_for_wire);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                normalize_mcp_schema_with_mode(v, flatten_for_wire);
            }

            // 1. Convert single-string `const` -> `{ type: "string", enum: [s] }`.
            if let Some(Value::String(s)) = map.get("const").cloned() {
                map.remove("const");
                map.entry("type".to_string())
                    .or_insert_with(|| Value::String("string".into()));
                map.insert("enum".to_string(), Value::Array(vec![Value::String(s)]));
            }

            // 2. Collapse `oneOf`: either string-const enum or tagged-object union (shared discriminator).
            if let Some(Value::Array(variants)) = map.get("oneOf").cloned()
                && !variants.is_empty()
            {
                let mut enum_vals = Vec::with_capacity(variants.len());
                let mut all_string_consts = true;
                for item in &variants {
                    let Some(obj) = item.as_object() else {
                        all_string_consts = false;
                        break;
                    };
                    let is_str_enum = obj.get("type").and_then(Value::as_str) == Some("string")
                        && obj
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
                        && obj.keys().all(|k| {
                            matches!(k.as_str(), "type" | "enum" | "description" | "title")
                        });
                    if is_str_enum {
                        if let Some(arr) = obj.get("enum").and_then(Value::as_array) {
                            enum_vals.extend(arr.iter().cloned());
                        }
                    } else {
                        all_string_consts = false;
                        break;
                    }
                }
                if all_string_consts {
                    map.remove("oneOf");
                    map.insert("type".to_string(), Value::String("string".into()));
                    map.insert("enum".to_string(), Value::Array(enum_vals));
                } else if flatten_for_wire
                    && let Some(merged) = try_flatten_tagged_object_one_of(&variants)
                {
                    map.remove("oneOf");
                    for (k, v) in merged {
                        if matches!(k.as_str(), "description" | "default") && map.contains_key(&k) {
                            continue;
                        }
                        map.insert(k, v);
                    }
                }
            }

            // 3. Unwrap 2-branch `anyOf: [inner, { type: "null" }]` into nullable `type: [t, "null"]`.
            if let Some(Value::Array(branches)) = map.get("anyOf")
                && branches.len() == 2
            {
                let is_null_branch = |v: &Value| {
                    v.as_object().is_some_and(|o| {
                        o.len() == 1 && o.get("type").and_then(Value::as_str) == Some("null")
                    })
                };
                let inner_opt = if is_null_branch(&branches[0]) {
                    Some(branches[1].clone())
                } else if is_null_branch(&branches[1]) {
                    Some(branches[0].clone())
                } else {
                    None
                };
                if let Some(Value::Object(mut inner)) = inner_opt {
                    let nullable_type = match inner.get("type").cloned() {
                        Some(Value::String(ty)) => Some(Value::Array(vec![
                            Value::String(ty),
                            Value::String("null".into()),
                        ])),
                        Some(Value::Array(mut arr)) => {
                            if !arr.iter().any(|t| t == "null") {
                                arr.push(Value::String("null".into()));
                            }
                            Some(Value::Array(arr))
                        }
                        _ => None,
                    };
                    if let Some(new_type) = nullable_type {
                        map.remove("anyOf");
                        inner.insert("type".to_string(), new_type);
                        if let Some(Value::Array(enum_vals)) = inner.get_mut("enum")
                            && !enum_vals.iter().any(Value::is_null)
                        {
                            enum_vals.push(Value::Null);
                        }
                        for (k, v) in inner {
                            if matches!(k.as_str(), "description" | "default")
                                && map.contains_key(&k)
                            {
                                continue;
                            }
                            map.insert(k, v);
                        }
                    }
                }
            }

            // 4. Rewrite single-entry `patternProperties` + `additionalProperties: false`
            //    (generated for `BTreeMap<NodeId, V>`) into plain `additionalProperties: V`.
            if flatten_for_wire
                && map.get("additionalProperties") == Some(&Value::Bool(false))
                && let Some(Value::Object(pp)) = map.get("patternProperties")
                && pp.len() == 1
                && let Some(val_schema) = pp.values().next().cloned()
            {
                map.remove("patternProperties");
                map.insert("additionalProperties".to_string(), val_schema);
            }

            // 5. Uniformly guarantee that any nullable enum schema includes `null` in `enum`.
            let allows_null = map
                .get("type")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|t| t == "null"));
            if allows_null
                && let Some(Value::Array(enum_vals)) = map.get_mut("enum")
                && !enum_vals.iter().any(Value::is_null)
            {
                enum_vals.push(Value::Null);
            }
        }
        _ => {}
    }
}

fn try_flatten_tagged_object_one_of(variants: &[Value]) -> Option<Map<String, Value>> {
    let objects: Vec<&Map<String, Value>> = variants
        .iter()
        .map(Value::as_object)
        .collect::<Option<Vec<_>>>()?;
    if objects.iter().any(|o| {
        o.get("type").and_then(Value::as_str) != Some("object")
            || !o.get("properties").is_some_and(Value::is_object)
    }) {
        return None;
    }

    // Find a tag property that every variant defines as a single-element string enum.
    let first_props = objects[0].get("properties")?.as_object()?;
    let tag_key = first_props.keys().find(|k| {
        objects.iter().all(|o| {
            o.get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get(*k))
                .and_then(Value::as_object)
                .is_some_and(|prop| {
                    prop.get("type").and_then(Value::as_str) == Some("string")
                        && prop
                            .get("enum")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.len() == 1 && a[0].is_string())
                })
        })
    })?;

    let mut tag_values = Vec::with_capacity(objects.len());
    let mut merged_props = Map::new();
    for obj in &objects {
        let props = obj.get("properties")?.as_object()?;
        for (k, v) in props {
            if k == tag_key {
                tag_values.push(v["enum"][0].clone());
            } else {
                merged_props.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
    }
    merged_props.insert(
        tag_key.clone(),
        json!({ "type": "string", "enum": tag_values }),
    );

    let mut out = Map::new();
    out.insert("type".into(), Value::String("object".into()));
    out.insert("properties".into(), Value::Object(merged_props));
    out.insert(
        "required".into(),
        Value::Array(vec![Value::String(tag_key.clone())]),
    );
    out.insert("additionalProperties".into(), Value::Bool(false));
    Some(out)
}

fn build_tool_schema<T: JsonSchema>(flatten_for_wire: bool) -> Value {
    let mut settings = schemars::generate::SchemaSettings::draft07();
    settings.inline_subschemas = true;
    settings.meta_schema = None;
    let generator = schemars::SchemaGenerator::new(settings);
    let schema = generator.into_root_schema_for::<T>();
    let mut val = serde_json::to_value(schema).expect("schemars tool schema serialization");
    normalize_mcp_schema_with_mode(&mut val, flatten_for_wire);
    if let Some(obj) = val.as_object_mut() {
        obj.remove("title");
        obj.remove("definitions");
        obj.entry("properties".to_string())
            .or_insert_with(|| json!({}));
    }
    val
}

fn schema_for_tool<T: JsonSchema>() -> Value {
    build_tool_schema::<T>(true)
}

fn schema_for_validation<T: JsonSchema>() -> Value {
    build_tool_schema::<T>(false)
}

fn tool_def<T: JsonSchema>(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema_for_tool::<T>()
    })
}

fn tool_definitions() -> Value {
    Value::Array(vec![
        tool_def::<ImportSourceMcpArgs>(
            "import_source",
            "Import a source book file (.epub for full typesetting, or .pdf for direct signature imposition). Over stdio pass `path` or `base64_data` + `filename`; over HTTP (`quire serve`) pass `upload_id` (from POST /api/upload) or `base64_data` + `filename` (host `path` is disabled over HTTP). Returns literary structure (for EPUB) or PDF page geometry (for PDF).",
        ),
        tool_def::<InspectStructureArgs>(
            "inspect_structure",
            "Inspect the active project's literary tree, capabilities, physical volume splits, layout-aware page & spine estimates, undo depth, loaded fonts, and boilerplate candidates.",
        ),
        tool_def::<GetVolumeSettingsArgs>(
            "get_volume_settings",
            "Read the exact current typography, TOC, imposition, and paper caliper settings for a physical volume.",
        ),
        tool_def::<OrganizeLiteraryMcpArgs>(
            "organize_literary",
            "Group contiguous sibling nodes into literary containers (volume, part, book), dissolve a container (`ungroup`), or rename/reclassify a node without altering physical splits.",
        ),
        tool_def::<SetPhysicalSplitsMcpArgs>(
            "set_physical_splits",
            "Partition literary nodes into physical bindable books (`explicit` splits or `auto` split calibrated against active Typst layout). Container IDs automatically expand to their leaf descendants; per-volume settings are preserved across re-splits.",
        ),
        tool_def::<ToggleNodeExcludedArgs>(
            "toggle_node_excluded",
            "Exclude a leaf literary node (chapter, front matter, or back matter) from physical print volumes, or restore an excluded leaf node back into reading order. Container nodes are rejected.",
        ),
        tool_def::<ReadChapterArgs>(
            "read_chapter",
            "Read numbered blocks (paragraphs, headings, tables, images, scene breaks) of a literary node for inspection and targeted editing. Pass `format: \"markup\"` to include lossless canonical inline markup (`<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`) alongside plain `text`, and `include_inlines: true` for structured inline AST runs.",
        ),
        tool_def::<EditTextMcpArgs>(
            "edit_text",
            "Edit a block (`edit_block`: plain text or lossless canonical `format: \"markup\"` with `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`, plus optional semantic `align`: `inherit`|`left`|`center`|`right`; plain `text` displays footnotes as ` [...]` and edits strictly inside `[...]` preserve `<fn>`, while crossing formatting/ruby/bracket boundaries flattens them with a warning unless `format: \"markup\"` is used), delete one or multiple boilerplate blocks (`delete_block`/`delete_blocks`), run find/replace (`dry_run`, `include_titles`, `whole_word`), or run craft smart-typography cleanup (`dry_run: true` previews; `rules` limits the pass to some rules). Reports carry true totals (`replacements`, or `substitutions` plus `by_rule`), `by_node` counts in reading order, and `samples`: changed blocks with every change in context (`segments`, `count`, `rules`). Page samples per chapter with `samples: { node_id, offset, limit }`; `samples_total` is how many the window selects from.",
        ),
        tool_def::<EmptyArgs>(
            "undo",
            "Revert the most recent mutating text, structure, split, typography, imposition, image, or nudge operation (up to 30 steps).",
        ),
        tool_def::<EmptyArgs>("redo", "Reapply the most recently undone operation."),
        tool_def::<InspectImagesArgs>(
            "inspect_images",
            "List all imported images with pixel dimensions, effective print DPI at current trim/margins, and low-DPI warnings.",
        ),
        tool_def::<ConfigureImageArgs>(
            "configure_image",
            "Partially update an image's print placement, B&W laser grayscale conversion, contrast/brightness levels, width_percent, natural-size DPI cap, or caption. Omitted fields keep their current values; unknown fields are rejected.",
        ),
        tool_def::<ReplaceBookAssetMcpArgs>(
            "replace_book_asset",
            "Replace an existing book illustration asset in the active EPUB project with updated PNG, JPEG, WebP, GIF, or SVG bytes (full Undo/Redo and live DPI recomputation). Over stdio pass `path` or `base64_data`; over HTTP (`quire serve`) pass `upload_id` (from POST /api/upload) or `base64_data` (host `path` is disabled over HTTP).",
        ),
        tool_def::<ExportBookAssetsZipMcpArgs>(
            "export_book_assets_zip",
            "Export all book illustrations in the active EPUB project as a single uncompressed `.zip` archive with clean, collision-free filenames. Over HTTP (`quire serve`), omit `write_path` and use the returned `download_url`.",
        ),
        tool_def::<SetTypographyMcpArgs>(
            "set_typography",
            "Update a physical volume's typography and craft layout settings. Returns the full updated VolumeSettingsView. Unknown fields are strictly rejected.",
        ),
        tool_def::<SetImpositionMcpArgs>(
            "set_imposition",
            "Update physical imposition settings for a volume and return updated VolumeSettingsView. Unknown fields are strictly rejected.",
        ),
        tool_def::<NudgeTrailingPagesArgs>(
            "nudge_trailing_pages",
            "Explicit, reversible helper that computes subtle per-chapter leading/tracking overrides for chapters ending with 1-4 trailing lines, re-compiles to verify exact impact, drops no-op overrides, and supports `dry_run: true`.",
        ),
        tool_def::<PreviewChapterMcpArgs>(
            "preview_chapter",
            "Fast single-chapter preview (default: first chapter of volume, 1..=20 pages) using the volume's exact typography settings. Exports vector SVGs (default, ideal for instant visual checks) or a compact preview PDF without compiling the whole book.",
        ),
        tool_def::<CompileBookMcpArgs>(
            "compile_book",
            "Typeset a physical volume through embedded Rust Typst and return exact pages, blank verso pages, spine thickness, short 1-4 line trailing chapter pages, layout warnings (missing fonts, overfull lines, thick spine), verified widows/orphans, image DPI warnings, signature plan, and HTTP `reading_pdf_download_url`.",
        ),
        tool_def::<ImposePdfMcpArgs>(
            "impose_pdf",
            "Impose a compiled physical volume into a print-ready vector Folio/Quarto/Octavo/Sextodecimo signature PDF (with scale_factor and warnings if trim pages are scaled). Pass optional 1-based `signature_index` to export a single signature. Over HTTP (`quire serve`), omit `output_path` and use the returned `download_url`.",
        ),
        tool_def::<ExportTestPrintMcpArgs>(
            "export_test_print",
            "Generate a fast 1-page trim-size reading PDF or 1-sheet physically imposed test print PDF to check paper grain, font size, margins, and registration before printing a full book.",
        ),
        tool_def::<GenerateCalibrationSheetMcpArgs>(
            "generate_calibration_sheet",
            "Generate a 1-sheet (2-page Front+Back) duplex alignment calibration PDF sized to the volume's configured sheet size (default A4) with graduated 0.5mm BACK crosshairs (±10mm) and asymmetric flip-edge check wedges. Returns `download_url` over HTTP.",
        ),
        tool_def::<SetMemoryProfileArgs>(
            "set_memory_profile",
            "Switch the session's Typst memory/caching profile (`low_memory`, `balanced`, or `fast`).",
        ),
        tool_def::<SetCompileLimitArgs>(
            "set_compile_limit",
            "Override the single-volume estimated page compile ceiling (`null` resets to profile default, `0` disables the ceiling, positive integer raises the cap). Restricted to the host machine in `--lan` mode.",
        ),
        tool_def::<ProjectArchiveMcpArgs>(
            "project_archive",
            "Save or load a portable single-file `.quire` project archive. Over HTTP, `save` returns `download_url` and `load` accepts `upload_id` or `base64_data` (host `path` is stdio-only). Loading an archive replaces the active session project and clears the in-memory undo/redo stack.",
        ),
        tool_def::<BookshelfMcpArgs>(
            "bookshelf",
            "Persist, list, resume, roll back checkpoints, or delete book projects in the local `.quire`-backed Bookshelf so work survives restarts without losing edits. Opening a project or checkpoint replaces the active session project and clears the in-memory undo/redo stack.",
        ),
        tool_def::<LocalAssetsMcpArgs>(
            "local_assets",
            "List, install, or remove persistent local fonts (`register_font` accepts `.ttf`, `.otf`, `.ttc`, or `.zip` font archives), woodcut initials, ornaments, and custom full-page artwork in the local Quire asset library. Saved initials, ornaments, and pages load automatically into new projects by `asset_id`. Over HTTP use `upload_id` or `base64_data` (+ `filename`); host `path` is stdio-only.",
        ),
        tool_def::<GetTracesArgs>(
            "get_traces",
            "Export a privacy-safe diagnostic trace bundle (Quire version, target, loaded fonts, project counts/settings, and recent operation timings & error cause chains, with zero book text or file paths) for debugging and bug reports.",
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_clean_mcp_schema(val: &Value, path: &str) {
        match val {
            Value::Object(map) => {
                for forbidden in [
                    "$ref",
                    "$schema",
                    "definitions",
                    "const",
                    "oneOf",
                    "anyOf",
                    "patternProperties",
                ] {
                    assert!(
                        !map.contains_key(forbidden),
                        "unexpected '{forbidden}' keyword in MCP schema at {path}: {val}"
                    );
                }
                for (k, v) in map {
                    assert_clean_mcp_schema(v, &format!("{path}.{k}"));
                }
            }
            Value::Array(arr) => {
                for (idx, item) in arr.iter().enumerate() {
                    assert_clean_mcp_schema(item, &format!("{path}[{idx}]"));
                }
            }
            _ => {}
        }
    }

    fn prop_allows_null(schema: &Value) -> bool {
        schema
            .get("type")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|t| t == "null"))
    }

    fn temp_mcp_host(tag: &str) -> (std::path::PathBuf, Arc<HostServices>) {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("quire-mcp-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let host = Arc::new(HostServices::with_data_root(root.clone()));
        (root, host)
    }

    #[test]
    fn mcp_live_schemars_tool_definitions_are_flat_wired_and_accept_advertised_nulls() {
        let (tmp, host) = temp_mcp_host("schema");
        let mut srv = McpServer::with_host(host, false);
        let resp = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, None)
            .expect("tools/list response");
        let tools = resp["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 28, "expected 28 unified MCP tools");

        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            session_id: "quire-test".into(),
            files: files.clone(),
            can_override_compile_limit: true,
        };

        for tool in tools {
            let name = tool["name"].as_str().expect("tool name");
            let schema = &tool["inputSchema"];
            assert_eq!(
                schema["type"], "object",
                "tool '{name}' top-level inputSchema must have type=object: {schema}"
            );
            let props = schema["properties"]
                .as_object()
                .expect("tool inputSchema must have properties object");
            assert_clean_mcp_schema(schema, name);

            // Build a schema-valid payload that fills EVERY nullable optional property with `null`
            // (as strict function-calling clients do) alongside minimal valid required fields.
            let mut null_args = Map::new();
            for (k, prop_schema) in props {
                if prop_allows_null(prop_schema) {
                    null_args.insert(k.clone(), Value::Null);
                }
            }
            match name {
                "organize_literary" => {
                    null_args.insert("action".into(), json!("ungroup"));
                    null_args.insert("node_id".into(), json!(1));
                }
                "set_physical_splits" => {
                    null_args.insert("mode".into(), json!("auto"));
                }
                "toggle_node_excluded" | "read_chapter" => {
                    null_args.insert("node_id".into(), json!(1));
                }
                "edit_text" => {
                    null_args.insert("action".into(), json!("smart_typography"));
                }
                "configure_image" => {
                    null_args.insert("asset_id".into(), json!("img-1"));
                    null_args.insert("spec".into(), json!({}));
                }
                "replace_book_asset" => {
                    null_args.insert("asset_id".into(), json!("img-1"));
                    null_args.insert("base64_data".into(), json!("QUFB"));
                }
                "set_memory_profile" => {
                    null_args.insert("profile".into(), json!("balanced"));
                }
                "project_archive" => {
                    null_args.insert("action".into(), json!("save"));
                }
                "bookshelf" | "local_assets" => {
                    null_args.insert("action".into(), json!("list"));
                }
                "import_source" => {
                    null_args.insert("base64_data".into(), json!("QUFB"));
                }
                _ => {}
            }

            if let Err(err) = srv.dispatch_tool(name, &Value::Object(null_args), Some(&http_ctx)) {
                assert!(
                    !err.message.starts_with("unknown tool:"),
                    "tool '{name}' is listed in tools/list but missing from dispatch_tool"
                );
                assert!(
                    !err.message.contains("invalid type: null")
                        && !err.message.contains("invalid argument")
                        && !err.message.contains("missing required argument")
                        && !err.message.contains("unknown argument")
                        && !err.message.contains("unexpected argument")
                        && !err.message.contains("unknown field"),
                    "tool '{name}' rejected schema-advertised null optional property: {}",
                    err.message
                );
            }
        }
        files.cleanup();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_strict_arg_validation_batch_rejection_and_http_path_guards() {
        let (tmp, host) = temp_mcp_host("strict-args");
        let mut srv = McpServer::with_host(host, false);

        // JSON-RPC batch arrays return explicit -32600 error rather than silent None.
        let batch = srv
            .handle_message(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, None)
            .expect("batch must return error response");
        assert_eq!(batch["error"]["code"], -32600);

        // Wrong type on top-level volume_id ("1" or -1) is strictly rejected with invalid_input code.
        let bad_type = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":"1"}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(bad_type["result"]["isError"], true);
        let bad_type_msg = bad_type["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            bad_type_msg.contains("volume_id") && bad_type_msg.contains("expected integer"),
            "expected field-qualified type error, got: {bad_type_msg}"
        );
        assert_eq!(
            bad_type["result"]["_meta"]["quire_error"]["code"],
            "invalid_input"
        );

        let neg_id = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":-1}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(neg_id["result"]["isError"], true);

        // Unknown top-level argument is strictly rejected with invalid_input code.
        let unknown = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"inspect_structure","arguments":{"bogus_flag":true}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        assert!(
            unknown["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("bogus_flag")
        );
        assert_eq!(
            unknown["result"]["_meta"]["quire_error"]["code"],
            "invalid_input"
        );

        // Over HTTP, host filesystem paths are refused BEFORE doing any work.
        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            session_id: "quire-test".into(),
            files,
            can_override_compile_limit: true,
        };
        let import_path = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"import_source","arguments":{"path":"/etc/passwd"}}}"#,
                Some(&http_ctx),
            )
            .unwrap();
        assert_eq!(import_path["result"]["isError"], true);
        assert!(
            import_path["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled over HTTP")
        );

        let compile_path = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"compile_book","arguments":{"write_raw_pdf_path":"/tmp/x.pdf"}}}"#,
                Some(&http_ctx),
            )
            .unwrap();
        assert_eq!(compile_path["result"]["isError"], true);
        assert!(
            compile_path["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled over HTTP")
        );

        let replace_img_path = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":601,"method":"tools/call","params":{"name":"replace_book_asset","arguments":{"asset_id":"OEBPS/fig-1.png","path":"/etc/passwd"}}}"#,
                Some(&http_ctx),
            )
            .unwrap();
        assert_eq!(replace_img_path["result"]["isError"], true);
        assert!(
            replace_img_path["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled over HTTP")
        );

        let export_zip_path = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":602,"method":"tools/call","params":{"name":"export_book_assets_zip","arguments":{"write_path":"/tmp/out.zip"}}}"#,
                Some(&http_ctx),
            )
            .unwrap();
        assert_eq!(export_zip_path["result"]["isError"], true);
        assert!(
            export_zip_path["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled over HTTP")
        );

        // Explicit `null` on non-nullable defaulted args (like `dry_run: null`) is strictly rejected.
        let null_bool = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"nudge_trailing_pages","arguments":{"volume_id":1,"dry_run":null}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(null_bool["result"]["isError"], true);
        assert!(
            null_bool["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("boolean")
        );

        // `redo` returns a clean structured tool error when no project is loaded.
        let empty_redo = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"redo","arguments":{}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(empty_redo["result"]["isError"], true);
        assert_eq!(
            empty_redo["result"]["_meta"]["quire_error"]["code"],
            "no_project"
        );

        // `bookshelf` tool is registered and validates unknown actions cleanly.
        let bad_shelf = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"bookshelf","arguments":{"action":"purge"}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(bad_shelf["result"]["isError"], true);

        // volume_id 0 is rejected as < 1 with structured error code `invalid_input`.
        let vol0 = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":0}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(vol0["result"]["isError"], true);
        let vol0_msg = vol0["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            vol0_msg.contains("volume_id") && vol0_msg.contains("at least 1"),
            "expected field-qualified range error, got: {vol0_msg}"
        );
        assert_eq!(
            vol0["result"]["_meta"]["quire_error"]["code"],
            "invalid_input"
        );

        let empty_b64 = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":""}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(empty_b64["result"]["isError"], true);
        assert!(
            empty_b64["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("base64_data must not be empty")
        );

        let data_uri_b64 = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":"data:application/epub+zip;base64,UEs="}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(data_uri_b64["result"]["isError"], true);
        assert!(
            data_uri_b64["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("URI prefix")
        );

        // Slug helper produces clean lowercase ASCII download filenames.
        assert_eq!(
            slug_download_name("Lord of the Mysteries: Vol. 1!", "imposed-a4.pdf"),
            "lord-of-the-mysteries-vol-1-imposed-a4.pdf"
        );

        // A1c-2-01: Missing or non-object `params` on `tools/call` returns JSON-RPC -32602.
        let bad_params = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":[]}"#,
                None,
            )
            .unwrap();
        assert_eq!(bad_params["error"]["code"], -32602);
        let missing_params = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":14,"method":"tools/call"}"#, None)
            .unwrap();
        assert_eq!(missing_params["error"]["code"], -32602);

        // A1c-1-02: `set_physical_splits` requires explicit `mode`, and `mode: "explicit"` with `node_ids` returns a clear hint.
        let missing_mode = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"set_physical_splits","arguments":{"node_ids":[1,2]}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(missing_mode["result"]["isError"], true);
        let missing_mode_msg = missing_mode["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            missing_mode_msg.contains("missing required argument 'mode'"),
            "expected missing required mode error, got: {missing_mode_msg}"
        );

        let split_hint = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":150,"method":"tools/call","params":{"name":"set_physical_splits","arguments":{"mode":"explicit","node_ids":[1,2]}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(split_hint["result"]["isError"], true);
        assert!(
            split_hint["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("mode: 'auto'")
        );

        // A1c-1-01: `local_assets register_font` accepts optional `category: "fonts"` (and rejects wrong category).
        let bad_cat = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"local_assets","arguments":{"action":"register_font","category":"ornaments","base64_data":"AAAA"}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(bad_cat["result"]["isError"], true);
        assert!(
            bad_cat["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("category must be 'fonts'")
        );

        // Unified `set_memory_profile` and `set_compile_limit` enforce host-only guard in LAN mode.
        let mem = srv
            .dispatch_tool(
                "set_memory_profile",
                &json!({ "profile": "low_memory" }),
                None,
            )
            .expect("set_memory_profile");
        assert_eq!(mem["profile"], "low_memory");

        let lim = srv
            .dispatch_tool(
                "set_compile_limit",
                &json!({ "max_pages": 1200 }),
                Some(&http_ctx),
            )
            .expect("host set_compile_limit");
        assert_eq!(lim["max_pages"], 1200);

        let lan_ctx = HttpContext {
            base_url: "http://192.168.1.10:7420".into(),
            session_id: http_ctx.session_id.clone(),
            files: Arc::clone(&http_ctx.files),
            can_override_compile_limit: false,
        };
        let lan_err = srv
            .dispatch_tool(
                "set_compile_limit",
                &json!({ "max_pages": 0 }),
                Some(&lan_ctx),
            )
            .expect_err("remote LAN set_compile_limit must be refused");
        assert!(lan_err.contains("restricted to the host machine"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_unified_toggle_exclude_and_export_test_print() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
        };

        let work = Work {
            metadata: WorkMetadata {
                title: "Unified Bus Test".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Opening paragraph for test print.".into(),
                    )])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Second chapter body.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();

        let (tmp, host) = temp_mcp_host("unified-bus");
        let mut srv = McpServer::with_host(host, false);
        srv.session.load_project_archive(&archive).unwrap();

        let empty_redo = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":100,"method":"tools/call","params":{"name":"redo","arguments":{}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(empty_redo["result"]["isError"], true);
        assert_eq!(
            empty_redo["result"]["_meta"]["quire_error"]["code"],
            "nothing_to_redo"
        );

        let toggled = srv
            .dispatch_tool("toggle_node_excluded", &json!({ "node_id": 2 }), None)
            .expect("toggle_node_excluded");
        assert_eq!(toggled["node_id"], 2);
        assert_eq!(toggled["excluded"], true);

        let restored = srv
            .dispatch_tool("toggle_node_excluded", &json!({ "node_id": 2 }), None)
            .expect("restore excluded node");
        assert_eq!(restored["excluded"], false);

        // Schema-advertised `null` values on set_typography (volume_id: null, patch: null) work cleanly.
        let noop_typo = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "volume_id": null, "patch": null }),
                None,
            )
            .expect("set_typography with null volume_id and patch");
        assert_eq!(noop_typo["volume_id"], 1);

        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            session_id: "quire-test".into(),
            files: files.clone(),
            can_override_compile_limit: true,
        };
        let tp = srv
            .dispatch_tool(
                "export_test_print",
                &json!({ "volume_id": 1, "page": 1, "imposed_sheet": true }),
                Some(&http_ctx),
            )
            .expect("export_test_print over HTTP");
        assert_eq!(tp["imposed_sheet"], true);
        assert!(tp["bytes"].as_u64().unwrap_or(0) > 100);
        assert!(tp["download_url"].as_str().unwrap().contains("/api/files/"));
        files.cleanup();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_export_test_print_is_identical_before_and_after_compile_book() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
        };

        let chapter = |id: u32, text: &str| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: format!("Chapter {id}"),
            blocks: vec![Block::paragraph(vec![Inline::Text(text.repeat(20))])],
            children: Vec::new(),
        };
        let work = Work {
            metadata: WorkMetadata {
                title: "Cache Parity".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "First chapter text. "),
                chapter(2, "Second chapter text. "),
            ],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();
        let (tmp, host) = temp_mcp_host("test-print-cache");
        let mut srv = McpServer::with_host(host, false);
        srv.session.load_project_archive(&archive).unwrap();

        let export = |srv: &mut McpServer, tag: &str, imposed_sheet: bool| -> Vec<u8> {
            let path = tmp.join(format!("{tag}-{imposed_sheet}.pdf"));
            let path_str = path.to_str().unwrap();
            srv.dispatch_tool(
                "export_test_print",
                &json!({ "volume_id": 1, "page": 1, "imposed_sheet": imposed_sheet, "output_path": path_str }),
                None,
            )
            .expect("export_test_print over stdio");
            fs::read(&path).unwrap()
        };
        let before = [
            export(&mut srv, "before", false),
            export(&mut srv, "before", true),
        ];
        srv.dispatch_tool("compile_book", &json!({ "volume_id": 1 }), None)
            .expect("compile_book");
        let after = [
            export(&mut srv, "after", false),
            export(&mut srv, "after", true),
        ];
        assert!(
            before == after,
            "export_test_print must print volume page 1 before and after compile_book"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_bookshelf_open_remembers_project_id_and_woodcut_keys_normalize() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
        };

        let tmp =
            std::env::temp_dir().join(format!("quire-mcp-bookshelf-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let host = Arc::new(HostServices::with_data_root(tmp.clone()));

        let work = Work {
            metadata: WorkMetadata {
                title: "Different Book Title".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Alpha paragraph text.".into(),
                )])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();

        let mut s1 = McpServer::with_host(Arc::clone(&host), false);
        s1.session.load_project_archive(&archive).unwrap();

        // Save under custom project_id "custom-slug-42".
        let saved = s1
            .dispatch_tool(
                "bookshelf",
                &json!({ "action": "save", "project_id": "custom-slug-42" }),
                None,
            )
            .unwrap();
        assert_eq!(saved["project_id"], "custom-slug-42");

        // Fresh session opens "custom-slug-42", edits a block, and saves WITHOUT project_id
        // -> must update "custom-slug-42" (creating a checkpoint), NOT a new "different-book-title"!
        let mut s2 = McpServer::with_host(Arc::clone(&host), false);
        s2.dispatch_tool(
            "bookshelf",
            &json!({ "action": "open", "project_id": "custom-slug-42" }),
            None,
        )
        .unwrap();
        s2.session
            .edit_block(NodeId(1), 0, "Updated craft text.".into())
            .unwrap();
        let resaved = s2
            .dispatch_tool("bookshelf", &json!({ "action": "save" }), None)
            .unwrap();
        assert_eq!(resaved["project_id"], "custom-slug-42");
        assert_eq!(resaved["checkpoints"].as_array().unwrap().len(), 1);

        let listed = s2
            .dispatch_tool("bookshelf", &json!({ "action": "list" }), None)
            .unwrap();
        assert_eq!(listed["projects"].as_array().unwrap().len(), 1);

        // Lowercase woodcut drop-cap keys ('a') normalize automatically to uppercase ('A').
        let svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>A</text></svg>"#;
        s2.session
            .add_custom_asset("init-a", "image/svg+xml", svg.to_vec())
            .unwrap();
        let typo = s2
            .dispatch_tool(
                "set_typography",
                &json!({
                    "volume_id": 1,
                    "patch": {
                        "drop_cap": {
                            "mode": "woodcut_images",
                            "assets_by_letter": { "a": "init-a" },
                            "lines": 3
                        }
                    }
                }),
                None,
            )
            .unwrap();
        assert_eq!(
            typo["layout"]["drop_cap"]["assets_by_letter"]["A"],
            "init-a"
        );
        assert!(
            typo["layout"]["drop_cap"]["assets_by_letter"]
                .get("a")
                .is_none()
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    fn encode_base64(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = if chunk.len() > 1 {
                u32::from(chunk[1])
            } else {
                0
            };
            let b2 = if chunk.len() > 2 {
                u32::from(chunk[2])
            } else {
                0
            };
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(n & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    #[test]
    fn mcp_import_pdf_guards_epub_tools_imposes_and_persists_to_bookshelf() {
        let tmp = std::env::temp_dir().join(format!("quire-mcp-pdf-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let host = Arc::new(HostServices::with_data_root(tmp.clone()));

        // Reuse the calibration PDF generator as a clean 2-page real PDF input.
        let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
            &quire_core::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let b64 = encode_base64(&pdf_bytes);

        let mut srv = McpServer::with_host(Arc::clone(&host), false);

        // Fake .pdf without %PDF- magic is rejected cleanly.
        let bad = srv.dispatch_tool(
            "import_source",
            &json!({ "base64_data": encode_base64(b"not a pdf"), "filename": "bad.pdf" }),
            None,
        );
        assert!(bad.is_err());

        // Symmetric sniffing: PDF bytes renamed .epub or .quire are rejected cleanly,
        // and ZIP/EPUB bytes renamed .pdf or .quire are rejected cleanly.
        let pdf_as_epub = srv
            .dispatch_tool(
                "import_source",
                &json!({ "base64_data": b64, "filename": "disguised.epub" }),
                None,
            )
            .expect_err("PDF renamed .epub must fail");
        assert!(pdf_as_epub.contains("named .epub"));
        let pdf_as_quire = srv
            .dispatch_tool(
                "import_source",
                &json!({ "base64_data": b64, "filename": "disguised.quire" }),
                None,
            )
            .expect_err("PDF renamed .quire must fail");
        assert!(pdf_as_quire.contains("named .quire"));
        let zip_as_pdf = srv
            .dispatch_tool(
                "import_source",
                &json!({ "base64_data": encode_base64(b"PK\x03\x04\x14\x00\x00\x00"), "filename": "disguised.pdf" }),
                None,
            )
            .expect_err("ZIP/EPUB renamed .pdf must fail");
        assert!(zip_as_pdf.contains("named .pdf"));

        // Real PDF imports with source_kind = "pdf".
        let report = srv
            .dispatch_tool(
                "import_source",
                &json!({ "base64_data": b64, "filename": "pamphlet_draft.pdf" }),
                None,
            )
            .expect("import pdf via mcp");
        assert_eq!(report["source_kind"], "pdf");
        assert_eq!(report["capabilities"]["can_impose"], true);
        assert_eq!(report["capabilities"]["can_typeset"], false);
        assert_eq!(report["title"], "pamphlet draft");
        assert_eq!(report["pdf_source"]["page_count"], 2);

        // EPUB-only tools return an explicit UnsupportedForPdf structured error.
        let typo_err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "volume_id": 1, "patch": { "font_size_pt": 11.0 } }),
                None,
            )
            .expect_err("set_typography must fail on PDF");
        assert!(typo_err.contains("only available for EPUB"));
        assert_eq!(
            typo_err.structured.as_ref().map(|s| s.code),
            Some(quire_core::error::ErrorCode::UnsupportedForPdf)
        );

        // Imposition + compile + bookshelf save/reopen succeed cleanly.
        let imp = srv
            .dispatch_tool(
                "set_imposition",
                &json!({ "volume_id": 1, "patch": { "page_direction": "rtl" } }),
                None,
            )
            .expect("set_imposition rtl on pdf");
        assert_eq!(imp["imposition"]["page_direction"], "rtl");

        let diag = srv
            .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), None)
            .expect("compile_book on pdf");
        assert_eq!(diag["total_pages"], 2);

        let imposed_path = tmp.join("imposed.pdf");
        let imposed = srv
            .dispatch_tool(
                "impose_pdf",
                &json!({ "volume_id": 1, "output_path": imposed_path.to_str().unwrap() }),
                None,
            )
            .expect("impose_pdf on pdf");
        assert_eq!(imposed["output_pdf_pages"], 2);
        assert!(fs::read(&imposed_path).unwrap().starts_with(b"%PDF-"));

        let saved = srv
            .dispatch_tool("bookshelf", &json!({ "action": "save" }), None)
            .expect("save pdf to bookshelf");
        assert_eq!(saved["source_kind"], "pdf");
        assert_eq!(saved["page_count"], 2);

        let mut srv2 = McpServer::with_host(Arc::clone(&host), false);
        let reopened = srv2
            .dispatch_tool(
                "bookshelf",
                &json!({ "action": "open", "project_id": saved["project_id"].as_str().unwrap() }),
                None,
            )
            .expect("reopen pdf from bookshelf");
        assert_eq!(reopened["source_kind"], "pdf");
        assert_eq!(reopened["pdf_source"]["page_count"], 2);

        // P2-8: Importing a second project with the same derived title must NOT overwrite the first.
        let mut srv3 = McpServer::with_host(Arc::clone(&host), false);
        srv3.dispatch_tool(
            "import_source",
            &json!({ "base64_data": b64, "filename": "pamphlet_draft.pdf" }),
            None,
        )
        .unwrap();
        let saved2 = srv3
            .dispatch_tool("bookshelf", &json!({ "action": "save" }), None)
            .expect("second save with colliding title");
        assert_ne!(saved2["project_id"], saved["project_id"]);
        assert_eq!(saved2["project_id"], "pamphlet-draft-2");

        // P2-9: Apostrophe filename rejection must never leak fragments into privacy-safe traces.
        let bad_apostrophe = srv3.dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(b"not a pdf"),
                "filename": "O'Brien's Secret Diary.pdf"
            }),
            None,
        );
        assert!(bad_apostrophe.is_err());
        let traces = srv3
            .dispatch_tool("get_traces", &json!({}), None)
            .expect("get_traces")
            .to_string();
        assert!(
            !traces.contains("Brien") && !traces.contains("Diary"),
            "trace leaked filename fragment: {traces}"
        );

        // P3-9: Unnamed base64 PDF gets "Untitled PDF" instead of "book.epub".
        let unnamed = srv3
            .dispatch_tool("import_source", &json!({ "base64_data": b64 }), None)
            .expect("import unnamed base64 pdf");
        assert_eq!(unnamed["title"], "Untitled PDF");

        // P3-6: Repeated compile_book over HTTP reuses one FileStore token for PDF source bytes.
        let store = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:9999".into(),
            session_id: "quire-test".into(),
            files: store.clone(),
            can_override_compile_limit: true,
        };
        let c1 = srv3
            .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http_ctx))
            .expect("first http compile");
        let c2 = srv3
            .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http_ctx))
            .expect("second http compile");
        assert_eq!(
            c1["reading_pdf_download_url"], c2["reading_pdf_download_url"],
            "PDF compile_book must reuse cached FileStore token"
        );
        store.cleanup();

        // P1-3: Non-ASCII base64_data must return a clean error instead of panicking on UTF-8 slice boundary.
        let non_ascii_b64 = srv3.handle_message(
            r#"{"jsonrpc":"2.0","id":99,"method":"tools/call","params":{"name":"import_source","arguments":{"base64_data":"日本"}}}"#,
            None,
        );
        let resp = non_ascii_b64.expect("json-rpc response");
        assert_eq!(resp["result"]["isError"], true);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_cross_session_asset_and_font_refresh_propagates_add_overwrite_and_remove() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
            WorkMetadata,
        };
        use quire_core::typeset::FontRegistry;

        let tmp = std::env::temp_dir().join(format!(
            "quire-mcp-cross-session-sync-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let host = Arc::new(HostServices::with_data_root_and_fonts(
            tmp.clone(),
            Arc::new(FontRegistry::new()),
        ));

        let mut work = Work {
            metadata: WorkMetadata {
                title: "Sibling Sync Book".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut project = Project::from_work(std::mem::take(&mut work));
        let archive_svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>E</text></svg>"#;
        project
            .custom_assets
            .insert("embedded-dragon", "image/svg+xml", archive_svg.to_vec());
        let archive = export_project_archive(&project).unwrap();

        let mut session_a = McpServer::with_host(Arc::clone(&host), false);
        let mut session_b = McpServer::with_host(Arc::clone(&host), false);
        session_a.session.load_project_archive(&archive).unwrap();
        session_b.session.load_project_archive(&archive).unwrap();

        // 1. Session A registers a font from disk -> Session B immediately sees it on its next call!
        let font_src = tmp.join("test-serif.ttf");
        fs::write(
            &font_src,
            include_bytes!("../../../web/public/fonts/LiberationSerif-Regular.ttf"),
        )
        .unwrap();
        let reg_font = session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "register_font", "path": font_src.to_str().unwrap() }),
                None,
            )
            .expect("session A register_font");
        let font_file = reg_font["filename"].as_str().unwrap().to_string();

        let b_list = session_b
            .dispatch_tool("local_assets", &json!({ "action": "list" }), None)
            .expect("session B local_assets list");
        let b_fams: Vec<&str> = b_list["loaded_font_families"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            b_fams
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "session B should load font installed by session A: {b_fams:?}"
        );

        // 2. Session A registers and then overwrites a craft asset -> Session B sees both versions
        //    WITHOUT touching its archive-embedded `embedded-dragon` asset!
        let svg_v1 =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>1</text></svg>"#;
        let svg_v2 =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>2</text></svg>"#;
        let orn_path = tmp.join("fleuron.svg");
        fs::write(&orn_path, svg_v1).unwrap();
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "fleuron",
                    "path": orn_path.to_str().unwrap()
                }),
                None,
            )
            .expect("session A register_asset v1");

        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(svg_v1.as_slice())
        );
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("embedded-dragon".into()))
                .map(|(_, b)| b),
            Some(archive_svg.as_slice())
        );

        fs::write(&orn_path, svg_v2).unwrap();
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "fleuron",
                    "path": orn_path.to_str().unwrap(),
                    "overwrite": true
                }),
                None,
            )
            .expect("session A overwrite craft asset");

        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(svg_v2.as_slice())
        );

        // 3. Session A removes both the font and craft asset -> Session B drops both while keeping
        //    its archive-embedded custom asset intact.
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "remove", "category": "fonts", "asset_id": font_file }),
                None,
            )
            .expect("session A remove font");
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "remove", "category": "ornaments", "asset_id": "fleuron" }),
                None,
            )
            .expect("session A remove fleuron");

        let b_after = session_b
            .dispatch_tool("local_assets", &json!({ "action": "list" }), None)
            .expect("session B list after removal");
        assert!(
            b_after["loaded_font_families"]
                .as_array()
                .unwrap()
                .is_empty(),
            "session B should drop font removed by session A"
        );
        assert!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .is_none(),
            "session B should drop craft asset removed by session A"
        );
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("embedded-dragon".into()))
                .map(|(_, b)| b),
            Some(archive_svg.as_slice()),
            "archive-embedded custom assets must survive sibling library syncs"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_sibling_sync_preserves_same_id_archive_assets_and_embedded_fonts() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
            WorkMetadata,
        };
        use quire_core::typeset::FontRegistry;

        let tmp = std::env::temp_dir().join(format!(
            "quire-mcp-archive-isolation-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let host = Arc::new(HostServices::with_data_root_and_fonts(
            tmp.clone(),
            Arc::new(FontRegistry::new()),
        ));

        let book_svg =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>BOOK</text></svg>"#;
        let lib_svg_1 =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>LIB1</text></svg>"#;
        let lib_svg_2 =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>LIB2</text></svg>"#;
        let serif_bytes =
            include_bytes!("../../../web/public/fonts/LiberationSerif-Regular.ttf").to_vec();

        // Build a self-contained `.quire` archive embedding BOTH `fleuron` (ornament) and
        // `LiberationSerif-Regular.ttf` (referenced font family).
        let work = Work {
            metadata: WorkMetadata {
                title: "Self Contained Archive".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project.volumes[0].layout.font_family = "Liberation Serif".into();
        project.volumes[0].layout.scene_break_asset = Some(AssetId("fleuron".into()));
        project
            .custom_assets
            .insert("fleuron", "image/svg+xml", book_svg.to_vec());
        project
            .custom_fonts
            .insert("book-serif.ttf", "font/ttf", serif_bytes.clone());
        let archive_path = tmp.join("book.quire");
        fs::write(&archive_path, export_project_archive(&project).unwrap()).unwrap();

        let mut session_a = McpServer::with_host(Arc::clone(&host), false);
        let mut session_b = McpServer::with_host(Arc::clone(&host), false);

        // Pre-install BOTH the same font AND a same-ID `fleuron` into the library BEFORE B opens
        // the archive (tests both pre-existing collision on load and post-load sibling mutations).
        let font_src = tmp.join("lib-serif.ttf");
        fs::write(&font_src, &serif_bytes).unwrap();
        let reg_font = session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "register_font", "path": font_src.to_str().unwrap() }),
                None,
            )
            .expect("register library font");
        let font_file = reg_font["filename"].as_str().unwrap().to_string();

        let orn_path = tmp.join("fleuron.svg");
        fs::write(&orn_path, lib_svg_1).unwrap();
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "fleuron",
                    "path": orn_path.to_str().unwrap()
                }),
                None,
            )
            .unwrap();

        // Session B loads the self-contained archive via `project_archive`.
        session_b
            .dispatch_tool(
                "project_archive",
                &json!({ "action": "load", "path": archive_path.to_str().unwrap() }),
                None,
            )
            .expect("session B load archive");
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "loading archive must keep embedded fleuron over pre-existing library fleuron"
        );

        // B1: Session A overwrites, removes, and re-registers a SAME-ID library asset `fleuron`.
        // Session B's archive-embedded `fleuron` must remain untouched at every step!
        fs::write(&orn_path, lib_svg_2).unwrap();
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "fleuron",
                    "path": orn_path.to_str().unwrap(),
                    "overwrite": true
                }),
                None,
            )
            .unwrap();
        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "sibling overwrite must not clobber same-ID archive asset"
        );

        session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "remove", "category": "ornaments", "asset_id": "fleuron" }),
                None,
            )
            .unwrap();
        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "sibling remove must not delete same-ID archive asset"
        );

        fs::write(&orn_path, lib_svg_1).unwrap();
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "fleuron",
                    "path": orn_path.to_str().unwrap()
                }),
                None,
            )
            .unwrap();
        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "sibling re-register must not clobber same-ID archive asset"
        );
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "remove", "category": "ornaments", "asset_id": "fleuron" }),
                None,
            )
            .unwrap();
        session_b.sync_library();
        assert_eq!(
            session_b
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "second sibling remove must not delete same-ID archive asset"
        );

        // M1: Session A removes the shared font from the library. Session B MUST keep
        // `"Liberation Serif"` from its own archive AND re-export it inside `.quire`!
        session_a
            .dispatch_tool(
                "local_assets",
                &json!({ "action": "remove", "category": "fonts", "asset_id": font_file }),
                None,
            )
            .unwrap();
        let b_list = session_b
            .dispatch_tool("local_assets", &json!({ "action": "list" }), None)
            .unwrap();
        let b_fams: Vec<&str> = b_list["loaded_font_families"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            b_fams
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "archive-embedded font must survive sibling library removal: {b_fams:?}"
        );

        let reexport_path = tmp.join("reexported.quire");
        session_b
            .dispatch_tool(
                "project_archive",
                &json!({ "action": "save", "path": reexport_path.to_str().unwrap() }),
                None,
            )
            .expect("re-export archive from session B");
        let mut session_c = McpServer::with_host(Arc::clone(&host), false);
        session_c
            .dispatch_tool(
                "project_archive",
                &json!({ "action": "load", "path": reexport_path.to_str().unwrap() }),
                None,
            )
            .expect("load re-exported archive in fresh session C");
        assert!(
            session_c
                .session
                .font_families()
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "re-exported archive must still embed its font"
        );
        assert_eq!(
            session_c
                .session
                .get_asset(&AssetId("fleuron".into()))
                .map(|(_, b)| b),
            Some(book_svg.as_slice()),
            "re-exported archive must still embed its ornament"
        );

        // Cross-session font overwrite: replacing a library font file propagates cleanly.
        let mono_bytes = [
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]
        .iter()
        .find_map(|p| fs::read(p).ok());
        if let Some(mono) = mono_bytes {
            let overwrite_src = tmp.join("slot.ttf");
            fs::write(&overwrite_src, &serif_bytes).unwrap();
            let mut session_d = McpServer::with_host(Arc::clone(&host), false);
            session_a
                .dispatch_tool(
                    "local_assets",
                    &json!({ "action": "register_font", "path": overwrite_src.to_str().unwrap() }),
                    None,
                )
                .unwrap();
            session_d.sync_library();
            assert!(
                session_d
                    .session
                    .font_families()
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
            );

            fs::write(&overwrite_src, &mono).unwrap();
            session_a
                .dispatch_tool(
                    "local_assets",
                    &json!({
                        "action": "register_font",
                        "path": overwrite_src.to_str().unwrap(),
                        "overwrite": true
                    }),
                    None,
                )
                .unwrap();
            session_d.sync_library();
            let d_fams = session_d.session.font_families();
            assert!(
                !d_fams
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
                "overwritten library font must drop old family in sibling session: {d_fams:?}"
            );
            assert!(
                !d_fams.is_empty(),
                "overwritten library font must register new family in sibling session"
            );
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_schema_parity_nullable_enums_required_discriminators_and_numeric_bounds() {
        let (tmp, host) = temp_mcp_host("schema-parity");
        let mut srv = McpServer::with_host(host, false);
        let tools_val = tool_definitions();
        let tools = tools_val.as_array().expect("tools array");

        // 1. Every nullable enum field across ALL 26 tools must include `null` in `enum`.
        fn check_nullable_enums(val: &Value, path: &str, count: &mut usize) {
            match val {
                Value::Object(map) => {
                    let allows_null = map
                        .get("type")
                        .and_then(Value::as_array)
                        .is_some_and(|arr| arr.iter().any(|t| t == "null"));
                    if allows_null && let Some(Value::Array(enum_vals)) = map.get("enum") {
                        *count += 1;
                        assert!(
                            enum_vals.iter().any(Value::is_null),
                            "nullable enum at {path} omits null in enum: {val}"
                        );
                    }
                    for (k, v) in map {
                        check_nullable_enums(v, &format!("{path}.{k}"), count);
                    }
                }
                Value::Array(arr) => {
                    for (idx, item) in arr.iter().enumerate() {
                        check_nullable_enums(item, &format!("{path}[{idx}]"), count);
                    }
                }
                _ => {}
            }
        }

        let mut nullable_enum_count = 0;
        let mut by_name = std::collections::HashMap::new();
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let schema = &tool["inputSchema"];
            check_nullable_enums(schema, name, &mut nullable_enum_count);
            by_name.insert(name, schema);
        }
        assert!(
            nullable_enum_count >= 17,
            "expected at least 17 nullable enum fields across MCP tools, found {nullable_enum_count}"
        );

        // 2. Every multi-action tool declares its discriminator in `required` and rejects `{}`.
        for (tool_name, discriminator) in [
            ("project_archive", "action"),
            ("organize_literary", "action"),
            ("set_physical_splits", "mode"),
            ("edit_text", "action"),
            ("bookshelf", "action"),
            ("local_assets", "action"),
        ] {
            let schema = by_name[tool_name];
            let required = schema["required"]
                .as_array()
                .unwrap_or_else(|| panic!("tool '{tool_name}' missing 'required' array"));
            assert!(
                required.iter().any(|v| v == discriminator),
                "tool '{tool_name}' must declare '{discriminator}' in required: {required:?}"
            );

            let err = srv
                .dispatch_tool(tool_name, &json!({}), None)
                .expect_err(&format!("tool '{tool_name}' with {{}} must fail"));
            assert_eq!(
                err.structured.as_ref().map(|s| s.code),
                Some(quire_core::error::ErrorCode::InvalidInput)
            );
            assert!(
                err.message
                    .contains(&format!("missing required argument '{discriminator}'")),
                "tool '{tool_name}' expected missing '{discriminator}', got: {}",
                err.message
            );
        }

        // 3. Exact `minimum` and `maximum` bounds matching `quire-core` runtime validation.
        let assert_bounds = |schema: &Value, label: &str, expected_min: f64, expected_max: f64| {
            let lo = schema
                .get("minimum")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| panic!("{label} missing minimum: {schema}"));
            let hi = schema
                .get("maximum")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| panic!("{label} missing maximum: {schema}"));
            assert!(
                (lo - expected_min).abs() < 1e-9 && (hi - expected_max).abs() < 1e-9,
                "{label} bounds mismatch: got ({lo}, {hi}), expected ({expected_min}, {expected_max})"
            );
        };

        let typo_patch = &by_name["set_typography"]["properties"]["patch"]["properties"];
        for (field, lo, hi) in [
            ("trim_width_mm", 50.0, 500.0),
            ("trim_height_mm", 50.0, 600.0),
            ("margin_inner_mm", 0.0, 480.0),
            ("margin_outer_mm", 0.0, 480.0),
            ("margin_top_mm", 0.0, 580.0),
            ("margin_bottom_mm", 0.0, 580.0),
            ("font_size_pt", 4.0, 72.0),
            ("leading_pt", 4.0, 288.0),
            ("indent_em", 0.0, 10.0),
            ("chapter_break_space_mm", 0.0, 100.0),
            ("chapter_top_space_mm", 0.0, 120.0),
            ("scene_break_height_mm", 4.0, 35.0),
        ] {
            assert_bounds(
                &typo_patch[field],
                &format!("set_typography.patch.{field}"),
                lo,
                hi,
            );
        }
        assert_bounds(
            &typo_patch["toc"]["properties"]["depth"],
            "patch.toc.depth",
            1.0,
            3.0,
        );
        assert_bounds(
            &typo_patch["drop_cap"]["properties"]["lines"],
            "patch.drop_cap.lines",
            2.0,
            5.0,
        );
        assert_bounds(
            &typo_patch["drop_cap"]["properties"]["gap_mm"],
            "patch.drop_cap.gap_mm",
            0.0,
            20.0,
        );
        let ch_ov = &typo_patch["chapter_overrides"]["additionalProperties"]["properties"];
        assert_bounds(
            &ch_ov["leading_delta_pt"],
            "chapter_overrides.*.leading_delta_pt",
            -4.0,
            4.0,
        );
        assert_bounds(
            &ch_ov["tracking_em"],
            "chapter_overrides.*.tracking_em",
            -0.1,
            0.2,
        );

        let img_spec = &by_name["configure_image"]["properties"]["spec"]["properties"];
        assert_bounds(
            &img_spec["contrast"],
            "configure_image.spec.contrast",
            0.1,
            5.0,
        );
        assert_bounds(
            &img_spec["brightness"],
            "configure_image.spec.brightness",
            -1.0,
            1.0,
        );
        assert_bounds(
            &img_spec["width_percent"],
            "configure_image.spec.width_percent",
            5.0,
            100.0,
        );
        assert_bounds(&img_spec["zoom"], "configure_image.spec.zoom", 1.0, 3.0);
        assert_bounds(
            &img_spec["offset_x"],
            "configure_image.spec.offset_x",
            -1.0,
            1.0,
        );
        assert_bounds(
            &img_spec["offset_y"],
            "configure_image.spec.offset_y",
            -1.0,
            1.0,
        );

        let tp_framing = &typo_patch["title_page_framing"]["properties"];
        assert_bounds(
            &tp_framing["zoom"],
            "set_typography.patch.title_page_framing.zoom",
            0.25,
            3.0,
        );
        assert_bounds(
            &tp_framing["offset_x"],
            "set_typography.patch.title_page_framing.offset_x",
            -1.0,
            1.0,
        );
        assert_bounds(
            &tp_framing["offset_y"],
            "set_typography.patch.title_page_framing.offset_y",
            -1.0,
            1.0,
        );

        let imp_patch = &by_name["set_imposition"]["properties"]["patch"]["properties"];
        for (field, lo, hi) in [
            ("sheet_width_mm", 100.0, 1000.0),
            ("sheet_height_mm", 100.0, 1000.0),
            ("sheets_per_signature", 1.0, 64.0),
            ("creep_mm", 0.0, 15.0),
            ("back_offset_x_mm", -25.0, 25.0),
            ("back_offset_y_mm", -25.0, 25.0),
            ("sheet_margin_mm", 0.0, 40.0),
            ("front_flyleaves", 0.0, 8.0),
            ("back_flyleaves", 0.0, 8.0),
            ("paper_caliper_mm", 0.04, 0.4),
        ] {
            assert_bounds(
                &imp_patch[field],
                &format!("set_imposition.patch.{field}"),
                lo,
                hi,
            );
        }
        assert_eq!(imp_patch["custom_signatures"]["minItems"], 1);
        assert_eq!(imp_patch["custom_signatures"]["maxItems"], 512);
        assert_bounds(
            &imp_patch["custom_signatures"]["items"],
            "patch.custom_signatures[]",
            1.0,
            64.0,
        );

        let sm = &imp_patch["sewing_marks"]["properties"];
        assert_bounds(&sm["stations"], "sewing_marks.stations", 2.0, 12.0);
        assert_bounds(&sm["margin_mm"], "sewing_marks.margin_mm", 2.0, 60.0);
        assert_bounds(
            &sm["tape_width_mm"],
            "sewing_marks.tape_width_mm",
            0.0,
            25.0,
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_rejects_positional_arrays_and_reports_clean_field_path_errors() {
        let (tmp, host) = temp_mcp_host("error-hygiene");
        let mut srv = McpServer::with_host(host, false);

        let assert_clean_error = |err: &McpToolError, must_contain: &[&str]| {
            assert_eq!(
                err.structured.as_ref().map(|s| s.code),
                Some(quire_core::error::ErrorCode::InvalidInput),
                "expected invalid_input code, got: {err:?}"
            );
            let msg = &err.message;
            for pat in must_contain {
                assert!(
                    msg.contains(pat),
                    "expected error to contain {pat:?}, got: {msg}"
                );
            }
            for forbidden in [
                "usize",
                "u32",
                "u8",
                "f64",
                "expected struct",
                "elements",
                "00000000000000000000",
            ] {
                assert!(
                    !msg.contains(forbidden),
                    "error leaked Rust/serde internal {forbidden:?}: {msg}"
                );
            }
            assert!(
                msg.len() <= 140,
                "error message unexpectedly long ({} bytes): {msg}",
                msg.len()
            );
        };

        // 1. Positional JSON arrays are strictly rejected for ALL object patch/config structs.
        let array_cases: &[(&str, Value, &str)] = &[
            (
                "configure_image",
                json!({ "asset_id": "img-1", "spec": ["inline", true, 1.0, 0.0, 85.0, true, null] }),
                "spec",
            ),
            (
                "set_typography",
                json!({ "volume_id": 1, "patch": [148.0, 210.0] }),
                "patch",
            ),
            (
                "set_imposition",
                json!({ "volume_id": 1, "patch": [297.0, 210.0] }),
                "patch",
            ),
            (
                "set_typography",
                json!({ "volume_id": 1, "patch": { "toc": [true, "Contents", "classic", 1] } }),
                "patch.toc",
            ),
            (
                "set_typography",
                json!({ "volume_id": 1, "patch": { "drop_cap": ["none"] } }),
                "patch.drop_cap",
            ),
            (
                "set_typography",
                json!({ "volume_id": 1, "patch": { "chapter_overrides": { "1": [0.0, 0.0, null] } } }),
                "patch.chapter_overrides.1",
            ),
            (
                "set_imposition",
                json!({ "volume_id": 1, "patch": { "sewing_marks": ["none", 5, 15.0, 0.0, "crosshair"] } }),
                "patch.sewing_marks",
            ),
            (
                "edit_text",
                json!({ "action": "smart_typography", "samples": [null, 0, 20] }),
                "samples",
            ),
            (
                "set_physical_splits",
                json!({ "mode": "explicit", "splits": [["Book 1", null, null, [1], null, null]] }),
                "splits[0]",
            ),
            (
                "set_physical_splits",
                json!({ "mode": "explicit", "splits": [{ "title": "Book 1", "node_ids": [1], "toc": [true, "Contents", "classic", 1] }] }),
                "splits[0].toc",
            ),
        ];
        for (tool, args, expected_path) in array_cases {
            let err = srv.dispatch_tool(tool, args, None).expect_err(&format!(
                "{tool} must reject positional array at {expected_path}"
            ));
            assert_clean_error(&err, &[expected_path, "expected object", "got array"]);
        }

        // Non-object top-level arguments are rejected cleanly.
        let top_arr = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":200,"method":"tools/call","params":{"name":"get_volume_settings","arguments":[1]}}"#,
                None,
            )
            .unwrap();
        assert_eq!(top_arr["result"]["isError"], true);
        assert_eq!(
            top_arr["result"]["content"][0]["text"],
            "arguments must be a JSON object"
        );

        // 2. Type, shape, missing, unknown, enum, and extreme-float errors carry exact field paths.
        let err = srv
            .dispatch_tool("get_volume_settings", &json!({ "volume_id": 1.5 }), None)
            .unwrap_err();
        assert_clean_error(&err, &["volume_id", "expected integer", "1.5"]);

        let err = srv
            .dispatch_tool("set_physical_splits", &json!({ "splits": [] }), None)
            .unwrap_err();
        assert_clean_error(&err, &["missing required argument 'mode'"]);

        let err = srv
            .dispatch_tool(
                "set_physical_splits",
                &json!({ "mode": "explicit", "splits": [{ "title": 42, "node_ids": [1] }] }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["splits[0].title", "expected string", "got integer"]);

        let err = srv
            .dispatch_tool(
                "set_physical_splits",
                &json!({ "mode": "explicit", "splits": [{ "title": "Book 1" }] }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["missing required argument 'splits[0].node_ids'"]);

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "trim_width_mm": 1e308 } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["patch.trim_width_mm", "50", "500", "1e308"]);

        let err = srv
            .dispatch_tool(
                "configure_image",
                &json!({ "asset_id": "img-1", "spec": { "width_percent": 1e308 } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["spec.width_percent", "5", "100", "1e308"]);

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "trim_width_mm": "wide" } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(
            &err,
            &["patch.trim_width_mm", "expected number", "got string"],
        );

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "bogus": true } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["unknown argument 'patch.bogus'"]);

        let err = srv
            .dispatch_tool("bookshelf", &json!({ "action": "purge" }), None)
            .unwrap_err();
        assert_clean_error(
            &err,
            &[
                "action",
                "\"list\"",
                "\"save\"",
                "\"open\"",
                "\"delete\"",
                "\"purge\"",
            ],
        );

        // Tagged union (`DropCapStyle`) variant-specific validation preserves paths.
        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "drop_cap": {} } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["missing required argument 'patch.drop_cap.mode'"]);

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "drop_cap": { "mode": "none", "lines": 3 } } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["unknown argument 'patch.drop_cap.lines'"]);

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "drop_cap": { "mode": "woodcut_images" } } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(
            &err,
            &["missing required argument 'patch.drop_cap.assets_by_letter'"],
        );

        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "drop_cap": { "mode": "woodcut_images", "assets_by_letter": { "AB": "init-a" } } } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(
            &err,
            &["patch.drop_cap.assets_by_letter.AB", "single character"],
        );

        // Invalid `NodeId` map key and overflowing u32 integer report clean paths without Rust types.
        let err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "patch": { "chapter_overrides": { "not_an_id": { "leading_delta_pt": -0.2 } } } }),
                None,
            )
            .unwrap_err();
        assert_clean_error(
            &err,
            &["patch.chapter_overrides.not_an_id", "non-negative integer"],
        );

        let err = srv
            .dispatch_tool(
                "get_volume_settings",
                &json!({ "volume_id": 5_000_000_000_u64 }),
                None,
            )
            .unwrap_err();
        assert_clean_error(&err, &["volume_id", "5000000000"]);

        // Fallback sanitizer defense-in-depth strips raw serde internals and 300-digit floats.
        let huge = format!("{:.1}", 1e308_f64);
        let sanitized = sanitize_serde_error(&format!(
            "invalid type: floating point {huge}, expected struct ImageSpecPatch with 7 elements or usize or internally tagged enum DropCapStyle or newtype struct NodeId"
        ));
        assert!(sanitized.contains("1e308"), "got: {sanitized}");
        assert!(sanitized.contains("expected object"), "got: {sanitized}");
        assert!(sanitized.contains("integer"), "got: {sanitized}");
        assert!(!sanitized.contains("ImageSpecPatch"), "got: {sanitized}");
        assert!(!sanitized.contains("DropCapStyle"), "got: {sanitized}");
        assert!(!sanitized.contains("NodeId"), "got: {sanitized}");
        assert!(!sanitized.contains("usize"), "got: {sanitized}");
        assert!(!sanitized.contains("000000000000"), "got: {sanitized}");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_schema_bounds_match_core_runtime_validation_at_edges() {
        use quire_core::model::{
            ChapterOverride, ImageSpec, ImpositionSpec, LayoutSpec, SewingMarksSpec,
        };

        let tools = tool_definitions();
        let tool_props = |name: &str| -> &Map<String, Value> {
            tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .unwrap()["inputSchema"]["properties"]
                .as_object()
                .unwrap()
        };
        let bounds = |prop: &Value| -> (f64, f64) {
            (
                prop["minimum"].as_f64().expect("minimum"),
                prop["maximum"].as_f64().expect("maximum"),
            )
        };

        type BoundCase<T> = (&'static str, f64, fn(&mut T, f64));

        // 1. TypographyPatch single-field bounds match LayoutSpec::validate() at min/max edges.
        let typo = tool_props("set_typography")["patch"]["properties"]
            .as_object()
            .unwrap();
        let layout_cases: Vec<BoundCase<LayoutSpec>> = vec![
            ("trim_width_mm", 0.5, |l, v| {
                l.trim_width_mm = v;
                l.margin_inner_mm = 0.0;
                l.margin_outer_mm = 0.0;
            }),
            ("trim_height_mm", 0.5, |l, v| {
                l.trim_height_mm = v;
                l.margin_top_mm = 0.0;
                l.margin_bottom_mm = 0.0;
            }),
            ("font_size_pt", 0.5, |l, v| {
                l.font_size_pt = v;
                l.leading_pt = v.clamp(4.0, 72.0);
            }),
            ("leading_pt", 0.5, |l, v| {
                l.font_size_pt = (v / 2.0).clamp(4.0, 72.0);
                l.leading_pt = v;
            }),
            ("indent_em", 0.1, |l, v| l.indent_em = v),
            ("chapter_break_space_mm", 0.5, |l, v| {
                l.chapter_break_space_mm = v
            }),
            ("chapter_top_space_mm", 0.5, |l, v| {
                l.chapter_top_space_mm = v
            }),
            ("scene_break_height_mm", 0.5, |l, v| {
                l.scene_break_height_mm = v
            }),
        ];
        for (field, eps, set) in layout_cases {
            let (lo, hi) = bounds(&typo[field]);
            for (label, val, want_ok) in [
                ("min", lo, true),
                ("max", hi, true),
                ("below min", lo - eps, false),
                ("above max", hi + eps, false),
            ] {
                let mut spec = LayoutSpec::default();
                set(&mut spec, val);
                assert_eq!(
                    spec.validate(None, None).is_ok(),
                    want_ok,
                    "LayoutSpec::validate() disagreed with schema for {field} at {label} ({val})"
                );
            }
        }
        // Margins: valid at min (0) and max (when trim is at its maximum) and invalid just outside.
        for (field, set) in [
            (
                "margin_inner_mm",
                (|l: &mut LayoutSpec, v| {
                    l.trim_width_mm = 500.0;
                    l.margin_outer_mm = 0.0;
                    l.margin_inner_mm = v;
                }) as fn(&mut LayoutSpec, f64),
            ),
            ("margin_outer_mm", |l: &mut LayoutSpec, v| {
                l.trim_width_mm = 500.0;
                l.margin_inner_mm = 0.0;
                l.margin_outer_mm = v;
            }),
            ("margin_top_mm", |l: &mut LayoutSpec, v| {
                l.trim_height_mm = 600.0;
                l.margin_bottom_mm = 0.0;
                l.margin_top_mm = v;
            }),
            ("margin_bottom_mm", |l: &mut LayoutSpec, v| {
                l.trim_height_mm = 600.0;
                l.margin_top_mm = 0.0;
                l.margin_bottom_mm = v;
            }),
        ] {
            let (lo, hi) = bounds(&typo[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - 0.5, false), (hi + 0.5, false)] {
                let mut spec = LayoutSpec::default();
                set(&mut spec, val);
                assert_eq!(
                    spec.validate(None, None).is_ok(),
                    want_ok,
                    "LayoutSpec margin bound drift for {field} ({val})"
                );
            }
        }

        // 2. ChapterOverridePatch bounds match LayoutSpec::validate() on chapter_overrides.
        let ov_props = typo["chapter_overrides"]["additionalProperties"]["properties"]
            .as_object()
            .unwrap();
        for (field, eps, set) in [
            (
                "leading_delta_pt",
                0.1,
                (|o: &mut ChapterOverride, v| o.leading_delta_pt = v)
                    as fn(&mut ChapterOverride, f64),
            ),
            ("tracking_em", 0.01, |o: &mut ChapterOverride, v| {
                o.tracking_em = v
            }),
        ] {
            let (lo, hi) = bounds(&ov_props[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                let mut ov = ChapterOverride::default();
                set(&mut ov, val);
                let mut spec = LayoutSpec::default();
                spec.chapter_overrides.insert(NodeId(1), ov);
                assert_eq!(
                    spec.validate(None, None).is_ok(),
                    want_ok,
                    "ChapterOverride bound drift for {field} ({val})"
                );
            }
        }

        // 3. ImageSpecPatch bounds match ImageSpec::validate().
        let img = tool_props("configure_image")["spec"]["properties"]
            .as_object()
            .unwrap();
        for (field, eps, set) in [
            (
                "contrast",
                0.05,
                (|s: &mut ImageSpec, v| s.contrast = v) as fn(&mut ImageSpec, f64),
            ),
            ("brightness", 0.05, |s: &mut ImageSpec, v| s.brightness = v),
            ("width_percent", 0.5, |s: &mut ImageSpec, v| {
                s.width_percent = v
            }),
            ("zoom", 0.05, |s: &mut ImageSpec, v| s.zoom = v),
            ("offset_x", 0.05, |s: &mut ImageSpec, v| s.offset_x = v),
            ("offset_y", 0.05, |s: &mut ImageSpec, v| s.offset_y = v),
        ] {
            let (lo, hi) = bounds(&img[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                let mut spec = ImageSpec::default();
                set(&mut spec, val);
                assert_eq!(
                    spec.validate().is_ok(),
                    want_ok,
                    "ImageSpec bound drift for {field} ({val})"
                );
            }
        }

        // 3b. PageArtworkFramingPatch bounds match PageArtworkFraming::validate().
        let tp_framing = typo["title_page_framing"]["properties"]
            .as_object()
            .unwrap();
        for (field, eps, set) in [
            (
                "zoom",
                0.05,
                (|f: &mut quire_core::model::PageArtworkFraming, v| f.zoom = v)
                    as fn(&mut quire_core::model::PageArtworkFraming, f64),
            ),
            ("offset_x", 0.05, |f, v| f.offset_x = v),
            ("offset_y", 0.05, |f, v| f.offset_y = v),
        ] {
            let (lo, hi) = bounds(&tp_framing[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                let mut spec = LayoutSpec::default();
                set(&mut spec.title_page_framing, val);
                assert_eq!(
                    spec.validate(None, None).is_ok(),
                    want_ok,
                    "PageArtworkFraming bound drift for {field} ({val})"
                );
            }
        }

        // 4. ImpositionPatch & SewingMarksPatch bounds match ImpositionSpec::validate() / SewingMarksSpec::validate().
        let imp = tool_props("set_imposition")["patch"]["properties"]
            .as_object()
            .unwrap();
        let imp_cases: Vec<BoundCase<ImpositionSpec>> = vec![
            ("sheet_width_mm", 1.0, |s, v| {
                s.sheet_width_mm = v;
                s.sheet_margin_mm = 0.0;
            }),
            ("sheet_height_mm", 1.0, |s, v| {
                s.sheet_height_mm = v;
                s.sheet_margin_mm = 0.0;
            }),
            ("sheets_per_signature", 1.0, |s, v| {
                s.sheets_per_signature = v.max(0.0) as usize
            }),
            ("creep_mm", 0.5, |s, v| s.creep_mm = v),
            ("back_offset_x_mm", 0.5, |s, v| s.back_offset_x_mm = v),
            ("back_offset_y_mm", 0.5, |s, v| s.back_offset_y_mm = v),
            ("sheet_margin_mm", 0.5, |s, v| s.sheet_margin_mm = v),
            ("front_flyleaves", 1.0, |s, v| {
                s.front_flyleaves = v.max(0.0) as usize
            }),
            ("back_flyleaves", 1.0, |s, v| {
                s.back_flyleaves = v.max(0.0) as usize
            }),
        ];
        for (field, eps, set) in imp_cases {
            let (lo, hi) = bounds(&imp[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                // Skip negative cast for usize fields whose schema min is 0 (serde rejects negative).
                if lo == 0.0 && val < 0.0 && field.contains("flyleaves") {
                    continue;
                }
                let mut spec = ImpositionSpec::default();
                set(&mut spec, val);
                assert_eq!(
                    spec.validate().is_ok(),
                    want_ok,
                    "ImpositionSpec bound drift for {field} ({val})"
                );
            }
        }
        let sew = imp["sewing_marks"]["properties"].as_object().unwrap();
        for (field, eps, set) in [
            (
                "stations",
                1.0,
                (|s: &mut SewingMarksSpec, v| s.stations = v.max(0.0) as usize)
                    as fn(&mut SewingMarksSpec, f64),
            ),
            ("margin_mm", 0.5, |s: &mut SewingMarksSpec, v| {
                s.margin_mm = v
            }),
            ("tape_width_mm", 0.5, |s: &mut SewingMarksSpec, v| {
                s.tape_width_mm = v
            }),
        ] {
            let (lo, hi) = bounds(&sew[field]);
            for (val, want_ok) in [(lo, true), (hi, true), (lo - eps, false), (hi + eps, false)] {
                let mut spec = SewingMarksSpec::default();
                set(&mut spec, val);
                assert_eq!(
                    spec.validate().is_ok(),
                    want_ok,
                    "SewingMarksSpec bound drift for {field} ({val})"
                );
            }
        }
    }

    #[test]
    fn mcp_replace_book_asset_and_export_book_assets_zip_roundtrip() {
        use quire_core::model::{AssetId, AssetStore, Block, LiteraryNode, NodeId, NodeKind, Work};

        // Valid 1x1 red PNG.
        const TINY_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d,
            0xb0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        const SVG_BYTES: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='80'><rect width='120' height='80'/></svg>";

        let (tmp, host) = temp_mcp_host("replace-export-images");
        fs::create_dir_all(&tmp).unwrap();
        let mut srv = McpServer::with_host(host, false);

        let asset_id = AssetId("OEBPS/images/plate-01.png".into());
        let mut assets = AssetStore::default();
        assets.insert(asset_id.0.clone(), "image/png", TINY_PNG.to_vec());

        let work = Work {
            metadata: quire_core::model::WorkMetadata {
                title: "Gallery Test".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "Chapter Seven".into(),
                blocks: vec![Block::Image {
                    asset_id: asset_id.clone(),
                    alt: "Plate 1".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let archive = quire_core::archive::export_project_archive(
            &quire_core::model::Project::from_work(work),
        )
        .expect("export test archive");
        srv.session
            .load_project_archive(&archive)
            .expect("load test archive");

        // inspect_images reports used_in_node_ids accurately.
        let inspected = srv
            .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
            .expect("inspect_images");
        assert_eq!(inspected[0]["used_in_node_ids"], json!([7]));
        assert_eq!(inspected[0]["mime"], "image/png");

        // Replace over HTTP via upload_id with SVG payload.
        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            session_id: "quire-test".into(),
            files: files.clone(),
            can_override_compile_limit: true,
        };
        let (upload_id, _) = files
            .put(
                &http_ctx.session_id,
                "plate-01.svg",
                "image/svg+xml",
                SVG_BYTES,
            )
            .expect("store upload");
        let replaced = srv
            .dispatch_tool(
                "replace_book_asset",
                &json!({
                    "asset_id": asset_id.0,
                    "upload_id": upload_id,
                    "filename": "plate-01.svg"
                }),
                Some(&http_ctx),
            )
            .expect("replace_book_asset via HTTP upload_id");
        assert_eq!(replaced["mime"], "image/svg+xml");
        assert_eq!(replaced["severity"], "ok");
        assert_eq!(replaced["used_in_node_ids"], json!([7]));

        // Export ZIP over HTTP returns download_url with Stored ZIP containing plate-01.svg.
        let zip_http = srv
            .dispatch_tool("export_book_assets_zip", &json!({}), Some(&http_ctx))
            .expect("export_book_assets_zip over HTTP");
        let dl_url = zip_http["download_url"]
            .as_str()
            .expect("download_url over HTTP");
        let dl_id = dl_url.rsplit('/').next().expect("download id");
        let (_, zip_bytes) = files
            .read_bytes_for_session(dl_id, &http_ctx.session_id)
            .expect("stored zip download");
        assert!(zip_bytes.starts_with(b"PK\x03\x04"), "valid ZIP header");
        assert!(
            zip_bytes
                .windows(b"plate-01.svg".len())
                .any(|w| w == b"plate-01.svg"),
            "ZIP must match updated .svg extension"
        );
        assert!(
            zip_bytes.windows(SVG_BYTES.len()).any(|w| w == SVG_BYTES),
            "Stored ZIP must contain exact replaced SVG bytes"
        );

        // Export ZIP over stdio with write_path writes file to disk.
        let disk_zip = tmp.join("all-illustrations.zip");
        let zip_stdio = srv
            .dispatch_tool(
                "export_book_assets_zip",
                &json!({ "write_path": disk_zip.to_string_lossy() }),
                None,
            )
            .expect("export_book_assets_zip over stdio");
        assert_eq!(zip_stdio["write_path"], disk_zip.to_string_lossy().as_ref());
        assert_eq!(zip_stdio["asset_count"], 1);
        assert_eq!(zip_stdio["bytes"], zip_bytes.len());
        assert_eq!(fs::read(&disk_zip).unwrap(), zip_bytes);

        // Replace over stdio via host path back to PNG, then verify undo/redo.
        let png_path = tmp.join("replacement.png");
        fs::write(&png_path, TINY_PNG).unwrap();
        let replaced_png = srv
            .dispatch_tool(
                "replace_book_asset",
                &json!({
                    "asset_id": asset_id.0,
                    "path": png_path.to_string_lossy()
                }),
                None,
            )
            .expect("replace_book_asset via stdio path");
        assert_eq!(replaced_png["mime"], "image/png");
        assert_eq!(replaced_png["width_px"], 1);

        let undone = srv.dispatch_tool("undo", &json!({}), None).expect("undo");
        assert_eq!(undone["reverted_action"], "replace_book_asset");
        let after_undo = srv
            .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
            .unwrap();
        assert_eq!(after_undo[0]["mime"], "image/svg+xml");

        let redone = srv.dispatch_tool("redo", &json!({}), None).expect("redo");
        assert_eq!(redone["reapplied_action"], "replace_book_asset");
        let after_redo = srv
            .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
            .unwrap();
        assert_eq!(after_redo[0]["mime"], "image/png");

        // Unknown fields are strictly rejected on both tools.
        assert!(
            srv.dispatch_tool(
                "replace_book_asset",
                &json!({ "asset_id": asset_id.0, "base64_data": "QUFB", "bogus": true }),
                None,
            )
            .is_err()
        );
        assert!(
            srv.dispatch_tool("export_book_assets_zip", &json!({ "bogus": true }), None)
                .is_err()
        );

        files.cleanup();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_local_assets_register_font_accepts_zip_in_stdio_and_http_modes() {
        let (tmp, host) = temp_mcp_host("font-zip");
        let mut session_a = McpServer::with_host(Arc::clone(&host), false);
        let mut session_b = McpServer::with_host(Arc::clone(&host), false);
        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            session_id: "quire-test".into(),
            files: Arc::clone(&files),
            can_override_compile_limit: true,
        };

        let regular = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
        )
        .expect("bundled regular font");
        let bold = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Bold.ttf"),
        )
        .expect("bundled bold font");
        let italic = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Italic.ttf"),
        )
        .expect("bundled italic font");

        let zip_bytes = crate::assets::tests::build_stored_zip(&[
            ("OFL.txt", b"License text"),
            ("__MACOSX/static/._Demo-Regular.ttf", &regular),
            ("Demo-VariableFont_wght.ttf", &regular),
            ("static/Demo-Regular.ttf", &regular),
            ("static/Demo-Bold.ttf", &bold),
        ]);

        // 1. Stdio mode via host `path`.
        fs::create_dir_all(&tmp).unwrap();
        let disk_zip = tmp.join("Demo.zip");
        fs::write(&disk_zip, &zip_bytes).unwrap();
        let stdio_res = session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_font",
                    "path": disk_zip.to_string_lossy()
                }),
                None,
            )
            .expect("stdio register_font zip");
        assert!(stdio_res["saved_path"].is_string());
        assert_eq!(stdio_res["filename"], "Demo-Bold.ttf");
        assert_eq!(
            stdio_res["filenames"],
            json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
        );
        assert_eq!(stdio_res["faces_added"], 2);
        assert_eq!(stdio_res["skipped_variable_count"], 1);
        assert!(stdio_res["loaded_font_families"].is_array());

        // Sibling session syncs the newly registered fonts from disk.
        let b_list = session_b
            .dispatch_tool("local_assets", &json!({ "action": "list" }), None)
            .unwrap();
        assert_eq!(
            b_list["library"]["fonts"],
            json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
        );

        // 2. HTTP mode via `upload_id` (conflict without overwrite, then success with overwrite).
        let (upload_id, _) = files
            .put(
                &http_ctx.session_id,
                "Demo.zip",
                "application/zip",
                &zip_bytes,
            )
            .unwrap();
        let conflict_err = session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_font",
                    "upload_id": upload_id
                }),
                Some(&http_ctx),
            )
            .expect_err("duplicate zip upload without overwrite must fail");
        assert!(conflict_err.contains("already exist"));

        let http_overwrite = session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_font",
                    "upload_id": upload_id,
                    "overwrite": true
                }),
                Some(&http_ctx),
            )
            .expect("HTTP register_font zip overwrite");
        assert!(http_overwrite["saved_path"].is_null());
        assert_eq!(http_overwrite["filename"], "Demo-Bold.ttf");
        assert_eq!(
            http_overwrite["filenames"],
            json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
        );
        assert_eq!(http_overwrite["skipped_variable_count"], 1);

        // 3. HTTP mode via `base64_data` WITHOUT `.zip` filename (magic bytes sniffing!).
        let italic_zip =
            crate::assets::tests::build_stored_zip(&[("static/Demo-Italic.ttf", &italic)]);
        let b64_res = session_a
            .dispatch_tool(
                "local_assets",
                &json!({
                    "action": "register_font",
                    "base64_data": encode_base64(&italic_zip)
                }),
                Some(&http_ctx),
            )
            .expect("HTTP register_font zip via base64 magic sniffing");
        assert!(b64_res["saved_path"].is_null());
        assert_eq!(b64_res["filename"], "Demo-Italic.ttf");
        assert_eq!(b64_res["filenames"], json!(["Demo-Italic.ttf"]));
        assert_eq!(b64_res["faces_added"], 1);
        assert_eq!(b64_res["skipped_variable_count"], 0);

        files.cleanup();
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mcp_read_chapter_markup_edit_block_alignment_and_undo_redo_roundtrip() {
        let (tmp, host) = temp_mcp_host("markup-align");
        let mut srv = McpServer::with_host(host, false);
        let work = quire_core::model::Work {
            metadata: quire_core::model::WorkMetadata {
                title: "Markup MCP Test".into(),
                ..Default::default()
            },
            tree: vec![quire_core::model::LiteraryNode {
                id: NodeId(1),
                kind: quire_core::model::NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![quire_core::model::Block::paragraph(vec![
                    quire_core::model::Inline::Text("Start typo ".into()),
                    quire_core::model::Inline::Emphasis(vec![quire_core::model::Inline::Text(
                        "italic".into(),
                    )]),
                    quire_core::model::Inline::Text(" end typo.".into()),
                ])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let archive = quire_core::archive::export_project_archive(
            &quire_core::model::Project::from_work(work),
        )
        .unwrap();
        srv.session.load_project_archive(&archive).unwrap();

        // 1. Default read_chapter omits markup and inlines for token economy.
        let plain_ch = srv
            .dispatch_tool("read_chapter", &json!({ "node_id": 1 }), None)
            .expect("plain read_chapter");
        assert_eq!(plain_ch["blocks"][0]["text"], "Start typo italic end typo.");
        assert!(plain_ch["blocks"][0].get("markup").is_none());
        assert!(plain_ch["blocks"][0].get("inlines").is_none());

        // 2. Opt-in format='markup' + include_inlines=true returns canonical markup and AST alongside plain text.
        let rich_ch = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup", "include_inlines": true }),
                None,
            )
            .expect("rich read_chapter");
        assert_eq!(rich_ch["blocks"][0]["text"], "Start typo italic end typo.");
        assert_eq!(
            rich_ch["blocks"][0]["markup"],
            "Start typo <i>italic</i> end typo."
        );
        assert_eq!(rich_ch["blocks"][0]["inlines"].as_array().unwrap().len(), 3);

        // 3. Multi-point plain edit around untouched <i> preserves italics with zero warnings.
        let multi = srv
            .dispatch_tool(
                "edit_text",
                &json!({
                    "action": "edit_block",
                    "node_id": 1,
                    "block_index": 0,
                    "new_text": "Start fixed italic end fixed."
                }),
                None,
            )
            .expect("multi-point plain edit");
        assert_eq!(multi["changed"], true);
        assert!(multi.get("warnings").is_none());
        let after_multi = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert_eq!(
            after_multi["blocks"][0]["markup"],
            "Start fixed <i>italic</i> end fixed."
        );

        // 4. Atomic markup + alignment edit.
        let markup_edit = srv
            .dispatch_tool(
                "edit_text",
                &json!({
                    "action": "edit_block",
                    "node_id": 1,
                    "block_index": 0,
                    "format": "markup",
                    "new_text": "Hello <b>bold</b> and <i>italic</i><fn>note</fn>",
                    "align": "center"
                }),
                None,
            )
            .expect("markup + align edit");
        assert_eq!(markup_edit["changed"], true);
        let after_markup = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert_eq!(
            after_markup["blocks"][0]["markup"],
            "Hello <b>bold</b> and <i>italic</i><fn>note</fn>"
        );
        assert_eq!(after_markup["blocks"][0]["align"], "center");

        // 5. Invalid markup fails cleanly without mutating text, align, or undo depth.
        let bad = srv
            .dispatch_tool(
                "edit_text",
                &json!({
                    "action": "edit_block",
                    "node_id": 1,
                    "block_index": 0,
                    "format": "markup",
                    "new_text": "Hello <strong>alias</strong>",
                    "align": "right"
                }),
                None,
            )
            .expect_err("non-canonical strong tag must be rejected");
        assert!(bad.message.contains("<b>"));
        let unchanged = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert_eq!(unchanged["blocks"][0]["align"], "center");

        // 6. Alignment-only reset to inherit + undo/redo round-trip.
        let reset = srv
            .dispatch_tool(
                "edit_text",
                &json!({
                    "action": "edit_block",
                    "node_id": 1,
                    "block_index": 0,
                    "align": "inherit"
                }),
                None,
            )
            .expect("align-only reset");
        assert_eq!(reset["changed"], true);
        let after_reset = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert!(after_reset["blocks"][0].get("align").is_none());

        // Undo reset -> back to center; undo markup edit -> back to multi-point edit; redo both.
        srv.dispatch_tool("undo", &json!({}), None).unwrap();
        let after_undo1 = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert_eq!(after_undo1["blocks"][0]["align"], "center");

        srv.dispatch_tool("undo", &json!({}), None).unwrap();
        let after_undo2 = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert!(after_undo2["blocks"][0].get("align").is_none());
        assert_eq!(
            after_undo2["blocks"][0]["markup"],
            "Start fixed <i>italic</i> end fixed."
        );

        srv.dispatch_tool("redo", &json!({}), None).unwrap();
        srv.dispatch_tool("redo", &json!({}), None).unwrap();
        let after_redos = srv
            .dispatch_tool(
                "read_chapter",
                &json!({ "node_id": 1, "format": "markup" }),
                None,
            )
            .unwrap();
        assert!(after_redos["blocks"][0].get("align").is_none());
        assert_eq!(
            after_redos["blocks"][0]["markup"],
            "Hello <b>bold</b> and <i>italic</i><fn>note</fn>"
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
