use std::path::Path;

use serde_json::{Value, json};

use quire_core::command::{
    CoreCommand, EmptyArgs, GetTracesArgs, SetCompileLimitArgs, SetMemoryProfileArgs,
};

use crate::mcp::args::{
    AssetIdMcpArgs, RegisterFontMcpArgs, RegisterLocalAssetMcpArgs, RemoveLocalAssetMcpArgs,
    SetSessionLimitsMcpArgs,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_set_session_limits(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetSessionLimitsMcpArgs = parse_args(args)?;
        if let Some(profile) = parsed.memory_profile {
            self.session
                .execute(CoreCommand::SetMemoryProfile(SetMemoryProfileArgs {
                    profile,
                }))?;
        }
        if let Some(max_pages) = parsed.max_compile_pages {
            self.session
                .execute(CoreCommand::SetCompileLimit(SetCompileLimitArgs {
                    max_pages,
                }))?;
        }
        let (eff_words, eff_pages) = self.session.effective_compile_limits_info();
        Ok(json!({
            "memory_profile": self.session.memory_profile(),
            "max_compile_pages": self.session.max_compile_pages_override(),
            "effective_max_pages": (eff_pages != usize::MAX).then_some(eff_pages),
            "effective_max_words": (eff_words != usize::MAX).then_some(eff_words)
        }))
    }

    pub(super) fn tool_list_local_assets(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        let listing = self.host.assets().list();
        let library = if http_ctx.is_some() {
            json!({
                "fonts": listing.fonts,
                "font_families": listing.font_families,
                "font_digests": listing.font_digests,
                "quarantined_fonts": listing.quarantined_fonts,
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

    pub(super) fn tool_register_font(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: RegisterFontMcpArgs = parse_args(args)?;
        let (filename, bytes) = parsed.input.resolve_bytes(http_ctx, "font.ttf")?;
        let report = self.host.assets().install_font_upload(
            &mut self.session,
            &filename,
            bytes,
            parsed.overwrite,
        )?;
        if report.font_rev == self.synced_font_rev.wrapping_add(1) {
            self.synced_font_rev = report.font_rev;
        } else {
            self.sync_library();
        }
        let mut out = json!({
            "filenames": report.filenames,
            "faces_added": report.faces_added,
            "skipped_variable_count": report.skipped_variable_count,
            "loaded_font_families": self.session.font_families()
        });
        // Host filesystem locations are reported to the local stdio client only.
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("saved_paths".into(), json!(report.saved_paths));
        }
        Ok(out)
    }

    pub(super) fn tool_register_local_asset(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: RegisterLocalAssetMcpArgs = parse_args(args)?;
        let (filename, bytes) = parsed.input.resolve_bytes(http_ctx, "asset.png")?;
        let (saved_path, new_rev) = self.host.assets().install_craft_asset_bytes(
            &mut self.session,
            &mut self.library_craft_ids,
            parsed.category.as_str(),
            &parsed.asset_id,
            &filename,
            bytes,
            parsed.overwrite,
        )?;
        if new_rev == self.synced_craft_rev.wrapping_add(1) {
            self.synced_craft_rev = new_rev;
        } else {
            self.sync_library();
        }
        let saved_name = Path::new(&saved_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut out = json!({
            "category": parsed.category.as_str(),
            "asset_id": parsed.asset_id,
            "filenames": [saved_name]
        });
        // Host filesystem locations are reported to the local stdio client only.
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("saved_paths".into(), json!([saved_path]));
        }
        Ok(out)
    }

    pub(super) fn tool_remove_local_asset(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: RemoveLocalAssetMcpArgs = parse_args(args)?;
        let category = parsed.category.as_str();
        let (removed, rev) = self.host.assets().remove_asset(
            &mut self.session,
            &mut self.library_craft_ids,
            category,
            &parsed.asset_id,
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
            "asset_id": parsed.asset_id,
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

    pub(super) fn tool_reenable_font(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: AssetIdMcpArgs = parse_args(args)?;
        let assets = self.host.assets();
        let (reenabled, rev) =
            assets.reenable_quarantined_font(&mut self.session, &parsed.asset_id)?;
        if reenabled {
            self.synced_font_rev = rev;
        }
        Ok(json!({
            "asset_id": parsed.asset_id,
            "reenabled": reenabled,
            "quarantined_fonts": assets.list().quarantined_fonts,
            "loaded_font_families": self.session.font_families()
        }))
    }

    pub(super) fn tool_get_traces(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GetTracesArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::GetTraces(parsed))
    }
}
