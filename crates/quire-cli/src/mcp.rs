use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use quire_core::edit::{ReplaceOptions, SmartTypographyOptions};
use quire_core::error::{SessionError, format_error_chain};
use quire_core::importer::Importer;
use quire_core::impose::is_pdf_bytes;
use quire_core::model::{AssetId, ImageSpecPatch, NodeId, NodeKind, QUIRE_VERSION};
use quire_core::session::{ImpositionPatch, QuireSession, TypographyPatch};
use quire_core::structure::PhysicalSplitSpec;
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
3. Optionally group/ungroup chapters into literary containers (`organize_literary`: `group`, `ungroup`, `update`) and split into bindable physical books (`set_physical_splits` — `explicit` expands container IDs and enforces reading order; `auto` uses layout-aware page estimates and supports `respect_containers: true`).
4. Clean text (`edit_text`: `edit_block`, `delete_block`, `delete_blocks`, `replace` with `dry_run`/`include_titles`/`whole_word`, or `smart_typography` with `dry_run: true` and optional `rules`; page samples per chapter with `samples`) and check image print DPI (`inspect_images`, `configure_image` partial patches). Revert or reapply edits anytime with `undo` / `redo`.
5. Customize craft typography (`set_typography`: `text_direction` = ltr|rtl, `page_direction` = ltr|rtl for left/right-bound books, `chapter_start` = recto|next_page|same_page, `toc`, `chapter_heading_style`, `folio_position`, margins, fonts, `drop_cap`, `clear_chapter_overrides`) and imposition (`set_imposition`: `page_direction`, creep, flip_edge, marks, calibration offsets).
6. For instant before/after typography checks, use `preview_chapter` (compiles only 1 chapter, 1..=20 pages as vector SVG or compact PDF) before compiling the full volume.
7. Compile & diagnose (`compile_book`) for exact pages, spine thickness, blank versos, short 1-4 line trailing pages, layout/glyph/gutter warnings, and signature fit. Use `nudge_trailing_pages` (supports `dry_run: true`) to pull back short trailing pages cleanly.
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

fn err_str(err: SessionError) -> String {
    format_error_chain(&err)
}

/// Optional HTTP transport context allowing LAN upload/download without server filesystem paths.
#[derive(Clone)]
pub struct HttpContext {
    pub base_url: String,
    pub files: Arc<FileStore>,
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
                        return Some(json_rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": "invalid 'arguments': expected JSON object" }],
                                "isError": true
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
                    Ok(Err(err)) => Some(json_rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": err }],
                            "isError": true
                        }),
                    )),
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
                    .or_else(|| Some(p.work.metadata.title.clone()))
            })
            .unwrap_or_else(|| format!("book-{volume_id}"));
        slug_download_name(&title, suffix)
    }

    fn project_download_slug(&self, suffix: &str) -> String {
        let title = self
            .session
            .project()
            .ok()
            .map(|p| p.work.metadata.title.as_str())
            .unwrap_or("project");
        slug_download_name(title, suffix)
    }

    fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, String> {
        match name {
            "import_source" => {
                reject_unknown_keys(args, &["path", "upload_id", "base64_data", "filename"])?;
                let (filename_opt, bytes) = resolve_input_bytes_opt(args, http_ctx, None)?;
                let filename_display = filename_opt.as_deref().unwrap_or("uploaded file");
                let lower = filename_opt
                    .as_deref()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                let is_zip_magic = bytes.starts_with(b"PK\x03\x04")
                    || bytes.starts_with(b"PK\x05\x06")
                    || bytes.starts_with(b"PK\x07\x08");
                let is_epub_name = lower.ends_with(".epub");
                let is_pdf_name = lower.ends_with(".pdf");
                let is_pdf_magic = !is_zip_magic && is_pdf_bytes(&bytes);
                let report = if !is_zip_magic && (is_pdf_name || is_pdf_magic) {
                    if !is_pdf_magic {
                        self.session.record_trace_error(
                            "import_pdf",
                            &quire_core::error::SessionError::InvalidInput(
                                "source file named .pdf is not a valid PDF document".into(),
                            ),
                        );
                        return Err(format!(
                            "file '{filename_display}' is named .pdf but is not a valid PDF document"
                        ));
                    }
                    self.session
                        .import_pdf(filename_opt.as_deref(), bytes)
                        .map_err(err_str)?
                } else {
                    let head = &bytes[..bytes.len().min(64)];
                    let epub = EpubImporter;
                    let epub_probe_name = filename_opt.as_deref().unwrap_or("book.epub");
                    let importer: &dyn Importer = if epub.can_import(epub_probe_name, head) {
                        &epub
                    } else {
                        let trace_msg = if is_epub_name {
                            "source file named .epub is not a valid ZIP/EPUB archive"
                        } else {
                            "unsupported source format (supports .epub and .pdf)"
                        };
                        self.session.record_trace_error(
                            "import_source",
                            &quire_core::error::SessionError::InvalidInput(trace_msg.into()),
                        );
                        let user_msg = if is_epub_name {
                            format!(
                                "file '{filename_display}' is named .epub but is not a valid ZIP/EPUB archive"
                            )
                        } else {
                            format!(
                                "unsupported source format for '{filename_display}' (supports .epub and .pdf)"
                            )
                        };
                        return Err(user_msg);
                    };
                    self.session
                        .import_source(importer, &bytes)
                        .map_err(err_str)?
                };
                self.active_bookshelf_id = None;
                self.cached_source_pdf_token = None;
                let _ = load_local_craft_assets(&mut self.session);
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            "inspect_structure" => {
                reject_unknown_keys(args, &["tree_offset", "tree_limit"])?;
                let offset = opt_usize(args, "tree_offset", 0)?;
                let limit = opt_usize(args, "tree_limit", 50)?;
                let report = self
                    .session
                    .inspect_structure(offset, limit)
                    .map_err(err_str)?;
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            "get_volume_settings" => {
                reject_unknown_keys(args, &["volume_id"])?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let view = self
                    .session
                    .get_volume_settings(volume_id)
                    .map_err(err_str)?;
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "organize_literary" => {
                let action = req_str(args, "action")?;
                match action {
                    "group" => {
                        reject_unknown_keys(args, &["action", "kind", "title", "member_ids"])?;
                        let kind: NodeKind = parse_field(args, "kind")?;
                        let title = req_str(args, "title")?.to_string();
                        let member_ids: Vec<NodeId> = parse_field(args, "member_ids")?;
                        let new_id = self
                            .session
                            .group_literary(kind, title, &member_ids)
                            .map_err(err_str)?;
                        Ok(json!({ "created_node_id": new_id.0 }))
                    }
                    "ungroup" => {
                        reject_unknown_keys(args, &["action", "node_id"])?;
                        let node_id = NodeId(req_u32(args, "node_id")?);
                        let restored = self.session.ungroup_literary(node_id).map_err(err_str)?;
                        Ok(json!({ "ungrouped": node_id.0, "restored_children": restored }))
                    }
                    "update" => {
                        reject_unknown_keys(args, &["action", "node_id", "title", "kind"])?;
                        let node_id = NodeId(req_u32(args, "node_id")?);
                        let title = opt_str(args, "title")?.map(String::from);
                        let kind: Option<NodeKind> = opt_field(args, "kind")?;
                        self.session
                            .update_node(node_id, title, kind)
                            .map_err(err_str)?;
                        Ok(json!({ "updated": node_id.0 }))
                    }
                    _ => Err("action must be 'group', 'ungroup', or 'update'".into()),
                }
            }
            "set_physical_splits" => {
                let mode = opt_str(args, "mode")?.unwrap_or("explicit");
                let summary = match mode {
                    "explicit" => {
                        if args.get("node_ids").is_some() {
                            return Err(
                                "mode 'explicit' expects 'splits: [{ title, node_ids }]' (pass mode: 'auto' to auto-split top-level 'node_ids')"
                                    .into(),
                            );
                        }
                        reject_unknown_keys(args, &["mode", "splits"])?;
                        let specs: Vec<PhysicalSplitSpec> = parse_field(args, "splits")?;
                        self.session.set_physical_splits(specs).map_err(err_str)?
                    }
                    "auto" => {
                        reject_unknown_keys(
                            args,
                            &[
                                "mode",
                                "node_ids",
                                "target_pages",
                                "title_prefix",
                                "subtitle_pattern",
                                "respect_containers",
                            ],
                        )?;
                        let node_ids: Option<Vec<NodeId>> = opt_field(args, "node_ids")?;
                        let target_pages = opt_usize(args, "target_pages", 300)?;
                        let title_prefix = opt_str(args, "title_prefix")?;
                        let subtitle_pattern = opt_str(args, "subtitle_pattern")?;
                        let respect_containers = opt_bool(args, "respect_containers", false)?;
                        self.session
                            .auto_split_volumes(
                                node_ids,
                                target_pages,
                                title_prefix,
                                subtitle_pattern,
                                respect_containers,
                            )
                            .map_err(err_str)?
                    }
                    _ => return Err("mode must be 'explicit' or 'auto'".into()),
                };
                serde_json::to_value(summary).map_err(|e| e.to_string())
            }
            "read_chapter" => {
                reject_unknown_keys(args, &["node_id", "offset", "limit"])?;
                let node_id = NodeId(req_u32(args, "node_id")?);
                let offset = opt_usize(args, "offset", 0)?;
                let limit = opt_usize(args, "limit", 40)?;
                let view = self
                    .session
                    .read_chapter(node_id, offset, limit)
                    .map_err(err_str)?;
                serde_json::to_value(view).map_err(|e| e.to_string())
            }
            "edit_text" => {
                let action = req_str(args, "action")?;
                match action {
                    "edit_block" => {
                        reject_unknown_keys(
                            args,
                            &["action", "node_id", "block_index", "new_text"],
                        )?;
                        let node_id = NodeId(req_u32(args, "node_id")?);
                        let block_index = req_u32(args, "block_index")? as usize;
                        let new_text = req_str(args, "new_text")?.to_string();
                        let res = self
                            .session
                            .edit_block(node_id, block_index, new_text)
                            .map_err(err_str)?;
                        let mut out = json!({ "ok": true, "changed": res.changed });
                        if !res.warnings.is_empty()
                            && let Some(obj) = out.as_object_mut()
                        {
                            obj.insert("warnings".into(), json!(res.warnings));
                        }
                        Ok(out)
                    }
                    "delete_block" => {
                        reject_unknown_keys(args, &["action", "node_id", "block_index"])?;
                        let node_id = NodeId(req_u32(args, "node_id")?);
                        let block_index = req_u32(args, "block_index")? as usize;
                        self.session
                            .delete_block(node_id, block_index)
                            .map_err(err_str)?;
                        Ok(json!({ "ok": true }))
                    }
                    "delete_blocks" => {
                        reject_unknown_keys(args, &["action", "node_id", "block_indices"])?;
                        let node_id = NodeId(req_u32(args, "node_id")?);
                        let indices: Vec<usize> = parse_field(args, "block_indices")?;
                        let deleted = self
                            .session
                            .delete_blocks(node_id, &indices)
                            .map_err(err_str)?;
                        Ok(json!({ "deleted": deleted }))
                    }
                    "replace" => {
                        reject_unknown_keys(
                            args,
                            &[
                                "action",
                                "scope_node_ids",
                                "find",
                                "replace",
                                "case_sensitive",
                                "dry_run",
                                "include_titles",
                                "whole_word",
                                "samples",
                            ],
                        )?;
                        let scope: Option<Vec<NodeId>> = opt_field(args, "scope_node_ids")?;
                        let find = req_str(args, "find")?;
                        let replace = req_str(args, "replace")?;
                        let opts = ReplaceOptions {
                            case_sensitive: opt_bool(args, "case_sensitive", true)?,
                            include_titles: opt_bool(args, "include_titles", false)?,
                            whole_word: opt_bool(args, "whole_word", false)?,
                            samples: opt_field(args, "samples")?.unwrap_or_default(),
                        };
                        let dry_run = opt_bool(args, "dry_run", false)?;
                        let report = self
                            .session
                            .replace_text_with(scope.as_deref(), find, replace, &opts, dry_run)
                            .map_err(err_str)?;
                        serde_json::to_value(report).map_err(|e| e.to_string())
                    }
                    "smart_typography" => {
                        reject_unknown_keys(
                            args,
                            &["action", "scope_node_ids", "dry_run", "rules", "samples"],
                        )?;
                        let scope: Option<Vec<NodeId>> = opt_field(args, "scope_node_ids")?;
                        let dry_run = opt_bool(args, "dry_run", false)?;
                        let opts = SmartTypographyOptions {
                            rules: opt_field(args, "rules")?,
                            samples: opt_field(args, "samples")?.unwrap_or_default(),
                        };
                        let report = self
                            .session
                            .apply_smart_typography_with(scope.as_deref(), dry_run, &opts)
                            .map_err(err_str)?;
                        serde_json::to_value(report).map_err(|e| e.to_string())
                    }
                    _ => Err(
                        "action must be 'edit_block', 'delete_block', 'delete_blocks', 'replace', or 'smart_typography'"
                            .into(),
                    ),
                }
            }
            "undo" => {
                reject_unknown_keys(args, &[])?;
                let report = self.session.undo().map_err(err_str)?;
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            "redo" => {
                reject_unknown_keys(args, &[])?;
                let report = self.session.redo().map_err(err_str)?;
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            "inspect_images" => {
                reject_unknown_keys(args, &["volume_id"])?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let imgs = self.session.inspect_images(volume_id).map_err(err_str)?;
                serde_json::to_value(imgs).map_err(|e| e.to_string())
            }
            "configure_image" => {
                reject_unknown_keys(args, &["asset_id", "spec"])?;
                let asset_id = AssetId(req_str(args, "asset_id")?.to_string());
                let patch: ImageSpecPatch = parse_field(args, "spec")?;
                let updated = self
                    .session
                    .configure_image(asset_id.clone(), patch)
                    .map_err(err_str)?;
                Ok(json!({ "configured": asset_id.0, "spec": updated }))
            }
            "set_typography" => {
                if args.get("patch").is_some() {
                    reject_unknown_keys(args, &["volume_id", "patch"])?;
                }
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let patch_val = extract_patch_object(args);
                let patch: TypographyPatch = serde_json::from_value(patch_val)
                    .map_err(|e| format!("invalid typography patch: {e}"))?;
                let updated = self
                    .session
                    .set_typography(volume_id, patch)
                    .map_err(err_str)?;
                serde_json::to_value(updated).map_err(|e| e.to_string())
            }
            "set_imposition" => {
                if args.get("patch").is_some() {
                    reject_unknown_keys(args, &["volume_id", "patch"])?;
                }
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let patch_val = extract_patch_object(args);
                let patch: ImpositionPatch = serde_json::from_value(patch_val)
                    .map_err(|e| format!("invalid imposition patch: {e}"))?;
                let updated = self
                    .session
                    .set_imposition(volume_id, patch)
                    .map_err(err_str)?;
                serde_json::to_value(updated).map_err(|e| e.to_string())
            }
            "nudge_trailing_pages" => {
                reject_unknown_keys(
                    args,
                    &[
                        "volume_id",
                        "max_leading_delta_pt",
                        "max_tracking_em",
                        "dry_run",
                    ],
                )?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let max_leading = opt_f64(args, "max_leading_delta_pt", 0.5)?;
                let max_tracking = opt_f64(args, "max_tracking_em", 0.01)?;
                if !(0.0..=3.0).contains(&max_leading) {
                    return Err("max_leading_delta_pt must be between 0.0 and 3.0".into());
                }
                if !(0.0..=0.05).contains(&max_tracking) {
                    return Err("max_tracking_em must be between 0.0 and 0.05".into());
                }
                let dry_run = opt_bool(args, "dry_run", false)?;
                let report = self
                    .session
                    .nudge_trailing_pages(volume_id, max_leading, max_tracking, dry_run)
                    .map_err(err_str)?;
                serde_json::to_value(report).map_err(|e| e.to_string())
            }
            "preview_chapter" => {
                reject_unknown_keys(
                    args,
                    &[
                        "volume_id",
                        "node_id",
                        "max_pages",
                        "page_offset",
                        "allow_unassigned",
                        "format",
                        "output_path",
                        "inline_svg",
                    ],
                )?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let node_id = opt_u32_opt(args, "node_id")?.map(NodeId);
                let max_pages = opt_usize(args, "max_pages", 4)?;
                if !(1..=20).contains(&max_pages) {
                    return Err("max_pages must be between 1 and 20".into());
                }
                let page_offset = opt_usize(args, "page_offset", 0)?;
                let allow_unassigned = opt_bool(args, "allow_unassigned", false)?;
                let format: PreviewFormat = opt_field(args, "format")?.unwrap_or_default();
                let output_path = opt_str(args, "output_path")?;
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url / page_download_urls"
                            .into(),
                    );
                }
                let inline_svg = opt_bool(
                    args,
                    "inline_svg",
                    http_ctx.is_none() && output_path.is_none(),
                )?;

                let preview = self
                    .session
                    .preview_chapter_window(
                        volume_id,
                        node_id,
                        max_pages,
                        page_offset,
                        allow_unassigned,
                        format,
                    )
                    .map_err(err_str)?;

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
                reject_unknown_keys(args, &["volume_id", "write_raw_pdf_path"])?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let write_raw_pdf_path = opt_str(args, "write_raw_pdf_path")?;
                // Fail fast before compiling if HTTP client requests a server filesystem path.
                if write_raw_pdf_path.is_some() && http_ctx.is_some() {
                    return Err(
                        "server filesystem 'write_raw_pdf_path' is disabled over HTTP; use the returned reading_pdf_download_url"
                            .into(),
                    );
                }
                let diag = self
                    .session
                    .compile_and_inspect(volume_id)
                    .map_err(err_str)?;
                let mut val = serde_json::to_value(&diag).map_err(|e| e.to_string())?;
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
                reject_unknown_keys(
                    args,
                    &[
                        "volume_id",
                        "output_path",
                        "signature_index",
                        "all_signatures_zip",
                    ],
                )?;
                let volume_id = opt_volume_id(args, "volume_id", 1)?;
                let output_path = opt_str(args, "output_path")?;
                let all_signatures_zip = opt_bool(args, "all_signatures_zip", false)?;
                let signature_index = match args.get("signature_index") {
                    None => None,
                    Some(v) => {
                        let n = v.as_u64().ok_or_else(|| {
                            "signature_index must be a positive integer".to_string()
                        })?;
                        if n == 0 {
                            return Err("signature_index must be >= 1".into());
                        }
                        Some(n as usize)
                    }
                };
                if all_signatures_zip && signature_index.is_some() {
                    return Err("cannot combine all_signatures_zip with signature_index".into());
                }
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url"
                            .into(),
                    );
                }
                if output_path.is_none() && http_ctx.is_none() {
                    return Err("output_path is required in stdio mode".into());
                }
                if all_signatures_zip {
                    let (zip_bytes, signature_count) = self
                        .session
                        .export_all_signatures_zip(volume_id)
                        .map_err(err_str)?;
                    if let Some(path) = output_path {
                        ensure_parent_dir(path)?;
                        fs::write(path, &zip_bytes).map_err(|e| format!("write '{path}': {e}"))?;
                    }
                    let download_url = if let Some(ctx) = http_ctx {
                        let fname = self.volume_download_slug(volume_id, "signatures.zip");
                        let (token, _) = ctx.files.put(&fname, "application/zip", &zip_bytes)?;
                        Some(format!("{}/api/files/{token}", ctx.base_url))
                    } else {
                        None
                    };
                    return Ok(json!({
                        "output_path": output_path,
                        "download_url": download_url,
                        "bytes": zip_bytes.len(),
                        "signature_count": signature_count
                    }));
                }
                let imposed = self
                    .session
                    .impose_volume_signature(volume_id, signature_index)
                    .map_err(err_str)?;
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
                    let suffix = match signature_index {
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
                let structured_warnings =
                    quire_core::diagnostics::classify_warnings(&imposed.warnings);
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
            "generate_calibration_sheet" => {
                reject_unknown_keys(args, &["volume_id", "output_path"])?;
                let volume_id = opt_volume_id_opt(args, "volume_id")?;
                let output_path = opt_str(args, "output_path")?;
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url"
                            .into(),
                    );
                }
                if output_path.is_none() && http_ctx.is_none() {
                    return Err("output_path is required in stdio mode".into());
                }
                let pdf = self
                    .session
                    .generate_calibration_sheet(volume_id)
                    .map_err(err_str)?;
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
            "project_archive" => {
                let action = req_str(args, "action")?;
                match action {
                    "save" => {
                        reject_unknown_keys(args, &["action", "path"])?;
                        let path = opt_str(args, "path")?;
                        if path.is_some() && http_ctx.is_some() {
                            return Err(
                                "server filesystem 'path' is disabled over HTTP; use the returned download_url"
                                    .into(),
                            );
                        }
                        if path.is_none() && http_ctx.is_none() {
                            return Err("path is required in stdio mode".into());
                        }
                        let bytes = self.session.export_project_archive().map_err(err_str)?;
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
                    "load" => {
                        reject_unknown_keys(
                            args,
                            &["action", "path", "upload_id", "base64_data", "filename"],
                        )?;
                        let (_, bytes) = resolve_input_bytes(args, http_ctx, "project.quire")?;
                        let report = self.session.load_project_archive(&bytes).map_err(err_str)?;
                        self.active_bookshelf_id = None;
                        self.cached_source_pdf_token = None;
                        let _ = load_local_craft_assets(&mut self.session);
                        serde_json::to_value(report).map_err(|e| e.to_string())
                    }
                    _ => Err("action must be 'save' or 'load'".into()),
                }
            }
            "bookshelf" => {
                let action = opt_str(args, "action")?.unwrap_or("list");
                let root = self.resolve_bookshelf_root();
                match action {
                    "list" => {
                        reject_unknown_keys(args, &["action"])?;
                        let entries = list_bookshelf_in(&root);
                        Ok(json!({ "projects": entries }))
                    }
                    "save" => {
                        reject_unknown_keys(args, &["action", "project_id", "label"])?;
                        let project_id = opt_str(args, "project_id")?;
                        let label = opt_str(args, "label")?;
                        let effective_id = project_id.or(self.active_bookshelf_id.as_deref());
                        let entry =
                            save_to_bookshelf_in(&root, &mut self.session, effective_id, label)?;
                        self.active_bookshelf_id = Some(entry.project_id.clone());
                        serde_json::to_value(entry).map_err(|e| e.to_string())
                    }
                    "open" => {
                        reject_unknown_keys(args, &["action", "project_id", "checkpoint"])?;
                        let project_id = req_str(args, "project_id")?;
                        let checkpoint = opt_str(args, "checkpoint")?;
                        let report = open_from_bookshelf_in(
                            &root,
                            &mut self.session,
                            project_id,
                            checkpoint,
                        )?;
                        self.active_bookshelf_id = Some(project_id.to_string());
                        self.cached_source_pdf_token = None;
                        let _ = load_local_craft_assets(&mut self.session);
                        serde_json::to_value(report).map_err(|e| e.to_string())
                    }
                    "delete" => {
                        reject_unknown_keys(args, &["action", "project_id"])?;
                        let project_id = req_str(args, "project_id")?;
                        let deleted = delete_from_bookshelf_in(&root, project_id)?;
                        if deleted && self.active_bookshelf_id.as_deref() == Some(project_id) {
                            self.active_bookshelf_id = None;
                        }
                        Ok(json!({ "project_id": project_id, "deleted": deleted }))
                    }
                    _ => Err("action must be 'list', 'save', 'open', or 'delete'".into()),
                }
            }
            "local_assets" => {
                let action = opt_str(args, "action")?.unwrap_or("list");
                match action {
                    "list" => {
                        reject_unknown_keys(args, &["action"])?;
                        let listing = list_local_assets();
                        let library = if http_ctx.is_some() {
                            json!({
                                "fonts": listing.fonts,
                                "initials": listing.initials,
                                "ornaments": listing.ornaments,
                                "pages": listing.pages
                            })
                        } else {
                            serde_json::to_value(listing).map_err(|e| e.to_string())?
                        };
                        Ok(json!({
                            "library": library,
                            "loaded_font_families": self.session.font_families()
                        }))
                    }
                    "register_font" => {
                        reject_unknown_keys(
                            args,
                            &[
                                "action",
                                "category",
                                "path",
                                "upload_id",
                                "base64_data",
                                "filename",
                                "overwrite",
                            ],
                        )?;
                        if let Some(cat) = opt_str(args, "category")?
                            && cat != "fonts"
                        {
                            return Err(
                                "category must be 'fonts' for action 'register_font'".into()
                            );
                        }
                        let overwrite = opt_bool(args, "overwrite", false)?;
                        let (saved, stored_name, faces) = if http_ctx.is_some() {
                            let (filename, bytes) =
                                resolve_input_bytes(args, http_ctx, "font.ttf")?;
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
                            let path = Path::new(req_str(args, "path")?);
                            let (saved, faces) =
                                install_local_font(&mut self.session, path, overwrite)?;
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
                    "register_asset" => {
                        reject_unknown_keys(
                            args,
                            &[
                                "action",
                                "category",
                                "asset_id",
                                "path",
                                "upload_id",
                                "base64_data",
                                "filename",
                                "overwrite",
                            ],
                        )?;
                        let category = req_str(args, "category")?;
                        let asset_id = req_str(args, "asset_id")?;
                        let overwrite = opt_bool(args, "overwrite", false)?;
                        let saved = if http_ctx.is_some() {
                            let (filename, bytes) =
                                resolve_input_bytes(args, http_ctx, "asset.png")?;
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
                            let path = Path::new(req_str(args, "path")?);
                            Some(install_local_craft_asset(
                                &mut self.session,
                                category,
                                asset_id,
                                path,
                                overwrite,
                            )?)
                        };
                        Ok(json!({ "saved_path": saved, "asset_id": asset_id }))
                    }
                    "remove" => {
                        reject_unknown_keys(args, &["action", "category", "asset_id"])?;
                        let category = req_str(args, "category")?;
                        let asset_id = req_str(args, "asset_id")?;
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
                    _ => Err(
                        "action must be 'list', 'register_font', 'register_asset', or 'remove'"
                            .into(),
                    ),
                }
            }
            "get_traces" => {
                reject_unknown_keys(args, &["clear"])?;
                let clear = opt_bool(args, "clear", false)?;
                let bundle = self.session.export_trace_report();
                if clear {
                    self.session.clear_traces();
                }
                serde_json::to_value(bundle).map_err(|e| e.to_string())
            }
            other => Err(format!("unknown tool: {other}")),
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
    args: &Value,
    http_ctx: Option<&HttpContext>,
    default_filename: &str,
) -> Result<(String, Vec<u8>), String> {
    let (fname_opt, bytes) = resolve_input_bytes_opt(args, http_ctx, Some(default_filename))?;
    Ok((
        fname_opt.unwrap_or_else(|| default_filename.to_string()),
        bytes,
    ))
}

fn resolve_input_bytes_opt(
    args: &Value,
    http_ctx: Option<&HttpContext>,
    default_filename: Option<&str>,
) -> Result<(Option<String>, Vec<u8>), String> {
    let filename_override = opt_str(args, "filename")?
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(upload_id) = opt_str(args, "upload_id")? {
        let ctx = http_ctx
            .ok_or("upload_id is only available when connected via HTTP (`quire serve`)")?;
        let (entry, bytes) = ctx.files.read_bytes(upload_id)?;
        let fname = filename_override
            .map(ToString::to_string)
            .unwrap_or(entry.filename);
        return Ok((Some(fname), bytes));
    }

    if let Some(b64) = opt_str(args, "base64_data")? {
        let trimmed = b64.trim();
        if trimmed.is_empty() {
            return Err("base64_data must not be empty".into());
        }
        if trimmed
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"))
        {
            return Err(
                "base64_data must be raw base64 bytes (strip any 'data:...;base64,' URI prefix)"
                    .into(),
            );
        }
        let bytes = decode_base64(trimmed)?;
        if bytes.is_empty() {
            return Err("base64_data decoded to 0 bytes".into());
        }
        let fname = filename_override
            .or(default_filename)
            .map(ToString::to_string);
        return Ok((fname, bytes));
    }

    if let Some(path) = opt_str(args, "path")? {
        if let Some(ctx) = http_ctx {
            let hint = default_filename.unwrap_or("book.epub");
            return Err(format!(
                "server filesystem 'path' is disabled over HTTP for security. Upload your file via `POST {}/api/upload?filename={hint}` and pass the returned `upload_id`, or pass `base64_data`.",
                ctx.base_url
            ));
        }
        let bytes = fs::read(path).map_err(|e| format!("read '{path}': {e}"))?;
        let fname = filename_override.unwrap_or(path).to_string();
        return Ok((Some(fname), bytes));
    }

    if http_ctx.is_some() {
        Err(
            "provide 'upload_id' (from POST /api/upload) or 'base64_data' (+ optional 'filename')"
                .into(),
        )
    } else {
        Err(
            "provide one of: 'path' (local file path) or 'base64_data' (+ optional 'filename')"
                .into(),
        )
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

/// Accepts either `{ "volume_id": 1, "patch": { ... } }` or flat `{ "volume_id": 1, "font_size_pt": 10.5 }`,
/// removing only `volume_id` so `#[serde(deny_unknown_fields)]` still catches every invalid setting key.
fn extract_patch_object(args: &Value) -> Value {
    if let Some(p) = args.get("patch") {
        return p.clone();
    }
    let mut obj = args.as_object().cloned().unwrap_or_default();
    obj.remove("volume_id");
    Value::Object(obj)
}

fn reject_unknown_keys(v: &Value, allowed: &[&str]) -> Result<(), String> {
    let Some(obj) = v.as_object() else {
        return Err("arguments must be a JSON object".into());
    };
    let unknown: Vec<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| !allowed.contains(k))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "unknown argument(s): {}; allowed: {}",
            unknown.join(", "),
            if allowed.is_empty() {
                "(none)".to_string()
            } else {
                allowed.join(", ")
            }
        ));
    }
    Ok(())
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

fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    match v.get(key) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(_) => Err(format!("invalid '{key}': expected string")),
        None => Err(format!("missing required string field '{key}'")),
    }
}

fn opt_str<'a>(v: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("invalid '{key}': expected string")),
    }
}

fn req_u32(v: &Value, key: &str) -> Result<u32, String> {
    match v.get(key) {
        Some(val) => val
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("invalid '{key}': expected non-negative 32-bit integer")),
        None => Err(format!("missing required integer field '{key}'")),
    }
}

fn opt_volume_id(v: &Value, key: &str, default: u32) -> Result<u32, String> {
    let val = opt_volume_id_opt(v, key)?.unwrap_or(default);
    Ok(val)
}

fn opt_volume_id_opt(v: &Value, key: &str) -> Result<Option<u32>, String> {
    let parsed = opt_u32_opt(v, key)?;
    if parsed == Some(0) {
        return Err(format!("invalid '{key}': must be >= 1"));
    }
    Ok(parsed)
}

fn opt_u32_opt(v: &Value, key: &str) -> Result<Option<u32>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(val) => val
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("invalid '{key}': expected non-negative 32-bit integer")),
    }
}

fn opt_usize(v: &Value, key: &str, default: usize) -> Result<usize, String> {
    match v.get(key) {
        None => Ok(default),
        Some(val) => val
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("invalid '{key}': expected non-negative integer")),
    }
}

fn opt_f64(v: &Value, key: &str, default: f64) -> Result<f64, String> {
    match v.get(key) {
        None => Ok(default),
        Some(val) => match val.as_f64() {
            Some(n) if n.is_finite() => Ok(n),
            _ => Err(format!("invalid '{key}': expected finite number")),
        },
    }
}

fn opt_bool(v: &Value, key: &str, default: bool) -> Result<bool, String> {
    match v.get(key) {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("invalid '{key}': expected boolean")),
    }
}

fn parse_field<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Result<T, String> {
    let raw = v
        .get(key)
        .ok_or_else(|| format!("missing required field '{key}'"))?;
    serde_json::from_value(raw.clone()).map_err(|e| format!("invalid '{key}': {e}"))
}

fn opt_field<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Result<Option<T>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(val) => serde_json::from_value(val.clone())
            .map(Some)
            .map_err(|e| format!("invalid '{key}': {e}")),
    }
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

fn tool_definitions() -> Value {
    serde_json::from_str(r#"[
        {
            "name": "import_source",
            "description": "Import a source book file (.epub for full typesetting, or .pdf for direct signature imposition). Over stdio pass `path` or `base64_data` + `filename`; over HTTP (`quire serve`) pass `upload_id` (from POST /api/upload) or `base64_data` + `filename` (host `path` is disabled over HTTP). Returns literary structure (for EPUB) or PDF page geometry (for PDF).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "path": { "type": "string", "description": "Local file path (stdio mode only; disabled over HTTP)" },
                    "upload_id": { "type": "string", "description": "Token returned by POST /api/upload (recommended over HTTP/LAN)" },
                    "base64_data": { "type": "string", "description": "Base64-encoded file contents for remote import without HTTP upload" },
                    "filename": { "type": "string", "description": "Filename hint (e.g. 'book.epub') when using base64_data" }
                }
            }
        },
        {
            "name": "inspect_structure",
            "description": "Inspect the active project's literary tree, physical volume splits, layout-aware page & spine estimates, undo depth, loaded fonts, and boilerplate candidates.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "tree_offset": { "type": "integer", "minimum": 0, "default": 0 },
                    "tree_limit": { "type": "integer", "minimum": 0, "default": 50 }
                }
            }
        },
        {
            "name": "get_volume_settings",
            "description": "Read the exact current typography, TOC, imposition, and paper caliper settings for a physical volume.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 }
                }
            }
        },
        {
            "name": "organize_literary",
            "description": "Group contiguous sibling nodes into literary containers (volume, part, book), dissolve a container (`ungroup`), or rename/reclassify a node without altering physical splits.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "action": { "type": "string", "enum": ["group", "ungroup", "update"] },
                    "kind": { "type": "string", "enum": ["front_matter", "part", "volume", "book", "chapter", "back_matter"] },
                    "title": { "type": "string" },
                    "member_ids": { "type": "array", "items": { "type": "integer" } },
                    "node_id": { "type": "integer" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "set_physical_splits",
            "description": "Partition literary nodes into physical bindable books (`explicit` splits or `auto` split calibrated against active Typst layout). Container IDs automatically expand to their leaf descendants; per-volume settings are preserved across re-splits.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mode": { "type": "string", "enum": ["explicit", "auto"], "default": "explicit" },
                    "splits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "properties": {
                                "title": { "type": "string" },
                                "subtitle": { "type": "string" },
                                "author_line": { "type": "string" },
                                "node_ids": { "type": "array", "items": { "type": "integer" } },
                                "include_toc": { "type": "boolean" },
                                "toc": {
                                    "type": "object",
                                    "additionalProperties": false,
                                    "properties": {
                                        "enabled": { "type": "boolean" },
                                        "title": { "type": "string" },
                                        "style": { "type": "string", "enum": ["classic", "clean", "compact"] },
                                        "depth": { "type": "integer", "minimum": 1, "maximum": 3 }
                                    }
                                }
                            },
                            "required": ["title", "node_ids"]
                        }
                    },
                    "node_ids": { "type": "array", "items": { "type": "integer" }, "description": "Optional list of node or container IDs to split (mode='auto' only; omitted = the chapters currently printed in any volume, so manual exclusions are kept; for mode='explicit', pass splits: [{ title, node_ids }])" },
                    "target_pages": { "type": "integer", "minimum": 24, "maximum": 1200, "default": 300 },
                    "title_prefix": { "type": "string", "description": "Base title for generated volumes in mode='auto' (defaults to book title; volume numbering is formatted via subtitle_pattern)" },
                    "subtitle_pattern": { "type": "string", "default": "Book {n}", "description": "Supports {n}, {total}, and {volume} placeholders" },
                    "respect_containers": { "type": "boolean", "default": false, "description": "Keep top-level Part/Volume containers intact when splitting" }
                }
            }
        },
        {
            "name": "read_chapter",
            "description": "Read numbered blocks (paragraphs, headings, tables, images, scene breaks) of a literary node for inspection and targeted editing.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "node_id": { "type": "integer" },
                    "offset": { "type": "integer", "minimum": 0, "default": 0 },
                    "limit": { "type": "integer", "minimum": 0, "maximum": 200, "default": 40 }
                },
                "required": ["node_id"]
            }
        },
        {
            "name": "edit_text",
            "description": "Edit a block, delete one or multiple boilerplate blocks (`delete_block`/`delete_blocks`), run find/replace (`dry_run`, `include_titles`, `whole_word`), or run craft smart-typography cleanup (`dry_run: true` previews; `rules` limits the pass to some rules). Reports carry true totals (`replacements`, or `substitutions` plus `by_rule`), `by_node` counts in reading order, and `samples`: changed blocks with every change in context (`segments`, `count`, `rules`). Page samples per chapter with `samples: { node_id, offset, limit }`; `samples_total` is how many the window selects from.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "action": { "type": "string", "enum": ["edit_block", "delete_block", "delete_blocks", "replace", "smart_typography"] },
                    "node_id": { "type": "integer" },
                    "block_index": { "type": "integer" },
                    "block_indices": { "type": "array", "items": { "type": "integer" }, "description": "Block indices for atomic multi-block deletion (`delete_blocks`)" },
                    "new_text": { "type": "string" },
                    "scope_node_ids": { "type": "array", "items": { "type": "integer" }, "description": "Optional node or container IDs to scope replace/smart_typography" },
                    "find": { "type": "string" },
                    "replace": { "type": "string" },
                    "case_sensitive": { "type": "boolean", "default": true },
                    "whole_word": { "type": "boolean", "default": false, "description": "`replace` only where the find text does not continue a word (letters, digits, `_`) on either edge" },
                    "include_titles": { "type": "boolean", "default": false, "description": "Also apply `replace` to chapter/node titles" },
                    "rules": {
                        "type": "array",
                        "items": { "type": "string", "enum": ["ellipsis", "dashes", "double_quotes", "single_quotes", "primes", "hebrew", "spaces"] },
                        "description": "`smart_typography` rules to run (omit for all): ellipsis `...`→`…`; dashes `--`→`—`; double_quotes `\"`/`''`→language quotes; single_quotes `'`→`‘’`, elisions, contractions; primes `12\"`→`12″`, `5'`→`5′`; hebrew gershayim/geresh; spaces collapse runs. Any subset is idempotent and later subsets complete the same result."
                    },
                    "samples": {
                        "type": "object",
                        "additionalProperties": false,
                        "description": "Which changed items to return as samples (default: first 20 of the scope)",
                        "properties": {
                            "node_id": { "type": "integer", "description": "Only this node's items" },
                            "offset": { "type": "integer", "minimum": 0, "default": 0 },
                            "limit": { "type": "integer", "minimum": 0, "maximum": 200, "default": 20 }
                        }
                    },
                    "dry_run": { "type": "boolean", "default": false, "description": "Preview `replace` or `smart_typography` diffs without modifying text" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "undo",
            "description": "Revert the most recent mutating text, structure, split, typography, imposition, image, or nudge operation (up to 30 steps).",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }
        },
        {
            "name": "redo",
            "description": "Reapply the most recently undone operation.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {}
            }
        },
        {
            "name": "inspect_images",
            "description": "List all imported images with pixel dimensions, effective print DPI at current trim/margins, and low-DPI warnings.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": { "volume_id": { "type": "integer", "minimum": 1, "default": 1 } }
            }
        },
        {
            "name": "configure_image",
            "description": "Partially update an image's print placement, B&W laser grayscale conversion, contrast/brightness levels, width_percent, natural-size DPI cap, or caption. Omitted fields keep their current values; unknown fields are rejected.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "asset_id": { "type": "string" },
                    "spec": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "placement": { "type": "string", "enum": ["inline", "full_page_plate", "hidden"] },
                            "grayscale": { "type": "boolean" },
                            "contrast": { "type": "number", "description": "1.0 = unchanged, >1.0 = punchier B&W (0.1..=5.0)" },
                            "brightness": { "type": "number", "description": "-1.0..=1.0 offset" },
                            "width_percent": { "type": "number", "description": "Inline width % of text column (5..=100; default 85)" },
                            "cap_to_natural_size": { "type": "boolean", "description": "Cap inline images so small logos are not upscaled below ~150 DPI (auto-disabled if width_percent is set explicitly)" },
                            "caption_override": { "type": ["string", "null"] }
                        }
                    }
                },
                "required": ["asset_id", "spec"]
            }
        },
        {
            "name": "set_typography",
            "description": "Update a physical volume's typography and craft layout settings. Returns the full updated VolumeSettingsView. Unknown fields are strictly rejected.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "patch": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "trim_width_mm": { "type": "number", "description": "Page trim width in mm (A5 default: 148)" },
                            "trim_height_mm": { "type": "number", "description": "Page trim height in mm (A5 default: 210)" },
                            "margin_inner_mm": { "type": "number", "description": "Spine gutter margin in mm (default: 18)" },
                            "margin_outer_mm": { "type": "number", "description": "Fore-edge margin in mm (default: 14)" },
                            "margin_top_mm": { "type": "number", "description": "Top margin in mm (default: 16)" },
                            "margin_bottom_mm": { "type": "number", "description": "Bottom margin in mm (default: 18)" },
                            "font_family": { "type": "string" },
                            "font_size_pt": { "type": "number" },
                            "leading_pt": { "type": "number", "description": "Exact baseline-to-baseline leading in pt (default: 13.5)" },
                            "indent_em": { "type": "number" },
                            "text_direction": { "type": "string", "enum": ["ltr", "rtl"], "description": "Horizontal writing direction ('rtl' for Arabic/Hebrew/Persian/Urdu; auto-detected on EPUB import)" },
                            "page_direction": { "type": "string", "enum": ["ltr", "rtl"], "description": "Physical binding/page progression ('ltr' = left-bound, 'rtl' = right-bound; kept in sync with imposition.page_direction)" },
                            "chapter_start": { "type": "string", "enum": ["recto", "next_page", "same_page"], "description": "Where new chapters begin (recto inserts fully blank verso; next_page uses next page; same_page flows after chapter_break_space_mm)" },
                            "chapter_break_space_mm": { "type": "number", "description": "Vertical padding in mm before chapters when chapter_start='same_page' (default: 12)" },
                            "chapter_top_space_mm": { "type": "number", "description": "Top sink above chapter heading on fresh pages in mm (default: 14)" },
                            "chapter_heading_style": { "type": "string", "enum": ["centered", "left", "ornamental"] },
                            "include_title_page": { "type": "boolean", "default": true },
                            "justify": { "type": "boolean", "default": true },
                            "hyphenate": { "type": "boolean", "default": true },
                            "widow_orphan_control": { "type": "boolean", "default": true },
                            "running_headers": { "type": "boolean", "default": true },
                            "folio_position": { "type": "string", "enum": ["bottom_center", "bottom_outer", "top_outer"] },
                            "include_toc": { "type": "boolean", "description": "Shorthand to enable/disable Table of Contents" },
                            "toc": {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "enabled": { "type": "boolean" },
                                    "title": { "type": "string", "description": "TOC heading (default: 'Contents')" },
                                    "style": { "type": "string", "enum": ["classic", "clean", "compact"] },
                                    "depth": { "type": "integer", "minimum": 1, "maximum": 3 }
                                }
                            },
                            "scene_break_glyph": { "type": "string" },
                            "scene_break_asset": { "type": ["string", "null"] },
                            "scene_break_height_mm": { "type": "number", "description": "Height in mm for custom scene-break ornament image (4..=35; default 10)" },
                            "title": { "type": "string", "description": "Physical volume title printed on the Title page and running headers" },
                            "subtitle": { "type": ["string", "null"], "description": "Physical volume subtitle printed on the Title page (null clears)" },
                            "author_line": { "type": ["string", "null"], "description": "Physical volume author line printed on the Title page and running headers (null clears)" },
                            "title_page_asset": { "type": ["string", "null"], "description": "Optional full-page custom artwork asset_id replacing the auto-generated Title page (null clears)" },
                            "divider_page_assets": {
                                "type": "object",
                                "description": "Map of literary container node_id (string) -> custom artwork asset_id replacing its printed half-title divider page (null clears)",
                                "additionalProperties": { "type": ["string", "null"] }
                            },
                            "include_end_page": { "type": "boolean", "default": false, "description": "Append a closing / End-of-Volume page on a recto page after the final chapter" },
                            "end_page_title": { "type": ["string", "null"], "description": "Optional heading for the End-of-Volume page (null resets to default)" },
                            "end_page_subtitle": { "type": ["string", "null"], "description": "Optional subtitle/colophon line for the End-of-Volume page (null clears)" },
                            "end_page_asset": { "type": ["string", "null"], "description": "Optional full-page custom artwork asset_id replacing the typographic End-of-Volume page (null clears)" },
                            "drop_cap": {
                                "type": "object",
                                "description": "Tagged by `mode`: {mode:'none'}, {mode:'typographic', lines?:3, font_family?:null}, or {mode:'woodcut_images', assets_by_letter:{'A':'asset-id'}, lines?:3, gap_mm?:2.0}",
                                "properties": {
                                    "mode": { "type": "string", "enum": ["none", "typographic", "woodcut_images"] },
                                    "lines": { "type": "integer", "minimum": 2, "maximum": 5 },
                                    "font_family": { "type": ["string", "null"] },
                                    "assets_by_letter": { "type": "object", "additionalProperties": { "type": "string" } },
                                    "gap_mm": { "type": "number" }
                                },
                                "required": ["mode"]
                            },
                            "clear_chapter_overrides": { "type": "boolean", "description": "Remove all existing per-chapter overrides before applying `chapter_overrides`" },
                            "chapter_overrides": {
                                "type": "object",
                                "description": "Map of node_id string -> partial patch { leading_delta_pt?, tracking_em?, drop_cap_asset? } merged onto existing override (omitted fields stay unchanged; null deletes that chapter's override)",
                                "additionalProperties": {
                                    "type": ["object", "null"],
                                    "additionalProperties": false,
                                    "properties": {
                                        "leading_delta_pt": { "type": "number" },
                                        "tracking_em": { "type": "number" },
                                        "drop_cap_asset": { "type": ["string", "null"] }
                                    }
                                }
                            },
                            "keep_with_next_blocks": {
                                "type": "object",
                                "description": "Map of node_id (string) -> array of 0-based paragraph, heading, scene-break, or image block indices kept attached to the next block (null or [] clears)",
                                "additionalProperties": {
                                    "type": ["array", "null"],
                                    "items": { "type": "integer", "minimum": 0 }
                                }
                            }
                        }
                    }
                }
            }
        },
        {
            "name": "set_imposition",
            "description": "Update physical imposition settings for a volume and return updated VolumeSettingsView. Unknown fields are strictly rejected.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "patch": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "sheet_width_mm": { "type": "number", "minimum": 100, "maximum": 1000, "description": "Print sheet width in mm (A4 landscape default: 297)" },
                            "sheet_height_mm": { "type": "number", "minimum": 100, "maximum": 1000, "description": "Print sheet height in mm (A4 landscape default: 210)" },
                            "format": { "type": "string", "enum": ["folio", "quarto", "octavo", "sextodecimo"], "description": "Folding layout: folio (2-up, 4 pp/sheet), quarto (4-up, 8 pp/sheet), octavo (8-up, 16 pp/sheet), or sextodecimo (16-up, 32 pp/sheet)" },
                            "sheets_per_signature": { "type": "integer", "minimum": 1, "maximum": 64, "description": "Folded sheets per signature (default: 4)" },
                            "balance_signatures": { "type": "boolean", "default": true },
                            "uniform_signatures": { "type": "boolean", "default": false, "description": "Pad the final signature with blank sheets so all signatures share the exact same sheet count" },
                            "custom_signatures": { "type": ["array", "null"], "minItems": 1, "items": { "type": "integer", "minimum": 1, "maximum": 64 }, "description": "Explicit non-empty sheets-per-signature list (e.g. [4, 4, 3]); pass null to return to automatic signatures. If the sum is smaller than needed, the last signature size repeats with a warning; if larger, extra blank sheets are added with a warning." },
                            "flip_edge": { "type": "string", "enum": ["short_edge", "long_edge"] },
                            "duplex_mode": { "type": "string", "enum": ["duplex", "manual_duplex", "fronts_only", "backs_only"], "description": "Duplex interleaving or single-sided manual duplex output order" },
                            "reverse_manual_backs": { "type": "boolean", "default": true, "description": "Reverse back-side order for manual_duplex / backs_only paper re-feeding" },
                            "creep_mm": { "type": "number", "minimum": 0, "maximum": 15, "description": "Total inward creep compensation (mm) from outermost to innermost bifolium" },
                            "back_offset_x_mm": { "type": "number", "minimum": -25, "maximum": 25, "description": "Duplex back-side horizontal registration offset (mm) measured upright on BACK" },
                            "back_offset_y_mm": { "type": "number", "minimum": -25, "maximum": 25, "description": "Duplex back-side vertical registration offset (mm) measured upright on BACK" },
                            "sheet_margin_mm": { "type": "number", "minimum": 0, "maximum": 40, "description": "Outer non-printing perimeter margin inset (mm) on the printer sheet" },
                            "scaling_mode": { "type": "string", "enum": ["original", "fit"], "description": "'original' prints 1:1 (shrinking only if oversized); 'fit' scales proportionally to fill each cell" },
                            "page_positioning": { "type": "string", "enum": ["spine_aligned", "centered"], "description": "Hug spine/head folds or center each page in its cell" },
                            "fold_marks": { "type": "boolean" },
                            "trim_marks": { "type": "boolean" },
                            "collation_marks": { "type": "boolean" },
                            "spine_bounds_marks": { "type": "boolean", "description": "Print subtle head/tail boundary ticks on the outer spine fold" },
                            "mark_tone": { "type": "string", "enum": ["black", "dark_gray", "light_gray"], "description": "Ink tone for bindery marks (black = sharpest on laser, dark_gray / light_gray = subtler)" },
                            "mark_line_style": { "type": "string", "enum": ["solid", "dashed", "dotted"], "description": "Stroke pattern for fold, trim, and spine-bound lines (dashed/dotted stay visually light without halftoning)" },
                            "sewing_marks": {
                                "type": "object",
                                "additionalProperties": false,
                                "description": "Kettle-stitch and needle-station piercing guides along the signature fold",
                                "properties": {
                                    "mode": { "type": "string", "enum": ["none", "spine_outside", "signature_center", "all_folios"], "description": "Where sewing marks appear: off ('none'), outer spine ('spine_outside'), inner signature centerfold ('signature_center'), or every sheet ('all_folios')" },
                                    "stations": { "type": "integer", "minimum": 2, "maximum": 12, "description": "Total sewing stations along the spine (outer 2 are kettle stitches)" },
                                    "margin_mm": { "type": "number", "minimum": 2, "maximum": 60, "description": "Head and tail inset (mm) from the trimmed page edges to the outer kettle-stitch marks" },
                                    "tape_width_mm": { "type": "number", "minimum": 0, "maximum": 25, "description": "Linen sewing tape width (mm); 0 prints single piercing holes, >0 splits inner stations into paired holes straddling each tape" },
                                    "style": { "type": "string", "enum": ["crosshair", "tick", "micro_dot"], "description": "Visual style for sewing station guides ('crosshair', 'tick', or 'micro_dot')" }
                                }
                            },
                            "page_direction": { "type": "string", "enum": ["ltr", "rtl"], "description": "Physical folding direction ('ltr' = left-bound, 'rtl' = right-bound; kept in sync with layout.page_direction)" },
                            "blank_placement": { "type": "string", "enum": ["all_at_back", "split", "more_in_front", "more_in_back", "all_at_front"], "description": "Where printer padding blank pages are placed relative to text (default: all_at_back)" },
                            "front_flyleaves": { "type": "integer", "minimum": 0, "maximum": 8, "description": "Extra blank endleaves (1 leaf = 2 pages) before the first page" },
                            "back_flyleaves": { "type": "integer", "minimum": 0, "maximum": 8, "description": "Extra blank endleaves (1 leaf = 2 pages) after the last page" },
                            "page_range": { "type": ["string", "null"], "description": "Optional 1-based source page range filter (e.g. '1-16' or '1-8, 25-32'); pass null for all pages" },
                            "source_rotation": { "type": "string", "enum": ["none", "cw90", "ccw90", "odd_cw_even_ccw", "odd_ccw_even_cw"], "description": "Quarter turn applied to every imported PDF page before placement (default: none). cw90 / ccw90 turn all pages; odd_cw_even_ccw / odd_ccw_even_cw turn odd and even source page numbers opposite ways (page_range does not renumber). Use it to print a landscape PDF 1:1 on a portrait cell (calendars, top-bound pads). Ignored for EPUB projects." },
                            "paper_caliper_mm": { "type": "number", "minimum": 0.04, "maximum": 0.4, "description": "Single leaf thickness in mm (80gsm default: 0.105)" }
                        }
                    }
                }
            }
        },
        {
            "name": "nudge_trailing_pages",
            "description": "Explicit, reversible helper that computes subtle per-chapter leading/tracking overrides for chapters ending with 1-4 trailing lines, re-compiles to verify exact impact, drops no-op overrides, and supports `dry_run: true`.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "max_leading_delta_pt": { "type": "number", "minimum": 0, "maximum": 3, "default": 0.5 },
                    "max_tracking_em": { "type": "number", "minimum": 0, "maximum": 0.05, "default": 0.01 },
                    "dry_run": { "type": "boolean", "default": false }
                }
            }
        },
        {
            "name": "preview_chapter",
            "description": "Fast single-chapter preview (default: first chapter of volume, 1..=20 pages) using the volume's exact typography settings. Exports vector SVGs (default, ideal for instant visual checks) or a compact preview PDF without compiling the whole book.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "node_id": { "type": "integer", "description": "Optional chapter node_id (defaults to the first chapter in the volume)" },
                    "max_pages": { "type": "integer", "default": 4, "minimum": 1, "maximum": 20 },
                    "page_offset": { "type": "integer", "default": 0, "minimum": 0, "description": "Zero-based starting page offset for sliding-window browsing through longer chapters" },
                    "allow_unassigned": { "type": "boolean", "default": false, "description": "Allow previewing an excluded/unassigned chapter using the volume's typography settings" },
                    "format": { "type": "string", "enum": ["svg", "pdf"], "default": "svg" },
                    "output_path": { "type": "string", "description": "Local file/dir path (stdio mode only; disabled over HTTP)" },
                    "inline_svg": { "type": "boolean", "description": "When format='svg', include raw SVG XML inline in JSON (defaults to false when HTTP download URLs or output_path are used)" }
                }
            }
        },
        {
            "name": "compile_book",
            "description": "Typeset a physical volume through embedded Rust Typst and return exact pages, blank verso pages, spine thickness, short 1-4 line trailing chapter pages, layout warnings (missing fonts, overfull lines, thick spine), verified widows/orphans, image DPI warnings, signature plan, and HTTP `reading_pdf_download_url`.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "write_raw_pdf_path": { "type": "string", "description": "Local path to save the un-imposed reading PDF (stdio mode only; disabled over HTTP)" }
                }
            }
        },
        {
            "name": "impose_pdf",
            "description": "Impose a compiled physical volume into a print-ready vector Folio/Quarto/Octavo/Sextodecimo signature PDF (with scale_factor and warnings if trim pages are scaled). Pass optional 1-based `signature_index` to export a single signature. Over HTTP (`quire serve`), omit `output_path` and use the returned `download_url`.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1, "default": 1 },
                    "signature_index": { "type": "integer", "minimum": 1, "description": "Optional 1-based signature number to export just that signature while keeping global page numbers and collation step" },
                    "all_signatures_zip": { "type": "boolean", "default": false, "description": "Export every individual signature as separate PDFs bundled into one .zip archive" },
                    "output_path": { "type": "string", "description": "Local output path (required in stdio mode; disabled over HTTP)" }
                }
            }
        },
        {
            "name": "generate_calibration_sheet",
            "description": "Generate a 1-sheet (2-page Front+Back) duplex alignment calibration PDF sized to the volume's configured sheet size (default A4) with graduated 0.5mm BACK crosshairs (±10mm) and asymmetric flip-edge check wedges. Returns `download_url` over HTTP.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "volume_id": { "type": "integer", "minimum": 1 },
                    "output_path": { "type": "string", "description": "Local output path (required in stdio mode; disabled over HTTP)" }
                }
            }
        },
        {
            "name": "project_archive",
            "description": "Save or load a portable single-file `.quire` project archive. Over HTTP, `save` returns `download_url` and `load` accepts `upload_id` or `base64_data` (host `path` is stdio-only). Loading an archive replaces the active session project and clears the in-memory undo/redo stack.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "action": { "type": "string", "enum": ["save", "load"] },
                    "path": { "type": "string", "description": "Local archive path (stdio mode only; disabled over HTTP)" },
                    "upload_id": { "type": "string" },
                    "base64_data": { "type": "string" },
                    "filename": { "type": "string" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "bookshelf",
            "description": "Persist, list, resume, roll back checkpoints, or delete book projects in the local `.quire`-backed Bookshelf so work survives restarts without losing edits. Opening a project or checkpoint replaces the active session project and clears the in-memory undo/redo stack.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "open", "delete"], "default": "list" },
                    "project_id": { "type": "string", "description": "Stable project slug (1..=80 ASCII alphanumeric, '-', '_', not starting with '-'; defaults to active bookshelf project or slug of book title on save)" },
                    "label": { "type": "string", "description": "Optional short checkpoint tag when overwriting an existing saved project" },
                    "checkpoint": { "type": "string", "description": "Optional checkpoint filename from `list` to restore an earlier revision on `open`" }
                }
            }
        },
        {
            "name": "local_assets",
            "description": "List, install, or remove persistent local fonts, woodcut initials, ornaments, and custom full-page artwork in the local Quire asset library. Saved initials, ornaments, and pages load automatically into new projects by `asset_id`. Over HTTP use `upload_id` or `base64_data` (+ `filename`); host `path` is stdio-only.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "action": { "type": "string", "enum": ["list", "register_font", "register_asset", "remove"], "default": "list" },
                    "category": { "type": "string", "enum": ["fonts", "initials", "ornaments", "pages"] },
                    "asset_id": { "type": "string" },
                    "overwrite": { "type": "boolean", "default": false, "description": "Allow replacing an existing asset with the same id/filename" },
                    "path": { "type": "string", "description": "Local path (stdio mode only; disabled over HTTP)" },
                    "upload_id": { "type": "string" },
                    "base64_data": { "type": "string" },
                    "filename": { "type": "string" }
                }
            }
        },
        {
            "name": "get_traces",
            "description": "Export a privacy-safe diagnostic trace bundle (Quire version, target, loaded fonts, project counts/settings, and recent operation timings & error cause chains — zero book text or file paths) for debugging and bug reports.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "clear": { "type": "boolean", "default": false, "description": "Clear the ring buffer after returning the report" }
                }
            }
        }
    ]"#)
    .expect("valid static MCP tool schema JSON")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_strict_arg_validation_batch_rejection_and_http_path_guards() {
        let mut srv = McpServer::new_with_verbose(false);

        // JSON-RPC batch arrays return explicit -32600 error rather than silent None.
        let batch = srv
            .handle_message(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, None)
            .expect("batch must return error response");
        assert_eq!(batch["error"]["code"], -32600);

        // Wrong type on top-level volume_id ("1" or -1) is strictly rejected.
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
                .contains("non-negative 32-bit integer")
        );

        let neg_id = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_volume_settings","arguments":{"volume_id":-1}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(neg_id["result"]["isError"], true);

        // Unknown top-level argument is strictly rejected.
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
                .contains("unknown argument(s): bogus_flag")
        );

        // Over HTTP, host filesystem paths are refused BEFORE doing any work.
        let files = Arc::new(FileStore::new().unwrap());
        let http_ctx = HttpContext {
            base_url: "http://127.0.0.1:7420".into(),
            files,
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

        // Explicit `null` on typed optional args (like `dry_run: null`) is strictly rejected.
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

        // `redo` returns a clean tool error when nothing is on the redo stack.
        let empty_redo = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"redo","arguments":{}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(empty_redo["result"]["isError"], true);

        // `bookshelf` tool is registered and validates unknown actions cleanly.
        let bad_shelf = srv
            .handle_message(
                r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"bookshelf","arguments":{"action":"purge"}}}"#,
                None,
            )
            .unwrap();
        assert_eq!(bad_shelf["result"]["isError"], true);

        // volume_id 0 is rejected as < 1 (matching schema minimum: 1), empty base64_data and data: URI fail clearly.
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
        assert_eq!(report["title"], "pamphlet draft");
        assert_eq!(report["pdf_source"]["page_count"], 2);

        // EPUB-only tools return an explicit UnsupportedForPdf error.
        let typo_err = srv
            .dispatch_tool(
                "set_typography",
                &json!({ "volume_id": 1, "patch": { "font_size_pt": 11.0 } }),
                None,
            )
            .expect_err("set_typography must fail on PDF");
        assert!(typo_err.contains("only available for EPUB"));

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
