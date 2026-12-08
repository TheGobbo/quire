mod quarantine;
mod system_fonts;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use quire_core::images::{image_mime_to_ext, validate_and_decode_image_asset};
use quire_core::model::AssetId;
use quire_core::session::QuireSession;
use quire_core::typeset::{
    FontRegistry, QuarantinedFontEntry, extract_fonts_from_zip, font_bytes_digest,
    font_family_names, is_zip_bytes, validate_font_for_typst,
};

use self::quarantine::FontQuarantineStore;

use crate::files::sanitize_filename;
use crate::host::{
    HostOpError, atomic_write, is_regular_non_symlink_file, validate_safe_path_segment,
};

pub use self::system_fonts::shared_system_fonts;

#[derive(Debug, Clone)]
pub struct InstalledFontsReport {
    pub filenames: Vec<String>,
    pub saved_paths: Vec<String>,
    pub faces_added: usize,
    pub skipped_variable_count: usize,
    pub font_rev: u64,
}

#[derive(Debug, Serialize)]
pub struct LocalAssetListing {
    pub root_dir: String,
    pub fonts: Vec<String>,
    pub font_families: BTreeMap<String, Vec<String>>,
    pub font_digests: BTreeMap<String, String>,
    pub quarantined_fonts: Vec<QuarantinedFontEntry>,
    pub initials: Vec<String>,
    pub ornaments: Vec<String>,
    pub pages: Vec<String>,
}

/// Maximum size for an optional Local Native user-supplied `theme.css` override (256 KiB).
pub const MAX_CUSTOM_THEME_CSS_BYTES: usize = 256 * 1024;
/// Bound on the per-process craft-asset change journal so long-running servers stay O(1) RAM.
const MAX_CRAFT_HISTORY_ENTRIES: usize = 4096;
const CRAFT_CATEGORIES: [&str; 3] = ["initials", "ornaments", "pages"];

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

/// Shared local font & craft asset library (`<data_root>/assets`) with per-process monotonic
/// revision tracking so fonts and craft images installed, overwritten, or removed in one
/// HTTP/MCP session propagate immediately to sibling sessions within the same server process
/// without clobbering archive-embedded assets or fonts.
///
/// Separate CLI processes sharing the same data directory do not share in-memory revisions and
/// read disk state directly on list/open/reload.
pub struct AssetLibrary {
    root: PathBuf,
    system_fonts: Arc<FontRegistry>,
    quarantine: FontQuarantineStore,
    font_rev_fast: AtomicU64,
    craft_rev_fast: AtomicU64,
    state: RwLock<AssetLibraryState>,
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
    #[cfg(test)]
    pub fn with_system_fonts(root: PathBuf, system_fonts: Arc<FontRegistry>) -> Self {
        let qpath = default_quarantine_path(&root);
        Self::with_config(root, system_fonts, qpath, MAX_CRAFT_HISTORY_ENTRIES)
    }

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

    fn with_config(
        root: PathBuf,
        system_fonts: Arc<FontRegistry>,
        quarantine_path: PathBuf,
        max_history_entries: usize,
    ) -> Self {
        Self {
            root,
            system_fonts,
            quarantine: FontQuarantineStore::open(quarantine_path),
            font_rev_fast: AtomicU64::new(1),
            craft_rev_fast: AtomicU64::new(0),
            state: RwLock::new(AssetLibraryState::new(max_history_entries)),
        }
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

    pub fn list(&self) -> LocalAssetListing {
        let _guard = self.read_state();
        let listed = list_fonts_with_families(&self.root.join("fonts"));
        LocalAssetListing {
            root_dir: self.root.display().to_string(),
            fonts: listed.names,
            font_families: listed.families,
            font_digests: listed.digests,
            quarantined_fonts: self.quarantine.list_quarantined(),
            initials: list_dir_stems(&self.root.join("initials")),
            ornaments: list_dir_stems(&self.root.join("ornaments")),
            pages: list_dir_stems(&self.root.join("pages")),
        }
    }

    fn reload_session_fonts_locked(&self, session: &mut QuireSession) -> Result<(), HostOpError> {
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
        let _ = session.add_shared_fonts(&self.system_fonts);
        Ok(())
    }

    /// Loads user fonts from disk plus shared system fonts into a fresh session, returning the
    /// font revision snapshot that was loaded. Concurrent session creation acquires a shared read
    /// lock so `initialize` calls do not serialize behind one another.
    pub fn load_fonts_into(&self, session: &mut QuireSession) -> Result<u64, HostOpError> {
        let st = self.read_state();
        let quarantined = self.quarantine.quarantined_digests();
        session.set_quarantined_font_digests(quarantined.clone());
        let _ = load_user_fonts_from(&self.root, session, &quarantined)?;
        let _ = session.add_shared_fonts(&self.system_fonts);
        Ok(st.font_rev)
    }

    /// Rebuilds a session's font registry from disk + shared system fonts so installations,
    /// overwrites, and removals from any session take effect immediately while keeping any
    /// archive-embedded fonts intact.
    pub fn reload_fonts_into(&self, session: &mut QuireSession) -> Result<u64, HostOpError> {
        let st = self.read_state();
        self.reload_session_fonts_locked(session)?;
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
        self.reload_session_fonts_locked(session)?;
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
    pub fn sync_craft_assets_into(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
        since_rev: u64,
    ) -> u64 {
        if self.craft_revision() == since_rev {
            return since_rev;
        }
        let st = self.read_state();
        if st.craft_rev == since_rev {
            return since_rev;
        }
        if !session.has_project() || session.project().is_ok_and(|p| p.is_pdf()) {
            library_craft_ids.clear();
            return st.craft_rev;
        }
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
                apply_library_craft_upsert(session, library_craft_ids, &id, mime, bytes);
            }
            return st.craft_rev;
        }

        for (asset_id, &rev) in &st.touched_craft_ids {
            if rev <= since_rev {
                continue;
            }
            if let Some((mime, bytes)) = read_local_craft_asset_exact(&self.root, asset_id) {
                apply_library_craft_upsert(session, library_craft_ids, asset_id, mime, bytes);
            } else if library_craft_ids.remove(asset_id) {
                let _ = session.remove_custom_asset(&AssetId(asset_id.clone()));
            }
        }
        st.craft_rev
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
            let extracted = extract_fonts_from_zip(&bytes).map_err(HostOpError::invalid_input)?;
            let mut prepared: Vec<(String, Vec<u8>)> = Vec::with_capacity(extracted.fonts.len());
            let mut seen_lower: HashSet<String> = HashSet::with_capacity(extracted.fonts.len());
            let mut faces_added = 0usize;

            for font in extracted.fonts {
                let mut safe_name = normalize_font_filename(&font.filename, &font.bytes)?;
                if !seen_lower.insert(normalized_fs_key(&safe_name)) {
                    let (stem, ext) = safe_name.rsplit_once('.').unwrap_or((&safe_name, "ttf"));
                    let mut n = 2usize;
                    loop {
                        let suffix = format!("-{n}");
                        let max_stem = 80usize.saturating_sub(ext.len() + 1 + suffix.len()).max(1);
                        let prefix: String = stem.chars().take(max_stem).collect();
                        let trimmed = prefix.trim_end_matches(['.', '-']);
                        let stem_part = if trimmed.is_empty() { "font" } else { trimmed };
                        let candidate = format!("{stem_part}{suffix}.{ext}");
                        if seen_lower.insert(normalized_fs_key(&candidate)) {
                            safe_name = candidate;
                            break;
                        }
                        n += 1;
                    }
                }
                let faces = validate_font_for_typst(&font.bytes)
                    .map_err(|e| HostOpError::invalid_input(e.to_string()))?;
                faces_added = faces_added.saturating_add(faces);
                prepared.push((safe_name, font.bytes));
            }

            let mut st = self.write_state();
            let dst_dir = self.root.join("fonts");
            let mut existed_any = false;
            let mut conflicts = Vec::new();
            let mut existing_paths: Vec<Option<PathBuf>> = Vec::with_capacity(prepared.len());
            for (safe_name, _) in &prepared {
                let existing = find_colliding_font_file(&dst_dir, safe_name)?;
                if let Some(ref existing_path) = existing {
                    existed_any = true;
                    if !overwrite {
                        let existing_name = existing_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(safe_name.as_str());
                        conflicts.push(existing_name.to_string());
                    }
                }
                existing_paths.push(existing);
            }
            if !conflicts.is_empty() {
                if conflicts.len() == 1 {
                    return Err(HostOpError::conflict(format!(
                        "font '{}' already exists in local library; pass overwrite: true or remove it first",
                        conflicts[0]
                    )));
                }
                return Err(HostOpError::conflict(format!(
                    "fonts ({}) already exist in local library; pass overwrite: true or remove them first",
                    conflicts.join(", ")
                )));
            }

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
                if let Err(err) = atomic_write(&dst, font_bytes) {
                    if !existed_any {
                        for prev in &written_paths {
                            let _ = fs::remove_file(prev);
                        }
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

            if existed_any {
                self.reload_session_fonts_locked(session)?;
            } else {
                let quarantined = self.quarantine.quarantined_digests();
                for (safe_name, font_bytes) in prepared {
                    if quarantined.contains(&font_bytes_digest(&font_bytes)) {
                        continue;
                    }
                    let _ = session.add_user_font_bytes(safe_name, font_bytes);
                }
            }

            return Ok(InstalledFontsReport {
                filenames,
                saved_paths,
                faces_added,
                skipped_variable_count: extracted.skipped_variable_count,
                font_rev: new_rev,
            });
        }

        let (saved_path, faces_added, font_rev) =
            self.install_font_bytes(session, raw_filename, bytes, overwrite)?;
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
            font_rev,
        })
    }

    /// Registers uploaded font bytes into the persistent library and active session, returning
    /// `(saved_path, faces_added, new_font_rev)`.
    pub fn install_font_bytes(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, usize, u64), HostOpError> {
        let safe_name = normalize_font_filename(raw_filename, &bytes)?;

        // Validate font container, shaping, and PDF subsetting upfront before locking or touching
        // disk/session state (`R3-03`, `R3-12`).
        let faces = validate_font_for_typst(&bytes)
            .map_err(|e| HostOpError::invalid_input(e.to_string()))?;

        let mut st = self.write_state();
        let dst_dir = self.root.join("fonts");
        let dst = dst_dir.join(&safe_name);
        let existing = find_colliding_font_file(&dst_dir, &safe_name)?;
        let existed = existing.is_some();
        if !overwrite && let Some(ref existing_path) = existing {
            let existing_name = existing_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(safe_name.as_str());
            return Err(HostOpError::conflict(format!(
                "font '{existing_name}' already exists in local library; pass overwrite: true or remove it first"
            )));
        }

        let old_digest = existing
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .map(|b| font_bytes_digest(&b));
        let new_digest = font_bytes_digest(&bytes);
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

        if existed {
            // Overwriting an existing font file must drop its replaced faces cleanly.
            self.reload_session_fonts_locked(session)?;
        } else if !self
            .quarantine
            .quarantined_digests()
            .contains(&font_bytes_digest(&bytes))
        {
            let _ = session.add_user_font_bytes(&safe_name, bytes);
        }
        Ok((dst.display().to_string(), faces, new_rev))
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
        if !CRAFT_CATEGORIES.contains(&category) {
            return Err(HostOpError::invalid_input(
                "category must be 'initials', 'ornaments', or 'pages'",
            ));
        }
        validate_asset_id(asset_id)?;
        if asset_id.contains('.') {
            return Err(HostOpError::invalid_input(
                "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')",
            ));
        }
        let safe_upload = sanitize_filename(raw_filename);
        let hint_mime = guess_mime(Path::new(&safe_upload));
        let (canonical_mime, _dims) =
            validate_and_decode_image_asset(hint_mime, &bytes).map_err(|reason| {
                HostOpError::invalid_input(format!("invalid image asset '{asset_id}': {reason}"))
            })?;
        let ext = image_mime_to_ext(canonical_mime);
        let stored_name = format!("{asset_id}.{ext}");
        let mime = canonical_mime;

        let mut st = self.write_state();
        for other_cat in CRAFT_CATEGORIES {
            if other_cat != category
                && find_asset_file_by_id(&self.root.join(other_cat), asset_id).is_some()
            {
                return Err(HostOpError::invalid_input(format!(
                    "asset '{asset_id}' already exists in {other_cat}; craft asset IDs share one namespace across initials, ornaments, and pages. Remove it from {other_cat} first"
                )));
            }
        }
        let dst_dir = self.root.join(category);
        let existing = find_asset_file_by_id(&dst_dir, asset_id);
        if !overwrite && existing.is_some() {
            return Err(HostOpError::conflict(format!(
                "asset '{asset_id}' already exists in {category}; pass overwrite: true or remove it first"
            )));
        }
        if !overwrite
            && session.has_project()
            && !session.project().is_ok_and(|p| p.is_pdf())
            && session.has_custom_asset(asset_id)
        {
            return Err(HostOpError::conflict(format!(
                "asset '{asset_id}' already exists in the open book; pass overwrite: true or remove it first"
            )));
        }

        if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
            session
                .check_custom_asset_headroom(&AssetId(asset_id.to_string()), bytes.len())
                .map_err(HostOpError::from_session)?;
        }

        fs::create_dir_all(&dst_dir)
            .map_err(|e| HostOpError::io(format!("create {category} dir: {e}")))?;
        let dst = dst_dir.join(&stored_name);
        atomic_write(&dst, &bytes)?;
        let replaced_stem = existing
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .filter(|&stem| stem != asset_id)
            .map(String::from);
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
                self.reload_session_fonts_locked(session)?;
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
) {
    if library_craft_ids.contains(asset_id) {
        let unchanged = session
            .get_asset(&AssetId(asset_id.to_string()))
            .is_some_and(|(cur_mime, cur_bytes)| cur_mime == mime && cur_bytes == bytes.as_slice());
        if !unchanged {
            let _ = session.add_custom_asset(asset_id, mime, bytes);
        }
    } else if session.ensure_custom_asset(asset_id, mime, bytes) {
        library_craft_ids.insert(asset_id.to_string());
    }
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
    let sanitized = sanitize_filename(&nfc_name);
    if sanitized != name_or_id {
        return find_colliding_font_file(fonts_dir, &sanitized);
    }
    Ok(None)
}

fn normalize_font_filename(raw_filename: &str, bytes: &[u8]) -> Result<String, HostOpError> {
    let raw_base = raw_filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_filename)
        .trim();
    if raw_base.is_empty() || raw_base.starts_with('.') {
        return Err(HostOpError::invalid_input(
            "invalid font filename: must include a non-empty name before the file extension",
        ));
    }
    let detected_ext = detect_font_ext(bytes).ok_or_else(|| {
        HostOpError::invalid_input("no valid TTF/OTF/TTC font faces found in file")
    })?;

    let nfc_base: String = raw_base.nfc().collect();
    let sanitized = sanitize_filename(&nfc_base);
    let raw_stem = Path::new(&sanitized)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim_matches(|c: char| c == '.' || c == '-');
    if raw_stem.is_empty() {
        return Err(HostOpError::invalid_input(
            "invalid font filename: must include a non-empty name before the file extension",
        ));
    }
    let orig_ext = Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let final_ext = match orig_ext.as_deref() {
        Some("ttf" | "otf" | "ttc") => orig_ext.as_deref().unwrap_or(detected_ext),
        _ => detected_ext,
    };
    let max_stem = 80usize.saturating_sub(final_ext.len() + 1);
    let stem: String = raw_stem.chars().take(max_stem).collect();
    let safe_name = format!("{stem}.{final_ext}");
    validate_asset_id(&safe_name)?;
    Ok(safe_name)
}

fn detect_font_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 4 {
        return None;
    }
    match &bytes[..4] {
        b"OTTO" => Some("otf"),
        b"ttcf" => Some("ttc"),
        b"\x00\x01\x00\x00" | b"true" | b"typ1" => Some("ttf"),
        _ => None,
    }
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
                let sanitized = sanitize_filename(&nfc_name);
                if sanitized != name_or_id {
                    find_colliding_font_file(&dir, &sanitized)?
                } else {
                    None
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

/// Canonical case-folded NFC key for detecting filename collisions across POSIX, NTFS, and APFS.
fn normalized_fs_key(s: &str) -> String {
    let lowered: String = s.nfc().flat_map(char::to_lowercase).collect();
    lowered.nfc().collect()
}

/// Removes `old_path` after an overwrite only when `dir` holds both `old_path`'s entry and a
/// distinct entry for `new_name`. Comparing `new_name` via `normalized_fs_key` also handles HFS+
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
    let new_key = normalized_fs_key(new_name);
    let mut saw_old = false;
    let mut saw_other_new = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(s) = name.to_str() {
            if s == old_name {
                saw_old = true;
            } else if s == new_name || normalized_fs_key(s) == new_key {
                saw_other_new = true;
            }
        }
    }
    if saw_old && saw_other_new {
        let _ = fs::remove_file(old_path);
    }
}

fn find_colliding_font_file(dir: &Path, safe_name: &str) -> Result<Option<PathBuf>, HostOpError> {
    let target_key = normalized_fs_key(safe_name);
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
                if normalized_match.is_none() && normalized_fs_key(name) == target_key {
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
    let target_key = normalized_fs_key(asset_id);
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
        if normalized_match.is_none() && normalized_fs_key(stem) == target_key {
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

fn validate_asset_id(asset_id: &str) -> Result<(), HostOpError> {
    if !validate_safe_path_segment(asset_id, 80, false) {
        return Err(HostOpError::invalid_input(
            "asset_id must be 1..=80 characters without leading '-' or '.', trailing '.', spaces at ends, Windows-illegal or reserved filename characters, path separators, '..', or control characters",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct ListedFonts {
    names: Vec<String>,
    families: BTreeMap<String, Vec<String>>,
    digests: BTreeMap<String, String>,
}

fn list_fonts_with_families(dir: &Path) -> ListedFonts {
    let Ok(entries) = fs::read_dir(dir) else {
        return ListedFonts::default();
    };
    let mut fonts: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (!is_dotfile(&p) && is_regular_non_symlink_file(&p) && is_font_file(&p))
                .then(|| e.file_name().to_str().map(|name| (name.to_string(), p)))
                .flatten()
        })
        .collect();
    fonts.sort_by(|a, b| a.0.cmp(&b.0));

    let mut listed = ListedFonts {
        names: Vec::with_capacity(fonts.len()),
        ..Default::default()
    };
    for (name, path) in fonts {
        let (parsed, digest) = fs::read(&path)
            .map(|bytes| (font_family_names(&bytes), Some(font_bytes_digest(&bytes))))
            .unwrap_or_else(|_| (Vec::new(), None));
        listed.families.insert(name.clone(), parsed);
        if let Some(d) = digest {
            listed.digests.insert(name.clone(), d);
        }
        listed.names.push(name);
    }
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
