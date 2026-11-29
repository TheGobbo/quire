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
    PhysicalSplitsCommand, PreviewChapterArgs, ReadChapterArgs, SetCompileLimitArgs,
    SetImpositionArgs, SetMemoryProfileArgs, SetPhysicalSplitsMcpArgs, SetTypographyArgs,
    ToggleNodeExcludedArgs, default_one_usize, default_preview_max_pages, default_volume_id,
};
use quire_core::error::{SessionError, StructuredError, format_error_chain};
use quire_core::importer::ImporterRegistry;
use quire_core::model::{AssetId, NodeId, QUIRE_VERSION};
use quire_core::session::{ImpositionPatch, QuireSession, TypographyPatch};
use quire_core::typeset::PreviewFormat;
use quire_import_epub::EpubImporter;

use crate::assets::{
    install_local_craft_asset, install_local_craft_asset_bytes, install_local_font,
    install_local_font_bytes, list_local_assets, load_default_fonts, load_local_craft_assets,
    reload_session_fonts, remove_local_asset,
};
use crate::bookshelf::{
    bookshelf_root, delete_from_bookshelf_in, list_bookshelf_in, open_from_bookshelf_in,
    save_to_bookshelf_in,
};
use crate::files::FileStore;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

const MCP_INSTRUCTIONS: &str = "\
Quire is a local-first craft bookbinding engine that turns books (EPUB or pre-typeset PDF) into \
imposed, print-ready Folio, Quarto, Octavo, or Sextodecimo signature PDFs.

Recommended workflow:
1. Import a book with `import_source` (.epub for full typesetting, or .pdf for direct signature imposition — stdio: local `path` or `base64_data`; HTTP: `upload_id` from `POST /api/upload` or `base64_data` + `filename`), or resume a saved book from the local `bookshelf` (`list`/`open`).
2. Inspect structure & boilerplate with `inspect_structure` and `get_volume_settings`. Note: for imported PDFs (`source_kind: 'pdf'`), skip steps 3–6 and configure imposition directly with `set_imposition`, `compile_book`, and `impose_pdf`.
3. Optionally group/ungroup chapters into literary containers (`organize_literary`: `group`, `ungroup`, `update`), exclude/restore individual leaf nodes (`toggle_node_excluded`), and split into bindable physical books (`set_physical_splits` — `explicit` expands container IDs and enforces reading order; `auto` uses layout-aware page estimates and supports `respect_containers: true`).
4. Clean text (`edit_text`: `edit_block`, `delete_block`, `delete_blocks`, `replace` with `dry_run`/`include_titles`/`whole_word`, or `smart_typography` with `dry_run: true` and optional `rules`; page samples per chapter with `samples`) and check image print DPI (`inspect_images`, `configure_image` partial patches). Revert or reapply edits anytime with `undo` / `redo`.
5. Customize craft typography (`set_typography`: `text_direction` = ltr|rtl, `page_direction` = ltr|rtl for left/right-bound books, `chapter_start` = recto|next_page|same_page, `toc`, `chapter_heading_style`, `folio_position`, margins, fonts, `drop_cap`, `clear_chapter_overrides`) and imposition (`set_imposition`: `page_direction`, creep, flip_edge, marks, calibration offsets).
6. For instant before/after typography checks, use `preview_chapter` (compiles only 1 chapter, 1..=20 pages as vector SVG or compact PDF) or `export_test_print` (2-page reading spread or 1-sheet physical sample) before compiling the full volume.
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
    /// Optional chapter `node_id` for EPUB test prints (defaults to the first chapter in the volume).
    #[serde(default)]
    node_id: Option<NodeId>,
    /// 1-based starting page to sample (default: `1`).
    #[serde(default = "default_one_usize")]
    #[schemars(range(min = 1))]
    page: usize,
    /// If `true`, impose a 1-sheet physical sample using the volume's imposition settings; if `false`, emit a 2-page reading spread.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BookshelfAction {
    #[default]
    List,
    Save,
    Open,
    Delete,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BookshelfMcpArgs {
    #[serde(default)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum LocalAssetsAction {
    #[default]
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
    #[serde(default)]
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
    active_bookshelf_id: Option<String>,
    /// Cached HTTP file-store token `(fnv1a_hash, byte_len, token)` for the active PDF project's
    /// immutable source bytes so repeated `compile_book` calls do not duplicate large PDFs on disk.
    cached_source_pdf_token: Option<(u64, usize, String)>,
    #[cfg(test)]
    bookshelf_root_override: Option<std::path::PathBuf>,
}

impl McpServer {
    pub fn new() -> Self {
        Self::new_with_verbose(env_verbose_enabled())
    }

    pub fn new_with_verbose(verbose: bool) -> Self {
        let mut session = QuireSession::new();
        session.set_verbose_logging(verbose);
        let _ = load_default_fonts(&mut session);
        Self {
            session,
            active_bookshelf_id: None,
            cached_source_pdf_token: None,
            #[cfg(test)]
            bookshelf_root_override: None,
        }
    }

    fn resolve_bookshelf_root(&self) -> std::path::PathBuf {
        #[cfg(test)]
        if let Some(ref root) = self.bookshelf_root_override {
            return root.clone();
        }
        bookshelf_root()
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
                        let se = SessionError::InvalidInput(
                            "invalid 'arguments': expected JSON object".into(),
                        )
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
                let _ = load_local_craft_assets(&mut self.session);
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
            "set_typography" => {
                let (volume_id, patch) = if args.get("patch").is_some() {
                    let parsed: SetTypographyMcpArgs = parse_args(args)?;
                    (
                        parsed.volume_id.unwrap_or_else(default_volume_id),
                        parsed.patch.unwrap_or_default(),
                    )
                } else {
                    parse_flat_volume_patch::<TypographyPatch>(args, "typography")?
                };
                match self.session.execute(CoreCommand::SetTypography(Box::new(
                    SetTypographyArgs { volume_id, patch },
                )))? {
                    CoreOutput::VolumeSettings(updated) => to_json(*updated),
                    _ => unreachable!(),
                }
            }
            "set_imposition" => {
                let (volume_id, patch) = if args.get("patch").is_some() {
                    let parsed: SetImpositionMcpArgs = parse_args(args)?;
                    (
                        parsed.volume_id.unwrap_or_else(default_volume_id),
                        parsed.patch.unwrap_or_default(),
                    )
                } else {
                    parse_flat_volume_patch::<ImpositionPatch>(args, "imposition")?
                };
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
                            let (token, _) = ctx.files.put(&fname, "application/pdf", bytes)?;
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
                                let (token, _) =
                                    ctx.files.put(&fname, "image/svg+xml", svg.as_bytes())?;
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
                                        && ctx.files.touch(tok))
                                    .then(|| tok.clone())
                                },
                            );
                            if let Some(tok) = reused {
                                tok
                            } else {
                                let fname = self.volume_download_slug(volume_id, "source.pdf");
                                let (tok, _) = ctx.files.put(&fname, "application/pdf", pdf)?;
                                self.cached_source_pdf_token = Some((hash, pdf.len(), tok.clone()));
                                tok
                            }
                        } else {
                            let fname = self.volume_download_slug(volume_id, "reading-a5.pdf");
                            let (tok, _) = ctx.files.put(&fname, "application/pdf", pdf)?;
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
                            let (token, _) =
                                ctx.files.put(&fname, "application/zip", &zip_bytes)?;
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
                            let (token, _) =
                                ctx.files
                                    .put(&fname, "application/pdf", &imposed.pdf_bytes)?;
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
                        "test-spread.pdf"
                    };
                    let fname = self.volume_download_slug(volume_id, suffix);
                    let (token, _) = ctx.files.put(&fname, "application/pdf", &pdf_bytes)?;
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
                    let (token, _) = ctx.files.put(&cal_name, "application/pdf", &pdf)?;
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
                            let (token, _) =
                                ctx.files.put(&fname, "application/octet-stream", &bytes)?;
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
                        let _ = load_local_craft_assets(&mut self.session);
                        to_json(report)
                    }
                }
            }
            "bookshelf" => {
                let parsed: BookshelfMcpArgs = parse_args(args)?;
                let root = self.resolve_bookshelf_root();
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
                        let entries = list_bookshelf_in(&root);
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
                        let entry = save_to_bookshelf_in(
                            &root,
                            &mut self.session,
                            effective_id,
                            parsed.label.as_deref(),
                        )?;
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
                        let report = open_from_bookshelf_in(
                            &root,
                            &mut self.session,
                            project_id,
                            parsed.checkpoint.as_deref(),
                        )?;
                        self.active_bookshelf_id = Some(project_id.to_string());
                        self.cached_source_pdf_token = None;
                        let _ = load_local_craft_assets(&mut self.session);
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
                        let deleted = delete_from_bookshelf_in(&root, project_id)?;
                        if deleted && self.active_bookshelf_id.as_deref() == Some(project_id) {
                            self.active_bookshelf_id = None;
                        }
                        Ok(json!({ "project_id": project_id, "deleted": deleted }))
                    }
                }
            }
            "local_assets" => {
                let parsed: LocalAssetsMcpArgs = parse_args(args)?;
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
                        let listing = list_local_assets();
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
                        let (saved, stored_name, faces) = if http_ctx.is_some() {
                            let (filename, bytes) = resolve_input_bytes(
                                parsed.path.as_deref(),
                                parsed.upload_id.as_deref(),
                                parsed.base64_data.as_deref(),
                                parsed.filename.as_deref(),
                                http_ctx,
                                "font.ttf",
                            )?;
                            let (dst_path, faces) = install_local_font_bytes(
                                &mut self.session,
                                &filename,
                                bytes,
                                overwrite,
                            )?;
                            let stored = Path::new(&dst_path)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(String::from);
                            (None, stored, faces)
                        } else {
                            let path_str = parsed.path.as_deref().ok_or_else(|| {
                                McpToolError::invalid_input("missing required string field 'path'")
                            })?;
                            let (saved, faces) = install_local_font(
                                &mut self.session,
                                Path::new(path_str),
                                overwrite,
                            )?;
                            let stored = Path::new(&saved)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(String::from);
                            (Some(saved), stored, faces)
                        };
                        Ok(json!({
                            "saved_path": saved,
                            "filename": stored_name,
                            "faces_added": faces,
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
                        let saved = if http_ctx.is_some() {
                            let (filename, bytes) = resolve_input_bytes(
                                parsed.path.as_deref(),
                                parsed.upload_id.as_deref(),
                                parsed.base64_data.as_deref(),
                                parsed.filename.as_deref(),
                                http_ctx,
                                "asset.png",
                            )?;
                            let _ = install_local_craft_asset_bytes(
                                &mut self.session,
                                category,
                                asset_id,
                                &filename,
                                bytes,
                                overwrite,
                            )?;
                            None
                        } else {
                            let path_str = parsed.path.as_deref().ok_or_else(|| {
                                McpToolError::invalid_input("missing required string field 'path'")
                            })?;
                            Some(install_local_craft_asset(
                                &mut self.session,
                                category,
                                asset_id,
                                Path::new(path_str),
                                overwrite,
                            )?)
                        };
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
                        let removed = remove_local_asset(category, asset_id)?;
                        if removed && category == "fonts" {
                            let _ = reload_session_fonts(&mut self.session);
                        } else if matches!(category, "initials" | "ornaments" | "pages") {
                            let _ = self
                                .session
                                .remove_custom_asset(&AssetId(asset_id.to_string()));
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

fn parse_args<T: serde::de::DeserializeOwned>(args: &Value) -> Result<T, McpToolError> {
    serde_json::from_value(args.clone()).map_err(|e| McpToolError::invalid_input(e.to_string()))
}

/// Parses legacy flat `{ "volume_id"?: 1, ...patch_fields }` when `"patch"` is omitted,
/// accepting `volume_id: null` as the default volume `1` and rejecting any unknown patch key.
fn parse_flat_volume_patch<P: serde::de::DeserializeOwned>(
    args: &Value,
    label: &str,
) -> Result<(u32, P), McpToolError> {
    let mut obj = args
        .as_object()
        .cloned()
        .ok_or_else(|| McpToolError::invalid_input("arguments must be a JSON object"))?;
    let volume_id = match obj.remove("volume_id") {
        None | Some(Value::Null) => default_volume_id(),
        Some(v) => serde_json::from_value::<u32>(v)
            .map_err(|e| McpToolError::invalid_input(format!("invalid 'volume_id': {e}")))?,
    };
    let patch: P = serde_json::from_value(Value::Object(obj))
        .map_err(|e| McpToolError::invalid_input(format!("invalid {label} patch: {e}")))?;
    Ok((volume_id, patch))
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
        let (entry, bytes) = ctx.files.read_bytes(upload_id)?;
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
/// - Collapses tagged-object `oneOf` unions (e.g. `DropCapStyle`) into one flat object schema
///   with discriminator `enum`.
/// - Unwraps 2-branch nullable `anyOf: [T, { type: "null" }]` into `type: [t, "null"]`.
/// - Rewrites `patternProperties` + `additionalProperties: false` (from `BTreeMap<NodeId, V>`)
///   into plain `additionalProperties: V`.
fn normalize_mcp_schema(val: &mut Value) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                normalize_mcp_schema(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                normalize_mcp_schema(v);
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
                } else if let Some(merged) = try_flatten_tagged_object_one_of(&variants) {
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
                if let Some(Value::Object(mut inner)) = inner_opt
                    && let Some(Value::String(ty)) = inner.get("type").cloned()
                {
                    map.remove("anyOf");
                    inner.insert(
                        "type".to_string(),
                        Value::Array(vec![Value::String(ty), Value::String("null".into())]),
                    );
                    for (k, v) in inner {
                        if matches!(k.as_str(), "description" | "default") && map.contains_key(&k) {
                            continue;
                        }
                        map.insert(k, v);
                    }
                }
            }

            // 4. Rewrite single-entry `patternProperties` + `additionalProperties: false`
            //    (generated for `BTreeMap<NodeId, V>`) into plain `additionalProperties: V`.
            if map.get("additionalProperties") == Some(&Value::Bool(false))
                && let Some(Value::Object(pp)) = map.get("patternProperties")
                && pp.len() == 1
                && let Some(val_schema) = pp.values().next().cloned()
            {
                map.remove("patternProperties");
                map.insert("additionalProperties".to_string(), val_schema);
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

fn schema_for_tool<T: JsonSchema>() -> Value {
    let mut settings = schemars::generate::SchemaSettings::draft07();
    settings.inline_subschemas = true;
    settings.meta_schema = None;
    let generator = schemars::SchemaGenerator::new(settings);
    let schema = generator.into_root_schema_for::<T>();
    let mut val = serde_json::to_value(schema).expect("schemars tool schema serialization");
    normalize_mcp_schema(&mut val);
    if let Some(obj) = val.as_object_mut() {
        obj.remove("title");
        obj.remove("definitions");
        obj.entry("properties".to_string())
            .or_insert_with(|| json!({}));
    }
    val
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
            "Read numbered blocks (paragraphs, headings, tables, images, scene breaks) of a literary node for inspection and targeted editing.",
        ),
        tool_def::<EditTextMcpArgs>(
            "edit_text",
            "Edit a block, delete one or multiple boilerplate blocks (`delete_block`/`delete_blocks`), run find/replace (`dry_run`, `include_titles`, `whole_word`), or run craft smart-typography cleanup (`dry_run: true` previews; `rules` limits the pass to some rules). Reports carry true totals (`replacements`, or `substitutions` plus `by_rule`), `by_node` counts in reading order, and `samples`: changed blocks with every change in context (`segments`, `count`, `rules`). Page samples per chapter with `samples: { node_id, offset, limit }`; `samples_total` is how many the window selects from.",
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
            "Generate a fast 2-page reading spread or 1-sheet physically imposed test print PDF to check paper grain, font size, margins, and registration before printing a full book.",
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
            "List, install, or remove persistent local fonts, woodcut initials, ornaments, and custom full-page artwork in the local Quire asset library. Saved initials, ornaments, and pages load automatically into new projects by `asset_id`. Over HTTP use `upload_id` or `base64_data` (+ `filename`); host `path` is stdio-only.",
        ),
        tool_def::<GetTracesArgs>(
            "get_traces",
            "Export a privacy-safe diagnostic trace bundle (Quire version, target, loaded fonts, project counts/settings, and recent operation timings & error cause chains — zero book text or file paths) for debugging and bug reports.",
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

    #[test]
    fn mcp_live_schemars_tool_definitions_are_flat_wired_and_accept_advertised_nulls() {
        let mut srv = McpServer::new_with_verbose(false);
        let resp = srv
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, None)
            .expect("tools/list response");
        let tools = resp["result"]["tools"].as_array().expect("tools array");
        assert_eq!(tools.len(), 26, "expected 26 unified MCP tools");

        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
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
                "set_memory_profile" => {
                    null_args.insert("profile".into(), json!("balanced"));
                }
                "project_archive" => {
                    null_args.insert("action".into(), json!("save"));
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
                        && !err.message.contains("unexpected argument")
                        && !err.message.contains("unknown field"),
                    "tool '{name}' rejected schema-advertised null optional property: {}",
                    err.message
                );
            }
        }
        files.cleanup();
    }

    #[test]
    fn mcp_strict_arg_validation_batch_rejection_and_http_path_guards() {
        let mut srv = McpServer::new_with_verbose(false);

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
        assert!(
            bad_type["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("invalid type")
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
        assert!(
            vol0["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(">= 1")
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

        // A1c-1-02: `set_physical_splits` in default explicit mode with `node_ids` returns a clear hint.
        let split_hint = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"set_physical_splits","arguments":{"node_ids":[1,2]}}}"#,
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
                    blocks: vec![Block::Paragraph(vec![Inline::Text(
                        "Opening paragraph for test print.".into(),
                    )])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2".into(),
                    blocks: vec![Block::Paragraph(vec![Inline::Text(
                        "Second chapter body.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();

        let mut srv = McpServer::new_with_verbose(false);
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

        let work = Work {
            metadata: WorkMetadata {
                title: "Different Book Title".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::Paragraph(vec![Inline::Text(
                    "Alpha paragraph text.".into(),
                )])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let archive = export_project_archive(&Project::from_work(work)).unwrap();

        let mut s1 = McpServer::new_with_verbose(false);
        s1.bookshelf_root_override = Some(tmp.clone());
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
        let mut s2 = McpServer::new_with_verbose(false);
        s2.bookshelf_root_override = Some(tmp.clone());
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

    #[test]
    fn mcp_import_pdf_guards_epub_tools_imposes_and_persists_to_bookshelf() {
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

        let tmp = std::env::temp_dir().join(format!("quire-mcp-pdf-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        // Reuse the calibration PDF generator as a clean 2-page real PDF input.
        let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
            &quire_core::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let b64 = encode_base64(&pdf_bytes);

        let mut srv = McpServer::new_with_verbose(false);
        srv.bookshelf_root_override = Some(tmp.clone());

        // Fake .pdf without %PDF- magic is rejected cleanly.
        let bad = srv.dispatch_tool(
            "import_source",
            &json!({ "base64_data": encode_base64(b"not a pdf"), "filename": "bad.pdf" }),
            None,
        );
        assert!(bad.is_err());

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

        let mut srv2 = McpServer::new_with_verbose(false);
        srv2.bookshelf_root_override = Some(tmp.clone());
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
        let mut srv3 = McpServer::new_with_verbose(false);
        srv3.bookshelf_root_override = Some(tmp.clone());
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
}
