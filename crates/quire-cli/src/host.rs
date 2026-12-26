use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use quire_core::error::{ErrorCode, StructuredError};
use quire_core::library_rules::LibraryRuleError;
use quire_core::typeset::FontAdmissionErrorCode;
#[cfg(test)]
use quire_core::typeset::FontRegistry;

use crate::assets::{AssetLibrary, DictionaryStore, ThemeCssStore};
use crate::bookshelf::BookshelfStore;

static ATOMIC_WRITE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Resolved Quire host data directories (`bookshelf/`, `assets/`, `theme.css`).
#[derive(Debug, Clone)]
pub struct AppPaths {
    data_root: PathBuf,
}

impl AppPaths {
    /// Resolves the base Quire user data directory from environment variables:
    /// `$QUIRE_DATA_DIR`, `$XDG_DATA_HOME/quire`, Windows `%LOCALAPPDATA%\quire` /
    /// `%APPDATA%\quire`, or `$HOME/.local/share/quire`.
    pub fn from_env() -> Self {
        Self {
            data_root: resolve_data_root_from_env(),
        }
    }

    #[cfg(test)]
    pub fn with_root(data_root: PathBuf) -> Self {
        Self { data_root }
    }

    pub fn bookshelf_dir(&self) -> PathBuf {
        self.data_root.join("bookshelf")
    }

    pub fn assets_dir(&self) -> PathBuf {
        self.data_root.join("assets")
    }

    pub fn dictionaries_dir(&self) -> PathBuf {
        self.data_root.join("dictionaries")
    }

    pub fn theme_css_path(&self) -> PathBuf {
        self.data_root.join("theme.css")
    }

    pub fn font_quarantine_path(&self) -> PathBuf {
        self.data_root.join("font-quarantine.json")
    }
}

/// Injectable host-side services shared across all sessions in a `quire serve` process
/// (or owned by a single `quire mcp` stdio process). Eliminates ambient global filesystem
/// access and test-only path override hooks.
pub struct HostServices {
    bookshelf: BookshelfStore,
    assets: AssetLibrary,
    dictionaries: DictionaryStore,
    theme_css: ThemeCssStore,
}

impl HostServices {
    pub fn from_env() -> Self {
        Self::from_paths(&AppPaths::from_env())
    }

    pub fn from_paths(paths: &AppPaths) -> Self {
        Self {
            bookshelf: BookshelfStore::new(paths.bookshelf_dir()),
            assets: AssetLibrary::with_host_system_fonts(
                paths.assets_dir(),
                paths.font_quarantine_path(),
            ),
            dictionaries: DictionaryStore::new(paths.dictionaries_dir()),
            theme_css: ThemeCssStore::new(paths.theme_css_path()),
        }
    }

    #[cfg(test)]
    pub fn with_data_root(root: PathBuf) -> Self {
        Self::from_paths(&AppPaths::with_root(root))
    }

    #[cfg(test)]
    pub fn with_data_root_and_fonts(root: PathBuf, system_fonts: Arc<FontRegistry>) -> Self {
        let paths = AppPaths::with_root(root);
        Self {
            bookshelf: BookshelfStore::new(paths.bookshelf_dir()),
            assets: AssetLibrary::with_quarantine_path(
                paths.assets_dir(),
                system_fonts,
                paths.font_quarantine_path(),
            ),
            dictionaries: DictionaryStore::new(paths.dictionaries_dir()),
            theme_css: ThemeCssStore::new(paths.theme_css_path()),
        }
    }

    pub fn bookshelf(&self) -> &BookshelfStore {
        &self.bookshelf
    }

    pub fn assets(&self) -> &AssetLibrary {
        &self.assets
    }

    pub fn dictionaries(&self) -> &DictionaryStore {
        &self.dictionaries
    }

    pub fn theme_css(&self) -> &ThemeCssStore {
        &self.theme_css
    }

    pub fn abandon_font_quarantine_on_shutdown(&self) {
        self.assets.abandon_font_quarantine_on_shutdown();
    }
}

/// Failure from a host-side store (`BookshelfStore`, `AssetLibrary`, `FileStore`) or filesystem
/// write. Distinguishes caller input/validation mistakes from genuine host I/O errors (disk full,
/// permissions, broken temp directories) so MCP maps them to `invalid_input` vs `io_error`.
#[derive(Debug, Clone, PartialEq)]
pub enum HostOpError {
    InvalidInput(String),
    FontAdmission {
        message: String,
        admission_code: FontAdmissionErrorCode,
    },
    /// A core session failure, kept structured so adapters forward its typed details.
    Session(Box<StructuredError>),
    BookshelfChanged,
    AssetLibraryChanged,
    Conflict(String),
    Io(String),
    RecoveryRequired(String),
    /// A shared budget is full of entries that belong to someone else; retrying later can work.
    Busy(String),
}

impl HostOpError {
    pub fn invalid_input(msg: impl Into<String>) -> Self {
        Self::InvalidInput(msg.into())
    }

    pub fn from_session(err: quire_core::error::SessionError) -> Self {
        Self::Session(Box::new(err.to_structured()))
    }

    pub fn io(msg: impl Into<String>) -> Self {
        Self::Io(msg.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidInput(m)
            | Self::Conflict(m)
            | Self::Io(m)
            | Self::RecoveryRequired(m)
            | Self::Busy(m) => m,
            Self::FontAdmission { message, .. } => message,
            Self::Session(se) => &se.message,
            Self::AssetLibraryChanged => {
                "This asset changed. List local assets again before retrying."
            }
            Self::BookshelfChanged => {
                "This book changed or was deleted. Refresh the bookshelf. Save open edits to a .quire file before reopening."
            }
        }
    }

    #[cfg(test)]
    pub fn contains(&self, pat: &str) -> bool {
        self.message().contains(pat)
    }
}

impl From<LibraryRuleError> for HostOpError {
    fn from(err: LibraryRuleError) -> Self {
        if let Some(rejection) = err.rejection() {
            return Self::from_session(rejection);
        }
        match (err.code, err.font_admission_code) {
            (ErrorCode::AssetExists, _) => Self::Conflict(err.message),
            (_, Some(admission_code)) => Self::FontAdmission {
                message: err.message,
                admission_code,
            },
            _ => Self::InvalidInput(err.message),
        }
    }
}

impl std::fmt::Display for HostOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// Returns `true` only for regular files (explicitly rejecting symlinks so Quire never follows
/// symlinks outside its data directory).
pub(crate) fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

/// A fresh handle to a stable file coordinates independent serve and stdio
/// processes across replacement or deletion of the files being protected.
pub(crate) fn lock_store(
    root: &Path,
    name: &str,
    acquire: fn(&File) -> std::io::Result<()>,
) -> Result<File, HostOpError> {
    let path = root.join(format!(".{name}.lock"));
    let lock_error = |e| HostOpError::io(format!("lock {name}: {e}"));
    fs::create_dir_all(root).map_err(lock_error)?;
    if let Ok(meta) = fs::symlink_metadata(&path)
        && !meta.file_type().is_file()
    {
        return Err(HostOpError::io(format!("invalid {name} lock file")));
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .or_else(|_| File::open(&path))
        .map_err(lock_error)?;
    acquire(&file).map_err(lock_error)?;
    Ok(file)
}

/// A complete sibling file ready for a single rename. Preparing the larger files
/// first keeps failed allocations from replacing any published book.
pub(crate) struct PendingFile {
    path: PathBuf,
    target: PathBuf,
}

impl PendingFile {
    fn prepare(
        target: &Path,
        kind: &str,
        fill: impl FnOnce(&mut File) -> std::io::Result<()>,
    ) -> Result<Self, HostOpError> {
        let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("quire-file");
        let path = target.with_file_name(format!(".{name}.{kind}-{}-{seq}", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| HostOpError::io(format!("create temporary file: {e}")))?;
        let pending = Self {
            path,
            target: target.to_path_buf(),
        };
        // Delayed write errors must surface before rename replaces the last good file.
        let result = fill(&mut file).and_then(|()| file.sync_data());
        drop(file);
        result.map_err(|e| HostOpError::io(format!("write temporary file: {e}")))?;
        Ok(pending)
    }

    pub(crate) fn write(target: &Path, bytes: &[u8]) -> Result<Self, HostOpError> {
        Self::prepare(target, "tmp", |file| file.write_all(bytes))
    }

    /// Links `source` into a sibling staging path for `target` in O(1) time and zero extra disk
    /// bytes (safe because Quire never mutates published `.quire` files in place), falling back
    /// transparently to streaming [`Self::copy_as`] on filesystems that disallow hard links.
    pub(crate) fn link_or_copy(source: &Path, target: &Path) -> Result<Self, HostOpError> {
        let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("quire-file");
        let path = target.with_file_name(format!(".{name}.tmp-{}-{seq}", std::process::id()));
        match fs::hard_link(source, &path) {
            Ok(()) => Ok(Self {
                path,
                target: target.to_path_buf(),
            }),
            Err(_) => Self::copy_as(source, target, "tmp"),
        }
    }

    /// Variant of [`Self::link_or_copy`] for an already-open, exclusively locked staging handle so
    /// the staging lock stays held across commit on both Unix and Windows (where opening a second
    /// handle for fallback copying would fail with a sharing/lock violation).
    pub(crate) fn link_or_copy_from_file(
        source: &Path,
        source_file: &mut File,
        target: &Path,
    ) -> Result<Self, HostOpError> {
        let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("quire-file");
        let path = target.with_file_name(format!(".{name}.tmp-{}-{seq}", std::process::id()));
        match fs::hard_link(source, &path) {
            Ok(()) => Ok(Self {
                path,
                target: target.to_path_buf(),
            }),
            Err(_) => {
                use std::io::{Seek, SeekFrom};
                Self::prepare(target, "tmp", |dst| {
                    source_file.seek(SeekFrom::Start(0))?;
                    std::io::copy(source_file, dst).map(|_| ())
                })
            }
        }
    }

    fn copy_as(source: &Path, target: &Path, kind: &str) -> Result<Self, HostOpError> {
        let mut reader =
            File::open(source).map_err(|e| HostOpError::io(format!("open source file: {e}")))?;
        Self::prepare(target, kind, |file| {
            std::io::copy(&mut reader, file).map(|_| ())
        })
    }

    pub(crate) fn commit(mut self) -> Result<(), HostOpError> {
        fs::rename(&self.path, &self.target)
            .map_err(|e| HostOpError::io(format!("commit file: {e}")))?;
        self.path.clear();
        Ok(())
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Unused rollback copies are disposable. Once a restore is attempted the
/// copy may be the only good version left, even if the rename fails.
pub(crate) struct BackupFile(PendingFile);

impl BackupFile {
    pub(crate) fn prepare(target: &Path) -> Result<Self, HostOpError> {
        PendingFile::copy_as(target, target, "backup").map(Self)
    }

    pub(crate) fn restore(mut self) -> Result<(), HostOpError> {
        let backup = std::mem::take(&mut self.0.path);
        fs::rename(&backup, &self.0.target).map_err(|err| {
            if !is_regular_non_symlink_file(&backup) {
                return HostOpError::io(format!("Restore failed. Cannot verify the backup. {err}"));
            }
            let name = backup.file_name().unwrap_or_default().to_string_lossy();
            HostOpError::RecoveryRequired(format!(
                "Restore failed. Preserve the hidden backup {name} in the same folder. {err}"
            ))
        })
    }
}

pub(crate) fn atomic_write(dst: &Path, bytes: &[u8]) -> Result<(), HostOpError> {
    PendingFile::write(dst, bytes)?.commit()
}

fn resolve_data_root_from_env() -> PathBuf {
    if let Ok(dir) = env::var("QUIRE_DATA_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("quire");
    }
    #[cfg(windows)]
    {
        if let Ok(local) = env::var("LOCALAPPDATA")
            && !local.is_empty()
        {
            return PathBuf::from(local).join("quire");
        }
        if let Ok(roaming) = env::var("APPDATA")
            && !roaming.is_empty()
        {
            return PathBuf::from(roaming).join("quire");
        }
        if let Ok(profile) = env::var("USERPROFILE")
            && !profile.is_empty()
        {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Local")
                .join("quire");
        }
    }
    if let Ok(home) = env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("quire");
    }
    PathBuf::from(".quire-data")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_publication_cleans_new_writes_and_only_reports_backups_that_survive() {
        let dir = env::temp_dir().join(format!("quire-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for name in ["Book.ttf", "meta.json"] {
            let path = dir.join(name);
            fs::write(&path, b"original").unwrap();
            drop(BackupFile::prepare(&path).unwrap());
            let missing = BackupFile::prepare(&path).unwrap();
            fs::remove_file(&missing.0.path).unwrap();
            assert!(matches!(missing.restore(), Err(HostOpError::Io(_))));
            let backup = BackupFile::prepare(&path).unwrap();
            let saved = backup.0.path.clone();
            let fresh = PendingFile::write(&path, b"replacement").unwrap();
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            assert!(matches!(fresh.commit(), Err(HostOpError::Io(_))));
            let error = backup.restore().unwrap_err();
            assert!(matches!(error, HostOpError::RecoveryRequired(_)));
            assert!(error.contains(saved.file_name().unwrap().to_str().unwrap()));
            assert!(!error.contains(dir.to_str().unwrap()));
            assert_eq!(fs::read(&saved).unwrap(), b"original");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
            fs::remove_dir(&path).unwrap();
            fs::remove_file(saved).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
