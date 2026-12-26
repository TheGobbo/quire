//! Persistent Local Library storage for Hunspell spellcheck dictionaries
//! (`<data_root>/dictionaries/<id>/{meta.json,<sha16>.aff,<sha16>.dic}`).

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use quire_core::error::SessionError;
use quire_core::policy::{
    MAX_DICTIONARY_AFF_BYTES, MAX_DICTIONARY_DIC_BYTES, MAX_DICTIONARY_META_BYTES,
};
use quire_core::spell::{
    DictionaryInfo, LoadedDictionary, admit_and_parse_dictionary,
    admit_and_parse_dictionary_archive, validate_dictionary_id,
};

use crate::host::{atomic_write, is_regular_non_symlink_file, lock_store};

/// Persistent Hunspell dictionary library backed by `<data_root>/dictionaries/`.
pub struct DictionaryStore {
    root: PathBuf,
}

fn sha_stem(sha256: &str) -> Result<&str, SessionError> {
    if sha256.len() < 16 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SessionError::InvalidInput(
            "corrupt dictionary metadata digest".into(),
        ));
    }
    Ok(&sha256[..16])
}

fn read_bounded_file(path: &Path, max_bytes: usize, label: &str) -> Result<Vec<u8>, SessionError> {
    if !is_regular_non_symlink_file(path) {
        return Err(SessionError::InvalidInput(format!(
            "{label} is missing or not a regular file"
        )));
    }
    let file = File::open(path)
        .map_err(|e| SessionError::InvalidInput(format!("failed to read {label}: {e}")))?;
    let mut out = Vec::new();
    let cap = (max_bytes as u64).saturating_add(1);
    file.take(cap)
        .read_to_end(&mut out)
        .map_err(|e| SessionError::InvalidInput(format!("failed to read {label}: {e}")))?;
    if out.len() > max_bytes {
        return Err(SessionError::InvalidInput(format!(
            "stored {label} exceeds safety limit"
        )));
    }
    Ok(out)
}

impl DictionaryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn is_real_dir(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false)
    }

    /// Ensures the dictionaries root directory itself is not a symlink (and when present, is a
    /// real directory anchored inside the configured data root).
    fn verify_root_if_present(&self) -> Result<bool, SessionError> {
        match fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.file_type().is_dir() => Ok(true),
            Ok(_) => Err(SessionError::InvalidInput(
                "dictionaries directory must be a regular directory (symlinks are not allowed)"
                    .into(),
            )),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(SessionError::InvalidInput(format!(
                "failed to inspect dictionaries directory: {err}"
            ))),
        }
    }

    fn lock_read(&self) -> Result<File, SessionError> {
        lock_store(&self.root, "dictionaries", File::lock_shared)
            .map_err(|e| SessionError::InvalidInput(format!("dictionary store lock failed: {e}")))
    }

    fn lock_write(&self) -> Result<File, SessionError> {
        lock_store(&self.root, "dictionaries", File::lock)
            .map_err(|e| SessionError::InvalidInput(format!("dictionary store lock failed: {e}")))
    }

    fn entry_dir(&self, id: &str) -> Result<(String, PathBuf), SessionError> {
        let valid = validate_dictionary_id(id)?;
        let dir = self.root.join(&valid);
        Ok((valid, dir))
    }

    fn pair_paths(dir: &Path, sha256: &str) -> Result<(PathBuf, PathBuf), SessionError> {
        let stem = sha_stem(sha256)?;
        Ok((
            dir.join(format!("{stem}.aff")),
            dir.join(format!("{stem}.dic")),
        ))
    }

    fn read_verified_meta(
        dir: &Path,
        expected_id: &str,
    ) -> Result<Option<DictionaryInfo>, SessionError> {
        if !Self::is_real_dir(dir) {
            return Ok(None);
        }
        let meta_path = dir.join("meta.json");
        if !is_regular_non_symlink_file(&meta_path) {
            return Ok(None);
        }
        let bytes =
            read_bounded_file(&meta_path, MAX_DICTIONARY_META_BYTES, "dictionary metadata")?;
        let info: DictionaryInfo = serde_json::from_slice(&bytes)
            .map_err(|e| SessionError::InvalidInput(format!("corrupt dictionary metadata: {e}")))?;
        let valid = validate_dictionary_id(&info.id)?;
        if valid != info.id || info.id != expected_id {
            return Err(SessionError::InvalidInput(
                "stored dictionary metadata id does not match directory".into(),
            ));
        }
        let (aff_path, dic_path) = Self::pair_paths(dir, &info.sha256)?;
        if !is_regular_non_symlink_file(&aff_path) || !is_regular_non_symlink_file(&dic_path) {
            return Ok(None);
        }
        Ok(Some(info))
    }

    /// Lists all installed dictionaries sorted by display name then id.
    pub fn list(&self) -> Result<Vec<DictionaryInfo>, SessionError> {
        if !self.verify_root_if_present()? {
            return Ok(Vec::new());
        }
        let _lock = self.lock_read()?;
        let mut out = Vec::new();
        let entries = fs::read_dir(&self.root)
            .map_err(|e| SessionError::InvalidInput(format!("failed to read dictionaries: {e}")))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if !Self::is_real_dir(&path) {
                continue;
            }
            let Some(dir_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(canonical) = validate_dictionary_id(&dir_name) else {
                continue;
            };
            if canonical != dir_name {
                continue;
            }
            if let Ok(Some(info)) = Self::read_verified_meta(&path, &canonical) {
                out.push(info);
            }
        }
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    }

    /// Validates, normalizes to UTF-8, parses, and atomically persists a raw `.aff` + `.dic` pair.
    #[allow(clippy::too_many_arguments)]
    pub fn install_pair(
        &self,
        id: &str,
        name: &str,
        language: Option<&str>,
        source: Option<String>,
        license: Option<String>,
        aff_raw: &[u8],
        dic_raw: &[u8],
    ) -> Result<(DictionaryInfo, LoadedDictionary), SessionError> {
        let (loaded, files) =
            admit_and_parse_dictionary(aff_raw, dic_raw, id, name, language, source, license)?;
        self.persist_normalized(&files.info, &files.aff_utf8, &files.dic_utf8)?;
        Ok((files.info, loaded))
    }

    /// Extracts, validates, normalizes, and persists a `.oxt` or `.zip` dictionary archive.
    #[allow(clippy::too_many_arguments)]
    pub fn install_archive(
        &self,
        id_override: Option<&str>,
        name_override: Option<&str>,
        language_override: Option<&str>,
        source: Option<String>,
        license_override: Option<String>,
        preferred_stem: Option<&str>,
        zip_bytes: &[u8],
    ) -> Result<(DictionaryInfo, LoadedDictionary, Vec<String>), SessionError> {
        let (loaded, files, available_stems) = admit_and_parse_dictionary_archive(
            zip_bytes,
            id_override,
            name_override,
            language_override,
            source,
            license_override,
            preferred_stem,
        )?;
        self.persist_normalized(&files.info, &files.aff_utf8, &files.dic_utf8)?;
        Ok((files.info, loaded, available_stems))
    }

    /// Publishes a content-addressed generation (`<sha16>.aff`, `<sha16>.dic`) before atomically
    /// swapping `meta.json` last so concurrent readers and crashes never observe mixed generations.
    fn persist_normalized(
        &self,
        info: &DictionaryInfo,
        aff_utf8: &[u8],
        dic_utf8: &[u8],
    ) -> Result<(), SessionError> {
        let (_, dir) = self.entry_dir(&info.id)?;
        let (aff_path, dic_path) = Self::pair_paths(&dir, &info.sha256)?;
        let meta_bytes = serde_json::to_vec_pretty(info)
            .map_err(|e| SessionError::InvalidInput(format!("failed to encode metadata: {e}")))?;
        if meta_bytes.len() > MAX_DICTIONARY_META_BYTES {
            return Err(SessionError::InvalidInput(
                "dictionary metadata exceeds safety limit".into(),
            ));
        }

        if let Some(parent) = self.root.parent()
            && !parent.exists()
        {
            fs::create_dir_all(parent).map_err(|e| {
                SessionError::InvalidInput(format!("failed to create data directory: {e}"))
            })?;
        }
        if !self.verify_root_if_present()? {
            fs::create_dir(&self.root).map_err(|e| {
                SessionError::InvalidInput(format!("failed to create dictionaries directory: {e}"))
            })?;
        }
        let _lock = self.lock_write()?;
        if !Self::is_real_dir(&self.root) {
            return Err(SessionError::InvalidInput(
                "dictionaries directory must be a regular directory".into(),
            ));
        }
        if dir.exists() && !Self::is_real_dir(&dir) {
            return Err(SessionError::InvalidInput(
                "dictionary folder path is not a regular directory".into(),
            ));
        }
        if !dir.exists() {
            fs::create_dir(&dir).map_err(|e| {
                SessionError::InvalidInput(format!("failed to create dictionary folder: {e}"))
            })?;
        }

        // Write content-addressed data files first, then commit `meta.json` atomically last.
        atomic_write(&aff_path, aff_utf8)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save .aff: {e}")))?;
        atomic_write(&dic_path, dic_utf8)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save .dic: {e}")))?;
        atomic_write(&dir.join("meta.json"), &meta_bytes)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save metadata: {e}")))?;

        // Best-effort cleanup of superseded generation files in this dictionary folder.
        let keep_aff = aff_path.file_name().map(std::ffi::OsStr::to_os_string);
        let keep_dic = dic_path.file_name().map(std::ffi::OsStr::to_os_string);
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !is_regular_non_symlink_file(&p) {
                    continue;
                }
                let fname = entry.file_name();
                if fname == "meta.json"
                    || keep_aff.as_deref() == Some(fname.as_os_str())
                    || keep_dic.as_deref() == Some(fname.as_os_str())
                {
                    continue;
                }
                if let Some(s) = fname.to_str()
                    && (s.ends_with(".aff") || s.ends_with(".dic"))
                {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        Ok(())
    }

    /// Reads an installed dictionary's verified metadata without parsing its word table.
    pub fn read_meta(&self, id: &str) -> Result<Option<DictionaryInfo>, SessionError> {
        let (canonical, dir) = self.entry_dir(id)?;
        if !self.verify_root_if_present()? {
            return Ok(None);
        }
        let _lock = self.lock_read()?;
        Self::read_verified_meta(&dir, &canonical)
    }

    /// Loads, digest-verifies, and parses an installed dictionary by ID.
    pub fn load(&self, id: &str) -> Result<LoadedDictionary, SessionError> {
        let (canonical, dir) = self.entry_dir(id)?;
        if !self.verify_root_if_present()? {
            return Err(SessionError::AssetNotFound(format!(
                "dictionary {canonical}"
            )));
        }
        let _lock = self.lock_read()?;
        let info = Self::read_verified_meta(&dir, &canonical)?
            .ok_or_else(|| SessionError::AssetNotFound(format!("dictionary {canonical}")))?;
        let (aff_path, dic_path) = Self::pair_paths(&dir, &info.sha256)?;
        let aff_bytes = read_bounded_file(&aff_path, MAX_DICTIONARY_AFF_BYTES, "dictionary .aff")?;
        let dic_bytes = read_bounded_file(&dic_path, MAX_DICTIONARY_DIC_BYTES, "dictionary .dic")?;
        let expected_sha = info.sha256.clone();
        let (loaded, _) = admit_and_parse_dictionary(
            &aff_bytes,
            &dic_bytes,
            &info.id,
            &info.name,
            info.language.as_deref(),
            info.source,
            info.license,
        )?;
        if loaded.info.sha256 != expected_sha {
            return Err(SessionError::InvalidInput(format!(
                "stored dictionary '{canonical}' failed integrity check"
            )));
        }
        Ok(loaded)
    }

    /// Removes an installed dictionary by ID without following symlinks or recursing into unknown trees.
    pub fn remove(&self, id: &str) -> Result<bool, SessionError> {
        let (canonical, dir) = self.entry_dir(id)?;
        if !self.verify_root_if_present()? {
            return Ok(false);
        }
        let _lock = self.lock_write()?;
        if !Self::is_real_dir(&self.root) {
            return Err(SessionError::InvalidInput(
                "dictionaries directory must be a regular directory".into(),
            ));
        }
        if !Self::is_real_dir(&dir) {
            return Ok(false);
        }
        // Verify dictionary ownership via `meta.json` before unlinking anything.
        let meta_path = dir.join("meta.json");
        let meta = Self::read_verified_meta(&dir, &canonical)?;
        if meta.is_none() && !is_regular_non_symlink_file(&meta_path) {
            return Err(SessionError::InvalidInput(format!(
                "refusing to delete directory '{canonical}' without dictionary metadata"
            )));
        }

        // Unpublish `meta.json` first, then remove only known flat dictionary files, then non-recursive rmdir.
        if is_regular_non_symlink_file(&meta_path) {
            fs::remove_file(&meta_path).map_err(|e| {
                SessionError::InvalidInput(format!("failed to remove dictionary metadata: {e}"))
            })?;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if is_regular_non_symlink_file(&p)
                    && let Some(s) = entry.file_name().to_str()
                    && (s.ends_with(".aff") || s.ends_with(".dic"))
                {
                    let _ = fs::remove_file(&p);
                }
            }
        }
        let _ = fs::remove_dir(&dir);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "quire-dict-store-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn atomic_generation_swap_and_tamper_detection() {
        let base = temp_dir("gen");
        let store = DictionaryStore::new(base.join("dictionaries"));

        let (info1, _) = store
            .install_pair(
                "en-US",
                "English v1",
                Some("en-US"),
                Some("custom".into()),
                None,
                b"SET UTF-8\n",
                b"1\nhello\n",
            )
            .unwrap();
        assert_eq!(info1.id, "en-us");

        // Reinstall with new bytes -> old generation files cleaned up, new generation loads cleanly.
        let (info2, _) = store
            .install_pair(
                "EN-US",
                "English v2",
                Some("en-US"),
                Some("custom".into()),
                None,
                b"SET UTF-8\n",
                b"2\nhello\nworld\n",
            )
            .unwrap();
        assert_eq!(info2.id, "en-us");
        assert_ne!(info1.sha256, info2.sha256);

        let loaded = store.load("en-us").unwrap();
        assert_eq!(loaded.info.name, "English v2");
        assert!(loaded.check("world"));

        // Tampering with the stored .dic bytes must fail digest verification on reload.
        let dic_path = base
            .join("dictionaries")
            .join("en-us")
            .join(format!("{}.dic", &info2.sha256[..16]));
        fs::write(&dic_path, b"1\ntampered\n").unwrap();
        let err = store.load("en-us").err().expect("tampered dic must fail");
        assert!(err.to_string().contains("integrity"), "{err}");

        assert!(store.remove("en-us").unwrap());
        assert!(store.list().unwrap().is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_dictionaries_root_is_rejected_and_never_deletes_external_target() {
        use std::os::unix::fs::symlink;

        let base = temp_dir("symlink");
        let outside = base.join("outside");
        let victim = outside.join("en-us");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("precious.txt"), b"keep").unwrap();

        let dicts_link = base.join("dictionaries");
        symlink(&outside, &dicts_link).unwrap();

        let store = DictionaryStore::new(dicts_link);
        assert!(store.list().is_err());
        assert!(store.remove("en-us").is_err());
        assert!(victim.join("precious.txt").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
