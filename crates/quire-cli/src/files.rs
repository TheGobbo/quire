use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use quire_core::policy::MAX_SAFE_FILENAME_LEN;

use crate::host::HostOpError;

/// Maximum size of a single stored upload/download artifact (272 MiB; accommodates full
/// 256 MiB `.quire` project archives and `export_book_assets_zip` bundles plus ZIP framing).
pub const MAX_FILE_BYTES: usize = 272 * 1024 * 1024;
/// Maximum number of stored temporary artifacts before oldest entries are evicted.
pub const MAX_STORED_FILES: usize = 256;
/// Maximum aggregate bytes kept on disk in the temporary store (768 MiB).
pub const MAX_STORE_TOTAL_BYTES: usize = 768 * 1024 * 1024;
/// Maximum lifetime of an uploaded or downloadable temp artifact before eviction (1 hour).
pub const MAX_FILE_AGE: Duration = Duration::from_secs(60 * 60);

struct StoreInner {
    entries: HashMap<String, StoredFile>,
    order: VecDeque<String>,
    total_bytes: usize,
    inflight_bytes: usize,
}

/// Disk-backed temporary file store for HTTP uploads (`POST /api/upload`)
/// and downloadable artifacts (`GET /api/files/<token>`).
/// Uses OS CSPRNG 128-bit hex capability tokens, `0700` temp directories,
/// and bounded disk/TTL budgets.
pub struct FileStore {
    root: PathBuf,
    max_files: usize,
    max_total_bytes: usize,
    inner: Mutex<StoreInner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileRole {
    /// User-uploaded input (`POST /api/upload`, e.g. Combine sources, fonts, artwork).
    Upload { consumed: bool },
    /// Generated output artifact downloadable via `GET /api/files/<token>`.
    Output,
}

#[derive(Clone)]
pub struct StoredFile {
    pub session_id: String,
    pub filename: String,
    pub content_type: String,
    pub path: PathBuf,
    pub size: usize,
    created_at: Instant,
    role: FileRole,
}

#[derive(Debug)]
pub enum StreamStoreError<E> {
    Host(HostOpError),
    Busy(String),
    Source(E),
}

impl FileStore {
    pub fn new() -> Result<Self, String> {
        Self::with_limits(MAX_STORED_FILES, MAX_STORE_TOTAL_BYTES)
    }

    fn with_limits(max_files: usize, max_total_bytes: usize) -> Result<Self, String> {
        prune_stale_temp_dirs();
        let nonce = generate_opaque_token()?;
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        create_private_dir(&root)?;
        Ok(Self {
            root,
            max_files,
            max_total_bytes,
            inner: Mutex::new(StoreInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
                total_bytes: 0,
                inflight_bytes: 0,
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
    /// Checks admission before evicting any live artifact and removes the partial file on error,
    /// unexpected byte count, or panic.
    pub fn put_from_writer<E>(
        &self,
        session_id: &str,
        filename: &str,
        content_type: &str,
        declared_len: usize,
        write_fn: impl FnOnce(&mut fs::File) -> Result<usize, E>,
    ) -> Result<(String, StoredFile), StreamStoreError<E>> {
        if declared_len > MAX_FILE_BYTES {
            return Err(StreamStoreError::Host(HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({} bytes)",
                MAX_FILE_BYTES
            ))));
        }

        // Check admission and reserve `inflight_bytes` BEFORE streaming, without evicting any
        // live committed files upfront. Eviction runs strictly at commit time (`commit_entry`) so
        // an aborted or truncated upload never wipes another session's live artifacts (`P5-08`).
        let mut evicted_paths = Vec::new();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| StreamStoreError::Host(HostOpError::io("file store lock poisoned")))?;
            let now = Instant::now();
            evict_expired(&mut inner, now, &mut evicted_paths);

            if inner.inflight_bytes.saturating_add(declared_len) > self.max_total_bytes {
                drop(inner);
                for path in &evicted_paths {
                    let _ = fs::remove_file(path);
                }
                return Err(StreamStoreError::Busy(
                    "server busy: temporary upload storage budget is full; retry shortly".into(),
                ));
            }
            inner.inflight_bytes = inner.inflight_bytes.saturating_add(declared_len);
        }
        for path in &evicted_paths {
            let _ = fs::remove_file(path);
        }

        struct InflightGuard<'a> {
            store: &'a FileStore,
            bytes: usize,
        }
        impl Drop for InflightGuard<'_> {
            fn drop(&mut self) {
                if self.bytes > 0
                    && let Ok(mut inner) = self.store.inner.lock()
                {
                    inner.inflight_bytes = inner.inflight_bytes.saturating_sub(self.bytes);
                }
            }
        }
        let mut inflight_guard = InflightGuard {
            store: self,
            bytes: declared_len,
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

        let safe_name = sanitize_download_filename(filename);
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
                    created_at: Instant::now(),
                    role: FileRole::Upload { consumed: false },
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
                inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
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

        let safe_name = sanitize_download_filename(filename);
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
                created_at: now,
                role: FileRole::Output,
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
            evict_expired(&mut inner, now, &mut removed_paths);
            while inner.entries.len() >= self.max_files
                || inner.total_bytes.saturating_add(entry.size) > self.max_total_bytes
            {
                let Some(victim_idx) = select_eviction_victim(&inner, session_id) else {
                    break;
                };
                if let Some(victim_tok) = inner.order.remove(victim_idx)
                    && let Some(removed) = inner.entries.remove(&victim_tok)
                {
                    inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
                    removed_paths.push(removed.path);
                }
            }
            inner.total_bytes = inner.total_bytes.saturating_add(entry.size);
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
                            inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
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
        if let Ok(mut inner) = self.inner.lock()
            && let Some(stored) = inner.entries.get_mut(token)
            && stored.session_id == session_id
            && matches!(stored.role, FileRole::Upload { consumed: false })
        {
            stored.role = FileRole::Upload { consumed: true };
        }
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
                inflight_bytes: _,
            } = &mut *guard;
            let mut removed_paths = Vec::new();
            entries.retain(|_, entry| {
                if entry.session_id == session_id {
                    *total_bytes = total_bytes.saturating_sub(entry.size);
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

fn select_eviction_victim(inner: &StoreInner, session_id: &str) -> Option<usize> {
    // Eviction priority (`R4-06`, `F6`):
    // 1. Expired entries (pruned by `evict_expired` before selecting a victim).
    // 2. Same-session generated outputs (oldest first), preserving per-session fairness.
    // 3. Same-session already-consumed uploads (oldest first), reclaiming caller's own spent
    //    uploads before touching another session's generated outputs.
    // 4. Other-session generated outputs (oldest first), so stale preview/export outputs make room
    //    before ANY session's active unread upload tokens (such as multi-file Combine inputs).
    // 5. Other-session already-consumed uploads (oldest first).
    // 6. Unread uploads (last resort: same-session first, then oldest remaining fallback).
    let find_first = |pred: &dyn Fn(&StoredFile) -> bool| {
        inner
            .order
            .iter()
            .position(|tok| inner.entries.get(tok).is_some_and(pred))
    };
    find_first(&|e| e.session_id == session_id && e.role == FileRole::Output)
        .or_else(|| {
            find_first(&|e| {
                e.session_id == session_id && e.role == FileRole::Upload { consumed: true }
            })
        })
        .or_else(|| find_first(&|e| e.role == FileRole::Output))
        .or_else(|| find_first(&|e| e.role == FileRole::Upload { consumed: true }))
        .or_else(|| find_first(&|e| e.session_id == session_id))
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
            inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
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
    let mut safe = if quire_core::library_rules::is_windows_reserved_name(trimmed) {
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

/// Returns `true` for Unicode bidi override/isolate/mark and line/paragraph separator format
/// characters that can spoof file extensions or inject line breaks into filenames (`R2A-12`).
pub(crate) fn is_unsafe_filename_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'..='\u{200F}'
            | '\u{2028}'..='\u{2029}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Sanitizes a user-facing download filename while preserving Unicode letters and digits
/// (for RFC 5987 `Content-Disposition` `filename*=UTF-8''...`) and stripping path separators,
/// control characters, Unicode bidi/line-separator format characters, quotes, Windows-forbidden
/// characters, trailing dots/spaces, and Windows reserved device names (`R2-21`, `R2A-12`).
pub fn sanitize_download_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file.bin");
    let cleaned: String = base
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !is_unsafe_filename_format_char(c)
                && !matches!(
                    c,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\''
                )
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let trimmed = trimmed.trim();
    if trimmed.is_empty() {
        return "file.bin".to_string();
    }
    let safe = if quire_core::library_rules::is_windows_reserved_name(trimmed) {
        format!("file_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if safe.chars().count() <= MAX_SAFE_FILENAME_LEN {
        return safe;
    }
    if let Some((stem, ext)) = safe.rsplit_once('.')
        && !ext.is_empty()
        && ext.chars().count() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN
            .saturating_sub(ext.chars().count() + 1)
            .max(1);
        let short_stem: String = stem.chars().take(max_stem).collect();
        let short_stem = short_stem.trim_end_matches(['.', ' ']);
        let stem_part = if short_stem.is_empty() {
            "file"
        } else {
            short_stem
        };
        return format!("{stem_part}.{ext}");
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
    fn put_from_writer_checks_admission_before_eviction_and_cleans_up_on_error() {
        use std::sync::{Arc, Barrier};

        let store = Arc::new(FileStore::with_limits(16, 100).expect("store"));
        let (tok_a, entry_a) = store
            .put(
                "sid-a",
                "host.epub",
                "application/octet-stream",
                &[b'H'; 30],
            )
            .expect("put");

        // 1. An upload larger than total budget is refused with Busy WITHOUT evicting tok_a.
        let refused = store.put_from_writer(
            "sid-b",
            "huge.epub",
            "application/octet-stream",
            101,
            |_| Ok::<usize, &'static str>(101),
        );
        assert!(matches!(refused, Err(StreamStoreError::Busy(_))));
        assert!(
            store.get_for_session(&tok_a, "sid-a").is_some(),
            "refused upload must not evict committed artifacts"
        );
        assert!(entry_a.path.exists());
        assert_eq!(store.inflight_bytes(), 0);

        // 2. While a 70-byte upload is in flight (30 committed + 70 in flight = 100 cap),
        //    a 40-byte upload fails admission with Busy (70 + 40 > 100) without evicting tok_a.
        //    A 20-byte upload passes admission (70 + 20 <= 100), evicts tok_a to make room,
        //    and commits cleanly alongside the 70-byte upload (90 bytes committed, 10 free).
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let store_bg = Arc::clone(&store);
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let bg = std::thread::spawn(move || {
            store_bg.put_from_writer(
                "sid-b",
                "drip.epub",
                "application/octet-stream",
                70,
                |file| {
                    entered_bg.wait();
                    release_bg.wait();
                    file.write_all(&[b'L'; 70]).map_err(|e| e.to_string())?;
                    Ok::<usize, String>(70)
                },
            )
        });
        entered.wait();
        assert_eq!(store.inflight_bytes(), 70);

        let too_big_concurrent =
            store.put_from_writer("sid-c", "more.epub", "application/octet-stream", 40, |_| {
                Ok::<usize, &'static str>(40)
            });
        assert!(matches!(too_big_concurrent, Err(StreamStoreError::Busy(_))));
        assert!(store.get_for_session(&tok_a, "sid-a").is_some());

        let (tok_c, _) = store
            .put_from_writer(
                "sid-c",
                "fits.epub",
                "application/octet-stream",
                20,
                |file| {
                    file.write_all(&[b'B'; 20]).map_err(|e| e.to_string())?;
                    Ok::<usize, String>(20)
                },
            )
            .expect("20-byte upload passes admission (70 + 20 <= 100) without evicting tok_a");
        assert!(
            store.get_for_session(&tok_a, "sid-a").is_some(),
            "tok_a must NOT be evicted while bg's 70-byte upload is still unproven/in-flight (W5-02)"
        );
        assert!(store.get_for_session(&tok_c, "sid-c").is_some());
        release.wait();
        let (tok_b, _) = bg.join().unwrap().expect("in-flight upload finishes");
        assert!(
            store.get_for_session(&tok_a, "sid-a").is_none(),
            "once bg actually commits (40 + 20 + 70 > 100), oldest tok_a is evicted"
        );
        assert!(store.get_for_session(&tok_c, "sid-c").is_some());
        assert!(store.get_for_session(&tok_b, "sid-b").is_some());
        assert_eq!(store.inflight_bytes(), 0);

        // 3. Writer error and declared-vs-written mismatch both clean up temp files and release
        //    in-flight reservations (10 bytes fits in the 10 bytes of free space without evicting).
        let files_before = fs::read_dir(store.root_dir()).unwrap().count();
        let source_err = store.put_from_writer(
            "sid-a",
            "broken.epub",
            "application/octet-stream",
            10,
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
            "sid-a",
            "short.epub",
            "application/octet-stream",
            10,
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

        // 4. P5-08: An aborted/truncated upload from Session A declaring > remaining capacity
        //    must NEVER evict Session B's live committed artifacts.
        let iso_store = FileStore::with_limits(16, 768).expect("isolated store");
        let (tok_b0, _) = iso_store
            .put("sid-b", "b0.bin", "application/octet-stream", &[b'0'; 250])
            .expect("b0");
        let (tok_b1, _) = iso_store
            .put("sid-b", "b1.bin", "application/octet-stream", &[b'1'; 250])
            .expect("b1");
        let aborted = iso_store.put_from_writer(
            "sid-a",
            "aborted.bin",
            "application/octet-stream",
            272,
            |file| {
                let _ = file.write_all(b"0123456789");
                Err("truncated")
            },
        );
        assert!(matches!(
            aborted,
            Err(StreamStoreError::Source("truncated"))
        ));
        assert_eq!(iso_store.inflight_bytes(), 0);
        assert!(
            iso_store.get_for_session(&tok_b0, "sid-b").is_some(),
            "Session B's first live file must survive Session A's aborted upload"
        );
        assert!(
            iso_store.get_for_session(&tok_b1, "sid-b").is_some(),
            "Session B's second live file must survive Session A's aborted upload"
        );

        // W5-02: Even while Session A holds a stalled inflight reservation, a concurrent
        // small commit must NOT evict Session B's live committed files.
        let stalled_commit = iso_store.put_from_writer(
            "sid-a",
            "stalled.bin",
            "application/octet-stream",
            268,
            |_file| {
                // While sid-a's 268 B reservation is in flight, a 10 B commit lands:
                // total_bytes (500) + 10 = 510 <= 768, so sid-b's files stay intact!
                let (tok_c, _) = iso_store
                    .put("sid-c", "c.bin", "application/octet-stream", &[b'c'; 10])
                    .expect("small concurrent commit");
                assert!(iso_store.get_for_session(&tok_c, "sid-c").is_some());
                Err::<usize, _>("aborted after stall")
            },
        );
        assert!(matches!(
            stalled_commit,
            Err(StreamStoreError::Source("aborted after stall"))
        ));
        assert!(
            iso_store.get_for_session(&tok_b0, "sid-b").is_some(),
            "Session B's first live file must survive stalled reservation + third-party commit"
        );
        assert!(
            iso_store.get_for_session(&tok_b1, "sid-b").is_some(),
            "Session B's second live file must survive stalled reservation + third-party commit"
        );
        iso_store.cleanup();

        store.cleanup();
    }

    #[test]
    fn sanitize_download_filename_strips_bidi_and_line_separator_format_chars() {
        assert_eq!(
            sanitize_download_filename("invoice\u{202E}fdp.exe"),
            "invoicefdp.exe"
        );
        assert_eq!(
            sanitize_download_filename(
                "book\u{202A}\u{202B}\u{202C}\u{202D}\u{2066}\u{2067}\u{2068}\u{2069}\u{2028}\u{2029}\u{200E}\u{200F}\u{061C}.pdf"
            ),
            "book.pdf"
        );
        // Legitimate RTL/CJK/accented Unicode filenames stay intact.
        assert_eq!(
            sanitize_download_filename("كتاب-التجليد.epub"),
            "كتاب-التجليد.epub"
        );
        assert_eq!(sanitize_download_filename("\u{202E}\u{2066}"), "file.bin");
    }

    #[test]
    fn eviction_protects_unread_uploads_behind_other_session_outputs_and_consumed_uploads() {
        // R4-06: Session A fills the FileStore with generated preview/export Outputs. When
        // Session B stages two multi-file Combine uploads via `put_from_writer`, the store must
        // evict Session A's Outputs (and already-consumed uploads) before evicting Session B's
        // unread first upload token.
        let store = FileStore::with_limits(4, 1024).expect("bounded store");
        let (out_a1, _) = store
            .put("sid-a", "preview-1.svg", "image/svg+xml", b"<svg>1</svg>")
            .expect("output a1");
        let (out_a2, _) = store
            .put("sid-a", "preview-2.svg", "image/svg+xml", b"<svg>2</svg>")
            .expect("output a2");
        let (out_a3, _) = store
            .put("sid-a", "preview-3.svg", "image/svg+xml", b"<svg>3</svg>")
            .expect("output a3");
        let (out_a4, _) = store
            .put("sid-a", "preview-4.svg", "image/svg+xml", b"<svg>4</svg>")
            .expect("output a4");

        // Session B uploads file 1 (evicts out_a1) and file 2 (evicts out_a2, NOT up_b1!).
        let (up_b1, _) = store
            .put_from_writer("sid-b", "ch1.md", "text/markdown", 10, |f| {
                f.write_all(b"# Ch1\n\nHi.").map_err(|e| e.to_string())?;
                Ok::<usize, String>(10)
            })
            .expect("upload b1");
        let (up_b2, _) = store
            .put_from_writer("sid-b", "ch2.md", "text/markdown", 10, |f| {
                f.write_all(b"# Ch2\n\nYo.").map_err(|e| e.to_string())?;
                Ok::<usize, String>(10)
            })
            .expect("upload b2");

        assert!(store.get_for_session(&out_a1, "sid-a").is_none());
        assert!(store.get_for_session(&out_a2, "sid-a").is_none());
        assert!(store.get_for_session(&out_a3, "sid-a").is_some());
        assert!(store.get_for_session(&out_a4, "sid-a").is_some());
        assert!(
            store.get_for_session(&up_b1, "sid-b").is_some(),
            "R4-06: first Combine upload must survive staging the second upload"
        );
        assert!(store.get_for_session(&up_b2, "sid-b").is_some());

        // F6: Consuming up_b1 makes Session B reclaim its OWN consumed upload BEFORE evicting
        // Session A's remaining generated Outputs (`out_a3`, `out_a4`).
        let _ = store.read_bytes_for_session(&up_b1, "sid-b").unwrap();
        let (up_b3, _) = store
            .put_from_writer("sid-b", "ch3.md", "text/markdown", 10, |f| {
                f.write_all(b"# Ch3\n\nOk.").map_err(|e| e.to_string())?;
                Ok::<usize, String>(10)
            })
            .expect("upload b3");
        assert!(
            store.get_for_session(&up_b1, "sid-b").is_none(),
            "F6: caller's own consumed upload must be evicted before other sessions' outputs"
        );
        assert!(
            store.get_for_session(&out_a3, "sid-a").is_some(),
            "F6: other session's output must survive when caller has a consumed upload to evict"
        );
        assert!(store.get_for_session(&out_a4, "sid-a").is_some());
        assert!(store.get_for_session(&up_b2, "sid-b").is_some());

        // Subsequent unread uploads from Session B still evict Session A's Outputs (`out_a3`,
        // `out_a4`) rather than Session B's unread uploads (`up_b2`, `up_b3`).
        let (up_b4, _) = store
            .put_from_writer("sid-b", "ch4.md", "text/markdown", 10, |f| {
                f.write_all(b"# Ch4\n\nOk.").map_err(|e| e.to_string())?;
                Ok::<usize, String>(10)
            })
            .expect("upload b4");
        let (up_b5, _) = store
            .put_from_writer("sid-b", "ch5.md", "text/markdown", 10, |f| {
                f.write_all(b"# Ch5\n\nOk.").map_err(|e| e.to_string())?;
                Ok::<usize, String>(10)
            })
            .expect("upload b5");
        assert!(store.get_for_session(&out_a3, "sid-a").is_none());
        assert!(store.get_for_session(&out_a4, "sid-a").is_none());
        assert!(store.get_for_session(&up_b2, "sid-b").is_some());
        assert!(store.get_for_session(&up_b3, "sid-b").is_some());
        assert!(store.get_for_session(&up_b4, "sid-b").is_some());
        assert!(store.get_for_session(&up_b5, "sid-b").is_some());
        store.cleanup();
    }
}
