use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) use quire_core::library_rules::{
    is_unsafe_filename_format_char, sanitize_download_filename, sanitize_filename,
};

use crate::host::HostOpError;

/// Maximum size of a single stored upload/download artifact, derived directly from core policy
/// (`2,144 MiB` on 64-bit native = 2 GiB source + 64 MiB manifest + 32 MiB ZIP container slack;
/// `288 MiB` on 32-bit hosts) so transport and core container limits never disagree.
pub const MAX_FILE_BYTES: usize = quire_core::policy::runtime_max_archive_container_bytes();
/// Maximum number of stored temporary artifacts before oldest entries are evicted.
pub const MAX_STORED_FILES: usize = 256;
/// Maximum aggregate bytes kept on disk in the temporary store (`4 GiB` on 64-bit native,
/// `768 MiB` on 32-bit hosts).
#[cfg(target_pointer_width = "64")]
pub const MAX_STORE_TOTAL_BYTES: usize = 4 * 1024 * 1024 * 1024;
#[cfg(not(target_pointer_width = "64"))]
pub const MAX_STORE_TOTAL_BYTES: usize = 768 * 1024 * 1024;
/// Maximum lifetime of an uploaded or downloadable temp artifact before eviction (1 hour).
pub const MAX_FILE_AGE: Duration = Duration::from_secs(60 * 60);

struct StoreInner {
    entries: HashMap<String, StoredFile>,
    order: VecDeque<String>,
    total_bytes: usize,
    inflight_bytes: usize,
}

/// The owner holds an exclusive lock on this file inside its folder for its whole life, so a
/// sibling process can tell a live folder from an abandoned one in any PID namespace.
const OWNER_LOCK_FILE: &str = ".owner.lock";

/// Disk-backed temporary file store for HTTP uploads (`POST /api/upload`)
/// and downloadable artifacts (`GET /api/files/<token>`).
/// Uses OS CSPRNG 128-bit hex capability tokens, `0700` temp directories,
/// and bounded disk/TTL budgets.
pub struct FileStore {
    root: PathBuf,
    max_files: usize,
    max_total_bytes: usize,
    /// Lock on `<root>/.owner.lock`. Taken before `inner`, never while holding it.
    owner_lock: Mutex<fs::File>,
    #[cfg(unix)]
    owner_uid: u32,
    inner: Mutex<StoreInner>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileRole {
    /// User-uploaded input (`POST /api/upload`, e.g. Combine sources, fonts, artwork).
    Upload { consumed: bool },
    /// Generated output artifact downloadable via `GET /api/files/<token>`.
    Output { fetched: bool },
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
    Source(E),
}

fn store_full() -> HostOpError {
    HostOpError::Busy(
        "temporary file storage is full; a file leaves it one hour after its last use, or when its \
         session closes"
            .into(),
    )
}

#[derive(Debug)]
enum BoundedOutputError {
    FileLimit,
    StoreFull,
    LockPoisoned,
}

impl std::fmt::Display for BoundedOutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FileLimit => write!(f, "artifact exceeds maximum size ({MAX_FILE_BYTES} bytes)"),
            Self::StoreFull => write!(f, "temporary file storage is full"),
            Self::LockPoisoned => write!(f, "file store lock poisoned"),
        }
    }
}

impl std::error::Error for BoundedOutputError {}

/// Bounded `Write + Seek` file handle used by [`FileStore::put_output_from_writer`].
///
/// Tracks the file's written high-water mark, enforces `MAX_FILE_BYTES` BEFORE writing past the
/// ceiling, incrementally reserves `FileStore::inflight_bytes` against `max_total_bytes`, and
/// releases its reservation via `Drop` on error or panic.
pub struct BoundedOutputWriter<'a> {
    store: &'a FileStore,
    session_id: String,
    file: fs::File,
    pos: u64,
    high_water: usize,
    reserved: usize,
    limit_error: Option<HostOpError>,
}

impl<'a> BoundedOutputWriter<'a> {
    fn ensure_capacity(&mut self, needed_end: u64) -> io::Result<()> {
        if needed_end > MAX_FILE_BYTES as u64 {
            let err = HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({MAX_FILE_BYTES} bytes)"
            ));
            self.limit_error = Some(err);
            return Err(io::Error::other(BoundedOutputError::FileLimit));
        }
        let needed = needed_end as usize;
        if needed <= self.reserved {
            return Ok(());
        }
        // Reserve in 4 MiB quanta (clamped to MAX_FILE_BYTES) to avoid taking the store mutex
        // on every small write while keeping over-reservation bounded.
        const QUANTUM: usize = 4 * 1024 * 1024;
        let target = needed.next_multiple_of(QUANTUM).min(MAX_FILE_BYTES);
        let max_add = self.store.max_total_bytes.saturating_sub(self.reserved);
        let desired_total = target
            .min(self.reserved.saturating_add(max_add))
            .max(needed);
        let delta = desired_total.saturating_sub(self.reserved);
        let min_delta = needed.saturating_sub(self.reserved);
        let mut evicted_paths = Vec::new();
        {
            let Ok(mut inner) = self.store.inner.lock() else {
                self.limit_error = Some(HostOpError::io("file store lock poisoned"));
                return Err(io::Error::other(BoundedOutputError::LockPoisoned));
            };
            evict_expired(&mut inner, Instant::now(), &mut evicted_paths);
            let mut protected = protected_committed_bytes(&inner, &self.session_id);
            let mut avail = self
                .store
                .max_total_bytes
                .saturating_sub(protected.saturating_add(inner.inflight_bytes));
            if min_delta > avail {
                forget_missing(&mut inner);
                protected = protected_committed_bytes(&inner, &self.session_id);
                avail = self
                    .store
                    .max_total_bytes
                    .saturating_sub(protected.saturating_add(inner.inflight_bytes));
            }
            if min_delta > avail {
                drop(inner);
                for path in &evicted_paths {
                    let _ = fs::remove_file(path);
                }
                self.limit_error = Some(store_full());
                return Err(io::Error::other(BoundedOutputError::StoreFull));
            }
            let grant = delta.min(avail);
            inner.inflight_bytes = inner.inflight_bytes.saturating_add(grant);
            self.reserved = self.reserved.saturating_add(grant);
        }
        for path in &evicted_paths {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }

    fn take_reserved(&mut self) -> usize {
        std::mem::take(&mut self.reserved)
    }
}

impl Drop for BoundedOutputWriter<'_> {
    fn drop(&mut self) {
        if self.reserved > 0
            && let Ok(mut inner) = self.store.inner.lock()
        {
            inner.inflight_bytes = inner.inflight_bytes.saturating_sub(self.reserved);
            self.reserved = 0;
        }
    }
}

impl io::Write for BoundedOutputWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(next_end) = self.pos.checked_add(buf.len() as u64) else {
            self.limit_error = Some(HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({MAX_FILE_BYTES} bytes)"
            )));
            return Err(io::Error::other(BoundedOutputError::FileLimit));
        };
        self.ensure_capacity(next_end)?;
        let n = self.file.write(buf)?;
        self.pos = self.pos.saturating_add(n as u64);
        self.high_water = self.high_water.max(self.pos as usize);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl io::Seek for BoundedOutputWriter<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = self.file.seek(pos)?;
        self.pos = next;
        Ok(next)
    }
}

impl FileStore {
    pub fn new() -> Result<Self, String> {
        Self::with_limits(MAX_STORED_FILES, MAX_STORE_TOTAL_BYTES)
    }

    fn with_limits(max_files: usize, max_total_bytes: usize) -> Result<Self, String> {
        let nonce = generate_opaque_token()?;
        let root = std::env::temp_dir().join(format!("quire-srv-{}-{nonce}", std::process::id()));
        create_private_dir(&root)?;
        let owner_lock = create_owner_lock(&root)?;
        prune_stale_temp_dirs(&root);
        Ok(Self {
            #[cfg(unix)]
            owner_uid: {
                use std::os::unix::fs::MetadataExt;
                fs::symlink_metadata(&root)
                    .map_err(|e| format!("inspect file store dir: {e}"))?
                    .uid()
            },
            root,
            max_files,
            max_total_bytes,
            owner_lock: Mutex::new(owner_lock),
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

    /// Makes sure the private folder and its owner lock exist before a write, so a running server
    /// can always accept a file after a temp cleaner or another process removed its folder. A path
    /// that is not a private folder of this user is refused, never followed or adopted.
    fn ensure_root(&self) -> Result<(), HostOpError> {
        let mut lock = self
            .owner_lock
            .lock()
            .map_err(|_| HostOpError::io("file store lock poisoned"))?;
        let meta = match fs::symlink_metadata(&self.root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                create_private_dir(&self.root).map_err(HostOpError::io)?;
                fs::symlink_metadata(&self.root)
            }
            other => other,
        }
        .map_err(|e| HostOpError::io(format!("inspect file store dir: {e}")))?;
        if !self.is_private_dir(&meta) {
            return Err(HostOpError::io(format!(
                "file store dir {} is not a private folder of this user",
                self.root.display()
            )));
        }
        if !holds_lock_file(&lock, &self.root.join(OWNER_LOCK_FILE)) {
            *lock = create_owner_lock(&self.root).map_err(HostOpError::io)?;
        }
        Ok(())
    }

    fn is_private_dir(&self, meta: &fs::Metadata) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            meta.file_type().is_dir() && meta.uid() == self.owner_uid && meta.mode() & 0o077 == 0
        }
        #[cfg(not(unix))]
        {
            meta.file_type().is_dir()
        }
    }

    #[cfg(test)]
    pub(crate) fn output_fetched(&self, token: &str) -> Option<bool> {
        match self.inner.lock().ok()?.entries.get(token)?.role {
            FileRole::Output { fetched } => Some(fetched),
            FileRole::Upload { .. } => None,
        }
    }

    /// Marks a downloaded output as fetched, so another session may evict it when space runs out.
    pub fn mark_fetched(&self, token: &str, session_id: &str) {
        if let Ok(mut inner) = self.inner.lock()
            && let Some(stored) = inner.entries.get_mut(token)
            && stored.session_id == session_id
            && let FileRole::Output { fetched } = &mut stored.role
        {
            *fetched = true;
        }
    }

    /// Streams a generated output artifact (such as a 1 GiB imposed PDF or signatures ZIP)
    /// directly into a private temporary file on disk without buffering the output in RAM.
    ///
    /// Enforces `MAX_FILE_BYTES` and `max_total_bytes` incrementally via [`BoundedOutputWriter`]
    /// so runaway exports fail immediately instead of exhausting disk space.
    pub fn put_output_from_writer<T, E>(
        &self,
        session_id: &str,
        filename: &str,
        content_type: &str,
        write_fn: impl FnOnce(&mut BoundedOutputWriter<'_>) -> Result<T, E>,
    ) -> Result<(String, StoredFile, T), StreamStoreError<E>> {
        self.ensure_root().map_err(StreamStoreError::Host)?;
        let safe_name = sanitize_download_filename(filename);
        let token = generate_opaque_token()
            .map_err(HostOpError::io)
            .map_err(StreamStoreError::Host)?;
        let disk_path = self.root.join(&token);
        let file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&disk_path)
            .map_err(|e| {
                StreamStoreError::Host(HostOpError::io(format!("create temp file: {e}")))
            })?;
        struct TempFileGuard {
            path: Option<PathBuf>,
        }
        impl Drop for TempFileGuard {
            fn drop(&mut self) {
                if let Some(p) = self.path.take() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        let mut temp_guard = TempFileGuard {
            path: Some(disk_path.clone()),
        };
        let mut bounded = BoundedOutputWriter {
            store: self,
            session_id: session_id.to_string(),
            file,
            pos: 0,
            high_water: 0,
            reserved: 0,
            limit_error: None,
        };
        let value = match write_fn(&mut bounded) {
            Ok(v) => v,
            Err(err) => {
                let host_err = bounded.limit_error.take();
                drop(bounded);
                if let Some(limit_err) = host_err {
                    return Err(StreamStoreError::Host(limit_err));
                }
                return Err(StreamStoreError::Source(err));
            }
        };
        if let Some(limit_err) = bounded.limit_error.take() {
            drop(bounded);
            return Err(StreamStoreError::Host(limit_err));
        }
        let meta = bounded.file.metadata().map_err(|e| {
            StreamStoreError::Host(HostOpError::io(format!("stat output file: {e}")))
        })?;
        let reserved = bounded.take_reserved();
        drop(bounded);
        let written = usize::try_from(meta.len()).unwrap_or(usize::MAX);
        if written > MAX_FILE_BYTES {
            if let Ok(mut inner) = self.inner.lock() {
                inner.inflight_bytes = inner.inflight_bytes.saturating_sub(reserved);
            }
            return Err(StreamStoreError::Host(HostOpError::invalid_input(format!(
                "artifact exceeds maximum size ({} bytes)",
                MAX_FILE_BYTES
            ))));
        }
        let (tok, stored) = self
            .commit_stored_file_with_inflight(
                token,
                StoredFile {
                    session_id: session_id.to_string(),
                    filename: safe_name,
                    content_type: content_type.to_string(),
                    path: disk_path,
                    size: written,
                    created_at: Instant::now(),
                    role: FileRole::Output { fetched: false },
                },
                reserved,
            )
            .map_err(StreamStoreError::Host)?;
        temp_guard.path = None;
        Ok((tok, stored, value))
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
        // an aborted or truncated upload never wipes another session's live artifacts.
        let mut evicted_paths = Vec::new();
        {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| StreamStoreError::Host(HostOpError::io("file store lock poisoned")))?;
            let now = Instant::now();
            evict_expired(&mut inner, now, &mut evicted_paths);

            // Count unconsumed uploads (which are never evictable) alongside in-flight bytes;
            // another session's unfetched output may still be fetched before commit, so eviction
            // of outputs remains deferred to `commit_stored_file_with_inflight`.
            let mut pinned = unconsumed_upload_bytes(&inner);
            let mut occupied = pinned.saturating_add(inner.inflight_bytes);
            if occupied.saturating_add(declared_len) > self.max_total_bytes {
                forget_missing(&mut inner);
                pinned = unconsumed_upload_bytes(&inner);
                occupied = pinned.saturating_add(inner.inflight_bytes);
            }
            if occupied.saturating_add(declared_len) > self.max_total_bytes {
                drop(inner);
                for path in &evicted_paths {
                    let _ = fs::remove_file(path);
                }
                return Err(StreamStoreError::Host(store_full()));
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

        self.ensure_root().map_err(StreamStoreError::Host)?;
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

        self.ensure_root()?;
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
                role: FileRole::Output { fetched: false },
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
            let limits = (self.max_files, self.max_total_bytes);
            let mut victims = select_eviction_victims(&inner, limits, &entry);
            if victims.as_ref().is_none_or(|v| !v.is_empty()) {
                forget_missing(&mut inner);
                victims = select_eviction_victims(&inner, limits, &entry);
            }
            let Some(victims) = victims else {
                drop(inner);
                let _ = fs::remove_file(&entry.path);
                for path in &removed_paths {
                    let _ = fs::remove_file(path);
                }
                return Err(store_full());
            };
            for victim in &victims {
                if let Some(removed) = inner.entries.remove(victim) {
                    inner.total_bytes = inner.total_bytes.saturating_sub(removed.size);
                    removed_paths.push(removed.path);
                }
            }
            if !victims.is_empty() {
                let StoreInner { entries, order, .. } = &mut *inner;
                order.retain(|tok| entries.contains_key(tok));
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
                        // The caller hands the token out again, so it waits for a new download.
                        if let FileRole::Output { fetched } = &mut entry.role {
                            *fetched = false;
                        }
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
        self.read_for_session(token, session_id, |entry| {
            fs::read(&entry.path).map_err(|e| HostOpError::io(format!("read stored file: {e}")))
        })
    }

    /// Stream an upload (or stored file) with its filename and byte length without buffering it
    /// into RAM first. Keeps the upload protected against eviction while the read is in flight,
    /// and marks it consumed as soon as the consumer attempt finishes (whether accepted or
    /// rejected as malformed) so failed imports cannot permanently pin shared store capacity.
    pub fn read_file_with_meta_for_session<T, E>(
        &self,
        token: &str,
        session_id: &str,
        map_host_err: impl FnOnce(HostOpError) -> E,
        read: impl FnOnce(&StoredFile, fs::File) -> Result<T, E>,
    ) -> Result<T, E> {
        let entry = match self.get_for_session(token, session_id) {
            Some(e) => e,
            None => {
                return Err(map_host_err(HostOpError::invalid_input(
                    "unknown or expired upload_id / file token",
                )));
            }
        };
        let file = match fs::File::open(&entry.path) {
            Ok(f) => f,
            Err(e) => return Err(map_host_err(HostOpError::io(format!("open upload: {e}")))),
        };
        let result = read(&entry, file);
        if let Ok(mut inner) = self.inner.lock()
            && let Some(stored) = inner.entries.get_mut(token)
            && stored.session_id == session_id
            && matches!(stored.role, FileRole::Upload { consumed: false })
        {
            stored.role = FileRole::Upload { consumed: true };
        }
        result
    }

    /// Stream an upload into its final buffers. Only a successful read lowers its eviction priority.
    pub fn read_upload_for_session<T>(
        &self,
        token: &str,
        session_id: &str,
        read: impl FnOnce(fs::File, usize) -> Result<T, HostOpError>,
    ) -> Result<T, HostOpError> {
        self.read_for_session(token, session_id, |entry| {
            if !matches!(entry.role, FileRole::Upload { .. }) {
                return Err(HostOpError::invalid_input("expected an upload token"));
            }
            let file = fs::File::open(&entry.path)
                .map_err(|e| HostOpError::io(format!("open upload: {e}")))?;
            read(file, entry.size)
        })
        .map(|(_, result)| result)
    }

    fn read_for_session<T>(
        &self,
        token: &str,
        session_id: &str,
        read: impl FnOnce(&StoredFile) -> Result<T, HostOpError>,
    ) -> Result<(StoredFile, T), HostOpError> {
        let entry = self.get_for_session(token, session_id).ok_or_else(|| {
            HostOpError::invalid_input("unknown or expired upload_id / file token")
        })?;
        let result = read(&entry)?;
        if let Ok(mut inner) = self.inner.lock()
            && let Some(stored) = inner.entries.get_mut(token)
            && stored.session_id == session_id
            && matches!(stored.role, FileRole::Upload { consumed: false })
        {
            stored.role = FileRole::Upload { consumed: true };
        }
        Ok((entry, result))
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

/// The most of a store limit that one session's outputs may hold: two thirds, rounded up.
fn share(limit: usize) -> usize {
    limit - limit / 3
}

/// Total committed bytes held by unread uploads (never evictable by any session).
fn unconsumed_upload_bytes(inner: &StoreInner) -> usize {
    inner
        .entries
        .values()
        .filter(|e| matches!(e.role, FileRole::Upload { consumed: false }))
        .map(|e| e.size)
        .sum()
}

/// Total committed bytes that cannot be evicted to make room for `session_id`:
/// unread uploads from any session plus unfetched outputs belonging to other sessions.
/// Keeping streaming admission bounded against `protected + inflight <= max_total_bytes`
/// prevents a runaway export from exceeding the store's aggregate disk ceiling
/// before commit-time eviction runs.
fn protected_committed_bytes(inner: &StoreInner, session_id: &str) -> usize {
    inner
        .entries
        .values()
        .filter(|e| match e.role {
            FileRole::Upload { consumed: false } => true,
            FileRole::Output { fetched: false } => e.session_id != session_id,
            FileRole::Upload { consumed: true } | FileRole::Output { fetched: true } => false,
        })
        .map(|e| e.size)
        .sum()
}

/// Picks the entries to evict so `incoming` fits, or `None` when it cannot fit without taking an
/// unread upload or another session's unfetched output. An accepted upload is therefore still
/// there when its import runs. Expired entries are already gone.
///
/// The outputs of one session never hold more than their [`share`] of the store, so a session
/// that does not fetch its outputs leaves room for the others: its own oldest outputs go first.
/// Then, while the store is full, oldest first within each class:
/// 1. the caller's outputs, 2. the caller's consumed uploads, 3. other sessions' fetched outputs,
/// 4. other sessions' consumed uploads.
///
/// An abandoned session cannot block others for long: its entries expire after `MAX_FILE_AGE`
/// (`evict_expired` runs before every commit), and `revoke_session` drops them when the session
/// closes or the session table reaps it.
fn select_eviction_victims(
    inner: &StoreInner,
    (max_files, max_total_bytes): (usize, usize),
    incoming: &StoredFile,
) -> Option<Vec<String>> {
    let session_id = incoming.session_id.as_str();
    let mut files = inner.entries.len();
    let mut bytes = inner.total_bytes;
    let fits = |files: usize, bytes: usize| {
        files < max_files && bytes.saturating_add(incoming.size) <= max_total_bytes
    };
    let is_output = |e: &StoredFile| matches!(e.role, FileRole::Output { .. });
    let mut victims = Vec::new();
    if is_output(incoming) {
        let own_outputs: Vec<(&String, usize)> = inner
            .order
            .iter()
            .filter_map(|tok| Some((tok, inner.entries.get(tok)?)))
            .filter(|(_, e)| e.session_id == session_id && is_output(e))
            .map(|(tok, e)| (tok, e.size))
            .collect();
        let mut own_files = own_outputs.len();
        let mut own_bytes: usize = own_outputs.iter().map(|(_, size)| size).sum();
        for (tok, size) in own_outputs {
            if own_files < share(max_files)
                && own_bytes.saturating_add(incoming.size) <= share(max_total_bytes)
            {
                break;
            }
            victims.push(tok.clone());
            own_files -= 1;
            own_bytes -= size;
            files -= 1;
            bytes = bytes.saturating_sub(size);
        }
    }
    if fits(files, bytes) {
        return Some(victims);
    }
    let classes: [&dyn Fn(&StoredFile) -> bool; 4] = [
        &|e| e.session_id == session_id && is_output(e),
        &|e| e.session_id == session_id && e.role == FileRole::Upload { consumed: true },
        &|e| e.session_id != session_id && e.role == FileRole::Output { fetched: true },
        &|e| e.session_id != session_id && e.role == FileRole::Upload { consumed: true },
    ];
    for class in classes {
        for tok in &inner.order {
            let Some(entry) = inner.entries.get(tok).filter(|e| class(e)) else {
                continue;
            };
            if victims.contains(tok) {
                continue;
            }
            victims.push(tok.clone());
            files -= 1;
            bytes = bytes.saturating_sub(entry.size);
            if fits(files, bytes) {
                return Some(victims);
            }
        }
    }
    None
}

/// Drops entries whose file is gone (for example after the folder was removed), so they no
/// longer count against the store's limits.
fn forget_missing(inner: &mut StoreInner) {
    let StoreInner {
        entries,
        order,
        total_bytes,
        ..
    } = inner;
    entries.retain(|_, entry| {
        let present = fs::symlink_metadata(&entry.path).is_ok();
        if !present {
            *total_bytes = total_bytes.saturating_sub(entry.size);
        }
        present
    });
    order.retain(|tok| entries.contains_key(tok));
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

/// Creates a new `0700` folder. Fails if anything already sits at `path`, so a path someone
/// else created is never adopted.
fn create_private_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|e| format!("create file store dir: {e}"))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path).map_err(|e| format!("create file store dir: {e}"))
    }
}

/// Creates and locks `<dir>/.owner.lock`. The file is locked under a private name first and then
/// renamed, so a pruner never finds the owner lock file unlocked while its owner lives.
fn create_owner_lock(dir: &Path) -> Result<fs::File, String> {
    let staging = dir.join(format!("{OWNER_LOCK_FILE}.{}", generate_opaque_token()?));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&staging)
        .map_err(|e| format!("create file store lock: {e}"))?;
    let locked = file
        .try_lock()
        .map_err(|e| format!("lock file store: {e}"))
        .and_then(|()| {
            fs::rename(&staging, dir.join(OWNER_LOCK_FILE))
                .map_err(|e| format!("publish file store lock: {e}"))
        });
    if let Err(e) = locked {
        let _ = fs::remove_file(&staging);
        return Err(e);
    }
    Ok(file)
}

/// Whether `path` is still the file behind the held `lock` handle.
fn holds_lock_file(lock: &fs::File, path: &Path) -> bool {
    let Ok(on_disk) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        lock.metadata()
            .is_ok_and(|held| held.dev() == on_disk.dev() && held.ino() == on_disk.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = lock;
        on_disk.file_type().is_file()
    }
}

/// Removes `quire-srv-*` folders left behind by dead servers (e.g. `SIGKILL` or power loss). A
/// folder is abandoned when nobody holds its owner lock; this holds across PID namespaces.
fn prune_stale_temp_dirs(own_root: &Path) {
    let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with("quire-srv-")) else {
            continue;
        };
        if path == own_root {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_dir() && is_abandoned(&path, name, &meta) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn is_abandoned(dir: &Path, name: &str, meta: &fs::Metadata) -> bool {
    let path = dir.join(OWNER_LOCK_FILE);
    // Anyone can put a folder here, and opening a pipe named like the lock would wait forever.
    if fs::symlink_metadata(&path).is_ok_and(|lock| !lock.file_type().is_file()) {
        return false;
    }
    match fs::File::open(path) {
        Ok(lock) => lock.try_lock().is_ok(),
        // Folders from servers that predate the owner lock: fall back to the PID, but only for
        // folders untouched for longer than any entry can live.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let idle = meta
                .modified()
                .ok()
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age >= MAX_FILE_AGE);
            idle && legacy_owner_is_gone(name)
        }
        Err(_) => false,
    }
}

#[cfg(target_os = "linux")]
fn legacy_owner_is_gone(name: &str) -> bool {
    name.strip_prefix("quire-srv-")
        .and_then(|rest| rest.split_once('-'))
        .and_then(|(pid, _)| pid.parse::<u32>().ok())
        .is_some_and(|pid| pid != 0 && !Path::new(&format!("/proc/{pid}")).exists())
}

#[cfg(not(target_os = "linux"))]
fn legacy_owner_is_gone(_name: &str) -> bool {
    false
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
    fn streamed_reads_mark_only_successful_owned_uploads_consumed() {
        use std::io::{Read, Write};
        let store = FileStore::new().unwrap();
        let (token, entry) = store
            .put_from_writer("owner", "batch", "application/octet-stream", 3, |file| {
                file.write_all(b"abc").map(|_| 3)
            })
            .unwrap();
        let role = || store.get_for_session(&token, "owner").unwrap().role;
        assert!(
            store
                .read_upload_for_session::<()>(&token, "other", |_, _| unreachable!())
                .is_err()
        );
        assert!(
            store
                .read_upload_for_session::<()>(&token, "owner", |_, _| {
                    Err(HostOpError::invalid_input("invalid ranges"))
                })
                .is_err()
        );
        assert_eq!(role(), FileRole::Upload { consumed: false });
        for _ in 0..2 {
            let bytes = store
                .read_upload_for_session(&token, "owner", |mut file, size| {
                    let mut data = vec![0; size];
                    file.read_exact(&mut data).unwrap();
                    Ok(data)
                })
                .unwrap();
            assert_eq!(bytes, b"abc");
            assert_eq!(role(), FileRole::Upload { consumed: true });
        }
        assert_eq!(store.revoke_session("owner"), 1);
        assert!(!entry.path.exists());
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

        // 2. A single 90 B write from sid-a does not fit even after evicting all of sid-a's
        //    entries. While sid-b has not fetched its output the write is refused and nothing
        //    moves; once sid-b fetched it, the output may go.
        let refused = store.put_at(
            "sid-a",
            "big.pdf",
            "application/pdf",
            &[b'X'; 90],
            t0 + Duration::from_secs(5),
        );
        assert!(matches!(refused, Err(HostOpError::Busy(_))));
        for (tok, sid) in [(&tok_a3, "sid-a"), (&tok_a4, "sid-a"), (&tok_b, "sid-b")] {
            assert!(
                store
                    .get_for_session_at(tok, sid, t0 + Duration::from_secs(5))
                    .is_some(),
                "a refused write leaves the store unchanged"
            );
        }
        assert_eq!(fs::read_dir(store.root_dir()).unwrap().count(), 4);
        store.mark_fetched(&tok_b, "sid-b");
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
        assert!(matches!(
            refused,
            Err(StreamStoreError::Host(HostOpError::Busy(_)))
        ));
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
        assert!(matches!(
            too_big_concurrent,
            Err(StreamStoreError::Host(HostOpError::Busy(_)))
        ));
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
            "tok_a must NOT be evicted while bg's 70-byte upload is still unproven/in-flight"
        );
        assert!(store.get_for_session(&tok_c, "sid-c").is_some());
        store.mark_fetched(&tok_a, "sid-a");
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

        // 4. An aborted/truncated upload from Session A declaring > remaining capacity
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

        // Even while Session A holds a stalled inflight reservation, a concurrent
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
        // Session A fills the FileStore with generated preview/export Outputs. When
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

        // Session A downloaded its outputs, so another session may evict them.
        for tok in [&out_a1, &out_a2, &out_a3, &out_a4] {
            store.mark_fetched(tok, "sid-a");
        }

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
            "first Combine upload must survive staging the second upload"
        );
        assert!(store.get_for_session(&up_b2, "sid-b").is_some());

        // Consuming up_b1 makes Session B reclaim its OWN consumed upload BEFORE evicting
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
            "caller's own consumed upload must be evicted before other sessions' outputs"
        );
        assert!(
            store.get_for_session(&out_a3, "sid-a").is_some(),
            "other session's output must survive when caller has a consumed upload to evict"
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

    /// Tokens whose file is on disk, with their session and role, read straight from the store.
    fn snapshot(store: &FileStore) -> HashMap<String, (String, FileRole)> {
        let inner = store.inner.lock().unwrap();
        assert_eq!(inner.order.len(), inner.entries.len());
        assert_eq!(
            inner.total_bytes,
            inner.entries.values().map(|e| e.size).sum::<usize>()
        );
        inner
            .entries
            .iter()
            .filter(|(_, e)| e.path.is_file())
            .map(|(tok, e)| (tok.clone(), (e.session_id.clone(), e.role)))
            .collect()
    }

    #[test]
    fn store_keeps_other_sessions_pending_files_and_survives_folder_removal() {
        use quire_core::testkit::run_seeded;
        const SESSIONS: [&str; 3] = ["sid-a", "sid-b", "sid-c"];
        const MAX_FILES: usize = 6;
        const MAX_BYTES: usize = 120;
        run_seeded("file store sessions", 64, |_, rng| {
            let store = FileStore::with_limits(MAX_FILES, MAX_BYTES).unwrap();
            for _ in 0..60 {
                let sid = *rng.choose(&SESSIONS);
                let before = snapshot(&store);
                let own: Vec<&String> = before
                    .iter()
                    .filter(|(_, (owner, _))| owner == sid)
                    .map(|(tok, _)| tok)
                    .collect();
                let mut folder_removed = false;
                let stored = match rng.range(8) {
                    0 | 1 => {
                        let size = 1 + rng.range(50);
                        Some(store.put(sid, "out.pdf", "application/pdf", &vec![b'o'; size]))
                    }
                    2 | 3 => {
                        let size = 1 + rng.range(50);
                        Some(
                            store
                                .put_from_writer(
                                    sid,
                                    "in.epub",
                                    "application/epub+zip",
                                    size,
                                    |f| f.write_all(&vec![b'u'; size]).map(|()| size),
                                )
                                .map_err(|e| match e {
                                    StreamStoreError::Host(err) => err,
                                    StreamStoreError::Source(err) => panic!("writer failed: {err}"),
                                }),
                        )
                    }
                    4 if !own.is_empty() => {
                        let tok = (*rng.choose(&own)).clone();
                        match before[&tok].1 {
                            FileRole::Upload { .. } => {
                                store.read_bytes_for_session(&tok, sid).unwrap();
                            }
                            FileRole::Output { .. } => store.mark_fetched(&tok, sid),
                        }
                        None
                    }
                    5 if !own.is_empty() => {
                        assert!(store.touch_for_session(&(*rng.choose(&own)).clone(), sid));
                        None
                    }
                    6 if rng.bool_pct(30) => {
                        let _ = fs::remove_dir_all(store.root_dir());
                        folder_removed = true;
                        None
                    }
                    7 if rng.bool_pct(30) => {
                        store.revoke_session(sid);
                        None
                    }
                    _ => None,
                };
                let after = snapshot(&store);
                {
                    let inner = store.inner.lock().unwrap();
                    assert!(inner.entries.len() <= MAX_FILES);
                    // A session that fetches nothing still leaves room for the others.
                    let outputs = || {
                        inner.entries.values().filter(|e| {
                            e.session_id == sid && matches!(e.role, FileRole::Output { .. })
                        })
                    };
                    assert!(outputs().count() <= share(MAX_FILES));
                    assert!(outputs().map(|e| e.size).sum::<usize>() <= share(MAX_BYTES));
                }
                if folder_removed {
                    continue;
                }
                match &stored {
                    Some(Err(HostOpError::Busy(_))) => {
                        assert_eq!(after, before, "a refused write leaves the store unchanged");
                    }
                    Some(Err(err)) => panic!("write failed: {err}"),
                    Some(Ok((tok, entry))) => {
                        assert!(entry.path.is_file());
                        assert!(after.contains_key(tok));
                    }
                    None => {}
                }
                // No write makes an unread upload or another session's unfetched output
                // disappear. Closing a session drops its own files.
                for (tok, (owner, role)) in &before {
                    let pending = matches!(
                        role,
                        FileRole::Upload { consumed: false } | FileRole::Output { fetched: false }
                    );
                    let upload = matches!(role, FileRole::Upload { .. });
                    if pending && (owner != sid || (upload && stored.is_some())) {
                        assert!(after.contains_key(tok), "{owner} lost {role:?} to {sid}");
                        assert!(store.root.join(tok).is_file());
                    }
                }
            }
            // Entries whose file is gone never hold space: after a folder removal, writes that
            // fit the limits on their own always land.
            let gone_before = snapshot(&store).len();
            let _ = fs::remove_dir_all(store.root_dir());
            let fill = MAX_BYTES / MAX_FILES;
            for i in 0..MAX_FILES {
                let sid = SESSIONS[i % SESSIONS.len()];
                store
                    .put_from_writer(sid, "in.epub", "application/epub+zip", fill, |f| {
                        f.write_all(&vec![b'u'; fill]).map(|()| fill)
                    })
                    .unwrap_or_else(|_| {
                        panic!("upload {i} after folder removal ({gone_before} stale)")
                    });
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn removed_folder_is_recreated_private_and_never_adopted() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let store = FileStore::new().unwrap();
        let root = store.root_dir().to_path_buf();
        for _ in 0..2 {
            fs::remove_dir_all(&root).unwrap();
            let (tok, entry) = store
                .put("sid", "a.pdf", "application/pdf", b"pdf")
                .unwrap();
            assert!(entry.path.is_file());
            assert_eq!(
                fs::metadata(&root).unwrap().permissions().mode() & 0o777,
                0o700
            );
            let lock = fs::File::open(root.join(OWNER_LOCK_FILE)).unwrap();
            assert!(lock.try_lock().is_err(), "the owner lock is held again");
            assert_eq!(store.read_bytes_for_session(&tok, "sid").unwrap().1, b"pdf");
        }

        // A folder or link someone else put at the path is refused, not used.
        let elsewhere =
            std::env::temp_dir().join(format!("quire-test-{}", generate_opaque_token().unwrap()));
        fs::create_dir(&elsewhere).unwrap();
        fs::remove_dir_all(&root).unwrap();
        symlink(&elsewhere, &root).unwrap();
        assert!(matches!(
            store.put("sid", "b.pdf", "application/pdf", b"x"),
            Err(HostOpError::Io(_))
        ));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        fs::remove_file(&root).unwrap();
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            store.put("sid", "b.pdf", "application/pdf", b"x"),
            Err(HostOpError::Io(_))
        ));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn pruning_keeps_folders_whose_owner_lock_is_held() {
        // A PID that no process can have stands in for an owner in another PID namespace.
        let dir = |tag: &str| {
            let path = std::env::temp_dir().join(format!(
                "quire-srv-4294967295-{tag}{}",
                generate_opaque_token().unwrap()
            ));
            create_private_dir(&path).unwrap();
            path
        };
        let live = dir("live");
        let held = create_owner_lock(&live).unwrap();
        let killed = dir("killed");
        drop(create_owner_lock(&killed).unwrap());
        let unlocked_fresh = dir("fresh");
        // Another user can put anything here: opening a pipe would wait for a writer forever.
        #[cfg(unix)]
        let piped = {
            let piped = dir("piped");
            let made = std::process::Command::new("mkfifo")
                .arg(piped.join(OWNER_LOCK_FILE))
                .status();
            assert!(made.is_ok_and(|status| status.success()));
            piped
        };

        let store = FileStore::new().unwrap();
        assert!(
            live.is_dir(),
            "a folder whose owner holds the lock survives"
        );
        assert!(!killed.exists(), "a folder whose owner died is removed");
        assert!(
            unlocked_fresh.is_dir(),
            "a folder too new to have its lock is kept"
        );
        assert!(store.root_dir().is_dir());
        #[cfg(unix)]
        {
            assert!(piped.is_dir(), "a folder with no real lock is left alone");
            let _ = fs::remove_dir_all(&piped);
        }

        drop(held);
        prune_stale_temp_dirs(store.root_dir());
        assert!(!live.exists());
        let _ = fs::remove_dir_all(&unlocked_fresh);
    }

    #[test]
    fn bounded_output_writer_rejects_mid_stream_and_releases_inflight_reservation() {
        let store = FileStore::with_limits(8, 32 * 1024).unwrap();
        let mut chunks_written = 0usize;
        let Err(err) = store.put_output_from_writer::<(), std::io::Error>(
            "sess-1",
            "oversize.zip",
            "application/zip",
            |w| {
                let chunk = vec![0xABu8; 8 * 1024];
                for _ in 0..16 {
                    w.write_all(&chunk)?;
                    chunks_written += 1;
                }
                Ok(())
            },
        ) else {
            panic!("stream exceeding store total budget must fail mid-write");
        };
        assert!(
            matches!(err, StreamStoreError::Host(HostOpError::Busy(_))),
            "expected Busy store-full error, got: {err:?}"
        );
        assert!(
            chunks_written <= 4,
            "must stop before exceeding 32 KiB store cap (wrote {chunks_written} x 8 KiB chunks)"
        );
        assert_eq!(
            store.inflight_bytes(),
            0,
            "failed streaming output must release all inflight bytes via RAII"
        );
        // No leaked temporary files remain on disk (only .owner.lock).
        let remaining: Vec<_> = fs::read_dir(store.root_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name() != OWNER_LOCK_FILE)
            .collect();
        assert!(
            remaining.is_empty(),
            "failed streaming output must delete its temp file, found {} files",
            remaining.len()
        );
        store.cleanup();
    }

    #[test]
    fn bounded_output_writer_accounts_for_protected_committed_uploads() {
        let store = FileStore::with_limits(8, 32 * 1024).unwrap();
        // Fill 28 KiB of the 32 KiB cap with a protected (unconsumed) upload.
        let payload = vec![0x55u8; 28 * 1024];
        let (_tok, _stored) = store
            .put_from_writer::<std::io::Error>(
                "sess-1",
                "upload.epub",
                "application/epub+zip",
                payload.len(),
                |f| {
                    f.write_all(&payload)?;
                    Ok(payload.len())
                },
            )
            .expect("upload fits within 32 KiB cap");

        // Streaming a 16 KiB output must fail BEFORE writing past the remaining 4 KiB headroom.
        let mut bytes_accepted = 0usize;
        let Err(err) = store.put_output_from_writer::<(), std::io::Error>(
            "sess-1",
            "out.pdf",
            "application/pdf",
            |w| {
                let chunk = vec![0x77u8; 4 * 1024];
                for _ in 0..4 {
                    w.write_all(&chunk)?;
                    bytes_accepted += chunk.len();
                }
                Ok(())
            },
        ) else {
            panic!(
                "streaming output must reject once protected + inflight reaches max_total_bytes"
            );
        };
        assert!(matches!(err, StreamStoreError::Host(HostOpError::Busy(_))));
        assert!(
            bytes_accepted <= 4 * 1024,
            "must stop before exceeding 32 KiB aggregate disk cap (accepted {bytes_accepted} bytes)"
        );
        assert_eq!(store.inflight_bytes(), 0);
        store.cleanup();
    }

    #[test]
    fn failed_streamed_import_releases_upload_eviction_pin() {
        let store = FileStore::with_limits(4, 16 * 1024).unwrap();
        let bad_payload = vec![0xDEu8; 4 * 1024];
        // Fill all 4 file slots and all 16 KiB with malformed uploads whose streamed parse fails.
        for i in 0..4 {
            let sid = format!("bad-sess-{i}");
            let (tok, _) = store
                .put_from_writer::<std::io::Error>(
                    &sid,
                    "malformed.quire",
                    "application/octet-stream",
                    bad_payload.len(),
                    |f| {
                        f.write_all(&bad_payload)?;
                        Ok(bad_payload.len())
                    },
                )
                .expect("upload accepted");
            let err = store.read_file_with_meta_for_session::<(), &str>(
                &tok,
                &sid,
                |_| "host",
                |_entry, _file| Err("malformed archive"),
            );
            assert_eq!(err, Err("malformed archive"));
        }

        // Because the failed parse attempts released their eviction pins, a new session's valid
        // upload must evict a failed upload cleanly instead of failing with Busy.
        let good_payload = vec![0x42u8; 4 * 1024];
        let (tok_good, stored_good) = store
            .put_from_writer::<std::io::Error>(
                "good-sess",
                "valid.epub",
                "application/epub+zip",
                good_payload.len(),
                |f| {
                    f.write_all(&good_payload)?;
                    Ok(good_payload.len())
                },
            )
            .expect("valid upload must succeed after rejected uploads release eviction pins");
        assert_eq!(stored_good.size, good_payload.len());
        assert!(store.get_for_session(&tok_good, "good-sess").is_some());
        store.cleanup();
    }
}
