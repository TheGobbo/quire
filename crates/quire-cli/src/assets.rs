use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use serde::Serialize;

use quire_core::error::format_error_chain;
use quire_core::images::validate_image_bytes;
use quire_core::model::AssetId;
use quire_core::session::QuireSession;
use quire_core::typeset::FontRegistry;

use crate::files::sanitize_filename;
use crate::host::{atomic_write, is_regular_non_symlink_file};

#[derive(Debug, Serialize)]
pub struct LocalAssetListing {
    pub root_dir: String,
    pub fonts: Vec<String>,
    pub initials: Vec<String>,
    pub ornaments: Vec<String>,
    pub pages: Vec<String>,
}

/// Maximum size for an optional Local Native user-supplied `theme.css` override (256 KiB).
pub const MAX_CUSTOM_THEME_CSS_BYTES: usize = 256 * 1024;
/// Bound on the per-process craft-asset change journal so long-running servers stay O(1) RAM.
const MAX_CRAFT_HISTORY_ENTRIES: usize = 4096;
const CRAFT_CATEGORIES: [&str; 3] = ["initials", "ornaments", "pages"];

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
    pub fn read(&self) -> Result<Option<Vec<u8>>, String> {
        let meta = match fs::symlink_metadata(&self.path) {
            Ok(m) if m.file_type().is_file() => m,
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("stat custom theme CSS: {e}")),
        };
        if meta.len() as usize > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            ));
        }
        let bytes = fs::read(&self.path).map_err(|e| format!("read custom theme CSS: {e}"))?;
        if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            ));
        }
        Ok(Some(bytes))
    }

    /// Writes a user-supplied `theme.css` override (UTF-8, capped at `MAX_CUSTOM_THEME_CSS_BYTES`,
    /// refusing symlinks).
    pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
            return Err(format!(
                "custom theme.css exceeds maximum size of {} bytes",
                MAX_CUSTOM_THEME_CSS_BYTES
            ));
        }
        std::str::from_utf8(bytes)
            .map_err(|_| "custom theme.css must be valid UTF-8 text".to_string())?;
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && !meta.file_type().is_file()
        {
            return Err("refusing to overwrite non-regular file at theme.css path".into());
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create theme directory: {e}"))?;
        }
        atomic_write(&self.path, bytes)
    }

    /// Removes the custom `theme.css` override if present (refusing symlinks).
    pub fn delete(&self) -> Result<bool, String> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_file() => {
                fs::remove_file(&self.path).map_err(|e| format!("remove custom theme CSS: {e}"))?;
                Ok(true)
            }
            Ok(_) => Err("refusing to remove non-regular file at theme.css path".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("stat custom theme CSS: {e}")),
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
    font_rev_fast: AtomicU64,
    craft_rev_fast: AtomicU64,
    state: RwLock<AssetLibraryState>,
}

impl AssetLibrary {
    pub fn new(root: PathBuf) -> Self {
        Self::with_system_fonts(root, shared_system_fonts())
    }

    pub fn with_system_fonts(root: PathBuf, system_fonts: Arc<FontRegistry>) -> Self {
        Self::with_config(root, system_fonts, MAX_CRAFT_HISTORY_ENTRIES)
    }

    fn with_config(
        root: PathBuf,
        system_fonts: Arc<FontRegistry>,
        max_history_entries: usize,
    ) -> Self {
        Self {
            root,
            system_fonts,
            font_rev_fast: AtomicU64::new(1),
            craft_rev_fast: AtomicU64::new(0),
            state: RwLock::new(AssetLibraryState::new(max_history_entries)),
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
        LocalAssetListing {
            root_dir: self.root.display().to_string(),
            fonts: list_font_names(&self.root.join("fonts")),
            initials: list_dir_stems(&self.root.join("initials")),
            ornaments: list_dir_stems(&self.root.join("ornaments")),
            pages: list_dir_stems(&self.root.join("pages")),
        }
    }

    /// Loads user fonts from disk plus shared system fonts into a fresh session, returning the
    /// font revision snapshot that was loaded. Concurrent session creation acquires a shared read
    /// lock so `initialize` calls do not serialize behind one another.
    pub fn load_fonts_into(&self, session: &mut QuireSession) -> Result<u64, String> {
        let st = self.read_state();
        let _ = load_user_fonts_from(&self.root, session)?;
        let _ = session.add_shared_fonts(&self.system_fonts);
        Ok(st.font_rev)
    }

    /// Rebuilds a session's font registry from disk + shared system fonts so installations,
    /// overwrites, and removals from any session take effect immediately while keeping any
    /// archive-embedded fonts intact.
    pub fn reload_fonts_into(&self, session: &mut QuireSession) -> Result<u64, String> {
        let st = self.read_state();
        let disk_fonts = read_user_font_files(&self.root)?;
        session.clear_fonts();
        for (file_name, bytes) in disk_fonts {
            let _ = session.add_user_font_bytes(file_name, bytes);
        }
        let _ = session.add_shared_fonts(&self.system_fonts);
        Ok(st.font_rev)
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
            if let Some((mime, bytes)) = read_local_craft_asset_from(&self.root, None, asset_id) {
                apply_library_craft_upsert(session, library_craft_ids, asset_id, mime, bytes);
            } else if library_craft_ids.remove(asset_id) {
                let _ = session.remove_custom_asset(&AssetId(asset_id.clone()));
            }
        }
        st.craft_rev
    }

    /// Registers a user font (`.ttf`/`.otf`/`.ttc`) from disk (local stdio mode only).
    pub fn install_font_from_path(
        &self,
        session: &mut QuireSession,
        source_path: &Path,
        overwrite: bool,
    ) -> Result<(String, usize, u64), String> {
        let bytes = fs::read(source_path).map_err(|e| format!("read font: {e}"))?;
        let file_name = source_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid font filename")?;
        self.install_font_bytes(session, file_name, bytes, overwrite)
    }

    /// Registers uploaded font bytes into the persistent library and active session, returning
    /// `(saved_path, faces_added, new_font_rev)`.
    pub fn install_font_bytes(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, usize, u64), String> {
        let safe_name = normalize_font_filename(raw_filename, &bytes)?;

        // Validate font faces upfront before locking or touching disk/session state.
        let mut probe = FontRegistry::new();
        let faces = probe.add_font_bytes(bytes.clone());
        if faces == 0 {
            return Err("no valid TTF/OTF/TTC font faces found in file".into());
        }

        let mut st = self.write_state();
        let dst_dir = self.root.join("fonts");
        let dst = dst_dir.join(&safe_name);
        let existed = match fs::symlink_metadata(&dst) {
            Ok(meta) => {
                if !meta.file_type().is_file() {
                    return Err("refusing to overwrite non-regular file in fonts library".into());
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("stat font destination: {e}")),
        };
        if !overwrite && existed {
            return Err(format!(
                "font '{safe_name}' already exists in local library; pass overwrite: true or remove it first"
            ));
        }

        fs::create_dir_all(&dst_dir).map_err(|e| format!("create fonts dir: {e}"))?;
        atomic_write(&dst, &bytes)?;

        st.font_rev = st.font_rev.wrapping_add(1);
        if st.font_rev == 0 {
            st.font_rev = 1;
        }
        let new_rev = st.font_rev;
        self.font_rev_fast.store(new_rev, Ordering::Release);

        if existed {
            // Overwriting an existing font file must drop its replaced faces cleanly.
            let disk_fonts = read_user_font_files(&self.root)?;
            session.clear_fonts();
            for (file_name, font_bytes) in disk_fonts {
                let _ = session.add_user_font_bytes(file_name, font_bytes);
            }
            let _ = session.add_shared_fonts(&self.system_fonts);
        } else {
            let _ = session.add_user_font_bytes(&safe_name, bytes);
        }
        Ok((dst.display().to_string(), faces, new_rev))
    }

    /// Registers a user woodcut initial, ornament, or full-page image from disk (stdio mode only).
    pub fn install_craft_asset_from_path(
        &self,
        session: &mut QuireSession,
        library_craft_ids: &mut HashSet<String>,
        category: &str,
        asset_id: &str,
        source_path: &Path,
        overwrite: bool,
    ) -> Result<(String, u64), String> {
        let bytes = fs::read(source_path).map_err(|e| format!("read asset: {e}"))?;
        let file_name = source_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid asset filename")?;
        self.install_craft_asset_bytes(
            session,
            library_craft_ids,
            category,
            asset_id,
            file_name,
            bytes,
            overwrite,
        )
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
    ) -> Result<(String, u64), String> {
        if !CRAFT_CATEGORIES.contains(&category) {
            return Err("category must be 'initials', 'ornaments', or 'pages'".into());
        }
        validate_asset_id(asset_id)?;
        if asset_id.contains('.') {
            return Err(
                "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')"
                    .into(),
            );
        }
        let safe_upload = sanitize_filename(raw_filename);
        let ext = Path::new(&safe_upload)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "svg" | "gif" | "webp"))
            .unwrap_or_else(|| "png".to_string());
        let stored_name = format!("{asset_id}.{ext}");
        let mime = guess_mime(Path::new(&stored_name));
        validate_image_bytes(mime, &bytes)
            .map_err(|reason| format!("invalid image asset '{asset_id}': {reason}"))?;

        let mut st = self.write_state();
        for other_cat in CRAFT_CATEGORIES {
            if other_cat != category
                && find_asset_file_by_id(&self.root.join(other_cat), asset_id).is_some()
            {
                return Err(format!(
                    "asset '{asset_id}' already exists in {other_cat}; craft asset IDs share one namespace across initials, ornaments, and pages — remove it from {other_cat} first"
                ));
            }
        }
        let dst_dir = self.root.join(category);
        let existing = find_asset_file_by_id(&dst_dir, asset_id);
        if !overwrite && existing.is_some() {
            return Err(format!(
                "asset '{asset_id}' already exists in {category}; pass overwrite: true or remove it first"
            ));
        }

        fs::create_dir_all(&dst_dir).map_err(|e| format!("create {category} dir: {e}"))?;
        let dst = dst_dir.join(&stored_name);
        atomic_write(&dst, &bytes)?;
        if let Some(old_path) = existing
            && old_path.file_name().and_then(|n| n.to_str()) != Some(stored_name.as_str())
        {
            let _ = fs::remove_file(old_path);
        }

        let new_rev = st.record_craft_change(asset_id);
        self.craft_rev_fast.store(new_rev, Ordering::Release);

        // Register in active EPUB project if one is loaded (still allow installing to the
        // persistent library when no book is loaded or while a pre-typeset PDF is open).
        if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
            session
                .add_custom_asset(asset_id, mime, bytes)
                .map_err(|e| format_error_chain(&e))?;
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
    ) -> Result<(bool, u64), String> {
        if category != "fonts" && !CRAFT_CATEGORIES.contains(&category) {
            return Err("category must be 'fonts', 'initials', 'ornaments', or 'pages'".into());
        }
        validate_asset_id(name_or_id)?;

        let mut st = self.write_state();
        let removed_key = remove_local_asset_in(&self.root, category, name_or_id)?;
        if category == "fonts" {
            if removed_key.is_some() {
                st.font_rev = st.font_rev.wrapping_add(1);
                if st.font_rev == 0 {
                    st.font_rev = 1;
                }
                let new_rev = st.font_rev;
                self.font_rev_fast.store(new_rev, Ordering::Release);
                let disk_fonts = read_user_font_files(&self.root)?;
                session.clear_fonts();
                for (file_name, bytes) in disk_fonts {
                    let _ = session.add_user_font_bytes(file_name, bytes);
                }
                let _ = session.add_shared_fonts(&self.system_fonts);
                Ok((true, new_rev))
            } else {
                Ok((false, st.font_rev))
            }
        } else if let Some(stem) = removed_key {
            let new_rev = st.record_craft_change(&stem);
            self.craft_rev_fast.store(new_rev, Ordering::Release);
            if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
                if let Some((mime, bytes)) = read_local_craft_asset_from(&self.root, None, &stem) {
                    if library_craft_ids.contains(&stem) {
                        let _ = session.add_custom_asset(&stem, &mime, bytes);
                    }
                } else {
                    library_craft_ids.remove(&stem);
                    let _ = session.remove_custom_asset(&AssetId(stem));
                }
            }
            Ok((true, new_rev))
        } else {
            library_craft_ids.remove(name_or_id);
            let _ = session.remove_custom_asset(&AssetId(name_or_id.to_string()));
            Ok((false, st.craft_rev))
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
                if validate_image_bytes(mime, &bytes).is_ok() {
                    out.insert(stem.to_string(), (mime.to_string(), bytes));
                }
            }
        }
    }
    out
}

fn read_user_font_files(root: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let user_fonts_dir = root.join("fonts");
    let entries = match fs::read_dir(&user_fonts_dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read user fonts dir: {e}")),
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("read user fonts entry: {e}"))?;
        paths.push(entry.path());
    }
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        if is_dotfile(&path) || !is_regular_non_symlink_file(&path) || !is_font_file(&path) {
            continue;
        }
        let bytes = fs::read(&path).map_err(|e| format!("read user font: {e}"))?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("user-font.ttf")
            .to_string();
        out.push((file_name, bytes));
    }
    Ok(out)
}

fn load_user_fonts_from(root: &Path, session: &mut QuireSession) -> Result<usize, String> {
    let mut loaded = 0usize;
    for (file_name, bytes) in read_user_font_files(root)? {
        loaded += session.add_user_font_bytes(file_name, bytes);
    }
    Ok(loaded)
}

fn normalize_font_filename(raw_filename: &str, bytes: &[u8]) -> Result<String, String> {
    let raw_base = raw_filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_filename)
        .trim();
    if raw_base.is_empty() || raw_base.starts_with('.') {
        return Err(
            "invalid font filename: must include a non-empty name before the file extension".into(),
        );
    }
    let detected_ext = detect_font_ext(bytes)
        .ok_or_else(|| "no valid TTF/OTF/TTC font faces found in file".to_string())?;

    let sanitized = sanitize_filename(raw_base);
    let raw_stem = Path::new(&sanitized)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim_matches(|c: char| c == '.' || c == '-');
    if raw_stem.is_empty() {
        return Err(
            "invalid font filename: must include a non-empty name before the file extension".into(),
        );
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

/// Minimal open-source Latin book serif bundled with Quire so every platform (Windows, macOS,
/// NixOS, Alpine, minimal containers) always has the default `"Liberation Serif"` family available
/// out of the box, matching Browser WASM mode (`FOUNDATION.md` §3).
const BUNDLED_LIBERATION_SERIF: &[&[u8]] = &[
    include_bytes!("../../../web/public/fonts/LiberationSerif-Regular.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-Italic.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-Bold.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-BoldItalic.ttf"),
];

pub fn shared_system_fonts() -> Arc<FontRegistry> {
    static SYSTEM_FONTS: OnceLock<Arc<FontRegistry>> = OnceLock::new();
    Arc::clone(SYSTEM_FONTS.get_or_init(|| Arc::new(discover_system_fonts())))
}

fn discover_windows_system_fonts(reg: &mut FontRegistry) {
    let win_dir = env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let fonts_dir = PathBuf::from(win_dir).join("Fonts");
    if !fonts_dir.is_dir() {
        return;
    }

    for name in [
        "georgia.ttf",
        "georgiai.ttf",
        "georgiab.ttf",
        "georgiaz.ttf",
        "times.ttf",
        "timesi.ttf",
        "timesbd.ttf",
        "timesbi.ttf",
        "cambria.ttc",
        "cambriai.ttf",
        "cambriab.ttf",
        "cambriaz.ttf",
    ] {
        let p = fonts_dir.join(name);
        if let Some(s) = p.to_str() {
            load_font_if_exists(reg, s);
        }
    }

    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Hebrew / general RTL
        &[
            &["arial.ttf", "arialbd.ttf"],
            &["tahoma.ttf", "tahomabd.ttf"],
        ],
        &[&["david.ttf", "davidbd.ttf"]],
        // South & Southeast Asian scripts
        &[
            &["Nirmala.ttf", "NirmalaB.ttf"],
            &["nirmala.ttf", "nirmalab.ttf"],
        ],
        &[&["leelawui.ttf", "leelauib.ttf"]],
        // CJK (Japanese, Simplified Chinese, Korean)
        &[
            &["yumin.ttf", "yumindb.ttf"],
            &["simsun.ttc"],
            &["msmincho.ttc"],
            &["malgun.ttf", "malgunbd.ttf"],
        ],
    ];
    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for name in *family_files {
                let p = fonts_dir.join(name);
                if let Some(s) = p.to_str() {
                    found += load_font_if_exists(reg, s);
                }
            }
            if found > 0 {
                break;
            }
        }
    }
}

fn discover_system_fonts() -> FontRegistry {
    let mut reg = FontRegistry::new();

    // Primary Latin book serif + wide Unicode fallback (covers Latin, Polish, polytonic Greek, Cyrillic).
    let base_serifs = [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-BoldItalic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
    ];
    for candidate in base_serifs {
        load_font_if_exists(&mut reg, candidate);
    }

    // Per-script multilingual book fonts (stop within each script group once the preferred
    // serif/book family is found so startup stays fast and RAM stays lean).
    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Persian / Urdu
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Bold.ttf",
            ],
            &["/System/Library/Fonts/GeezaPro.ttc"],
        ],
        // Hebrew
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Bold.ttf",
            ],
            &["/System/Library/Fonts/Supplemental/NewPeninimMT.ttc"],
        ],
        // Bengali
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Bold.ttf",
            ],
            &["/System/Library/Fonts/KohinoorBangla.ttc"],
        ],
        // Thai
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansThai-Bold.ttf",
            ],
            &["/System/Library/Fonts/Thonburi.ttc"],
        ],
        // Devanagari
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifDevanagari-Bold.ttf",
            ],
        ],
        // CJK (Japanese, Simplified/Traditional Chinese, Korean)
        &[
            &[
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            ],
            &[
                "/System/Library/Fonts/Hiragino Mincho ProN.ttc",
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            ],
        ],
        // CJK Extension B (SIP Plane 2: rare historical / classical / Jōyō Ext-B ideographs)
        &[
            &["/usr/share/fonts/truetype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/opentype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/TTF/HanaMinB.ttf"],
            &["/usr/share/fonts/truetype/plangothic/PlangothicP2-Regular.ttf"],
            &["/usr/share/fonts/opentype/plangothic/PlangothicP2-Regular.otf"],
            &["/usr/share/fonts/truetype/babelstone/BabelStoneHan.ttf"],
            &["/usr/share/fonts/truetype/cjk-extb/TW-Sung-Ext-B.ttf"],
            &["/usr/share/fonts/opentype/ipamj/ipamjm.ttf"],
            &["/usr/share/fonts/truetype/jigmo/Jigmo2.ttf"],
        ],
    ];

    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for path in *family_files {
                found += load_font_if_exists(&mut reg, path);
            }
            if found > 0 {
                break;
            }
        }
    }

    discover_windows_system_fonts(&mut reg);

    // Ensure the default `"Liberation Serif"` book family is always present even on Windows,
    // macOS, NixOS, or minimal Linux environments lacking system Liberation Serif.
    let has_liberation_serif = reg
        .families()
        .iter()
        .any(|f| f.eq_ignore_ascii_case("Liberation Serif"));
    if !has_liberation_serif {
        for bytes in BUNDLED_LIBERATION_SERIF {
            reg.add_font_bytes(bytes.to_vec());
        }
    }

    reg
}

fn load_font_if_exists(reg: &mut FontRegistry, path: &str) -> usize {
    let p = Path::new(path);
    if p.exists()
        && let Ok(bytes) = fs::read(p)
    {
        reg.add_font_bytes(bytes)
    } else {
        0
    }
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
) -> Result<Option<String>, String> {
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
        fs::remove_file(&exact).map_err(|e| format!("remove asset: {e}"))?;
        return Ok(Some(removed_key));
    }
    if category != "fonts"
        && let Some(found) = find_asset_file_by_id(&dir, name_or_id)
    {
        let stem = found
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name_or_id)
            .to_string();
        fs::remove_file(&found).map_err(|e| format!("remove asset: {e}"))?;
        return Ok(Some(stem));
    }
    Ok(None)
}

fn find_asset_file_by_id(dir: &Path, asset_id: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths.into_iter().find(|p| {
        !is_dotfile(p)
            && is_regular_non_symlink_file(p)
            && p.file_stem().and_then(|s| s.to_str()) == Some(asset_id)
    })
}

fn validate_asset_id(asset_id: &str) -> Result<(), String> {
    let trimmed = asset_id.trim();
    if trimmed.is_empty()
        || trimmed != asset_id
        || trimmed.len() > 80
        || trimmed.starts_with('-')
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(
            "asset_id must be 1..=80 characters without leading '-' or '.', spaces at ends, path separators, '..', or control characters"
                .into(),
        );
    }
    Ok(())
}

fn list_font_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (!is_dotfile(&p) && is_regular_non_symlink_file(&p) && is_font_file(&p))
                .then(|| e.file_name().to_str().map(String::from))
                .flatten()
        })
        .collect();
    out.sort();
    out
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
mod tests {
    use super::*;
    use quire_core::archive::export_project_archive;
    use quire_core::model::{AssetId, AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

    fn session_with_project() -> QuireSession {
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = QuireSession::new();
        let bytes = export_project_archive(&Project::from_work(work)).unwrap();
        s.load_project_archive(&bytes).unwrap();
        s
    }

    #[test]
    fn craft_assets_keyed_by_asset_id_reusable_across_sessions_and_removable() {
        let tmp = std::env::temp_dir().join(format!("quire-assets-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));

        let mut s1 = session_with_project();
        let mut s1_ids = HashSet::new();
        let svg_a =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>A</text></svg>"#;
        let svg_b =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>B</text></svg>"#;

        // Corrupt non-image bytes must be rejected cleanly before touching session or disk.
        let bad_err = lib
            .install_craft_asset_bytes(
                &mut s1,
                &mut s1_ids,
                "initials",
                "bad-img",
                "broken.png",
                b"NOT_A_VALID_PNG".to_vec(),
                false,
            )
            .expect_err("corrupt image bytes must be rejected");
        assert!(bad_err.contains("invalid image asset"));
        assert!(
            s1.project()
                .unwrap()
                .custom_assets
                .get(&AssetId("bad-img".into()))
                .is_none()
        );

        // Two distinct asset_ids uploaded with the SAME raw filename must NOT collide!
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "initials",
            "init-a",
            "same.svg",
            svg_a.to_vec(),
            false,
        )
        .unwrap();
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "initials",
            "init-b",
            "same.svg",
            svg_b.to_vec(),
            false,
        )
        .unwrap();

        // Cross-category ID collision must be rejected cleanly so sessions never diverge.
        let cross_err = lib
            .install_craft_asset_bytes(
                &mut s1,
                &mut s1_ids,
                "ornaments",
                "init-a",
                "other.svg",
                svg_b.to_vec(),
                true,
            )
            .expect_err("cross-category asset_id collision must be rejected");
        assert!(cross_err.contains("already exists in initials"));

        // Orphan temp dot-files must never show up in `list()` or load into sessions.
        fs::write(tmp.join("initials/.orphan.svg.tmp-1-1"), svg_a).unwrap();
        assert_eq!(lib.list().initials, vec!["init-a", "init-b"]);

        // Extension in craft asset_id must be rejected cleanly so double extensions never occur.
        let dot_err = lib
            .install_craft_asset_bytes(
                &mut s1,
                &mut s1_ids,
                "ornaments",
                "fleuron.svg",
                "fleuron.svg",
                svg_a.to_vec(),
                false,
            )
            .expect_err("dotted craft asset_id must be rejected");
        assert!(dot_err.contains("without a file extension"));

        // Duplicate asset_id without overwrite=true is rejected cleanly.
        assert!(
            lib.install_craft_asset_bytes(
                &mut s1,
                &mut s1_ids,
                "initials",
                "init-a",
                "same.svg",
                svg_b.to_vec(),
                false,
            )
            .is_err()
        );

        // Fresh session loads both saved initials automatically by asset_id!
        let mut s2 = session_with_project();
        let mut s2_ids = HashSet::new();
        let (loaded, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
        assert_eq!(loaded, 2);
        assert_eq!(rev_s2, lib.craft_revision());
        let p2 = s2.project().unwrap();
        assert_eq!(
            p2.custom_assets
                .get(&AssetId("init-a".into()))
                .unwrap()
                .bytes,
            svg_a
        );
        assert_eq!(
            p2.custom_assets
                .get(&AssetId("init-b".into()))
                .unwrap()
                .bytes,
            svg_b
        );

        // Overwrite + removal in s1 propagate cleanly into s2 via sync_craft_assets_into.
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "initials",
            "init-b",
            "same.svg",
            svg_a.to_vec(),
            true,
        )
        .unwrap();
        assert!(
            lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a")
                .unwrap()
                .0
        );
        assert!(
            !lib.remove_asset(&mut s1, &mut s1_ids, "initials", "init-a")
                .unwrap()
                .0
        );

        let synced_rev = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
        assert_eq!(synced_rev, lib.craft_revision());
        let p2 = s2.project().unwrap();
        assert!(p2.custom_assets.get(&AssetId("init-a".into())).is_none());
        assert_eq!(
            p2.custom_assets
                .get(&AssetId("init-b".into()))
                .unwrap()
                .bytes,
            svg_a
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn craft_history_floor_rescan_applies_removals_and_preserves_archive_assets() {
        let tmp =
            std::env::temp_dir().join(format!("quire-assets-floor-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        // Tiny history cap of 2 forces `craft_history_floor` to advance quickly.
        let lib = AssetLibrary::with_config(tmp.clone(), Arc::new(FontRegistry::new()), 2);

        let svg_archive =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>E</text></svg>"#;
        let svg_lib =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>L</text></svg>"#;

        let mut s1 = session_with_project();
        let mut s1_ids = HashSet::new();
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "to-delete",
            "a.svg",
            svg_lib.to_vec(),
            false,
        )
        .unwrap();

        // Session B opens a book containing an archive-embedded `shared-id` plus loads `to-delete`.
        let mut s2 = session_with_project();
        s2.add_custom_asset("shared-id", "image/svg+xml", svg_archive.to_vec())
            .unwrap();
        let mut s2_ids = HashSet::new();
        let (loaded, rev_s2) = lib.load_craft_assets_into(&mut s2, &mut s2_ids);
        assert_eq!(loaded, 1);
        assert!(s2_ids.contains("to-delete"));
        assert!(!s2_ids.contains("shared-id"));

        // Mutate >2 distinct IDs (including removing `to-delete` and installing `shared-id`) so
        // `craft_history_floor` exceeds `rev_s2` and forces the rescan path.
        lib.remove_asset(&mut s1, &mut s1_ids, "ornaments", "to-delete")
            .unwrap();
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "shared-id",
            "s.svg",
            svg_lib.to_vec(),
            false,
        )
        .unwrap();
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "extra-1",
            "e1.svg",
            svg_lib.to_vec(),
            false,
        )
        .unwrap();
        lib.install_craft_asset_bytes(
            &mut s1,
            &mut s1_ids,
            "ornaments",
            "extra-2",
            "e2.svg",
            svg_lib.to_vec(),
            false,
        )
        .unwrap();

        let synced = lib.sync_craft_assets_into(&mut s2, &mut s2_ids, rev_s2);
        assert_eq!(synced, lib.craft_revision());
        // Removed library asset is gone, new library assets appeared, archive asset survived!
        assert!(s2.get_asset(&AssetId("to-delete".into())).is_none());
        assert!(s2.get_asset(&AssetId("extra-2".into())).is_some());
        assert_eq!(
            s2.get_asset(&AssetId("shared-id".into())).map(|(_, b)| b),
            Some(svg_archive.as_slice()),
            "floor rescan must never overwrite archive-embedded same-ID asset"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn font_registration_normalizes_extensions_caps_80_chars_dedups_and_reloads_on_remove() {
        let font_bytes = [
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]
        .iter()
        .find_map(|p| fs::read(p).ok())
        .unwrap_or_else(|| BUNDLED_LIBERATION_SERIF[0].to_vec());

        let tmp =
            std::env::temp_dir().join(format!("quire-font-assets-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let lib = AssetLibrary::with_system_fonts(tmp.clone(), Arc::new(FontRegistry::new()));

        let mut session = QuireSession::new();
        let mut dummy_ids = HashSet::new();
        let initial_rev = lib.load_fonts_into(&mut session).unwrap();
        assert_eq!(initial_rev, 1);

        // Bare `.ttf` is rejected cleanly.
        assert!(
            lib.install_font_bytes(&mut session, ".ttf", font_bytes.clone(), false)
                .is_err()
        );

        // 200-char upload with bogus `.woff2` extension normalizes to <= 80 chars + `.ttf` and is removable!
        let long_name = format!("{}.woff2", "a".repeat(200));
        let (saved_path, faces, rev1) = lib
            .install_font_bytes(&mut session, &long_name, font_bytes.clone(), false)
            .expect("install normalized font");
        assert!(faces >= 1);
        assert_eq!(rev1, 2);
        let stored_fname = Path::new(&saved_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap()
            .to_string();
        assert!(stored_fname.len() <= 80);
        assert!(stored_fname.ends_with(".ttf"));

        // Identical font bytes under a second filename do not grow FontRegistry face count.
        let before_fams = session.font_families();
        let (_, faces2, _) = lib
            .install_font_bytes(&mut session, "dup.ttf", font_bytes, false)
            .unwrap();
        assert_eq!(faces2, faces);
        assert_eq!(session.font_families(), before_fams);

        // Remove both font files and verify the session drops the removed font family.
        assert!(
            lib.remove_asset(&mut session, &mut dummy_ids, "fonts", &stored_fname)
                .unwrap()
                .0
        );
        assert!(
            lib.remove_asset(&mut session, &mut dummy_ids, "fonts", "dup.ttf")
                .unwrap()
                .0
        );
        assert!(lib.list().fonts.is_empty());
        assert!(session.font_families().is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn asset_library_supports_concurrent_readers_and_writers() {
        let tmp = std::env::temp_dir().join(format!(
            "quire-assets-concurrent-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let lib = Arc::new(AssetLibrary::with_system_fonts(
            tmp.clone(),
            Arc::new(FontRegistry::new()),
        ));

        let mut handles = Vec::new();
        for t in 0..4 {
            let lib_c = Arc::clone(&lib);
            handles.push(std::thread::spawn(move || {
                let mut s = session_with_project();
                let mut ids = HashSet::new();
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>{t}</text></svg>"#
                );
                let id = format!("thread-orn-{t}");
                lib_c
                    .install_craft_asset_bytes(
                        &mut s,
                        &mut ids,
                        "ornaments",
                        &id,
                        "t.svg",
                        svg.into_bytes(),
                        false,
                    )
                    .unwrap();
                let _ = lib_c.list();
                let _ = lib_c.load_fonts_into(&mut s).unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(lib.list().ornaments.len(), 4);
        let _ = fs::remove_dir_all(&tmp);
    }
}
