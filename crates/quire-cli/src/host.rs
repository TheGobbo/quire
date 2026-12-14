use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use quire_core::error::{ErrorCode, StructuredError};
use quire_core::library_rules::LibraryRuleError;
use quire_core::typeset::FontAdmissionErrorCode;
#[cfg(test)]
use quire_core::typeset::FontRegistry;

use crate::assets::{AssetLibrary, ThemeCssStore};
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
            theme_css: ThemeCssStore::new(paths.theme_css_path()),
        }
    }

    pub fn bookshelf(&self) -> &BookshelfStore {
        &self.bookshelf
    }

    pub fn assets(&self) -> &AssetLibrary {
        &self.assets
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
    Conflict(String),
    Io(String),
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
            Self::InvalidInput(m) | Self::Conflict(m) | Self::Io(m) => m,
            Self::FontAdmission { message, .. } => message,
            Self::Session(se) => &se.message,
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

/// Atomically writes `bytes` to `dst` via an exclusive sibling PID+sequence temp file and rename,
/// removing the temp file if writing or renaming fails.
pub(crate) fn atomic_write(dst: &Path, bytes: &[u8]) -> Result<(), HostOpError> {
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("quire-file");
    let tmp = dst.with_file_name(format!(".{fname}.tmp-{}-{seq}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| HostOpError::io(format!("create temporary file: {e}")))?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(HostOpError::io(format!("write temporary file: {e}")));
    }
    drop(file);
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        HostOpError::io(format!("commit file: {e}"))
    })
}

/// Atomically copies `src` to `dst` in bounded 64 KiB chunks via an exclusive sibling temp file
/// and rename so large archive checkpoints never require loading the source file into RAM.
pub(crate) fn atomic_copy_file(src: &Path, dst: &Path) -> Result<(), HostOpError> {
    let mut reader =
        File::open(src).map_err(|e| HostOpError::io(format!("open source file: {e}")))?;
    let seq = ATOMIC_WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("quire-file");
    let tmp = dst.with_file_name(format!(".{fname}.tmp-{}-{seq}", std::process::id()));
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| HostOpError::io(format!("create temporary file: {e}")))?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = writer.write_all(&buf[..n]) {
                    drop(writer);
                    let _ = fs::remove_file(&tmp);
                    return Err(HostOpError::io(format!("write temporary file: {e}")));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                drop(writer);
                let _ = fs::remove_file(&tmp);
                return Err(HostOpError::io(format!("read source file: {e}")));
            }
        }
    }
    drop(writer);
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        HostOpError::io(format!("commit file: {e}"))
    })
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
