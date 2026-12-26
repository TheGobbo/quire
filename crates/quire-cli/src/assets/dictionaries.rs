//! Persistent Local Library storage for Hunspell spellcheck dictionaries
//! (`<data_root>/dictionaries/<id>/{meta.json,quire-<sha16>-<nonce>.aff,quire-<sha16>-<nonce>.dic}`).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use quire_core::error::SessionError;
use quire_core::policy::{
    MAX_DICTIONARY_AFF_BYTES, MAX_DICTIONARY_DIC_BYTES, MAX_DICTIONARY_META_BYTES,
};
use quire_core::spell::{
    DictionaryInfo, LoadedDictionary, admit_and_parse_dictionary,
    admit_and_parse_dictionary_archive, reload_normalized_dictionary, validate_dictionary_id,
    verify_dictionary_digest,
};
use serde::{Deserialize, Serialize};

use crate::host::{atomic_write, is_regular_non_symlink_file, lock_store};

/// Extra envelope headroom on disk for `StoredDictMeta`'s `aff_file` / `dic_file` fields so every
/// `DictionaryInfo` accepted by core (`<= MAX_DICTIONARY_META_BYTES`) persists cleanly on Native.
const STORED_META_ENVELOPE_BYTES: usize = 256;

static GEN_NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredDictMeta {
    #[serde(flatten)]
    info: DictionaryInfo,
    aff_file: String,
    dic_file: String,
}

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

fn is_safe_owned_filename(name: &str, expected_sha_stem: &str, ext: &str) -> bool {
    let prefix = format!("quire-{expected_sha_stem}-");
    !name.is_empty()
        && name.len() <= 64
        && name.starts_with(&prefix)
        && name.ends_with(ext)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
}

/// Cryptographically verifies that `(aff_path, dic_path)` still hold the exact Quire-committed
/// bytes recorded in `stored.info.sha256` before any destructive unlink, guaranteeing corrupt or
/// tampered metadata can never cause Quire to delete a user's unrelated file.
fn verify_owned_pair_bytes(dir: &Path, stored: &StoredDictMeta) -> bool {
    let aff_path = dir.join(&stored.aff_file);
    let dic_path = dir.join(&stored.dic_file);
    let Ok(aff_bytes) = read_bounded_file(&aff_path, MAX_DICTIONARY_AFF_BYTES, "dictionary .aff")
    else {
        return false;
    };
    let Ok(dic_bytes) = read_bounded_file(&dic_path, MAX_DICTIONARY_DIC_BYTES, "dictionary .dic")
    else {
        return false;
    };
    aff_bytes.len() == stored.info.aff_bytes
        && dic_bytes.len() == stored.info.dic_bytes
        && verify_dictionary_digest(&stored.info.sha256, &aff_bytes, &dic_bytes)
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

/// Writes `bytes` to a guaranteed brand-new file using `O_CREAT | O_EXCL` (`create_new(true)`),
/// guaranteeing incoming dictionary generations can NEVER overwrite any pre-existing user file.
fn write_exclusive_new_file(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err);
    }
    Ok(())
}

fn create_unique_generation_files(
    dir: &Path,
    sha256: &str,
    aff_utf8: &[u8],
    dic_utf8: &[u8],
) -> Result<(String, String), SessionError> {
    let stem = sha_stem(sha256)?;
    let pid = std::process::id();
    for _ in 0..128 {
        let seq = GEN_NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
        let aff_name = format!("quire-{stem}-{pid:x}-{seq:x}.aff");
        let dic_name = format!("quire-{stem}-{pid:x}-{seq:x}.dic");
        let aff_path = dir.join(&aff_name);
        let dic_path = dir.join(&dic_name);
        match write_exclusive_new_file(&aff_path, aff_utf8) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(SessionError::InvalidInput(format!(
                    "failed to save .aff: {e}"
                )));
            }
        }
        match write_exclusive_new_file(&dic_path, dic_utf8) {
            Ok(()) => return Ok((aff_name, dic_name)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&aff_path);
                continue;
            }
            Err(e) => {
                let _ = fs::remove_file(&aff_path);
                return Err(SessionError::InvalidInput(format!(
                    "failed to save .dic: {e}"
                )));
            }
        }
    }
    Err(SessionError::InvalidInput(
        "failed to allocate unique dictionary generation filenames".into(),
    ))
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

    fn is_empty_dir(path: &Path) -> bool {
        fs::read_dir(path)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false)
    }

    /// Ensures the dictionaries root directory itself is not a symlink.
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

    fn read_verified_stored(
        dir: &Path,
        expected_id: &str,
    ) -> Result<Option<StoredDictMeta>, SessionError> {
        if !Self::is_real_dir(dir) {
            return Ok(None);
        }
        let meta_path = dir.join("meta.json");
        if !is_regular_non_symlink_file(&meta_path) {
            return Ok(None);
        }
        let bytes = read_bounded_file(
            &meta_path,
            MAX_DICTIONARY_META_BYTES + STORED_META_ENVELOPE_BYTES,
            "dictionary metadata",
        )?;
        let stored: StoredDictMeta = serde_json::from_slice(&bytes)
            .map_err(|e| SessionError::InvalidInput(format!("corrupt dictionary metadata: {e}")))?;
        let valid = validate_dictionary_id(&stored.info.id)?;
        if valid != stored.info.id || stored.info.id != expected_id {
            return Err(SessionError::InvalidInput(
                "stored dictionary metadata id does not match directory".into(),
            ));
        }
        let expected_stem = sha_stem(&stored.info.sha256)?;
        if !is_safe_owned_filename(&stored.aff_file, expected_stem, ".aff")
            || !is_safe_owned_filename(&stored.dic_file, expected_stem, ".dic")
        {
            return Err(SessionError::InvalidInput(
                "corrupt dictionary metadata filenames".into(),
            ));
        }
        let aff_path = dir.join(&stored.aff_file);
        let dic_path = dir.join(&stored.dic_file);
        if !is_regular_non_symlink_file(&aff_path) || !is_regular_non_symlink_file(&dic_path) {
            return Ok(None);
        }
        Ok(Some(stored))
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
            if let Ok(Some(stored)) = Self::read_verified_stored(&path, &canonical) {
                out.push(stored.info);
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

    /// Publishes uniquely named exclusive generation files (`create_new(true)`) before atomically
    /// committing compact `meta.json`. Requires Quire ownership (or an empty recoverable folder)
    /// before writing, cleans up newly created files on failure, and only unlinks the exact prior
    /// generation files recorded in the previous verified `meta.json`.
    fn persist_normalized(
        &self,
        info: &DictionaryInfo,
        aff_utf8: &[u8],
        dic_utf8: &[u8],
    ) -> Result<(), SessionError> {
        let (canonical, dir) = self.entry_dir(&info.id)?;
        // Enforce core's exact compact `DictionaryInfo` size bound identically to WASM.
        let info_len = serde_json::to_vec(info)
            .map_err(|e| SessionError::InvalidInput(format!("failed to encode metadata: {e}")))?
            .len();
        if info_len > MAX_DICTIONARY_META_BYTES {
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

        let mut created_dir = false;
        let previous_owned: Option<(PathBuf, PathBuf)> = if dir.exists() {
            if !Self::is_real_dir(&dir) {
                return Err(SessionError::InvalidInput(
                    "dictionary folder path is not a regular directory".into(),
                ));
            }
            if Self::is_empty_dir(&dir) {
                // Recover cleanly from an empty directory left by an interrupted prior install.
                None
            } else {
                let prev = Self::read_verified_stored(&dir, &canonical)?.ok_or_else(|| {
                    SessionError::InvalidInput(format!(
                        "directory '{canonical}' already exists and is not a Quire dictionary"
                    ))
                })?;
                if !verify_owned_pair_bytes(&dir, &prev) {
                    return Err(SessionError::InvalidInput(format!(
                        "directory '{canonical}' has corrupted dictionary files; refusing to overwrite or delete unverified files"
                    )));
                }
                Some((dir.join(&prev.aff_file), dir.join(&prev.dic_file)))
            }
        } else {
            fs::create_dir(&dir).map_err(|e| {
                SessionError::InvalidInput(format!("failed to create dictionary folder: {e}"))
            })?;
            created_dir = true;
            None
        };

        let (aff_name, dic_name) =
            match create_unique_generation_files(&dir, &info.sha256, aff_utf8, dic_utf8) {
                Ok(pair) => pair,
                Err(err) => {
                    if created_dir && Self::is_empty_dir(&dir) {
                        let _ = fs::remove_dir(&dir);
                    }
                    return Err(err);
                }
            };
        let aff_path = dir.join(&aff_name);
        let dic_path = dir.join(&dic_name);

        let stored = StoredDictMeta {
            info: info.clone(),
            aff_file: aff_name,
            dic_file: dic_name,
        };
        let meta_bytes = match serde_json::to_vec(&stored) {
            Ok(b) => b,
            Err(e) => {
                let _ = fs::remove_file(&aff_path);
                let _ = fs::remove_file(&dic_path);
                if created_dir && Self::is_empty_dir(&dir) {
                    let _ = fs::remove_dir(&dir);
                }
                return Err(SessionError::InvalidInput(format!(
                    "failed to encode metadata: {e}"
                )));
            }
        };

        if let Err(e) = atomic_write(&dir.join("meta.json"), &meta_bytes) {
            let _ = fs::remove_file(&aff_path);
            let _ = fs::remove_file(&dic_path);
            if created_dir && Self::is_empty_dir(&dir) {
                let _ = fs::remove_dir(&dir);
            }
            return Err(SessionError::InvalidInput(format!(
                "failed to save metadata: {e}"
            )));
        }

        // Remove ONLY the exact previously owned generation files.
        if let Some((old_aff, old_dic)) = previous_owned {
            if old_aff != aff_path && is_regular_non_symlink_file(&old_aff) {
                let _ = fs::remove_file(&old_aff);
            }
            if old_dic != dic_path && is_regular_non_symlink_file(&old_dic) {
                let _ = fs::remove_file(&old_dic);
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
        Ok(Self::read_verified_stored(&dir, &canonical)?.map(|s| s.info))
    }

    /// Loads, digest-verifies, and parses an installed dictionary by ID while preserving its
    /// stored metadata (`encoding`, `name`, etc.) for exact warm-cache equality.
    pub fn load(&self, id: &str) -> Result<LoadedDictionary, SessionError> {
        let (canonical, dir) = self.entry_dir(id)?;
        if !self.verify_root_if_present()? {
            return Err(SessionError::AssetNotFound(format!(
                "dictionary {canonical}"
            )));
        }
        let _lock = self.lock_read()?;
        let stored = Self::read_verified_stored(&dir, &canonical)?
            .ok_or_else(|| SessionError::AssetNotFound(format!("dictionary {canonical}")))?;
        let aff_bytes = read_bounded_file(
            &dir.join(&stored.aff_file),
            MAX_DICTIONARY_AFF_BYTES,
            "dictionary .aff",
        )?;
        let dic_bytes = read_bounded_file(
            &dir.join(&stored.dic_file),
            MAX_DICTIONARY_DIC_BYTES,
            "dictionary .dic",
        )?;
        reload_normalized_dictionary(stored.info, &aff_bytes, &dic_bytes)
    }

    /// Removes an installed dictionary by ID, unlinking ONLY its verified `meta.json` and the exact
    /// owned generation files, followed by a non-recursive `remove_dir`.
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
        let stored = Self::read_verified_stored(&dir, &canonical)?.ok_or_else(|| {
            SessionError::InvalidInput(format!(
                "refusing to delete directory '{canonical}' without valid Quire dictionary metadata"
            ))
        })?;
        let pair_verified = verify_owned_pair_bytes(&dir, &stored);
        let aff_path = dir.join(&stored.aff_file);
        let dic_path = dir.join(&stored.dic_file);
        let meta_path = dir.join("meta.json");

        // Unpublish `meta.json` first, then unlink owned generation files ONLY when their content
        // digest matched `meta.json` (never deleting an unrelated file named by corrupt metadata).
        if is_regular_non_symlink_file(&meta_path) {
            fs::remove_file(&meta_path).map_err(|e| {
                SessionError::InvalidInput(format!("failed to remove dictionary metadata: {e}"))
            })?;
        }
        if pair_verified {
            if is_regular_non_symlink_file(&aff_path) {
                let _ = fs::remove_file(&aff_path);
            }
            if is_regular_non_symlink_file(&dic_path) {
                let _ = fs::remove_file(&dic_path);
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
    fn unique_generation_files_prevent_overwriting_unowned_files_and_recover_empty_dirs() {
        let base = temp_dir("gen");
        let store = DictionaryStore::new(base.join("dictionaries"));

        // 1. Pre-existing non-Quire directory with personal `.aff`/`.dic` must be refused on install.
        let existing = base.join("dictionaries").join("en-us");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join("personal.dic"), b"mine").unwrap();
        fs::write(existing.join("source.aff"), b"mine").unwrap();
        assert!(
            store
                .install_pair(
                    "EN-US",
                    "English",
                    Some("en-US"),
                    None,
                    None,
                    b"SET UTF-8\n",
                    b"1\nhello\n"
                )
                .is_err()
        );
        assert!(existing.join("personal.dic").exists());
        assert!(existing.join("source.aff").exists());
        fs::remove_dir_all(&existing).unwrap();

        // 2. An empty leftover directory from a failed first install recovers cleanly on retry.
        fs::create_dir_all(&existing).unwrap();
        let (info1, _) = store
            .install_pair(
                "en-US",
                "English v1",
                Some("en-US"),
                Some("custom".into()),
                None,
                b"SET ISO8859-1\n",
                b"1\ncaf\xe9\n",
            )
            .unwrap();
        assert_eq!(info1.id, "en-us");
        assert_eq!(info1.encoding, "ISO8859-1");
        let reloaded1 = store.load("en-us").unwrap();
        assert_eq!(reloaded1.info, info1);
        assert!(reloaded1.check("café"));

        // Record generation A's filenames, replace with generation B, then place a personal copy
        // at generation A's old filename and reinstall A: exclusive create_new allocates a fresh
        // nonce so the restored personal copy is NEVER overwritten or deleted!
        let meta_a: StoredDictMeta =
            serde_json::from_slice(&fs::read(existing.join("meta.json")).unwrap()).unwrap();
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
        assert_ne!(info1.sha256, info2.sha256);

        let restored_personal = existing.join(&meta_a.dic_file);
        fs::write(&restored_personal, b"my personal edits").unwrap();
        store
            .install_pair(
                "en-US",
                "English v1 restored",
                Some("en-US"),
                Some("custom".into()),
                None,
                b"SET ISO8859-1\n",
                b"1\ncaf\xe9\n",
            )
            .unwrap();
        assert_eq!(
            fs::read(&restored_personal).unwrap(),
            b"my personal edits",
            "reinstalling A must never overwrite an unowned file at A's previous path"
        );

        // Tampering with the active owned .dic file fails integrity check on reload,
        // refuses reinstall without deleting the tampered file, and preserves it!
        let meta_active: StoredDictMeta =
            serde_json::from_slice(&fs::read(existing.join("meta.json")).unwrap()).unwrap();
        let active_dic = existing.join(&meta_active.dic_file);
        let orig_dic = fs::read(&active_dic).unwrap();
        fs::write(&active_dic, b"1\ntampered\n").unwrap();
        assert!(
            store.load("en-us").is_err(),
            "tampered dic must fail reload"
        );
        assert!(
            store
                .install_pair(
                    "en-US",
                    "Overwrite",
                    None,
                    None,
                    None,
                    b"SET UTF-8\n",
                    b"1\nhi\n"
                )
                .is_err(),
            "reinstall must refuse when existing stored files fail digest ownership verification"
        );
        assert_eq!(fs::read(&active_dic).unwrap(), b"1\ntampered\n");
        fs::write(&active_dic, orig_dic).unwrap();

        // Remove unlinks only owned files and leaves restored personal copy untouched.
        assert!(store.remove("EN-US").unwrap());
        assert_eq!(fs::read(&restored_personal).unwrap(), b"my personal edits");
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
