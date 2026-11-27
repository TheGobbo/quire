use std::collections::hash_map::RandomState;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Maximum size of a single stored upload/download artifact (132 MiB — leaves overhead for
/// `.quire` archives wrapping a maximum-size 128 MiB source PDF).
pub const MAX_FILE_BYTES: usize = 132 * 1024 * 1024;
/// Maximum number of stored temporary artifacts before oldest entries are evicted.
pub const MAX_STORED_FILES: usize = 256;
/// Maximum aggregate bytes kept on disk in the temporary store (512 MiB).
pub const MAX_STORE_TOTAL_BYTES: usize = 512 * 1024 * 1024;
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
/// Uses opaque unguessable 128-bit hex capability tokens, `0700` temp directories,
/// and bounded disk/TTL budgets.
pub struct FileStore {
    root: PathBuf,
    counter: AtomicU64,
    inner: Mutex<StoreInner>,
}

#[derive(Clone)]
pub struct StoredFile {
    pub filename: String,
    pub content_type: String,
    pub path: PathBuf,
    pub size: usize,
    created_at: Instant,
}

impl FileStore {
    pub fn new() -> Result<Self, String> {
        prune_stale_temp_dirs();
        let nonce = generate_opaque_token(0);
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        create_private_dir(&root)?;
        Ok(Self {
            root,
            counter: AtomicU64::new(1),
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

        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        let safe_name = sanitize_filename(filename);
        let token = generate_opaque_token(seq);
        let disk_path = self.root.join(&token);
        fs::write(&disk_path, bytes).map_err(|e| format!("store file: {e}"))?;

        let now = Instant::now();
        let entry = StoredFile {
            filename: safe_name,
            content_type: content_type.to_string(),
            path: disk_path,
            size: bytes.len(),
            created_at: now,
        };

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "file store lock poisoned".to_string())?;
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

    pub fn get(&self, token: &str) -> Option<StoredFile> {
        let now = Instant::now();
        let mut inner = self.inner.lock().ok()?;
        evict_expired(&mut inner, now);
        inner.entries.get(token).cloned()
    }

    /// Refreshes a token's TTL and moves it to the back of the eviction queue when it still exists.
    /// Returns `true` if the token is live and was refreshed.
    pub fn touch(&self, token: &str) -> bool {
        let now = Instant::now();
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        evict_expired(&mut inner, now);
        let Some(entry) = inner.entries.get_mut(token) else {
            return false;
        };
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

    pub fn read_bytes(&self, token: &str) -> Result<(StoredFile, Vec<u8>), String> {
        let entry = self
            .get(token)
            .ok_or_else(|| "unknown or expired upload_id / file token".to_string())?;
        let bytes = fs::read(&entry.path).map_err(|e| format!("read stored file: {e}"))?;
        Ok((entry, bytes))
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

/// Generates an opaque 128-bit hex token seeded from OS randomness via `RandomState`.
pub fn generate_opaque_token(seq: u64) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(seq);
    h1.write_u128(ts);
    let a = h1.finish();

    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(a ^ seq.rotate_left(17));
    h2.write_u128(ts.rotate_right(13));
    let b = h2.finish();

    format!("{a:016x}{b:016x}")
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
