mod quarantine;
// The embedded Studio UI serves the engine's Liberation Serif bytes by path (`build.rs`), so a
// build without `web/dist` leaves nothing here unused.
pub(crate) mod system_fonts;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::SystemTime;

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use quire_core::images::{image_mime_to_ext, validate_and_decode_image_asset};
use quire_core::library_rules::{
    CRAFT_CATEGORIES, check_font_conflicts, extract_font_upload_zip, font_upload_name,
    normalized_asset_key, sanitize_font_filename, validate_asset_id, validate_craft_upload,
    validate_font_upload,
};
use quire_core::model::AssetId;
use quire_core::session::QuireSession;
use quire_core::typeset::{
    FontAdmissionRecord, FontRegistry, QuarantinedFontEntry, font_bytes_digest, font_family_names,
    is_zip_bytes,
};

use self::quarantine::FontQuarantineStore;

use crate::files::sanitize_filename;
use crate::host::{HostOpError, atomic_write, is_regular_non_symlink_file};

use self::system_fonts::{shared_base_system_fonts, shared_cjk_system_fonts};

#[derive(Debug, Clone)]
pub struct InstalledFontsReport {
    pub filenames: Vec<String>,
    pub saved_paths: Vec<String>,
    pub faces_added: usize,
    pub skipped_variable_count: usize,
    pub skipped_corrupt_count: usize,
    pub skipped_corrupt_names: Vec<String>,
    pub admission_records: Vec<FontAdmissionRecord>,
    pub font_rev: u64,
    pub reloaded_session_fonts: bool,
}

#[derive(Debug, Serialize)]
pub struct LocalAssetListing {
    pub root_dir: String,
    pub fonts: Vec<String>,
    pub font_families: BTreeMap<String, Vec<String>>,
    pub font_digests: BTreeMap<String, String>,
    pub quarantined_fonts: Vec<QuarantinedFontEntry>,
    pub initials: Vec<String>,
    pub initial_letters: BTreeMap<String, char>,
    pub ornaments: Vec<String>,
    pub pages: Vec<String>,
}

/// Maximum size for an optional Local Native user-supplied `theme.css` override (256 KiB).
pub const MAX_CUSTOM_THEME_CSS_BYTES: usize = 256 * 1024;
/// Bound on the per-process craft-asset change journal so long-running servers stay O(1) RAM.
const MAX_CRAFT_HISTORY_ENTRIES: usize = 4096;

/// Failure from [`ThemeCssStore`] distinguishing oversized files (HTTP 413), caller validation
/// errors (HTTP 400), and host filesystem I/O failures (HTTP 500).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeCssError {
    TooLarge(String),
    InvalidInput(String),
    Io(String),
}

/// Persistent user-supplied `theme.css` store bound to an injected file path.
pub struct ThemeCssStore {
    path: PathBuf,
}

impl ThemeCssStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_present(&self) -> bool {
        is_regular_non_symlink_file(&self.path)
    }

    /// Reads the optional user-supplied `theme.css` override (capped at `MAX_CUSTOM_THEME_CSS_BYTES`).
    pub fn read(&self) -> Result<Option<Vec<u8>>, ThemeCssError> {
        let meta = match fs::symlink_metadata(&self.path) {
            Ok(m) if m.file_type().is_file() => m,
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(ThemeCssError::Io(format!("stat custom theme CSS: {e}"))),
        };
        if meta.len() as usize > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(ThemeCssError::TooLarge(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            )));
        }
        let bytes = fs::read(&self.path)
            .map_err(|e| ThemeCssError::Io(format!("read custom theme CSS: {e}")))?;
        if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(ThemeCssError::TooLarge(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            )));
        }
        Ok(Some(bytes))
    }

    /// Writes a user-supplied `theme.css` override (UTF-8, capped at `MAX_CUSTOM_THEME_CSS_BYTES`,
    /// refusing symlinks).
    pub fn write(&self, bytes: &[u8]) -> Result<(), ThemeCssError> {
        if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(ThemeCssError::TooLarge(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            )));
        }
        std::str::from_utf8(bytes).map_err(|_| {
            ThemeCssError::InvalidInput("custom theme.css must be valid UTF-8 text".to_string())
        })?;
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && !meta.file_type().is_file()
        {
            return Err(ThemeCssError::InvalidInput(
                "refusing to overwrite non-regular file at theme.css path".into(),
            ));
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| ThemeCssError::Io(format!("create theme directory: {e}")))?;
        }
        atomic_write(&self.path, bytes).map_err(|e| ThemeCssError::Io(e.to_string()))
    }

    /// Removes the custom `theme.css` override if present (refusing symlinks or non-regular files).
    pub fn delete(&self) -> Result<bool, ThemeCssError> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_file() => {
                fs::remove_file(&self.path)
                    .map_err(|e| ThemeCssError::Io(format!("remove custom theme CSS: {e}")))?;
                Ok(true)
            }
            Ok(_) => Err(ThemeCssError::InvalidInput(
                "refusing to remove non-regular file at theme.css path".into(),
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(ThemeCssError::Io(format!("stat custom theme CSS: {e}"))),
        }
    }
}

struct AssetLibraryState {
    font_rev: u64,
    craft_rev: u64,
    craft_history_floor: u64,
    touched_craft_ids: BTreeMap<String, u64>,
    max_history_entries: usize,
}

impl AssetLibraryState {
    fn new(max_history_entries: usize) -> Self {
        Self {
            // Start at 1 so a `synced_font_rev` of 0 always triggers a retry after a transient read failure.
            font_rev: 1,
            craft_rev: 0,
            craft_history_floor: 0,
            touched_craft_ids: BTreeMap::new(),
            max_history_entries,
        }
    }

    fn record_craft_change(&mut self, asset_id: &str) -> u64 {
        self.craft_rev = self.craft_rev.wrapping_add(1);
        let rev = self.craft_rev;
        self.touched_craft_ids.insert(asset_id.to_string(), rev);
        if self.touched_craft_ids.len() > self.max_history_entries
            && let Some((oldest_id, oldest_rev)) = self
                .touched_craft_ids
                .iter()
                .min_by_key(|(_, r)| **r)
                .map(|(k, r)| (k.clone(), *r))
        {
            self.touched_craft_ids.remove(&oldest_id);
            self.craft_history_floor = self.craft_history_floor.max(oldest_rev);
        }
        rev
    }
}

enum SystemFontsSource {
    #[cfg(test)]
    Fixed(Arc<FontRegistry>),
    Host,
}

impl SystemFontsSource {
    fn base_fonts(&self) -> Arc<FontRegistry> {
        match self {
            #[cfg(test)]
            Self::Fixed(reg) => Arc::clone(reg),
            Self::Host => shared_base_system_fonts(),
        }
    }

    fn cjk_fonts(&self) -> Option<Arc<FontRegistry>> {
        match self {
            #[cfg(test)]
            Self::Fixed(_) => None,
            Self::Host => Some(shared_cjk_system_fonts()),
        }
    }
}

#[derive(Clone)]
struct CachedFontMeta {
    len: u64,
    modified: Option<SystemTime>,
    families: Vec<String>,
    digest: String,
    quarantined: bool,
}

/// Shared local font & craft asset library (`<data_root>/assets`) with per-process monotonic
/// revision tracking so fonts and craft images installed, overwritten, or removed in one
/// HTTP/MCP session propagate immediately to sibling sessions within the same server process
/// without clobbering archive-embedded assets or fonts.
///
/// Separate CLI processes sharing the same data directory do not share in-memory revisions and
/// read disk state directly on list/open/reload.
pub struct AssetLibrary {
    root: PathBuf,
    system_fonts: SystemFontsSource,
    #[cfg(test)]
    test_cjk_fonts: Mutex<Option<Arc<FontRegistry>>>,
    quarantine: FontQuarantineStore,
    font_rev_fast: AtomicU64,
    craft_rev_fast: AtomicU64,
    state: RwLock<AssetLibraryState>,
    font_meta_cache: Mutex<HashMap<String, CachedFontMeta>>,
}

/// RAII compile sentinel guard that records active non-bundled fonts in `font-quarantine.json`
/// before Typst compilation or export begins. Normal completion clears the sentinel; a caught
/// panic promotes those fonts immediately; an abort (`SIGABRT`) leaves the sentinel on disk so
/// the next startup promotes them automatically.
pub struct CompileFontGuard<'a> {
    library: &'a AssetLibrary,
    token: Option<u64>,
}

impl Drop for CompileFontGuard<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            self.library
                .end_compile_guard(token, std::thread::panicking());
        }
    }
}

#[cfg(test)]
fn default_quarantine_path(assets_root: &Path) -> PathBuf {
    // Keep test-only default quarantine state inside the per-test assets root so concurrent tests
    // under the OS temp directory never share one lock file or scan the whole temp directory.
    assets_root.join("font-quarantine.json")
}

impl AssetLibrary {
    pub fn with_host_system_fonts(root: PathBuf, quarantine_path: PathBuf) -> Self {
        Self::with_source_config(
            root,
            SystemFontsSource::Host,
            quarantine_path,
            MAX_CRAFT_HISTORY_ENTRIES,
        )
    }

    #[cfg(test)]
    pub fn with_system_fonts(root: PathBuf, system_fonts: Arc<FontRegistry>) -> Self {
        let qpath = default_quarantine_path(&root);
        Self::with_config(root, system_fonts, qpath, MAX_CRAFT_HISTORY_ENTRIES)
    }

    #[cfg(test)]
    pub fn with_quarantine_path(
        root: PathBuf,
        system_fonts: Arc<FontRegistry>,
        quarantine_path: PathBuf,
    ) -> Self {
        Self::with_config(
            root,
            system_fonts,
            quarantine_path,
            MAX_CRAFT_HISTORY_ENTRIES,
        )
    }

    #[cfg(test)]
    fn with_config(
        root: PathBuf,
        system_fonts: Arc<FontRegistry>,
        quarantine_path: PathBuf,
        max_history_entries: usize,
    ) -> Self {
        Self::with_source_config(
            root,
            SystemFontsSource::Fixed(system_fonts),
            quarantine_path,
            max_history_entries,
        )
    }

    fn with_source_config(
        root: PathBuf,
        system_fonts: SystemFontsSource,
        quarantine_path: PathBuf,
        max_history_entries: usize,
    ) -> Self {
        Self {
            root,
            system_fonts,
            #[cfg(test)]
            test_cjk_fonts: Mutex::new(None),
            quarantine: FontQuarantineStore::open(quarantine_path),
            font_rev_fast: AtomicU64::new(1),
            craft_rev_fast: AtomicU64::new(0),
            state: RwLock::new(AssetLibraryState::new(max_history_entries)),
            font_meta_cache: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_cjk_fonts(&self, cjk: Arc<FontRegistry>) {
        *self
            .test_cjk_fonts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(cjk);
    }

    fn resolve_cjk_fonts(&self) -> Option<Arc<FontRegistry>> {
        #[cfg(test)]
        if let Some(cjk) = self
            .test_cjk_fonts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return Some(cjk);
        }
        self.system_fonts.cjk_fonts()
    }

    /// Records the session's active non-bundled fonts referenced by `volume_id` (plus any
    /// optional dry-run preview font families) before starting a compile or export, returning a
    /// guard that clears (or promotes on panic) this instance's sentinel.
    pub fn begin_compile_guard(
        &self,
        session: &QuireSession,
        volume_id: Option<u32>,
        extra_families: &[&str],
    ) -> CompileFontGuard<'_> {
        let active = session.referenced_active_font_refs(volume_id, extra_families);
        let token = self.quarantine.begin_compile(active);
        CompileFontGuard {
            library: self,
            token,
        }
    }

    #[cfg(test)]
    pub(crate) fn simulate_crash_release_owner_lock(&self) {
        self.quarantine.simulate_crash_release_owner_lock();
    }

    fn end_compile_guard(&self, token: u64, panicking: bool) {
        if self.quarantine.end_compile(token, panicking) {
            let mut st = self.write_state();
            st.font_rev = st.font_rev.wrapping_add(1);
            if st.font_rev == 0 {
                st.font_rev = 1;
            }
            self.font_rev_fast.store(st.font_rev, Ordering::Release);
        }
    }

    /// Lock-free current font library revision for fast cross-session staleness checks.
    pub fn font_revision(&self) -> u64 {
        self.font_rev_fast.load(Ordering::Acquire)
    }

    /// Synchronizes `font_rev` with cross-process updates to `font-quarantine.json` (for example
    /// when a sibling `quire mcp` or CLI process quarantines or re-enables a font while `quire
    /// serve` is running), returning the latest font revision.
    pub fn sync_quarantine_from_disk(&self) -> u64 {
        if self.quarantine.sync_if_disk_changed() {
            let mut st = self.write_state();
            st.font_rev = st.font_rev.wrapping_add(1);
            if st.font_rev == 0 {
                st.font_rev = 1;
            }
            let next_rev = st.font_rev;
            self.font_rev_fast.store(next_rev, Ordering::Release);
            self.invalidate_font_meta_cache();
            return next_rev;
        }
        self.font_revision()
    }

    /// Lock-free current craft-asset revision for fast cross-session staleness checks.
    pub fn craft_revision(&self) -> u64 {
        self.craft_rev_fast.load(Ordering::Acquire)
    }

    fn read_state(&self) -> RwLockReadGuard<'_, AssetLibraryState> {
        self.state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write_state(&self) -> RwLockWriteGuard<'_, AssetLibraryState> {
        self.state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn invalidate_font_meta_cache(&self) {
        self.font_meta_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    pub fn list(&self) -> LocalAssetListing {
        let _guard = self.read_state();
        let quarantined_fonts = self.quarantine.list_quarantined();
        let quarantined_digests: HashSet<String> = quarantined_fonts
            .iter()
            .map(|entry| entry.digest.clone())
            .collect();
        let listed = list_fonts_with_families(
            &self.root.join("fonts"),
            &self.font_meta_cache,
            &quarantined_digests,
        );
        let initials = list_dir_stems(&self.root.join("initials"));
        LocalAssetListing {
            root_dir: self.root.display().to_string(),
            fonts: listed.names,
            font_families: listed.families,
            font_digests: listed.digests,
            quarantined_fonts,
            initial_letters: quire_core::library_rules::initial_asset_letters(&initials),
            initials,
            ornaments: list_dir_stems(&self.root.join("ornaments")),
            pages: list_dir_stems(&self.root.join("pages")),
        }
    }

    fn reload_session_fonts_locked(
        &self,
        session: &mut QuireSession,
        include_cjk: bool,
    ) -> Result<(), HostOpError> {
        let quarantined = self.quarantine.quarantined_digests();
        let disk_fonts = read_user_font_files(&self.root)?;
        session.clear_fonts();
        session.set_quarantined_font_digests(quarantined.clone());
        for (file_name, bytes) in disk_fonts {
            if quarantined.contains(&font_bytes_digest(&bytes)) {
                continue;
            }
            let _ = session.add_user_font_bytes(file_name, bytes);
        }
        let base_fonts = self.system_fonts.base_fonts();
        let _ = session.add_shared_fonts(&base_fonts);
        if include_cjk && let Some(cjk_fonts) = self.resolve_cjk_fonts() {
            let _ = session.add_shared_fonts(&cjk_fonts);
        }
        Ok(())
    }

    /// Loads user fonts from disk plus base shared system fonts into a fresh session, returning the
    /// font revision snapshot that was loaded. Concurrent session creation acquires a shared read
    /// lock so `initialize` calls do not serialize behind one another.
    pub fn load_fonts_into(&self, session: &mut QuireSession) -> Result<u64, HostOpError> {
        let st = self.read_state();
        let quarantined = self.quarantine.quarantined_digests();
        session.set_quarantined_font_digests(quarantined.clone());
        let _ = load_user_fonts_from(&self.root, session, &quarantined)?;
        let base_fonts = self.system_fonts.base_fonts();
        let _ = session.add_shared_fonts(&base_fonts);
        Ok(st.font_rev)
    }

    /// Attaches the lazy CJK system font tier to `session` when backed by host system fonts.
    pub fn load_cjk_fonts_into(&self, session: &mut QuireSession) -> usize {
        let Some(cjk_fonts) = self.resolve_cjk_fonts() else {
            return 0;
        };
        session.add_shared_fonts(&cjk_fonts)
    }

    /// Rebuilds a session's font registry from disk + shared system fonts so installations,
    /// overwrites, and removals from any session take effect immediately while keeping any
    /// archive-embedded fonts intact.
    #[cfg(test)]
    pub fn reload_fonts_into(&self, session: &mut QuireSession) -> Result<u64, HostOpError> {
        self.reload_fonts_into_with_cjk(session, false)
    }

    /// Same as `reload_fonts_into`, re-attaching the lazy CJK system font tier when `include_cjk`
    /// is true so sessions working with CJK content keep their CJK faces across reloads.
    pub fn reload_fonts_into_with_cjk(
        &self,
        session: &mut QuireSession,
        include_cjk: bool,
    ) -> Result<u64, HostOpError> {
        let st = self.read_state();
        self.reload_session_fonts_locked(session, include_cjk)?;
        Ok(st.font_rev)
    }

    /// Re-enables a quarantined font (matched by SHA-256 digest or filename), persists the
    /// updated quarantine list, bumps the font revision, and reloads fonts into `session`.
    pub fn reenable_quarantined_font(
        &self,
        session: &mut QuireSession,
        id_or_digest: &str,
    ) -> Result<(bool, u64), HostOpError> {
        let trimmed = id_or_digest.trim();
        if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
            return Err(HostOpError::invalid_input(
                "asset_id must be a non-empty font filename or SHA-256 digest",
            ));
        }
        let mut st = self.write_state();
        let removed = self.quarantine.reenable(trimmed)?;
        if removed.is_none() {
            return Ok((false, st.font_rev));
        }
        st.font_rev = st.font_rev.wrapping_add(1);
        if st.font_rev == 0 {
            st.font_rev = 1;
        }
        let new_rev = st.font_rev;
        self.font_rev_fast.store(new_rev, Ordering::Release);
        self.reload_session_fonts_locked(session, false)?;
        Ok((true, new_rev))
    }

    /// Clears this host instance's in-flight font sentinel on deliberate shutdown so stopping the
    /// server mid-compile never quarantines healthy fonts on the next launch.
    pub fn abandon_font_quarantine_on_shutdown(&self) {
        self.quarantine.abandon_in_flight_on_shutdown();
    }

    /// Loads all saved local craft assets into a newly opened EPUB project without clobbering
    /// archive-embedded custom assets, recording library-sourced IDs in `library_craft_ids`.
    pub fn load_craft_assets_into(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
    ) -> (usize, u64) {
        library_craft_ids.clear();
        let st = self.read_state();
        if !session.has_project() || session.project().is_ok_and(|p| p.is_pdf()) {
            return (0, st.craft_rev);
        }
        let disk_assets = scan_local_craft_assets(&self.root);
        let mut loaded = 0usize;
        for (id, (mime, bytes)) in disk_assets {
            if session.ensure_custom_asset(&id, mime, bytes) {
                library_craft_ids.insert(id);
                loaded += 1;
            }
        }
        (loaded, st.craft_rev)
    }

    /// Applies craft-asset changes (installs, overwrites, removals) made since `since_rev` into
    /// an existing session's active EPUB project. Only IDs sourced from the local library (tracked
    /// in `library_craft_ids`) are overwritten or removed; same-ID archive-embedded assets belonging
    /// to this session's open book are never clobbered or deleted.
    /// Returns the synchronized revision and whether a saved book asset changed.
    pub fn sync_craft_assets_into(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
        since_rev: u64,
    ) -> (u64, bool) {
        if self.craft_revision() == since_rev {
            return (since_rev, false);
        }
        let st = self.read_state();
        if st.craft_rev == since_rev {
            return (since_rev, false);
        }
        if !session.has_project() || session.project().is_ok_and(|p| p.is_pdf()) {
            library_craft_ids.clear();
            return (st.craft_rev, false);
        }
        let mut project_changed = false;
        if since_rev < st.craft_history_floor {
            let disk_assets = scan_local_craft_assets(&self.root);
            let removed_ids: Vec<String> = library_craft_ids
                .iter()
                .filter(|id| !disk_assets.contains_key(*id))
                .cloned()
                .collect();
            for id in removed_ids {
                library_craft_ids.remove(&id);
                let _ = session.remove_custom_asset(&AssetId(id));
            }
            for (id, (mime, bytes)) in disk_assets {
                project_changed |=
                    apply_library_craft_upsert(session, library_craft_ids, &id, mime, bytes);
            }
            return (st.craft_rev, project_changed);
        }

        for (asset_id, &rev) in &st.touched_craft_ids {
            if rev <= since_rev {
                continue;
            }
            if let Some((mime, bytes)) = read_local_craft_asset_exact(&self.root, asset_id) {
                project_changed |=
                    apply_library_craft_upsert(session, library_craft_ids, asset_id, mime, bytes);
            } else if library_craft_ids.remove(asset_id) {
                let _ = session.remove_custom_asset(&AssetId(asset_id.clone()));
            }
        }
        (st.craft_rev, project_changed)
    }

    /// Registers an uploaded single font (`.ttf`/`.otf`/`.ttc`) or font `.zip` archive
    /// into the persistent library and active session.
    pub fn install_font_upload(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<InstalledFontsReport, HostOpError> {
        if raw_filename.to_ascii_lowercase().ends_with(".zip") || is_zip_bytes(&bytes) {
            return self.install_font_zip_with_writer(session, bytes, overwrite, atomic_write);
        }

        let (saved_path, faces_added, admission, font_rev, reloaded_session_fonts) =
            self.install_font_bytes_inner(session, raw_filename, bytes, overwrite)?;
        let filename = Path::new(&saved_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(raw_filename)
            .to_string();
        Ok(InstalledFontsReport {
            filenames: vec![filename],
            saved_paths: vec![saved_path],
            faces_added,
            skipped_variable_count: 0,
            skipped_corrupt_count: 0,
            skipped_corrupt_names: Vec::new(),
            admission_records: admission.into_iter().collect(),
            font_rev,
            reloaded_session_fonts,
        })
    }

    fn install_font_zip_with_writer(
        &self,
        session: &mut QuireSession,
        bytes: Vec<u8>,
        overwrite: bool,
        mut write_fn: impl FnMut(&Path, &[u8]) -> Result<(), HostOpError>,
    ) -> Result<InstalledFontsReport, HostOpError> {
        let extracted = extract_font_upload_zip(&bytes)?;
        let quarantined = self.quarantine.quarantined_digests();
        let mut prepared: Vec<(String, Vec<u8>)> = Vec::with_capacity(extracted.fonts.len());
        let mut admission_records: Vec<FontAdmissionRecord> = Vec::new();
        let mut faces_added = 0usize;
        for font in extracted.fonts {
            if !quarantined.contains(&font_bytes_digest(&font.bytes)) {
                let record = validate_font_upload(&font.bytes)?;
                faces_added = faces_added.saturating_add(record.face_count);
                admission_records.push(record);
            }
            prepared.push((font.filename, font.bytes));
        }

        let mut st = self.write_state();
        let dst_dir = self.root.join("fonts");
        let mut stored_names = Vec::new();
        let mut existing_paths: Vec<Option<PathBuf>> = Vec::with_capacity(prepared.len());
        for (safe_name, _) in &prepared {
            let existing = find_colliding_font_file(&dst_dir, safe_name)?;
            if let Some(ref existing_path) = existing {
                stored_names.push(stored_file_name(existing_path, safe_name));
            }
            existing_paths.push(existing);
        }
        check_font_conflicts(&stored_names, overwrite)?;
        let existed_any = !stored_names.is_empty();

        fs::create_dir_all(&dst_dir)
            .map_err(|e| HostOpError::io(format!("create fonts dir: {e}")))?;
        let mut written_paths: Vec<PathBuf> = Vec::with_capacity(prepared.len());
        let mut filenames: Vec<String> = Vec::with_capacity(prepared.len());
        let mut saved_paths: Vec<String> = Vec::with_capacity(prepared.len());
        for ((safe_name, font_bytes), old_opt) in prepared.iter().zip(existing_paths) {
            let old_digest = old_opt
                .as_ref()
                .and_then(|p| fs::read(p).ok())
                .map(|b| font_bytes_digest(&b));
            let new_digest = font_bytes_digest(font_bytes);
            let dst = dst_dir.join(safe_name);
            if let Err(err) = write_fn(&dst, font_bytes) {
                if !existed_any {
                    for prev in &written_paths {
                        let _ = fs::remove_file(prev);
                    }
                }
                if !written_paths.is_empty() {
                    self.invalidate_font_meta_cache();
                }
                return Err(err);
            }
            if let Some(old_path) = old_opt {
                remove_superseded_file(&dst_dir, &old_path, safe_name);
            }
            if let Some(ref replaced) = old_digest
                && replaced != &new_digest
            {
                let _ = self.quarantine.remove_matching(replaced);
            }
            written_paths.push(dst.clone());
            filenames.push(safe_name.clone());
            saved_paths.push(dst.display().to_string());
        }

        st.font_rev = st.font_rev.wrapping_add(1);
        if st.font_rev == 0 {
            st.font_rev = 1;
        }
        let new_rev = st.font_rev;
        self.font_rev_fast.store(new_rev, Ordering::Release);
        self.invalidate_font_meta_cache();

        if existed_any {
            self.reload_session_fonts_locked(session, false)?;
        } else {
            let quarantined = self.quarantine.quarantined_digests();
            for (safe_name, font_bytes) in prepared {
                if quarantined.contains(&font_bytes_digest(&font_bytes)) {
                    continue;
                }
                let _ = session.add_user_font_bytes(safe_name, font_bytes);
            }
        }

        Ok(InstalledFontsReport {
            filenames,
            saved_paths,
            faces_added,
            skipped_variable_count: extracted.skipped_variable_count,
            skipped_corrupt_count: extracted.skipped_corrupt_count,
            skipped_corrupt_names: extracted.skipped_corrupt_names,
            admission_records,
            font_rev: new_rev,
            reloaded_session_fonts: existed_any,
        })
    }

    /// Registers uploaded font bytes into the persistent library and active session, returning
    /// `(saved_path, faces_added, new_font_rev)`.
    #[cfg(test)]
    pub fn install_font_bytes(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, usize, u64), HostOpError> {
        let (saved_path, faces, _, new_rev, _) =
            self.install_font_bytes_inner(session, raw_filename, bytes, overwrite)?;
        Ok((saved_path, faces, new_rev))
    }

    fn install_font_bytes_inner(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, usize, Option<FontAdmissionRecord>, u64, bool), HostOpError> {
        let safe_name = font_upload_name(raw_filename, &bytes)?;
        let new_digest = font_bytes_digest(&bytes);
        let is_quarantined = self.quarantine.quarantined_digests().contains(&new_digest);
        // Validate before locking or touching disk/session state; never re-parse quarantined bytes.
        let (faces, admission) = if is_quarantined {
            (0usize, None)
        } else {
            let record = validate_font_upload(&bytes)?;
            (record.face_count, Some(record))
        };

        let mut st = self.write_state();
        let dst_dir = self.root.join("fonts");
        let dst = dst_dir.join(&safe_name);
        let existing = find_colliding_font_file(&dst_dir, &safe_name)?;
        let existed = existing.is_some();
        let stored_names: Vec<String> = existing
            .iter()
            .map(|path| stored_file_name(path, &safe_name))
            .collect();
        check_font_conflicts(&stored_names, overwrite)?;

        let old_digest = existing
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .map(|b| font_bytes_digest(&b));
        fs::create_dir_all(&dst_dir)
            .map_err(|e| HostOpError::io(format!("create fonts dir: {e}")))?;
        atomic_write(&dst, &bytes)?;
        if let Some(old_path) = existing {
            remove_superseded_file(&dst_dir, &old_path, &safe_name);
        }
        if let Some(ref replaced) = old_digest
            && replaced != &new_digest
        {
            let _ = self.quarantine.remove_matching(replaced);
        }

        st.font_rev = st.font_rev.wrapping_add(1);
        if st.font_rev == 0 {
            st.font_rev = 1;
        }
        let new_rev = st.font_rev;
        self.font_rev_fast.store(new_rev, Ordering::Release);
        self.invalidate_font_meta_cache();

        if existed {
            // Overwriting an existing font file must drop its replaced faces cleanly.
            self.reload_session_fonts_locked(session, false)?;
        } else if !is_quarantined && !self.quarantine.quarantined_digests().contains(&new_digest) {
            let _ = session.add_user_font_bytes(&safe_name, bytes);
        }
        Ok((
            dst.display().to_string(),
            faces,
            admission,
            new_rev,
            existed,
        ))
    }

    /// Registers uploaded craft image bytes into the persistent library and active EPUB project,
    /// keyed strictly by `asset_id` (+ normalized extension) across a single global craft namespace.
    /// Returns `(saved_path, new_craft_rev)`.
    #[allow(clippy::too_many_arguments)]
    pub fn install_craft_asset_bytes(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
        category: &str,
        asset_id: &str,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, u64), HostOpError> {
        let hint_mime = guess_mime(Path::new(&sanitize_filename(raw_filename)));
        let upload = validate_craft_upload(category, asset_id, hint_mime, &bytes)?;
        let mime = upload.mime;
        let stored_name = format!("{asset_id}.{}", image_mime_to_ext(mime));

        let mut st = self.write_state();
        let dst_dir = self.root.join(category);
        let in_open_book = session.has_project()
            && !session.project().is_ok_and(|p| p.is_pdf())
            && session.has_custom_asset(asset_id);
        let mut existing = None;
        let replaced_stem = upload.check_conflicts(overwrite, in_open_book, |cat| {
            let path = find_asset_file_by_id(&self.root.join(cat), asset_id)?;
            let stem = path.file_stem().and_then(|s| s.to_str()).map(String::from);
            if cat == category {
                existing = Some(path);
            }
            stem
        })?;

        if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
            session
                .check_craft_upload_capacity(&AssetId(asset_id.to_string()), mime, bytes.len())
                .map_err(HostOpError::from_session)?;
        }

        fs::create_dir_all(&dst_dir)
            .map_err(|e| HostOpError::io(format!("create {category} dir: {e}")))?;
        let dst = dst_dir.join(&stored_name);
        atomic_write(&dst, &bytes)?;
        if let Some(old_path) = existing {
            remove_superseded_file(&dst_dir, &old_path, &stored_name);
        }

        if let Some(ref old_stem) = replaced_stem {
            st.record_craft_change(old_stem);
        }
        let new_rev = st.record_craft_change(asset_id);
        self.craft_rev_fast.store(new_rev, Ordering::Release);

        // Register in active EPUB project if one is loaded (still allow installing to the
        // persistent library when no book is loaded or while a pre-typeset PDF is open).
        if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
            if let Some(old_stem) = replaced_stem
                && library_craft_ids.remove(&old_stem)
            {
                let _ = session.remove_custom_asset(&AssetId(old_stem));
            }
            session
                .add_custom_asset(asset_id, mime, bytes)
                .map_err(HostOpError::from_session)?;
            library_craft_ids.insert(asset_id.to_string());
        }
        Ok((dst.display().to_string(), new_rev))
    }

    /// Reads a saved craft image (`initials`, `ornaments`, or `pages`) from the persistent local
    /// asset library for Studio thumbnails even when no book project is currently loaded.
    pub fn read_craft_asset(
        &self,
        category: Option<&str>,
        asset_id: &str,
    ) -> Option<(String, Vec<u8>)> {
        let _guard = self.read_state();
        read_local_craft_asset_from(&self.root, category, asset_id)
    }

    /// Removes a saved font, initial, ornament, or page image from the persistent local library
    /// and updates the active session immediately. Returns `(removed_from_disk, latest_rev)`.
    pub fn remove_asset(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
        category: &str,
        name_or_id: &str,
    ) -> Result<(bool, u64), HostOpError> {
        if category != "fonts" && !CRAFT_CATEGORIES.contains(&category) {
            return Err(HostOpError::invalid_input(
                "category must be 'fonts', 'initials', 'ornaments', or 'pages'",
            ));
        }
        validate_asset_id(name_or_id)?;

        let mut st = self.write_state();
        if category == "fonts" {
            let quarantined_entry = self.quarantine.find_quarantined(name_or_id);
            let mut deleted_digest: Option<String> = None;
            let fonts_dir = self.root.join("fonts");
            if let Some(existing_path) = find_font_file_for_removal(&fonts_dir, name_or_id)?
                && let Ok(bytes) = fs::read(&existing_path)
            {
                deleted_digest = Some(font_bytes_digest(&bytes));
            }
            let mut removed_key = remove_local_asset_in(&self.root, category, name_or_id)?;
            if removed_key.is_none()
                && let Some(ref entry) = quarantined_entry
                && !entry.is_system_font
                && validate_asset_id(&entry.name).is_ok()
                && let Some(existing_path) = find_font_file_for_removal(&fonts_dir, &entry.name)?
                && fs::read(&existing_path)
                    .ok()
                    .is_some_and(|bytes| font_bytes_digest(&bytes) == entry.digest)
            {
                deleted_digest = Some(entry.digest.clone());
                removed_key = remove_local_asset_in(&self.root, category, &entry.name)?;
            }

            let mut quarantine_removed = !self.quarantine.remove_matching(name_or_id)?.is_empty();
            if let Some(ref digest) = deleted_digest {
                quarantine_removed |= !self.quarantine.remove_matching(digest)?.is_empty();
            }
            if let Some(ref entry) = quarantined_entry
                && !entry.is_system_font
            {
                quarantine_removed |= !self.quarantine.remove_matching(&entry.digest)?.is_empty();
            }

            let mut archive_removed = session.remove_archive_font_by_digest(name_or_id);
            if let Some(ref digest) = deleted_digest {
                archive_removed |= session.remove_archive_font_by_digest(digest);
            }
            if let Some(ref entry) = quarantined_entry {
                archive_removed |= session.remove_archive_font_by_digest(&entry.digest);
            }

            if removed_key.is_some() || quarantine_removed || archive_removed {
                st.font_rev = st.font_rev.wrapping_add(1);
                if st.font_rev == 0 {
                    st.font_rev = 1;
                }
                let new_rev = st.font_rev;
                self.font_rev_fast.store(new_rev, Ordering::Release);
                self.invalidate_font_meta_cache();
                self.reload_session_fonts_locked(session, false)?;
                Ok((true, new_rev))
            } else {
                Ok((false, st.font_rev))
            }
        } else {
            let removed_key = remove_local_asset_in(&self.root, category, name_or_id)?;
            if let Some(stem) = removed_key {
                let new_rev = st.record_craft_change(&stem);
                self.craft_rev_fast.store(new_rev, Ordering::Release);
                if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
                    if let Some((mime, bytes)) = read_local_craft_asset_exact(&self.root, &stem) {
                        if library_craft_ids.contains(&stem) {
                            let _ = session.add_custom_asset(&stem, &mime, bytes);
                        }
                    } else if library_craft_ids.remove(&stem) {
                        let _ = session.remove_custom_asset(&AssetId(stem));
                    }
                }
                Ok((true, new_rev))
            } else {
                Ok((false, st.craft_rev))
            }
        }
    }
}

fn apply_library_craft_upsert(
    session: &mut QuireSession,
    library_craft_ids: &mut HashSet<String>,
    asset_id: &str,
    mime: String,
    bytes: Vec<u8>,
) -> bool {
    if library_craft_ids.contains(asset_id) {
        let unchanged = session
            .get_asset(&AssetId(asset_id.to_string()))
            .is_some_and(|(cur_mime, cur_bytes)| cur_mime == mime && cur_bytes == bytes.as_slice());
        if !unchanged {
            let changes_book = session.craft_upload_changes_project(asset_id, &bytes);
            return session.add_custom_asset(asset_id, mime, bytes).is_ok() && changes_book;
        }
    } else if session.ensure_custom_asset(asset_id, mime, bytes) {
        library_craft_ids.insert(asset_id.to_string());
    }
    false
}

fn is_dotfile(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

fn scan_local_craft_assets(root: &Path) -> BTreeMap<String, (String, Vec<u8>)> {
    let mut out = BTreeMap::new();
    for category in CRAFT_CATEGORIES {
        let dir = root.join(category);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if is_dotfile(&path) || !is_regular_non_symlink_file(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.is_empty() || out.contains_key(stem) {
                continue;
            }
            if let Ok(bytes) = fs::read(&path) {
                let mime = guess_mime(&path);
                if let Ok((canonical_mime, _)) = validate_and_decode_image_asset(mime, &bytes) {
                    out.insert(stem.to_string(), (canonical_mime.to_string(), bytes));
                }
            }
        }
    }
    out
}

fn read_user_font_files(root: &Path) -> Result<Vec<(String, Vec<u8>)>, HostOpError> {
    let user_fonts_dir = root.join("fonts");
    let entries = match fs::read_dir(&user_fonts_dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(HostOpError::io(format!("read user fonts dir: {e}"))),
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| HostOpError::io(format!("read user fonts entry: {e}")))?;
        paths.push(entry.path());
    }
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        if is_dotfile(&path) || !is_regular_non_symlink_file(&path) || !is_font_file(&path) {
            continue;
        }
        let bytes = fs::read(&path).map_err(|e| HostOpError::io(format!("read user font: {e}")))?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("user-font.ttf")
            .to_string();
        out.push((file_name, bytes));
    }
    Ok(out)
}

fn load_user_fonts_from(
    root: &Path,
    session: &mut QuireSession,
    quarantined_digests: &HashSet<String>,
) -> Result<usize, HostOpError> {
    let mut loaded = 0usize;
    for (file_name, bytes) in read_user_font_files(root)? {
        if quarantined_digests.contains(&font_bytes_digest(&bytes)) {
            continue;
        }
        loaded += session.add_user_font_bytes(file_name, bytes);
    }
    Ok(loaded)
}

fn find_font_file_for_removal(
    fonts_dir: &Path,
    name_or_id: &str,
) -> Result<Option<PathBuf>, HostOpError> {
    let exact = fonts_dir.join(name_or_id);
    if !is_dotfile(&exact) && is_regular_non_symlink_file(&exact) {
        return Ok(Some(exact));
    }
    if let Some(found) = find_colliding_font_file(fonts_dir, name_or_id)? {
        return Ok(Some(found));
    }
    let nfc_name: String = name_or_id.nfc().collect();
    let unicode_sanitized = sanitize_font_filename(&nfc_name);
    if unicode_sanitized != name_or_id
        && let Some(found) = find_colliding_font_file(fonts_dir, &unicode_sanitized)?
    {
        return Ok(Some(found));
    }
    let ascii_sanitized = sanitize_filename(&nfc_name);
    if ascii_sanitized != name_or_id && ascii_sanitized != unicode_sanitized {
        return find_colliding_font_file(fonts_dir, &ascii_sanitized);
    }
    Ok(None)
}

fn read_local_craft_asset_from(
    root: &Path,
    category: Option<&str>,
    asset_id: &str,
) -> Option<(String, Vec<u8>)> {
    if validate_asset_id(asset_id).is_err() {
        return None;
    }
    let categories: &[&str] = match category {
        Some("initials") => &["initials"],
        Some("ornaments") => &["ornaments"],
        Some("pages") => &["pages"],
        None => &CRAFT_CATEGORIES,
        _ => return None,
    };
    for &cat in categories {
        let dir = root.join(cat);
        if let Some(path) = find_asset_file_by_id(&dir, asset_id)
            && let Ok(bytes) = fs::read(&path)
        {
            return Some((guess_mime(&path).to_string(), bytes));
        }
    }
    None
}

fn remove_local_asset_in(
    root: &Path,
    category: &str,
    name_or_id: &str,
) -> Result<Option<String>, HostOpError> {
    let dir = root.join(category);
    let exact = dir.join(name_or_id);
    if !is_dotfile(&exact) && is_regular_non_symlink_file(&exact) {
        let removed_key = if category == "fonts" {
            name_or_id.to_string()
        } else {
            exact
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(name_or_id)
                .to_string()
        };
        fs::remove_file(&exact).map_err(|e| HostOpError::io(format!("remove asset: {e}")))?;
        return Ok(Some(removed_key));
    }
    if category == "fonts" {
        let found = match find_colliding_font_file(&dir, name_or_id)? {
            Some(path) => Some(path),
            None => {
                let nfc_name: String = name_or_id.nfc().collect();
                let unicode_sanitized = sanitize_font_filename(&nfc_name);
                let unicode_match = if unicode_sanitized != name_or_id {
                    find_colliding_font_file(&dir, &unicode_sanitized)?
                } else {
                    None
                };
                match unicode_match {
                    Some(path) => Some(path),
                    None => {
                        let ascii_sanitized = sanitize_filename(&nfc_name);
                        if ascii_sanitized != name_or_id && ascii_sanitized != unicode_sanitized {
                            find_colliding_font_file(&dir, &ascii_sanitized)?
                        } else {
                            None
                        }
                    }
                }
            }
        };
        if let Some(found) = found {
            let stored_name = found
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(name_or_id)
                .to_string();
            fs::remove_file(&found).map_err(|e| HostOpError::io(format!("remove asset: {e}")))?;
            return Ok(Some(stored_name));
        }
        return Ok(None);
    }
    if let Some(found) = find_asset_file_by_id(&dir, name_or_id) {
        let stem = found
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name_or_id)
            .to_string();
        fs::remove_file(&found).map_err(|e| HostOpError::io(format!("remove asset: {e}")))?;
        return Ok(Some(stem));
    }
    Ok(None)
}

/// Removes `old_path` after an overwrite only when `dir` holds both `old_path`'s entry and a
/// distinct entry for `new_name`. Comparing `new_name` via `normalized_asset_key` also handles HFS+
/// (which stores NFD names), while never deleting the freshly written file when an insensitive
/// filesystem replaced the entry in place.
fn remove_superseded_file(dir: &Path, old_path: &Path, new_name: &str) {
    let Some(old_name) = old_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if old_name == new_name {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let new_key = normalized_asset_key(new_name);
    let mut saw_old = false;
    let mut saw_other_new = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(s) = name.to_str() {
            if s == old_name {
                saw_old = true;
            } else if s == new_name || normalized_asset_key(s) == new_key {
                saw_other_new = true;
            }
        }
    }
    if saw_old && saw_other_new {
        let _ = fs::remove_file(old_path);
    }
}

/// The on-disk name of a stored file that an upload named `fallback` collides with.
fn stored_file_name(path: &Path, fallback: &str) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(fallback)
        .to_string()
}

fn find_colliding_font_file(dir: &Path, safe_name: &str) -> Result<Option<PathBuf>, HostOpError> {
    let target_key = normalized_asset_key(safe_name);
    let mut normalized_match: Option<PathBuf> = None;
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if is_dotfile(&path) {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name == safe_name {
                    let meta = fs::symlink_metadata(&path)
                        .map_err(|e| HostOpError::io(format!("stat font destination: {e}")))?;
                    if !meta.file_type().is_file() {
                        return Err(HostOpError::invalid_input(
                            "refusing to overwrite non-regular file in fonts library",
                        ));
                    }
                    return Ok(Some(path));
                }
                if normalized_match.is_none() && normalized_asset_key(name) == target_key {
                    let meta = fs::symlink_metadata(&path)
                        .map_err(|e| HostOpError::io(format!("stat font destination: {e}")))?;
                    if !meta.file_type().is_file() {
                        return Err(HostOpError::invalid_input(
                            "refusing to overwrite non-regular file in fonts library",
                        ));
                    }
                    normalized_match = Some(path);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(HostOpError::io(format!("read fonts directory: {e}"))),
    }
    if normalized_match.is_some() {
        return Ok(normalized_match);
    }
    // Fallback OS stat catches full Unicode case-folding / symlink collisions on NTFS and APFS.
    let exact = dir.join(safe_name);
    match fs::symlink_metadata(&exact) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                return Err(HostOpError::invalid_input(
                    "refusing to overwrite non-regular file in fonts library",
                ));
            }
            Ok(Some(exact))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(HostOpError::io(format!("stat font destination: {e}"))),
    }
}

fn read_local_craft_asset_exact(root: &Path, asset_id: &str) -> Option<(String, Vec<u8>)> {
    if validate_asset_id(asset_id).is_err() {
        return None;
    }
    for cat in CRAFT_CATEGORIES {
        let dir = root.join(cat);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if is_dotfile(&path) || !is_regular_non_symlink_file(&path) {
                continue;
            }
            if path.file_stem().and_then(|s| s.to_str()) == Some(asset_id) {
                let bytes = fs::read(&path).ok()?;
                let mime = guess_mime(&path);
                if let Ok((canonical_mime, _)) = validate_and_decode_image_asset(mime, &bytes) {
                    return Some((canonical_mime.to_string(), bytes));
                }
            }
        }
    }
    None
}

fn find_asset_file_by_id(dir: &Path, asset_id: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut normalized_match = None;
    let target_key = normalized_asset_key(asset_id);
    for path in paths {
        if is_dotfile(&path) || !is_regular_non_symlink_file(&path) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem == asset_id {
            return Some(path);
        }
        if normalized_match.is_none() && normalized_asset_key(stem) == target_key {
            normalized_match = Some(path);
        }
    }
    if normalized_match.is_some() {
        return normalized_match;
    }
    // Fallback OS stat catches full Unicode case-folding collisions on NTFS and APFS
    // (for example `straße` vs `STRASSE` or compatibility ligatures) before writing.
    for ext in ["png", "jpg", "jpeg", "svg", "gif", "webp"] {
        let probe = dir.join(format!("{asset_id}.{ext}"));
        if !is_dotfile(&probe) && is_regular_non_symlink_file(&probe) {
            return Some(probe);
        }
    }
    None
}

#[derive(Default)]
struct ListedFonts {
    names: Vec<String>,
    families: BTreeMap<String, Vec<String>>,
    digests: BTreeMap<String, String>,
}

fn list_fonts_with_families(
    dir: &Path,
    cache_lock: &Mutex<HashMap<String, CachedFontMeta>>,
    quarantined_digests: &HashSet<String>,
) -> ListedFonts {
    let Ok(entries) = fs::read_dir(dir) else {
        cache_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        return ListedFonts::default();
    };
    let mut fonts: Vec<(String, PathBuf, u64, Option<SystemTime>)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if is_dotfile(&p) || !is_font_file(&p) {
                return None;
            }
            let meta = fs::symlink_metadata(&p).ok()?;
            if !meta.file_type().is_file() {
                return None;
            }
            let name = e.file_name().to_str()?.to_string();
            Some((name, p, meta.len(), meta.modified().ok()))
        })
        .collect();
    fonts.sort_by(|a, b| a.0.cmp(&b.0));

    let mut cache = cache_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut listed = ListedFonts {
        names: Vec::with_capacity(fonts.len()),
        ..Default::default()
    };
    let mut live_names = HashSet::with_capacity(fonts.len());
    for (name, path, len, modified) in fonts {
        live_names.insert(name.clone());
        let cached = cache
            .get(&name)
            .filter(|entry| {
                entry.len == len
                    && entry.modified == modified
                    && entry.quarantined == quarantined_digests.contains(&entry.digest)
            })
            .cloned();
        let (parsed, digest) = if let Some(hit) = cached {
            (hit.families, Some(hit.digest))
        } else {
            match fs::read(&path) {
                Ok(bytes) => {
                    let digest = font_bytes_digest(&bytes);
                    let quarantined = quarantined_digests.contains(&digest);
                    // Never parse untrusted bytes of a quarantined font when listing library assets.
                    let families = if quarantined {
                        Vec::new()
                    } else {
                        font_family_names(&bytes)
                    };
                    cache.insert(
                        name.clone(),
                        CachedFontMeta {
                            len,
                            modified,
                            families: families.clone(),
                            digest: digest.clone(),
                            quarantined,
                        },
                    );
                    (families, Some(digest))
                }
                Err(_) => (Vec::new(), None),
            }
        };
        listed.families.insert(name.clone(), parsed);
        if let Some(d) = digest {
            listed.digests.insert(name.clone(), d);
        }
        listed.names.push(name);
    }
    cache.retain(|k, _| live_names.contains(k));
    listed
}

fn list_dir_stems(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (!is_dotfile(&p) && is_regular_non_symlink_file(&p))
                .then(|| p.file_stem().and_then(|s| s.to_str()).map(String::from))
                .flatten()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
        .unwrap_or(false)
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod font_cache_tests {
    use std::io::{Cursor, Write as _};

    use super::system_fonts::BUNDLED_LIBERATION_SERIF;
    use super::*;

    fn build_font_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, bytes) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn zip_font_overwrite_partial_write_error_invalidates_font_meta_cache() {
        let regular = BUNDLED_LIBERATION_SERIF[0];
        let bold = BUNDLED_LIBERATION_SERIF[2];
        let tmp =
            std::env::temp_dir().join(format!("quire-zip-cache-invalidate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));
        let mut session = QuireSession::new();

        lib.install_font_bytes(&mut session, "FontA.ttf", regular.to_vec(), false)
            .unwrap();
        lib.install_font_bytes(&mut session, "FontB.ttf", regular.to_vec(), false)
            .unwrap();

        let before = lib.list();
        let old_digest_a = before.font_digests["FontA.ttf"].clone();
        assert_eq!(old_digest_a, font_bytes_digest(regular));
        assert!(
            !lib.font_meta_cache
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty(),
            "list() must populate font_meta_cache"
        );

        let zip_bytes = build_font_zip(&[("FontA.ttf", bold), ("FontB.ttf", bold)]);
        let err = lib
            .install_font_zip_with_writer(&mut session, zip_bytes, true, |dst, data| {
                if dst.file_name().and_then(|n| n.to_str()) == Some("FontB.ttf") {
                    Err(HostOpError::io("simulated write failure on second font"))
                } else {
                    atomic_write(dst, data)
                }
            })
            .expect_err("second font write failure must return error");
        assert!(err.contains("simulated write failure"));

        assert!(
            lib.font_meta_cache
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty(),
            "partial ZIP overwrite failure must invalidate font_meta_cache"
        );
        let after = lib.list();
        assert_eq!(
            after.font_digests["FontA.ttf"],
            font_bytes_digest(bold),
            "listing after partial ZIP overwrite error must read updated FontA.ttf digest"
        );
        assert_eq!(
            after.font_digests["FontB.ttf"],
            font_bytes_digest(regular),
            "unwritten FontB.ttf must keep its original digest"
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
