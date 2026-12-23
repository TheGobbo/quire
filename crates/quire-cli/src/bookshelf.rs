use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use quire_core::model::SourceKind;
use quire_core::session::{QuireSession, StructureReport};
use quire_core::sha256::Sha256Hasher;
#[cfg(test)]
use quire_core::sha256::sha256_bytes;

use crate::files::generate_opaque_token;
use crate::host::{HostOpError, PendingFile};

mod save;

const CHECKPOINT_WINDOW: usize = 8;
const AUTO_TAG: &str = "auto";
const MAX_COVER_CACHE_ENTRIES: usize = 64;
static SLUG_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookshelfEntry {
    pub project_id: String,
    #[serde(default)]
    pub book_key: String,
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<usize>,
    pub title: String,
    pub authors: Vec<String>,
    pub volume_count: usize,
    pub total_words: usize,
    pub saved_at_unix: u64,
    pub archive_bytes: usize,
    pub checkpoints: Vec<String>,
}

/// A session can replace only the revision of the same book it opened or last saved.
pub struct ActiveBook {
    pub project_id: String,
    pub book_key: String,
    revision: Option<ArchiveRevision>,
}

impl ActiveBook {
    pub fn matches(&self, project_id: &str) -> bool {
        project_id.eq_ignore_ascii_case(&self.project_id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ArchiveRevision {
    len: u64,
    hash: [u8; 32],
}

impl ArchiveRevision {
    #[cfg(test)]
    fn of(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len() as u64,
            hash: sha256_bytes(bytes),
        }
    }

    fn from_file(file: &mut File) -> Result<Self, std::io::Error> {
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(0))?;
        let hash = stream_sha256_reader(&mut *file)?;
        file.seek(SeekFrom::Start(0))?;
        Ok(Self { len, hash })
    }

    fn current(path: &Path) -> Result<Option<Self>, HostOpError> {
        let read_error = |e| HostOpError::io(format!("read current bookshelf project: {e}"));
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(read_error(e)),
        };
        Ok(Some(Self::from_file(&mut file).map_err(read_error)?))
    }
}

enum ShelfPayload<'a> {
    #[cfg(test)]
    Bytes(&'a [u8]),
    File {
        path: &'a Path,
        file: &'a mut File,
    },
}

struct ShelfArchive<'a> {
    payload: ShelfPayload<'a>,
    revision: ArchiveRevision,
}

impl<'a> ShelfArchive<'a> {
    #[cfg(test)]
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            payload: ShelfPayload::Bytes(bytes),
            revision: ArchiveRevision::of(bytes),
        }
    }

    fn from_locked_file(path: &'a Path, file: &'a mut File, revision: ArchiveRevision) -> Self {
        Self {
            payload: ShelfPayload::File { path, file },
            revision,
        }
    }

    fn len(&self) -> usize {
        self.revision.len as usize
    }

    fn stage_to(&mut self, target: &Path) -> Result<PendingFile, HostOpError> {
        match &mut self.payload {
            #[cfg(test)]
            ShelfPayload::Bytes(bytes) => PendingFile::write(target, bytes),
            ShelfPayload::File { path, file } => {
                PendingFile::link_or_copy_from_file(path, file, target)
            }
        }
    }
}

struct StagedTempArchive {
    path: PathBuf,
}

impl Drop for StagedTempArchive {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Clone, PartialEq, Eq)]
struct CoverCacheKey {
    book_key: String,
    len: u64,
    mtime_ns: u128,
    #[cfg(unix)]
    dev_ino: (u64, u64),
}

struct CoverCacheEntry {
    key: CoverCacheKey,
    png: Option<Vec<u8>>,
}

/// Persistent `.quire`-backed local Bookshelf bound to an injected root directory.
pub struct BookshelfStore {
    root: PathBuf,
    cover_epoch: AtomicU64,
    cover_cache: Mutex<HashMap<String, CoverCacheEntry>>,
}

impl BookshelfStore {
    pub fn new(root: PathBuf) -> Self {
        sweep_abandoned_staging(&root);
        Self {
            root,
            cover_epoch: AtomicU64::new(0),
            cover_cache: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self, acquire: fn(&File) -> std::io::Result<()>) -> Result<File, HostOpError> {
        crate::host::lock_store(&self.root, "bookshelf", acquire)
    }

    pub fn list(&self) -> Result<Vec<BookshelfEntry>, HostOpError> {
        let _guard = self.lock(File::lock_shared)?;
        Ok(list_bookshelf_in(&self.root))
    }

    pub fn save(
        &self,
        session: &mut QuireSession,
        project_id: Option<&str>,
        label: Option<&str>,
        active: Option<&ActiveBook>,
    ) -> Result<(BookshelfEntry, ActiveBook), HostOpError> {
        // Stream the archive directly to a staging file BEFORE taking the store write lock so
        // compression and disk I/O never block concurrent bookshelf reads or buffer 1 GiB in RAM.
        let (source_kind, page_count, title, authors, volume_count, total_words) = {
            let p = session.project().map_err(HostOpError::from_session)?;
            (
                p.source_kind(),
                p.pdf_source().map(|info| info.page_count),
                p.title().to_string(),
                p.authors().to_vec(),
                p.volumes.len(),
                p.work().map_or(0, |w| w.total_words()),
            )
        };
        if let Some(raw) = project_id {
            validate_slug_id(raw, "project_id")?;
        }
        fs::create_dir_all(&self.root)
            .map_err(|e| HostOpError::io(format!("create bookshelf dir: {e}")))?;
        let token = generate_opaque_token().map_err(HostOpError::io)?;
        let staged_path = self.root.join(format!(".stage-{token}.quire"));
        // Declare cleanup guard BEFORE `staged_file` so reverse drop order always closes and
        // unlocks `staged_file` before unlinking `staged_path` (required on Windows too).
        let _stage_guard = StagedTempArchive {
            path: staged_path.clone(),
        };
        let mut staged_file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&staged_path)
            .map_err(|e| HostOpError::io(format!("create bookshelf staging file: {e}")))?;
        // Hold an exclusive lock on the staging file all the way through `self.lock(File::lock)`
        // and `commit_bookshelf_save_at` so a sibling process sweeping abandoned `.stage-*.quire`
        // files on startup can never unlink an in-flight save in the window before commit.
        staged_file
            .try_lock()
            .map_err(|e| HostOpError::io(format!("lock bookshelf staging file: {e}")))?;
        {
            let mut writer = BufWriter::with_capacity(64 * 1024, &mut staged_file);
            session
                .export_project_archive_to_writer(false, &mut writer)
                .map_err(HostOpError::from_session)?;
            writer
                .flush()
                .map_err(|e| HostOpError::io(format!("flush bookshelf staging file: {e}")))?;
        }
        staged_file
            .sync_data()
            .map_err(|e| HostOpError::io(format!("sync bookshelf staging file: {e}")))?;
        let revision = ArchiveRevision::from_file(&mut staged_file)
            .map_err(|e| HostOpError::io(format!("hash bookshelf staging file: {e}")))?;

        let mut archive = ShelfArchive::from_locked_file(&staged_path, &mut staged_file, revision);
        let _guard = self.lock(File::lock)?;
        let expected = active.filter(|book| project_id.is_none_or(|id| book.matches(id)));
        let pid = match (project_id, expected) {
            (Some(id), _) => id.to_owned(),
            (None, Some(book)) => book.project_id.clone(),
            (None, None) => unique_bookshelf_slug(&self.root, &slugify_id(&title)),
        };
        // A named copy must never inherit an unrelated book's identity or pending deletes.
        if expected.is_none()
            && self
                .root
                .join(&pid)
                .try_exists()
                .map_err(|e| HostOpError::io(format!("check bookshelf project: {e}")))?
        {
            return Err(HostOpError::BookshelfChanged);
        }
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let entry = commit_bookshelf_save_at(
            &self.root,
            source_kind,
            page_count,
            title,
            authors,
            volume_count,
            total_words,
            &mut archive,
            pid,
            label,
            now_unix,
            expected,
        )?;
        let saved_revision = archive.revision;
        drop(staged_file);
        self.cover_epoch.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut cache) = self.cover_cache.lock() {
            cache.remove(&entry.project_id);
        }
        let active = ActiveBook {
            project_id: entry.project_id.clone(),
            book_key: entry.book_key.clone(),
            revision: Some(saved_revision),
        };
        Ok((entry, active))
    }

    pub fn open(
        &self,
        session: &mut QuireSession,
        project_id: &str,
        checkpoint: Option<&str>,
        book_key: Option<&str>,
    ) -> Result<(StructureReport, ActiveBook), HostOpError> {
        let (mut file, opened_rev, book_key, current) = {
            let _guard = self.lock(File::lock_shared)?;
            let key = checked_book_key(&self.root, project_id, book_key)?;
            let mut file = open_bookshelf_archive_in(&self.root, project_id, checkpoint)?;
            let opened_rev = ArchiveRevision::from_file(&mut file).map_err(|e| {
                HostOpError::io(format!("read bookshelf project '{project_id}': {e}"))
            })?;
            // A checkpoint restore may replace only the current copy observed on open.
            let current = if checkpoint.is_some() {
                ArchiveRevision::current(&self.root.join(project_id).join("current.quire"))?
            } else {
                None
            };
            (
                file,
                opened_rev,
                key.ok_or(HostOpError::BookshelfChanged)?,
                current,
            )
        };
        let active = ActiveBook {
            project_id: project_id.to_owned(),
            book_key,
            revision: if checkpoint.is_some() {
                current
            } else {
                Some(opened_rev)
            },
        };
        let _ = file.seek(SeekFrom::Start(0));
        let report = session
            .load_project_archive_from_reader(
                BufReader::with_capacity(64 * 1024, file),
                opened_rev.len,
            )
            .map_err(HostOpError::from_session)?;
        Ok((report, active))
    }

    /// Opens a saved bookshelf `.quire` archive (or checkpoint) for streaming download without
    /// buffering the whole file in memory.
    pub fn open_archive(
        &self,
        project_id: &str,
        checkpoint: Option<&str>,
        book_key: Option<&str>,
    ) -> Result<Option<(File, u64)>, HostOpError> {
        let _guard = self.lock(File::lock_shared)?;
        if book_key.is_some() {
            checked_book_key(&self.root, project_id, book_key)?;
        }
        let Some(file) = open_bookshelf_archive_opt_in(&self.root, project_id, checkpoint)? else {
            return Ok(None);
        };
        let len = file
            .metadata()
            .map_err(|e| HostOpError::io(format!("stat bookshelf project '{project_id}': {e}")))?
            .len();
        Ok(Some((file, len)))
    }

    /// Reads the raw `.quire` archive bytes for a saved bookshelf project (or checkpoint).
    #[cfg(test)]
    pub fn read_archive(
        &self,
        project_id: &str,
        checkpoint: Option<&str>,
        book_key: Option<&str>,
    ) -> Result<Option<Vec<u8>>, HostOpError> {
        let Some((mut file, len)) = self.open_archive(project_id, checkpoint, book_key)? else {
            return Ok(None);
        };
        let mut bytes = Vec::with_capacity(len as usize);
        file.read_to_end(&mut bytes)
            .map_err(|e| HostOpError::io(format!("read bookshelf project '{project_id}': {e}")))?;
        Ok(Some(bytes))
    }

    /// Seek the cover inside the saved archive without opening a live project or loading
    /// the manuscript and its other images. Results are cached in memory keyed by book identity,
    /// file size, modification timestamp, and (on Unix) device/inode so repeated Landing loads
    /// serve thumbnails in O(1) without serving stale artwork after overwrites or concurrent saves.
    pub fn cover(
        &self,
        project_id: &str,
        book_key: Option<&str>,
    ) -> Result<Option<Vec<u8>>, HostOpError> {
        validate_slug_id(project_id, "project_id")?;
        let epoch_before = self.cover_epoch.load(Ordering::Acquire);
        let opened = {
            let _guard = self.lock(File::lock_shared)?;
            let resolved_book_key = checked_book_key(&self.root, project_id, book_key)?;
            let path = self.root.join(project_id).join("current.quire");
            File::open(path).ok().map(|file| {
                let cache_key = (|| {
                    let meta = file.metadata().ok()?;
                    let mtime_ns = meta
                        .modified()
                        .ok()?
                        .duration_since(UNIX_EPOCH)
                        .ok()?
                        .as_nanos();
                    #[cfg(unix)]
                    let dev_ino = {
                        use std::os::unix::fs::MetadataExt;
                        (meta.dev(), meta.ino())
                    };
                    Some(CoverCacheKey {
                        book_key: resolved_book_key.unwrap_or_default(),
                        len: meta.len(),
                        mtime_ns,
                        #[cfg(unix)]
                        dev_ino,
                    })
                })();
                (file, cache_key)
            })
        };
        let Some((file, cache_key)) = opened else {
            return Ok(None);
        };
        if let Some(ref key) = cache_key
            && let Ok(cache) = self.cover_cache.lock()
            && let Some(entry) = cache.get(project_id)
            && entry.key == *key
        {
            return Ok(entry.png.clone());
        }
        let png = quire_core::archive::shelf_cover_png(file);
        if let Some(key) = cache_key
            && self.cover_epoch.load(Ordering::Acquire) == epoch_before
            && let Ok(mut cache) = self.cover_cache.lock()
        {
            // Re-verify epoch under the cache lock so a concurrent save/delete cannot be
            // overwritten by an older cover decode finishing late.
            if self.cover_epoch.load(Ordering::Acquire) == epoch_before {
                if cache.len() >= MAX_COVER_CACHE_ENTRIES && !cache.contains_key(project_id) {
                    cache.clear();
                }
                cache.insert(
                    project_id.to_owned(),
                    CoverCacheEntry {
                        key,
                        png: png.clone(),
                    },
                );
            }
        }
        Ok(png)
    }

    pub fn delete(&self, project_id: &str, book_key: Option<&str>) -> Result<bool, HostOpError> {
        let _guard = self.lock(File::lock)?;
        if book_key.is_some() {
            checked_book_key(&self.root, project_id, book_key)?;
        }
        let deleted = delete_from_bookshelf_in(&self.root, project_id)?;
        if deleted {
            self.cover_epoch.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut cache) = self.cover_cache.lock() {
                cache.remove(project_id);
            }
        }
        Ok(deleted)
    }
}

/// Removes orphaned `.stage-*.quire` temp files left behind by a crashed save.
/// Skips any staging file currently locked by an active concurrent save.
fn sweep_abandoned_staging(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(".stage-") || !name.ends_with(".quire") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        if let Ok(file) = OpenOptions::new().write(true).open(&path)
            && file.try_lock().is_ok()
        {
            drop(file);
            let _ = fs::remove_file(&path);
        }
    }
}

fn read_entry(dir: &Path) -> Result<Option<BookshelfEntry>, HostOpError> {
    let raw = match fs::read(dir.join("meta.json")) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(HostOpError::io(format!("read bookshelf metadata: {err}"))),
    };
    let mut entry: BookshelfEntry = serde_json::from_slice(&raw)
        .map_err(|err| HostOpError::io(format!("parse bookshelf metadata: {err}")))?;
    // Give pre-key books a stable identity without rewriting metadata on a read.
    // Their next save persists the same key, even when the title or contents change.
    if entry.book_key.is_empty() {
        entry.book_key = quire_core::sha256::sha256_hex(&raw);
    }
    Ok(Some(entry))
}

// Call under the same lock as the archive read, save or deletion.
fn checked_book_key(
    root: &Path,
    project_id: &str,
    expected: Option<&str>,
) -> Result<Option<String>, HostOpError> {
    validate_slug_id(project_id, "project_id")?;
    let dir = root.join(project_id);
    let actual = read_entry(&dir)?.map(|entry| entry.book_key);
    if expected.is_some() && actual.as_deref() != expected {
        return Err(HostOpError::BookshelfChanged);
    }
    Ok(actual)
}

fn list_bookshelf_in(root: &Path) -> Vec<BookshelfEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if let Ok(Some(mut meta)) = read_entry(&dir) {
            meta.checkpoints = list_checkpoints(&dir.join("checkpoints"));
            out.push(meta);
        }
    }
    out.sort_by(|a, b| {
        b.saved_at_unix
            .cmp(&a.saved_at_unix)
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    out
}

#[allow(clippy::too_many_arguments)]
fn commit_bookshelf_save_at(
    root: &Path,
    source_kind: SourceKind,
    page_count: Option<usize>,
    title: String,
    authors: Vec<String>,
    volume_count: usize,
    total_words: usize,
    archive: &mut ShelfArchive<'_>,
    pid: String,
    label: Option<&str>,
    now_unix: u64,
    expected: Option<&ActiveBook>,
) -> Result<BookshelfEntry, HostOpError> {
    let book_key = match checked_book_key(root, &pid, expected.map(|book| book.book_key.as_str()))?
    {
        Some(key) => key,
        None => generate_opaque_token().map_err(HostOpError::io)?,
    };
    let proj_dir = root.join(&pid);
    let current_path = proj_dir.join("current.quire");
    let existing = ArchiveRevision::current(&current_path)?;
    let unchanged = existing == Some(archive.revision);
    if !unchanged && expected.is_some_and(|book| existing != book.revision) {
        return Err(HostOpError::BookshelfChanged);
    }

    let cp_dir = proj_dir.join("checkpoints");
    let mut save = save::PendingSave::start(&proj_dir)?;
    let current = (!unchanged)
        .then(|| archive.stage_to(&current_path))
        .transpose()?;

    let (backup, tag) = plan_checkpoints(&cp_dir, existing, archive.revision, label);
    if backup {
        save.checkpoint(now_unix, AUTO_TAG, |path| {
            PendingFile::link_or_copy(&current_path, path)
        })?;
    }

    if let Some(tag) = tag {
        save.checkpoint(now_unix, &tag, |path| archive.stage_to(path))?;
    }

    let entry = BookshelfEntry {
        project_id: pid,
        book_key,
        source_kind,
        page_count,
        title,
        authors,
        volume_count,
        total_words,
        saved_at_unix: now_unix,
        archive_bytes: archive.len(),
        checkpoints: Vec::new(),
    };
    save.publish(entry, current)
}

fn open_bookshelf_archive_opt_in(
    root: &Path,
    project_id: &str,
    checkpoint: Option<&str>,
) -> Result<Option<File>, HostOpError> {
    validate_slug_id(project_id, "project_id")?;
    let proj_dir = root.join(project_id);
    let archive_path = match checkpoint {
        Some(cp) => {
            validate_checkpoint_name(cp)?;
            proj_dir.join("checkpoints").join(cp)
        }
        None => proj_dir.join("current.quire"),
    };
    match File::open(&archive_path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(HostOpError::io(format!(
            "read bookshelf project '{project_id}': {e}"
        ))),
    }
}

fn open_bookshelf_archive_in(
    root: &Path,
    project_id: &str,
    checkpoint: Option<&str>,
) -> Result<File, HostOpError> {
    open_bookshelf_archive_opt_in(root, project_id, checkpoint)?.ok_or_else(|| {
        HostOpError::invalid_input(format!(
            "bookshelf project '{project_id}' (or checkpoint) not found"
        ))
    })
}

#[cfg(test)]
fn read_bookshelf_archive_in(
    root: &Path,
    project_id: &str,
    checkpoint: Option<&str>,
) -> Result<Vec<u8>, HostOpError> {
    let mut file = open_bookshelf_archive_in(root, project_id, checkpoint)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| HostOpError::io(format!("read bookshelf project '{project_id}': {e}")))?;
    Ok(bytes)
}

fn delete_from_bookshelf_in(root: &Path, project_id: &str) -> Result<bool, HostOpError> {
    validate_slug_id(project_id, "project_id")?;
    let proj_dir = root.join(project_id);
    if !proj_dir.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&proj_dir)
        .map_err(|e| HostOpError::io(format!("delete bookshelf project: {e}")))?;
    Ok(true)
}

/// Allocates a non-colliding bookshelf slug when saving a new project without an explicit
/// `project_id`, preventing a newly imported PDF or book with the same title from silently
/// overwriting a different project already on the shelf.
fn unique_bookshelf_slug(root: &Path, base: &str) -> String {
    if !root.join(base).exists() {
        return base.to_string();
    }
    for n in 2u32..10_000 {
        let suffix = format!("-{n}");
        let max_prefix = 64usize.saturating_sub(suffix.len());
        let prefix = if base.len() > max_prefix {
            base[..max_prefix].trim_end_matches('-')
        } else {
            base
        };
        let candidate = format!("{prefix}{suffix}");
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    let seq = SLUG_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("project-{seq}")
}

enum ParsedCheckpoint<'a> {
    /// Current format: `cp-{unix_sec}-{seq:04}-{tag}.quire`.
    Sequenced {
        unix_sec: u64,
        seq: u32,
        tag: &'a str,
    },
    /// Legacy format: `cp-{unix_sec}-{tag}[-N|-latest].quire`.
    Legacy {
        unix_sec: u64,
        seq: u32,
        rest: &'a str,
    },
}

fn parse_checkpoint_name(name: &str) -> Option<ParsedCheckpoint<'_>> {
    let stem = name
        .strip_prefix("cp-")
        .and_then(|s| s.strip_suffix(".quire"))?;
    let (sec, rest) = stem.split_once('-')?;
    let unix_sec = sec.parse::<u64>().ok()?;
    if rest.is_empty() {
        return None;
    }
    if let Some((seq_str, tag)) = rest.split_once('-')
        && !seq_str.is_empty()
        && seq_str.bytes().all(|b| b.is_ascii_digit())
        && !tag.is_empty()
    {
        let seq = seq_str.parse::<u32>().unwrap_or(u32::MAX);
        return Some(ParsedCheckpoint::Sequenced { unix_sec, seq, tag });
    }
    let seq = match rest.rsplit_once('-') {
        Some((_, "latest")) => u32::MAX,
        Some((_, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            n.parse::<u32>().unwrap_or(u32::MAX)
        }
        _ => 1,
    };
    Some(ParsedCheckpoint::Legacy {
        unix_sec,
        seq,
        rest,
    })
}

fn checkpoint_has_tag(name: &str, tag: &str) -> bool {
    match parse_checkpoint_name(name) {
        Some(ParsedCheckpoint::Sequenced { tag: actual, .. }) => actual == tag,
        Some(ParsedCheckpoint::Legacy { rest, .. }) => {
            rest == tag
                || rest
                    .strip_prefix(tag)
                    .and_then(|s| s.strip_prefix('-'))
                    .is_some_and(|suffix| {
                        suffix == "latest"
                            || (!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
                    })
        }
        None => false,
    }
}

/// Order new restore points after all existing ones, even if the clock moves
/// backwards or a legacy "-latest" tag has used the last sequence number.
fn unique_checkpoint_name(cp_dir: &Path, now: u64, tag: &str) -> Result<String, HostOpError> {
    let read_error = |e| HostOpError::io(format!("list checkpoints: {e}"));
    let mut last = (now, 0);
    for item in fs::read_dir(cp_dir).map_err(read_error)? {
        let filename = item.map_err(read_error)?.file_name();
        if let Some(name) = filename.to_str() {
            last = last.max(checkpoint_age_key(name));
        }
    }
    let (seconds, sequence) = match last.1.checked_add(1) {
        Some(next) => (last.0, next),
        None => (
            last.0
                .checked_add(1)
                .ok_or_else(|| HostOpError::io("no available checkpoint name"))?,
            1,
        ),
    };
    Ok(format!("cp-{seconds}-{sequence:04}-{tag}.quire"))
}

/// Age key of a checkpoint filename: `(unix_sec, seq)`, larger is newer. Current filenames carry
/// an unambiguous monotonic sequence before the tag (`cp-{unix_sec}-{seq:04}-{tag}.quire`);
/// legacy filenames (`cp-{unix_sec}-{tag}[-N|-latest].quire`) fall back to their trailing suffix.
/// A name Quire did not write gets the oldest key.
fn checkpoint_age_key(name: &str) -> (u64, u32) {
    match parse_checkpoint_name(name) {
        Some(ParsedCheckpoint::Sequenced { unix_sec, seq, .. })
        | Some(ParsedCheckpoint::Legacy { unix_sec, seq, .. }) => (unix_sec, seq),
        None => (0, 0),
    }
}

/// Lists checkpoint filenames newest first.
fn list_checkpoints(cp_dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(cp_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| n.ends_with(".quire"))
        .collect();
    names.sort_by(|a, b| {
        checkpoint_age_key(b)
            .cmp(&checkpoint_age_key(a))
            .then_with(|| b.cmp(a))
    });
    names
}

fn retained_labels(names: &[String]) -> impl Iterator<Item = &String> {
    names
        .iter()
        .filter(|name| !checkpoint_has_tag(name, AUTO_TAG))
        .take(CHECKPOINT_WINDOW)
}

/// Decide both writes before staging either. A retry can find its label
/// behind an automatic backup, and a new label can evict the oldest one.
fn plan_checkpoints(
    dir: &Path,
    current: Option<ArchiveRevision>,
    incoming: ArchiveRevision,
    label: Option<&str>,
) -> (bool, Option<String>) {
    let names = list_checkpoints(dir);
    let mut labels: Vec<_> = retained_labels(&names).collect();
    let tag = label.and_then(sanitize_checkpoint_tag).filter(|tag| {
        !labels
            .iter()
            .any(|name| checkpoint_has_tag(name, tag) && checkpoint_matches(dir, name, incoming))
    });
    if tag.is_some() {
        labels.truncate(CHECKPOINT_WINDOW - 1);
    }
    // These labels and the newest automatic copy are guaranteed to survive.
    // Avoid scanning older rolling archives under the exclusive shelf lock.
    let latest_auto = names.iter().find(|name| checkpoint_has_tag(name, AUTO_TAG));
    let backup = current.is_some_and(|previous| {
        previous != incoming
            && !latest_auto
                .into_iter()
                .chain(labels)
                .any(|name| checkpoint_matches(dir, name, previous))
    });
    (backup, tag)
}

/// Reserve one rolling backup even when all eight label slots are occupied.
/// Keep the restore list newest first across both kinds of checkpoint.
fn checkpoint_retention(names: Vec<String>) -> (Vec<String>, Vec<String>) {
    if names.len() <= CHECKPOINT_WINDOW {
        return (names, Vec::new());
    }
    let mut labeled = retained_labels(&names).count();
    let mut automatic = (CHECKPOINT_WINDOW - labeled).max(1);
    names.into_iter().partition(|name| {
        let slots = if checkpoint_has_tag(name, AUTO_TAG) {
            &mut automatic
        } else {
            &mut labeled
        };
        if *slots == 0 {
            return false;
        }
        *slots -= 1;
        true
    })
}

fn prune_old_checkpoints(cp_dir: &Path, obsolete: Vec<String>) {
    for old in obsolete {
        let _ = fs::remove_file(cp_dir.join(old));
    }
}

fn stream_sha256_reader(mut reader: impl Read) -> std::io::Result<[u8; 32]> {
    let mut hasher = Sha256Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(hasher.finalize())
}

fn checkpoint_matches(cp_dir: &Path, name: &str, expected: ArchiveRevision) -> bool {
    let Ok(file) = File::open(cp_dir.join(name)) else {
        return false;
    };
    file.metadata().is_ok_and(|meta| meta.len() == expected.len)
        && stream_sha256_reader(file).is_ok_and(|hash| hash == expected.hash)
}

fn validate_slug_id(id: &str, field: &str) -> Result<(), HostOpError> {
    if !quire_core::library_rules::is_safe_path_segment(id, 80, false)
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(HostOpError::invalid_input(format!(
            "{field} must be 1..=80 ASCII letters, digits, '-' or '_' (not starting with '-' or using a reserved OS device name)"
        )));
    }
    Ok(())
}

fn validate_checkpoint_name(name: &str) -> Result<(), HostOpError> {
    if !quire_core::library_rules::is_safe_path_segment(name, 200, false)
        || !name.ends_with(".quire")
    {
        return Err(HostOpError::invalid_input("invalid checkpoint filename"));
    }
    Ok(())
}

fn slugify_id(raw: &str) -> String {
    let clean = quire_core::slugify_ascii(raw, 48);
    if clean.is_empty() {
        "untitled-book".to_string()
    } else if quire_core::library_rules::is_windows_reserved_name(&clean) {
        format!("{clean}-book")
    } else {
        clean
    }
}

fn sanitize_checkpoint_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = quire_core::slugify_ascii(trimmed, 48);
    if clean.is_empty() {
        Some("tagged".to_string())
    } else if clean == AUTO_TAG {
        // A user label must never enter rolling history. Slugs cannot contain '_'.
        Some("_auto".to_string())
    } else {
        Some(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    fn sample_session() -> QuireSession {
        let work = Work {
            metadata: WorkMetadata {
                title: "Lord of the Mysteries".into(),
                authors: vec!["Cuttlefish".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Original text before edit.".into(),
                )])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = QuireSession::new();
        let bytes = export_project_archive(&Project::from_work(work)).unwrap();
        s.load_project_archive(&bytes).unwrap();
        s
    }

    #[test]
    fn bookshelf_saves_checkpoints_reopens_and_deletes_cleanly() {
        let tmp = std::env::temp_dir().join(format!("quire-bookshelf-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());

        let mut s1 = sample_session();
        let (first, active) = store.save(&mut s1, Some("lotm-bind"), None, None).unwrap();
        assert_eq!(first.project_id, "lotm-bind");
        assert!(first.checkpoints.is_empty());

        // Saving identical bytes again must NOT create a duplicate checkpoint.
        let (dup, active) = store
            .save(&mut s1, Some("lotm-bind"), None, Some(&active))
            .unwrap();
        assert!(
            dup.checkpoints.is_empty(),
            "identical re-save must not spawn redundant checkpoints"
        );

        // Edit text and save a tagged second revision -> prior unsnapshotted state is preserved
        // as an `auto` checkpoint and the new revised state is snapshotted under `after-edit`.
        s1.edit_block(NodeId(1), 0, "Revised craft copy.".into())
            .unwrap();
        let (second, active) = store
            .save(
                &mut s1,
                Some("lotm-bind"),
                Some("after-edit"),
                Some(&active),
            )
            .unwrap();
        assert_eq!(second.checkpoints.len(), 2);
        assert!(
            checkpoint_has_tag(&second.checkpoints[0], "after-edit"),
            "newest checkpoint must carry the explicit tag: {:?}",
            second.checkpoints
        );
        assert!(
            checkpoint_has_tag(&second.checkpoints[1], "auto"),
            "prior untagged save must be preserved under auto: {:?}",
            second.checkpoints
        );

        // Explicitly tagging an unchanged project still records a named checkpoint,
        // and repeating the exact same tag on unchanged bytes does not flood history.
        let (tagged_same, active) = store
            .save(&mut s1, Some("lotm-bind"), Some("pre-print"), Some(&active))
            .unwrap();
        assert_eq!(tagged_same.checkpoints.len(), 3);
        assert!(
            tagged_same
                .checkpoints
                .iter()
                .any(|c| c.contains("pre-print")),
            "explicit tag on unchanged bytes should create a checkpoint: {:?}",
            tagged_same.checkpoints
        );
        let (tagged_repeat, _) = store
            .save(&mut s1, Some("lotm-bind"), Some("pre-print"), Some(&active))
            .unwrap();
        assert_eq!(
            tagged_repeat.checkpoints.len(),
            3,
            "repeating the exact same tag on unchanged bytes must not push out older checkpoints"
        );

        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].project_id, "lotm-bind");

        // Fresh session restores the latest saved copy.
        let mut s2 = QuireSession::new();
        store.open(&mut s2, "lotm-bind", None, None).unwrap();
        assert_eq!(
            s2.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
            "Revised craft copy."
        );

        // Restoring `after-edit` restores the revised state that was tagged, while restoring
        // `auto` rolls back to the original untagged save.
        let mut s3 = QuireSession::new();
        store
            .open(&mut s3, "lotm-bind", Some(&second.checkpoints[0]), None)
            .unwrap();
        assert_eq!(
            s3.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
            "Revised craft copy."
        );
        let mut s4 = QuireSession::new();
        store
            .open(&mut s4, "lotm-bind", Some(&second.checkpoints[1]), None)
            .unwrap();
        assert_eq!(
            s4.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
            "Original text before edit."
        );

        assert!(store.delete("lotm-bind", None).unwrap());
        assert!(store.list().unwrap().is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn independent_stores_allow_one_writer_per_revision() {
        let tmp = std::env::temp_dir().join(format!("quire-bookshelf-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());
        store
            .save(&mut sample_session(), Some("book"), None, None)
            .unwrap();
        let sessions = ["Left", "Right"].map(|text| {
            let shelf = BookshelfStore::new(tmp.clone());
            let mut session = QuireSession::new();
            let (_, active) = shelf.open(&mut session, "book", None, None).unwrap();
            session.edit_block(NodeId(1), 0, text.into()).unwrap();
            (shelf, session, active)
        });

        let ready = &std::sync::Barrier::new(2);
        let results = std::thread::scope(|scope| {
            let writes = sessions.map(|(shelf, mut session, active)| {
                scope.spawn(move || {
                    ready.wait();
                    shelf
                        .save(&mut session, Some("book"), None, Some(&active))
                        .map(|_| ())
                })
            });
            writes.map(|write| write.join().unwrap())
        });
        assert!(results.contains(&Ok(())), "{results:?}");
        assert!(
            results.contains(&Err(HostOpError::BookshelfChanged)),
            "{results:?}"
        );
        assert_eq!(store.list().unwrap()[0].checkpoints.len(), 1);
        let _ = fs::remove_dir_all(tmp);
    }

    #[test]
    #[cfg(unix)]
    fn a_refused_checkpoint_leaves_the_saved_revision_open_for_retry() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("quire-shelf-refused-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());
        let mut session = sample_session();
        let (entry, active) = store
            .save(&mut session, Some("book"), Some("first"), None)
            .unwrap();
        let current = tmp.join("book/current.quire");
        let checkpoint_dir = tmp.join("book/checkpoints");
        let saved = fs::read(&current).unwrap();
        session.edit_block(NodeId(1), 0, "New text".into()).unwrap();

        let permissions = fs::metadata(&checkpoint_dir).unwrap().permissions();
        fs::set_permissions(&checkpoint_dir, fs::Permissions::from_mode(0o500)).unwrap();
        // A privileged test runner may bypass the read-only directory.
        let denied = File::create(checkpoint_dir.join("probe")).is_err();
        let result = store.save(&mut session, None, Some("second"), Some(&active));
        fs::set_permissions(&checkpoint_dir, permissions).unwrap();
        if denied {
            assert!(result.is_err());
            assert_eq!(fs::read(&current).unwrap(), saved);
            assert_eq!(store.list().unwrap()[0].checkpoints, entry.checkpoints);
            let (updated, _) = store
                .save(&mut session, None, Some("second"), Some(&active))
                .unwrap();
            assert_eq!(updated.checkpoints.len(), 2);
            assert_ne!(fs::read(&current).unwrap(), saved);
        }
        let _ = fs::remove_dir_all(tmp);
    }

    #[test]
    fn a_failed_final_rename_rolls_back_metadata_and_does_not_prune_old_checkpoints() {
        let tmp = std::env::temp_dir().join(format!("quire-shelf-rollback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());
        let mut session = sample_session();
        let mut active = None;
        for i in 0..CHECKPOINT_WINDOW {
            let (_, next) = store
                .save(
                    &mut session,
                    Some("book"),
                    Some(&i.to_string()),
                    active.as_ref(),
                )
                .unwrap();
            active = Some(next);
        }
        let dir = tmp.join("book");
        let before = store.list().unwrap().remove(0);
        let meta = fs::read(dir.join("meta.json")).unwrap();
        let saved = fs::read(dir.join("current.quire")).unwrap();
        assert_eq!(before.checkpoints.len(), CHECKPOINT_WINDOW);
        let mut pending = save::PendingSave::start(&dir).unwrap();
        pending
            .checkpoint(1, AUTO_TAG, |path| PendingFile::write(path, &saved))
            .unwrap();
        pending
            .checkpoint(1, "test", |path| PendingFile::write(path, b"trial"))
            .unwrap();
        let mut changed = before.clone();
        changed.title = "Not published".into();
        // Renaming a file onto an existing directory fails on every host.
        let blocked = PendingFile::write(&dir.join("checkpoints"), b"trial").unwrap();
        assert!(pending.publish(changed, Some(blocked)).is_err());
        assert_eq!(fs::read(dir.join("meta.json")).unwrap(), meta);
        assert_eq!(fs::read(dir.join("current.quire")).unwrap(), saved);
        assert_eq!(store.list().unwrap()[0].checkpoints, before.checkpoints);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        let _ = fs::remove_dir_all(tmp);
    }

    #[test]
    fn new_checkpoints_stay_newest_after_clock_rollback_and_legacy_saturation() {
        let tmp = std::env::temp_dir().join(format!("quire-shelf-clock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("cp-800-auto-latest.quire"), b"old").unwrap();
        for i in 1..=CHECKPOINT_WINDOW * 2 {
            let name = unique_checkpoint_name(&tmp, 800 - i as u64, "draft").unwrap();
            fs::write(tmp.join(&name), i.to_string()).unwrap();
            let (_, obsolete) = checkpoint_retention(list_checkpoints(&tmp));
            prune_old_checkpoints(&tmp, obsolete);
            assert_eq!(list_checkpoints(&tmp)[0], name);
        }
        let _ = fs::remove_dir_all(tmp);
    }

    #[test]
    fn a_checkpoint_can_recover_a_missing_current_file() {
        let tmp =
            std::env::temp_dir().join(format!("quire-bookshelf-recover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());
        let (entry, _) = store
            .save(&mut sample_session(), Some("book"), Some("backup"), None)
            .unwrap();
        let path = tmp.join("book/current.quire");
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let mut session = QuireSession::new();
        let (_, active) = store
            .open(&mut session, "book", Some(&entry.checkpoints[0]), None)
            .unwrap();
        store
            .save(&mut session, Some("book"), None, Some(&active))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        let _ = fs::remove_dir_all(tmp);
    }

    #[test]
    fn same_second_checkpoints_order_and_prune_by_sequence_not_by_filename() {
        let tmp = std::env::temp_dir().join(format!(
            "quire-bookshelf-same-second-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let proj_dir = tmp.join("book");
        let cp_dir = proj_dir.join("checkpoints");
        fs::create_dir_all(&cp_dir).unwrap();

        // Twelve checkpoints in one second, written oldest first. Each holds its own index.
        let sec = 1_700_000_000u64;
        let mut written = Vec::new();
        for i in 1..=12u8 {
            let name = unique_checkpoint_name(&cp_dir, sec, "pre-print").unwrap();
            fs::write(cp_dir.join(&name), [i]).unwrap();
            written.push(name);
        }
        assert_eq!(written[0], format!("cp-{sec}-0001-pre-print.quire"));
        assert_eq!(written[1], format!("cp-{sec}-0002-pre-print.quire"));
        assert_eq!(written[11], format!("cp-{sec}-0012-pre-print.quire"));

        // Newest first is the exact reverse of the write order.
        let newest_first: Vec<String> = written.iter().rev().cloned().collect();
        assert_eq!(list_checkpoints(&cp_dir), newest_first);

        // An earlier second sorts older and a later second newer, whatever the suffix or format.
        fs::write(cp_dir.join(format!("cp-{}-auto-999.quire", sec - 1)), [0]).unwrap();
        fs::write(cp_dir.join(format!("cp-{}-0001-auto.quire", sec + 1)), [13]).unwrap();
        let listed = list_checkpoints(&cp_dir);
        assert_eq!(
            listed.first().unwrap(),
            &format!("cp-{}-0001-auto.quire", sec + 1)
        );
        assert_eq!(
            listed.last().unwrap(),
            &format!("cp-{}-auto-999.quire", sec - 1)
        );
        fs::remove_file(cp_dir.join(format!("cp-{}-auto-999.quire", sec - 1))).unwrap();
        fs::remove_file(cp_dir.join(format!("cp-{}-0001-auto.quire", sec + 1))).unwrap();

        // A repeated tagged save of unchanged bytes compares against the true latest
        // checkpoint (`0012`), so it adds nothing and prunes nothing.
        let latest_bytes = [12u8];
        fs::write(proj_dir.join("current.quire"), latest_bytes).unwrap();
        let entry = commit_bookshelf_save_at(
            &tmp,
            SourceKind::default(),
            None,
            "Book".into(),
            Vec::new(),
            1,
            0,
            &mut ShelfArchive::new(&latest_bytes),
            "book".into(),
            Some("pre-print"),
            sec,
            None,
        )
        .unwrap();
        assert_eq!(entry.checkpoints, newest_first);

        // Pruning to eight drops the four oldest (`0001`..`0004`).
        let (_, obsolete) = checkpoint_retention(list_checkpoints(&cp_dir));
        prune_old_checkpoints(&cp_dir, obsolete);
        assert_eq!(list_checkpoints(&cp_dir), newest_first[..CHECKPOINT_WINDOW]);
        for dropped in &written[..4] {
            assert!(!cp_dir.join(dropped).exists(), "{dropped} should be pruned");
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rapid_same_second_saves_past_max_checkpoints_retain_exact_eight_newest() {
        let tmp = std::env::temp_dir().join(format!(
            "quire-bookshelf-rapid-unlabeled-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let sec = 1_700_000_000u64;

        // Initial save (`REV_0`) followed by 11 rapid unlabeled saves (`REV_1`..`REV_11`) in the
        // exact same Unix second -> 11 checkpoints created, rolling window of CHECKPOINT_WINDOW (8).
        let mut last_entry = None;
        for rev in 0..=11usize {
            let payload = format!("REV_{rev}");
            last_entry = Some(
                commit_bookshelf_save_at(
                    &tmp,
                    SourceKind::default(),
                    None,
                    "Rapid Book".into(),
                    Vec::new(),
                    1,
                    rev,
                    &mut ShelfArchive::new(payload.as_bytes()),
                    "rapid-book".into(),
                    None,
                    sec,
                    None,
                )
                .unwrap(),
            );
        }
        let entry = last_entry.unwrap();
        assert_eq!(entry.checkpoints.len(), CHECKPOINT_WINDOW);

        // Current archive holds REV_11; retained checkpoints newest-first hold REV_10 down to REV_3.
        let current = read_bookshelf_archive_in(&tmp, "rapid-book", None).unwrap();
        assert_eq!(current, b"REV_11");

        let restored: Vec<String> = entry
            .checkpoints
            .iter()
            .map(|cp| {
                String::from_utf8(read_bookshelf_archive_in(&tmp, "rapid-book", Some(cp)).unwrap())
                    .unwrap()
            })
            .collect();
        let expected: Vec<String> = (3..=10).rev().map(|r| format!("REV_{r}")).collect();
        assert_eq!(
            restored, expected,
            "rapid same-second saves past CHECKPOINT_WINDOW must retain REV_10..=REV_3: {:?}",
            entry.checkpoints
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn routine_saves_preserve_labels_and_the_latest_unlabelled_revisions() {
        let root = std::env::temp_dir().join(format!("quire-shelf-labels-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for labels in 0..=CHECKPOINT_WINDOW {
            let id = format!("book-{labels}");
            let dir = root.join(&id);
            let write = |revision: usize, label: Option<&str>| {
                commit_bookshelf_save_at(
                    &root,
                    SourceKind::default(),
                    None,
                    "Book".into(),
                    Vec::new(),
                    1,
                    0,
                    &mut ShelfArchive::new(&[revision as u8]),
                    id.clone(),
                    label,
                    100,
                    None,
                )
                .unwrap()
            };
            let mut named = Vec::new();
            for i in 0..labels {
                let label = ["proof", "auto", "not-auto", "auto-2"][i % 4];
                named.push(write(i, Some(label)).checkpoints[0].clone());
            }
            named.reverse();
            for revision in labels..labels + CHECKPOINT_WINDOW + 3 {
                let entry = write(revision, None);
                let names = entry.checkpoints;
                assert_eq!(names, read_entry(&dir).unwrap().unwrap().checkpoints);
                assert_eq!(names, list_checkpoints(&dir.join("checkpoints")));
                assert!(
                    names.ends_with(&named),
                    "lost a label on save {revision}: {names:?}"
                );
                let automatic = (revision - labels).min((CHECKPOINT_WINDOW - labels).max(1));
                assert_eq!(names.len(), labels + automatic);
                let versions: Vec<_> = names
                    .iter()
                    .map(|name| {
                        read_bookshelf_archive_in(&root, &id, Some(name)).unwrap()[0] as usize
                    })
                    .collect();
                let expected: Vec<_> = (revision - automatic..revision)
                    .rev()
                    .chain((0..labels).rev())
                    .collect();
                assert_eq!(versions, expected);
                assert_eq!(
                    read_bookshelf_archive_in(&root, &id, None).unwrap(),
                    [revision as u8]
                );
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn saving_restored_labels_keeps_the_displaced_book_recoverable() {
        let root = std::env::temp_dir().join(format!("quire-shelf-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = BookshelfStore::new(root.clone());
        for count in (1..=CHECKPOINT_WINDOW).rev() {
            let id = format!("book-{count}");
            let mut session = sample_session();
            let mut active = None;
            for n in 0..count {
                session
                    .edit_block(NodeId(1), 0, format!("Label {n}"))
                    .unwrap();
                let (_, next) = store
                    .save(
                        &mut session,
                        Some(&id),
                        Some(&format!("proof-{n}")),
                        active.as_ref(),
                    )
                    .unwrap();
                active = Some(next);
            }
            session
                .edit_block(NodeId(1), 0, "Latest work".into())
                .unwrap();
            let (book, _) = store
                .save(&mut session, None, None, active.as_ref())
                .unwrap();
            let read = |cp: Option<&str>| {
                store
                    .read_archive(&id, cp, Some(&book.book_key))
                    .unwrap()
                    .unwrap()
            };
            let latest = read(None);
            assert_eq!(book.checkpoints.len(), count);
            // A second restore must not replace the only backup with a duplicate of a label.
            for (n, name) in (0..count).rev().zip(&book.checkpoints) {
                let requested = read(Some(name));
                let (_, opened) = store
                    .open(&mut session, &id, Some(name), Some(&book.book_key))
                    .unwrap();
                let (saved, next) = store.save(&mut session, None, None, Some(&opened)).unwrap();
                assert_eq!(read(None), requested);
                assert!(
                    book.checkpoints
                        .iter()
                        .all(|cp| saved.checkpoints.contains(cp))
                );
                assert!(
                    saved.checkpoints.iter().any(|cp| read(Some(cp)) == latest),
                    "lost the displaced revision after restoring {name} with {count} labels"
                );
                // A retry after the automatic backup moved to the front must
                // not spend another label slot on the same name and bytes.
                let tag = format!("proof-{n}");
                let (retry, next) = store
                    .save(&mut session, None, Some(&tag), Some(&next))
                    .unwrap();
                assert_eq!(retry.checkpoints, saved.checkpoints);
                active = Some(next);
            }

            // The oldest label is now current. A new label can evict that name,
            // but the revision it names must still be recoverable.
            let outgoing = read(None);
            session
                .edit_block(NodeId(1), 0, "New proof".into())
                .unwrap();
            let (saved, _) = store
                .save(&mut session, None, Some("new-proof"), active.as_ref())
                .unwrap();
            assert!(
                saved
                    .checkpoints
                    .iter()
                    .any(|cp| read(Some(cp)) == outgoing)
            );
            assert_eq!(
                saved.checkpoints,
                read_entry(&root.join(&id)).unwrap().unwrap().checkpoints
            );
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mixed_labeled_same_second_saves_preserve_chronological_order_and_prune_oldest() {
        let tmp = std::env::temp_dir().join(format!(
            "quire-bookshelf-mixed-labels-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let sec = 1_700_000_000u64;

        // 9 labeled saves in one second: `draft-9` (cp 0001 with V1), `draft-9` (cp 0002 with V2),
        // `zebra` (cp 0003 with V3), and 6 `final` saves (cp 0004..0009 with V4..V9).
        // `draft-9` must NOT outrank later saves or survive pruning, and each tag holds its own state.
        let sequence = [
            ("V1", "draft-9"),
            ("V2", "draft-9"),
            ("V3", "zebra"),
            ("V4", "final"),
            ("V5", "final"),
            ("V6", "final"),
            ("V7", "final"),
            ("V8", "final"),
            ("V9", "final"),
        ];
        let mut last_entry = None;
        for (payload, label) in sequence {
            last_entry = Some(
                commit_bookshelf_save_at(
                    &tmp,
                    SourceKind::default(),
                    None,
                    "Labeled Book".into(),
                    Vec::new(),
                    1,
                    10,
                    &mut ShelfArchive::new(payload.as_bytes()),
                    "labeled-book".into(),
                    Some(label),
                    sec,
                    None,
                )
                .unwrap(),
            );
        }
        let entry = last_entry.unwrap();
        let expected_names = vec![
            format!("cp-{sec}-0009-final.quire"),
            format!("cp-{sec}-0008-final.quire"),
            format!("cp-{sec}-0007-final.quire"),
            format!("cp-{sec}-0006-final.quire"),
            format!("cp-{sec}-0005-final.quire"),
            format!("cp-{sec}-0004-final.quire"),
            format!("cp-{sec}-0003-zebra.quire"),
            format!("cp-{sec}-0002-draft-9.quire"),
        ];
        assert_eq!(entry.checkpoints, expected_names);

        let restored: Vec<String> = entry
            .checkpoints
            .iter()
            .map(|cp| {
                String::from_utf8(
                    read_bookshelf_archive_in(&tmp, "labeled-book", Some(cp)).unwrap(),
                )
                .unwrap()
            })
            .collect();
        assert_eq!(restored, ["V9", "V8", "V7", "V6", "V5", "V4", "V3", "V2"]);
        assert!(
            !tmp.join("labeled-book")
                .join("checkpoints")
                .join(format!("cp-{sec}-0001-draft-9.quire"))
                .exists(),
            "oldest checkpoint 0001-draft-9 must be pruned first"
        );

        // One more save (`V10`, `final`) prunes `0002-draft-9` next, keeping `0010-final`..`0003-zebra`.
        let next = commit_bookshelf_save_at(
            &tmp,
            SourceKind::default(),
            None,
            "Labeled Book".into(),
            Vec::new(),
            1,
            10,
            &mut ShelfArchive::new(b"V10"),
            "labeled-book".into(),
            Some("final"),
            sec,
            None,
        )
        .unwrap();
        assert_eq!(
            next.checkpoints.first().unwrap(),
            &format!("cp-{sec}-0010-final.quire")
        );
        assert_eq!(
            next.checkpoints.last().unwrap(),
            &format!("cp-{sec}-0003-zebra.quire")
        );
        assert_eq!(
            read_bookshelf_archive_in(&tmp, "labeled-book", Some(&next.checkpoints[0])).unwrap(),
            b"V10"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tagged_checkpoint_restores_tagged_state_and_preserves_prior_untagged_save() {
        use quire_core::session::TypographyPatch;

        let tmp = std::env::temp_dir().join(format!(
            "quire-bookshelf-tagged-restore-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());

        // 1. Save untagged at font 10pt -> current = 10pt, no checkpoints yet.
        let mut session = sample_session();
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_size_pt: Some(10.0),
                    ..Default::default()
                },
            )
            .unwrap();
        let (s1, active) = store
            .save(&mut session, Some("qa-book"), None, None)
            .unwrap();
        assert!(s1.checkpoints.is_empty());

        // 2. Set font 12pt and save with tag "before-nudge" -> backs up 10pt as `auto` and
        //    snapshots 12pt under `before-nudge`.
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_size_pt: Some(12.0),
                    ..Default::default()
                },
            )
            .unwrap();
        let (s2, active) = store
            .save(
                &mut session,
                Some("qa-book"),
                Some("before-nudge"),
                Some(&active),
            )
            .unwrap();
        assert_eq!(s2.checkpoints.len(), 2);
        assert!(checkpoint_has_tag(&s2.checkpoints[0], "before-nudge"));
        assert!(checkpoint_has_tag(&s2.checkpoints[1], "auto"));

        // 3. Set font 14pt and save untagged -> 12pt is already the latest checkpoint
        //    (`before-nudge`), so no duplicate `auto` copy is created and current = 14pt.
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_size_pt: Some(14.0),
                    leading_pt: Some(18.0),
                    ..Default::default()
                },
            )
            .unwrap();
        let (s3, _) = store.save(&mut session, None, None, Some(&active)).unwrap();
        assert_eq!(s3.checkpoints, s2.checkpoints);

        // 4. Restoring `before-nudge` opens 12pt, restoring `auto` opens 10pt, and opening
        //    current opens 14pt.
        let mut restored_tag = QuireSession::new();
        store
            .open(&mut restored_tag, "qa-book", Some(&s3.checkpoints[0]), None)
            .unwrap();
        assert!(
            (restored_tag
                .get_volume_settings(1)
                .unwrap()
                .layout
                .font_size_pt
                - 12.0)
                .abs()
                < 1e-6,
            "restoring `before-nudge` must reopen the 12pt state that was tagged"
        );

        let mut restored_auto = QuireSession::new();
        store
            .open(
                &mut restored_auto,
                "qa-book",
                Some(&s3.checkpoints[1]),
                None,
            )
            .unwrap();
        assert!(
            (restored_auto
                .get_volume_settings(1)
                .unwrap()
                .layout
                .font_size_pt
                - 10.0)
                .abs()
                < 1e-6,
            "prior untagged 10pt save must remain restorable via `auto` checkpoint"
        );

        let mut restored_current = QuireSession::new();
        store
            .open(&mut restored_current, "qa-book", None, None)
            .unwrap();
        assert!(
            (restored_current
                .get_volume_settings(1)
                .unwrap()
                .layout
                .font_size_pt
                - 14.0)
                .abs()
                < 1e-6
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn checkpoint_tag_sanitization_handles_whitespace_and_non_ascii() {
        assert_eq!(sanitize_checkpoint_tag(""), None);
        assert_eq!(sanitize_checkpoint_tag("   \t\n  "), None);
        assert_eq!(
            sanitize_checkpoint_tag("  Before Nudge! "),
            Some("before-nudge".to_string())
        );
        assert_eq!(
            sanitize_checkpoint_tag("日本語"),
            Some("tagged".to_string())
        );
        assert_eq!(sanitize_checkpoint_tag("!!!"), Some("tagged".to_string()));
        assert_eq!(sanitize_checkpoint_tag(&"a".repeat(80)).unwrap().len(), 48);

        let tmp = std::env::temp_dir().join(format!(
            "quire-bookshelf-tag-sanitize-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let sec = 1_700_000_000u64;

        // Whitespace-only label on initial save is treated as unlabeled (no `untitled-book` tag).
        let e1 = commit_bookshelf_save_at(
            &tmp,
            SourceKind::default(),
            None,
            "Tag Book".into(),
            Vec::new(),
            1,
            10,
            &mut ShelfArchive::new(b"V1"),
            "tag-book".into(),
            Some("   "),
            sec,
            None,
        )
        .unwrap();
        assert!(e1.checkpoints.is_empty());

        // Whitespace-only label on changed save creates a rolling `auto` backup, never `untitled-book`.
        let e2 = commit_bookshelf_save_at(
            &tmp,
            SourceKind::default(),
            None,
            "Tag Book".into(),
            Vec::new(),
            1,
            10,
            &mut ShelfArchive::new(b"V2"),
            "tag-book".into(),
            Some(" \t "),
            sec,
            None,
        )
        .unwrap();
        assert_eq!(e2.checkpoints, vec![format!("cp-{sec}-0001-auto.quire")]);

        // Non-ASCII label falls back to `tagged`, never `untitled-book`.
        let e3 = commit_bookshelf_save_at(
            &tmp,
            SourceKind::default(),
            None,
            "Tag Book".into(),
            Vec::new(),
            1,
            10,
            &mut ShelfArchive::new(b"V3"),
            "tag-book".into(),
            Some("日本語"),
            sec,
            None,
        )
        .unwrap();
        assert_eq!(
            e3.checkpoints,
            vec![
                format!("cp-{sec}-0003-tagged.quire"),
                format!("cp-{sec}-0002-auto.quire"),
                format!("cp-{sec}-0001-auto.quire"),
            ]
        );
        assert_eq!(
            read_bookshelf_archive_in(&tmp, "tag-book", Some(&e3.checkpoints[0])).unwrap(),
            b"V3"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn checkpoint_age_key_reads_second_and_sequence() {
        // New unambiguous sequenced format: `cp-{unix_sec}-{seq:04}-{tag}.quire`.
        assert_eq!(checkpoint_age_key("cp-100-0001-auto.quire"), (100, 1));
        assert_eq!(checkpoint_age_key("cp-100-0002-draft-9.quire"), (100, 2));
        assert_eq!(
            checkpoint_age_key("cp-100-0012-draft-latest.quire"),
            (100, 12)
        );
        assert_eq!(checkpoint_age_key("cp-100-10000-2.quire"), (100, 10_000));
        assert!(checkpoint_has_tag("cp-100-0002-draft-9.quire", "draft-9"));
        assert!(!checkpoint_has_tag("cp-100-0002-draft-9.quire", "draft"));

        // Backwards-compatible legacy format: `cp-{unix_sec}-{tag}[-N|-latest].quire`.
        assert_eq!(checkpoint_age_key("cp-100-auto.quire"), (100, 1));
        assert_eq!(checkpoint_age_key("cp-100-auto-2.quire"), (100, 2));
        assert_eq!(checkpoint_age_key("cp-100-pre-print-10.quire"), (100, 10));
        assert_eq!(
            checkpoint_age_key("cp-100-auto-latest.quire"),
            (100, u32::MAX)
        );
        assert!(checkpoint_has_tag("cp-100-pre-print-10.quire", "pre-print"));
        assert_eq!(checkpoint_age_key("notes.quire"), (0, 0));
        assert_eq!(checkpoint_age_key("cp-abc-auto.quire"), (0, 0));
    }

    #[test]
    fn validate_checkpoint_name_rejects_windows_colons_dots_and_controls() {
        assert!(validate_checkpoint_name("cp-100-0001-auto.quire").is_ok());
        for bad in [
            "C:book.quire",
            "D:nested.quire",
            "cp-1.quire:stream.quire",
            ".hidden.quire",
            "../escape.quire",
            "bad\nname.quire",
            "CON.quire",
            "nul.quire",
            "COM1.quire",
            "lpt9.quire",
            "bad*name.quire",
            "bad<name>.quire",
            "bad|name.quire",
            "bad\"name.quire",
            "bad?name.quire",
        ] {
            assert!(
                validate_checkpoint_name(bad).is_err(),
                "expected validate_checkpoint_name to reject {bad:?}"
            );
        }
        for bad_slug in [
            "con",
            "CON",
            "nul",
            "aux",
            "prn",
            "com1",
            "LPT9",
            "COM\u{00B9}",
            "Noé",
            "éé",
            "🎉",
        ] {
            assert!(
                validate_slug_id(bad_slug, "project_id").is_err(),
                "expected validate_slug_id to reject {bad_slug:?} without panicking"
            );
            assert!(
                validate_slug_id(&slugify_id(bad_slug), "project_id").is_ok(),
                "slugify_id must produce a valid non-reserved slug for {bad_slug:?}"
            );
        }
    }

    #[test]
    fn streaming_checkpoint_dedup_distinguishes_same_length_single_byte_diff() {
        let root = std::env::temp_dir().join(format!(
            "quire-bookshelf-streaming-dedup-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let v1 = vec![b'A'; 128 * 1024];
        let mut v2 = v1.clone();
        v2[65_537] = b'B'; // Identical length, single byte flipped past first 64 KiB chunk.
        let v3 = vec![b'C'; 96 * 1024]; // Different length.

        let e1 = commit_bookshelf_save_at(
            &root,
            SourceKind::Epub,
            None,
            "Dedup Book".into(),
            vec![],
            1,
            100,
            &mut ShelfArchive::new(&v1),
            "dedup-book".into(),
            None,
            1_700_000_001,
            None,
        )
        .unwrap();
        assert!(e1.checkpoints.is_empty());

        // Saving identical bytes must not create a checkpoint.
        let e1_dup = commit_bookshelf_save_at(
            &root,
            SourceKind::Epub,
            None,
            "Dedup Book".into(),
            vec![],
            1,
            100,
            &mut ShelfArchive::new(&v1),
            "dedup-book".into(),
            None,
            1_700_000_002,
            None,
        )
        .unwrap();
        assert!(e1_dup.checkpoints.is_empty());

        // Same length with 1 byte flipped must detect the diff, checkpoint v1, and write v2.
        let e2 = commit_bookshelf_save_at(
            &root,
            SourceKind::Epub,
            None,
            "Dedup Book".into(),
            vec![],
            1,
            100,
            &mut ShelfArchive::new(&v2),
            "dedup-book".into(),
            None,
            1_700_000_003,
            None,
        )
        .unwrap();
        assert_eq!(e2.checkpoints.len(), 1);
        assert_eq!(
            read_bookshelf_archive_in(&root, "dedup-book", None).unwrap(),
            v2
        );
        assert_eq!(
            read_bookshelf_archive_in(&root, "dedup-book", Some(&e2.checkpoints[0])).unwrap(),
            v1
        );

        // Different length must detect the diff, checkpoint v2, and write v3.
        let e3 = commit_bookshelf_save_at(
            &root,
            SourceKind::Epub,
            None,
            "Dedup Book".into(),
            vec![],
            1,
            100,
            &mut ShelfArchive::new(&v3),
            "dedup-book".into(),
            None,
            1_700_000_004,
            None,
        )
        .unwrap();
        assert_eq!(e3.checkpoints.len(), 2);
        assert_eq!(
            read_bookshelf_archive_in(&root, "dedup-book", None).unwrap(),
            v3
        );
        assert_eq!(
            read_bookshelf_archive_in(&root, "dedup-book", Some(&e3.checkpoints[0])).unwrap(),
            v2
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn startup_sweeps_abandoned_staging_files_and_keeps_live_locked_ones() {
        let root = std::env::temp_dir().join(format!(
            "quire-bookshelf-stage-sweep-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let abandoned = root.join(".stage-deadbeef.quire");
        fs::write(&abandoned, b"abandoned").unwrap();

        let live = root.join(".stage-live1234.quire");
        let live_file = OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .open(&live)
            .unwrap();
        live_file.try_lock().unwrap();

        let _store = BookshelfStore::new(root.clone());
        assert!(
            !abandoned.exists(),
            "abandoned unlocked .stage-*.quire must be removed at startup"
        );
        assert!(
            live.exists(),
            "actively locked .stage-*.quire must survive startup sweep"
        );

        drop(live_file);
        let _store2 = BookshelfStore::new(root.clone());
        assert!(
            !live.exists(),
            "released staging file must be swept on subsequent startup"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_startup_sweep_cannot_unlink_save_waiting_for_shelf_lock() {
        let root = std::env::temp_dir().join(format!(
            "quire-bookshelf-stage-lock-race-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let store = BookshelfStore::new(root.clone());
        // Hold the bookshelf exclusive lock so the concurrent save finishes writing & hashing its
        // staging file and then blocks waiting for the shelf lock.
        let shelf_lock = store.lock(File::lock).unwrap();
        let root_for_thread = root.clone();
        let handle = std::thread::spawn(move || {
            let store = BookshelfStore::new(root_for_thread);
            let mut session = sample_session();
            store.save(&mut session, Some("locked-save"), None, None)
        });

        // Wait until the staging file appears on disk (bounded poll; no fixed sleep).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut saw_stage = false;
        while std::time::Instant::now() < deadline {
            if let Ok(entries) = fs::read_dir(&root)
                && entries.flatten().any(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with(".stage-") && n.ends_with(".quire"))
                })
            {
                saw_stage = true;
                // Run a second process's startup sweep repeatedly while the save waits for the lock.
                sweep_abandoned_staging(&root);
                break;
            }
            std::thread::yield_now();
        }
        assert!(saw_stage, "expected save() to create a .stage-*.quire file");
        // Keep sweeping once more right before releasing the shelf lock.
        sweep_abandoned_staging(&root);
        drop(shelf_lock);

        let (entry, _active) = handle
            .join()
            .expect("save thread did not panic")
            .expect("save must succeed even when startup sweep runs before shelf lock acquisition");
        assert_eq!(entry.project_id, "locked-save");
        assert!(root.join("locked-save").join("current.quire").is_file());
        let _ = fs::remove_dir_all(&root);
    }
}
