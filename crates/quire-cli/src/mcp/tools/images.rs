use std::fs;

use serde_json::{Value, json};

use quire_core::command::{
    ConfigureImageArgs, CoreCommand, CoreOutput, InspectImagesArgs, ReplaceBookAssetCommand,
};

use crate::mcp::args::{ExportBookAssetsZipMcpArgs, ReplaceBookAssetMcpArgs};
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
        match self
            .session
            .execute(CoreCommand::ReplaceBookAsset(ReplaceBookAssetCommand {
                asset_id: parsed.asset_id,
                mime,
                bytes,
                volume_id: parsed.volume_id,
            }))? {
            CoreOutput::BookAssetReplaced(diag) => to_json(diag),
            _ => unreachable!(),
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
