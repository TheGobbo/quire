use std::fs;

use serde_json::{Value, json};

use quire_core::command::reject_some;
use quire_core::error::SessionError;
use quire_core::importer::{
    AppendOptions, CombineOptions, ImporterRegistry, MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES,
};
use quire_core::session::{ApplyReplaceManuscriptArgs, ReplaceManuscriptStageOptions};
use quire_import_docx::DocxImporter;
use quire_import_epub::{EpubImporter, HtmlImporter};

use crate::mcp::args::{
    AppendManuscriptMcpArgs, BookshelfAction, BookshelfMcpArgs, ImportSourceMcpArgs,
    ProjectArchiveAction, ProjectArchiveMcpArgs, ReplaceManuscriptAction,
    ReplaceManuscriptSourceMcpArgs,
};
use crate::mcp::io::{ensure_parent_dir, resolve_input_bytes, resolve_input_bytes_opt};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

/// Canonical full literary importer registry shared identically between `quire-cli` and
/// `quire-wasm` (`L4` runtime parity): `[epub, docx, html, md, txt]` (+ `pdf`).
pub(crate) fn full_importer_registry() -> ImporterRegistry {
    ImporterRegistry::new()
        .with_importer(EpubImporter)
        .with_importer(DocxImporter)
        .with_importer(HtmlImporter)
        .with_builtin_text_importers()
}

impl McpServer {
    pub(super) fn tool_import_source(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ImportSourceMcpArgs = parse_args(args)?;
        let has_single = parsed.path.is_some()
            || parsed.upload_id.is_some()
            || parsed.base64_data.is_some()
            || parsed.filename.is_some();
        let has_files = parsed.files.is_some();
        let has_bundle = parsed.bundle_upload_id.is_some() || parsed.bundle_path.is_some();

        let mode_count = usize::from(has_single) + usize::from(has_files) + usize::from(has_bundle);
        if mode_count > 1 {
            return Err(McpToolError::invalid_input(
                "conflicting import modes: pass single-file input, 'files', or 'bundle_upload_id'/'bundle_path', not more than one",
            ));
        }

        let registry = full_importer_registry();
        let report = if let Some(files) = parsed.files {
            if files.is_empty() {
                return Err(McpToolError::invalid_input(
                    "files must contain at least one manuscript entry",
                ));
            }
            if files.len() > MAX_COMBINE_FILES {
                return Err(McpToolError::invalid_input(format!(
                    "cannot combine more than {MAX_COMBINE_FILES} manuscript files at once"
                )));
            }
            // Validate HTTP path restrictions upfront before streaming any bytes.
            if let Some(ctx) = http_ctx
                && files.iter().any(|f| f.path.is_some())
            {
                return Err(McpToolError::invalid_input(format!(
                    "server filesystem 'path' is disabled over HTTP for security. Upload files via `POST {}/api/upload` and pass `upload_id` or `bundle_upload_id`, or pass `base64_data`.",
                    ctx.base_url
                )));
            }
            let file_count = files.len();
            let options = CombineOptions {
                mode: parsed.combine_mode.unwrap_or_default(),
                title: parsed.title,
                authors: None,
            };
            let mut resolve_err: Option<McpToolError> = None;
            let import_res = {
                let mut cumulative_bytes = 0usize;
                let mut file_idx = 0usize;
                let stream = files.into_iter().map(|entry| {
                    file_idx += 1;
                    let (fname_opt, bytes) = match resolve_input_bytes_opt(
                        entry.path.as_deref(),
                        entry.upload_id.as_deref(),
                        entry.base64_data.as_deref(),
                        entry.filename.as_deref(),
                        http_ctx,
                        None,
                    ) {
                        Ok(pair) => pair,
                        Err(mcp_err) => {
                            let msg = mcp_err.structured.message.clone();
                            resolve_err = Some(mcp_err);
                            return Err(SessionError::InvalidInput(msg));
                        }
                    };
                    cumulative_bytes = cumulative_bytes.saturating_add(bytes.len());
                    if cumulative_bytes > MAX_COMBINE_INPUT_BYTES {
                        return Err(SessionError::InvalidInput(format!(
                            "combined input exceeds maximum {} MiB limit",
                            MAX_COMBINE_INPUT_BYTES / (1024 * 1024)
                        )));
                    }
                    // Default missing filename to extension-less `part-NN` so binary formats
                    // (DOCX/EPUB) and HTML sniff cleanly by magic bytes (`W4D-13`).
                    let fname = fname_opt.unwrap_or_else(|| format!("part-{file_idx:02}"));
                    Ok((fname, bytes))
                });
                self.session
                    .import_manuscripts_stream_with_registry(&registry, file_count, stream, options)
            };
            match import_res {
                Ok(r) => r,
                Err(err) => {
                    if let Some(mcp_err) = resolve_err {
                        return Err(mcp_err);
                    }
                    return Err(err.into());
                }
            }
        } else if has_bundle {
            if parsed.bundle_path.is_some() && parsed.bundle_upload_id.is_some() {
                return Err(McpToolError::invalid_input(
                    "conflicting bundle sources (bundle_path, bundle_upload_id); pass exactly one",
                ));
            }
            let (_, bundle_bytes) = resolve_input_bytes_opt(
                parsed.bundle_path.as_deref(),
                parsed.bundle_upload_id.as_deref(),
                None,
                Some("combine-batch.zip"),
                http_ctx,
                Some("combine-batch.zip"),
            )?;
            let options = CombineOptions {
                mode: parsed.combine_mode.unwrap_or_default(),
                title: parsed.title,
                authors: None,
            };
            self.session.import_manuscripts_bundle_with_registry(
                &registry,
                bundle_bytes,
                options,
            )?
        } else {
            reject_some(
                "single-file import_source",
                &[
                    ("combine_mode", parsed.combine_mode.is_some()),
                    ("title", parsed.title.is_some()),
                ],
            )?;
            let (filename_opt, bytes) = resolve_input_bytes_opt(
                parsed.path.as_deref(),
                parsed.upload_id.as_deref(),
                parsed.base64_data.as_deref(),
                parsed.filename.as_deref(),
                http_ctx,
                None,
            )?;
            self.session
                .import_with_registry(&registry, filename_opt.as_deref(), bytes)?
        };

        self.active_bookshelf_id = None;
        self.cached_source_pdf_token = None;
        let (_, craft_rev) = self
            .host
            .assets()
            .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
        self.synced_craft_rev = craft_rev;
        to_json(report)
    }

    pub(super) fn tool_append_manuscript(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: AppendManuscriptMcpArgs = parse_args(args)?;
        let (filename_opt, bytes) = resolve_input_bytes_opt(
            parsed.path.as_deref(),
            parsed.upload_id.as_deref(),
            parsed.base64_data.as_deref(),
            parsed.filename.as_deref(),
            http_ctx,
            None,
        )?;
        let registry = full_importer_registry();
        let report = self.session.append_manuscript_with_registry(
            &registry,
            filename_opt.as_deref(),
            bytes,
            AppendOptions {
                mode: parsed.mode.unwrap_or_default(),
                target_volume_id: parsed.target_volume_id,
                new_volume_title: parsed.new_volume_title,
            },
        )?;
        to_json(report)
    }

    pub(super) fn tool_replace_manuscript_source(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ReplaceManuscriptSourceMcpArgs = parse_args(args)?;
        match parsed.action {
            ReplaceManuscriptAction::Stage => {
                reject_some(
                    "action 'stage'",
                    &[
                        ("stage_id", parsed.stage_id.is_some()),
                        (
                            "expected_state_version",
                            parsed.expected_state_version.is_some(),
                        ),
                        ("source_digest", parsed.source_digest.is_some()),
                    ],
                )?;
                let (filename_opt, bytes) = resolve_input_bytes_opt(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    None,
                )?;
                let registry = full_importer_registry();
                let report = self.session.stage_replace_manuscript(
                    &registry,
                    filename_opt.as_deref(),
                    bytes,
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: parsed.preserve_nudges.unwrap_or(false),
                        image_conflict_policy: parsed.image_conflict_policy.unwrap_or_default(),
                        chrome_asset_policy: parsed.chrome_asset_policy.unwrap_or_default(),
                    },
                )?;
                to_json(report)
            }
            ReplaceManuscriptAction::Apply => {
                reject_some(
                    "action 'apply'",
                    &[
                        ("preserve_nudges", parsed.preserve_nudges.is_some()),
                        (
                            "image_conflict_policy",
                            parsed.image_conflict_policy.is_some(),
                        ),
                        ("chrome_asset_policy", parsed.chrome_asset_policy.is_some()),
                        ("path", parsed.path.is_some()),
                        ("upload_id", parsed.upload_id.is_some()),
                        ("base64_data", parsed.base64_data.is_some()),
                        ("filename", parsed.filename.is_some()),
                    ],
                )?;
                let stage_id = parsed.stage_id.ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'stage_id'")
                })?;
                let expected_state_version = parsed.expected_state_version.ok_or_else(|| {
                    McpToolError::invalid_input(
                        "missing required integer field 'expected_state_version'",
                    )
                })?;
                let source_digest = parsed.source_digest.ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'source_digest'")
                })?;
                let report = self
                    .session
                    .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                        stage_id,
                        expected_state_version,
                        source_digest,
                    })?;
                to_json(report)
            }
            ReplaceManuscriptAction::Discard => {
                reject_some(
                    "action 'discard'",
                    &[
                        ("preserve_nudges", parsed.preserve_nudges.is_some()),
                        (
                            "image_conflict_policy",
                            parsed.image_conflict_policy.is_some(),
                        ),
                        ("chrome_asset_policy", parsed.chrome_asset_policy.is_some()),
                        ("path", parsed.path.is_some()),
                        ("upload_id", parsed.upload_id.is_some()),
                        ("base64_data", parsed.base64_data.is_some()),
                        ("filename", parsed.filename.is_some()),
                        (
                            "expected_state_version",
                            parsed.expected_state_version.is_some(),
                        ),
                        ("source_digest", parsed.source_digest.is_some()),
                    ],
                )?;
                let discarded = self
                    .session
                    .discard_replace_manuscript_matching(parsed.stage_id.as_deref());
                Ok(json!({ "discarded": discarded }))
            }
        }
    }

    pub(super) fn tool_project_archive(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ProjectArchiveMcpArgs = parse_args(args)?;
        match parsed.action {
            ProjectArchiveAction::Save => {
                reject_some(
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
                let embed_system_fonts = parsed.include_system_fonts.unwrap_or(true);
                let exported = self
                    .session
                    .export_project_archive_with_options(embed_system_fonts)?;
                if let Some(p) = path {
                    ensure_parent_dir(p)?;
                    fs::write(p, &exported.bytes)
                        .map_err(|e| McpToolError::io_error(format!("write '{p}': {e}")))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let fname = self.project_download_slug("project.quire");
                    let (token, _) = ctx.files.put(
                        &ctx.session_id,
                        &fname,
                        "application/octet-stream",
                        &exported.bytes,
                    )?;
                    Some(format!("{}/api/files/{token}", ctx.base_url))
                } else {
                    None
                };
                Ok(json!({
                    "saved_path": path,
                    "download_url": download_url,
                    "bytes": exported.bytes.len(),
                    "warnings": exported.warnings,
                    "structured_warnings": exported.structured_warnings
                }))
            }
            ProjectArchiveAction::Load => {
                reject_some(
                    "action 'load'",
                    &[(
                        "include_system_fonts",
                        parsed.include_system_fonts.is_some(),
                    )],
                )?;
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

    pub(super) fn tool_bookshelf(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: BookshelfMcpArgs = parse_args(args)?;
        let shelf = self.host.bookshelf();
        match parsed.action {
            BookshelfAction::List => {
                reject_some(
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
                reject_some(
                    "action 'save'",
                    &[("checkpoint", parsed.checkpoint.is_some())],
                )?;
                // The store reports failures as strings: checking here keeps the `no_project` code.
                self.session.project()?;
                let effective_id = parsed
                    .project_id
                    .as_deref()
                    .or(self.active_bookshelf_id.as_deref());
                let entry = shelf.save(&mut self.session, effective_id, parsed.label.as_deref())?;
                self.active_bookshelf_id = Some(entry.project_id.clone());
                to_json(entry)
            }
            BookshelfAction::Open => {
                reject_some("action 'open'", &[("label", parsed.label.is_some())])?;
                let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'project_id'")
                })?;
                let report =
                    shelf.open(&mut self.session, project_id, parsed.checkpoint.as_deref())?;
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
                reject_some(
                    "action 'delete'",
                    &[
                        ("label", parsed.label.is_some()),
                        ("checkpoint", parsed.checkpoint.is_some()),
                    ],
                )?;
                let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'project_id'")
                })?;
                let deleted = shelf.delete(project_id)?;
                if deleted && self.active_bookshelf_id.as_deref() == Some(project_id) {
                    self.active_bookshelf_id = None;
                }
                Ok(json!({ "project_id": project_id, "deleted": deleted }))
            }
        }
    }
}
