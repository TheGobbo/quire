use std::path::Path;

use serde_json::{Value, json};

use quire_core::command::{CoreCommand, EmptyArgs, GetTracesArgs, SetSessionLimitsArgs};

use crate::mcp::args::{
    AssetIdMcpArgs, RegisterFontMcpArgs, RegisterLocalAssetMcpArgs, RemoveFontsMcpArgs,
    RemoveLocalAssetMcpArgs,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_set_session_limits(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetSessionLimitsArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::SetSessionLimits(parsed))
    }

    pub(super) fn tool_list_local_assets(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        let listing = self.host.assets().list_for_session(&self.session);
        let library = if http_ctx.is_some() {
            json!({
                "library_revision": listing.library_revision,
                "font_upload_targets": quire_core::library_rules::font_upload_targets(&listing.fonts, &[]),
                "fonts": listing.fonts,
                "font_families": listing.font_families,
                "font_digests": listing.font_digests,
                "quarantined_fonts": listing.quarantined_fonts,
                "initials": listing.initials,
                "initial_letters": listing.initial_letters,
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

    fn finish_local_font_reload(&mut self) {
        if self.cjk_fonts_loaded {
            self.host.assets().load_cjk_fonts_into(&mut self.session);
        } else {
            self.recheck_project_font_families();
        }
    }

    pub(super) fn tool_register_font(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: RegisterFontMcpArgs = parse_args(args)?;
        let (filename, bytes) = parsed.input.resolve_bytes(http_ctx, "font.ttf")?;
        let fonts = self.session.archive_font_key();
        let report = self.host.assets().install_font_upload(
            &mut self.session,
            &filename,
            bytes,
            parsed.overwrite,
            parsed.expected_library_revision.as_deref(),
        )?;
        if report.reloaded_session_fonts {
            self.finish_local_font_reload();
        }
        if report.font_rev == self.synced_font_rev.wrapping_add(1) {
            self.synced_font_rev = report.font_rev;
        } else {
            self.sync_library();
        }
        let mut out = json!({
            "filenames": report.filenames,
            "replaced_count": report.replaced_count,
            "project_changed": self.session.archive_font_key() != fonts,
            "faces_added": report.faces_added,
            "skipped_variable_count": report.skipped_variable_count,
            "skipped_corrupt_count": report.skipped_corrupt_count,
            "skipped_corrupt_names": report.skipped_corrupt_names,
            "admission_records": report.admission_records,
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
        let project_changed = self
            .session
            .craft_upload_changes_project(&parsed.asset_id, &bytes);
        let (saved_path, new_rev) = self.host.assets().install_craft_asset_bytes(
            &mut self.session,
            &mut self.library_craft_ids,
            parsed.category.as_str(),
            &parsed.asset_id,
            &filename,
            bytes,
            parsed.overwrite,
            parsed.expected_library_revision.as_deref(),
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
            "filenames": [saved_name],
            "project_changed": project_changed
        });
        // Host filesystem locations are reported to the local stdio client only.
        if http_ctx.is_none()
            && let Some(obj) = out.as_object_mut()
        {
            obj.insert("saved_paths".into(), json!([saved_path]));
        }
        Ok(out)
    }

    pub(super) fn tool_remove_fonts(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: RemoveFontsMcpArgs = parse_args(args)?;
        let fonts = self.session.archive_font_key();
        let revision = self.host.assets().remove_fonts(
            &mut self.session,
            &parsed.filenames,
            &parsed.expected_library_revision,
            parsed.expected_state_version,
        )?;
        self.finish_local_font_reload();
        self.synced_font_rev = revision;
        Ok(json!({
            "removed": true,
            "project_changed": self.session.archive_font_key() != fonts,
            "loaded_font_families": self.session.font_families(),
            "state_version": self.session.state_version(),
        }))
    }

    pub(super) fn tool_remove_local_asset(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: RemoveLocalAssetMcpArgs = parse_args(args)?;
        let category = parsed.category.as_str();
        let fonts = (category == "fonts").then(|| self.session.archive_font_key());
        let (removed, rev) = self.host.assets().remove_asset(
            &mut self.session,
            &mut self.library_craft_ids,
            category,
            &parsed.asset_id,
            parsed.expected_library_revision.as_deref(),
        )?;
        if removed {
            if category == "fonts" {
                self.finish_local_font_reload();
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
            "removed": removed,
            "project_changed": fonts.is_some_and(|before| before != self.session.archive_font_key())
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
        let fonts = self.session.archive_font_key();
        let (reenabled, rev) = assets.reenable_quarantined_font(
            &mut self.session,
            &parsed.asset_id,
            parsed.expected_library_revision.as_deref(),
        )?;
        if reenabled {
            self.finish_local_font_reload();
            self.synced_font_rev = rev;
        }
        Ok(json!({
            "asset_id": parsed.asset_id,
            "reenabled": reenabled,
            "project_changed": self.session.archive_font_key() != fonts,
            "quarantined_fonts": self.host.assets().list_for_session(&self.session).quarantined_fonts,
            "loaded_font_families": self.session.font_families()
        }))
    }

    pub(super) fn tool_get_traces(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GetTracesArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::GetTraces(parsed))
    }
}
