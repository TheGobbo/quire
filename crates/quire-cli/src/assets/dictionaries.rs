//! Persistent Local Library storage for Hunspell spellcheck dictionaries
//! (`<data_root>/dictionaries/<id>/{meta.json,index.aff,index.dic}`).

use std::fs;
use std::path::PathBuf;

use quire_core::error::SessionError;
use quire_core::policy::{MAX_DICTIONARY_AFF_BYTES, MAX_DICTIONARY_DIC_BYTES};
use quire_core::spell::{
    DictionaryInfo, LoadedDictionary, admit_and_parse_dictionary,
    admit_and_parse_dictionary_archive, validate_dictionary_id,
};

use crate::host::{atomic_write, is_regular_non_symlink_file, lock_store};

/// Maximum metadata file size for one stored dictionary (`meta.json`).
const MAX_DICT_META_BYTES: usize = 64 * 1024;

/// Persistent Hunspell dictionary library backed by `<data_root>/dictionaries/`.
pub struct DictionaryStore {
    root: PathBuf,
}

impl DictionaryStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn lock_read(&self) -> Result<fs::File, SessionError> {
        lock_store(&self.root, "dictionaries", fs::File::lock_shared)
            .map_err(|e| SessionError::InvalidInput(format!("dictionary store lock failed: {e}")))
    }

    fn lock_write(&self) -> Result<fs::File, SessionError> {
        lock_store(&self.root, "dictionaries", fs::File::lock)
            .map_err(|e| SessionError::InvalidInput(format!("dictionary store lock failed: {e}")))
    }

    fn entry_dir(&self, id: &str) -> Result<PathBuf, SessionError> {
        let valid = validate_dictionary_id(id)?;
        Ok(self.root.join(valid))
    }

    fn is_real_dir(path: &std::path::Path) -> bool {
        fs::symlink_metadata(path)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false)
    }

    /// Lists all installed dictionaries sorted by display name then id.
    pub fn list(&self) -> Result<Vec<DictionaryInfo>, SessionError> {
        if !self.root.exists() {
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
            let meta_path = path.join("meta.json");
            let aff_path = path.join("index.aff");
            let dic_path = path.join("index.dic");
            if !is_regular_non_symlink_file(&meta_path)
                || !is_regular_non_symlink_file(&aff_path)
                || !is_regular_non_symlink_file(&dic_path)
            {
                continue;
            }
            let Ok(bytes) = fs::read(&meta_path) else {
                continue;
            };
            if bytes.len() > MAX_DICT_META_BYTES {
                continue;
            }
            if let Ok(info) = serde_json::from_slice::<DictionaryInfo>(&bytes)
                && validate_dictionary_id(&info.id).is_ok()
                && entry.file_name().to_str() == Some(info.id.as_str())
            {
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

    fn persist_normalized(
        &self,
        info: &DictionaryInfo,
        aff_utf8: &[u8],
        dic_utf8: &[u8],
    ) -> Result<(), SessionError> {
        let dir = self.entry_dir(&info.id)?;
        fs::create_dir_all(&self.root).map_err(|e| {
            SessionError::InvalidInput(format!("failed to create dictionaries directory: {e}"))
        })?;
        let _lock = self.lock_write()?;
        if dir.exists() && !Self::is_real_dir(&dir) {
            return Err(SessionError::InvalidInput(
                "dictionary folder path is not a regular directory".into(),
            ));
        }
        fs::create_dir_all(&dir).map_err(|e| {
            SessionError::InvalidInput(format!("failed to create dictionary folder: {e}"))
        })?;
        let meta_bytes = serde_json::to_vec_pretty(info)
            .map_err(|e| SessionError::InvalidInput(format!("failed to encode metadata: {e}")))?;
        atomic_write(&dir.join("index.aff"), aff_utf8)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save .aff: {e}")))?;
        atomic_write(&dir.join("index.dic"), dic_utf8)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save .dic: {e}")))?;
        atomic_write(&dir.join("meta.json"), &meta_bytes)
            .map_err(|e| SessionError::InvalidInput(format!("failed to save metadata: {e}")))?;
        Ok(())
    }

    /// Reads an installed dictionary's metadata without parsing its word table.
    pub fn read_meta(&self, id: &str) -> Result<Option<DictionaryInfo>, SessionError> {
        let dir = self.entry_dir(id)?;
        if !self.root.exists() {
            return Ok(None);
        }
        let _lock = self.lock_read()?;
        if !Self::is_real_dir(&dir) {
            return Ok(None);
        }
        let meta_path = dir.join("meta.json");
        if !is_regular_non_symlink_file(&meta_path) {
            return Ok(None);
        }
        let bytes = fs::read(&meta_path).map_err(|e| {
            SessionError::InvalidInput(format!("failed to read dictionary meta: {e}"))
        })?;
        if bytes.len() > MAX_DICT_META_BYTES {
            return Err(SessionError::InvalidInput(
                "stored dictionary metadata is oversized".into(),
            ));
        }
        let info: DictionaryInfo = serde_json::from_slice(&bytes)
            .map_err(|e| SessionError::InvalidInput(format!("corrupt dictionary metadata: {e}")))?;
        Ok(Some(info))
    }

    /// Loads and parses an installed dictionary by ID.
    pub fn load(&self, id: &str) -> Result<LoadedDictionary, SessionError> {
        let dir = self.entry_dir(id)?;
        if !self.root.exists() {
            return Err(SessionError::AssetNotFound(format!("dictionary {id}")));
        }
        let _lock = self.lock_read()?;
        let meta_path = dir.join("meta.json");
        let aff_path = dir.join("index.aff");
        let dic_path = dir.join("index.dic");
        if !Self::is_real_dir(&dir)
            || !is_regular_non_symlink_file(&meta_path)
            || !is_regular_non_symlink_file(&aff_path)
            || !is_regular_non_symlink_file(&dic_path)
        {
            return Err(SessionError::AssetNotFound(format!("dictionary {id}")));
        }
        let meta_bytes = fs::read(&meta_path).map_err(|e| {
            SessionError::InvalidInput(format!("failed to read dictionary meta: {e}"))
        })?;
        if meta_bytes.len() > MAX_DICT_META_BYTES {
            return Err(SessionError::InvalidInput(
                "stored dictionary metadata is oversized".into(),
            ));
        }
        let info: DictionaryInfo = serde_json::from_slice(&meta_bytes)
            .map_err(|e| SessionError::InvalidInput(format!("corrupt dictionary metadata: {e}")))?;
        let aff_bytes = fs::read(&aff_path)
            .map_err(|e| SessionError::InvalidInput(format!("failed to read .aff: {e}")))?;
        let dic_bytes = fs::read(&dic_path)
            .map_err(|e| SessionError::InvalidInput(format!("failed to read .dic: {e}")))?;
        if aff_bytes.len() > MAX_DICTIONARY_AFF_BYTES || dic_bytes.len() > MAX_DICTIONARY_DIC_BYTES
        {
            return Err(SessionError::InvalidInput(
                "stored dictionary files exceed safety limits".into(),
            ));
        }
        let (loaded, _) = admit_and_parse_dictionary(
            &aff_bytes,
            &dic_bytes,
            &info.id,
            &info.name,
            info.language.as_deref(),
            info.source,
            info.license,
        )?;
        Ok(loaded)
    }

    /// Removes an installed dictionary by ID.
    pub fn remove(&self, id: &str) -> Result<bool, SessionError> {
        let dir = self.entry_dir(id)?;
        if !self.root.exists() || !Self::is_real_dir(&dir) {
            return Ok(false);
        }
        let _lock = self.lock_write()?;
        if !Self::is_real_dir(&dir) {
            return Ok(false);
        }
        fs::remove_dir_all(&dir)
            .map_err(|e| SessionError::InvalidInput(format!("failed to remove dictionary: {e}")))?;
        Ok(true)
    }
}
