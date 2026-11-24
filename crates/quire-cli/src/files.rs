use std::collections::hash_map::RandomState;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum size of a single stored upload/download artifact (128 MiB).
pub const MAX_FILE_BYTES: usize = 128 * 1024 * 1024;
/// Maximum number of stored temporary artifacts before oldest entries are evicted.
pub const MAX_STORED_FILES: usize = 256;
/// Maximum aggregate bytes kept on disk in the temporary store (512 MiB).
pub const MAX_STORE_TOTAL_BYTES: usize = 512 * 1024 * 1024;

struct StoreInner {
    entries: HashMap<String, StoredFile>,
    order: VecDeque<String>,
    total_bytes: usize,
}

/// Disk-backed temporary file store for LAN HTTP uploads (`POST /api/upload`)
/// and downloadable artifacts (`GET /api/files/<token>`).
/// Uses opaque unguessable 128-bit hex capability tokens and bounded disk budgets.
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
}

impl FileStore {
    pub fn new() -> Result<Self, String> {
        let nonce = generate_opaque_token(0);
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&root).map_err(|e| format!("create file store dir: {e}"))?;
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

        let entry = StoredFile {
            filename: safe_name,
            content_type: content_type.to_string(),
            path: disk_path,
            size: bytes.len(),
        };

        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "file store lock poisoned".to_string())?;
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
        let inner = self.inner.lock().ok()?;
        inner.entries.get(token).cloned()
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
        let _ = fs::remove_dir_all(&self.root);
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
        "file.bin".to_string()
    } else {
        trimmed.to_string()
    }
}
