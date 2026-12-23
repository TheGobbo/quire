use std::io::{BufWriter, Write as _};

use serde_json::{Value, json};

use quire_core::command::{
    CoreCommand, CoreOutput, DiscardBookAssetBatchCommand, DiscardReplaceManuscriptArgs, EmptyArgs,
};
use quire_core::error::SessionError;
use quire_core::importer::{
    AppendOptions, CombineOptions, ImporterRegistry, MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES,
};
use quire_core::session::{
    ApplyReplaceManuscriptArgs, ReplaceManuscriptStageOptions, StructureReport,
};
use quire_import_docx::DocxImporter;
use quire_import_epub::{EpubImporter, HtmlImporter};

use crate::files::StreamStoreError;
use crate::mcp::args::{
    AppendManuscriptMcpArgs, DiscardStagedMcpArgs, FileOnlyMcpArgs, ImportManuscriptsMcpArgs,
    ImportSourceMcpArgs, OpenFromBookshelfMcpArgs, ProjectIdMcpArgs, SaveProjectArchiveMcpArgs,
    SaveToBookshelfMcpArgs, StageReplaceManuscriptMcpArgs, StagedKind,
};
use crate::mcp::io::{
    ResolvedInput, resolve_input_bytes_opt, resolve_output_path, write_output_file_streamed,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{ActiveBook, HttpContext, McpServer, McpToolError, to_json};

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
    /// Resets per-project adapter state after a tool replaced the open project.
    fn finish_project_open(&mut self, bookshelf: Option<ActiveBook>, report: &mut StructureReport) {
        self.active_bookshelf = bookshelf;
        self.cached_source_pdf_token = None;
        self.cjk_checked_state_version = None;
        let (_, craft_rev) = self
            .host
            .assets()
            .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
        self.synced_craft_rev = craft_rev;
        self.refresh_source_report(report);
    }

    fn refresh_source_report(&mut self, report: &mut StructureReport) {
        if self.ensure_cjk_fonts_if_needed(&[], false) {
            report.loaded_font_families = self.session.font_families();
        }
        // Craft assets and lazy fonts can each advance the version after the core built the report.
        report.state_version = self.session.state_version();
    }

    pub(super) fn tool_import_source(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ImportSourceMcpArgs = parse_args(args)?;
        let policy = parsed.structure_policy.unwrap_or_default();
        let registry = full_importer_registry();
        let mut report =
            parsed
                .input
                .with_input(http_ctx, None, |filename_opt, input| match input {
                    ResolvedInput::Reader { mut reader, len } => self
                        .session
                        .import_source_from_reader(
                            &registry,
                            filename_opt.as_deref(),
                            &mut reader,
                            len,
                            policy,
                        )
                        .map_err(McpToolError::from),
                    ResolvedInput::Bytes(bytes) => self
                        .session
                        .import_with_registry_and_policy(
                            &registry,
                            filename_opt.as_deref(),
                            bytes,
                            policy,
                        )
                        .map_err(McpToolError::from),
                })?;
        self.finish_project_open(None, &mut report);
        to_json(report)
    }

    pub(super) fn tool_import_manuscripts(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ImportManuscriptsMcpArgs = parse_args(args)?;
        let has_bundle = parsed.bundle_upload_id.is_some() || parsed.bundle_path.is_some();
        let options = CombineOptions {
            mode: parsed.combine_mode.unwrap_or_default(),
            title: parsed.title,
            authors: None,
            structure_policy: parsed.structure_policy.unwrap_or_default(),
        };
        let registry = full_importer_registry();
        let mut report = match (parsed.files, has_bundle) {
            (Some(_), true) | (None, false) => {
                return Err(McpToolError::invalid_input(
                    "pass exactly one of 'files' or a Stored '.zip' bundle",
                ));
            }
            (Some(files), false) => {
                if files.is_empty() {
                    return Err(McpToolError::invalid_input(
                        "files must contain at least one manuscript entry",
                    ));
                }
                if files.len() > MAX_COMBINE_FILES {
                    return Err(McpToolError::from_session(
                        quire_core::importer::combine_too_many_files(),
                    ));
                }
                // Validate HTTP path restrictions upfront before streaming any bytes.
                if let Some(ctx) = http_ctx
                    && files.iter().any(|f| f.path.is_some())
                {
                    return Err(McpToolError::invalid_input(format!(
                        "server filesystem 'path' is disabled over HTTP for security. Upload files via `POST {}/api/upload` and pass `upload_id`, or pass `base64_data`.",
                        ctx.base_url
                    )));
                }
                let file_count = files.len();
                let mut resolve_err: Option<McpToolError> = None;
                let import_res = {
                    let mut cumulative_bytes = 0usize;
                    let mut file_idx = 0usize;
                    let stream = files.into_iter().map(|entry| {
                        file_idx += 1;
                        let (fname_opt, bytes) = match entry.resolve_bytes_opt(http_ctx, None) {
                            Ok(pair) => pair,
                            Err(mcp_err) => {
                                let msg = mcp_err.structured.message.clone();
                                resolve_err = Some(mcp_err);
                                return Err(SessionError::InvalidInput(msg));
                            }
                        };
                        cumulative_bytes = cumulative_bytes.saturating_add(bytes.len());
                        if cumulative_bytes > MAX_COMBINE_INPUT_BYTES {
                            return Err(quire_core::importer::combine_too_large());
                        }
                        // Default missing filename to extension-less `part-NN` so binary formats
                        // (DOCX/EPUB) and HTML sniff cleanly by magic bytes.
                        let fname = fname_opt.unwrap_or_else(|| format!("part-{file_idx:02}"));
                        Ok((fname, bytes))
                    });
                    self.session.import_manuscripts_stream_with_registry(
                        &registry, file_count, stream, options,
                    )
                };
                match import_res {
                    Ok(r) => r,
                    Err(err) => return Err(resolve_err.unwrap_or_else(|| err.into())),
                }
            }
            (None, true) => {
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
                self.session.import_manuscripts_bundle_with_registry(
                    &registry,
                    bundle_bytes,
                    options,
                )?
            }
        };
        self.finish_project_open(None, &mut report);
        to_json(report)
    }

    pub(super) fn tool_append_manuscript(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: AppendManuscriptMcpArgs = parse_args(args)?;
        let (filename_opt, bytes) = parsed.input.resolve_bytes_opt(http_ctx, None)?;
        let registry = full_importer_registry();
        let mut report = self.session.append_manuscript_with_registry(
            &registry,
            filename_opt.as_deref(),
            bytes,
            AppendOptions {
                mode: parsed.combine_mode.unwrap_or_default(),
                target_volume_id: parsed.target_volume_id,
                new_volume_title: parsed.new_volume_title,
                structure_policy: parsed.structure_policy.unwrap_or_default(),
            },
        )?;
        self.refresh_source_report(&mut report);
        to_json(report)
    }

    pub(super) fn tool_stage_replace_manuscript(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: StageReplaceManuscriptMcpArgs = parse_args(args)?;
        let (filename_opt, bytes) = parsed.input.resolve_bytes_opt(http_ctx, None)?;
        let report = self.session.stage_replace_manuscript(
            &full_importer_registry(),
            filename_opt.as_deref(),
            bytes,
            ReplaceManuscriptStageOptions {
                preserve_nudges: parsed.preserve_nudges.unwrap_or(false),
                image_conflict_policy: parsed.image_conflict_policy.unwrap_or_default(),
                chrome_asset_policy: parsed.chrome_asset_policy.unwrap_or_default(),
                structure_policy: parsed.structure_policy.unwrap_or_default(),
                match_overrides: parsed.match_overrides.unwrap_or_default(),
            },
        )?;
        to_json(report)
    }

    pub(super) fn tool_apply_replace_manuscript(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: ApplyReplaceManuscriptArgs = parse_args(args)?;
        match self
            .session
            .execute(CoreCommand::ApplyReplaceManuscript(parsed))?
        {
            CoreOutput::Structure(mut report) => {
                self.refresh_source_report(&mut report);
                to_json(report)
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_discard_staged(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: DiscardStagedMcpArgs = parse_args(args)?;
        let cmd = match parsed.kind {
            StagedKind::Manuscript => {
                CoreCommand::DiscardReplaceManuscript(DiscardReplaceManuscriptArgs {
                    stage_id: parsed.id,
                })
            }
            StagedKind::AssetBatch => {
                CoreCommand::DiscardBookAssetBatch(DiscardBookAssetBatchCommand {
                    batch_id: parsed.id,
                })
            }
        };
        let discarded = match self.session.execute(cmd)? {
            CoreOutput::ReplaceManuscriptDiscarded { discarded }
            | CoreOutput::BookAssetBatchDiscarded { discarded } => discarded,
            _ => unreachable!(),
        };
        Ok(json!({ "kind": parsed.kind, "discarded": discarded }))
    }

    pub(super) fn tool_save_project_archive(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: SaveProjectArchiveMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "use the returned download_url",
        )?;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let include_system_fonts = parsed.include_system_fonts;
        let (download_url, bytes_len, warnings, structured_warnings) = if let Some(p) = output_path
        {
            let (written, (warnings, structured_warnings)) =
                write_output_file_streamed(p, |writer| {
                    self.session
                        .export_project_archive_to_writer(include_system_fonts, writer)
                        .map_err(McpToolError::from)
                })?;
            (None, written, warnings, structured_warnings)
        } else if let Some(ctx) = http_ctx {
            let fname = self.project_download_slug("project.quire");
            let (token, stored, (warnings, structured_warnings)) = ctx
                .files
                .put_output_from_writer(
                    &ctx.session_id,
                    &fname,
                    "application/octet-stream",
                    |file| {
                        let mut writer = BufWriter::with_capacity(64 * 1024, file);
                        let res = self
                            .session
                            .export_project_archive_to_writer(include_system_fonts, &mut writer)
                            .map_err(McpToolError::from)?;
                        writer.flush().map_err(|e| {
                            McpToolError::io_error(format!("flush project archive: {e}"))
                        })?;
                        Ok(res)
                    },
                )
                .map_err(|e| match e {
                    StreamStoreError::Host(h) => McpToolError::from(h),
                    StreamStoreError::Source(s) => s,
                })?;
            (
                Some(format!("{}/api/files/{token}", ctx.base_url)),
                stored.size as u64,
                warnings,
                structured_warnings,
            )
        } else {
            let exported = self
                .session
                .export_project_archive_with_options(include_system_fonts)?;
            (
                None,
                exported.bytes.len() as u64,
                exported.warnings,
                exported.structured_warnings,
            )
        };
        let mut out = json!({
            "download_url": download_url,
            "bytes": bytes_len,
            "warnings": warnings,
            "structured_warnings": structured_warnings
        });
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("output_path".into(), json!(output_path));
        }
        Ok(out)
    }

    pub(super) fn tool_load_project_archive(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: FileOnlyMcpArgs = parse_args(args)?;
        let mut report = parsed
            .input
            .with_input(http_ctx, Some("project.quire"), |_, input| match input {
                ResolvedInput::Reader { reader, len } => self
                    .session
                    .load_project_archive_from_reader(reader, len)
                    .map_err(McpToolError::from),
                ResolvedInput::Bytes(bytes) => self
                    .session
                    .load_project_archive(&bytes)
                    .map_err(McpToolError::from),
            })?;
        self.finish_project_open(None, &mut report);
        to_json(report)
    }

    pub(super) fn tool_close_project(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        self.close_project()?;
        if let Some(ctx) = http_ctx {
            ctx.files.revoke_session(&ctx.session_id);
        }
        Ok(json!({ "closed": true }))
    }

    pub(super) fn tool_list_bookshelf(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        Ok(json!({ "projects": self.host.bookshelf().list()? }))
    }

    pub(super) fn tool_save_to_bookshelf(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SaveToBookshelfMcpArgs = parse_args(args)?;
        let (entry, saved) = self.host.bookshelf().save(
            &mut self.session,
            parsed.project_id.as_deref(),
            parsed.label.as_deref(),
            self.active_bookshelf.as_ref(),
        )?;
        self.active_bookshelf = Some(saved);
        to_json(entry)
    }

    pub(super) fn tool_open_from_bookshelf(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: OpenFromBookshelfMcpArgs = parse_args(args)?;
        let (mut report, opened) = self.host.bookshelf().open(
            &mut self.session,
            &parsed.project_id,
            parsed.checkpoint.as_deref(),
            parsed.book_key.as_deref().or_else(|| {
                self.active_bookshelf
                    .as_ref()
                    .filter(|book| book.matches(&parsed.project_id))
                    .map(|book| book.book_key.as_str())
            }),
        )?;
        self.finish_project_open(Some(opened), &mut report);
        to_json(report)
    }

    pub(super) fn tool_delete_from_bookshelf(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: ProjectIdMcpArgs = parse_args(args)?;
        let active_key = self
            .active_bookshelf
            .as_ref()
            .filter(|book| book.matches(&parsed.project_id))
            .map(|book| book.book_key.as_str());
        let deleted = self.host.bookshelf().delete(
            &parsed.project_id,
            parsed.book_key.as_deref().or(active_key),
        )?;
        if deleted && active_key.is_some() {
            self.active_bookshelf = None;
        }
        Ok(json!({ "project_id": parsed.project_id, "deleted": deleted }))
    }
}
