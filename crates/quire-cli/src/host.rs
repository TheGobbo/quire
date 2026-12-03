use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
            assets: AssetLibrary::new(paths.assets_dir()),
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
            assets: AssetLibrary::with_system_fonts(paths.assets_dir(), system_fonts),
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
}

/// Failure from a host-side store (`BookshelfStore`, `AssetLibrary`, `FileStore`) or filesystem
/// write. Distinguishes caller input/validation mistakes from genuine host I/O errors (disk full,
/// permissions, broken temp directories) so MCP maps them to `invalid_input` vs `io_error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostOpError {
    InvalidInput(String),
    Io(String),
}

impl HostOpError {
    pub fn invalid_input(msg: impl Into<String>) -> Self {
        Self::InvalidInput(msg.into())
    }

    pub fn io(msg: impl Into<String>) -> Self {
        Self::Io(msg.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidInput(m) | Self::Io(m) => m,
        }
    }

    #[cfg(test)]
    pub fn contains(&self, pat: &str) -> bool {
        self.message().contains(pat)
    }
}

impl std::fmt::Display for HostOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// LAN policy a host-persistent write declares when it asks [`HostPeer::allows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostWritePolicy {
    /// Under `--lan`, only the machine running the server may write (bookshelf, local asset
    /// library, compile limit).
    HostMachineUnderLan,
    /// Under `--lan`, no HTTP peer may write (custom theme CSS, HTTP shutdown).
    DisabledUnderLan,
}

/// Origin of an HTTP request as far as host-persistent state is concerned. The one gate for
/// writes that outlive a session: every such write passes its policy to [`Self::allows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostPeer {
    /// The server listens on a non-loopback address (`quire serve --lan`).
    pub lan_enabled: bool,
    /// The TCP peer is this machine. Taken from the socket address, never from a header.
    pub is_loopback: bool,
}

impl HostPeer {
    pub const fn allows(self, policy: HostWritePolicy) -> bool {
        if !self.is_loopback {
            return false;
        }
        if !self.lan_enabled {
            return true;
        }
        match policy {
            HostWritePolicy::HostMachineUnderLan => true,
            HostWritePolicy::DisabledUnderLan => false,
        }
    }

    /// Checks `policy` and names `action` in the refusal the client reads.
    pub fn require(self, policy: HostWritePolicy, action: &str) -> Result<(), String> {
        if self.allows(policy) {
            return Ok(());
        }
        if !self.lan_enabled {
            return Err(format!("{action} is restricted to the host machine."));
        }
        Err(match policy {
            HostWritePolicy::HostMachineUnderLan => {
                format!("{action} is restricted to the host machine in --lan mode.")
            }
            HostWritePolicy::DisabledUnderLan => format!("{action} is disabled in --lan mode"),
        })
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
