use std::fs;
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use quire_core::command::{
    ApplyPresetArgs, CompileBookArgs, CoreCommand, CoreOutput, ExportPresetArgs,
    ExportTestPrintArgs, GenerateCalibrationSheetArgs, NudgeTrailingPagesArgs, PreviewChapterArgs,
    PreviewImpositionArgs, ResetSettingsArgs, SetImpositionArgs, SetTypographyArgs,
    default_volume_id,
};
use quire_core::diagnostics::StructuredWarning;
use quire_core::export::{
    ExportManuscriptArgs, ExportManuscriptFormat, ExportScope, MAX_PRESET_JSON_BYTES,
};
use quire_core::impose::ImpositionPreviewQuery;
use quire_core::slugify_ascii;
use quire_core::typeset::{
    PreviewFormat, preset_json_cjk_requirements, typography_patch_needs_cjk_fonts,
};

use crate::files::StreamStoreError;
use crate::mcp::args::{
    ApplyPresetMcpArgs, CompileBookMcpArgs, ExportManuscriptMcpArgs, ExportPresetMcpArgs,
    ExportTestPrintMcpArgs, GenerateCalibrationSheetMcpArgs, ImposePdfMcpArgs,
    ImpositionPreviewView, PreviewChapterMcpArgs, PreviewImpositionMcpArgs, SetImpositionMcpArgs,
    SetTypographyMcpArgs,
};
use crate::mcp::io::{
    ensure_parent_dir, resolve_output_path, trim_size_slug, write_output_file,
    write_output_file_streamed,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

fn warning_messages(warnings: &[StructuredWarning]) -> Vec<&str> {
    warnings.iter().map(|w| w.message.as_str()).collect()
}

impl McpServer {
    pub(super) fn tool_set_typography(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetTypographyMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id.unwrap_or_else(default_volume_id);
        let patch = parsed.patch.unwrap_or_default();
        let dry_run = parsed.dry_run.unwrap_or(false);
        let extra_fams: Vec<String> = {
            let mut out = Vec::new();
            if let Some(ref f) = patch.font_family {
                out.push(f.clone());
            }
            if let Some(Some(ref f)) = patch.chapter_heading_font {
                out.push(f.clone());
            }
            if let Some(Some(ref f)) = patch.monospace_font {
                out.push(f.clone());
            }
            if let Some(quire_core::model::DropCapStyle::Typographic {
                font_family: Some(ref f),
                ..
            }) = patch.drop_cap
            {
                out.push(f.clone());
            }
            out
        };
        let extra_refs: Vec<&str> = extra_fams.iter().map(String::as_str).collect();
        let patch_needs_cjk = typography_patch_needs_cjk_fonts(&patch);
        let before = self.session.state_version();
        let mut expected_state_version = parsed.expected_state_version;
        if dry_run
            && self
                .session
                .project()
                .is_ok_and(|project| !project.is_pdf())
        {
            // A preview needs fonts before compilation. Check the caller's revision
            // before loading them, then pin the preview to the prepared session.
            self.session
                .check_expected_state_version(expected_state_version)?;
            self.ensure_cjk_fonts_if_needed(&extra_refs, patch_needs_cjk);
            expected_state_version = expected_state_version.map(|_| self.session.state_version());
        }
        let host = dry_run.then(|| Arc::clone(&self.host));
        let _font_guard = host.as_ref().map(|h| {
            h.assets()
                .begin_compile_guard(&self.session, Some(volume_id), &extra_refs)
        });
        match self
            .session
            .execute(CoreCommand::SetTypography(Box::new(SetTypographyArgs {
                volume_id,
                patch,
                dry_run,
                expected_state_version,
            })))? {
            CoreOutput::VolumeSettings(mut updated) => {
                // Let the core check the original revision before attaching fonts for this patch.
                if updated.state_version != before
                    && (patch_needs_cjk || !extra_refs.is_empty())
                    && self.ensure_cjk_fonts_if_needed(&extra_refs, patch_needs_cjk)
                {
                    updated.state_version = self.session.state_version();
                }
                to_json(*updated)
            }
            CoreOutput::TypographyPreview(preview) => to_json(*preview),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_set_imposition(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetImpositionMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id.unwrap_or_else(default_volume_id);
        let patch = parsed.patch.unwrap_or_default();
        match self
            .session
            .execute(CoreCommand::SetImposition(Box::new(SetImpositionArgs {
                volume_id,
                patch,
            })))? {
            CoreOutput::VolumeSettings(updated) => to_json(*updated),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_reset_settings(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ResetSettingsArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::ResetSettings(parsed))? {
            CoreOutput::VolumeSettings(updated) => to_json(*updated),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_preview_imposition(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: PreviewImpositionMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id;
        let project = self.session.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(quire_core::error::SessionError::VolumeNotFound(volume_id))?;
        let compiled = self.session.compiled_diagnostics(volume_id);
        let estimated = !project.is_pdf() && compiled.is_none();
        // Ranges are relative to the complete source, before selecting pages or adding blanks.
        let (pages, width, height, margin_inner_mm) = match &project.source {
            quire_core::model::ProjectSource::PreTypesetPdf(pdf) => (
                pdf.info.page_count,
                pdf.info.page_width_mm,
                pdf.info.page_height_mm,
                None,
            ),
            quire_core::model::ProjectSource::Literary(work) => {
                let pages = compiled.map_or_else(
                    || {
                        quire_core::structure::estimate_volume_pagination(
                            work,
                            vol,
                            1.0,
                            &project.containers_continued_in(volume_id),
                            &project.chapter_numbers(),
                        )
                        .estimated_pages
                    },
                    |diag| diag.total_pages,
                );
                (
                    pages,
                    vol.layout.trim_width_mm,
                    vol.layout.trim_height_mm,
                    Some(vol.layout.margin_inner_mm),
                )
            }
        };
        if let Some(range) = &vol.imposition.page_range {
            quire_core::impose::parse_page_range(range, pages).map_err(|message| {
                McpToolError::invalid_input(if estimated {
                    format!("{message}. Run compile_book to check the exact page count.")
                } else {
                    message
                })
            })?;
        }
        let view = parsed.view.unwrap_or_default();
        let query = ImpositionPreviewQuery {
            is_back: matches!(view, ImpositionPreviewView::Back),
            sheet_in_sig: parsed.sheet_index,
            sig_index: parsed.sig_index,
            sheet_target: parsed.sheet_target,
            logical_pages: Some(pages),
            source_page_w_mm: Some(width),
            source_page_h_mm: Some(height),
            upright_source: !project.is_pdf(),
            caliper_mm: Some(vol.paper_caliper_mm),
            margin_inner_mm,
            margin_outer_mm: margin_inner_mm.map(|_| vol.layout.margin_outer_mm),
            include_light_table: matches!(view, ImpositionPreviewView::LightTable),
        };
        let mut spec = vol.imposition.clone();
        let source_volume_id = (!estimated).then_some(volume_id);
        if !project.is_pdf() {
            spec.source_rotation = quire_core::model::SourceRotation::None;
        }
        match self
            .session
            .execute(CoreCommand::PreviewImposition(Box::new(
                PreviewImpositionArgs {
                    spec,
                    query,
                    source_volume_id,
                },
            )))? {
            CoreOutput::ImpositionPreview(preview) => {
                let mut out = to_json(*preview)?;
                out["total_pages_estimated"] = json!(estimated);
                Ok(out)
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_nudge_trailing_pages(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: NudgeTrailingPagesArgs = parse_args(args)?;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let host = Arc::clone(&self.host);
        let _font_guard =
            host.assets()
                .begin_compile_guard(&self.session, Some(parsed.volume_id), &[]);
        match self
            .session
            .execute(CoreCommand::NudgeTrailingPages(parsed))?
        {
            CoreOutput::Nudged(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_preview_chapter(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: PreviewChapterMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            false,
            "download via returned download_url / page_download_urls",
        )?;
        let inline_svg = parsed
            .inline_svg
            .unwrap_or(http_ctx.is_none() && output_path.is_none());
        let format = parsed.format;
        let volume_id = parsed.volume_id;

        self.ensure_cjk_fonts_if_needed(&[], false);
        let host = Arc::clone(&self.host);
        let _font_guard = host.assets().begin_preview_guard(
            &self.session,
            volume_id,
            parsed.node_id,
            parsed.page_kind,
            parsed.added_page_id.as_deref(),
        );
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
                    page_kind: parsed.page_kind,
                    added_page_id: parsed.added_page_id,
                }))? {
                CoreOutput::ChapterPreview(preview) => preview,
                _ => unreachable!(),
            };

        match format {
            PreviewFormat::Pdf => {
                let bytes = preview
                    .pdf_bytes
                    .as_deref()
                    .ok_or_else(|| McpToolError::internal("preview did not produce PDF bytes"))?;
                if let Some(path) = output_path {
                    write_output_file(path, bytes)?;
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
                let mut out = json!({
                    "node_id": preview.node_id.0,
                    "title": preview.title,
                    "format": "pdf",
                    "page_offset": preview.page_offset,
                    "image_pages": preview.image_pages,
                    "total_chapter_pages": preview.total_chapter_pages,
                    "total_pages_estimated": preview.total_pages_estimated,
                    "rendered_pages": preview.rendered_pages,
                    "truncated": preview.truncated,
                    "bytes": bytes.len(),
                    "download_url": download_url,
                    "warnings": preview.warnings,
                    "structured_warnings": preview.structured_warnings
                });
                if http_ctx.is_none()
                    && let Some(obj) = out.as_object_mut()
                {
                    obj.insert("output_path".into(), json!(output_path));
                }
                Ok(out)
            }
            PreviewFormat::Svg => {
                let mut written_paths = Vec::new();
                if let Some(path) = output_path {
                    let base = Path::new(path);
                    if base.is_dir() || path.ends_with('/') {
                        fs::create_dir_all(base).map_err(|e| {
                            McpToolError::io_error(format!("create dir '{path}': {e}"))
                        })?;
                        for (idx, svg) in preview.svgs.iter().enumerate() {
                            let p = base.join(format!("page-{}.svg", idx + 1));
                            fs::write(&p, svg).map_err(|e| {
                                McpToolError::io_error(format!("write '{}': {e}", p.display()))
                            })?;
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
                            fs::write(&p, svg)
                                .map_err(|e| McpToolError::io_error(format!("write '{p}': {e}")))?;
                            written_paths.push(p);
                        }
                    }
                }
                let page_download_urls = if let Some(ctx) = http_ctx
                    && !inline_svg
                {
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
                let svg_byte_lengths: Vec<usize> = preview.svgs.iter().map(String::len).collect();
                let mut out = json!({
                    "node_id": preview.node_id.0,
                    "title": preview.title,
                    "format": "svg",
                    "page_offset": preview.page_offset,
                    "image_pages": preview.image_pages,
                    "total_chapter_pages": preview.total_chapter_pages,
                    "total_pages_estimated": preview.total_pages_estimated,
                    "rendered_pages": preview.rendered_pages,
                    "truncated": preview.truncated,
                    "svg_byte_lengths": svg_byte_lengths,
                    "page_download_urls": page_download_urls,
                    "warnings": preview.warnings,
                    "structured_warnings": preview.structured_warnings
                });
                if let Some(obj) = out.as_object_mut() {
                    if http_ctx.is_none() {
                        obj.insert("written_paths".into(), json!(written_paths));
                    }
                    if inline_svg {
                        obj.insert("svgs".into(), json!(preview.svgs));
                    }
                }
                Ok(out)
            }
        }
    }

    pub(super) fn tool_compile_book(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: CompileBookMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id;
        // Fail fast before compiling if HTTP client requests a server filesystem path.
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            false,
            "use the returned download_url",
        )?;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let host = Arc::clone(&self.host);
        let _font_guard = host
            .assets()
            .begin_compile_guard(&self.session, Some(volume_id), &[]);
        let diag = match self
            .session
            .execute(CoreCommand::CompileBook(CompileBookArgs { volume_id }))?
        {
            CoreOutput::BookCompiled(diag) => diag,
            _ => unreachable!(),
        };
        if !parsed.proof
            && (output_path.is_some() || http_ctx.is_some_and(|ctx| !ctx.skip_file_output))
        {
            self.session.ensure_print_ready(volume_id)?;
        }
        let mut val = to_json(&diag)?;
        if let Some(pdf) = self.session.compiled_pdf(volume_id) {
            if let Some(out_path) = output_path {
                write_output_file(out_path, pdf)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("output_path".into(), json!(out_path));
                    obj.insert("bytes".into(), json!(pdf.len()));
                }
            }
            if let Some(ctx) = http_ctx
                && !ctx.skip_file_output
            {
                let is_pdf = self.session.project().is_ok_and(|p| p.is_pdf());
                let token = if is_pdf {
                    // The source PDF never changes within a project, so a live cached token
                    // is reused without hashing or storing the bytes again.
                    let reused =
                        self.cached_source_pdf_token
                            .as_ref()
                            .and_then(|(cached_len, tok)| {
                                (*cached_len == pdf.len()
                                    && ctx.files.touch_for_session(tok, &ctx.session_id))
                                .then(|| tok.clone())
                            });
                    if let Some(tok) = reused {
                        tok
                    } else {
                        let fname = self.volume_download_slug(volume_id, "source.pdf");
                        let (tok, _) =
                            ctx.files
                                .put(&ctx.session_id, &fname, "application/pdf", pdf)?;
                        self.cached_source_pdf_token = Some((pdf.len(), tok.clone()));
                        tok
                    }
                } else {
                    let suffix = self
                        .session
                        .project()
                        .ok()
                        .and_then(|p| p.volumes.iter().find(|v| v.id == volume_id))
                        .map_or_else(
                            || "reading.pdf".to_string(),
                            |v| format!("reading-{}.pdf", trim_size_slug(&v.layout)),
                        );
                    let fname = self.volume_download_slug(volume_id, &suffix);
                    let (tok, _) =
                        ctx.files
                            .put(&ctx.session_id, &fname, "application/pdf", pdf)?;
                    tok
                };
                if let Some(obj) = val.as_object_mut() {
                    obj.insert(
                        "download_url".into(),
                        json!(format!("{}/api/files/{token}", ctx.base_url)),
                    );
                }
            }
        }
        Ok(val)
    }

    pub(super) fn tool_impose_pdf(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ImposePdfMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id;
        let full_volume = parsed.signature_index.is_none() && !parsed.all_signatures_zip;
        if parsed.proof && !full_volume {
            return Err(McpToolError::invalid_input(
                "proof requires a full-volume PDF without signature_index or all_signatures_zip",
            ));
        }
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let host = Arc::clone(&self.host);
        let _font_guard = host
            .assets()
            .begin_compile_guard(&self.session, Some(volume_id), &[]);
        if full_volume && !parsed.proof {
            self.session.ensure_imposed_print_ready(volume_id, None)?;
        }
        if parsed.all_signatures_zip && parsed.signature_index.is_some() {
            return Err(McpToolError::invalid_input(
                "all_signatures_zip cannot be combined with signature_index",
            ));
        }

        // Snapshot volume imposition metadata for download filename construction (after checking
        // the volume exists).
        let (duplex_mode, reverse_manual_backs, pass, sheet_tag) = {
            let spec = &self
                .session
                .project()?
                .volume(volume_id)
                .ok_or(quire_core::error::SessionError::VolumeNotFound(volume_id))?
                .imposition;
            (
                spec.duplex_mode,
                spec.reverse_manual_backs,
                spec.duplex_mode.filename_suffix(),
                quire_core::impose::sheet_size_slug(spec),
            )
        };

        let mut out = if parsed.all_signatures_zip {
            let (download_url, bytes_len, signature_count, structured_warnings) =
                if let Some(path) = output_path {
                    let (written, (structured_warnings, signature_count)) =
                        write_output_file_streamed(path, |writer| {
                            self.session
                                .export_signatures_to_writer(volume_id, writer)
                                .map_err(McpToolError::from)
                        })?;
                    (None, written, signature_count, structured_warnings)
                } else if let Some(ctx) = http_ctx {
                    let fname =
                        self.volume_download_slug(volume_id, &format!("signatures{pass}.zip"));
                    let (token, stored, (structured_warnings, signature_count)) = ctx
                        .files
                        .put_output_from_writer(
                            &ctx.session_id,
                            &fname,
                            "application/zip",
                            |file| {
                                let mut writer = BufWriter::with_capacity(64 * 1024, file);
                                let res = self
                                    .session
                                    .export_signatures_to_writer(volume_id, &mut writer)
                                    .map_err(McpToolError::from)?;
                                writer.flush().map_err(|e| {
                                    McpToolError::io_error(format!("flush signatures zip: {e}"))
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
                        signature_count,
                        structured_warnings,
                    )
                } else {
                    unreachable!("stdio requires output_path")
                };
            json!({
                "download_url": download_url,
                "bytes": bytes_len,
                "signature_count": signature_count,
                "warnings": warning_messages(&structured_warnings),
                "structured_warnings": structured_warnings
            })
        } else {
            let sig_idx = parsed.signature_index;
            let (download_url, bytes_len, imposed) = if let Some(path) = output_path {
                let (written, imposed) = write_output_file_streamed(path, |writer| {
                    let imposed = self
                        .session
                        .impose_volume_signature_to_writer(volume_id, sig_idx, writer)
                        .map_err(McpToolError::from)?;
                    if full_volume && !parsed.proof {
                        imposed.ensure_pages_visible()?;
                    }
                    Ok(imposed)
                })?;
                (None, written, imposed)
            } else if let Some(ctx) = http_ctx {
                let suffix = match sig_idx {
                    Some(sig) => format!("imposed-sig-{sig}{pass}-{sheet_tag}.pdf"),
                    None => format!("imposed{pass}-{sheet_tag}.pdf"),
                };
                let fname = self.volume_download_slug(volume_id, &suffix);
                let (token, stored, imposed) = ctx
                    .files
                    .put_output_from_writer(&ctx.session_id, &fname, "application/pdf", |file| {
                        let mut writer = BufWriter::with_capacity(64 * 1024, file);
                        let imposed = self
                            .session
                            .impose_volume_signature_to_writer(volume_id, sig_idx, &mut writer)
                            .map_err(McpToolError::from)?;
                        if full_volume && !parsed.proof {
                            imposed.ensure_pages_visible()?;
                        }
                        writer.flush().map_err(|e| {
                            McpToolError::io_error(format!("flush imposed PDF: {e}"))
                        })?;
                        Ok(imposed)
                    })
                    .map_err(|e| match e {
                        StreamStoreError::Host(h) => McpToolError::from(h),
                        StreamStoreError::Source(s) => s,
                    })?;
                (
                    Some(format!("{}/api/files/{token}", ctx.base_url)),
                    stored.size as u64,
                    imposed,
                )
            } else {
                unreachable!("stdio requires output_path")
            };
            json!({
                "download_url": download_url,
                "bytes": bytes_len,
                "output_pdf_pages": imposed.output_pdf_pages,
                "scale_factor": imposed.scale_factor,
                "warnings": imposed.warnings,
                "structured_warnings": imposed.structured_warnings,
                "plan": imposed.plan
            })
        };
        out["duplex_mode"] = json!(duplex_mode);
        out["reverse_manual_backs"] = json!(reverse_manual_backs);
        if http_ctx.is_none() {
            out["output_path"] = json!(output_path);
        }
        Ok(out)
    }

    pub(super) fn tool_export_test_print(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportTestPrintMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        let volume_id = parsed.volume_id;
        let imposed_sheet = parsed.imposed_sheet;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let host = Arc::clone(&self.host);
        let _font_guard = if parsed.node_id.is_some() {
            host.assets()
                .begin_preview_guard(&self.session, volume_id, parsed.node_id, None, None)
        } else {
            host.assets()
                .begin_compile_guard(&self.session, Some(volume_id), &[])
        };
        let (pdf_bytes, structured_warnings) =
            match self
                .session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id,
                    node_id: parsed.node_id,
                    page: parsed.page,
                    imposed_sheet,
                }))? {
                CoreOutput::TestPrintPdf {
                    pdf_bytes,
                    structured_warnings,
                } => (pdf_bytes, structured_warnings),
                _ => unreachable!(),
            };
        if let Some(path) = output_path {
            write_output_file(path, &pdf_bytes)?;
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
        let mut out = json!({
            "download_url": download_url,
            "bytes": pdf_bytes.len(),
            "imposed_sheet": imposed_sheet,
            "warnings": warning_messages(&structured_warnings),
            "structured_warnings": structured_warnings
        });
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("output_path".into(), json!(output_path));
        }
        Ok(out)
    }

    pub(super) fn tool_export_manuscript(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportManuscriptMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        self.ensure_cjk_fonts_if_needed(&[], false);
        let modified_utc = parsed.modified_utc.or_else(current_utc_rfc3339);
        let core_args = ExportManuscriptArgs {
            format: parsed.format,
            scope: parsed.scope,
            volume_id: parsed.volume_id,
            include_excluded: parsed.include_excluded,
            bundle_images: parsed.bundle_images,
            include_system_fonts: parsed.include_system_fonts,
            include_hidden_images: parsed.include_hidden_images,
            include_book_layout: parsed.include_book_layout,
            modified_utc,
        };
        let (
            format,
            bytes,
            filename_ext,
            mime_type,
            hidden_images_omitted,
            warnings,
            structured_warnings,
        ) = match self
            .session
            .execute(CoreCommand::ExportManuscript(core_args))?
        {
            CoreOutput::ManuscriptExported {
                format,
                bytes,
                filename_ext,
                mime_type,
                hidden_images_omitted,
                warnings,
                structured_warnings,
            } => (
                format,
                bytes,
                filename_ext,
                mime_type,
                hidden_images_omitted,
                warnings,
                structured_warnings,
            ),
            _ => unreachable!(),
        };

        if let Some(path) = output_path {
            let actual_ext = Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let ext_matches = match actual_ext.as_deref() {
                Some("markdown") if filename_ext == "md" => true,
                Some(ext) => ext == filename_ext,
                None => false,
            };
            if !ext_matches {
                let msg = if format == ExportManuscriptFormat::Markdown && filename_ext == "zip" {
                    format!(
                        "output_path '{path}' does not match the exported Markdown image bundle extension '.zip'; pass a '.zip' output_path or set bundle_images: false to export a plain '.md' file"
                    )
                } else {
                    format!(
                        "output_path '{path}' does not match exported extension '.{filename_ext}'; pass a '.{filename_ext}' output_path"
                    )
                };
                return Err(McpToolError::invalid_input(msg));
            }
            write_output_file(path, &bytes)?;
        }

        let suffix = match (format, filename_ext.as_str()) {
            (ExportManuscriptFormat::TypstBundle, _) => "typst.zip".to_string(),
            (ExportManuscriptFormat::Markdown, "zip") => "markdown.zip".to_string(),
            _ => format!("manuscript.{filename_ext}"),
        };
        let filename = if parsed.scope == ExportScope::Volume
            || format == ExportManuscriptFormat::TypstBundle
        {
            self.volume_download_slug(parsed.volume_id.unwrap_or_else(default_volume_id), &suffix)
        } else {
            self.project_download_slug(&suffix)
        };
        let download_url = if let Some(ctx) = http_ctx {
            let (token, _) = ctx
                .files
                .put(&ctx.session_id, &filename, &mime_type, &bytes)?;
            Some(format!("{}/api/files/{token}", ctx.base_url))
        } else {
            None
        };

        let mut out = json!({
            "format": format,
            "filename": filename,
            "filename_ext": filename_ext,
            "mime_type": mime_type,
            "bytes": bytes.len(),
            "hidden_images_omitted": hidden_images_omitted,
            "download_url": download_url,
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

    pub(super) fn tool_export_preset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportPresetMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            false,
            "download via returned download_url or read preset_json",
        )?;
        let exported = match self
            .session
            .execute(CoreCommand::ExportPreset(ExportPresetArgs {
                volume_id: parsed.volume_id,
                name: parsed.name,
                description: parsed.description,
                include_direction: parsed.include_direction,
            }))? {
            CoreOutput::PresetExported(res) => res,
            _ => unreachable!(),
        };
        if let Some(path) = output_path {
            write_output_file(path, exported.preset_json.as_bytes())?;
        }
        let slug = slugify_ascii(&exported.name, 64);
        let filename = if slug.is_empty() {
            "craft-preset.quire-preset.json".to_string()
        } else {
            format!("{slug}.quire-preset.json")
        };
        let download_url = if let Some(ctx) = http_ctx {
            let (token, _) = ctx.files.put(
                &ctx.session_id,
                &filename,
                "application/json",
                exported.preset_json.as_bytes(),
            )?;
            Some(format!("{}/api/files/{token}", ctx.base_url))
        } else {
            None
        };
        let mut out = to_json(exported)?;
        if let Some(obj) = out.as_object_mut() {
            obj.insert("filename".into(), json!(filename));
            if http_ctx.is_none() {
                obj.insert("output_path".into(), json!(output_path));
            }
            obj.insert("download_url".into(), json!(download_url));
        }
        Ok(out)
    }

    pub(super) fn tool_inspect_preset(&mut self, args: &Value) -> Result<Value, McpToolError> {
        self.run_json_command(CoreCommand::InspectPreset(parse_args(args)?))
    }

    pub(super) fn tool_apply_preset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ApplyPresetMcpArgs = parse_args(args)?;
        let preset_json = match (parsed.preset_json, parsed.input.has_source()) {
            (Some(_), true) => {
                return Err(McpToolError::invalid_input(
                    "conflicting preset sources; pass either 'preset_json' or a file input, not both",
                ));
            }
            (Some(inline), false) => inline,
            (None, false) => {
                return Err(McpToolError::invalid_input(
                    "missing preset source; pass 'preset_json' or a file input",
                ));
            }
            (None, true) => {
                let (_, raw_bytes) = parsed
                    .input
                    .resolve_bytes_opt(http_ctx, Some("preset.quire-preset.json"))?;
                if raw_bytes.len() > MAX_PRESET_JSON_BYTES {
                    return Err(McpToolError::invalid_input(format!(
                        "craft preset JSON exceeds maximum {} KiB limit (got {} bytes)",
                        MAX_PRESET_JSON_BYTES / 1024,
                        raw_bytes.len()
                    )));
                }
                String::from_utf8(raw_bytes).map_err(|_| {
                    McpToolError::invalid_input("craft preset file must be valid UTF-8 JSON")
                })?
            }
        };
        let (preset_fams, preset_needs_cjk) = preset_json_cjk_requirements(&preset_json);
        let preset_fam_refs: Vec<&str> = preset_fams.iter().map(String::as_str).collect();
        self.ensure_cjk_fonts_if_needed(&preset_fam_refs, preset_needs_cjk);
        self.run_json_command(CoreCommand::ApplyPreset(ApplyPresetArgs {
            preset_json,
            volume_id: parsed.volume_id,
            apply_direction: parsed.apply_direction,
        }))
    }

    pub(super) fn tool_generate_calibration_sheet(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: GenerateCalibrationSheetMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        let pdf = match self.session.execute(CoreCommand::GenerateCalibrationSheet(
            GenerateCalibrationSheetArgs { volume_id },
        ))? {
            CoreOutput::CalibrationSheetPdf { pdf_bytes } => pdf_bytes,
            _ => unreachable!(),
        };
        if let Some(path) = output_path {
            write_output_file(path, &pdf)?;
        }
        let download_url = if let Some(ctx) = http_ctx {
            let sheet_tag = volume_id
                .and_then(|vid| self.session.get_volume_settings(vid).ok())
                .or_else(|| self.session.get_volume_settings(1).ok())
                .map(|v| quire_core::impose::sheet_size_slug(&v.imposition))
                .unwrap_or_else(|| "a4".into());
            let cal_name = format!("quire-calibration-{sheet_tag}.pdf");
            let (token, _) = ctx
                .files
                .put(&ctx.session_id, &cal_name, "application/pdf", &pdf)?;
            Some(format!("{}/api/files/{token}", ctx.base_url))
        } else {
            None
        };
        let mut out = json!({
            "download_url": download_url,
            "bytes": pdf.len(),
            "pages": 2
        });
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("output_path".into(), json!(output_path));
        }
        Ok(out)
    }
}

/// Formats the current system wall-clock UTC time as RFC 3339 `YYYY-MM-DDTHH:MM:SSZ`
/// without external date crates (Howard Hinnant's civil-from-days algorithm).
fn current_utc_rfc3339() -> Option<String> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    if !(1970..=9999).contains(&year) {
        return None;
    }
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}
