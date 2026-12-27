use std::sync::Once;

use wasm_bindgen::prelude::*;

use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs, ImposePdfArgs};
use quire_core::diagnostics::StructuredWarning;
use quire_core::error::SessionError;
use quire_core::export::ExportManuscriptArgs;
use quire_core::images::{
    AssetBatchManifest, AssetBatchPayload, check_image_preview, validate_and_decode_image_asset,
};
use quire_core::importer::{
    AppendOptions, CombineOptions, ImporterRegistry, MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES,
    StructurePolicy,
};
use quire_core::library_rules::{self, LibraryRuleError};
use quire_core::model::{AssetId, NodeId, QUIRE_VERSION};
use quire_core::session::{QuireSession, ReplaceManuscriptStageOptions};
use quire_core::typeset::{
    ActiveFontRef, FontDecision, FontQuarantineState, QuarantinedFontEntry,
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
export function create_quire_error(code, message, structured_json) {
  const err = new Error(message);
  err.code = code;
  if (structured_json) {
    err.structured = JSON.parse(structured_json);
    if (err.structured && typeof err.structured.font_admission_code === 'string') {
      err.font_admission_code = err.structured.font_admission_code;
    }
  }
  return err;
}
export function create_font_zip_result(
  skipped_variable_count,
  skipped_corrupt_count,
  skipped_corrupt_names_json,
) {
  return {
    fonts: [],
    skipped_variable_count,
    skipped_corrupt_count,
    skipped_corrupt_names: skipped_corrupt_names_json ? JSON.parse(skipped_corrupt_names_json) : [],
  };
}
export function push_font_zip_entry(result, filename, bytes, replaced) {
  result.fonts.push({ filename, bytes: bytes.slice(), replaced });
}
export function create_export_result(report_json, bytes) {
  const report = JSON.parse(report_json);
  return { ...report, bytes: bytes.slice() };
}
export function create_dictionary_result(info_json, aff_utf8, dic_utf8, available_stems_json) {
  return {
    info: JSON.parse(info_json),
    aff_utf8: aff_utf8.slice(),
    dic_utf8: dic_utf8.slice(),
    available_stems: available_stems_json ? JSON.parse(available_stems_json) : [],
  };
}
")]
extern "C" {
    fn record_last_panic(msg: &str);
    fn create_quire_error(code: &str, message: &str, structured_json: &str) -> JsValue;
    fn create_font_zip_result(
        skipped_variable_count: f64,
        skipped_corrupt_count: f64,
        skipped_corrupt_names_json: &str,
    ) -> JsValue;
    fn push_font_zip_entry(result: &JsValue, filename: &str, bytes: &[u8], replaced: Option<&str>);
    fn create_export_result(report_json: &str, bytes: &[u8]) -> JsValue;
    fn create_dictionary_result(
        info_json: &str,
        aff_utf8: &[u8],
        dic_utf8: &[u8],
        available_stems_json: &str,
    ) -> JsValue;
}

fn export_result(report: &impl serde::Serialize, bytes: &[u8]) -> Result<JsValue, JsValue> {
    let json = serde_json::to_string(report).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(create_export_result(&json, bytes))
}

fn print_result(
    bytes: &[u8],
    structured_warnings: Vec<StructuredWarning>,
) -> Result<JsValue, JsValue> {
    #[derive(serde::Serialize)]
    struct PrintReport {
        structured_warnings: Vec<StructuredWarning>,
    }
    export_result(
        &PrintReport {
            structured_warnings,
        },
        bytes,
    )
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
    let se = err.to_structured();
    let json = serde_json::to_string(&se).unwrap_or_default();
    create_quire_error(se.code.as_str(), &se.message, &json)
}

fn rule_err(err: LibraryRuleError) -> JsValue {
    if let Some(rejection) = err.rejection() {
        return session_err(rejection);
    }
    let structured_json = err
        .font_admission_code
        .map(|code| {
            serde_json::json!({
                "code": err.code.as_str(),
                "message": err.message,
                "font_admission_code": code,
            })
            .to_string()
        })
        .unwrap_or_default();
    create_quire_error(err.code.as_str(), &err.message, &structured_json)
}

fn deserialize_json_with_path<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    // Reject duplicate keys recursively (including inside BTreeMap fields such as
    // `chapter_overrides`) identically to Native HTTP/MCP before typed deserialization.
    quire_core::json_strict::check_no_duplicate_json_keys(raw.as_bytes())
        .map_err(|e| e.to_string())?;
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

fn deserialize_json_strict<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    quire_core::json_strict::check_no_duplicate_json_keys(raw.as_bytes())
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(raw.as_bytes()).map_err(|e| e.to_string())
}

fn parse_json<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, JsValue> {
    deserialize_json_strict(raw).map_err(|msg| create_quire_error("invalid_input", &msg, ""))
}

fn parse_json_with_path<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, JsValue> {
    deserialize_json_with_path(raw).map_err(|msg| create_quire_error("invalid_input", &msg, ""))
}

#[wasm_bindgen]
pub fn quire_version() -> String {
    QUIRE_VERSION.to_string()
}

/// Active runtime import size bounds from `quire-core` (`ImportBounds` JSON) so Browser WASM
/// preflight checks share the authoritative Rust contract before the first book opens.
#[wasm_bindgen]
pub fn contract_import_bounds_json() -> String {
    serde_json::to_string(&quire_core::model::ContractBounds::current().import)
        .expect("import bounds serialize to JSON")
}

/// Every setting `reset_settings` takes, by patch field name, as `SettingFields` JSON.
#[wasm_bindgen]
pub fn resettable_settings() -> String {
    serde_json::to_string(&quire_core::session::resettable_settings())
        .expect("setting names are strings")
}

/// A shelf preview does not open the project or disturb the current session.
#[wasm_bindgen]
pub fn shelf_cover_png(bytes: &[u8]) -> Option<Vec<u8>> {
    quire_core::archive::shelf_cover_png(std::io::Cursor::new(bytes))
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

#[wasm_bindgen]
pub fn normalized_asset_key(name: &str) -> String {
    library_rules::normalized_asset_key(name)
}

#[wasm_bindgen]
pub fn initial_asset_letters(names: Vec<String>) -> String {
    serde_json::to_string(&library_rules::initial_asset_letters(&names))
        .expect("initial letters are a string-keyed map")
}

#[wasm_bindgen]
pub fn font_upload_targets(names: Vec<String>, aliases: Vec<String>) -> String {
    serde_json::to_string(&library_rules::font_upload_targets(&names, &aliases))
        .expect("font targets are a string-keyed map")
}

#[wasm_bindgen]
pub fn ornament_upload_id(filename: &str, typed: &str, existing: Vec<String>) -> Option<String> {
    library_rules::ornament_upload_id(filename, typed, &existing).ok()
}

#[wasm_bindgen]
pub fn is_font_zip_upload(filename: &str, bytes: &[u8]) -> bool {
    library_rules::is_font_zip_upload(filename, bytes)
}

/// The stored asset name that `name` collides with, exact match first.
#[wasm_bindgen]
pub fn find_colliding_asset_name(stored: Vec<String>, name: &str) -> Option<String> {
    library_rules::find_colliding_name(stored.iter().map(String::as_str), name).map(String::from)
}

/// The name an uploaded font is stored under; throws `invalid_input` when it has none.
#[wasm_bindgen]
pub fn font_upload_name(filename: &str, bytes: &[u8]) -> Result<String, JsValue> {
    library_rules::font_upload_name(filename, bytes).map_err(rule_err)
}

/// The MIME type for the core-assigned filename in browser storage.
#[wasm_bindgen]
pub fn font_mime_for_name(name: &str) -> String {
    quire_core::typeset::fonts::font_mime_for_name(name).to_owned()
}

/// Validates one uploaded font; returns its face count.
#[wasm_bindgen]
pub fn validate_font_upload(bytes: &[u8]) -> Result<usize, JsValue> {
    library_rules::validate_font_upload(bytes)
        .map(|record| record.face_count)
        .map_err(rule_err)
}

/// Validates one uploaded font and returns its structured JSON `FontAdmissionRecord`.
#[wasm_bindgen]
pub fn admit_font_upload(bytes: &[u8]) -> Result<String, JsValue> {
    let record = library_rules::validate_font_upload(bytes).map_err(rule_err)?;
    serde_json::to_string(&record).map_err(|e| JsValue::from_str(&e.to_string()))
}

fn quarantine_storage_error() -> JsValue {
    create_quire_error(
        "font_quarantine_storage",
        "Invalid font decision history",
        "",
    )
}

fn parse_quarantine_state(state_json: &str) -> Result<FontQuarantineState, JsValue> {
    let state: FontQuarantineState =
        parse_json(state_json).map_err(|_| quarantine_storage_error())?;
    if !state.valid_decisions() {
        return Err(quarantine_storage_error());
    }
    Ok(state)
}

/// A legacy row can be displayed without ever authorizing an unreadable new
/// journal. Refuse that transition before publication or an IndexedDB delete.
fn quarantine_json(state: &FontQuarantineState) -> Result<String, JsValue> {
    if !state.valid_decisions() {
        return Err(quarantine_storage_error());
    }
    serde_json::to_string(state).map_err(|_| quarantine_storage_error())
}

fn promotion_result(
    mut state: FontQuarantineState,
    promoted: Vec<QuarantinedFontEntry>,
) -> Result<String, JsValue> {
    state.record_promotions(&promoted);
    let state_json = quarantine_json(&state)?;
    Ok(serde_json::json!({
        "state_json": state_json,
        "promoted": promoted,
        "blocked": state.blocked_digests(&state.decisions, []),
        "quarantined": state.quarantined,
    })
    .to_string())
}

/// Core-owned quarantine transition: promotes legacy `in_flight` and every `in_flight_by_owner`
/// entry whose owner is absent from `live_owners_json`. Returns `{ state_json, promoted, quarantined, blocked }`.
#[wasm_bindgen]
pub fn font_quarantine_promote_dead_owners(
    state_json: &str,
    live_owners_json: &str,
    abandoned_json: Option<String>,
) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    let live = parse_json(live_owners_json)?;
    if let Some(raw) = abandoned_json {
        for owner in parse_json::<Vec<String>>(&raw)? {
            state.clear_owner_in_flight(&owner);
        }
    }
    let promoted = state.promote_dead_owners(&live);
    promotion_result(state, promoted)
}

/// Core-owned quarantine transition: updates only `owner_id`'s in-flight sentinel.
#[wasm_bindgen]
pub fn font_quarantine_set_owner_in_flight(
    state_json: &str,
    owner_id: &str,
    refs_json: &str,
) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    let refs = parse_json(refs_json)?;
    state.set_owner_in_flight(owner_id, refs);
    quarantine_json(&state)
}

/// Core-owned quarantine transition: clears `owner_id`'s in-flight sentinel and OOM suspect key.
#[wasm_bindgen]
pub fn font_quarantine_finish_owner(
    state_json: &str,
    owner_id: &str,
    clear_oom: bool,
) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    state.clear_owner_in_flight(owner_id);
    if clear_oom {
        state.clear_oom_suspect();
    }
    quarantine_json(&state)
}

/// Core-owned quarantine transition: records ONE browser OOM fatal event across all simultaneously
/// executing `owner_ids_json`, promoting only on a second consecutive OOM on the exact same font set.
#[wasm_bindgen]
pub fn font_quarantine_record_oom(
    state_json: &str,
    owner_ids_json: &str,
) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    let owner_ids: Vec<String> = parse_json(owner_ids_json)?;
    let promoted = state.record_oom_for_owners(&owner_ids);
    promotion_result(state, promoted)
}

/// Core-owned quarantine transition: re-enables a quarantined font by digest or filename.
#[wasm_bindgen]
pub fn font_quarantine_reenable(state_json: &str, query: &str) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    let reenabled = state.reenable(query);
    if let Some(entry) = &reenabled {
        state.record_decision(entry.digest.clone(), FontDecision::Reenabled);
    }
    let next_json = quarantine_json(&state)?;
    Ok(serde_json::json!({
        "state_json": next_json,
        "reenabled": reenabled,
        "quarantined": state.quarantined,
    })
    .to_string())
}

/// Core-owned quarantine transition: removes matching user/archive quarantine entries by digest or filename.
#[wasm_bindgen]
pub fn font_quarantine_remove(state_json: &str, query: &str) -> Result<String, JsValue> {
    let mut state = parse_quarantine_state(state_json)?;
    let removed = state.remove_matching(query);
    for entry in &removed {
        state.record_decision(entry.digest.clone(), FontDecision::Purged);
    }
    let next_json = quarantine_json(&state)?;
    Ok(serde_json::json!({
        "state_json": next_json,
        "removed": removed,
        "quarantined": state.quarantined,
    })
    .to_string())
}

/// Holds a checked, byte-free plan until IndexedDB commits or aborts.
#[wasm_bindgen]
pub struct WasmFontRemoval(quire_core::session::FontRemoval);

/// Stateful browser-side handle binding `QuireSession` directly for the WASM worker.
#[wasm_bindgen]
pub struct WasmQuireSession {
    inner: QuireSession,
    /// PDF bytes of the last `impose_pdf` command, held until `last_imposed_pdf` takes them.
    last_imposed: Option<Vec<u8>>,
}

impl WasmQuireSession {
    /// An older browser library may keep the original filename as its key.
    /// Resolve both spellings, returning the actual stored key to the worker.
    fn check_font_upload<'a>(
        &mut self,
        names: &'a [String],
        upload_names: &[String],
        overwrite: bool,
        files: &[(&str, &[u8])],
        retries: Option<String>,
    ) -> Result<Vec<Option<&'a str>>, JsValue> {
        if names.len() != upload_names.len() {
            return Err(create_quire_error(
                "invalid_input",
                "Missing font upload names",
                "",
            ));
        }
        let conflicts: Vec<_> = files
            .iter()
            .map(|(name, _)| {
                library_rules::find_colliding_name(names.iter().map(String::as_str), name).or_else(
                    || {
                        let canonical = library_rules::find_colliding_name(
                            upload_names.iter().map(String::as_str),
                            name,
                        )?;
                        let index = upload_names.iter().position(|n| n == canonical)?;
                        Some(names[index].as_str())
                    },
                )
            })
            .collect();
        let replaced: Vec<_> = conflicts
            .iter()
            .flatten()
            .map(|name| name.to_string())
            .collect();
        library_rules::check_font_conflicts(&replaced, overwrite).map_err(rule_err)?;
        let retries = retries
            .as_deref()
            .map(parse_json::<Vec<String>>)
            .transpose()?
            .unwrap_or_default();
        self.inner
            .check_font_library_change(&replaced, files.iter().copied(), &[], &retries)
            .map_err(session_err)?;
        Ok(conflicts)
    }
}

#[wasm_bindgen]
impl WasmQuireSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        install_panic_hook();
        Self {
            inner: QuireSession::new()
                .with_archive_total_limit(quire_core::policy::MAX_ARCHIVE_TOTAL_BYTES),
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

    /// Project the entire ZIP while its validated bytes are still in Rust.
    /// Sending each entry to the worker and packing it back into WASM would
    /// require two more full copies of an expanded font archive.
    pub fn extract_fonts_from_zip(
        &mut self,
        zip_bytes: &[u8],
        names: Vec<String>,
        upload_names: Vec<String>,
        overwrite: bool,
        retries: Option<String>,
    ) -> Result<JsValue, JsValue> {
        let extracted = library_rules::extract_font_upload_zip(zip_bytes).map_err(rule_err)?;
        let files: Vec<_> = extracted
            .fonts
            .iter()
            .map(|font| (font.filename.as_str(), font.bytes.as_slice()))
            .collect();
        let conflicts =
            self.check_font_upload(&names, &upload_names, overwrite, &files, retries)?;
        let corrupt_names_json =
            serde_json::to_string(&extracted.skipped_corrupt_names).unwrap_or_else(|_| "[]".into());
        let result = create_font_zip_result(
            extracted.skipped_variable_count as f64,
            extracted.skipped_corrupt_count as f64,
            &corrupt_names_json,
        );
        for (font, old) in extracted.fonts.into_iter().zip(conflicts) {
            push_font_zip_entry(&result, &font.filename, &font.bytes, old);
        }
        Ok(result)
    }

    pub fn check_font_upload_capacity(
        &mut self,
        name: &str,
        bytes: &[u8],
        names: Vec<String>,
        upload_names: Vec<String>,
        overwrite: bool,
        retries: Option<String>,
    ) -> Result<Option<String>, JsValue> {
        let conflicts =
            self.check_font_upload(&names, &upload_names, overwrite, &[(name, bytes)], retries)?;
        Ok(conflicts[0].map(String::from))
    }

    pub fn prepare_font_removal(
        &mut self,
        names: Vec<String>,
        expected_state_version: Option<u64>,
    ) -> Result<WasmFontRemoval, JsValue> {
        self.inner
            .prepare_font_removal(&names, expected_state_version, None)
            .map(WasmFontRemoval)
            .map_err(session_err)
    }

    pub fn apply_font_removal(&mut self, removal: WasmFontRemoval) {
        self.inner.apply_font_removal(removal.0);
    }

    pub fn superseded_font_digests(
        &self,
        candidates: Vec<String>,
        remaining: Vec<String>,
    ) -> Vec<String> {
        self.inner.superseded_font_digests(candidates, remaining)
    }

    pub fn font_removal_targets(
        &self,
        query: &str,
        reviewed: Vec<String>,
        names: Vec<String>,
        digests: Vec<String>,
    ) -> Result<String, JsValue> {
        let targets = library_rules::font_removal_targets(
            query,
            &reviewed,
            names.iter().map(String::as_str).zip(digests),
            std::convert::identity,
        )
        .map_err(rule_err)?;
        serde_json::to_string(&targets).map_err(|err| JsValue::from_str(&err.to_string()))
    }

    pub fn prepare_file_removal(
        &mut self,
        names: Vec<String>,
        digests: Vec<String>,
    ) -> Result<WasmFontRemoval, JsValue> {
        self.inner
            .prepare_file_removal(&names, &digests)
            .map(WasmFontRemoval)
            .map_err(session_err)
    }

    /// Listing includes this book's disabled copies. A write includes only
    /// the reviewed digest, so unrelated copies never become global entries.
    pub fn review_font_quarantine(
        &self,
        state_json: &str,
        query: Option<String>,
    ) -> Result<String, JsValue> {
        let mut state = parse_quarantine_state(state_json)?;
        if let Some(query) = query {
            self.inner
                .review_font_quarantine(&mut state, &query)
                .map_err(rule_err)?;
        } else {
            self.inner
                .include_quarantined_book_fonts(&mut state.quarantined);
        }
        quarantine_json(&state)
    }

    /// Block new crash bytes before any delayed lift or reload can fail.
    pub fn stage_font_quarantine(
        &mut self,
        state_json: &str,
        previous_json: &str,
        registered: Vec<String>,
    ) -> Result<String, JsValue> {
        let state = parse_quarantine_state(state_json)?;
        let previous = parse_quarantine_state(previous_json)?;
        let book = self.inner.quarantined_book_fonts();
        let held: std::collections::HashSet<_> = registered
            .into_iter()
            .chain(book.iter().map(|entry| entry.digest.clone()))
            .collect();
        let blocked = state.blocked_digests(&state.decisions, book);
        let mut lifted = self.inner.stage_font_quarantine(&blocked);
        // Expired decisions for unrelated files require no capacity checks.
        lifted.retain(|digest| held.contains(digest));
        lifted.sort();
        if !state.follows(&previous) {
            return Err(create_quire_error(
                "font_library_changed",
                "Font decisions expired",
                "",
            ));
        }
        let purged: Vec<_> = state
            .decisions
            .iter()
            .filter(|(_, (_, decision))| *decision == FontDecision::Purged)
            .map(|(digest, _)| digest)
            .collect();
        Ok(
            serde_json::json!({ "blocked": blocked, "lifted": lifted, "purged": purged })
                .to_string(),
        )
    }

    /// Only complete purges are eligible for a new admission. A matching
    /// active quarantine, library alias or book copy keeps the bytes inert.
    pub fn font_reinstall_candidates(
        &self,
        state_json: &str,
        existing: Vec<String>,
    ) -> Result<Vec<String>, JsValue> {
        let state = parse_quarantine_state(state_json)?;
        let active = state.quarantined_digests();
        let retries = state
            .decisions
            .iter()
            .filter(|(digest, (_, decision))| {
                *decision == FontDecision::Purged && !active.contains(*digest)
            })
            .map(|(digest, _)| digest.clone());
        Ok(self.inner.superseded_font_digests(retries, existing))
    }

    pub fn installed_font_quarantine(
        &self,
        state_json: &str,
        names: Vec<String>,
        digests: Vec<String>,
        existing: Vec<String>,
    ) -> Result<String, JsValue> {
        let mut state = parse_quarantine_state(state_json)?;
        let retries = self.font_reinstall_candidates(state_json, existing)?;
        let blocked = state.blocked_digests(&state.decisions, self.inner.quarantined_book_fonts());
        for (name, digest) in names.into_iter().zip(digests) {
            if retries.contains(&digest) {
                state.reinstalled(&digest);
            } else if blocked.contains(&digest) && state.find_quarantined(&digest).is_none() {
                let added = state.promote_refs(&[ActiveFontRef {
                    digest,
                    name,
                    is_system_font: false,
                }]);
                state.record_promotions(&added);
            }
        }
        quarantine_json(&state)
    }

    /// Aliases of one quarantined digest share the same file bytes.
    pub fn check_font_reenable_capacity(
        &mut self,
        digest: String,
        names: Vec<String>,
        bytes: &[u8],
    ) -> Result<(), JsValue> {
        let files = names.iter().map(|name| (name.as_str(), bytes));
        self.inner
            .check_font_library_change(&[], files, &[], &[digest])
            .map_err(session_err)
    }

    pub fn archive_font_key(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.inner.archive_font_key())
            .map_err(|error| JsValue::from_str(&error.to_string()))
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

    pub fn preview_user_font_refs(
        &self,
        volume_id: u32,
        node_id: Option<u32>,
        page_kind: Option<String>,
        added_page_id: Option<String>,
    ) -> Result<String, JsValue> {
        let parsed_kind = match page_kind.as_deref() {
            Some(raw) => Some(
                serde_json::from_value::<quire_core::typeset::PreviewPageKind>(
                    serde_json::Value::String(raw.to_string()),
                )
                .map_err(|e| JsValue::from_str(&e.to_string()))?,
            ),
            None => None,
        };
        serde_json::to_string(&self.inner.preview_active_font_refs_for(
            volume_id,
            node_id.map(NodeId),
            parsed_kind,
            added_page_id.as_deref(),
        ))
        .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn remove_archive_font_by_digest(&mut self, digest: &str) -> bool {
        self.inner.remove_archive_font_by_digest(digest)
    }

    pub fn font_families(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.inner.font_families())
            .map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn state_version(&self) -> u64 {
        self.inner.state_version()
    }

    pub fn has_project(&self) -> bool {
        self.inner.has_project()
    }

    pub fn is_pdf(&self) -> bool {
        self.inner.project().is_ok_and(|p| p.is_pdf())
    }

    /// Runs one JSON `CoreCommand` and returns its `CoreOutput` JSON.
    pub fn execute_command(&mut self, cmd_json: &str) -> Result<String, JsValue> {
        let cmd: CoreCommand = parse_json(cmd_json)?;
        if cmd.returns_bytes() {
            return Err(session_err(SessionError::InvalidInput(
                "use the binary export call".into(),
            )));
        }
        self.last_imposed = None;
        let mut out = self.inner.execute(cmd).map_err(session_err)?;
        if let CoreOutput::ImposedPdf(imposed) = &mut out {
            self.last_imposed = Some(std::mem::take(&mut imposed.pdf_bytes));
        }
        serde_json::to_string(&out)
            .map_err(|e| session_err(SessionError::InvalidInput(e.to_string())))
    }

    /// Validates a craft-image upload, checks conflicts against `stored_json` and the open book,
    /// and verifies project archive headroom before any mutation. Returns the stored ID the
    /// upload supersedes under a different spelling.
    pub fn check_craft_upload(
        &self,
        category: &str,
        asset_id: &str,
        mime: &str,
        bytes: &[u8],
        overwrite: bool,
        stored_json: &str,
    ) -> Result<Option<String>, JsValue> {
        self.prepare_craft_upload_checked(category, asset_id, mime, bytes, overwrite, stored_json)
            .map(|prepared| prepared.replaced_id)
            .map_err(|e| e.into_js())
    }

    /// Validates a craft-image upload, verifies conflicts and project archive headroom (accounting
    /// for any superseded asset ID), and returns JSON `{"replaced_id": ..., "mime": ...}` carrying
    /// the canonical MIME sniffed from `bytes`.
    pub fn prepare_craft_upload(
        &self,
        category: &str,
        asset_id: &str,
        mime: &str,
        bytes: &[u8],
        overwrite: bool,
        stored_json: &str,
    ) -> Result<String, JsValue> {
        let prepared = self
            .prepare_craft_upload_checked(category, asset_id, mime, bytes, overwrite, stored_json)
            .map_err(|e| e.into_js())?;
        serde_json::to_string(&prepared).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    pub fn validate_image_asset(&self, mime: &str, bytes: &[u8]) -> Result<(), JsValue> {
        validate_and_decode_image_asset(mime, bytes)
            .map(|_| ())
            .map_err(|e| session_err(e.into()))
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
        let (clean_mime, _) =
            validate_and_decode_image_asset(mime, bytes).map_err(|e| session_err(e.into()))?;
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

    pub fn book_asset_export_name(&self, asset_id: &str) -> Option<String> {
        self.inner
            .book_asset_export_name(&AssetId(asset_id.to_string()))
    }

    pub fn get_asset_mime(&self, asset_id: &str) -> Result<String, JsValue> {
        self.inner
            .get_asset(&AssetId(asset_id.to_string()))
            .map(|(mime, _)| mime.to_string())
            .ok_or_else(|| session_err(SessionError::AssetNotFound(asset_id.to_string())))
    }

    /// A blocked preview is distinct from a missing asset: keep the original available to download.
    pub fn get_asset_bytes(
        &self,
        asset_id: &str,
        preview: bool,
    ) -> Result<Option<Vec<u8>>, JsValue> {
        let (mime, bytes) = self
            .inner
            .get_asset(&AssetId(asset_id.to_string()))
            .ok_or_else(|| session_err(SessionError::AssetNotFound(asset_id.to_string())))?;
        if preview && check_image_preview(mime, bytes).is_err() {
            return Ok(None);
        }
        Ok(Some(bytes.to_vec()))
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
    /// `QuireSession::import_manuscripts_stream_with_registry`.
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
        let entries: Vec<CombineManifestEntry> = parse_json(manifest_json)?;
        let options: CombineOptions = parse_json(options_json)?;
        if entries.is_empty() {
            return Err(session_err(SessionError::InvalidInput(
                "at least one manuscript file is required".into(),
            )));
        }
        if entries.len() > MAX_COMBINE_FILES {
            return Err(session_err(quire_core::importer::combine_too_many_files()));
        }
        if concatenated_bytes.len() > MAX_COMBINE_INPUT_BYTES {
            return Err(session_err(quire_core::importer::combine_too_large()));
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
                return Err(session_err(quire_core::importer::combine_too_large()));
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

    /// Appends one literary manuscript onto the open project without renumbering existing nodes.
    pub fn append_manuscript_named(
        &mut self,
        filename: &str,
        bytes: Vec<u8>,
        options_json: &str,
    ) -> Result<String, JsValue> {
        let options: AppendOptions = parse_json(options_json)?;
        let registry = full_importer_registry();
        let report = self
            .inner
            .append_manuscript_with_registry(&registry, Some(filename), bytes, options)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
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
        let manifest =
            AssetBatchManifest::new(parse_json(manifest_json)?, concatenated_bytes.len())
                .map_err(|message| session_err(SessionError::InvalidInput(message)))?;
        let payload = manifest
            .read(concatenated_bytes.as_slice())
            .map_err(|e| session_err(SessionError::InvalidInput(e.to_string())))?;
        drop(concatenated_bytes);
        let report = self
            .inner
            .stage_book_asset_batch(payload, volume_id)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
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

    pub fn last_imposed_pdf(&mut self) -> Result<Vec<u8>, JsValue> {
        self.last_imposed.take().ok_or_else(|| {
            session_err(SessionError::InvalidInput(
                "volume has not been imposed yet".into(),
            ))
        })
    }

    pub fn calibration_sheet_pdf(&mut self, volume_id: Option<u32>) -> Result<Vec<u8>, JsValue> {
        self.inner
            .generate_calibration_sheet(volume_id)
            .map_err(session_err)
    }

    pub fn export_all_signatures_zip(&mut self, volume_id: u32) -> Result<JsValue, JsValue> {
        let CoreOutput::ImposedSignaturesZip {
            zip_bytes,
            structured_warnings,
            ..
        } = self
            .inner
            .execute(CoreCommand::ImposePdf(ImposePdfArgs {
                volume_id,
                signature_index: None,
                all_signatures_zip: true,
            }))
            .map_err(session_err)?
        else {
            unreachable!()
        };
        print_result(&zip_bytes, structured_warnings)
    }

    pub fn export_test_print_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<u32>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<JsValue, JsValue> {
        let args = ExportTestPrintArgs {
            volume_id,
            node_id: node_id.map(NodeId),
            page: page_1based,
            imposed_sheet,
        };
        let CoreOutput::TestPrintPdf {
            pdf_bytes,
            structured_warnings,
        } = self
            .inner
            .execute(CoreCommand::ExportTestPrint(args))
            .map_err(session_err)?
        else {
            unreachable!()
        };
        print_result(&pdf_bytes, structured_warnings)
    }

    pub fn export_project_archive(&mut self) -> Result<Vec<u8>, JsValue> {
        self.inner.export_project_archive().map_err(session_err)
    }

    /// Exports the active literary manuscript as Clean EPUB 3.3, Styled `.docx`, Clean Markdown
    /// (`.md` or `.zip` with images), or a self-contained Typst source bundle `.zip`.
    pub fn export_manuscript(&mut self, options_json: &str) -> Result<JsValue, JsValue> {
        let args: ExportManuscriptArgs = parse_json_with_path(options_json)?;
        let res = self.inner.export_manuscript(&args).map_err(session_err)?;
        export_result(&res.report(), &res.bytes)
    }

    /// Stages a literary manuscript replacement and returns the exact dry-run report.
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

    pub fn load_project_archive(&mut self, archive_bytes: &[u8]) -> Result<String, JsValue> {
        let report = self
            .inner
            .load_project_archive(archive_bytes)
            .map_err(session_err)?;
        serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Validates, normalizes to UTF-8, and parses a raw Hunspell `.aff` + `.dic` pair without
    /// mutating the active session dictionary (matching Local Native install semantics).
    #[allow(clippy::too_many_arguments)]
    pub fn admit_dictionary_pair(
        &mut self,
        id: &str,
        name: &str,
        language: Option<String>,
        source: Option<String>,
        license: Option<String>,
        aff_bytes: &[u8],
        dic_bytes: &[u8],
    ) -> Result<JsValue, JsValue> {
        let (_loaded, files) = quire_core::spell::admit_and_parse_dictionary(
            aff_bytes,
            dic_bytes,
            id,
            name,
            language.as_deref(),
            source,
            license,
        )
        .map_err(session_err)?;
        let info_json =
            serde_json::to_string(&files.info).map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(create_dictionary_result(
            &info_json,
            &files.aff_utf8,
            &files.dic_utf8,
            "",
        ))
    }

    /// Extracts, validates, normalizes to UTF-8, and parses a `.oxt` or `.zip` dictionary pack
    /// without mutating the active session dictionary (matching Local Native install semantics).
    #[allow(clippy::too_many_arguments)]
    pub fn admit_dictionary_archive(
        &mut self,
        id_override: Option<String>,
        name_override: Option<String>,
        language_override: Option<String>,
        source: Option<String>,
        license_override: Option<String>,
        preferred_stem: Option<String>,
        zip_bytes: &[u8],
    ) -> Result<JsValue, JsValue> {
        let (_loaded, files, available_stems) =
            quire_core::spell::admit_and_parse_dictionary_archive(
                zip_bytes,
                id_override.as_deref(),
                name_override.as_deref(),
                language_override.as_deref(),
                source,
                license_override,
                preferred_stem.as_deref(),
            )
            .map_err(session_err)?;
        let info_json =
            serde_json::to_string(&files.info).map_err(|e| JsValue::from_str(&e.to_string()))?;
        let stems_json =
            serde_json::to_string(&available_stems).unwrap_or_else(|_| "[]".to_string());
        Ok(create_dictionary_result(
            &info_json,
            &files.aff_utf8,
            &files.dic_utf8,
            &stems_json,
        ))
    }

    /// Activates an already-normalized dictionary from Browser IndexedDB (skipping re-parse only
    /// when the full metadata and digest match, and preserving stored `encoding` on reload).
    pub fn load_active_dictionary(
        &mut self,
        info_json: &str,
        aff_utf8: &[u8],
        dic_utf8: &[u8],
    ) -> Result<String, JsValue> {
        let info: quire_core::spell::DictionaryInfo = parse_json(info_json)?;
        if let Some(active) = self.inner.active_dictionary_info()
            && active == &info
        {
            return serde_json::to_string(active).map_err(|e| JsValue::from_str(&e.to_string()));
        }
        let loaded = quire_core::spell::reload_normalized_dictionary(info, aff_utf8, dic_utf8)
            .map_err(session_err)?;
        let active_json =
            serde_json::to_string(&loaded.info).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.inner.set_active_dictionary(loaded);
        Ok(active_json)
    }

    /// Drops the active cached dictionary from the WASM session.
    pub fn clear_active_dictionary(&mut self) {
        self.inner.clear_active_dictionary();
    }
}

/// Validates and canonicalizes a dictionary ID via core rules so Browser Mode never mirrors them.
#[wasm_bindgen]
pub fn canonical_dictionary_id(raw: &str) -> Result<String, JsValue> {
    quire_core::spell::validate_dictionary_id(raw).map_err(session_err)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
struct PreparedCraftUpload {
    project_changed: bool,
    replaced_id: Option<String>,
    mime: &'static str,
}

#[derive(Debug)]
enum CraftUploadCheckError {
    Rule(LibraryRuleError),
    Session(SessionError),
    Parse(String),
}

impl CraftUploadCheckError {
    fn into_js(self) -> JsValue {
        match self {
            Self::Rule(e) => rule_err(e),
            Self::Session(e) => session_err(e),
            Self::Parse(msg) => create_quire_error("invalid_input", &msg, ""),
        }
    }
}

impl WasmQuireSession {
    fn prepare_craft_upload_checked(
        &self,
        category: &str,
        asset_id: &str,
        mime: &str,
        bytes: &[u8],
        overwrite: bool,
        stored_json: &str,
    ) -> Result<PreparedCraftUpload, CraftUploadCheckError> {
        let upload = library_rules::validate_craft_upload(category, asset_id, mime, bytes)
            .map_err(CraftUploadCheckError::Rule)?;
        let stored: std::collections::BTreeMap<String, Vec<String>> =
            serde_json::from_slice(stored_json.as_bytes())
                .map_err(|e| CraftUploadCheckError::Parse(e.to_string()))?;
        let in_open_book =
            self.inner.has_project() && !self.is_pdf() && self.inner.has_custom_asset(asset_id);
        let conflict_replaced = upload
            .check_conflicts(overwrite, in_open_book, |cat| {
                let names = stored.get(cat)?.iter().map(String::as_str);
                library_rules::find_colliding_name(names, asset_id).map(String::from)
            })
            .map_err(CraftUploadCheckError::Rule)?;
        if self.inner.has_project() && !self.is_pdf() {
            // A case-variant ID can remain pinned by the book or undo history.
            self.inner
                .check_craft_upload_capacity(
                    &AssetId(asset_id.to_string()),
                    upload.mime,
                    bytes.len(),
                )
                .map_err(CraftUploadCheckError::Session)?;
        }
        Ok(PreparedCraftUpload {
            project_changed: self.inner.craft_upload_changes_project(asset_id, bytes),
            replaced_id: conflict_replaced,
            mime: upload.mime,
        })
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
    fn export_and_replace_option_type_errors_name_the_offending_field() {
        for (raw, field) in [
            (r#"{"format":42}"#, "format"),
            (r#"{"format":"epub","volume_id":"one"}"#, "volume_id"),
            (
                r#"{"format":"epub","bundle_images":"yes"}"#,
                "bundle_images",
            ),
        ] {
            let err = deserialize_json_with_path::<ExportManuscriptArgs>(raw)
                .expect_err("wrong-typed export options must fail");
            assert!(err.contains(field), "error must name '{field}': {err}");
        }
        for (raw, field) in [
            (r#"{"preserve_nudges":1}"#, "preserve_nudges"),
            (r#"{"image_conflict_policy":true}"#, "image_conflict_policy"),
        ] {
            let err = deserialize_json_with_path::<ReplaceManuscriptStageOptions>(raw)
                .expect_err("wrong-typed replace options must fail");
            assert!(err.contains(field), "error must name '{field}': {err}");
        }
    }

    #[test]
    fn wasm_command_parser_rejects_duplicate_json_map_keys_identically_to_native() {
        let dup = r#"{"set_typography":{"volume_id":1,"patch":{"chapter_overrides":{"1":null,"1":{"tracking_em":0.05}}}}}"#;
        let strict_err = deserialize_json_strict::<CoreCommand>(dup)
            .expect_err("execute_command parser must reject duplicate BTreeMap keys");
        assert!(
            strict_err.contains("duplicate field"),
            "unexpected error: {strict_err}"
        );
        let path_err = deserialize_json_with_path::<CoreCommand>(dup)
            .expect_err("path parser must reject duplicate BTreeMap keys");
        assert!(
            path_err.contains("duplicate field"),
            "unexpected error: {path_err}"
        );
    }

    #[test]
    fn wasm_and_native_importer_registries_advertise_identical_supported_formats() {
        let registry = full_importer_registry();
        assert_eq!(
            registry.supported_formats(),
            vec!["epub", "docx", "html", "md", "txt", "pdf"]
        );
    }

    #[test]
    fn prepare_craft_upload_returns_sniffed_mime_and_keeps_existing_asset_on_headroom_failure() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{
            AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
        };

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#;
        let mut assets = AssetStore::default();
        // Fill 244 MiB across 4 book assets (each under the 64 MiB per-entry cap), leaving enough
        // headroom for a tiny SVG while rejecting a 13 MiB replacement above the 256 MiB ceiling.
        let chunk = vec![0u8; 61 * 1024 * 1024];
        for i in 0..4 {
            assets.insert(format!("filler-{i}"), "image/png", chunk.clone());
        }
        drop(chunk);
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Hello".into())])],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project
            .custom_assets
            .insert("Vine", "image/svg+xml", svg.to_vec());
        let archive = export_project_archive(&project).expect("export project archive");
        drop(project);

        let mut session = WasmQuireSession {
            inner: QuireSession::new()
                .with_archive_total_limit(quire_core::policy::MAX_ARCHIVE_TOTAL_BYTES),
            last_imposed: None,
        };
        session
            .inner
            .load_project_archive(&archive)
            .expect("load archive");
        drop(archive);

        // 1. Sniffed MIME overrides a wrong extension hint and reports superseded case-variant ID.
        let prepared = session
            .prepare_craft_upload_checked(
                "ornaments",
                "vine",
                "image/png",
                svg,
                true,
                r#"{"ornaments":["Vine"]}"#,
            )
            .expect("valid overwrite must succeed");
        assert!(!prepared.project_changed);
        assert_eq!(prepared.mime, "image/svg+xml");
        assert_eq!(prepared.replaced_id.as_deref(), Some("Vine"));

        // 2. When the replacement exceeds remaining archive headroom, prepare_craft_upload_checked
        //    fails BEFORE any session mutation, leaving the existing `"Vine"` custom asset intact.
        let mut larger_svg = Vec::with_capacity(13 * 1024 * 1024 + 128);
        larger_svg.extend_from_slice(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><!-- "#,
        );
        larger_svg.resize(13 * 1024 * 1024, b'x');
        larger_svg.extend_from_slice(b" --></svg>");
        let err = session
            .prepare_craft_upload_checked(
                "ornaments",
                "vine",
                "image/svg+xml",
                &larger_svg,
                true,
                r#"{"ornaments":["Vine"]}"#,
            )
            .expect_err("headroom-exceeding overwrite must be rejected before mutation");
        assert!(
            matches!(err, CraftUploadCheckError::Session(_)),
            "expected session headroom rejection, got {err:?}"
        );
        assert!(
            session.inner.has_custom_asset("Vine"),
            "previous asset must remain intact after rejected overwrite"
        );
        assert!(
            !session.inner.has_custom_asset("vine"),
            "rejected overwrite must not insert the new asset"
        );
    }
}
