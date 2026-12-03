use serde_json::{Value, json};

use quire_core::command::{
    CoreCommand, CoreOutput, GetTracesArgs, SetCompileLimitArgs, SetMemoryProfileArgs, reject_some,
};

use crate::mcp::args::{LocalAssetsAction, LocalAssetsCategory, LocalAssetsMcpArgs};
use crate::mcp::io::resolve_input_bytes;
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, require_host_write_allowed, to_json};

impl McpServer {
    pub(super) fn tool_set_memory_profile(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetMemoryProfileArgs = parse_args(args)?;
        match self
            .session
            .execute(CoreCommand::SetMemoryProfile(parsed))?
        {
            CoreOutput::MemoryProfileSet(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_set_compile_limit(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        require_host_write_allowed(http_ctx, "Compile-limit override")?;
        let parsed: SetCompileLimitArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::SetCompileLimit(parsed))? {
            CoreOutput::CompileLimitSet(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_local_assets(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: LocalAssetsMcpArgs = parse_args(args)?;
        let assets = self.host.assets();
        match parsed.action {
            LocalAssetsAction::List => {
                reject_some(
                    "action 'list'",
                    &[
                        ("category", parsed.category.is_some()),
                        ("asset_id", parsed.asset_id.is_some()),
                        ("overwrite", parsed.overwrite.is_some()),
                        ("path", parsed.path.is_some()),
                        ("upload_id", parsed.upload_id.is_some()),
                        ("base64_data", parsed.base64_data.is_some()),
                        ("filename", parsed.filename.is_some()),
                    ],
                )?;
                let listing = assets.list();
                let library = if http_ctx.is_some() {
                    json!({
                        "fonts": listing.fonts,
                        "font_families": listing.font_families,
                        "initials": listing.initials,
                        "ornaments": listing.ornaments,
                        "pages": listing.pages
                    })
                } else {
                    to_json(listing)?
                };
                Ok(json!({
                    "library": library,
                    "loaded_font_families": self.session.font_families()
                }))
            }
            LocalAssetsAction::RegisterFont => {
                reject_some(
                    "action 'register_font'",
                    &[("asset_id", parsed.asset_id.is_some())],
                )?;
                if let Some(cat) = parsed.category
                    && cat != LocalAssetsCategory::Fonts
                {
                    return Err(McpToolError::invalid_input(
                        "category must be 'fonts' for action 'register_font'",
                    ));
                }
                require_host_write_allowed(http_ctx, "local_assets register_font")?;
                let overwrite = parsed.overwrite.unwrap_or(false);
                let (filename, bytes) = resolve_input_bytes(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    "font.ttf",
                )?;
                let report =
                    assets.install_font_upload(&mut self.session, &filename, bytes, overwrite)?;
                // Host filesystem locations are reported to the local stdio client only.
                let saved_first = if http_ctx.is_none() {
                    report.saved_paths.first().cloned()
                } else {
                    None
                };
                if report.font_rev == self.synced_font_rev.wrapping_add(1) {
                    self.synced_font_rev = report.font_rev;
                } else {
                    self.sync_library();
                }
                let first_filename = report.filenames.first().cloned();
                Ok(json!({
                    "saved_path": saved_first,
                    "filename": first_filename,
                    "filenames": report.filenames,
                    "faces_added": report.faces_added,
                    "skipped_variable_count": report.skipped_variable_count,
                    "loaded_font_families": self.session.font_families()
                }))
            }
            LocalAssetsAction::RegisterAsset => {
                let category = parsed
                    .category
                    .ok_or_else(|| {
                        McpToolError::invalid_input("missing required string field 'category'")
                    })?
                    .as_str();
                let asset_id = parsed.asset_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'asset_id'")
                })?;
                require_host_write_allowed(http_ctx, "local_assets register_asset")?;
                let overwrite = parsed.overwrite.unwrap_or(false);
                let (filename, bytes) = resolve_input_bytes(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    "asset.png",
                )?;
                let (saved_path, new_rev) = assets.install_craft_asset_bytes(
                    &mut self.session,
                    &mut self.library_craft_ids,
                    category,
                    asset_id,
                    &filename,
                    bytes,
                    overwrite,
                )?;
                // Host filesystem locations are reported to the local stdio client only.
                let saved = http_ctx.is_none().then_some(saved_path);
                if new_rev == self.synced_craft_rev.wrapping_add(1) {
                    self.synced_craft_rev = new_rev;
                } else {
                    self.sync_library();
                }
                Ok(json!({ "saved_path": saved, "asset_id": asset_id }))
            }
            LocalAssetsAction::Remove => {
                reject_some(
                    "action 'remove'",
                    &[
                        ("overwrite", parsed.overwrite.is_some()),
                        ("path", parsed.path.is_some()),
                        ("upload_id", parsed.upload_id.is_some()),
                        ("base64_data", parsed.base64_data.is_some()),
                        ("filename", parsed.filename.is_some()),
                    ],
                )?;
                let category = parsed
                    .category
                    .ok_or_else(|| {
                        McpToolError::invalid_input("missing required string field 'category'")
                    })?
                    .as_str();
                let asset_id = parsed.asset_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'asset_id'")
                })?;
                require_host_write_allowed(http_ctx, "local_assets remove")?;
                let (removed, rev) = assets.remove_asset(
                    &mut self.session,
                    &mut self.library_craft_ids,
                    category,
                    asset_id,
                )?;
                if removed {
                    if category == "fonts" {
                        self.synced_font_rev = rev;
                    } else if rev == self.synced_craft_rev.wrapping_add(1) {
                        self.synced_craft_rev = rev;
                    } else {
                        self.sync_library();
                    }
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
        }
    }

    pub(super) fn tool_get_traces(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GetTracesArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::GetTraces(parsed))? {
            CoreOutput::Traces(bundle) => to_json(bundle),
            _ => unreachable!(),
        }
    }
}
