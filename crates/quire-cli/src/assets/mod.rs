mod font_install;
mod history;
mod quarantine;
// The embedded Studio UI serves the engine's Liberation Serif bytes by path (`build.rs`), so a
// build without `web/dist` leaves nothing here unused.
pub(crate) mod system_fonts;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::SystemTime;

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use quire_core::images::{image_mime_to_ext, validate_and_decode_image_asset};
use quire_core::library_rules::{
    CRAFT_CATEGORIES, normalized_asset_key, sanitize_font_filename, validate_asset_id,
    validate_craft_upload,
};
use quire_core::model::AssetId;
use quire_core::session::{FontRemoval, QuireSession};
use quire_core::typeset::{
    FontAdmissionRecord, FontRegistry, QuarantinedFontEntry, font_bytes_digest, font_family_names,
};

use self::history::{AssetLibraryState, FontDecision};
use self::quarantine::FontQuarantineStore;

use crate::files::sanitize_filename;
use crate::host::{
    BackupFile, HostOpError, PendingFile, atomic_write, is_regular_non_symlink_file, lock_store,
};

use self::system_fonts::{shared_base_system_fonts, shared_cjk_system_fonts};

#[derive(Debug, Clone)]
pub struct InstalledFontsReport {
    pub replaced_count: usize,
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
    pub library_revision: String,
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
/// Bounded name histories cover a large batch without enumerating a whole library.
const MAX_ASSET_HISTORY_ENTRIES: usize = 4096;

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

/// Local fonts and artwork shared by sessions and independent native hosts.
/// The on-disk history guards writes and lets each session replay just changed names.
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

/// Only an intact rollback can safely restore an older comparison point.
enum PublishFailure {
    Unchanged(HostOpError),
    Rollback(HostOpError),
}

impl From<HostOpError> for PublishFailure {
    fn from(error: HostOpError) -> Self {
        Self::Unchanged(error)
    }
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
            MAX_ASSET_HISTORY_ENTRIES,
        )
    }

    #[cfg(test)]
    pub fn with_system_fonts(root: PathBuf, system_fonts: Arc<FontRegistry>) -> Self {
        let qpath = default_quarantine_path(&root);
        Self::with_config(root, system_fonts, qpath, MAX_ASSET_HISTORY_ENTRIES)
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
            MAX_ASSET_HISTORY_ENTRIES,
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
        // Startup can promote a dead owner's fonts. Serialize that change with
        // explicit edits, leaving old and read-only libraries available to read.
        let _lock = (root.exists() || quarantine_path.exists())
            .then(|| lock_store(&root, "assets", File::lock).ok())
            .flatten();
        let library = Self {
            root,
            system_fonts,
            #[cfg(test)]
            test_cjk_fonts: Mutex::new(None),
            quarantine: FontQuarantineStore::open(quarantine_path),
            font_rev_fast: AtomicU64::new(1),
            craft_rev_fast: AtomicU64::new(0),
            state: RwLock::new(AssetLibraryState::new(max_history_entries)),
            font_meta_cache: Mutex::new(HashMap::new()),
        };
        if _lock.is_some() {
            let _ = library.refresh_state(&mut library.write_state());
        }
        library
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
        let locked = panicking.then(|| self.locked_state().ok()).flatten();
        let promoted = self.quarantine.end_compile(token, panicking);
        if let Some((mut state, _lock)) = locked
            && !promoted.is_empty()
        {
            let _ = self.refresh_state(&mut state);
        }
    }

    /// Lock-free current font library revision for fast cross-session staleness checks.
    pub fn font_revision(&self) -> u64 {
        self.font_rev_fast.load(Ordering::Acquire)
    }

    /// Cheap probes keep ordinary commands independent of the library size.
    pub fn sync_from_disk(&self) -> u64 {
        if self.read_state().changed(&self.root) || self.quarantine.disk_changed() {
            let _ = self.locked_state();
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

    fn snapshot(&self) -> (RwLockReadGuard<'_, AssetLibraryState>, Option<File>) {
        let state = self.read_state();
        let lock = lock_store(&self.root, "assets", File::lock_shared).ok();
        (state, lock)
    }

    /// Always take the process lock, then the stable asset lock, then quarantine.
    /// Hold both outer locks through validation, publication and any rollback.
    fn locked_state(&self) -> Result<(RwLockWriteGuard<'_, AssetLibraryState>, File), HostOpError> {
        let mut state = self.write_state();
        let lock = lock_store(&self.root, "assets", File::lock)?;
        self.refresh_state(&mut state)?;
        Ok((state, lock))
    }

    fn refresh_state(&self, state: &mut AssetLibraryState) -> Result<(), HostOpError> {
        let latest = state.refresh(&self.root, self.quarantine.list_quarantined())?;
        self.apply_state(state, latest);
        Ok(())
    }

    fn apply_state(&self, state: &mut AssetLibraryState, next: AssetLibraryState) {
        if state.fonts.rev != next.fonts.rev {
            self.invalidate_font_meta_cache();
        }
        self.font_rev_fast.store(next.fonts.rev, Ordering::Release);
        self.craft_rev_fast.store(next.craft.rev, Ordering::Release);
        *state = next;
    }

    /// Reserve the affected names first. A killed publisher can cause a
    /// conservative conflict, never an unrecorded successful replacement.
    fn publish(
        &self,
        state: &mut AssetLibraryState,
        mut next: AssetLibraryState,
        apply: impl FnOnce(&AssetLibraryState) -> Result<(), PublishFailure>,
    ) -> Result<(), HostOpError> {
        next.save(&self.root)?;
        let outcome = apply(&next);
        let result = match outcome {
            Ok(()) => Ok(()),
            Err(PublishFailure::Unchanged(error)) if state.save(&self.root).is_ok() => {
                return Err(error);
            }
            Err(PublishFailure::Unchanged(error) | PublishFailure::Rollback(error)) => Err(error),
        };
        self.apply_state(state, next);
        result
    }

    pub fn list(&self) -> LocalAssetListing {
        let snapshot = self.locked_state().ok();
        // A read-only location may not support locking. Its listing stays
        // readable, but can never authorize a later destructive operation.
        let (library_revision, quarantined_fonts) = match &snapshot {
            Some((state, _)) => (state.revision(), state.quarantined.clone()),
            None => ("unavailable".into(), self.quarantine.list_quarantined()),
        };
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
            library_revision,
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

    pub fn list_for_session(&self, session: &QuireSession) -> LocalAssetListing {
        let mut listing = self.list();
        for entry in session.quarantined_book_fonts() {
            if !listing
                .quarantined_fonts
                .iter()
                .any(|e| e.digest == entry.digest)
            {
                listing.quarantined_fonts.push(entry);
            }
        }
        listing
    }

    /// A missed purge is indistinguishable from an ordinary deletion after
    /// evidence expires. Refuse to auto-retain those bytes. This operation's
    /// reviewed files are known ordinary removals even before publication.
    fn check_font_pins(
        st: &AssetLibraryState,
        session: &mut QuireSession,
        removal: &FontRemoval,
        reviewed: &[String],
    ) -> Result<(), HostOpError> {
        let unknown = session.pending_font_pins(removal).any(|(name, digest)| {
            !st.fonts.may_retain(digest) && !reviewed.iter().any(|key| key == name)
        });
        if unknown {
            session.record_trace_error("sync_library", &quire_core::error::SessionError::InvalidInput(
                "Cannot verify a removed font after a library history change. Restore the file or reopen the book to refresh the library.".into(),
            ));
            return Err(HostOpError::AssetLibraryChanged);
        }
        Ok(())
    }

    /// All fallible reads and capacity checks finish before installing the candidate.
    fn replace_session_fonts(
        &self,
        session: &mut QuireSession,
        files: Vec<(String, Vec<u8>)>,
        quarantined: HashSet<String>,
        removal: FontRemoval,
    ) {
        session.apply_font_removal(removal);
        session.set_quarantined_font_digests(quarantined.clone());
        session.clear_fonts();
        for (name, bytes) in files {
            if !quarantined.contains(&font_bytes_digest(&bytes)) {
                let _ = session.add_user_font_bytes(name, bytes);
            }
        }
        let _ = session.add_shared_fonts(&self.system_fonts.base_fonts());
    }

    /// Loads user fonts from disk plus base shared system fonts into a fresh session, returning the
    /// font revision snapshot that was loaded. Concurrent session creation acquires a shared read
    /// lock so `initialize` calls do not serialize behind one another.
    pub fn load_fonts_into(&self, session: &mut QuireSession) -> Result<u64, HostOpError> {
        let (st, _lock) = self.snapshot();
        let mut quarantined = st.blocked_digests(session.quarantined_book_fonts());
        quarantined.extend(self.quarantine.quarantined_digests());
        session.set_quarantined_font_digests(quarantined.clone());
        let _ = load_user_fonts_from(&self.root, session, &quarantined)?;
        let base_fonts = self.system_fonts.base_fonts();
        let _ = session.add_shared_fonts(&base_fonts);
        Ok(st.fonts.rev)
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
        let (st, _lock) = self.snapshot();
        let mut quarantined = st.blocked_digests(session.quarantined_book_fonts());
        quarantined.extend(self.quarantine.quarantined_digests());
        let lifted = session.stage_font_quarantine(&quarantined);
        let files = read_user_font_files(&self.root)?;
        let removal = session
            .prepare_font_reload(&files, &[], &lifted)
            .inspect_err(|err| session.record_trace_error("sync_library", err))
            .map_err(HostOpError::from_session)?;
        Self::check_font_pins(&st, session, &removal, &[])?;
        self.replace_session_fonts(session, files, quarantined, removal);
        if include_cjk {
            self.load_cjk_fonts_into(session);
        }
        Ok(st.fonts.rev)
    }

    /// Re-enables a quarantined font (matched by SHA-256 digest or filename), persists the
    /// updated quarantine list, bumps the font revision, and reloads fonts into `session`.
    pub fn reenable_quarantined_font(
        &self,
        session: &mut QuireSession,
        id_or_digest: &str,
        expected_revision: Option<&str>,
    ) -> Result<(bool, u64), HostOpError> {
        let trimmed = id_or_digest.trim();
        if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
            return Err(HostOpError::invalid_input(
                "asset_id must be a non-empty font filename or SHA-256 digest",
            ));
        }
        let (mut st, _lock) = self.locked_state()?;
        let mut candidate = st.quarantine();
        let entry = candidate.reenable(trimmed).or_else(|| {
            session
                .quarantined_book_fonts()
                .into_iter()
                .find(|entry| entry.digest.eq_ignore_ascii_case(trimmed))
        });
        st.check_fonts(
            expected_revision,
            std::iter::once(trimmed).chain(
                entry
                    .iter()
                    .flat_map(|e| [e.name.as_str(), e.digest.as_str()]),
            ),
        )?;
        let Some(entry) = entry else {
            return Ok((false, st.fonts.rev));
        };
        let mut lifted =
            session.stage_font_quarantine(&st.blocked_digests(session.quarantined_book_fonts()));
        lifted.push(entry.digest.clone());
        let files = read_user_font_files(&self.root)?;
        let removal = session
            .prepare_font_reload(&files, &[], &lifted)
            .map_err(HostOpError::from_session)?;
        Self::check_font_pins(&st, session, &removal, &[])?;
        let mut next = st.clone();
        next.quarantined = candidate.quarantined;
        next.fonts.record_fonts(
            [entry.name.as_str(), entry.digest.as_str()],
            [(entry.digest.clone(), FontDecision::Reenabled)],
        );
        let changed = st.quarantined != next.quarantined;
        self.publish(&mut st, next, |after| {
            if changed {
                self.quarantine.replace_quarantined(&after.quarantined)?;
            }
            Ok(())
        })?;
        self.replace_session_fonts(
            session,
            files,
            st.blocked_digests(session.quarantined_book_fonts()),
            removal,
        );
        Ok((true, st.fonts.rev))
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
        let (st, _lock) = self.snapshot();
        if !session.has_project() || session.project().is_ok_and(|p| p.is_pdf()) {
            return (0, st.craft.rev);
        }
        let disk_assets = scan_local_craft_assets(&self.root);
        let mut loaded = 0usize;
        for (id, (mime, bytes)) in disk_assets {
            if session.ensure_custom_asset(&id, mime, bytes) {
                library_craft_ids.insert(id);
                loaded += 1;
            }
        }
        (loaded, st.craft.rev)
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
        let (st, _lock) = self.snapshot();
        if st.craft.rev == since_rev {
            return (since_rev, false);
        }
        if !session.has_project() || session.project().is_ok_and(|p| p.is_pdf()) {
            library_craft_ids.clear();
            return (st.craft.rev, false);
        }
        let mut project_changed = false;
        if since_rev < st.craft.floor {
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
            return (st.craft.rev, project_changed);
        }

        for (asset_id, &rev) in &st.craft.touched {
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
        (st.craft.rev, project_changed)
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
        expected_revision: Option<&str>,
    ) -> Result<(String, u64), HostOpError> {
        let hint_mime = guess_mime(Path::new(&sanitize_filename(raw_filename)));
        let upload = validate_craft_upload(category, asset_id, hint_mime, &bytes)?;
        let mime = upload.mime;
        let stored_name = format!("{asset_id}.{}", image_mime_to_ext(mime));

        let (mut st, _lock) = self.locked_state()?;
        st.check_craft(expected_revision, asset_id)?;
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
        let pending = PendingFile::write(&dst, &bytes)?;
        let mut next = st.clone();
        let new_rev = next
            .craft
            .record(replaced_stem.as_deref().into_iter().chain([asset_id]));
        self.publish(&mut st, next, |_| {
            pending.commit()?;
            if let Some(old_path) = existing {
                remove_superseded_file(&dst_dir, &old_path, &stored_name);
            }
            Ok(())
        })?;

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
        let _guard = self.snapshot();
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
        expected_revision: Option<&str>,
    ) -> Result<(bool, u64), HostOpError> {
        if category != "fonts" && !CRAFT_CATEGORIES.contains(&category) {
            return Err(HostOpError::invalid_input(
                "category must be 'fonts', 'initials', 'ornaments', or 'pages'",
            ));
        }
        validate_asset_id(name_or_id)?;

        let (mut st, _lock) = self.locked_state()?;
        if category == "fonts" {
            let mut quarantine = st.quarantine();
            let entry = quarantine
                .find_quarantined(name_or_id)
                .cloned()
                .or_else(|| {
                    session
                        .quarantined_book_fonts()
                        .into_iter()
                        .find(|entry| entry.digest.eq_ignore_ascii_case(name_or_id))
                });
            let digests = quire_core::library_rules::font_quarantine_removal(
                name_or_id,
                entry
                    .iter()
                    .filter(|e| !e.is_system_font)
                    .map(|e| e.digest.clone()),
            );
            let dir = self.root.join("fonts");
            let mut changed_names = vec![name_or_id.to_owned()];
            if let Some(entry) = entry {
                changed_names.extend([entry.name, entry.digest]);
            }
            let mut files = read_user_font_files(&self.root)?;
            let mut paths = Vec::new();
            let mut decisions = Vec::new();
            let mut reviewed = Vec::new();
            if digests.is_empty() {
                if let Some(path) = find_font_file_for_removal(&dir, name_or_id)? {
                    let name = stored_file_name(&path, name_or_id);
                    files.retain(|(key, bytes)| {
                        if *key == name {
                            decisions.push((font_bytes_digest(bytes), FontDecision::Removed));
                            return false;
                        }
                        true
                    });
                    reviewed.push(name.clone());
                    changed_names.push(name);
                    paths.push(path);
                }
            } else {
                // A digest owns every identical library copy, never a newer
                // upload that happens to reuse the old name.
                files.retain(|(name, bytes)| {
                    if !digests.contains(&font_bytes_digest(bytes)) {
                        return true;
                    }
                    changed_names.push(name.clone());
                    paths.push(dir.join(name));
                    false
                });
            }
            for digest in &digests {
                decisions.push((digest.clone(), FontDecision::Purged));
                for removed in quarantine.remove_matching(digest) {
                    changed_names.extend([removed.name, removed.digest]);
                }
            }
            st.check_fonts(expected_revision, changed_names.iter().map(String::as_str))?;
            let update_quarantine = st.quarantined != quarantine.quarantined;
            let mut changed = !paths.is_empty() || update_quarantine;
            if !changed && digests.is_empty() {
                return Ok((false, st.fonts.rev));
            }
            let lifted = session
                .stage_font_quarantine(&st.blocked_digests(session.quarantined_book_fonts()));
            let removal = session
                .prepare_font_reload(&files, &digests, &lifted)
                .map_err(HostOpError::from_session)?;
            Self::check_font_pins(&st, session, &removal, &reviewed)?;
            if changed {
                let mut next = st.clone();
                next.quarantined = quarantine.quarantined;
                next.fonts
                    .record_fonts(changed_names.iter().map(String::as_str), decisions);
                self.publish(&mut st, next, |after| {
                    font_install::delete_font_files(paths, || {
                        if update_quarantine {
                            self.quarantine.replace_quarantined(&after.quarantined)?;
                        }
                        Ok(())
                    })
                })?;
            }
            for digest in &digests {
                changed |= session.remove_archive_font_by_digest(digest);
            }
            if changed {
                self.replace_session_fonts(
                    session,
                    files,
                    st.blocked_digests(session.quarantined_book_fonts()),
                    removal,
                );
            }
            Ok((changed, st.fonts.rev))
        } else {
            let stem = Path::new(name_or_id)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(name_or_id);
            st.check_craft(expected_revision, stem)?;
            if let Some(path) = craft_removal_target(&self.root, category, name_or_id) {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(stem)
                    .to_owned();
                st.check_craft(expected_revision, &stem)?;
                let mut next = st.clone();
                let new_rev = next.craft.record([stem.as_str()]);
                self.publish(&mut st, next, |_| {
                    Ok(fs::remove_file(path)
                        .map_err(|e| HostOpError::io(format!("remove asset: {e}")))?)
                })?;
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
                Ok((false, st.craft.rev))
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
            .ok_or_else(|| HostOpError::io("invalid user font filename"))?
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

fn craft_removal_target(root: &Path, category: &str, name_or_id: &str) -> Option<PathBuf> {
    let dir = root.join(category);
    let exact = dir.join(name_or_id);
    if !is_dotfile(&exact) && is_regular_non_symlink_file(&exact) {
        return Some(exact);
    }
    find_asset_file_by_id(&dir, name_or_id)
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
