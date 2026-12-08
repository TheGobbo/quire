use std::sync::Once;

use wasm_bindgen::prelude::*;

use quire_core::edit::{
    ChangeOccurrence, ReplaceOptions, SampleWindow, SmartTypographyOptions, TextFormat,
};
use quire_core::error::{SessionError, format_error_chain};
use quire_core::export::{ApplyPresetArgs, ExportManuscriptArgs, ExportPresetArgs};
use quire_core::images::{
    AssetBatchPayload, StagedBatchFileInput, validate_and_decode_image_asset,
};
use quire_core::importer::{
    AppendOptions, CombineOptions, ImporterRegistry, MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES,
    StructurePolicy,
};
use quire_core::impose::{ImpositionPreviewQuery, ImpositionSpec, preview_imposition};
use quire_core::model::{AssetId, ImageSpecPatch, NodeId, NodeKind, QUIRE_VERSION};
use quire_core::session::{
    ApplyReplaceManuscriptArgs, ImpositionPatch, QuireSession, ReplaceManuscriptStageOptions,
    TypographyPatch,
};
use quire_core::structure::PhysicalSplitSpec;
use quire_core::typeset::{
    ActiveFontRef, FontQuarantineState, MemoryProfile, PreviewFormat,
    extract_fonts_from_zip as core_extract_fonts_from_zip,
    font_bytes_digest as core_font_bytes_digest,
};
use quire_import_docx::DocxImporter;
use quire_import_epub::{EpubImporter, HtmlImporter};

fn full_importer_registry() -> ImporterRegistry {
    ImporterRegistry::new()
        .with_importer(EpubImporter)
        .with_importer(DocxImporter)
        .with_importer(HtmlImporter)
        .with_builtin_text_importers()
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}

#[wasm_bindgen(inline_js = "
export function record_last_panic(msg) {
  globalThis.__quireLastPanic = msg;
}
export function create_quire_error(code, message, oversize_json) {
  const err = new Error(message);
  err.code = code;
  if (oversize_json) {
    err.oversize = JSON.parse(oversize_json);
  }
  return err;
}
export function create_font_zip_result(skipped_variable_count) {
  return { fonts: [], skipped_variable_count };
}
export function push_font_zip_entry(result, filename, bytes) {
  result.fonts.push({ filename, bytes: bytes.slice() });
}
export function create_manuscript_export_result(report_json, bytes) {
  const report = JSON.parse(report_json);
  return { ...report, bytes: bytes.slice() };
}
")]
extern "C" {
    fn record_last_panic(msg: &str);
    fn create_quire_error(code: &str, message: &str, oversize_json: &str) -> JsValue;
    fn create_font_zip_result(skipped_variable_count: f64) -> JsValue;
    fn push_font_zip_entry(result: &JsValue, filename: &str, bytes: &[u8]);
    fn create_manuscript_export_result(report_json: &str, bytes: &[u8]) -> JsValue;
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

fn parse_expected_state_version(v: Option<f64>) -> Result<Option<u64>, JsValue> {
    const MAX_SAFE_JS_INT: f64 = 9_007_199_254_740_991.0;
    let Some(n) = v else {
        return Ok(None);
    };
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > MAX_SAFE_JS_INT {
        return Err(session_err(SessionError::InvalidInput(format!(
            "invalid expected_state_version '{n}': expected a non-negative integer"
        ))));
    }
    Ok(Some(n as u64))
}

fn session_err(err: SessionError) -> JsValue {
    let code = err.code().as_str();
    let msg = format_error_chain(&err);
    match err {
        SessionError::VolumeTooLarge {
            volume_id,
            words,
            estimated_pages,
            max_words,
            max_pages,
        } => {
            let oversize = format!(
                "{{\"volume_id\":{volume_id},\"words\":{words},\"estimated_pages\":{estimated_pages},\"max_words\":{max_words},\"max_pages\":{max_pages}}}"
            );
            create_quire_error(code, &msg, &oversize)
        }
        _ => create_quire_error(code, &msg, ""),
    }
}

fn deserialize_json_with_path<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    // Use `from_slice` across `quire-wasm` to share the single `serde_json` slice reader already
    // compiled into `quire-core::archive` (keeping WASM size minimal).
    let mut de = serde_json::Deserializer::from_slice(raw.as_bytes());
    let parsed: T = serde_path_to_error::deserialize(&mut de).map_err(|err| {
        let path = err.path().to_string();
        let inner = err.into_inner();
        if path.is_empty() || path == "." {
            inner.to_string()
        } else {
            format!("field '{path}': {inner}")
        }
    })?;
    de.end().map_err(|e| e.to_string())?;
    Ok(parsed)
}

fn parse_json<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, JsValue> {
    serde_json::from_slice(raw.as_bytes())
        .map_err(|e| create_quire_error("invalid_input", &e.to_string(), ""))
}

fn parse_json_with_path<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, JsValue> {
    deserialize_json_with_path(raw).map_err(|msg| create_quire_error("invalid_input", &msg, ""))
}

fn parse_scope(scope_node_ids_json: Option<String>) -> Result<Option<Vec<NodeId>>, JsValue> {
    scope_node_ids_json.as_deref().map(parse_json).transpose()
}

/// Optional JSON options; absent means every default.
fn parse_options<T: serde::de::DeserializeOwned + Default>(
    options_json: Option<String>,
) -> Result<T, JsValue> {
    match options_json {
        Some(raw) => parse_json(&raw),
        None => Ok(T::default()),
    }
}

fn parse_text_format(format: Option<&str>) -> Result<TextFormat, JsValue> {
    match format {
        None | Some("plain") => Ok(TextFormat::Plain),
        Some("markup") => Ok(TextFormat::Markup),
        Some(other) => Err(session_err(SessionError::InvalidInput(format!(
            "invalid format '{other}': expected 'plain' or 'markup'"
        )))),
    }
}

#[wasm_bindgen]
pub fn quire_version() -> String {
    QUIRE_VERSION.to_string()
}

/// Extracts validated font files from a `.zip` archive as `{ fonts: [{ filename, bytes }], skipped_variable_count }`.
#[wasm_bindgen]
pub fn extract_fonts_from_zip(zip_bytes: &[u8]) -> Result<JsValue, JsValue> {
    install_panic_hook();
    let extracted = core_extract_fonts_from_zip(zip_bytes)
        .map_err(|err| session_err(SessionError::InvalidInput(err)))?;
    let result = create_font_zip_result(extracted.skipped_variable_count as f64);
    for font in extracted.fonts {
        push_font_zip_entry(&result, &font.filename, &font.bytes);
    }
    Ok(result)
}

/// Extracts unique display family names from raw TTF/OTF/TTC font bytes as a JSON array.
#[wasm_bindgen]
pub fn inspect_font_families(bytes: &[u8]) -> String {
    serde_json::to_string(&quire_core::typeset::fonts::font_family_names(bytes))
        .unwrap_or_else(|_| "[]".into())
}

/// Computes the canonical lowercase hex SHA-256 digest used for content-addressed font quarantine.
#[wasm_bindgen]
pub fn font_bytes_digest(bytes: &[u8]) -> String {
    core_font_bytes_digest(bytes)
}

fn parse_quarantine_state(state_json: &str) -> FontQuarantineState {
    serde_json::from_slice(state_json.as_bytes()).unwrap_or_default()
}

/// Core-owned quarantine transition: promotes legacy `in_flight` and every `in_flight_by_owner`
/// entry whose owner is absent from `live_owners_json`. Returns `{ state_json, promoted, quarantined }`.
#[wasm_bindgen]
pub fn font_quarantine_promote_dead_owners(state_json: &str, live_owners_json: &str) -> String {
    let mut state = parse_quarantine_state(state_json);
    let live: std::collections::HashSet<String> =
        serde_json::from_slice::<Vec<String>>(live_owners_json.as_bytes())
            .unwrap_or_default()
            .into_iter()
            .collect();
    let promoted = state.promote_dead_owners(&live);
    let next_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    serde_json::json!({
        "state_json": next_json,
        "promoted": promoted,
        "quarantined": state.quarantined,
    })
    .to_string()
}

/// Core-owned quarantine transition: updates only `owner_id`'s in-flight sentinel.
#[wasm_bindgen]
pub fn font_quarantine_set_owner_in_flight(
    state_json: &str,
    owner_id: &str,
    refs_json: &str,
) -> String {
    let mut state = parse_quarantine_state(state_json);
    let refs: Vec<ActiveFontRef> = serde_json::from_slice(refs_json.as_bytes()).unwrap_or_default();
    state.set_owner_in_flight(owner_id, refs);
    serde_json::to_string(&state).unwrap_or_else(|_| "{}".into())
}

/// Core-owned quarantine transition: clears `owner_id`'s in-flight sentinel and OOM suspect key.
#[wasm_bindgen]
pub fn font_quarantine_finish_owner(state_json: &str, owner_id: &str, clear_oom: bool) -> String {
    let mut state = parse_quarantine_state(state_json);
    state.clear_owner_in_flight(owner_id);
    if clear_oom {
        state.clear_oom_suspect();
    }
    serde_json::to_string(&state).unwrap_or_else(|_| "{}".into())
}

/// Core-owned quarantine transition: records ONE browser OOM fatal event across all simultaneously
/// executing `owner_ids_json`, promoting only on a second consecutive OOM on the exact same font set.
#[wasm_bindgen]
pub fn font_quarantine_record_oom(state_json: &str, owner_ids_json: &str) -> String {
    let mut state = parse_quarantine_state(state_json);
    let owner_ids: Vec<String> =
        serde_json::from_slice(owner_ids_json.as_bytes()).unwrap_or_default();
    let promoted = state.record_oom_for_owners(&owner_ids);
    let next_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    serde_json::json!({
        "state_json": next_json,
        "promoted": promoted,
        "quarantined": state.quarantined,
    })
    .to_string()
}

/// Core-owned quarantine transition: re-enables a quarantined font by digest or filename.
#[wasm_bindgen]
pub fn font_quarantine_reenable(state_json: &str, query: &str) -> String {
    let mut state = parse_quarantine_state(state_json);
    let reenabled = state.reenable(query);
    let next_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    serde_json::json!({
        "state_json": next_json,
        "reenabled": reenabled,
        "quarantined": state.quarantined,
    })
    .to_string()
}

/// Core-owned quarantine transition: removes matching user/archive quarantine entries by digest or filename.
#[wasm_bindgen]
pub fn font_quarantine_remove(state_json: &str, query: &str) -> String {
    let mut state = parse_quarantine_state(state_json);
    let removed = state.remove_matching(query);
    let next_json = serde_json::to_string(&state).unwrap_or_else(|_| "{}".into());
    serde_json::json!({
        "state_json": next_json,
        "removed": removed,
        "quarantined": state.quarantined,
    })
    .to_string()
}

/// Stateful browser-side handle binding `QuireSession` directly for the WASM worker.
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

    pub fn set_quarantined_font_digests(&mut self, digests_json: &str) -> Result<bool, JsValue> {
        let digests: Vec<String> = parse_json(digests_json)?;
        Ok(self
            .inner
            .set_quarantined_font_digests(digests.into_iter().collect()))
    }

    pub fn active_user_font_refs(
        &self,
        volume_id: Option<u32>,
        extra_families_json: Option<String>,
    ) -> Result<String, JsValue> {
        let extras_owned: Vec<String> = match extra_families_json {
            Some(raw) => parse_json(&raw)?,
            None => Vec::new(),
        };
        let extra_refs: Vec<&str> = extras_owned.iter().map(String::as_str).collect();
        serde_json::to_string(
            &self
                .inner
                .referenced_active_font_refs(volume_id, &extra_refs),
        )
        .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn remove_archive_font_by_digest(&mut self, digest: &str) -> bool {
        self.inner.remove_archive_font_by_digest(digest)
    }

    pub fn font_families(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.inner.font_families())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn has_project(&self) -> bool {
        self.inner.has_project()
    }

    pub fn is_pdf(&self) -> bool {
        self.inner.project().is_ok_and(|p| p.is_pdf())
    }

    pub fn close_project(&mut self) {
        self.last_imposed = None;
        self.inner.close_project();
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
        validate_and_decode_image_asset(mime, bytes)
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
    ) -> Result<bool, JsValue> {
        let (clean_mime, _) = validate_and_decode_image_asset(mime, bytes)
            .map_err(|e| session_err(SessionError::InvalidInput(e)))?;
        Ok(self
            .inner
            .ensure_custom_asset(id, clean_mime, bytes.to_vec()))
    }

    pub fn remove_custom_asset(&mut self, id: &str) -> bool {
        self.inner.remove_custom_asset(&AssetId(id.to_string()))
    }

    pub fn has_custom_asset(&self, id: &str) -> bool {
        self.inner.has_custom_asset(id)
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

    /// Sniffs `bytes` (and `filename`) identically to the native MCP `import_source` path,
    /// dispatching to either pre-typeset PDF import or EPUB import and recording privacy-safe
    /// (filename-free) pre-parse rejections into the engine trace buffer.
    pub fn import_source_named(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
        structure_policy_json: Option<String>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let policy: StructurePolicy = match structure_policy_json {
            Some(raw) => parse_json(&raw)?,
            None => StructurePolicy::default(),
        };
        let registry = full_importer_registry();
        let report = self
            .inner
            .import_with_registry_and_policy(&registry, Some(filename), bytes, policy)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Combines multiple literary manuscripts in order from one concatenated byte buffer +
    /// manifest (`[{ filename, byte_offset, byte_len }]`), streaming one file at a time into
    /// `QuireSession::import_manuscripts_stream_with_registry` (`Wave 4D`).
    pub fn import_manuscripts(
        &mut self,
        manifest_json: &str,
        concatenated_bytes: Vec<u8>,
        options_json: &str,
    ) -> Result<String, JsValue> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CombineManifestEntry {
            filename: String,
            byte_offset: usize,
            byte_len: usize,
        }
        self.last_imposed = None;
        let entries: Vec<CombineManifestEntry> = parse_json(manifest_json)?;
        let options: CombineOptions = parse_json(options_json)?;
        if entries.is_empty() {
            return Err(session_err(SessionError::InvalidInput(
                "at least one manuscript file is required".into(),
            )));
        }
        if entries.len() > MAX_COMBINE_FILES {
            return Err(session_err(SessionError::InvalidInput(format!(
                "cannot combine more than {MAX_COMBINE_FILES} manuscript files at once"
            ))));
        }
        if concatenated_bytes.len() > MAX_COMBINE_INPUT_BYTES {
            return Err(session_err(SessionError::InvalidInput(format!(
                "combined input exceeds maximum {} MiB limit",
                MAX_COMBINE_INPUT_BYTES / (1024 * 1024)
            ))));
        }
        let mut total_declared = 0usize;
        for entry in &entries {
            let end = entry
                .byte_offset
                .checked_add(entry.byte_len)
                .ok_or_else(|| {
                    session_err(SessionError::InvalidInput(
                        "combine file byte range overflow".into(),
                    ))
                })?;
            if end > concatenated_bytes.len() {
                return Err(session_err(SessionError::InvalidInput(
                    "combine file byte range exceeds buffer length".into(),
                )));
            }
            total_declared = total_declared.saturating_add(entry.byte_len);
            if total_declared > MAX_COMBINE_INPUT_BYTES {
                return Err(session_err(SessionError::InvalidInput(format!(
                    "combined input exceeds maximum {} MiB limit",
                    MAX_COMBINE_INPUT_BYTES / (1024 * 1024)
                ))));
            }
        }
        let registry = full_importer_registry();
        let file_count = entries.len();
        let stream = entries.into_iter().map(|entry| {
            let end = entry.byte_offset + entry.byte_len;
            Ok((
                entry.filename,
                concatenated_bytes[entry.byte_offset..end].to_vec(),
            ))
        });
        let report = self
            .inner
            .import_manuscripts_stream_with_registry(&registry, file_count, stream, options)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Appends one literary manuscript onto the open project without renumbering existing nodes
    /// (`Wave 4D`).
    pub fn append_manuscript_named(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
        options_json: &str,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let options: AppendOptions = parse_json(options_json)?;
        let registry = full_importer_registry();
        let report = self
            .inner
            .append_manuscript_with_registry(&registry, Some(filename), bytes, options)
            .map_err(session_err)?;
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
        let kind: NodeKind = parse_json(kind_json)?;
        let member_ids: Vec<NodeId> = parse_json(member_ids_json)?;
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

    pub fn merge_literary_with_previous(&mut self, node_id: u32) -> Result<String, JsValue> {
        let report = self
            .inner
            .merge_literary_with_previous(NodeId(node_id))
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn split_literary_at_heading(
        &mut self,
        node_id: u32,
        block_index: usize,
    ) -> Result<String, JsValue> {
        let report = self
            .inner
            .split_literary_at_heading(NodeId(node_id), block_index)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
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
        let kind: Option<NodeKind> = kind_json.as_deref().map(parse_json).transpose()?;
        self.inner
            .update_node(NodeId(node_id), title, kind)
            .map_err(session_err)
    }

    pub fn set_physical_splits(
        &mut self,
        splits_json: &str,
        subtitle_pattern: Option<String>,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let specs: Vec<PhysicalSplitSpec> = parse_json(splits_json)?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let vols = self
            .inner
            .set_physical_splits_with_options(specs, subtitle_pattern.as_deref(), expected)
            .map_err(session_err)?;
        serde_json::to_string(&vols).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn preview_physical_splits(
        &mut self,
        splits_json: &str,
        subtitle_pattern: Option<String>,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let specs: Vec<PhysicalSplitSpec> = parse_json(splits_json)?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let report = self
            .inner
            .preview_physical_splits_with_version(specs, subtitle_pattern.as_deref(), expected)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn auto_split_volumes(
        &mut self,
        node_ids_json: Option<String>,
        target_pages: usize,
        title_prefix: Option<String>,
        subtitle_pattern: Option<String>,
        respect_containers: bool,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let node_ids: Option<Vec<NodeId>> = node_ids_json.as_deref().map(parse_json).transpose()?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let vols = self
            .inner
            .auto_split_volumes_with_version(
                node_ids,
                target_pages,
                title_prefix.as_deref(),
                subtitle_pattern.as_deref(),
                respect_containers,
                expected,
            )
            .map_err(session_err)?;
        serde_json::to_string(&vols).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn preview_auto_splits(
        &mut self,
        node_ids_json: Option<String>,
        target_pages: usize,
        title_prefix: Option<String>,
        subtitle_pattern: Option<String>,
        respect_containers: bool,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let node_ids: Option<Vec<NodeId>> = node_ids_json.as_deref().map(parse_json).transpose()?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let report = self
            .inner
            .preview_auto_splits_with_version(
                node_ids,
                target_pages,
                title_prefix.as_deref(),
                subtitle_pattern.as_deref(),
                respect_containers,
                expected,
            )
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn read_chapter(
        &self,
        node_id: u32,
        offset: usize,
        limit: usize,
        format: Option<String>,
        include_inlines: Option<bool>,
    ) -> Result<String, JsValue> {
        let fmt = parse_text_format(format.as_deref())?;
        let view = self
            .inner
            .read_chapter_with(
                NodeId(node_id),
                offset,
                limit,
                quire_core::edit::ReadChapterOptions {
                    format: fmt,
                    include_inlines: include_inlines.unwrap_or(false),
                },
            )
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn edit_block(
        &mut self,
        node_id: u32,
        block_index: usize,
        new_text: Option<String>,
        format: Option<String>,
        align: Option<String>,
    ) -> Result<String, JsValue> {
        let fmt = parse_text_format(format.as_deref())?;
        let align_patch = match align.as_deref() {
            None => None,
            Some("inherit") => Some(quire_core::edit::BlockAlignPatch::Inherit),
            Some("left") => Some(quire_core::edit::BlockAlignPatch::Left),
            Some("center") => Some(quire_core::edit::BlockAlignPatch::Center),
            Some("right") => Some(quire_core::edit::BlockAlignPatch::Right),
            Some(other) => {
                return Err(session_err(SessionError::InvalidInput(format!(
                    "invalid align '{other}': expected 'inherit', 'left', 'center', or 'right'"
                ))));
            }
        };
        let res = self
            .inner
            .edit_block_with(NodeId(node_id), block_index, new_text, fmt, align_patch)
            .map_err(session_err)?;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn delete_block(&mut self, node_id: u32, block_index: usize) -> Result<(), JsValue> {
        self.inner
            .delete_block(NodeId(node_id), block_index)
            .map_err(session_err)
    }

    pub fn delete_blocks(&mut self, node_id: u32, indices_json: &str) -> Result<usize, JsValue> {
        let indices: Vec<usize> = parse_json(indices_json)?;
        self.inner
            .delete_blocks(NodeId(node_id), &indices)
            .map_err(session_err)
    }

    /// `options_json` (optional): `{ "whole_word": bool, "samples": { ... }, "skip": [...], "only": [...], "expected_state_version": u64 }`.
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
            #[serde(default)]
            skip: Option<Vec<ChangeOccurrence>>,
            #[serde(default)]
            only: Option<Vec<ChangeOccurrence>>,
            #[serde(default)]
            expected_state_version: Option<u64>,
        }
        let scope = parse_scope(scope_node_ids_json)?;
        let extra: Extra = parse_options(options_json)?;
        let opts = ReplaceOptions {
            case_sensitive,
            include_titles,
            whole_word: extra.whole_word,
            samples: extra.samples,
            skip: extra.skip,
            only: extra.only,
        };
        let report = self
            .inner
            .replace_text_with_version(
                scope.as_deref(),
                find,
                replace,
                &opts,
                dry_run,
                extra.expected_state_version,
            )
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// `options_json` (optional): `{ "rules": ["dashes", ...], "samples": { ... }, "skip": [...], "only": [...], "expected_state_version": u64 }`.
    pub fn apply_smart_typography(
        &mut self,
        scope_node_ids_json: Option<String>,
        dry_run: bool,
        options_json: Option<String>,
    ) -> Result<String, JsValue> {
        #[derive(serde::Deserialize, Default)]
        #[serde(deny_unknown_fields)]
        struct Extra {
            #[serde(default)]
            rules: Option<Vec<quire_core::edit::SmartRule>>,
            #[serde(default)]
            samples: SampleWindow,
            #[serde(default)]
            skip: Option<Vec<ChangeOccurrence>>,
            #[serde(default)]
            only: Option<Vec<ChangeOccurrence>>,
            #[serde(default)]
            expected_state_version: Option<u64>,
        }
        let scope = parse_scope(scope_node_ids_json)?;
        let extra: Extra = parse_options(options_json)?;
        let opts = SmartTypographyOptions {
            rules: extra.rules,
            samples: extra.samples,
            skip: extra.skip,
            only: extra.only,
        };
        let report = self
            .inner
            .apply_smart_typography_with_version(
                scope.as_deref(),
                dry_run,
                &opts,
                extra.expected_state_version,
            )
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn inspect_images(&self, volume_id: u32) -> Result<String, JsValue> {
        let imgs = self.inner.inspect_images(volume_id).map_err(session_err)?;
        serde_json::to_string(&imgs).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn configure_image(&mut self, asset_id: &str, patch_json: &str) -> Result<String, JsValue> {
        let patch: ImageSpecPatch = parse_json(patch_json)?;
        let updated = self
            .inner
            .configure_image(AssetId(asset_id.to_string()), patch)
            .map_err(session_err)?;
        serde_json::to_string(&updated).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// `volume_id` selects the volume whose layout the returned print DPI is computed against.
    /// It is the last parameter so a JS caller may omit it: `undefined` arrives as `None`,
    /// which uses the first volume that references the image.
    pub fn replace_book_asset(
        &mut self,
        asset_id: &str,
        mime: &str,
        bytes: Vec<u8>,
        volume_id: Option<u32>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let diag = self
            .inner
            .replace_book_asset_for_volume(&AssetId(asset_id.to_string()), mime, bytes, volume_id)
            .map_err(session_err)?;
        serde_json::to_string(&diag).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn export_book_assets_zip(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.export_book_assets_zip().map_err(session_err)
    }

    pub fn stage_book_asset_batch_zip(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
        volume_id: Option<u32>,
    ) -> Result<String, JsValue> {
        let report = self
            .inner
            .stage_book_asset_batch(
                AssetBatchPayload::Zip {
                    filename: Some(filename.to_string()),
                    bytes,
                },
                volume_id,
            )
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn stage_book_asset_batch_files(
        &mut self,
        manifest_json: &str,
        concatenated_bytes: Vec<u8>,
        volume_id: Option<u32>,
    ) -> Result<String, JsValue> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ManifestEntry {
            filename: String,
            #[serde(default)]
            mime: Option<String>,
            byte_offset: usize,
            byte_len: usize,
            #[serde(default)]
            declared_size_bytes: Option<usize>,
        }
        let entries: Vec<ManifestEntry> = parse_json(manifest_json)?;
        let mut files = Vec::with_capacity(entries.len());
        for entry in entries {
            let end = entry
                .byte_offset
                .checked_add(entry.byte_len)
                .ok_or_else(|| {
                    session_err(SessionError::InvalidInput(
                        "batch file byte range overflow".into(),
                    ))
                })?;
            if end > concatenated_bytes.len() {
                return Err(session_err(SessionError::InvalidInput(
                    "batch file byte range exceeds buffer length".into(),
                )));
            }
            files.push(StagedBatchFileInput {
                filename: entry.filename,
                mime: entry.mime,
                bytes: concatenated_bytes[entry.byte_offset..end].to_vec(),
                declared_size_bytes: entry.declared_size_bytes,
            });
        }
        let report = self
            .inner
            .stage_book_asset_batch(AssetBatchPayload::Files(files), volume_id)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn apply_book_asset_batch(
        &mut self,
        batch_id: &str,
        selected_asset_ids_json: Option<String>,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        self.last_imposed = None;
        let selected: Option<Vec<AssetId>> = selected_asset_ids_json
            .as_deref()
            .map(parse_json)
            .transpose()?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let report = self
            .inner
            .apply_book_asset_batch(batch_id, selected.as_deref(), expected)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn discard_book_asset_batch(&mut self, batch_id: Option<String>) -> bool {
        self.inner.discard_book_asset_batch(batch_id.as_deref())
    }

    pub fn set_typography(
        &mut self,
        volume_id: u32,
        patch_json: &str,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let patch: TypographyPatch = parse_json(patch_json)?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let view = self
            .inner
            .set_typography_with_version(volume_id, patch, expected)
            .map_err(session_err)?;
        serde_json::to_string(&view).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn preview_typography_impact(
        &mut self,
        volume_id: u32,
        patch_json: &str,
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let patch: TypographyPatch = parse_json(patch_json)?;
        let expected = parse_expected_state_version(expected_state_version)?;
        let report = self
            .inner
            .preview_typography_impact(volume_id, patch, expected)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn set_imposition(&mut self, volume_id: u32, patch_json: &str) -> Result<String, JsValue> {
        let patch: ImpositionPatch = parse_json_with_path(patch_json)?;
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
        expected_state_version: Option<f64>,
    ) -> Result<String, JsValue> {
        let expected = parse_expected_state_version(expected_state_version)?;
        let report = self
            .inner
            .nudge_trailing_pages_with_version(
                volume_id,
                max_leading_delta_pt,
                max_tracking_em,
                dry_run,
                expected,
            )
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Sliding-window single-chapter SVG preview starting at 0-based `page_offset`,
    /// optionally allowing preview of excluded/unassigned chapters or a named special page
    /// (`title_page`, `divider_page`, `end_page`, or `added_page` with `added_page_id`).
    #[allow(clippy::too_many_arguments)]
    pub fn preview_chapter_svg_window(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        page_kind: Option<String>,
        added_page_id: Option<String>,
    ) -> Result<String, JsValue> {
        let kind: Option<quire_core::typeset::PreviewPageKind> = match page_kind.as_deref() {
            None | Some("") => None,
            Some(raw) => {
                let quoted = serde_json::to_string(raw)
                    .map_err(|e| create_quire_error("invalid_input", &e.to_string(), ""))?;
                Some(parse_json(&quoted)?)
            }
        };
        let preview = self
            .inner
            .preview_chapter_with_selector(
                volume_id,
                node_id.map(NodeId),
                max_pages,
                page_offset,
                allow_unassigned,
                PreviewFormat::Svg,
                kind,
                added_page_id.as_deref(),
            )
            .map_err(session_err)?;
        serde_json::to_string(&preview).map_err(|e| JsValue::from_str(&e.to_string()))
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
            .ok_or_else(|| {
                session_err(SessionError::InvalidInput(
                    "volume has not been compiled yet".into(),
                ))
            })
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
        let meta = serde_json::json!({
            "output_pdf_pages": imposed.output_pdf_pages,
            "scale_factor": imposed.scale_factor,
            "warnings": imposed.warnings,
            "structured_warnings": imposed.structured_warnings,
            "plan": imposed.plan,
        });
        self.last_imposed = Some((volume_id, imposed.pdf_bytes));
        serde_json::to_string(&meta).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Computes live sheet geometry, marks, signature plan, creep ladder, and summary from Rust
    /// so the Studio UI shares a single source of truth with the PDF imposer.
    pub fn preview_imposition(&self, spec_json: &str, query_json: &str) -> Result<String, JsValue> {
        let spec: ImpositionSpec = parse_json_with_path(spec_json)?;
        let query: ImpositionPreviewQuery = parse_json_with_path(query_json)?;
        let result = preview_imposition(&spec, &query)
            .map_err(|e| create_quire_error("invalid_input", &e, ""))?;
        serde_json::to_string(&result).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn last_imposed_pdf(&mut self, volume_id: u32) -> Result<Vec<u8>, JsValue> {
        match self.last_imposed.take() {
            Some((vid, bytes)) if vid == volume_id => Ok(bytes),
            Some(other) => {
                self.last_imposed = Some(other);
                Err(session_err(SessionError::InvalidInput(
                    "volume has not been imposed yet".into(),
                )))
            }
            None => Err(session_err(SessionError::InvalidInput(
                "volume has not been imposed yet".into(),
            ))),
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

    /// Exports the active literary manuscript as Clean EPUB 3.3, Styled `.docx`, Clean Markdown
    /// (`.md` or `.zip` with images), or a self-contained Typst source bundle `.zip` (`Wave 4E`).
    pub fn export_manuscript(&mut self, options_json: &str) -> Result<JsValue, JsValue> {
        let args: ExportManuscriptArgs = parse_json_with_path(options_json)?;
        let res = self.inner.export_manuscript(&args).map_err(session_err)?;
        let report_json =
            serde_json::to_string(&res.report()).map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(create_manuscript_export_result(&report_json, &res.bytes))
    }

    /// Exports a portable `.quire-preset.json` craft recipe (`Wave 4F`).
    pub fn export_preset(&mut self, options_json: &str) -> Result<String, JsValue> {
        let args: ExportPresetArgs = parse_json_with_path(options_json)?;
        let res = self.inner.export_preset(&args).map_err(session_err)?;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Validates and applies a portable `.quire-preset.json` onto one or all volumes (`Wave 4F`).
    pub fn apply_preset(
        &mut self,
        preset_json: &str,
        options_json: &str,
    ) -> Result<String, JsValue> {
        #[derive(serde::Deserialize, Default)]
        #[serde(deny_unknown_fields)]
        struct ApplyPresetOptions {
            #[serde(default)]
            volume_id: Option<u32>,
            #[serde(default)]
            apply_direction: bool,
        }
        // Enforce size cap BEFORE parsing options, copying buffers, or clearing `last_imposed` (`W4F-14`).
        if preset_json.len() > quire_core::export::MAX_PRESET_JSON_BYTES {
            return Err(session_err(SessionError::InvalidInput(format!(
                "craft preset JSON exceeds maximum {} KiB limit (got {} bytes)",
                quire_core::export::MAX_PRESET_JSON_BYTES / 1024,
                preset_json.len()
            ))));
        }
        let opts: ApplyPresetOptions = parse_json_with_path(options_json)?;
        let res = self
            .inner
            .apply_preset(&ApplyPresetArgs {
                preset_json: preset_json.to_string(),
                volume_id: opts.volume_id,
                apply_direction: opts.apply_direction,
            })
            .map_err(session_err)?;
        self.last_imposed = None;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Stages a literary manuscript replacement and returns the exact dry-run report (`Wave 4F`).
    pub fn stage_replace_manuscript(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
        options_json: &str,
    ) -> Result<String, JsValue> {
        let options: ReplaceManuscriptStageOptions = parse_json_with_path(options_json)?;
        let registry = full_importer_registry();
        let report = self
            .inner
            .stage_replace_manuscript(&registry, Some(filename), bytes, options)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Commits the staged manuscript replacement atomically (`Wave 4F`).
    pub fn apply_replace_manuscript(&mut self, args_json: &str) -> Result<String, JsValue> {
        let args: ApplyReplaceManuscriptArgs = parse_json_with_path(args_json)?;
        let report = self
            .inner
            .apply_replace_manuscript(args)
            .map_err(session_err)?;
        self.last_imposed = None;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Discards the currently staged manuscript replacement and frees its memory (`Wave 4F`).
    /// When `expected_stage_id` is provided, only discards if the active staged plan matches that
    /// stage ID so a late cancel cannot wipe a newer staged replacement (`P5-01`).
    pub fn discard_replace_manuscript(&mut self, expected_stage_id: Option<String>) -> bool {
        self.inner
            .discard_replace_manuscript_matching(expected_stage_id.as_deref())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_type_errors_name_offending_imposition_fields() {
        for (raw, expected_field) in [
            (r#"{"creep_mode":123}"#, "creep_mode"),
            (r#"{"flip_edge":true}"#, "flip_edge"),
            (r#"{"format":42}"#, "format"),
        ] {
            let patch_err = deserialize_json_with_path::<ImpositionPatch>(raw)
                .expect_err("wrong-typed patch must fail");
            assert!(
                patch_err.contains(expected_field),
                "ImpositionPatch error must name '{expected_field}': {patch_err}"
            );
            let spec_err = deserialize_json_with_path::<ImpositionSpec>(raw)
                .expect_err("wrong-typed spec must fail");
            assert!(
                spec_err.contains(expected_field),
                "ImpositionSpec error must name '{expected_field}': {spec_err}"
            );
        }
    }

    #[test]
    fn wasm_and_native_importer_registries_advertise_identical_supported_formats() {
        let registry = full_importer_registry();
        assert_eq!(
            registry.supported_formats(),
            vec!["epub", "docx", "html", "md", "txt", "pdf"]
        );
    }
}
