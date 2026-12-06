use std::fs;

use serde_json::{Value, json};

use quire_core::batch_zip::{MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES};
use quire_core::command::{
    ApplyBookAssetBatchCommand, ConfigureImageArgs, CoreCommand, CoreOutput,
    DiscardBookAssetBatchCommand, InspectImagesArgs, ReplaceBookAssetCommand,
    StageBookAssetBatchCommand,
};
use quire_core::images::{AssetBatchPayload, MAX_IMAGE_ASSET_BYTES, StagedBatchFileInput};

use crate::mcp::args::{
    ExportBookAssetsZipMcpArgs, ReplaceAssetBatchAction, ReplaceBookAssetMcpArgs,
};
use crate::mcp::io::{ensure_parent_dir, guess_image_mime_from_filename, resolve_input_bytes_opt};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_inspect_images(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: InspectImagesArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::InspectImages(parsed))? {
            CoreOutput::Images(imgs) => to_json(imgs),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_configure_image(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ConfigureImageArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::ConfigureImage(parsed))? {
            CoreOutput::ImageConfigured { asset_id, spec } => {
                Ok(json!({ "configured": asset_id.0, "spec": spec }))
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_replace_book_asset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ReplaceBookAssetMcpArgs = parse_args(args)?;
        match parsed.batch_action {
            None => {
                if parsed.files.is_some()
                    || parsed.batch_id.is_some()
                    || parsed.selected_asset_ids.is_some()
                    || parsed.expected_state_version.is_some()
                {
                    return Err(McpToolError::invalid_input(
                        "'files', 'batch_id', 'selected_asset_ids', and 'expected_state_version' require 'batch_action'",
                    ));
                }
                let asset_id = parsed.asset_id.ok_or_else(|| {
                    McpToolError::invalid_input(
                        "missing required argument 'asset_id' (or pass batch_action: 'stage'|'apply'|'discard')",
                    )
                })?;
                let (filename_opt, bytes) = resolve_input_bytes_opt(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    None,
                )?;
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
                match self.session.execute(CoreCommand::ReplaceBookAsset(
                    ReplaceBookAssetCommand {
                        asset_id,
                        mime,
                        bytes,
                        volume_id: parsed.volume_id,
                    },
                ))? {
                    CoreOutput::BookAssetReplaced(diag) => to_json(diag),
                    _ => unreachable!(),
                }
            }
            Some(ReplaceAssetBatchAction::Stage) => {
                if parsed.asset_id.is_some()
                    || parsed.batch_id.is_some()
                    || parsed.selected_asset_ids.is_some()
                    || parsed.expected_state_version.is_some()
                {
                    return Err(McpToolError::invalid_input(
                        "'asset_id', 'batch_id', 'selected_asset_ids', and 'expected_state_version' are not valid for batch_action='stage'",
                    ));
                }
                let has_single_input = parsed.path.is_some()
                    || parsed.upload_id.is_some()
                    || parsed.base64_data.is_some();
                let payload = if let Some(files) = parsed.files {
                    if has_single_input {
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
                        let has_item_input = item.path.is_some()
                            || item.upload_id.is_some()
                            || item.base64_data.is_some();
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
                    let (fname_opt, bytes) = resolve_input_bytes_opt(
                        parsed.path.as_deref(),
                        parsed.upload_id.as_deref(),
                        parsed.base64_data.as_deref(),
                        parsed.filename.as_deref(),
                        http_ctx,
                        Some("illustrations.zip"),
                    )?;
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
                match self.session.execute(CoreCommand::StageBookAssetBatch(
                    StageBookAssetBatchCommand {
                        payload,
                        volume_id: parsed.volume_id,
                    },
                ))? {
                    CoreOutput::BookAssetBatchStaged(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            Some(ReplaceAssetBatchAction::Apply) => {
                if parsed.asset_id.is_some()
                    || parsed.files.is_some()
                    || parsed.path.is_some()
                    || parsed.upload_id.is_some()
                    || parsed.base64_data.is_some()
                    || parsed.mime.is_some()
                    || parsed.filename.is_some()
                    || parsed.volume_id.is_some()
                {
                    return Err(McpToolError::invalid_input(
                        "batch_action='apply' only accepts 'batch_id', optional 'selected_asset_ids', and optional 'expected_state_version'",
                    ));
                }
                let batch_id = parsed.batch_id.ok_or_else(|| {
                    McpToolError::invalid_input(
                        "missing required argument 'batch_id' for batch_action='apply'",
                    )
                })?;
                match self.session.execute(CoreCommand::ApplyBookAssetBatch(
                    ApplyBookAssetBatchCommand {
                        batch_id,
                        selected_asset_ids: parsed.selected_asset_ids,
                        expected_state_version: parsed.expected_state_version,
                    },
                ))? {
                    CoreOutput::BookAssetBatchApplied(report) => to_json(report),
                    _ => unreachable!(),
                }
            }
            Some(ReplaceAssetBatchAction::Discard) => {
                if parsed.asset_id.is_some()
                    || parsed.files.is_some()
                    || parsed.path.is_some()
                    || parsed.upload_id.is_some()
                    || parsed.base64_data.is_some()
                    || parsed.mime.is_some()
                    || parsed.filename.is_some()
                    || parsed.volume_id.is_some()
                    || parsed.selected_asset_ids.is_some()
                    || parsed.expected_state_version.is_some()
                {
                    return Err(McpToolError::invalid_input(
                        "batch_action='discard' only accepts optional 'batch_id'",
                    ));
                }
                match self.session.execute(CoreCommand::DiscardBookAssetBatch(
                    DiscardBookAssetBatchCommand {
                        batch_id: parsed.batch_id,
                    },
                ))? {
                    CoreOutput::BookAssetBatchDiscarded { discarded } => {
                        Ok(json!({ "discarded": discarded }))
                    }
                    _ => unreachable!(),
                }
            }
        }
    }

    pub(super) fn tool_export_book_assets_zip(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ExportBookAssetsZipMcpArgs = parse_args(args)?;
        let write_path = parsed.write_path.as_deref();
        if write_path.is_some() && http_ctx.is_some() {
            return Err(McpToolError::invalid_input(
                "server filesystem 'write_path' is disabled over HTTP; download via returned download_url",
            ));
        }
        if write_path.is_none() && http_ctx.is_none() {
            return Err(McpToolError::invalid_input(
                "write_path is required in stdio mode",
            ));
        }
        let (zip_bytes, asset_count) =
            match self.session.execute(CoreCommand::ExportBookAssetsZip)? {
                CoreOutput::BookAssetsZip {
                    zip_bytes,
                    asset_count,
                } => (zip_bytes, asset_count),
                _ => unreachable!(),
            };
        if let Some(path) = write_path {
            ensure_parent_dir(path)?;
            fs::write(path, &zip_bytes)
                .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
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
        Ok(json!({
            "write_path": write_path,
            "download_url": download_url,
            "bytes": zip_bytes.len(),
            "asset_count": asset_count
        }))
    }
}
