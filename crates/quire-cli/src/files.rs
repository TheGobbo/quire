use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::host::HostOpError;

/// Maximum size of a single stored upload/download artifact (272 MiB; accommodates full
/// 256 MiB `.quire` project archives and `export_book_assets_zip` bundles plus ZIP framing).
pub const MAX_FILE_BYTES: usize = 272 * 1024 * 1024;
/// Maximum number of stored temporary artifacts before oldest entries are evicted.
pub const MAX_STORED_FILES: usize = 256;
/// Maximum aggregate bytes kept on disk in the temporary store (768 MiB).
pub const MAX_STORE_TOTAL_BYTES: usize = 768 * 1024 * 1024;
/// Maximum aggregate temporary store bytes (committed + in-flight) usable by non-loopback LAN
/// peers (320 MiB), reserving at least 448 MiB of guaranteed headroom for the host machine.
pub const LAN_MAX_STORE_TOTAL_BYTES: usize = 320 * 1024 * 1024;
/// Maximum lifetime of an uploaded or downloadable temp artifact before eviction (1 hour).
pub const MAX_FILE_AGE: Duration = Duration::from_secs(60 * 60);
const MAX_SAFE_FILENAME_LEN: usize = 80;

struct StoreInner {
    entries: HashMap<String, StoredFile>,
    order: VecDeque<String>,
    total_bytes: usize,
    lan_total_bytes: usize,
    inflight_bytes: usize,
    lan_inflight_bytes: usize,
}

/// Disk-backed temporary file store for HTTP uploads (`POST /api/upload`)
/// and downloadable artifacts (`GET /api/files/<token>`).
/// Uses OS CSPRNG 128-bit hex capability tokens, `0700` temp directories,
/// and bounded disk/TTL budgets with isolated LAN share limits.
pub struct FileStore {
    root: PathBuf,
    max_files: usize,
    max_total_bytes: usize,
    lan_max_total_bytes: usize,
    inner: Mutex<StoreInner>,
}

#[derive(Clone)]
pub struct StoredFile {
    pub session_id: String,
    pub filename: String,
    pub content_type: String,
    pub path: PathBuf,
    pub size: usize,
    is_loopback: bool,
    created_at: Instant,
}

#[derive(Debug)]
pub enum StreamStoreError<E> {
    Host(HostOpError),
    Busy(String),
    Source(E),
}

impl FileStore {
    pub fn new() -> Result<Self, String> {
        Self::with_peer_limits(
            MAX_STORED_FILES,
            MAX_STORE_TOTAL_BYTES,
            LAN_MAX_STORE_TOTAL_BYTES,
        )
    }

    #[cfg(test)]
    fn with_limits(max_files: usize, max_total_bytes: usize) -> Result<Self, String> {
        Self::with_peer_limits(max_files, max_total_bytes, max_total_bytes / 2)
    }

    fn with_peer_limits(
        max_files: usize,
        max_total_bytes: usize,
        lan_max_total_bytes: usize,
    ) -> Result<Self, String> {
        prune_stale_temp_dirs();
        let nonce = generate_opaque_token()?;
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        create_private_dir(&root)?;
        Ok(Self {
            root,
            max_files,
            max_total_bytes,
            lan_max_total_bytes: lan_max_total_bytes.min(max_total_bytes),
            inner: Mutex::new(StoreInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
                total_bytes: 0,
                lan_total_bytes: 0,
                inflight_bytes: 0,
                lan_inflight_bytes: 0,
            }),
        })
    }

    /// Returns the backing temporary directory path (used for verification and cleanup).
    #[cfg(test)]
    pub(crate) fn root_dir(&self) -> &Path {
        &self.root
    }

    /// Returns bytes currently reserved by in-flight streaming uploads (used by tests to
    /// synchronize deterministically without sleep-based races).
    #[cfg(test)]
    pub(crate) fn inflight_bytes(&self) -> usize {
        self.inner.lock().map(|g| g.inflight_bytes).unwrap_or(0)
    }

    /// Removes the backing temporary directory immediately (safe to call on shutdown before drop).
    pub fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }

    pub fn put(
        &self,
        session_id: &str,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<(String, StoredFile), HostOpError> {
        self.put_at(session_id, filename, content_type, bytes, Instant::now())
    }

    /// Streams an upload directly into a private temporary file on disk without buffering the
    /// full payload in memory, reserving `declared_len` against the store's disk budget upfront.
    /// Checks admission before evicting any live artifact, isolates non-loopback streamed upload
    /// reservations to `lan_max_total_bytes` so LAN uploads cannot starve loopback uploads or
    /// evict host artifacts during reservation, and removes the partial file on error, unexpected
    /// byte count, or panic.
    pub fn put_from_writer<E>(
        &self,
        session_id: &str,
        filename: &str,
        content_type: &str,
        declared_len: usize,
        is_loopback: bool,
        write_fn: impl FnOnce(&mut fs::File) -> Result<usize, E>,
    ) -> Result<(String, StoredFile), StreamStoreError<E>> {
        if declared_len > MAX_FILE_BYTES {
            return Err(StreamStoreError::Host(HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({} bytes)",
                MAX_FILE_BYTES
            ))));
        }

        // Check admission BEFORE evicting any live artifact so a refused upload never wipes
        // committed tokens, and isolate LAN peers to `lan_max_total_bytes` without touching
        // loopback entries.
        let mut evicted_paths = Vec::new();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| StreamStoreError::Host(HostOpError::io("file store lock poisoned")))?;
            let now = Instant::now();
            evict_expired(&mut inner, now, &mut evicted_paths);

            let can_admit = if is_loopback {
                inner.inflight_bytes.saturating_add(declared_len) <= self.max_total_bytes
            } else {
                let loopback_committed = inner.total_bytes.saturating_sub(inner.lan_total_bytes);
                inner.lan_inflight_bytes.saturating_add(declared_len) <= self.lan_max_total_bytes
                    && loopback_committed
                        .saturating_add(inner.inflight_bytes)
                        .saturating_add(declared_len)
                        <= self.max_total_bytes
            };
            if !can_admit {
                drop(inner);
                for path in &evicted_paths {
                    let _ = fs::remove_file(path);
                }
                return Err(StreamStoreError::Busy(
                    "server busy: temporary upload storage budget is full; retry shortly".into(),
                ));
            }

            if is_loopback {
                while inner
                    .total_bytes
                    .saturating_add(inner.inflight_bytes)
                    .saturating_add(declared_len)
                    > self.max_total_bytes
                {
                    let Some(victim_idx) = select_eviction_victim(&inner, session_id, true) else {
                        break;
                    };
                    if let Some(victim_tok) = inner.order.remove(victim_idx)
                        && let Some(removed) = inner.entries.remove(&victim_tok)
                    {
                        subtract_entry_bytes(&mut inner, &removed);
                        evicted_paths.push(removed.path);
                    }
                }
            } else {
                while inner
                    .lan_total_bytes
                    .saturating_add(inner.lan_inflight_bytes)
                    .saturating_add(declared_len)
                    > self.lan_max_total_bytes
                    || inner
                        .total_bytes
                        .saturating_add(inner.inflight_bytes)
                        .saturating_add(declared_len)
                        > self.max_total_bytes
                {
                    let Some(victim_idx) = select_eviction_victim(&inner, session_id, false) else {
                        break;
                    };
                    if let Some(victim_tok) = inner.order.remove(victim_idx)
                        && let Some(removed) = inner.entries.remove(&victim_tok)
                    {
                        subtract_entry_bytes(&mut inner, &removed);
                        evicted_paths.push(removed.path);
                    }
                }
            }
            inner.inflight_bytes = inner.inflight_bytes.saturating_add(declared_len);
            if !is_loopback {
                inner.lan_inflight_bytes = inner.lan_inflight_bytes.saturating_add(declared_len);
            }
        }
        for path in &evicted_paths {
            let _ = fs::remove_file(path);
        }

        struct InflightGuard<'a> {
            store: &'a FileStore,
            bytes: usize,
            is_loopback: bool,
        }
        impl Drop for InflightGuard<'_> {
            fn drop(&mut self) {
                if self.bytes > 0
                    && let Ok(mut inner) = self.store.inner.lock()
                {
                    inner.inflight_bytes = inner.inflight_bytes.saturating_sub(self.bytes);
                    if !self.is_loopback {
                        inner.lan_inflight_bytes =
                            inner.lan_inflight_bytes.saturating_sub(self.bytes);
                    }
                }
            }
        }
        let mut inflight_guard = InflightGuard {
            store: self,
            bytes: declared_len,
            is_loopback,
        };

        struct TempFileGuard {
            path: Option<PathBuf>,
        }
        impl Drop for TempFileGuard {
            fn drop(&mut self) {
                if let Some(path) = self.path.take() {
                    let _ = fs::remove_file(path);
                }
            }
        }

        let safe_name = sanitize_filename(filename);
        let token = generate_opaque_token()
            .map_err(HostOpError::io)
            .map_err(StreamStoreError::Host)?;
        let disk_path = self.root.join(&token);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&disk_path)
            .map_err(|e| {
                StreamStoreError::Host(HostOpError::io(format!("create temp file: {e}")))
            })?;
        let mut temp_guard = TempFileGuard {
            path: Some(disk_path.clone()),
        };
        let written = match write_fn(&mut file) {
            Ok(n) => n,
            Err(err) => {
                drop(file);
                return Err(StreamStoreError::Source(err));
            }
        };
        drop(file);
        if written != declared_len || written > MAX_FILE_BYTES {
            return Err(StreamStoreError::Host(HostOpError::invalid_input(format!(
                "upload byte count ({written}) did not match declared size ({declared_len})"
            ))));
        }

        // Convert the in-flight reservation into committed store bytes atomically inside commit.
        let reserved = inflight_guard.bytes;
        inflight_guard.bytes = 0;
        let res = self
            .commit_stored_file_with_inflight(
                token,
                StoredFile {
                    session_id: session_id.to_string(),
                    filename: safe_name,
                    content_type: content_type.to_string(),
                    path: disk_path,
                    size: written,
                    is_loopback,
                    created_at: Instant::now(),
                },
                reserved,
            )
            .map_err(StreamStoreError::Host);
        if res.is_ok() {
            temp_guard.path = None;
        }
        res
    }

    /// Removes one stored artifact by token (for example if its session expired mid-upload).
    pub fn remove_token(&self, token: &str) {
        let removed_path = if let Ok(mut inner) = self.inner.lock() {
            if let Some(removed) = inner.entries.remove(token) {
                subtract_entry_bytes(&mut inner, &removed);
                inner.order.retain(|tok| tok != token);
                Some(removed.path)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(path) = removed_path {
            let _ = fs::remove_file(path);
        }
    }

    fn put_at(
        &self,
        session_id: &str,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
        now: Instant,
    ) -> Result<(String, StoredFile), HostOpError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({} bytes)",
                MAX_FILE_BYTES
            )));
        }

        let safe_name = sanitize_filename(filename);
        let token = generate_opaque_token().map_err(HostOpError::io)?;
        let disk_path = self.root.join(&token);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&disk_path)
            .map_err(|e| HostOpError::io(format!("create temp file: {e}")))?;
        if let Err(e) = file.write_all(bytes) {
            drop(file);
            let _ = fs::remove_file(&disk_path);
            return Err(HostOpError::io(format!("store file: {e}")));
        }

        self.commit_stored_file(
            token,
            StoredFile {
                session_id: session_id.to_string(),
                filename: safe_name,
                content_type: content_type.to_string(),
                path: disk_path,
                size: bytes.len(),
                is_loopback: true,
                created_at: now,
            },
        )
    }

    fn commit_stored_file(
        &self,
        token: String,
        entry: StoredFile,
    ) -> Result<(String, StoredFile), HostOpError> {
        self.commit_stored_file_with_inflight(token, entry, 0)
    }

    fn commit_stored_file_with_inflight(
        &self,
        token: String,
        entry: StoredFile,
        inflight_reserved: usize,
    ) -> Result<(String, StoredFile), HostOpError> {
        let now = entry.created_at;
        let session_id = entry.session_id.as_str();
        let is_loopback = entry.is_loopback;
        let mut removed_paths = Vec::new();
        {
            let mut inner = match self.inner.lock() {
                Ok(guard) => guard,
                Err(_) => {
                    let _ = fs::remove_file(&entry.path);
                    return Err(HostOpError::io("file store lock poisoned"));
                }
            };
            inner.inflight_bytes = inner.inflight_bytes.saturating_sub(inflight_reserved);
            if !is_loopback {
                inner.lan_inflight_bytes =
                    inner.lan_inflight_bytes.saturating_sub(inflight_reserved);
            }
            evict_expired(&mut inner, now, &mut removed_paths);
            while inner.entries.len() >= self.max_files
                || inner
                    .total_bytes
                    .saturating_add(inner.inflight_bytes)
                    .saturating_add(entry.size)
                    > self.max_total_bytes
                || (!is_loopback
                    && inner
                        .lan_total_bytes
                        .saturating_add(inner.lan_inflight_bytes)
                        .saturating_add(entry.size)
                        > self.lan_max_total_bytes)
            {
                let Some(victim_idx) = select_eviction_victim(&inner, session_id, is_loopback)
                else {
                    break;
                };
                if let Some(victim_tok) = inner.order.remove(victim_idx)
                    && let Some(removed) = inner.entries.remove(&victim_tok)
                {
                    subtract_entry_bytes(&mut inner, &removed);
                    removed_paths.push(removed.path);
                }
            }
            inner.total_bytes = inner.total_bytes.saturating_add(entry.size);
            if !is_loopback {
                inner.lan_total_bytes = inner.lan_total_bytes.saturating_add(entry.size);
            }
            inner.order.push_back(token.clone());
            inner.entries.insert(token.clone(), entry.clone());
        }
        for path in &removed_paths {
            let _ = fs::remove_file(path);
        }
        Ok((token, entry))
    }

    pub fn get_for_session(&self, token: &str, session_id: &str) -> Option<StoredFile> {
        self.get_for_session_at(token, session_id, Instant::now())
    }

    fn get_for_session_at(
        &self,
        token: &str,
        session_id: &str,
        now: Instant,
    ) -> Option<StoredFile> {
        let mut removed_paths = Vec::new();
        let found = {
            let mut inner = self.inner.lock().ok()?;
            evict_expired(&mut inner, now, &mut removed_paths);
            inner
                .entries
                .get(token)
                .filter(|e| e.session_id == session_id)
                .cloned()
        };
        for path in &removed_paths {
            let _ = fs::remove_file(path);
        }
        found
    }

    /// Refreshes a token's TTL and moves it to the back of the eviction queue when it still exists
    /// for `session_id`. Returns `true` if the token is live for that session and was refreshed.
    pub fn touch_for_session(&self, token: &str, session_id: &str) -> bool {
        let now = Instant::now();
        let mut removed_paths = Vec::new();
        let ok = {
            if let Ok(mut inner) = self.inner.lock() {
                evict_expired(&mut inner, now, &mut removed_paths);
                if let Some(entry) = inner.entries.get_mut(token) {
                    if entry.session_id != session_id {
                        false
                    } else if !entry.path.is_file() {
                        if let Some(removed) = inner.entries.remove(token) {
                            subtract_entry_bytes(&mut inner, &removed);
                        }
                        inner.order.retain(|t| t != token);
                        false
                    } else {
                        entry.created_at = now;
                        inner.order.retain(|t| t != token);
                        inner.order.push_back(token.to_string());
                        true
                    }
                } else {
                    false
                }
            } else {
                false
            }
        };
        for path in &removed_paths {
            let _ = fs::remove_file(path);
        }
        ok
    }

    pub fn read_bytes_for_session(
        &self,
        token: &str,
        session_id: &str,
    ) -> Result<(StoredFile, Vec<u8>), HostOpError> {
        let entry = self.get_for_session(token, session_id).ok_or_else(|| {
            HostOpError::invalid_input("unknown or expired upload_id / file token")
        })?;
        let bytes =
            fs::read(&entry.path).map_err(|e| HostOpError::io(format!("read stored file: {e}")))?;
        Ok((entry, bytes))
    }

    /// Revokes every upload and download token owned by `session_id` and removes its backing files.
    pub fn revoke_session(&self, session_id: &str) -> usize {
        let paths = {
            let Ok(mut guard) = self.inner.lock() else {
                return 0;
            };
            let StoreInner {
                entries,
                order,
                total_bytes,
                lan_total_bytes,
                inflight_bytes: _,
                lan_inflight_bytes: _,
            } = &mut *guard;
            let mut removed_paths = Vec::new();
            entries.retain(|_, entry| {
                if entry.session_id == session_id {
                    *total_bytes = total_bytes.saturating_sub(entry.size);
                    if !entry.is_loopback {
                        *lan_total_bytes = lan_total_bytes.saturating_sub(entry.size);
                    }
                    removed_paths.push(entry.path.clone());
                    false
                } else {
                    true
                }
            });
            if !removed_paths.is_empty() {
                order.retain(|tok| entries.contains_key(tok));
            }
            removed_paths
        };
        for path in &paths {
            let _ = fs::remove_file(path);
        }
        paths.len()
    }
}

impl Drop for FileStore {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn subtract_entry_bytes(inner: &mut StoreInner, removed: &StoredFile) {
    inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
    if !removed.is_loopback {
        inner.lan_total_bytes = inner.lan_total_bytes.saturating_sub(removed.size);
    }
}

fn select_eviction_victim(
    inner: &StoreInner,
    session_id: &str,
    allow_loopback: bool,
) -> Option<usize> {
    if !allow_loopback {
        return inner
            .order
            .iter()
            .position(|tok| {
                inner
                    .entries
                    .get(tok)
                    .is_some_and(|e| !e.is_loopback && e.session_id == session_id)
            })
            .or_else(|| {
                inner
                    .order
                    .iter()
                    .position(|tok| inner.entries.get(tok).is_some_and(|e| !e.is_loopback))
            });
    }
    // Loopback prefers evicting same-session entries, then LAN entries, before touching other
    // host sessions' active download tokens.
    inner
        .order
        .iter()
        .position(|tok| {
            inner
                .entries
                .get(tok)
                .is_some_and(|e| e.session_id == session_id)
        })
        .or_else(|| {
            inner
                .order
                .iter()
                .position(|tok| inner.entries.get(tok).is_some_and(|e| !e.is_loopback))
        })
        .or_else(|| (!inner.order.is_empty()).then_some(0))
}

fn evict_expired(inner: &mut StoreInner, now: Instant, removed_paths: &mut Vec<PathBuf>) {
    while let Some(front_token) = inner.order.front() {
        let expired = inner
            .entries
            .get(front_token)
            .map(|e| now.saturating_duration_since(e.created_at) >= MAX_FILE_AGE)
            .unwrap_or(true);
        if !expired {
            break;
        }
        if let Some(tok) = inner.order.pop_front()
            && let Some(removed) = inner.entries.remove(&tok)
        {
            subtract_entry_bytes(inner, &removed);
            removed_paths.push(removed.path);
        }
    }
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|e| format!("create file store dir: {e}"))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path).map_err(|e| format!("create file store dir: {e}"))
    }
}

/// Removes orphaned `quire-srv-<pid>-*` directories left behind by dead processes
/// (e.g. `SIGKILL` or power loss), while leaving all live servers untouched.
fn prune_stale_temp_dirs() {
    #[cfg(target_os = "linux")]
    {
        let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
            return;
        };
        let my_pid = std::process::id();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(rest) = name.strip_prefix("quire-srv-") else {
                continue;
            };
            let Some((pid_str, _nonce)) = rest.split_once('-') else {
                continue;
            };
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            if pid == 0 || pid == my_pid {
                continue;
            }
            if !Path::new(&format!("/proc/{pid}")).exists() {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }
}

/// Generates an unguessable 128-bit lowercase hex capability token from the OS CSPRNG.
pub fn generate_opaque_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("generate random token: {e}"))?;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file.bin");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        return "file.bin".to_string();
    }
    let mut safe = if crate::host::is_windows_reserved_name(trimmed) {
        format!("file_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if safe.len() <= MAX_SAFE_FILENAME_LEN {
        return safe;
    }
    if let Some((stem, ext)) = safe.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
        let short_stem: String = stem.chars().take(max_stem).collect();
        safe = format!("{short_stem}.{ext}");
        return safe;
    }
    safe.chars().take(MAX_SAFE_FILENAME_LEN).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn csprng_opaque_tokens_are_128_bit_lowercase_hex_and_unique() {
        let mut seen = HashSet::new();
        for _ in 0..64 {
            let tok = generate_opaque_token().expect("OS CSPRNG token");
            assert_eq!(tok.len(), 32, "expected 128-bit hex token: {tok}");
            assert!(
                tok.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "expected lowercase hex characters: {tok}"
            );
            assert!(seen.insert(tok), "CSPRNG tokens must be distinct");
        }
    }

    #[test]
    fn tokens_are_session_scoped_and_revoked_on_session_close() {
        let store = FileStore::new().expect("temp file store");
        let (tok_a, entry_a) = store
            .put("sid-a", "book.epub", "application/octet-stream", b"alpha")
            .expect("store a");
        let (tok_b, entry_b) = store
            .put("sid-b", "other.pdf", "application/pdf", b"beta")
            .expect("store b");

        // Owner can read and touch; other sessions cannot.
        assert!(store.get_for_session(&tok_a, "sid-a").is_some());
        assert!(store.get_for_session(&tok_a, "sid-b").is_none());
        assert!(store.touch_for_session(&tok_a, "sid-a"));
        assert!(!store.touch_for_session(&tok_a, "sid-b"));
        assert!(store.read_bytes_for_session(&tok_a, "sid-b").is_err());
        assert_eq!(
            store
                .read_bytes_for_session(&tok_a, "sid-a")
                .expect("owner read")
                .1,
            b"alpha"
        );

        // Revoking sid-a deletes its entry and file on disk while keeping sid-b intact.
        assert_eq!(store.revoke_session("sid-a"), 1);
        assert!(store.get_for_session(&tok_a, "sid-a").is_none());
        assert!(
            !entry_a.path.exists(),
            "revoked file must be deleted from disk"
        );
        assert!(entry_b.path.exists(), "sibling session file must stay");
        assert_eq!(
            store
                .read_bytes_for_session(&tok_b, "sid-b")
                .expect("sibling read")
                .1,
            b"beta"
        );
        store.cleanup();
    }

    #[test]
    fn eviction_prefers_expired_then_same_session_before_other_sessions() {
        // 1. Byte-budget fairness: noisy session A evicts its own oldest entries before touching
        //    session B's active download token even though B's token was created earlier.
        let store = FileStore::with_limits(16, 120).expect("bounded store");
        let t0 = Instant::now();
        let (tok_b, entry_b) = store
            .put_at("sid-b", "b.pdf", "application/pdf", &[b'b'; 40], t0)
            .unwrap();
        let (tok_a1, entry_a1) = store
            .put_at(
                "sid-a",
                "a1.pdf",
                "application/pdf",
                &[b'1'; 40],
                t0 + Duration::from_secs(1),
            )
            .unwrap();
        let (tok_a2, entry_a2) = store
            .put_at(
                "sid-a",
                "a2.pdf",
                "application/pdf",
                &[b'2'; 40],
                t0 + Duration::from_secs(2),
            )
            .unwrap();

        // Pushing a3 (40 B) exceeds 120 B: must evict a1 (same session), NOT b!
        let (tok_a3, _) = store
            .put_at(
                "sid-a",
                "a3.pdf",
                "application/pdf",
                &[b'3'; 40],
                t0 + Duration::from_secs(3),
            )
            .unwrap();
        assert!(
            store
                .get_for_session_at(&tok_a1, "sid-a", t0 + Duration::from_secs(3))
                .is_none()
        );
        assert!(
            !entry_a1.path.exists(),
            "evicted same-session file must be removed"
        );
        assert!(
            store
                .get_for_session_at(&tok_b, "sid-b", t0 + Duration::from_secs(3))
                .is_some()
        );
        assert!(
            entry_b.path.exists(),
            "other session's active token must survive"
        );
        assert!(
            store
                .get_for_session_at(&tok_a2, "sid-a", t0 + Duration::from_secs(3))
                .is_some()
        );
        assert!(
            store
                .get_for_session_at(&tok_a3, "sid-a", t0 + Duration::from_secs(3))
                .is_some()
        );

        // Pushing a4 (40 B) evicts a2 (next oldest in sid-a), still preserving b.
        let (tok_a4, _) = store
            .put_at(
                "sid-a",
                "a4.pdf",
                "application/pdf",
                &[b'4'; 40],
                t0 + Duration::from_secs(4),
            )
            .unwrap();
        assert!(
            store
                .get_for_session_at(&tok_a2, "sid-a", t0 + Duration::from_secs(4))
                .is_none()
        );
        assert!(!entry_a2.path.exists());
        assert!(
            store
                .get_for_session_at(&tok_b, "sid-b", t0 + Duration::from_secs(4))
                .is_some()
        );
        assert!(
            store
                .get_for_session_at(&tok_a3, "sid-a", t0 + Duration::from_secs(4))
                .is_some()
        );
        assert!(
            store
                .get_for_session_at(&tok_a4, "sid-a", t0 + Duration::from_secs(4))
                .is_some()
        );

        // 2. Fallback: a single 90 B write from sid-a exceeds remaining capacity even after
        //    evicting all of sid-a's entries (a3, a4), so it falls back to evicting sid-b.
        let (tok_big, _) = store
            .put_at(
                "sid-a",
                "big.pdf",
                "application/pdf",
                &[b'X'; 90],
                t0 + Duration::from_secs(5),
            )
            .unwrap();
        assert!(
            store
                .get_for_session_at(&tok_a3, "sid-a", t0 + Duration::from_secs(5))
                .is_none()
        );
        assert!(
            store
                .get_for_session_at(&tok_a4, "sid-a", t0 + Duration::from_secs(5))
                .is_none()
        );
        assert!(
            store
                .get_for_session_at(&tok_b, "sid-b", t0 + Duration::from_secs(5))
                .is_none()
        );
        assert!(!entry_b.path.exists());
        assert!(
            store
                .get_for_session_at(&tok_big, "sid-a", t0 + Duration::from_secs(5))
                .is_some()
        );
        store.cleanup();

        // 3. Expired entries are evicted FIRST before touching live same-session entries,
        //    and count-cap eviction also prefers same-session victims over other live sessions.
        let count_store = FileStore::with_limits(2, 1024).expect("count store");
        let (old_b, _) = count_store
            .put_at("sid-b", "old.pdf", "application/pdf", b"old", t0)
            .unwrap();
        let t_later = t0 + Duration::from_secs(30);
        let (live_a1, _) = count_store
            .put_at("sid-a", "a1.pdf", "application/pdf", b"a1", t_later)
            .unwrap();
        // Advance past old_b's TTL while live_a1 is still fresh: old_b expires first so a1 survives!
        let t_expire_b = t0 + MAX_FILE_AGE + Duration::from_secs(1);
        let (live_a2, _) = count_store
            .put_at("sid-a", "a2.pdf", "application/pdf", b"a2", t_expire_b)
            .unwrap();
        assert!(
            count_store
                .get_for_session_at(&old_b, "sid-b", t_expire_b)
                .is_none()
        );
        assert!(
            count_store
                .get_for_session_at(&live_a1, "sid-a", t_expire_b)
                .is_some()
        );
        assert!(
            count_store
                .get_for_session_at(&live_a2, "sid-a", t_expire_b)
                .is_some()
        );
        count_store.cleanup();
    }

    #[test]
    fn sanitize_filename_guards_windows_reserved_device_names() {
        assert_eq!(sanitize_filename("CON"), "file_CON");
        assert_eq!(sanitize_filename("nul.pdf"), "file_nul.pdf");
        assert_eq!(sanitize_filename("COM1.ttf"), "file_COM1.ttf");
        assert_eq!(sanitize_filename("LPT9.epub"), "file_LPT9.epub");
        assert_eq!(sanitize_filename("aux.tar.gz"), "file_aux.tar.gz");
        assert_eq!(sanitize_filename("normal-book.epub"), "normal-book.epub");
    }

    #[test]
    fn put_from_writer_checks_admission_before_eviction_isolates_lan_and_cleans_up_on_error() {
        use std::sync::{Arc, Barrier};

        // Total budget 100 bytes; LAN share 40 bytes (60 bytes guaranteed for loopback).
        let store = Arc::new(FileStore::with_peer_limits(16, 100, 40).expect("store"));
        let (host_tok, host_entry) = store
            .put(
                "host-sid",
                "host.epub",
                "application/octet-stream",
                &[b'H'; 30],
            )
            .expect("host put");

        // 1. A LAN upload larger than the LAN cap is refused with Busy WITHOUT evicting host_tok.
        let refused = store.put_from_writer(
            "lan-sid",
            "huge.epub",
            "application/octet-stream",
            50,
            false,
            |_| Ok::<usize, &'static str>(50),
        );
        assert!(matches!(refused, Err(StreamStoreError::Busy(_))));
        assert!(
            store.get_for_session(&host_tok, "host-sid").is_some(),
            "refused upload must not evict committed host artifacts"
        );
        assert!(host_entry.path.exists());
        assert_eq!(store.inflight_bytes(), 0);

        // 2. While a LAN upload pins the entire 40-byte LAN share in-flight, another LAN upload
        //    gets Busy without evicting anything, while a 60-byte loopback upload still succeeds!
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let store_lan = Arc::clone(&store);
        let entered_lan = Arc::clone(&entered);
        let release_lan = Arc::clone(&release);
        let lan_thread = std::thread::spawn(move || {
            store_lan.put_from_writer(
                "lan-sid",
                "drip.epub",
                "application/octet-stream",
                40,
                false,
                |file| {
                    entered_lan.wait();
                    release_lan.wait();
                    file.write_all(&[b'L'; 40]).map_err(|e| e.to_string())?;
                    Ok::<usize, String>(40)
                },
            )
        });
        entered.wait();
        assert_eq!(store.inflight_bytes(), 40);

        let second_lan = store.put_from_writer(
            "lan-sid-2",
            "more.epub",
            "application/octet-stream",
            10,
            false,
            |_| Ok::<usize, &'static str>(10),
        );
        assert!(matches!(second_lan, Err(StreamStoreError::Busy(_))));
        assert!(
            store.get_for_session(&host_tok, "host-sid").is_some(),
            "second refused LAN upload must keep host artifact intact"
        );

        let (host_stream_tok, _) = store
            .put_from_writer(
                "host-sid-2",
                "local.epub",
                "application/octet-stream",
                50,
                true,
                |file| {
                    file.write_all(&[b'B'; 50]).map_err(|e| e.to_string())?;
                    Ok::<usize, String>(50)
                },
            )
            .expect("loopback upload must succeed even while LAN share is full");
        assert!(
            store
                .get_for_session(&host_stream_tok, "host-sid-2")
                .is_some()
        );
        release.wait();
        let (lan_tok, _) = lan_thread.join().unwrap().expect("lan upload finishes");
        assert!(store.get_for_session(&lan_tok, "lan-sid").is_some());
        assert_eq!(store.inflight_bytes(), 0);

        // 3. Writer error and declared-vs-written mismatch both clean up temp files and release
        //    in-flight reservations (10 bytes fits in the 10 bytes of free space without evicting).
        let files_before = fs::read_dir(store.root_dir()).unwrap().count();
        let source_err = store.put_from_writer(
            "host-sid",
            "broken.epub",
            "application/octet-stream",
            10,
            true,
            |file| {
                let _ = file.write_all(b"partial");
                Err("disconnected")
            },
        );
        assert!(matches!(
            source_err,
            Err(StreamStoreError::Source("disconnected"))
        ));
        assert_eq!(store.inflight_bytes(), 0);
        assert_eq!(
            fs::read_dir(store.root_dir()).unwrap().count(),
            files_before,
            "TempFileGuard must delete partial file on source error"
        );

        let mismatch_err = store.put_from_writer(
            "host-sid",
            "short.epub",
            "application/octet-stream",
            10,
            true,
            |file| {
                file.write_all(b"short").map_err(|e| e.to_string())?;
                Ok::<usize, String>(5)
            },
        );
        assert!(matches!(
            mismatch_err,
            Err(StreamStoreError::Host(HostOpError::InvalidInput(_)))
        ));
        assert_eq!(store.inflight_bytes(), 0);
        assert_eq!(
            fs::read_dir(store.root_dir()).unwrap().count(),
            files_before,
            "TempFileGuard must delete file on declared-vs-written mismatch"
        );

        store.cleanup();
    }
}
