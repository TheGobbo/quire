mod args;
mod io;
mod schema;
#[cfg(test)]
mod tests;
mod tools;
mod validate;

use std::any::Any;
use std::collections::HashSet;
use std::env;
use std::io::{BufRead, Write};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use quire_core::command::{CoreCommand, CoreOutput};
use quire_core::error::{
    ErrorCode, ErrorReason, MarkupErrorDetail, OversizeErrorDetails, RangeViolation, RoomShortfall,
    SessionError, StructuredError,
};
use quire_core::model::QUIRE_VERSION;
use quire_core::session::QuireSession;
use quire_core::typeset::{FontAdmissionErrorCode, project_needs_cjk_fonts};

use crate::bookshelf::ActiveBook;
use crate::files::FileStore;
use crate::host::{HostOpError, HostServices};

use self::schema::tool_definitions;
pub(crate) use self::validate::parse_validated_json;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum McpTransport {
    Stdio,
    Http,
}

impl McpTransport {
    pub(super) fn from_http_ctx(http_ctx: Option<&HttpContext>) -> Self {
        if http_ctx.is_some() {
            Self::Http
        } else {
            Self::Stdio
        }
    }
}

const MCP_WORKFLOW_CORE: &str = "\
Quire is a local-first bookbinding engine: it turns manuscripts (EPUB, DOCX, HTML, Markdown, text, or pre-typeset PDF) into imposed signature PDFs.

Workflow:
1. Open: `import_source`, `import_manuscripts`, `load_project_archive`, or `open_from_bookshelf`. Extend with `append_manuscript`.
2. Inspect: `inspect_structure`, `get_volume_settings`. PDF projects (`source_kind: 'pdf'`) skip to step 5.
3. Structure: `group_nodes`, `ungroup_node`, `update_node`, `merge_with_previous`, `split_chapter`, `set_explicit_splits`, `auto_split_books`.
4. Text and art: `read_chapter`, `edit_block`, `delete_blocks`, `replace_text`, `smart_typography`, `inspect_images`, `configure_image`, `set_image_dpi_caps`, `replace_book_asset`, `undo`, `redo`.
5. Style and output: `set_typography`, `set_imposition`, `reset_settings`, `preview_chapter`, `compile_book`, `nudge_trailing_pages`, `impose_pdf`, `export_test_print`, `export_manuscript`, `export_preset`, `apply_preset`.
6. Keep: `save_project_archive`, `save_to_bookshelf`.

Previews: parameter-only changes take `dry_run: true` (plus `expected_state_version` on apply). Byte-carrying changes stage first: `stage_replace_manuscript` / `stage_asset_batch`, then `apply_replace_manuscript` / `apply_asset_batch`, or `discard_staged`.

Printing: `compile_book` and full-volume `impose_pdf` accept `proof: true` for previews with image placeholders. Replace or hide oversized images before final export. Use a full imposed proof to inspect pages hidden by creep or back offsets. Signature PDFs and ZIPs are always final.

For `edit_block`, `delete_blocks`, and `split_chapter`, pass `state_version` from `read_chapter` as `expected_state_version`. Any project change can advance this version. On `stale_preview`, read the chapter again and verify the target blocks before retrying.
`split_chapter` turns each heading or short paragraph into a new chapter's title and each scene break into an untitled chapter's start; a title at block 0 renames the chapter. With `keep_blocks: true`, each block stays as the first text of an untitled chapter.
For `undo` and `redo`, check `undo_scope` or `redo_scope` in `inspect_structure` and pass its `state_version` as `expected_state_version`. On `stale_preview`, inspect history again.

For local asset changes, pass `library.library_revision` from `list_local_assets` as `expected_library_revision` to guard the affected names across native hosts. On `local_asset_library_changed`, list again and confirm the new contents before retrying.

Text markup (`format: 'markup'` on `read_chapter` and `edit_block`): `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`.

Tool inputs reject unknown fields and wrong types.";

const MCP_IO_STDIO: &str = "\n\nTransport (stdio): pass file inputs via local `path` or `base64_data` (+ optional `filename`); write file outputs to local `output_path` (required on export-only tools).";

const MCP_IO_HTTP: &str = "\n\nTransport (HTTP): host filesystem paths are disabled. Pass file inputs via `upload_id` (from `POST /api/upload`) or `base64_data` (+ optional `filename`); exported and compiled files return `download_url` (or `page_download_urls`).";

pub(super) fn mcp_instructions(transport: McpTransport) -> String {
    let suffix = match transport {
        McpTransport::Stdio => MCP_IO_STDIO,
        McpTransport::Http => MCP_IO_HTTP,
    };
    format!("{MCP_WORKFLOW_CORE}{suffix}")
}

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

/// Structured MCP error payload serialized into `_meta.quire_error`.
/// Carries every `quire_core::error::StructuredError` field while widening `code` to the CLI-layer
/// codes (`"io_error"` and `"internal"`) that do not belong in the core.
#[derive(Debug, Serialize)]
pub(crate) struct McpStructuredError {
    pub code: &'static str,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversize: Option<OversizeErrorDetails>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ErrorReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<RangeViolation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<MarkupErrorDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<RoomShortfall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_admission_code: Option<FontAdmissionErrorCode>,
}

/// Tool failure reported to the MCP client. The structured error is not optional, so every
/// `tools/call` error result carries `_meta.quire_error`.
#[derive(Debug)]
struct McpToolError {
    structured: Box<McpStructuredError>,
}

impl McpToolError {
    fn from_session(err: SessionError) -> Self {
        Self::from_structured(err.to_structured())
    }

    fn from_structured(se: StructuredError) -> Self {
        Self {
            structured: Box::new(McpStructuredError {
                code: se.code.as_str(),
                message: se.message,
                causes: se.causes,
                oversize: se.oversize,
                reason: se.reason,
                range: se.range,
                limit: se.limit,
                volume_id: se.volume_id,
                page: se.page,
                markup: se.markup,
                room: se.room,
                font_admission_code: None,
            }),
        }
    }

    fn plain(code: &'static str, message: String) -> Self {
        Self {
            structured: Box::new(McpStructuredError {
                code,
                message,
                causes: Vec::new(),
                oversize: None,
                reason: None,
                range: None,
                limit: None,
                volume_id: None,
                page: None,
                markup: None,
                room: None,
                font_admission_code: None,
            }),
        }
    }

    fn invalid_input(msg: impl Into<String>) -> Self {
        Self::plain(ErrorCode::InvalidInput.as_str(), msg.into())
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self::plain(ErrorCode::AssetExists.as_str(), msg.into())
    }

    fn io_error(msg: impl Into<String>) -> Self {
        Self::plain("io_error", msg.into())
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self::plain("internal", msg.into())
    }

    #[cfg(test)]
    fn contains(&self, pat: &str) -> bool {
        self.structured.message.contains(pat)
    }
}

impl From<SessionError> for McpToolError {
    fn from(err: SessionError) -> Self {
        Self::from_session(err)
    }
}

impl From<HostOpError> for McpToolError {
    fn from(err: HostOpError) -> Self {
        match err {
            HostOpError::InvalidInput(message) => Self::invalid_input(message),
            HostOpError::FontAdmission {
                message,
                admission_code,
            } => {
                let mut tool_err = Self::invalid_input(message);
                tool_err.structured.font_admission_code = Some(admission_code);
                tool_err
            }
            HostOpError::Session(se) => Self::from_structured(*se),
            HostOpError::AssetLibraryChanged => {
                Self::plain("local_asset_library_changed", err.message().into())
            }
            HostOpError::BookshelfChanged => Self::plain("bookshelf_changed", err.message().into()),
            HostOpError::Conflict(message) => Self::conflict(message),
            HostOpError::Io(message) => Self::io_error(message),
            HostOpError::RecoveryRequired(message) => Self::plain("recovery_required", message),
            HostOpError::Busy(message) => Self::plain("server_busy", message),
        }
    }
}

/// Replaces internal core operation names inside `UnsupportedForPdf` errors with the actual MCP
/// tool name (preserving parameter-qualified names like `structure_policy` and
/// `export_test_print with node_id`).
fn rewrite_unsupported_for_pdf_tool_name(err: &mut McpToolError, tool_name: &str) {
    if err.structured.code != ErrorCode::UnsupportedForPdf.as_str() {
        return;
    }
    const PREFIX: &str = "operation '";
    const SUFFIX: &str = "' is only available for manuscript projects";
    if let Some(rest) = err.structured.message.strip_prefix(PREFIX)
        && let Some(end) = rest.find(SUFFIX)
    {
        let core_op = &rest[..end];
        if core_op != tool_name
            && core_op != "structure_policy"
            && !core_op.starts_with(&format!("{tool_name} "))
        {
            let tail = &rest[end..];
            err.structured.message = format!("{PREFIX}{tool_name}{tail}");
        }
    }
}

/// Optional HTTP transport context allowing upload/download via opaque tokens without exposing
/// host filesystem paths over HTTP.
#[derive(Clone)]
pub struct HttpContext {
    pub base_url: String,
    pub session_id: String,
    pub files: Arc<FileStore>,
    /// When `true` (`X-Quire-Skip-File-Output: 1`), `compile_book` skips copying compiled/source
    /// PDF bytes into `FileStore` on disk when the caller only needs diagnostics.
    pub skip_file_output: bool,
}

/// Last session revisions changed by shared library sync. Keep both so a later
/// unrelated install cannot hide an earlier book edit in overlapping responses.
#[derive(Default, Clone, Copy)]
pub(crate) struct LibraryUpdates {
    pub revision: u64,
    pub book_revision: u64,
}

/// Headless MCP Server wrapping a single `QuireSession` command bus.
/// Shared identically by stdio (`quire mcp`) and Streamable HTTP (`quire serve`, isolated per session).
pub struct McpServer {
    pub session: QuireSession,
    host: Arc<HostServices>,
    verbose: bool,
    synced_font_rev: u64,
    /// Retry an oversized shared library only when it or the book has changed.
    deferred_font_sync: Option<(u64, u64)>,
    synced_craft_rev: u64,
    pub(crate) library_updates: LibraryUpdates,
    /// Craft asset IDs injected into `self.session` from the shared local library (as opposed to
    /// archive-embedded custom assets belonging to the open book). Only these IDs may be updated
    /// or removed when syncing sibling sessions' library mutations.
    library_craft_ids: HashSet<String>,
    active_bookshelf: Option<ActiveBook>,
    /// Cached HTTP file-store token `(byte_len, token)` for the active PDF project's source
    /// bytes so repeated `compile_book` calls do not duplicate large PDFs on disk. The bytes
    /// never change within a project, so every tool that replaces the project clears this.
    cached_source_pdf_token: Option<(usize, String)>,
    /// Whether this session has attached the lazy CJK system font tier.
    cjk_fonts_loaded: bool,
    /// Last revision whose text and script settings require no lazy CJK system fonts.
    cjk_checked_state_version: Option<u64>,
}

/// Parses JSON bytes into a [`serde_json::Value`] while rejecting duplicate keys in any object.
/// Ensures Native MCP and HTTP JSON-RPC parsing match WASM's direct struct deserialization
/// (`L4` parity).
pub(crate) fn parse_json_value_strict(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    struct StrictValue(Value);

    impl<'de> serde::Deserialize<'de> for StrictValue {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct StrictVisitor;

            impl<'de> serde::de::Visitor<'de> for StrictVisitor {
                type Value = Value;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("valid JSON without duplicate object keys")
                }

                fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                    Ok(Value::Bool(v))
                }

                fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                    Ok(Value::Number(v.into()))
                }

                fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                    Ok(Value::Number(v.into()))
                }

                fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
                    serde_json::Number::from_f64(v)
                        .map(Value::Number)
                        .ok_or_else(|| serde::de::Error::custom("non-finite JSON number"))
                }

                fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                    Ok(Value::String(v.to_owned()))
                }

                fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                    Ok(Value::String(v))
                }

                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(Value::Null)
                }

                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(Value::Null)
                }

                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut out = Vec::new();
                    while let Some(StrictValue(elem)) = seq.next_element()? {
                        out.push(elem);
                    }
                    Ok(Value::Array(out))
                }

                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut out = serde_json::Map::new();
                    while let Some(key) = map.next_key::<String>()? {
                        if out.contains_key(&key) {
                            return Err(serde::de::Error::custom(format!(
                                "duplicate field `{key}`"
                            )));
                        }
                        let StrictValue(val) = map.next_value()?;
                        out.insert(key, val);
                    }
                    Ok(Value::Object(out))
                }
            }

            deserializer.deserialize_any(StrictVisitor).map(StrictValue)
        }
    }

    serde_json::from_slice::<StrictValue>(bytes).map(|StrictValue(v)| v)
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
            verbose,
            synced_font_rev,
            deferred_font_sync: None,
            synced_craft_rev,
            library_updates: LibraryUpdates::default(),
            library_craft_ids: HashSet::new(),
            active_bookshelf: None,
            cached_source_pdf_token: None,
            cjk_fonts_loaded: false,
            cjk_checked_state_version: None,
        }
    }

    /// Closes the active book project while preserving session-level fonts and settings.
    pub(crate) fn close_project(&mut self) -> Result<(), SessionError> {
        match self.session.execute(CoreCommand::CloseProject)? {
            CoreOutput::Closed => {
                self.library_craft_ids.clear();
                self.active_bookshelf = None;
                self.cached_source_pdf_token = None;
                self.cjk_checked_state_version = None;
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// Attaches the lazy CJK system font tier if the active project uses CJK language/scripts,
    /// `force_cjk` is set for an incoming CJK patch/preset, or a referenced font family is not yet
    /// loaded in this session. Returns `true` when new CJK font faces were added to `self.session`.
    pub(super) fn ensure_cjk_fonts_if_needed(
        &mut self,
        extra_families: &[&str],
        force_cjk: bool,
    ) -> bool {
        if self.cjk_fonts_loaded {
            return false;
        }
        let Ok(project) = self.session.project() else {
            return false;
        };
        if project.is_pdf() {
            return false;
        }

        if force_cjk {
            let added = self.host.assets().load_cjk_fonts_into(&mut self.session);
            self.cjk_fonts_loaded = true;
            return added > 0;
        }

        let loaded_families = self.session.font_families();
        let needs_extra = extra_families.iter().any(|fam| {
            let trimmed = fam.trim();
            !trimmed.is_empty()
                && !loaded_families
                    .iter()
                    .any(|loaded| loaded.eq_ignore_ascii_case(trimmed))
        });
        if needs_extra {
            let added = self.host.assets().load_cjk_fonts_into(&mut self.session);
            self.cjk_fonts_loaded = true;
            return added > 0;
        }

        let state_ver = self.session.state_version();
        let needs_unloaded_project_font = project.referenced_font_families().iter().any(|fam| {
            !loaded_families
                .iter()
                .any(|loaded| loaded.eq_ignore_ascii_case(fam))
        });
        let needs_cjk = needs_unloaded_project_font
            || (self.cjk_checked_state_version != Some(state_ver)
                && project_needs_cjk_fonts(project));
        self.cjk_checked_state_version = Some(state_ver);
        if needs_cjk {
            let added = self.host.assets().load_cjk_fonts_into(&mut self.session);
            self.cjk_fonts_loaded = true;
            return added > 0;
        }
        false
    }

    /// History restores text already checked at open or commit. Font reloads leave
    /// text intact. Both can make a previously selected family unavailable.
    fn recheck_project_font_families(&mut self) {
        if !self.cjk_fonts_loaded {
            self.cjk_checked_state_version = Some(self.session.state_version());
            self.ensure_cjk_fonts_if_needed(&[], false);
        }
    }

    /// Rebuilds the session cleanly after a caught stdio tool panic so torn project state is
    /// never left alive.
    fn reset_after_panic(&mut self) {
        *self = Self::with_host(Arc::clone(&self.host), self.verbose);
    }

    /// Synchronizes this session's fonts and local craft assets with any installations, overwrites,
    /// or removals performed by any session using the same local library.
    pub fn sync_library(&mut self) {
        let assets = self.host.assets();
        let before = self.session.state_version();
        let mut book_changed = false;
        let latest_font_rev = assets.sync_from_disk();
        if self.synced_font_rev != latest_font_rev
            && self.deferred_font_sync != Some((latest_font_rev, before))
        {
            let fonts = self.session.archive_font_key();
            match assets.reload_fonts_into_with_cjk(&mut self.session, self.cjk_fonts_loaded) {
                Ok(rev) => {
                    self.synced_font_rev = rev;
                    self.deferred_font_sync = None;
                    self.recheck_project_font_families();
                }
                Err(HostOpError::Session(err))
                    if err.reason == Some(ErrorReason::ArchiveSizeLimit) =>
                {
                    self.deferred_font_sync = Some((latest_font_rev, self.session.state_version()));
                }
                Err(_) => {}
            }
            book_changed = fonts != self.session.archive_font_key();
        }
        let assets = self.host.assets();
        let latest_craft_rev = assets.craft_revision();
        if self.synced_craft_rev != latest_craft_rev {
            let (rev, changed) = assets.sync_craft_assets_into(
                &mut self.session,
                &mut self.library_craft_ids,
                self.synced_craft_rev,
            );
            self.synced_craft_rev = rev;
            book_changed |= changed;
        }
        let revision = self.session.state_version();
        if revision != before {
            self.library_updates.revision = revision;
            if book_changed {
                self.library_updates.book_revision = revision;
            }
        }
    }

    /// Processes a single JSON-RPC 2.0 request string. Returns `None` for notifications.
    pub fn handle_message(&mut self, raw: &str, http_ctx: Option<&HttpContext>) -> Option<Value> {
        let req: Value = match parse_json_value_strict(raw.as_bytes()) {
            Ok(v) => v,
            Err(e) => {
                return Some(json_rpc_error(
                    Value::Null,
                    -32700,
                    ErrorCode::InvalidInput.as_str(),
                    &format!("parse error: {e}"),
                ));
            }
        };
        self.handle_parsed_value(req, http_ctx)
    }

    /// Processes an already-parsed JSON-RPC 2.0 request `Value` (avoiding double parsing over HTTP).
    /// Returns `None` for notifications.
    ///
    /// Over HTTP (`http_ctx.is_some()`), tool panics are NOT swallowed here so they unwind into
    /// the HTTP session wrapper, which poisons and evicts the session and revokes its tokens.
    /// Over stdio (`http_ctx.is_none()`), panics are caught so the stdio process survives, and
    /// `self` is immediately rebuilt cleanly so torn project state is never left alive.
    pub fn handle_parsed_value(
        &mut self,
        mut req: Value,
        http_ctx: Option<&HttpContext>,
    ) -> Option<Value> {
        let Some(req_obj) = req.as_object_mut() else {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                ErrorCode::InvalidInput.as_str(),
                "invalid request: expected a single JSON-RPC object (batch arrays are not supported)",
            ));
        };

        let id = req_obj.remove("id");
        let Some(method) = req_obj.remove("method").and_then(|v| match v {
            Value::String(s) => Some(s),
            _ => None,
        }) else {
            return id.map(|i| {
                json_rpc_error(
                    i,
                    -32600,
                    ErrorCode::InvalidInput.as_str(),
                    "invalid request: missing method",
                )
            });
        };
        let mut params = req_obj.remove("params").unwrap_or(Value::Null);

        let id = id?;

        let transport = McpTransport::from_http_ctx(http_ctx);
        match method.as_str() {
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
                    "instructions": mcp_instructions(transport)
                }),
            )),
            "ping" => Some(json_rpc_ok(id, json!({}))),
            "tools/list" => Some(json_rpc_ok(
                id,
                json!({ "tools": tool_definitions(transport) }),
            )),
            "tools/call" => {
                let Some(params_obj) = params.as_object_mut() else {
                    return Some(json_rpc_error(
                        id,
                        -32602,
                        ErrorCode::InvalidInput.as_str(),
                        "invalid params: expected JSON object with string field 'name'",
                    ));
                };
                let Some(name) = params_obj.remove("name").and_then(|v| match v {
                    Value::String(s) => Some(s),
                    _ => None,
                }) else {
                    return Some(json_rpc_error(
                        id,
                        -32602,
                        ErrorCode::InvalidInput.as_str(),
                        "invalid params: missing required string field 'name'",
                    ));
                };
                let args = match params_obj.remove("arguments") {
                    None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
                    Some(v) if v.is_object() => v,
                    Some(_) => {
                        let err = McpToolError::invalid_input("arguments must be a JSON object");
                        return Some(json_rpc_ok(id, tool_error_result(&err)));
                    }
                };
                if http_ctx.is_some() {
                    match self.dispatch_tool(&name, &args, http_ctx) {
                        Ok(payload) => Some(tool_ok_result(id, &payload)),
                        Err(err) => Some(json_rpc_ok(id, tool_error_result(&err))),
                    }
                } else {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.dispatch_tool(&name, &args, None)
                    }));
                    match outcome {
                        Ok(Ok(payload)) => Some(tool_ok_result(id, &payload)),
                        Ok(Err(err)) => Some(json_rpc_ok(id, tool_error_result(&err))),
                        Err(panic_payload) => {
                            self.reset_after_panic();
                            let detail = panic_payload_message(&*panic_payload);
                            Some(json_rpc_error(
                                id,
                                -32603,
                                "internal",
                                &format!("internal error during '{name}': {detail}"),
                            ))
                        }
                    }
                }
            }
            other => Some(json_rpc_error(
                id,
                -32601,
                ErrorCode::InvalidInput.as_str(),
                &format!("method not found: {other}"),
            )),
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
    {
        let shutdown_host = Arc::clone(&server.host);
        let _ = ctrlc::set_handler(move || {
            shutdown_host.abandon_font_quarantine_on_shutdown();
            std::process::exit(0);
        });
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut out = stdout.lock();
    let mut buf = Vec::new();
    /// Upper bound on a single newline-delimited JSON-RPC frame over stdio (64 MiB).
    /// Large inputs on stdio belong in local `path` rather than inline `base64_data`.
    const MAX_STDIO_LINE_BYTES: usize = 64 * 1024 * 1024;

    loop {
        buf.clear();
        let (n, overflowed) = read_bounded_line(&mut reader, &mut buf, MAX_STDIO_LINE_BYTES)
            .map_err(|e| format!("stdin read: {e}"))?;
        if n == 0 {
            break;
        }
        let reply = if overflowed {
            Some(json_rpc_error(
                Value::Null,
                -32600,
                ErrorCode::InvalidInput.as_str(),
                "invalid request: JSON-RPC line exceeds 64 MiB limit; pass large files via 'path'",
            ))
        } else {
            match std::str::from_utf8(&buf) {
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
                    ErrorCode::InvalidInput.as_str(),
                    "parse error: invalid UTF-8 input",
                )),
            }
        };
        if let Some(reply) = reply {
            let encoded = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
            writeln!(out, "{encoded}").map_err(|e| format!("stdout write: {e}"))?;
            out.flush().map_err(|e| format!("stdout flush: {e}"))?;
        }
    }
    server.host.abandon_font_quarantine_on_shutdown();
    Ok(())
}

/// Reads up to `max_bytes` of a single newline-delimited line into `out`. If the incoming line
/// exceeds `max_bytes`, drains the remainder through the terminating `\n` (or EOF) without
/// growing `out` and reports `(total_read, true)`.
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<(usize, bool)> {
    let mut total = 0usize;
    let mut overflowed = false;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            return Ok((total, overflowed));
        }
        let newline_pos = avail.iter().position(|&b| b == b'\n');
        let take = newline_pos.map_or(avail.len(), |idx| idx + 1);
        if !overflowed {
            if out.len().saturating_add(take) <= max_bytes {
                out.extend_from_slice(&avail[..take]);
            } else {
                overflowed = true;
                out.clear();
            }
        }
        reader.consume(take);
        total = total.saturating_add(take);
        if newline_pos.is_some() {
            return Ok((total, overflowed));
        }
    }
}

pub(crate) fn panic_payload_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unexpected internal error")
        .to_string()
}

fn to_json<T: serde::Serialize>(val: T) -> Result<Value, McpToolError> {
    serde_json::to_value(val).map_err(|e| McpToolError::internal(e.to_string()))
}

fn tool_ok_result(id: Value, payload: &Value) -> Value {
    let text = serde_json::to_string(payload).unwrap_or_else(|_| payload.to_string());
    json_rpc_ok(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": false
        }),
    )
}

fn tool_error_result(err: &McpToolError) -> Value {
    json!({
        "content": [{ "type": "text", "text": err.structured.message }],
        "isError": true,
        "_meta": { "quire_error": err.structured }
    })
}

fn json_rpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

pub(crate) fn json_rpc_error(
    id: Value,
    code: i32,
    quire_code: &'static str,
    message: &str,
) -> Value {
    let quire_error = json!({
        "code": quire_code,
        "message": message
    });
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
            "data": {
                "quire_error": quire_error
            }
        },
        "_meta": {
            "quire_error": quire_error
        }
    })
}

#[cfg(test)]
mod cjk_lazy_load_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use base64::Engine as _;
    use quire_core::typeset::FontRegistry;
    use serde_json::{Value, json};

    use super::McpServer;
    use crate::assets::system_fonts::LIBERATION_SERIF_REGULAR;
    use crate::host::HostServices;

    fn renamed_font_bytes(family: &str) -> Vec<u8> {
        let src = LIBERATION_SERIF_REGULAR;
        let names = [
            (1u16, family.to_string()),
            (2, "Regular".to_string()),
            (4, family.to_string()),
            (6, family.replace(' ', "")),
        ];
        let mut storage: Vec<u8> = Vec::new();
        let mut records: Vec<u8> = Vec::new();
        for (name_id, text) in &names {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for field in [
                3u16,
                1,
                0x0409,
                *name_id,
                utf16.len() as u16,
                storage.len() as u16,
            ] {
                records.extend_from_slice(&field.to_be_bytes());
            }
            storage.extend_from_slice(&utf16);
        }
        let mut name_table = Vec::new();
        name_table.extend_from_slice(&0u16.to_be_bytes());
        name_table.extend_from_slice(&(names.len() as u16).to_be_bytes());
        name_table.extend_from_slice(&((6 + records.len()) as u16).to_be_bytes());
        name_table.extend_from_slice(&records);
        name_table.extend_from_slice(&storage);

        let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
        let mut out = src.to_vec();
        let rec = (0..num_tables)
            .map(|i| 12 + i * 16)
            .find(|&rec| &src[rec..rec + 4] == b"name")
            .expect("bundled font has name table");
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let offset = out.len() as u32;
        out.extend_from_slice(&name_table);
        out[rec + 8..rec + 12].copy_from_slice(&offset.to_be_bytes());
        out[rec + 12..rec + 16].copy_from_slice(&(name_table.len() as u32).to_be_bytes());
        out
    }

    fn temp_host_with_cjk_tier(tag: &str, cjk_family: &str) -> (PathBuf, Arc<HostServices>) {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("quire-mcp-cjk-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let mut base_fonts = FontRegistry::new();
        assert!(base_fonts.add_font_bytes(LIBERATION_SERIF_REGULAR.to_vec()) > 0);
        let mut cjk_fonts = FontRegistry::new();
        assert!(
            cjk_fonts
                .add_system_font_bytes("NotoSerifCJK-Regular.ttf", renamed_font_bytes(cjk_family))
                > 0
        );

        let host = Arc::new(HostServices::with_data_root_and_fonts(
            root.clone(),
            Arc::new(base_fonts),
        ));
        host.assets().set_test_cjk_fonts(Arc::new(cjk_fonts));
        (root, host)
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn call_ok(server: &mut McpServer, name: &str, arguments: Value) -> Value {
        let resp = server
            .handle_parsed_value(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": arguments }
                }),
                None,
            )
            .expect("tool call response");
        assert_eq!(
            resp["result"]["isError"],
            json!(false),
            "tool {name} failed: {resp}"
        );
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .expect("tool result text");
        serde_json::from_str(text).expect("tool JSON payload")
    }

    fn has_family_in_json(arr: &Value, expected: &str) -> bool {
        arr.as_array().is_some_and(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .any(|f| f.eq_ignore_ascii_case(expected))
        })
    }

    #[test]
    fn set_typography_dry_run_attaches_cjk_fonts_for_cjk_text_and_font_fields() {
        let english_md = b"# Chapter One\n\nPlain English manuscript prose for binding.\n";

        // 1. Dry run introducing CJK chrome text (`end_page_title`) attaches CJK fonts before compiling.
        let (root1, host1) = temp_host_with_cjk_tier("dry-text", "Noto Serif CJK JP");
        let mut server1 = McpServer::with_host(host1, false);
        let opened = call_ok(
            &mut server1,
            "import_source",
            json!({ "filename": "book.md", "base64_data": b64(english_md) }),
        );
        assert!(!server1.cjk_fonts_loaded);
        assert!(!has_family_in_json(
            &opened["loaded_font_families"],
            "Noto Serif CJK JP"
        ));

        let version = server1.session.state_version();
        let mut args = json!({
            "dry_run": true,
            "patch": {
                "include_end_page": true,
                "end_page_title": "終章"
            }
        });
        for stale in [0, version + 1] {
            args["expected_state_version"] = json!(stale);
            let err = server1
                .dispatch_tool("set_typography", &args, None)
                .unwrap_err();
            assert_eq!(err.structured.code, "stale_preview");
            assert!(!server1.cjk_fonts_loaded);
        }
        args["expected_state_version"] = json!(version);
        let preview = call_ok(&mut server1, "set_typography", args);
        assert_eq!(preview["state_version"], server1.session.state_version());
        assert!(
            server1.cjk_fonts_loaded,
            "dry_run with CJK text must attach CJK fonts before compiling"
        );
        assert!(
            server1
                .session
                .font_families()
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Noto Serif CJK JP"))
        );
        assert_eq!(
            server1.session.project().unwrap().volumes[0]
                .layout
                .end_page_title,
            None,
            "dry_run must not mutate the open project"
        );
        let _ = fs::remove_dir_all(&root1);

        // 2. Dry run introducing a CJK font attaches CJK fonts before compiling.
        let (root2, host2) = temp_host_with_cjk_tier("dry-font", "Noto Serif CJK JP");
        let mut server2 = McpServer::with_host(host2, false);
        call_ok(
            &mut server2,
            "import_source",
            json!({ "filename": "book.md", "base64_data": b64(english_md) }),
        );
        assert!(!server2.cjk_fonts_loaded);

        let _preview = call_ok(
            &mut server2,
            "set_typography",
            json!({
                "dry_run": true,
                "patch": { "font_family": "Noto Serif CJK JP" }
            }),
        );
        assert!(server2.cjk_fonts_loaded);
        assert!(
            server2
                .session
                .font_families()
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Noto Serif CJK JP"))
        );
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn apply_preset_attaches_cjk_fonts_before_validation_avoiding_false_missing_font_warning() {
        let (root, host) = temp_host_with_cjk_tier("preset", "Noto Serif CJK JP");
        let mut server = McpServer::with_host(host, false);
        let english_md = b"# Chapter One\n\nPlain English manuscript prose.\n";
        call_ok(
            &mut server,
            "import_source",
            json!({ "filename": "book.md", "base64_data": b64(english_md) }),
        );
        assert!(!server.cjk_fonts_loaded);

        let preset_json = json!({
            "schema_version": 1,
            "name": "Japanese Trade",
            "layout": {
                "font_family": "Noto Serif CJK JP"
            }
        })
        .to_string();
        let applied = call_ok(
            &mut server,
            "apply_preset",
            json!({ "preset_json": preset_json }),
        );
        assert!(server.cjk_fonts_loaded);
        let missing_font_warning = applied["structured_warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|w| w["code"] == "preset_font_not_loaded");
        assert!(
            !missing_font_warning,
            "installed CJK system font must not trigger preset_font_not_loaded: {applied}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn source_changes_report_current_version_and_families_after_lazy_font_loading() {
        let english_md = b"# Chapter One\n\nPlain English chapter.\n";
        let japanese_md = "# 第一章\n\n吾輩は猫である。名前はまだ無い。\n".as_bytes();

        // 1. import_source
        let (root1, host1) = temp_host_with_cjk_tier("src-import", "Noto Serif CJK JP");
        let mut s1 = McpServer::with_host(Arc::clone(&host1), false);
        let r1 = call_ok(
            &mut s1,
            "import_source",
            json!({ "filename": "ja.md", "base64_data": b64(japanese_md) }),
        );
        assert_eq!(r1["state_version"], s1.session.state_version());
        assert!(
            has_family_in_json(&r1["loaded_font_families"], "Noto Serif CJK JP"),
            "import_source must refresh loaded_font_families: {r1}"
        );

        // Save archive & bookshelf entry for load_project_archive + open_from_bookshelf checks.
        let archive_path = root1.join("ja.quire");
        call_ok(
            &mut s1,
            "save_project_archive",
            json!({ "output_path": archive_path.to_str().unwrap() }),
        );
        let saved_entry = call_ok(&mut s1, "save_to_bookshelf", json!({}));
        let project_id = saved_entry["project_id"].as_str().unwrap().to_string();

        // 5. load_project_archive on fresh server
        let mut s_arch = McpServer::with_host(Arc::clone(&host1), false);
        let r_arch = call_ok(
            &mut s_arch,
            "load_project_archive",
            json!({ "path": archive_path.to_str().unwrap() }),
        );
        assert_eq!(r_arch["state_version"], s_arch.session.state_version());
        assert!(
            has_family_in_json(&r_arch["loaded_font_families"], "Noto Serif CJK JP"),
            "load_project_archive must refresh loaded_font_families: {r_arch}"
        );

        // 6. open_from_bookshelf on fresh server
        let mut s_shelf = McpServer::with_host(Arc::clone(&host1), false);
        let r_shelf = call_ok(
            &mut s_shelf,
            "open_from_bookshelf",
            json!({ "project_id": project_id }),
        );
        assert_eq!(r_shelf["state_version"], s_shelf.session.state_version());
        assert!(
            has_family_in_json(&r_shelf["loaded_font_families"], "Noto Serif CJK JP"),
            "open_from_bookshelf must refresh loaded_font_families: {r_shelf}"
        );
        let _ = fs::remove_dir_all(&root1);

        // 2. import_manuscripts
        let (root2, host2) = temp_host_with_cjk_tier("src-combine", "Noto Serif CJK JP");
        let mut s2 = McpServer::with_host(host2, false);
        let r2 = call_ok(
            &mut s2,
            "import_manuscripts",
            json!({
                "files": [{ "filename": "ja.md", "base64_data": b64(japanese_md) }]
            }),
        );
        assert_eq!(r2["state_version"], s2.session.state_version());
        assert!(
            has_family_in_json(&r2["loaded_font_families"], "Noto Serif CJK JP"),
            "import_manuscripts must refresh loaded_font_families: {r2}"
        );
        let _ = fs::remove_dir_all(&root2);

        // 3. append_manuscript
        let (root3, host3) = temp_host_with_cjk_tier("src-append", "Noto Serif CJK JP");
        let mut s3 = McpServer::with_host(host3, false);
        let r3_open = call_ok(
            &mut s3,
            "import_source",
            json!({ "filename": "en.md", "base64_data": b64(english_md) }),
        );
        assert!(!has_family_in_json(
            &r3_open["loaded_font_families"],
            "Noto Serif CJK JP"
        ));
        let r3_append = call_ok(
            &mut s3,
            "append_manuscript",
            json!({ "filename": "ja.md", "base64_data": b64(japanese_md) }),
        );
        assert_eq!(r3_append["state_version"], s3.session.state_version());
        assert!(
            has_family_in_json(&r3_append["loaded_font_families"], "Noto Serif CJK JP"),
            "append_manuscript must refresh loaded_font_families: {r3_append}"
        );
        let _ = fs::remove_dir_all(&root3);

        // 4. apply_replace_manuscript
        let (root4, host4) = temp_host_with_cjk_tier("src-replace", "Noto Serif CJK JP");
        let mut s4 = McpServer::with_host(host4, false);
        let r4_open = call_ok(
            &mut s4,
            "import_source",
            json!({ "filename": "en.md", "base64_data": b64(english_md) }),
        );
        assert!(!has_family_in_json(
            &r4_open["loaded_font_families"],
            "Noto Serif CJK JP"
        ));
        let staged = call_ok(
            &mut s4,
            "stage_replace_manuscript",
            json!({ "filename": "ja.md", "base64_data": b64(japanese_md) }),
        );
        let stage_id = staged["stage_id"].as_str().unwrap();
        let source_digest = staged["source_digest"].as_str().unwrap();
        let expected_ver = s4.session.state_version();
        let r4_apply = call_ok(
            &mut s4,
            "apply_replace_manuscript",
            json!({
                "stage_id": stage_id,
                "source_digest": source_digest,
                "expected_state_version": expected_ver
            }),
        );
        assert_eq!(r4_apply["state_version"], s4.session.state_version());
        assert!(
            has_family_in_json(&r4_apply["loaded_font_families"], "Noto Serif CJK JP"),
            "apply_replace_manuscript must refresh loaded_font_families: {r4_apply}"
        );
        let _ = fs::remove_dir_all(&root4);
    }

    #[test]
    fn the_first_preview_keeps_the_revision_returned_by_a_script_change() {
        let (root, host) = temp_host_with_cjk_tier("edited", "Noto Serif CJK JP");
        let book =
            json!({ "filename": "book.md", "base64_data": b64(b"# Dawn\n\nFirst paragraph.\n") });
        for (tool, mut args) in [
            (
                "edit_block",
                json!({ "node_id": 1, "block_index": 0, "new_text": "雪の朝" }),
            ),
            (
                "replace_text",
                json!({ "find": "First", "replace": "雪", "dry_run": false }),
            ),
            (
                "set_typography",
                json!({ "patch": { "author_line": "雪" } }),
            ),
            (
                "set_explicit_splits",
                json!({ "splits": [{ "title": "雪", "node_ids": [1] }] }),
            ),
            ("update_node", json!({ "node_id": 1, "title": "雪" })),
        ] {
            let mut server = McpServer::with_host(Arc::clone(&host), false);
            let opened = call_ok(&mut server, "import_source", book.clone());
            if tool != "update_node" {
                args["expected_state_version"] = json!(0);
                let err = server.dispatch_tool(tool, &args, None).unwrap_err();
                assert_eq!(err.structured.code, "stale_preview", "{tool}");
                assert!(!server.cjk_fonts_loaded);
                args["expected_state_version"] = opened["state_version"].clone();
            }
            let result = call_ok(&mut server, tool, args);
            let version = server.session.state_version();
            assert!(server.cjk_fonts_loaded, "{tool}");
            if matches!(tool, "edit_block" | "replace_text" | "set_typography") {
                assert_eq!(result["state_version"], version, "{tool}");
            }
            call_ok(&mut server, "preview_chapter", json!({ "node_id": 1 }));
            assert_eq!(server.session.state_version(), version, "{tool}");
            call_ok(
                &mut server,
                "undo",
                json!({ "expected_state_version": version }),
            );
            call_ok(&mut server, "redo", json!({}));
            assert!(!server.ensure_cjk_fonts_if_needed(&[], false));
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unapplied_script_changes_do_not_attach_fonts_or_advance_history() {
        let (root, host) = temp_host_with_cjk_tier("rejected", "Noto Serif CJK JP");
        let mut server = McpServer::with_host(host, false);
        let initial = call_ok(
            &mut server,
            "import_source",
            json!({ "filename": "book.md", "base64_data": b64(b"# Dawn\n\nFirst paragraph.\n") }),
        );
        for (find, dry_run) in [("First", true), ("absent", false)] {
            call_ok(
                &mut server,
                "replace_text",
                json!({ "find": find, "replace": "雪", "dry_run": dry_run }),
            );
        }
        let invalid = json!({ "patch": { "author_line": "雪", "font_size_pt": -1.0 } });
        assert!(
            server
                .dispatch_tool("set_typography", &invalid, None)
                .is_err()
        );
        assert!(!server.cjk_fonts_loaded);
        assert_eq!(
            call_ok(&mut server, "inspect_structure", json!({})),
            initial
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn font_removal_and_sync_resolve_missing_families_before_the_next_preview() {
        // A non-CJK-hinted family only needs the lazy tier if genuinely unavailable.
        let family = "Studio Custom Tier";
        let (root, host) = temp_host_with_cjk_tier("reset-ver", family);
        let mut server_a = McpServer::with_host(Arc::clone(&host), false);
        let mut server_b = McpServer::with_host(Arc::clone(&host), false);

        call_ok(
            &mut server_a,
            "register_font",
            json!({
                "filename": "StudioCustomTier.ttf",
                "base64_data": b64(&renamed_font_bytes(family))
            }),
        );
        server_b.sync_library();
        let mut history = McpServer::with_host(Arc::clone(&host), false);
        let mut reinstalled = McpServer::with_host(Arc::clone(&host), false);

        let english_md = b"# Chapter One\n\nPlain English text.\n";
        let mut retained = McpServer::with_host(Arc::clone(&host), false);
        let mut installer = McpServer::with_host(Arc::clone(&host), false);
        for s in [
            &mut server_a,
            &mut server_b,
            &mut history,
            &mut reinstalled,
            &mut retained,
            &mut installer,
        ] {
            call_ok(
                s,
                "import_source",
                json!({ "filename": "book.md", "base64_data": b64(english_md) }),
            );
            call_ok(
                s,
                "set_typography",
                json!({ "patch": { "font_family": family } }),
            );
            assert!(!s.cjk_fonts_loaded);
            assert!(s.cjk_checked_state_version.is_some());
        }

        call_ok(&mut history, "undo", json!({}));
        let key = retained.session.archive_font_key();
        call_ok(
            &mut installer,
            "remove_local_asset",
            json!({ "category": "fonts", "asset_id": "StudioCustomTier.ttf" }),
        );
        retained.sync_library();
        for server in [&mut retained, &mut installer] {
            assert_eq!(server.session.archive_font_key(), key);
            assert!(!server.cjk_fonts_loaded);
        }

        // The other clients see a replacement under the same name. Only
        // those missing the selected family need the lazy tier.
        call_ok(
            &mut installer,
            "register_font",
            json!({ "filename": "StudioCustomTier.ttf", "base64_data": b64(&renamed_font_bytes(family)) }),
        );
        server_a.sync_library();
        call_ok(
            &mut server_a,
            "register_font",
            json!({ "filename": "StudioCustomTier.ttf", "overwrite": true, "base64_data": b64(&renamed_font_bytes("Another Print Face")) }),
        );
        server_b.sync_library();
        assert_eq!(
            server_b.library_updates.revision,
            server_b.session.state_version()
        );
        for server in [&mut server_a, &mut server_b] {
            assert!(server.cjk_fonts_loaded);
            let revision = server.session.state_version();
            call_ok(server, "preview_chapter", json!({ "node_id": 1 }));
            assert_eq!(server.session.state_version(), revision);
        }

        // Restoring an earlier font selection must also check current availability.
        history.sync_library();
        assert!(!history.cjk_fonts_loaded);
        call_ok(&mut history, "redo", json!({}));
        assert!(history.cjk_fonts_loaded);

        // A sibling observing both updates at once sees the reinstalled family.
        call_ok(
            &mut server_a,
            "register_font",
            json!({
                "overwrite": true,
                "filename": "StudioCustomTier.ttf",
                "base64_data": b64(&renamed_font_bytes(family))
            }),
        );
        reinstalled.sync_library();
        assert!(!reinstalled.cjk_fonts_loaded);
        assert!(!reinstalled.ensure_cjk_fonts_if_needed(&[], false));

        let _ = fs::remove_dir_all(&root);
    }
}
