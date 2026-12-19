mod host;
mod images;
mod output;
mod source;
mod text;

#[cfg(test)]
pub(crate) use source::full_importer_registry;

use serde_json::Value;

use super::{HttpContext, McpServer, McpToolError, rewrite_unsupported_for_pdf_tool_name};

impl McpServer {
    pub(super) fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        self.sync_library();
        let res = match name {
            "import_source" => self.tool_import_source(args, http_ctx),
            "import_manuscripts" => self.tool_import_manuscripts(args, http_ctx),
            "append_manuscript" => self.tool_append_manuscript(args, http_ctx),
            "stage_replace_manuscript" => self.tool_stage_replace_manuscript(args, http_ctx),
            "apply_replace_manuscript" => self.tool_apply_replace_manuscript(args),
            "discard_staged" => self.tool_discard_staged(args),
            "inspect_structure" => self.tool_inspect_structure(args),
            "get_volume_settings" => self.tool_get_volume_settings(args),
            "group_nodes" => self.tool_group_nodes(args),
            "ungroup_node" => self.tool_ungroup_node(args),
            "update_node" => self.tool_update_node(args),
            "merge_with_previous" => self.tool_merge_with_previous(args),
            "split_chapter_at_heading" => self.tool_split_chapter_at_heading(args),
            "set_explicit_splits" => self.tool_set_explicit_splits(args),
            "auto_split_books" => self.tool_auto_split_books(args),
            "read_chapter" => self.tool_read_chapter(args),
            "edit_block" => self.tool_edit_block(args),
            "delete_blocks" => self.tool_delete_blocks(args),
            "replace_text" => self.tool_replace_text(args),
            "smart_typography" => self.tool_smart_typography(args),
            "undo" => self.tool_undo(args),
            "redo" => self.tool_redo(args),
            "inspect_images" => self.tool_inspect_images(args),
            "configure_image" => self.tool_configure_image(args),
            "set_image_dpi_caps" => self.tool_set_image_dpi_caps(args),
            "replace_book_asset" => self.tool_replace_book_asset(args, http_ctx),
            "stage_asset_batch" => self.tool_stage_asset_batch(args, http_ctx),
            "apply_asset_batch" => self.tool_apply_asset_batch(args),
            "export_book_assets_zip" => self.tool_export_book_assets_zip(args, http_ctx),
            "export_book_asset" => self.tool_export_book_asset(args, http_ctx),
            "set_typography" => self.tool_set_typography(args),
            "set_imposition" => self.tool_set_imposition(args),
            "reset_settings" => self.tool_reset_settings(args),
            "preview_imposition" => self.tool_preview_imposition(args),
            "nudge_trailing_pages" => self.tool_nudge_trailing_pages(args),
            "preview_chapter" => self.tool_preview_chapter(args, http_ctx),
            "compile_book" => self.tool_compile_book(args, http_ctx),
            "impose_pdf" => self.tool_impose_pdf(args, http_ctx),
            "export_test_print" => self.tool_export_test_print(args, http_ctx),
            "export_manuscript" => self.tool_export_manuscript(args, http_ctx),
            "export_preset" => self.tool_export_preset(args, http_ctx),
            "inspect_preset" => self.tool_inspect_preset(args),
            "apply_preset" => self.tool_apply_preset(args, http_ctx),
            "generate_calibration_sheet" => self.tool_generate_calibration_sheet(args, http_ctx),
            "set_session_limits" => self.tool_set_session_limits(args),
            "save_project_archive" => self.tool_save_project_archive(args, http_ctx),
            "load_project_archive" => self.tool_load_project_archive(args, http_ctx),
            "close_project" => self.tool_close_project(args, http_ctx),
            "list_bookshelf" => self.tool_list_bookshelf(args),
            "save_to_bookshelf" => self.tool_save_to_bookshelf(args),
            "open_from_bookshelf" => self.tool_open_from_bookshelf(args),
            "delete_from_bookshelf" => self.tool_delete_from_bookshelf(args),
            "list_local_assets" => self.tool_list_local_assets(args, http_ctx),
            "register_font" => self.tool_register_font(args, http_ctx),
            "register_local_asset" => self.tool_register_local_asset(args, http_ctx),
            "remove_fonts" => self.tool_remove_fonts(args),
            "remove_local_asset" => self.tool_remove_local_asset(args),
            "reenable_font" => self.tool_reenable_font(args),
            "get_traces" => self.tool_get_traces(args),
            #[cfg(test)]
            "__test_panic" => {
                std::panic::resume_unwind(Box::new("simulated tool panic"));
            }
            other => Err(McpToolError::invalid_input(format!(
                "unknown tool: {other}"
            ))),
        };
        res.map_err(|mut err| {
            rewrite_unsupported_for_pdf_tool_name(&mut err, name);
            err
        })
    }
}
