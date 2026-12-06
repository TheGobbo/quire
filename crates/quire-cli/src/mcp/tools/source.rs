use std::fs;

use serde_json::{Value, json};

use quire_core::command::reject_some;
use quire_core::importer::ImporterRegistry;
use quire_import_epub::EpubImporter;

use crate::mcp::args::{
    BookshelfAction, BookshelfMcpArgs, ImportSourceMcpArgs, ProjectArchiveAction,
    ProjectArchiveMcpArgs,
};
use crate::mcp::io::{ensure_parent_dir, resolve_input_bytes, resolve_input_bytes_opt};
use crate::mcp::validate::parse_args;
use crate::mcp::{HttpContext, McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_import_source(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ImportSourceMcpArgs = parse_args(args)?;
        let (filename_opt, bytes) = resolve_input_bytes_opt(
            parsed.path.as_deref(),
            parsed.upload_id.as_deref(),
            parsed.base64_data.as_deref(),
            parsed.filename.as_deref(),
            http_ctx,
            None,
        )?;
        let registry = ImporterRegistry::new().with_importer(EpubImporter);
        let report =
            self.session
                .import_with_registry(&registry, filename_opt.as_deref(), bytes)?;
        self.active_bookshelf_id = None;
        self.cached_source_pdf_token = None;
        let (_, craft_rev) = self
            .host
            .assets()
            .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
        self.synced_craft_rev = craft_rev;
        to_json(report)
    }

    pub(super) fn tool_project_archive(
        &mut self,
        args: &Value,
        http_ctx: Option<&HttpContext>,
    ) -> Result<Value, McpToolError> {
        let parsed: ProjectArchiveMcpArgs = parse_args(args)?;
        match parsed.action {
            ProjectArchiveAction::Save => {
                reject_some(
                    "action 'save'",
                    &[
                        ("upload_id", parsed.upload_id.is_some()),
                        ("base64_data", parsed.base64_data.is_some()),
                        ("filename", parsed.filename.is_some()),
                    ],
                )?;
                let path = parsed.path.as_deref();
                if path.is_some() && http_ctx.is_some() {
                    return Err(McpToolError::invalid_input(
                        "server filesystem 'path' is disabled over HTTP; use the returned download_url",
                    ));
                }
                if path.is_none() && http_ctx.is_none() {
                    return Err(McpToolError::invalid_input(
                        "path is required in stdio mode",
                    ));
                }
                let embed_system_fonts = parsed.include_system_fonts.unwrap_or(true);
                let exported = self
                    .session
                    .export_project_archive_with_options(embed_system_fonts)?;
                if let Some(p) = path {
                    ensure_parent_dir(p)?;
                    fs::write(p, &exported.bytes)
                        .map_err(|e| McpToolError::io_error(format!("write '{p}': {e}")))?;
                }
                let download_url = if let Some(ctx) = http_ctx {
                    let fname = self.project_download_slug("project.quire");
                    let (token, _) = ctx.files.put(
                        &ctx.session_id,
                        &fname,
                        "application/octet-stream",
                        &exported.bytes,
                    )?;
                    Some(format!("{}/api/files/{token}", ctx.base_url))
                } else {
                    None
                };
                Ok(json!({
                    "saved_path": path,
                    "download_url": download_url,
                    "bytes": exported.bytes.len(),
                    "warnings": exported.warnings,
                    "structured_warnings": exported.structured_warnings
                }))
            }
            ProjectArchiveAction::Load => {
                reject_some(
                    "action 'load'",
                    &[(
                        "include_system_fonts",
                        parsed.include_system_fonts.is_some(),
                    )],
                )?;
                let (_, bytes) = resolve_input_bytes(
                    parsed.path.as_deref(),
                    parsed.upload_id.as_deref(),
                    parsed.base64_data.as_deref(),
                    parsed.filename.as_deref(),
                    http_ctx,
                    "project.quire",
                )?;
                let report = self.session.load_project_archive(&bytes)?;
                self.active_bookshelf_id = None;
                self.cached_source_pdf_token = None;
                let (_, craft_rev) = self
                    .host
                    .assets()
                    .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
                self.synced_craft_rev = craft_rev;
                to_json(report)
            }
        }
    }

    pub(super) fn tool_bookshelf(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: BookshelfMcpArgs = parse_args(args)?;
        let shelf = self.host.bookshelf();
        match parsed.action {
            BookshelfAction::List => {
                reject_some(
                    "action 'list'",
                    &[
                        ("project_id", parsed.project_id.is_some()),
                        ("label", parsed.label.is_some()),
                        ("checkpoint", parsed.checkpoint.is_some()),
                    ],
                )?;
                let entries = shelf.list();
                Ok(json!({ "projects": entries }))
            }
            BookshelfAction::Save => {
                reject_some(
                    "action 'save'",
                    &[("checkpoint", parsed.checkpoint.is_some())],
                )?;
                // The store reports failures as strings: checking here keeps the `no_project` code.
                self.session.project()?;
                let effective_id = parsed
                    .project_id
                    .as_deref()
                    .or(self.active_bookshelf_id.as_deref());
                let entry = shelf.save(&mut self.session, effective_id, parsed.label.as_deref())?;
                self.active_bookshelf_id = Some(entry.project_id.clone());
                to_json(entry)
            }
            BookshelfAction::Open => {
                reject_some("action 'open'", &[("label", parsed.label.is_some())])?;
                let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'project_id'")
                })?;
                let report =
                    shelf.open(&mut self.session, project_id, parsed.checkpoint.as_deref())?;
                self.active_bookshelf_id = Some(project_id.to_string());
                self.cached_source_pdf_token = None;
                let (_, craft_rev) = self
                    .host
                    .assets()
                    .load_craft_assets_into(&mut self.session, &mut self.library_craft_ids);
                self.synced_craft_rev = craft_rev;
                to_json(report)
            }
            BookshelfAction::Delete => {
                reject_some(
                    "action 'delete'",
                    &[
                        ("label", parsed.label.is_some()),
                        ("checkpoint", parsed.checkpoint.is_some()),
                    ],
                )?;
                let project_id = parsed.project_id.as_deref().ok_or_else(|| {
                    McpToolError::invalid_input("missing required string field 'project_id'")
                })?;
                let deleted = shelf.delete(project_id)?;
                if deleted && self.active_bookshelf_id.as_deref() == Some(project_id) {
                    self.active_bookshelf_id = None;
                }
                Ok(json!({ "project_id": project_id, "deleted": deleted }))
            }
        }
    }
}
