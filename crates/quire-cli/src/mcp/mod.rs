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
    ErrorCode, ErrorReason, OversizeErrorDetails, RangeViolation, SessionError, StructuredError,
};
use quire_core::model::{
    Block, DropCapStyle, Inline, LiteraryNode, ProjectSource, QUIRE_VERSION, primary_lang_subtag,
};
use quire_core::session::QuireSession;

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
3. Structure: `group_nodes`, `ungroup_node`, `update_node`, `merge_with_previous`, `split_chapter_at_heading`, `set_explicit_splits`, `auto_split_books`.
4. Text and art: `read_chapter`, `edit_block`, `delete_blocks`, `replace_text`, `smart_typography`, `inspect_images`, `configure_image`, `replace_book_asset`, `undo`, `redo`.
5. Style and output: `set_typography`, `set_imposition`, `preview_chapter`, `compile_book`, `nudge_trailing_pages`, `impose_pdf`, `export_test_print`, `export_manuscript`, `export_preset`, `apply_preset`.
6. Keep: `save_project_archive`, `save_to_bookshelf`.

Previews: parameter-only changes take `dry_run: true` (plus `expected_state_version` on apply). Byte-carrying changes stage first: `stage_replace_manuscript` / `stage_asset_batch`, then `apply_replace_manuscript` / `apply_asset_batch`, or `discard_staged`.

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
            HostOpError::Session(se) => Self::from_structured(*se),
            HostOpError::Conflict(message) => Self::conflict(message),
            HostOpError::Io(message) => Self::io_error(message),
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
    /// Whether this session has attached the lazy CJK system font tier.
    cjk_fonts_loaded: bool,
    /// Last `session.state_version()` confirmed not to require lazy CJK system fonts.
    cjk_checked_state_version: Option<u64>,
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
            cjk_fonts_loaded: false,
            cjk_checked_state_version: None,
        }
    }

    /// Closes the active book project while preserving session-level fonts and settings.
    pub(crate) fn close_project(&mut self) -> Result<(), SessionError> {
        match self.session.execute(CoreCommand::CloseProject)? {
            CoreOutput::Closed => {
                self.library_craft_ids.clear();
                self.active_bookshelf_id = None;
                self.cached_source_pdf_token = None;
                self.cjk_checked_state_version = None;
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// Attaches the lazy CJK system font tier if the active project uses CJK language/scripts or
    /// references a font family not yet loaded in this session.
    pub(super) fn ensure_cjk_fonts_if_needed(&mut self, extra_families: &[&str]) {
        if self.cjk_fonts_loaded {
            return;
        }
        let Ok(project) = self.session.project() else {
            return;
        };
        let ProjectSource::Literary(work) = &project.source else {
            return;
        };

        let loaded_families = self.session.font_families();
        let needs_extra = extra_families.iter().any(|fam| {
            let trimmed = fam.trim();
            !trimmed.is_empty()
                && !loaded_families
                    .iter()
                    .any(|loaded| loaded.eq_ignore_ascii_case(trimmed))
        });
        if needs_extra {
            self.host.assets().load_cjk_fonts_into(&mut self.session);
            self.cjk_fonts_loaded = true;
            return;
        }

        let state_ver = self.session.state_version();
        if self.cjk_checked_state_version == Some(state_ver) {
            return;
        }

        let needs_cjk = project_needs_cjk_fonts(work, &project.volumes, &loaded_families);
        self.cjk_checked_state_version = Some(state_ver);
        if needs_cjk {
            self.host.assets().load_cjk_fonts_into(&mut self.session);
            self.cjk_fonts_loaded = true;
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
            && let Ok(rev) =
                assets.reload_fonts_into_with_cjk(&mut self.session, self.cjk_fonts_loaded)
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
    server.host.abandon_font_quarantine_on_shutdown();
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
    let text = serde_json::to_string(payload).unwrap_or_else(|_| payload.to_string());
    json_rpc_ok(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": false
        }),
    )
}

fn project_needs_cjk_fonts(
    work: &quire_core::model::Work,
    volumes: &[quire_core::model::PhysicalBook],
    loaded_families: &[String],
) -> bool {
    if let Some(lang) = work.effective_language()
        && matches!(
            primary_lang_subtag(lang).as_str(),
            "zh" | "zho" | "chi" | "ja" | "jpn" | "ko" | "kor"
        )
    {
        return true;
    }

    let is_unloaded = |fam: &str| {
        let trimmed = fam.trim();
        !trimmed.is_empty()
            && !loaded_families
                .iter()
                .any(|loaded| loaded.eq_ignore_ascii_case(trimmed))
    };

    for vol in volumes {
        if is_unloaded(&vol.layout.font_family)
            || vol
                .layout
                .chapter_heading_font
                .as_deref()
                .is_some_and(is_unloaded)
            || vol
                .layout
                .monospace_font
                .as_deref()
                .is_some_and(is_unloaded)
        {
            return true;
        }
        if let DropCapStyle::Typographic {
            font_family: Some(ref fam),
            ..
        } = vol.layout.drop_cap
            && is_unloaded(fam)
        {
            return true;
        }
        if str_contains_cjk(&vol.title)
            || vol.subtitle.as_deref().is_some_and(str_contains_cjk)
            || vol.author_line.as_deref().is_some_and(str_contains_cjk)
        {
            return true;
        }
        for page in &vol.layout.added_pages {
            if page.heading.as_deref().is_some_and(str_contains_cjk)
                || page.text.as_deref().is_some_and(str_contains_cjk)
                || page.source.as_deref().is_some_and(str_contains_cjk)
            {
                return true;
            }
        }
    }

    if str_contains_cjk(&work.metadata.title)
        || work.metadata.authors.iter().any(|a| str_contains_cjk(a))
    {
        return true;
    }

    work.tree.iter().any(node_contains_cjk)
}

fn str_contains_cjk(s: &str) -> bool {
    if s.is_ascii() {
        return false;
    }
    s.chars().any(|ch| {
        matches!(
            ch as u32,
            0x1100..=0x11FF
                | 0x2E80..=0x9FFF
                | 0xAC00..=0xD7AF
                | 0xF900..=0xFAFF
                | 0xFE30..=0xFE4F
                | 0xFF00..=0xFFEF
                | 0x20000..=0x2FA1F
        )
    })
}

fn node_contains_cjk(node: &LiteraryNode) -> bool {
    if str_contains_cjk(&node.title) || node.blocks.iter().any(block_contains_cjk) {
        return true;
    }
    node.children.iter().any(node_contains_cjk)
}

fn block_contains_cjk(block: &Block) -> bool {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => inlines_contain_cjk(content),
        Block::SceneBreak => false,
        Block::BlockQuote(blocks) => blocks.iter().any(block_contains_cjk),
        Block::List { items, .. } => items.iter().any(|item| inlines_contain_cjk(item)),
        Block::Table { headers, rows } => {
            headers.iter().any(|h| inlines_contain_cjk(h))
                || rows
                    .iter()
                    .any(|row| row.iter().any(|cell| inlines_contain_cjk(cell)))
        }
        Block::Image { alt, caption, .. } => {
            str_contains_cjk(alt) || caption.as_deref().is_some_and(str_contains_cjk)
        }
    }
}

fn inlines_contain_cjk(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => str_contains_cjk(s),
        Inline::Ruby { base, annotation } => str_contains_cjk(base) || str_contains_cjk(annotation),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            inlines_contain_cjk(children)
        }
        Inline::LineBreak => false,
    })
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
mod cjk_detection_tests {
    use super::str_contains_cjk;

    #[test]
    fn cjk_script_detector_ignores_latin_rtl_cyrillic_and_matches_cjk_planes() {
        for non_cjk in [
            "Plain ASCII prose and digits 12345.",
            "Café résumé naïve über Straße — déjà vu",
            "Ελληνικά и кириллица",
            "العربية و עברית और हिन्दी ไทย বাংলা",
        ] {
            assert!(
                !str_contains_cjk(non_cjk),
                "non-CJK string falsely matched: {non_cjk:?}"
            );
        }
        for cjk in [
            "日本語の小説",
            "ひらがな",
            "カタカナ",
            "中文排版測試",
            "한국어 소설",
            "Ext-B ideograph \u{20000} test",
        ] {
            assert!(str_contains_cjk(cjk), "CJK string failed to match: {cjk:?}");
        }
    }
}
