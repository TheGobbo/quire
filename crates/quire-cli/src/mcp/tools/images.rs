use std::fs;

use serde_json::{Value, json};

use quire_core::batch_zip::{MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES};
use quire_core::command::{
    ApplyBookAssetBatchCommand, ConfigureImageArgs, CoreCommand, CoreOutput, InspectImagesArgs,
    ReplaceBookAssetCommand, SetImageDpiCapsArgs, StageBookAssetBatchCommand,
};
use quire_core::error::SessionError;
use quire_core::images::{
    AssetBatchPayload, MAX_IMAGE_ASSET_BYTES, StagedBatchFileInput, image_mime_to_ext,
};
use quire_core::library_rules::sanitize_filename;

use crate::mcp::args::{
    ApplyAssetBatchMcpArgs, ExportBookAssetMcpArgs, OutputPathMcpArgs, ReplaceBookAssetMcpArgs,
    StageAssetBatchMcpArgs,
};
use crate::mcp::io::{
    guess_image_mime_from_filename, resolve_input_bytes_opt, resolve_output_path, write_output_file,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError};

impl McpServer {
    pub(super) fn tool_inspect_images(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: InspectImagesArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::InspectImages(parsed))
    }

    pub(super) fn tool_set_image_dpi_caps(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetImageDpiCapsArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::SetImageDpiCaps(parsed))
    }

    pub(super) fn tool_configure_image(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ConfigureImageArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::ConfigureImage(parsed))
    }

    pub(super) fn tool_replace_book_asset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ReplaceBookAssetMcpArgs = parse_args(args)?;
        let (filename_opt, bytes) = parsed.input.resolve_bytes_opt(http_ctx, None)?;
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
        self.run_json_command(CoreCommand::ReplaceBookAsset(ReplaceBookAssetCommand {
            asset_id: parsed.asset_id,
            mime,
            bytes,
            volume_id: parsed.volume_id,
        }))
    }

    pub(super) fn tool_stage_asset_batch(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: StageAssetBatchMcpArgs = parse_args(args)?;
        let payload = if let Some(files) = parsed.files {
            if parsed.input.has_source() {
                return Err(McpToolError::invalid_input(
                    "pass either 'files' or a single ZIP archive source, not both",
                ));
            }
            if files.len() > MAX_BATCH_FILES {
                return Err(McpToolError::invalid_input(format!(
                    "batch contains {} files (maximum {MAX_BATCH_FILES})",
                    files.len()
                )));
            }
            let mut staged = Vec::with_capacity(files.len());
            let mut total_bytes: usize = 0;
            for item in files {
                if item.path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'path' is disabled over HTTP for security",
                    ));
                }
                let has_item_input =
                    item.path.is_some() || item.upload_id.is_some() || item.base64_data.is_some();
                if !has_item_input
                    && item
                        .declared_size_bytes
                        .is_some_and(|n| n > MAX_IMAGE_ASSET_BYTES)
                {
                    staged.push(StagedBatchFileInput {
                        filename: item.filename,
                        mime: item.mime,
                        bytes: Vec::new(),
                        declared_size_bytes: item.declared_size_bytes,
                    });
                    continue;
                }
                // Avoid reading an oversize local stdio file into RAM when core will
                // classify that single row as `too_large`.
                if let Some(local_path) = item.path.as_deref()
                    && item.upload_id.is_none()
                    && item.base64_data.is_none()
                    && let Ok(meta) = fs::metadata(local_path)
                    && meta.len() > MAX_IMAGE_ASSET_BYTES as u64
                {
                    let declared = usize::try_from(meta.len()).unwrap_or(usize::MAX);
                    staged.push(StagedBatchFileInput {
                        filename: item.filename,
                        mime: item.mime,
                        bytes: Vec::new(),
                        declared_size_bytes: Some(declared),
                    });
                    continue;
                }
                let (_, bytes) = resolve_input_bytes_opt(
                    item.path.as_deref(),
                    item.upload_id.as_deref(),
                    item.base64_data.as_deref(),
                    Some(&item.filename),
                    http_ctx,
                    Some(&item.filename),
                )?;
                total_bytes = total_bytes.saturating_add(bytes.len());
                if total_bytes > MAX_BATCH_INPUT_BYTES {
                    return Err(McpToolError::invalid_input(format!(
                        "batch input exceeds the {} MiB limit",
                        MAX_BATCH_INPUT_BYTES / (1024 * 1024)
                    )));
                }
                staged.push(StagedBatchFileInput {
                    filename: item.filename,
                    mime: item.mime,
                    bytes,
                    declared_size_bytes: item.declared_size_bytes,
                });
            }
            AssetBatchPayload::Files(staged)
        } else {
            let (fname_opt, bytes) = parsed
                .input
                .resolve_bytes_opt(http_ctx, Some("illustrations.zip"))?;
            if bytes.len() > MAX_BATCH_INPUT_BYTES {
                return Err(McpToolError::invalid_input(format!(
                    "batch ZIP archive exceeds the {} MiB limit",
                    MAX_BATCH_INPUT_BYTES / (1024 * 1024)
                )));
            }
            AssetBatchPayload::Zip {
                filename: Some(fname_opt.unwrap_or_else(|| "illustrations.zip".into())),
                bytes,
            }
        };
        self.run_json_command(CoreCommand::StageBookAssetBatch(
            StageBookAssetBatchCommand {
                payload,
                volume_id: parsed.volume_id,
            },
        ))
    }

    pub(super) fn tool_apply_asset_batch(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ApplyAssetBatchMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::ApplyBookAssetBatch(
            ApplyBookAssetBatchCommand {
                batch_id: parsed.batch_id,
                dry_run: Some(parsed.dry_run),
                selected_asset_ids: parsed.selected_asset_ids,
                expected_state_version: parsed.expected_state_version,
            },
        ))
    }

    pub(super) fn tool_export_book_assets_zip(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: OutputPathMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        let (zip_bytes, asset_count) =
            match self.session.execute(CoreCommand::ExportBookAssetsZip)? {
                CoreOutput::BookAssetsZip {
                    zip_bytes,
                    asset_count,
                } => (zip_bytes, asset_count),
                _ => unreachable!(),
            };
        if let Some(path) = output_path {
            write_output_file(path, &zip_bytes)?;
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
        let mut out = json!({
            "download_url": download_url,
            "bytes": zip_bytes.len(),
            "asset_count": asset_count
        });
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("output_path".into(), json!(output_path));
        }
        Ok(out)
    }

    pub(super) fn tool_export_book_asset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportBookAssetMcpArgs = parse_args(args)?;
        let output_path = resolve_output_path(
            parsed.output_path.as_deref(),
            http_ctx,
            true,
            "download via returned download_url",
        )?;
        self.session.project()?;
        let (mime, bytes) = self
            .session
            .get_asset(&parsed.asset_id)
            .map(|(m, b)| (m.to_string(), b.to_vec()))
            .ok_or_else(|| SessionError::AssetNotFound(parsed.asset_id.0.clone()))?;
        let safe_mime = quire_core::sanitize_mime_type(&mime, &bytes);
        if let Some(path) = output_path {
            write_output_file(path, &bytes)?;
        }
        let download_url = if let Some(ctx) = http_ctx {
            let ext = image_mime_to_ext(&safe_mime);
            let stem = sanitize_filename(&parsed.asset_id.0);
            let fname = if stem.ends_with(&format!(".{ext}")) {
                stem
            } else {
                format!("{stem}.{ext}")
            };
            let (token, _) = ctx.files.put(&ctx.session_id, &fname, &safe_mime, &bytes)?;
            Some(format!("{}/api/files/{token}", ctx.base_url))
        } else {
            None
        };
        let mut out = json!({
            "asset_id": parsed.asset_id.0,
            "mime": safe_mime,
            "bytes": bytes.len(),
            "download_url": download_url
        });
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("output_path".into(), json!(output_path));
        }
        Ok(out)
    }
}
