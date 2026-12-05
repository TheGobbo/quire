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
use quire_core::error::{ErrorCode, OversizeErrorDetails, SessionError};
use quire_core::model::QUIRE_VERSION;
use quire_core::session::QuireSession;

use crate::files::FileStore;
use crate::host::{HostOpError, HostPeer, HostServices, HostWritePolicy};

use self::schema::tool_definitions;

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

const MCP_INSTRUCTIONS: &str = "\
Quire is a local-first craft bookbinding engine that turns books (EPUB or pre-typeset PDF) into \
imposed, print-ready Folio, Quarto, Octavo, or Sextodecimo signature PDFs.

Recommended workflow:
1. Import a book with `import_source` (.epub for full typesetting, or .pdf for direct signature imposition; stdio: local `path` or `base64_data`; HTTP: `upload_id` from `POST /api/upload` or `base64_data` + `filename`), or resume a saved book from the local `bookshelf` (`list`/`open`).
2. Inspect structure & boilerplate with `inspect_structure` and `get_volume_settings`. Note: for imported PDFs (`source_kind: 'pdf'`), skip steps 3–6 and configure imposition directly with `set_imposition`, `compile_book`, and `impose_pdf`.
3. Optionally group/ungroup chapters into literary containers (`organize_literary`: `group`, `ungroup`, `update`), exclude/restore individual leaf nodes (`toggle_node_excluded`), and split into bindable physical books (`set_physical_splits`: `explicit` expands container IDs and enforces reading order; `auto` uses layout-aware page estimates and supports `respect_containers: true`).
4. Clean text (`edit_text`: `edit_block`, `delete_block`, `delete_blocks`, `replace` with `dry_run`/`include_titles`/`whole_word`, or `smart_typography` with `dry_run: true` and optional `rules`; page samples per chapter with `samples`) and inspect, configure, export, or replace book illustrations (`inspect_images`, `configure_image`, `replace_book_asset`, `export_book_assets_zip`). Revert or reapply edits anytime with `undo` / `redo`.
5. Customize craft typography (`set_typography`: `text_direction` = ltr|rtl, `page_direction` = ltr|rtl for left/right-bound books, `chapter_start` = recto|next_page|same_page, `toc`, `chapter_heading_style`, `page_number_position`, margins, fonts, `drop_cap`, `clear_chapter_overrides`) and imposition (`set_imposition`: `page_direction`, `creep_mm` or `creep_mode` = auto to derive creep from `paper_caliper_mm`, flip_edge, marks, calibration offsets).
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

/// Structured MCP error payload serialized into `_meta.quire_error`.
/// Mirrors `quire_core::error::StructuredError` (including optional `oversize` details) while
/// adding CLI-layer error codes (`"forbidden"`, `"asset_exists"`, `"io_error"`, and `"internal"`)
/// that do not belong in the core.
#[derive(Debug, Serialize)]
pub(crate) struct McpStructuredError {
    pub code: &'static str,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversize: Option<OversizeErrorDetails>,
}

/// Tool failure reported to the MCP client. The structured error is not optional, so every
/// `tools/call` error result carries `_meta.quire_error`.
#[derive(Debug)]
struct McpToolError {
    structured: McpStructuredError,
}

impl McpToolError {
    fn from_session(err: SessionError) -> Self {
        let se = err.to_structured();
        Self {
            structured: McpStructuredError {
                code: se.code.as_str(),
                message: se.message,
                causes: se.causes,
                oversize: se.oversize,
            },
        }
    }

    fn invalid_input(msg: impl Into<String>) -> Self {
        Self {
            structured: McpStructuredError {
                code: ErrorCode::InvalidInput.as_str(),
                message: msg.into(),
                causes: Vec::new(),
                oversize: None,
            },
        }
    }

    fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            structured: McpStructuredError {
                code: "forbidden",
                message: msg.into(),
                causes: Vec::new(),
                oversize: None,
            },
        }
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self {
            structured: McpStructuredError {
                code: "asset_exists",
                message: msg.into(),
                causes: Vec::new(),
                oversize: None,
            },
        }
    }

    fn io_error(msg: impl Into<String>) -> Self {
        Self {
            structured: McpStructuredError {
                code: "io_error",
                message: msg.into(),
                causes: Vec::new(),
                oversize: None,
            },
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            structured: McpStructuredError {
                code: "internal",
                message: msg.into(),
                causes: Vec::new(),
                oversize: None,
            },
        }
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
            HostOpError::Conflict(message) => Self::conflict(message),
            HostOpError::Io(message) => Self::io_error(message),
        }
    }
}

/// Optional HTTP transport context allowing LAN upload/download without server filesystem paths.
#[derive(Clone)]
pub struct HttpContext {
    pub base_url: String,
    pub session_id: String,
    pub files: Arc<FileStore>,
    /// Where the request came from, for tools that write host-persistent state.
    pub peer: HostPeer,
}

/// Refuses a host-persistent write from a peer the LAN policy excludes. Stdio has no network
/// peer: the caller is the host machine.
fn require_host_write_allowed(
    http_ctx: Option<&HttpContext>,
    action: &str,
) -> Result<(), McpToolError> {
    if let Some(ctx) = http_ctx {
        ctx.peer
            .require(HostWritePolicy::HostMachineUnderLan, action)
            .map_err(McpToolError::forbidden)?;
    }
    Ok(())
}

/// Headless MCP Server wrapping a single `QuireSession` command bus.
/// Shared identically by stdio (`quire mcp`) and Streamable HTTP (`quire serve`, isolated per session).
pub struct McpServer {
    pub session: QuireSession,
    host: Arc<HostServices>,
    verbose: bool,
    synced_font_rev: u64,
    synced_craft_rev: u64,
    /// Craft asset IDs injected into `self.session` from the shared local library (as opposed to
    /// archive-embedded custom assets belonging to the open book). Only these IDs may be updated
    /// or removed when syncing sibling sessions' library mutations.
    library_craft_ids: HashSet<String>,
    active_bookshelf_id: Option<String>,
    /// Cached HTTP file-store token `(byte_len, token)` for the active PDF project's source
    /// bytes so repeated `compile_book` calls do not duplicate large PDFs on disk. The bytes
    /// never change within a project, so every tool that replaces the project clears this.
    cached_source_pdf_token: Option<(usize, String)>,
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
            synced_craft_rev,
            library_craft_ids: HashSet::new(),
            active_bookshelf_id: None,
            cached_source_pdf_token: None,
        }
    }

    /// Closes the active book project while preserving session-level fonts and settings.
    pub(crate) fn close_project(&mut self) -> Result<(), SessionError> {
        match self.session.execute(CoreCommand::CloseProject)? {
            CoreOutput::Closed => {
                self.library_craft_ids.clear();
                self.active_bookshelf_id = None;
                self.cached_source_pdf_token = None;
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// Rebuilds the session cleanly after a caught stdio tool panic so torn project state is
    /// never left alive.
    fn reset_after_panic(&mut self) {
        *self = Self::with_host(Arc::clone(&self.host), self.verbose);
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
        req: Value,
        http_ctx: Option<&HttpContext>,
    ) -> Option<Value> {
        if !req.is_object() {
            return Some(json_rpc_error(
                Value::Null,
                -32600,
                ErrorCode::InvalidInput.as_str(),
                "invalid request: expected a single JSON-RPC object (batch arrays are not supported)",
            ));
        }

        let id = req.get("id").cloned();
        let Some(method) = req.get("method").and_then(Value::as_str) else {
            return id.map(|i| {
                json_rpc_error(
                    i,
                    -32600,
                    ErrorCode::InvalidInput.as_str(),
                    "invalid request: missing method",
                )
            });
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
                        ErrorCode::InvalidInput.as_str(),
                        "invalid params: expected JSON object with string field 'name'",
                    ));
                }
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(json_rpc_error(
                        id,
                        -32602,
                        ErrorCode::InvalidInput.as_str(),
                        "invalid params: missing required string field 'name'",
                    ));
                };
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(v) if v.is_object() => v.clone(),
                    Some(_) => {
                        let err = McpToolError::invalid_input("arguments must be a JSON object");
                        return Some(json_rpc_ok(id, tool_error_result(&err)));
                    }
                };
                if http_ctx.is_some() {
                    match self.dispatch_tool(name, &args, http_ctx) {
                        Ok(payload) => Some(tool_ok_result(id, &payload)),
                        Err(err) => Some(json_rpc_ok(id, tool_error_result(&err))),
                    }
                } else {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.dispatch_tool(name, &args, None)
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
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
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
                ErrorCode::InvalidInput.as_str(),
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
    let text = serde_json::to_string_pretty(payload).unwrap_or_else(|_| payload.to_string());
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
