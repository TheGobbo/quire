use std::sync::Once;

use wasm_bindgen::prelude::*;

use quire_core::diagnostics::classify_warnings;
use quire_core::edit::{ReplaceOptions, SampleWindow, SmartTypographyOptions};
use quire_core::error::{SessionError, format_error_chain};
use quire_core::images::validate_image_bytes;
use quire_core::importer::{ImporterRegistry, SniffedSource};
use quire_core::impose::{
    ImpositionPreviewQuery, ImpositionSpec, is_pdf_bytes, preview_imposition,
};
use quire_core::model::{AssetId, ImageSpecPatch, NodeId, NodeKind, QUIRE_VERSION};
use quire_core::session::{ImpositionPatch, QuireSession, SewingMarksPatch, TypographyPatch};
use quire_core::structure::PhysicalSplitSpec;
use quire_core::typeset::{MemoryProfile, PreviewFormat};
use quire_import_epub::EpubImporter;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}

#[wasm_bindgen(inline_js = "
export function record_last_panic(msg) {
  globalThis.__quireLastPanic = msg;
}
")]
extern "C" {
    fn record_last_panic(msg: &str);
}

static PANIC_HOOK_INIT: Once = Once::new();

fn install_panic_hook() {
    PANIC_HOOK_INIT.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let msg = format!("{info}");
            record_last_panic(&msg);
            console_error(&format!("[quire-wasm panic] {msg}"));
        }));
    });
}

fn session_err(err: SessionError) -> JsValue {
    JsValue::from_str(&format_error_chain(&err))
}

fn parse_scope(scope_node_ids_json: Option<String>) -> Result<Option<Vec<NodeId>>, JsValue> {
    scope_node_ids_json
        .map(|raw| serde_json::from_str(&raw).map_err(|e| JsValue::from_str(&e.to_string())))
        .transpose()
}

/// Optional JSON options; absent means every default.
fn parse_options<T: serde::de::DeserializeOwned + Default>(
    options_json: Option<String>,
) -> Result<T, JsValue> {
    match options_json {
        Some(raw) => serde_json::from_str(&raw).map_err(|e| JsValue::from_str(&e.to_string())),
        None => Ok(T::default()),
    }
}

#[wasm_bindgen]
pub fn quire_version() -> String {
    QUIRE_VERSION.to_string()
}

/// Stateful browser-side handle backed by the exact same `QuireSession` command bus
/// as the local native binary and MCP server.
#[wasm_bindgen]
pub struct WasmQuireSession {
    inner: QuireSession,
    last_imposed: Option<(u32, Vec<u8>)>,
}

#[wasm_bindgen]
impl WasmQuireSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        install_panic_hook();
        Self {
            inner: QuireSession::new(),
            last_imposed: None,
        }
    }

    pub fn add_font_bytes(&mut self, font_bytes: &[u8]) -> usize {
        self.inner.add_font_bytes(font_bytes.to_vec())
    }

    /// Registers a user-supplied font file so it is embedded when exporting `.quire` archives
    /// if referenced by the project's typography.
    pub fn add_user_font_bytes(&mut self, name: &str, font_bytes: &[u8]) -> usize {
        self.inner.add_user_font_bytes(name, font_bytes.to_vec())
    }

    pub fn clear_fonts(&mut self) {
        self.inner.clear_fonts();
    }

    pub fn font_families(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.inner.font_families())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn has_project(&self) -> bool {
        self.inner.has_project()
    }

    pub fn set_memory_profile(&mut self, profile: &str) -> Result<(), JsValue> {
        let parsed = MemoryProfile::from_str_opt(profile).ok_or_else(|| {
            session_err(SessionError::InvalidInput(format!(
                "unknown memory profile '{profile}'; expected 'low_memory', 'balanced', or 'fast'"
            )))
        })?;
        self.inner.set_memory_profile(parsed);
        if parsed == MemoryProfile::LowMemory {
            self.last_imposed = None;
        }
        Ok(())
    }

    pub fn set_max_compile_pages_override(&mut self, max_pages: Option<usize>) {
        self.inner.set_max_compile_pages_override(max_pages);
    }

    pub fn validate_image_asset(&self, mime: &str, bytes: &[u8]) -> Result<(), JsValue> {
        validate_image_bytes(mime, bytes)
            .map(|_| ())
            .map_err(|e| session_err(SessionError::InvalidInput(e)))
    }

    pub fn add_custom_asset(
        &mut self,
        id: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        let aid = self
            .inner
            .add_custom_asset(id, mime, bytes.to_vec())
            .map_err(session_err)?;
        Ok(aid.0)
    }

    pub fn ensure_custom_asset(
        &mut self,
        id: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<(), JsValue> {
        validate_image_bytes(mime, bytes)
            .map_err(|e| session_err(SessionError::InvalidInput(e)))?;
        self.inner.ensure_custom_asset(id, mime, bytes.to_vec());
        Ok(())
    }

    pub fn remove_custom_asset(&mut self, id: &str) -> bool {
        self.inner.remove_custom_asset(&AssetId(id.to_string()))
    }

    pub fn custom_asset_ids(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.inner.custom_asset_ids())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn get_asset_mime(&self, asset_id: &str) -> Result<String, JsValue> {
        self.inner
            .get_asset(&AssetId(asset_id.to_string()))
            .map(|(mime, _)| mime.to_string())
            .ok_or_else(|| session_err(SessionError::AssetNotFound(asset_id.to_string())))
    }

    pub fn get_asset_bytes(&self, asset_id: &str) -> Result<Vec<u8>, JsValue> {
        self.inner
            .get_asset(&AssetId(asset_id.to_string()))
            .map(|(_, bytes)| bytes.to_vec())
            .ok_or_else(|| session_err(SessionError::AssetNotFound(asset_id.to_string())))
    }

    pub fn import_epub(&mut self, epub_bytes: Vec<u8>) -> Result<String, JsValue> {
        self.import_epub_named("book.epub", epub_bytes)
    }

    /// Sniffs `bytes` (and `filename`) identically to the native MCP `import_source` path,
    /// dispatching to either pre-typeset PDF import or EPUB import and recording privacy-safe
    /// (filename-free) pre-parse rejections into the engine trace buffer.
    pub fn import_source_named(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let registry = ImporterRegistry::new().with_importer(EpubImporter);
        let report = self
            .inner
            .import_with_registry(&registry, Some(filename), bytes)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Imports an EPUB source with filename/magic validation; refuses PDFs instead of silently
    /// switching source modes.
    pub fn import_epub_named(
        &mut self,
        filename: &str,
        epub_bytes: Vec<u8>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let registry = ImporterRegistry::new().with_importer(EpubImporter);
        let report = match registry.sniff(Some(filename), &epub_bytes) {
            Ok(SniffedSource::Literary(imp)) => self
                .inner
                .import_source(imp, &epub_bytes)
                .map_err(session_err)?,
            Ok(SniffedSource::Pdf) => {
                let trace_err = SessionError::InvalidInput(
                    "source file is not a valid ZIP/EPUB archive".into(),
                );
                self.inner.record_trace_error("import_source", &trace_err);
                return Err(session_err(SessionError::InvalidInput(format!(
                    "file '{filename}' is not a valid ZIP/EPUB archive"
                ))));
            }
            Err(rej) => {
                self.inner
                    .record_trace_error(rej.op, &SessionError::InvalidInput(rej.trace_message));
                return Err(session_err(SessionError::InvalidInput(rej.user_message)));
            }
        };
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn import_pdf(&mut self, pdf_bytes: Vec<u8>) -> Result<String, JsValue> {
        if !is_pdf_bytes(&pdf_bytes) {
            let err = SessionError::InvalidInput("file is not a valid PDF document".into());
            self.inner.record_trace_error("import_pdf", &err);
            return Err(session_err(err));
        }
        self.last_imposed = None;
        let report = self
            .inner
            .import_pdf(None, pdf_bytes)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Imports a pre-typeset PDF with filename/magic validation; refuses EPUBs instead of silently
    /// switching source modes.
    pub fn import_pdf_named(
        &mut self,
        filename: &str,
        pdf_bytes: Vec<u8>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let registry = ImporterRegistry::new().with_importer(EpubImporter);
        let report = match registry.sniff(Some(filename), &pdf_bytes) {
            Ok(SniffedSource::Pdf) => self
                .inner
                .import_pdf(Some(filename), pdf_bytes)
                .map_err(session_err)?,
            Ok(SniffedSource::Literary(_)) => {
                let trace_err =
                    SessionError::InvalidInput("source file is not a valid PDF document".into());
                self.inner.record_trace_error("import_pdf", &trace_err);
                return Err(session_err(SessionError::InvalidInput(format!(
                    "file '{filename}' is not a valid PDF document"
                ))));
            }
            Err(rej) => {
                self.inner
                    .record_trace_error(rej.op, &SessionError::InvalidInput(rej.trace_message));
                return Err(session_err(SessionError::InvalidInput(rej.user_message)));
            }
        };
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn inspect_structure(&self, offset: usize, limit: usize) -> Result<String, JsValue> {
        let report = self
            .inner
            .inspect_structure(offset, limit)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn get_volume_settings(&self, volume_id: u32) -> Result<String, JsValue> {
        let view = self
            .inner
            .get_volume_settings(volume_id)
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn organize_literary_group(
        &mut self,
        kind_json: &str,
        title: &str,
        member_ids_json: &str,
    ) -> Result<u32, JsValue> {
        let kind: NodeKind =
            serde_json::from_str(kind_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let member_ids: Vec<NodeId> =
            serde_json::from_str(member_ids_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let new_id = self
            .inner
            .group_literary(kind, title.to_string(), &member_ids)
            .map_err(session_err)?;
        Ok(new_id.0)
    }

    pub fn ungroup_literary(&mut self, container_id: u32) -> Result<usize, JsValue> {
        self.inner
            .ungroup_literary(NodeId(container_id))
            .map_err(session_err)
    }

    pub fn undo(&mut self) -> Result<String, JsValue> {
        let report = self.inner.undo().map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn redo(&mut self) -> Result<String, JsValue> {
        let report = self.inner.redo().map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn update_node(
        &mut self,
        node_id: u32,
        title: Option<String>,
        kind_json: Option<String>,
    ) -> Result<(), JsValue> {
        let kind: Option<NodeKind> = match kind_json {
            Some(ref raw) => {
                Some(serde_json::from_str(raw).map_err(|e| JsValue::from_str(&e.to_string()))?)
            }
            None => None,
        };
        self.inner
            .update_node(NodeId(node_id), title, kind)
            .map_err(session_err)
    }

    pub fn set_physical_splits(&mut self, splits_json: &str) -> Result<String, JsValue> {
        let specs: Vec<PhysicalSplitSpec> =
            serde_json::from_str(splits_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let vols = self.inner.set_physical_splits(specs).map_err(session_err)?;
        serde_json::to_string(&vols).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn auto_split_volumes(
        &mut self,
        node_ids_json: Option<String>,
        target_pages: usize,
        title_prefix: Option<String>,
        subtitle_pattern: Option<String>,
        respect_containers: bool,
    ) -> Result<String, JsValue> {
        let node_ids: Option<Vec<NodeId>> = match node_ids_json {
            Some(ref raw) => {
                Some(serde_json::from_str(raw).map_err(|e| JsValue::from_str(&e.to_string()))?)
            }
            None => None,
        };
        let vols = self
            .inner
            .auto_split_volumes(
                node_ids,
                target_pages,
                title_prefix.as_deref(),
                subtitle_pattern.as_deref(),
                respect_containers,
            )
            .map_err(session_err)?;
        serde_json::to_string(&vols).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn read_chapter(
        &self,
        node_id: u32,
        offset: usize,
        limit: usize,
    ) -> Result<String, JsValue> {
        let view = self
            .inner
            .read_chapter(NodeId(node_id), offset, limit)
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn edit_block(
        &mut self,
        node_id: u32,
        block_index: usize,
        new_text: &str,
    ) -> Result<String, JsValue> {
        let res = self
            .inner
            .edit_block(NodeId(node_id), block_index, new_text.to_string())
            .map_err(session_err)?;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn delete_block(&mut self, node_id: u32, block_index: usize) -> Result<(), JsValue> {
        self.inner
            .delete_block(NodeId(node_id), block_index)
            .map_err(session_err)
    }

    pub fn delete_blocks(&mut self, node_id: u32, indices_json: &str) -> Result<usize, JsValue> {
        let indices: Vec<usize> =
            serde_json::from_str(indices_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.inner
            .delete_blocks(NodeId(node_id), &indices)
            .map_err(session_err)
    }

    /// `options_json` (optional): `{ "whole_word": bool, "samples": { node_id, offset, limit } }`.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_text(
        &mut self,
        scope_node_ids_json: Option<String>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        dry_run: bool,
        include_titles: bool,
        options_json: Option<String>,
    ) -> Result<String, JsValue> {
        #[derive(serde::Deserialize, Default)]
        #[serde(deny_unknown_fields)]
        struct Extra {
            #[serde(default)]
            whole_word: bool,
            #[serde(default)]
            samples: SampleWindow,
        }
        let scope = parse_scope(scope_node_ids_json)?;
        let extra: Extra = parse_options(options_json)?;
        let opts = ReplaceOptions {
            case_sensitive,
            include_titles,
            whole_word: extra.whole_word,
            samples: extra.samples,
        };
        let report = self
            .inner
            .replace_text_with(scope.as_deref(), find, replace, &opts, dry_run)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// `options_json` (optional): `{ "rules": ["dashes", ...], "samples": { node_id, offset, limit } }`.
    pub fn apply_smart_typography(
        &mut self,
        scope_node_ids_json: Option<String>,
        dry_run: bool,
        options_json: Option<String>,
    ) -> Result<String, JsValue> {
        let scope = parse_scope(scope_node_ids_json)?;
        let opts: SmartTypographyOptions = parse_options(options_json)?;
        let report = self
            .inner
            .apply_smart_typography_with(scope.as_deref(), dry_run, &opts)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn inspect_images(&self, volume_id: u32) -> Result<String, JsValue> {
        let imgs = self.inner.inspect_images(volume_id).map_err(session_err)?;
        serde_json::to_string(&imgs).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn configure_image(&mut self, asset_id: &str, patch_json: &str) -> Result<String, JsValue> {
        let patch: ImageSpecPatch =
            serde_json::from_str(patch_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let updated = self
            .inner
            .configure_image(AssetId(asset_id.to_string()), patch)
            .map_err(session_err)?;
        serde_json::to_string(&updated).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn replace_book_asset(
        &mut self,
        asset_id: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let diag = self
            .inner
            .replace_book_asset(&AssetId(asset_id.to_string()), mime, bytes.to_vec())
            .map_err(session_err)?;
        serde_json::to_string(&diag).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn export_book_assets_zip(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.export_book_assets_zip().map_err(session_err)
    }

    pub fn set_typography(&mut self, volume_id: u32, patch_json: &str) -> Result<String, JsValue> {
        let patch: TypographyPatch =
            serde_json::from_str(patch_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let view = self
            .inner
            .set_typography(volume_id, patch)
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn set_imposition(&mut self, volume_id: u32, patch_json: &str) -> Result<String, JsValue> {
        let patch: ImpositionPatch =
            serde_json::from_str(patch_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let view = self
            .inner
            .set_imposition(volume_id, patch)
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn nudge_trailing_pages(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
    ) -> Result<String, JsValue> {
        let report = self
            .inner
            .nudge_trailing_pages(volume_id, max_leading_delta_pt, max_tracking_em, dry_run)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Fast single-chapter preview rendered to vector SVGs (instant typography feedback in browser).
    pub fn preview_chapter_svg(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        max_pages: usize,
    ) -> Result<String, JsValue> {
        self.preview_chapter_svg_window(volume_id, node_id, max_pages, 0, false)
    }

    /// Sliding-window single-chapter SVG preview starting at 0-based `page_offset`,
    /// optionally allowing preview of excluded/unassigned chapters.
    pub fn preview_chapter_svg_window(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
    ) -> Result<String, JsValue> {
        let preview = self
            .inner
            .preview_chapter_window(
                volume_id,
                node_id.map(NodeId),
                max_pages,
                page_offset,
                allow_unassigned,
                PreviewFormat::Svg,
            )
            .map_err(session_err)?;
        serde_json::to_string(&preview).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Fast single-chapter preview rendered to a compact PDF (capped at `max_pages`).
    pub fn preview_chapter_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        max_pages: usize,
    ) -> Result<Vec<u8>, JsValue> {
        let preview = self
            .inner
            .preview_chapter(
                volume_id,
                node_id.map(NodeId),
                max_pages,
                PreviewFormat::Pdf,
            )
            .map_err(session_err)?;
        preview
            .pdf_bytes
            .ok_or_else(|| JsValue::from_str("preview did not produce PDF bytes"))
    }

    pub fn compile_book(&mut self, volume_id: u32) -> Result<String, JsValue> {
        self.last_imposed = None;
        let diag = self
            .inner
            .compile_and_inspect(volume_id)
            .map_err(session_err)?;
        serde_json::to_string(&diag).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Returns the compiled un-imposed reading PDF bytes for a volume after `compile_book`.
    pub fn compiled_pdf(&self, volume_id: u32) -> Result<Vec<u8>, JsValue> {
        self.inner
            .compiled_pdf(volume_id)
            .map(|b| b.to_vec())
            .ok_or_else(|| JsValue::from_str("volume has not been compiled yet"))
    }

    pub fn impose_pdf(&mut self, volume_id: u32) -> Result<Vec<u8>, JsValue> {
        let imposed = self.inner.impose_volume(volume_id).map_err(session_err)?;
        Ok(imposed.pdf_bytes)
    }

    /// Imposes a volume (or a single 1-based `signature_index`) and returns full metadata JSON
    /// (`output_pdf_pages`, `scale_factor`, `warnings`, `plan`) matching the native MCP `impose_pdf`
    /// response; retrieve the PDF bytes via `last_imposed_pdf(volume_id)`.
    pub fn impose_volume(&mut self, volume_id: u32) -> Result<String, JsValue> {
        self.impose_volume_signature(volume_id, None)
    }

    pub fn impose_volume_signature(
        &mut self,
        volume_id: u32,
        signature_index: Option<usize>,
    ) -> Result<String, JsValue> {
        let imposed = self
            .inner
            .impose_volume_signature(volume_id, signature_index)
            .map_err(session_err)?;
        let structured_warnings = classify_warnings(&imposed.warnings);
        let meta = serde_json::json!({
            "output_pdf_pages": imposed.output_pdf_pages,
            "scale_factor": imposed.scale_factor,
            "warnings": imposed.warnings,
            "structured_warnings": structured_warnings,
            "plan": imposed.plan,
        });
        self.last_imposed = Some((volume_id, imposed.pdf_bytes));
        serde_json::to_string(&meta).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Computes live sheet geometry, marks, signature plan, feed order, and summary from Rust
    /// so the Studio UI shares a single source of truth with the PDF imposer.
    pub fn preview_imposition(&self, spec_json: &str, query_json: &str) -> Result<String, JsValue> {
        let spec: ImpositionSpec =
            serde_json::from_str(spec_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let query: ImpositionPreviewQuery =
            serde_json::from_str(query_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let result = preview_imposition(&spec, &query).map_err(|e| JsValue::from_str(&e))?;
        serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn last_imposed_pdf(&mut self, volume_id: u32) -> Result<Vec<u8>, JsValue> {
        match self.last_imposed.take() {
            Some((vid, bytes)) if vid == volume_id => Ok(bytes),
            Some(other) => {
                self.last_imposed = Some(other);
                Err(JsValue::from_str("volume has not been imposed yet"))
            }
            None => Err(JsValue::from_str("volume has not been imposed yet")),
        }
    }

    pub fn calibration_sheet_pdf(&mut self, volume_id: Option<u32>) -> Result<Vec<u8>, JsValue> {
        self.inner
            .generate_calibration_sheet(volume_id)
            .map_err(session_err)
    }

    pub fn export_all_signatures_zip(&mut self, volume_id: u32) -> Result<Vec<u8>, JsValue> {
        let (bytes, _) = self
            .inner
            .export_all_signatures_zip(volume_id)
            .map_err(session_err)?;
        Ok(bytes)
    }

    pub fn export_test_print_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<Vec<u8>, JsValue> {
        self.inner
            .export_test_print_pdf(volume_id, node_id.map(NodeId), page_1based, imposed_sheet)
            .map_err(session_err)
    }

    pub fn toggle_node_excluded(&mut self, node_id: u32) -> Result<bool, JsValue> {
        self.last_imposed = None;
        self.inner
            .toggle_node_excluded(NodeId(node_id))
            .map_err(session_err)
    }

    pub fn export_project_archive(&mut self) -> Result<Vec<u8>, JsValue> {
        self.inner.export_project_archive().map_err(session_err)
    }

    pub fn load_project_archive(&mut self, archive_bytes: &[u8]) -> Result<String, JsValue> {
        self.last_imposed = None;
        let report = self
            .inner
            .load_project_archive(archive_bytes)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Returns a privacy-safe JSON diagnostic bundle (version, font count, settings, recent traces).
    pub fn get_traces(&self) -> Result<String, JsValue> {
        let bundle = self.inner.export_trace_report();
        serde_json::to_string(&bundle).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn clear_traces(&mut self) {
        self.inner.clear_traces();
    }
}

impl Default for WasmQuireSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Stateless one-shot helper for quick browser smoke tests.
#[wasm_bindgen]
pub fn compile_and_impose_epub(
    epub_bytes: &[u8],
    font_bytes: &[u8],
    font_family: &str,
    chapter_start: usize,
    chapter_count: usize,
    imposition_json: &str,
) -> Result<Vec<u8>, JsValue> {
    let mut session = QuireSession::new();
    session.add_font_bytes(font_bytes.to_vec());
    session
        .import_source(&EpubImporter, epub_bytes)
        .map_err(session_err)?;

    let project = session.project().map_err(session_err)?;
    let chapters = project
        .work()
        .ok_or_else(|| session_err(SessionError::UnsupportedForPdf("compile_and_impose_epub")))?
        .chapter_nodes();
    let end = chapter_start
        .saturating_add(chapter_count)
        .min(chapters.len());
    let node_ids = chapters[chapter_start.min(end)..end]
        .iter()
        .map(|n| n.id)
        .collect();
    let title = project.title().to_string();

    session
        .set_physical_splits(vec![PhysicalSplitSpec {
            title,
            subtitle: None,
            author_line: None,
            node_ids,
            include_toc: Some(false),
            toc: None,
        }])
        .map_err(session_err)?;

    if !font_family.is_empty() {
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_family: Some(font_family.to_string()),
                    ..Default::default()
                },
            )
            .map_err(session_err)?;
    }

    if !imposition_json.trim().is_empty() {
        let imp: ImpositionSpec =
            serde_json::from_str(imposition_json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    sheet_width_mm: Some(imp.sheet_width_mm),
                    sheet_height_mm: Some(imp.sheet_height_mm),
                    format: Some(imp.format),
                    sheets_per_signature: Some(imp.sheets_per_signature),
                    balance_signatures: Some(imp.balance_signatures),
                    uniform_signatures: Some(imp.uniform_signatures),
                    custom_signatures: Some(imp.custom_signatures),
                    flip_edge: Some(imp.flip_edge),
                    duplex_mode: Some(imp.duplex_mode),
                    reverse_manual_backs: Some(imp.reverse_manual_backs),
                    creep_mm: Some(imp.creep_mm),
                    back_offset_x_mm: Some(imp.back_offset_x_mm),
                    back_offset_y_mm: Some(imp.back_offset_y_mm),
                    sheet_margin_mm: Some(imp.sheet_margin_mm),
                    scaling_mode: Some(imp.scaling_mode),
                    page_positioning: Some(imp.page_positioning),
                    fold_marks: Some(imp.fold_marks),
                    trim_marks: Some(imp.trim_marks),
                    collation_marks: Some(imp.collation_marks),
                    spine_bounds_marks: Some(imp.spine_bounds_marks),
                    mark_tone: Some(imp.mark_tone),
                    mark_line_style: Some(imp.mark_line_style),
                    sewing_marks: Some(SewingMarksPatch {
                        mode: Some(imp.sewing_marks.mode),
                        stations: Some(imp.sewing_marks.stations),
                        margin_mm: Some(imp.sewing_marks.margin_mm),
                        tape_width_mm: Some(imp.sewing_marks.tape_width_mm),
                        style: Some(imp.sewing_marks.style),
                    }),
                    page_direction: Some(imp.page_direction),
                    blank_placement: Some(imp.blank_placement),
                    front_flyleaves: Some(imp.front_flyleaves),
                    back_flyleaves: Some(imp.back_flyleaves),
                    page_range: Some(imp.page_range),
                    source_rotation: Some(imp.source_rotation),
                    paper_caliper_mm: None,
                },
            )
            .map_err(session_err)?;
    }

    let imposed = session.impose_volume(1).map_err(session_err)?;
    Ok(imposed.pdf_bytes)
}
