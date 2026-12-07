mod host;
mod images;
mod output;
mod source;
mod text;

#[cfg(test)]
pub(crate) use source::full_importer_registry;

use serde_json::Value;

use super::{HttpContext, McpServer, McpToolError};

impl McpServer {
    pub(super) fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        self.sync_library();
        match name {
            "import_source" => self.tool_import_source(args, http_ctx),
            "append_manuscript" => self.tool_append_manuscript(args, http_ctx),
            "replace_manuscript_source" => self.tool_replace_manuscript_source(args, http_ctx),
            "inspect_structure" => self.tool_inspect_structure(args),
            "get_volume_settings" => self.tool_get_volume_settings(args),
            "organize_literary" => self.tool_organize_literary(args),
            "set_physical_splits" => self.tool_set_physical_splits(args),
            "toggle_node_excluded" => self.tool_toggle_node_excluded(args),
            "read_chapter" => self.tool_read_chapter(args),
            "edit_text" => self.tool_edit_text(args),
            "undo" => self.tool_undo(args),
            "redo" => self.tool_redo(args),
            "inspect_images" => self.tool_inspect_images(args),
            "configure_image" => self.tool_configure_image(args),
            "replace_book_asset" => self.tool_replace_book_asset(args, http_ctx),
            "export_book_assets_zip" => self.tool_export_book_assets_zip(args, http_ctx),
            "set_typography" => self.tool_set_typography(args),
            "set_imposition" => self.tool_set_imposition(args),
            "nudge_trailing_pages" => self.tool_nudge_trailing_pages(args),
            "preview_chapter" => self.tool_preview_chapter(args, http_ctx),
            "compile_book" => self.tool_compile_book(args, http_ctx),
            "impose_pdf" => self.tool_impose_pdf(args, http_ctx),
            "export_test_print" => self.tool_export_test_print(args, http_ctx),
            "export_manuscript" => self.tool_export_manuscript(args, http_ctx),
            "craft_preset" => self.tool_craft_preset(args, http_ctx),
            "generate_calibration_sheet" => self.tool_generate_calibration_sheet(args, http_ctx),
            "set_memory_profile" => self.tool_set_memory_profile(args),
            "set_compile_limit" => self.tool_set_compile_limit(args),
            "project_archive" => self.tool_project_archive(args, http_ctx),
            "bookshelf" => self.tool_bookshelf(args),
            "local_assets" => self.tool_local_assets(args, http_ctx),
            "get_traces" => self.tool_get_traces(args),
            #[cfg(test)]
            "__test_panic" => {
                std::panic::resume_unwind(Box::new("simulated tool panic"));
            }
            other => Err(McpToolError::invalid_input(format!(
                "unknown tool: {other}"
            ))),
        }
    }
}
