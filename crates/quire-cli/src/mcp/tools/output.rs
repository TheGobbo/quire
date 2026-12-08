use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use quire_core::command::{
    ApplyPresetArgs, CompileBookArgs, CoreCommand, CoreOutput, ExportPresetArgs,
    ExportTestPrintArgs, GenerateCalibrationSheetArgs, ImposePdfArgs, NudgeTrailingPagesArgs,
    PreviewChapterArgs, SetImpositionArgs, SetTypographyArgs, default_volume_id, reject_some,
};
use quire_core::export::{
    ExportManuscriptArgs, ExportManuscriptFormat, ExportScope, MAX_PRESET_JSON_BYTES,
};
use quire_core::slugify_ascii;
use quire_core::typeset::PreviewFormat;

use crate::mcp::args::{
    CompileBookMcpArgs, CraftPresetAction, CraftPresetMcpArgs, ExportManuscriptMcpArgs,
    ExportTestPrintMcpArgs, GenerateCalibrationSheetMcpArgs, ImposePdfMcpArgs,
    PreviewChapterMcpArgs, SetImpositionMcpArgs, SetTypographyMcpArgs,
};
use crate::mcp::io::{ensure_parent_dir, resolve_input_bytes_opt, trim_size_slug};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_set_typography(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetTypographyMcpArgs = parse_args(args)?;
        let volume_id = parsed.volume_id.unwrap_or_else(default_volume_id);
        let patch = parsed.patch.unwrap_or_default();
        match self
            .session
            .execute(CoreCommand::SetTypography(Box::new(SetTypographyArgs {
                volume_id,
                patch,
                dry_run: parsed.dry_run.unwrap_or(false),
                expected_state_version: parsed.expected_state_version,
            })))? {
            CoreOutput::VolumeSettings(updated) => to_json(*updated),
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

    pub(super) fn tool_nudge_trailing_pages(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: NudgeTrailingPagesArgs = parse_args(args)?;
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
                    ensure_parent_dir(path)?;
                    fs::write(path, bytes)
                        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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
                    "warnings": preview.warnings,
                    "structured_warnings": preview.structured_warnings
                }))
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
                    "total_chapter_pages": preview.total_chapter_pages,
                    "total_pages_estimated": preview.total_pages_estimated,
                    "rendered_pages": preview.rendered_pages,
                    "truncated": preview.truncated,
                    "svg_byte_lengths": svg_byte_lengths,
                    "written_paths": written_paths,
                    "page_download_urls": page_download_urls,
                    "warnings": preview.warnings,
                    "structured_warnings": preview.structured_warnings
                });
                if inline_svg && let Some(obj) = out.as_object_mut() {
                    obj.insert("svgs".into(), json!(preview.svgs));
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
                fs::write(out_path, pdf)
                    .map_err(|e| McpToolError::io_error(format!("write '{out_path}': {e}")))?;
            }
            if let Some(ctx) = http_ctx {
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
                        "reading_pdf_download_url".into(),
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
                        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let fname = self.volume_download_slug(volume_id, "signatures.zip");
                    let (token, _) =
                        ctx.files
                            .put(&ctx.session_id, &fname, "application/zip", &zip_bytes)?;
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
                        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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

    pub(super) fn tool_export_test_print(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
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
        let pdf_bytes =
            match self
                .session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id,
                    node_id: parsed.node_id,
                    page: parsed.page,
                    imposed_sheet,
                }))? {
                CoreOutput::TestPrintPdf { pdf_bytes } => pdf_bytes,
                _ => unreachable!(),
            };
        if let Some(path) = output_path {
            ensure_parent_dir(path)?;
            fs::write(path, &pdf_bytes)
                .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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

    pub(super) fn tool_export_manuscript(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportManuscriptMcpArgs = parse_args(args)?;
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
        let modified_utc = parsed.modified_utc.or_else(current_utc_rfc3339);
        let core_args = ExportManuscriptArgs {
            format: parsed.format,
            scope: parsed.scope,
            volume_id: parsed.volume_id,
            include_excluded: parsed.include_excluded,
            bundle_images: parsed.bundle_images,
            include_system_fonts: parsed.include_system_fonts,
            include_hidden_images: parsed.include_hidden_images,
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
            ensure_parent_dir(path)?;
            fs::write(path, &bytes)
                .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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

        Ok(json!({
            "format": format,
            "filename": filename,
            "filename_ext": filename_ext,
            "mime_type": mime_type,
            "byte_length": bytes.len(),
            "bytes": bytes.len(),
            "hidden_images_omitted": hidden_images_omitted,
            "output_path": output_path,
            "download_url": download_url,
            "warnings": warnings,
            "structured_warnings": structured_warnings
        }))
    }

    pub(super) fn tool_craft_preset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: CraftPresetMcpArgs = parse_args(args)?;
        match parsed.action {
            CraftPresetAction::Export => {
                reject_some(
                    "action 'export'",
                    &[
                        ("apply_direction", parsed.apply_direction.is_some()),
                        ("preset_json", parsed.preset_json.is_some()),
                        ("path", parsed.path.is_some()),
                        ("upload_id", parsed.upload_id.is_some()),
                    ],
                )?;
                let output_path = parsed.output_path.as_deref();
                if output_path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'output_path' is disabled over HTTP; download via returned download_url or read preset_json",
                    ));
                }
                let exported =
                    match self
                        .session
                        .execute(CoreCommand::ExportPreset(ExportPresetArgs {
                            volume_id: parsed.volume_id,
                            name: parsed.name,
                            description: parsed.description,
                            include_direction: parsed.include_direction.unwrap_or(false),
                        }))? {
                        CoreOutput::PresetExported(res) => res,
                        _ => unreachable!(),
                    };
                if let Some(path) = output_path {
                    ensure_parent_dir(path)?;
                    fs::write(path, exported.preset_json.as_bytes())
                        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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
                Ok(json!({
                    "name": exported.name,
                    "filename": filename,
                    "preset_json": exported.preset_json,
                    "byte_length": exported.byte_length,
                    "output_path": output_path,
                    "download_url": download_url,
                    "warnings": exported.warnings,
                    "structured_warnings": exported.structured_warnings
                }))
            }
            CraftPresetAction::Apply => {
                reject_some(
                    "action 'apply'",
                    &[
                        ("name", parsed.name.is_some()),
                        ("description", parsed.description.is_some()),
                        ("include_direction", parsed.include_direction.is_some()),
                        ("output_path", parsed.output_path.is_some()),
                    ],
                )?;
                if parsed.path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'path' is disabled over HTTP for security; pass inline 'preset_json' (<= 256 KiB) or 'upload_id' from POST /api/upload",
                    ));
                }
                let sources = usize::from(parsed.preset_json.is_some())
                    + usize::from(parsed.path.is_some())
                    + usize::from(parsed.upload_id.is_some());
                if sources == 0 {
                    return Err(McpToolError::invalid_input(
                        "action 'apply' requires one of 'preset_json', 'upload_id', or 'path' (stdio only)",
                    ));
                }
                if sources > 1 {
                    return Err(McpToolError::invalid_input(
                        "conflicting preset sources; pass exactly one of 'preset_json', 'upload_id', or 'path'",
                    ));
                }
                let preset_json = if let Some(inline) = parsed.preset_json {
                    inline
                } else {
                    let (_, raw_bytes) = resolve_input_bytes_opt(
                        parsed.path.as_deref(),
                        parsed.upload_id.as_deref(),
                        None,
                        Some("preset.quire-preset.json"),
                        http_ctx,
                        Some("preset.quire-preset.json"),
                    )?;
                    if raw_bytes.len() > MAX_PRESET_JSON_BYTES {
                        return Err(McpToolError::invalid_input(format!(
                            "craft preset JSON exceeds maximum {} KiB limit (got {} bytes)",
                            MAX_PRESET_JSON_BYTES / 1024,
                            raw_bytes.len()
                        )));
                    }
                    String::from_utf8(raw_bytes).map_err(|_| {
                        McpToolError::invalid_input(
                            "craft preset file must be valid UTF-8 JSON".to_string(),
                        )
                    })?
                };
                let applied =
                    match self
                        .session
                        .execute(CoreCommand::ApplyPreset(ApplyPresetArgs {
                            preset_json,
                            volume_id: parsed.volume_id,
                            apply_direction: parsed.apply_direction.unwrap_or(false),
                        }))? {
                        CoreOutput::PresetApplied(res) => res,
                        _ => unreachable!(),
                    };
                to_json(applied)
            }
        }
    }

    pub(super) fn tool_generate_calibration_sheet(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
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
            fs::write(path, &pdf)
                .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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
        Ok(json!({
            "output_path": output_path,
            "download_url": download_url,
            "bytes": pdf.len(),
            "pages": 2
        }))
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
