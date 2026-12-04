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
    Conflict(String),
    Io(String),
}

impl HostOpError {
    pub fn invalid_input(msg: impl Into<String>) -> Self {
        Self::InvalidInput(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::Conflict(msg.into())
    }

    pub fn io(msg: impl Into<String>) -> Self {
        Self::Io(msg.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidInput(m) | Self::Conflict(m) | Self::Io(m) => m,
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

/// Returns `true` when `segment`'s base stem (before the first `.`) is a Windows DOS reserved
/// device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0`..`COM9`, `LPT0`..`LPT9`, `COM¹`..`COM³`,
/// `LPT¹`..`LPT³`, `CONIN$`, `CONOUT$`). Windows treats these as device handles regardless of
/// case, trailing spaces, or extensions.
pub(crate) fn is_windows_reserved_name(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    if base.is_empty() {
        return false;
    }
    if base.eq_ignore_ascii_case("CON")
        || base.eq_ignore_ascii_case("PRN")
        || base.eq_ignore_ascii_case("AUX")
        || base.eq_ignore_ascii_case("NUL")
        || base.eq_ignore_ascii_case("CONIN$")
        || base.eq_ignore_ascii_case("CONOUT$")
    {
        return true;
    }
    // Iterate by `char` (never byte slicing) so 4-byte UTF-8 stems like "Noé" or "🎉" never panic.
    let mut chars = base.chars();
    if let (Some(c0), Some(c1), Some(c2), Some(c3), None) = (
        chars.next(),
        chars.next(),
        chars.next(),
        chars.next(),
        chars.next(),
    ) {
        let is_com = c0.eq_ignore_ascii_case(&'c')
            && c1.eq_ignore_ascii_case(&'o')
            && c2.eq_ignore_ascii_case(&'m');
        let is_lpt = c0.eq_ignore_ascii_case(&'l')
            && c1.eq_ignore_ascii_case(&'p')
            && c2.eq_ignore_ascii_case(&'t');
        if (is_com || is_lpt)
            && (c3.is_ascii_digit() || matches!(c3, '\u{00B9}' | '\u{00B2}' | '\u{00B3}'))
        {
            return true;
        }
    }
    false
}

/// Returns `true` when `segment` contains a character forbidden in POSIX or Windows filenames,
/// including `<`, `>`, `"`, `/`, `\`, `|`, `?`, `*`, `:`, or any Unicode control character.
pub(crate) fn has_windows_illegal_filename_char(segment: &str) -> bool {
    segment.chars().any(|c| {
        matches!(c, '<' | '>' | '"' | '/' | '\\' | '|' | '?' | '*' | ':') || c.is_control()
    })
}

/// Shared cross-OS path-segment validator for single directory/file components on POSIX and Windows.
/// Rejects empty names, leading/trailing whitespace, leading/trailing dots, leading `-` (unless
/// `allow_leading_dash`), `..`, path separators, Windows-illegal characters, control characters,
/// multi-component paths, and Windows DOS reserved device names.
pub(crate) fn validate_safe_path_segment(
    segment: &str,
    max_len: usize,
    allow_leading_dash: bool,
) -> bool {
    let trimmed = segment.trim();
    if trimmed.is_empty()
        || trimmed != segment
        || trimmed.len() > max_len
        || (!allow_leading_dash && trimmed.starts_with('-'))
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.contains("..")
        || has_windows_illegal_filename_char(trimmed)
        || is_windows_reserved_name(trimmed)
    {
        return false;
    }
    let mut comps = Path::new(trimmed).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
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
