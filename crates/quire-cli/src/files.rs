use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
        prune_stale_temp_dirs();
        let nonce = generate_opaque_token()?;
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        create_private_dir(&root)?;
        Ok(Self {
            root,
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
    ) -> Result<(String, StoredFile), String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(format!(
                "artifact exceeds maximum size ({} bytes)",
                MAX_FILE_BYTES
            ));
        }

        let safe_name = sanitize_filename(filename);
        let token = generate_opaque_token()?;
        let disk_path = self.root.join(&token);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&disk_path)
            .map_err(|e| format!("create temp file: {e}"))?;
        if let Err(e) = file.write_all(bytes) {
            drop(file);
            let _ = fs::remove_file(&disk_path);
            return Err(format!("store file: {e}"));
        }

        let now = Instant::now();
        let entry = StoredFile {
            session_id: session_id.to_string(),
            filename: safe_name,
            content_type: content_type.to_string(),
            path: disk_path,
            size: bytes.len(),
            created_at: now,
        };

        let mut inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(_) => {
                let _ = fs::remove_file(&entry.path);
                return Err("file store lock poisoned".to_string());
            }
        };
        evict_expired(&mut inner, now);
        while inner.entries.len() >= MAX_STORED_FILES
            || inner.total_bytes.saturating_add(entry.size) > MAX_STORE_TOTAL_BYTES
        {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(removed) = inner.entries.remove(&oldest) {
                inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
                let _ = fs::remove_file(&removed.path);
            }
        }
        inner.total_bytes = inner.total_bytes.saturating_add(entry.size);
        inner.order.push_back(token.clone());
        inner.entries.insert(token.clone(), entry.clone());
        Ok((token, entry))
    }

    pub fn get_for_session(&self, token: &str, session_id: &str) -> Option<StoredFile> {
        let now = Instant::now();
        let mut inner = self.inner.lock().ok()?;
        evict_expired(&mut inner, now);
        inner
            .entries
            .get(token)
            .filter(|e| e.session_id == session_id)
            .cloned()
    }

    /// Refreshes a token's TTL and moves it to the back of the eviction queue when it still exists
    /// for `session_id`. Returns `true` if the token is live for that session and was refreshed.
    pub fn touch_for_session(&self, token: &str, session_id: &str) -> bool {
        let now = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        evict_expired(&mut inner, now);
        let Some(entry) = inner.entries.get_mut(token) else {
            return false;
        };
        if entry.session_id != session_id {
            return false;
        }
        if !entry.path.is_file() {
            if let Some(removed) = inner.entries.remove(token) {
                inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
            }
            inner.order.retain(|t| t != token);
            return false;
        }
        entry.created_at = now;
        inner.order.retain(|t| t != token);
        inner.order.push_back(token.to_string());
        true
    }

    pub fn read_bytes_for_session(
        &self,
        token: &str,
        session_id: &str,
    ) -> Result<(StoredFile, Vec<u8>), String> {
        let entry = self
            .get_for_session(token, session_id)
            .ok_or_else(|| "unknown or expired upload_id / file token".to_string())?;
        let bytes = fs::read(&entry.path).map_err(|e| format!("read stored file: {e}"))?;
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

fn evict_expired(inner: &mut StoreInner, now: Instant) {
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
            let _ = fs::remove_file(&removed.path);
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
    if trimmed.len() <= MAX_SAFE_FILENAME_LEN {
        return trimmed.to_string();
    }
    if let Some((stem, ext)) = trimmed.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
        let short_stem: String = stem.chars().take(max_stem).collect();
        return format!("{short_stem}.{ext}");
    }
    trimmed.chars().take(MAX_SAFE_FILENAME_LEN).collect()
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
}
