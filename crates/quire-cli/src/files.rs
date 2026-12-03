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
/// Maximum lifetime of an uploaded or downloadable temp artifact before eviction (1 hour).
pub const MAX_FILE_AGE: Duration = Duration::from_secs(60 * 60);
const MAX_SAFE_FILENAME_LEN: usize = 80;

struct StoreInner {
    entries: HashMap<String, StoredFile>,
    order: VecDeque<String>,
    total_bytes: usize,
}

/// Disk-backed temporary file store for LAN HTTP uploads (`POST /api/upload`)
/// and downloadable artifacts (`GET /api/files/<token>`).
/// Uses OS CSPRNG 128-bit hex capability tokens, `0700` temp directories,
/// and bounded disk/TTL budgets.
pub struct FileStore {
    root: PathBuf,
    max_files: usize,
    max_total_bytes: usize,
    inner: Mutex<StoreInner>,
}

#[derive(Clone)]
pub struct StoredFile {
    pub session_id: String,
    pub filename: String,
    pub content_type: String,
    pub path: PathBuf,
    pub size: usize,
    created_at: Instant,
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
            }),
        })
    }

    /// Returns the backing temporary directory path (used for verification and cleanup).
    #[cfg(test)]
    pub(crate) fn root_dir(&self) -> &Path {
        &self.root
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

        let entry = StoredFile {
            session_id: session_id.to_string(),
            filename: safe_name,
            content_type: content_type.to_string(),
            path: disk_path,
            size: bytes.len(),
            created_at: now,
        };

        let mut removed_paths = Vec::new();
        {
            let mut inner = match self.inner.lock() {
                Ok(guard) => guard,
                Err(_) => {
                    let _ = fs::remove_file(&entry.path);
                    return Err(HostOpError::io("file store lock poisoned"));
                }
            };
            evict_expired(&mut inner, now, &mut removed_paths);
            while inner.entries.len() >= self.max_files
                || inner.total_bytes.saturating_add(entry.size) > self.max_total_bytes
            {
                // Prefer evicting the oldest entry owned by the writing session so one noisy
                // session cannot trivially clobber another session's active download tokens.
                let victim_idx = inner
                    .order
                    .iter()
                    .position(|tok| {
                        inner
                            .entries
                            .get(tok)
                            .is_some_and(|e| e.session_id == session_id)
                    })
                    .unwrap_or(0);
                let Some(victim_tok) = inner.order.remove(victim_idx) else {
                    break;
                };
                if let Some(removed) = inner.entries.remove(&victim_tok) {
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
}
