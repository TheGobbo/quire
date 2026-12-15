use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use quire_core::library_rules::is_safe_path_segment;
use quire_core::typeset::{ActiveFontRef, FontQuarantineState, QuarantinedFontEntry};

use crate::host::{HostOpError, atomic_write, lock_store};

/// Upper bound on persisted `font-quarantine.json` bytes read at startup.
pub(super) const MAX_QUARANTINE_FILE_BYTES: usize = 1024 * 1024;

static OWNER_INSTANCE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    ino: u64,
}

fn read_file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        #[cfg(unix)]
        ino: meta.ino(),
    })
}

struct QuarantineRuntime {
    state: FontQuarantineState,
    last_file_stamp: Option<FileStamp>,
    next_token: u64,
    active_compiles: BTreeMap<u64, Vec<ActiveFontRef>>,
    /// Exclusive OS file lock held for the lifetime of this instance once it starts a guarded
    /// compile, so sibling processes can test owner liveness without PID reuse races.
    owner_lock: Option<File>,
    /// Set during deliberate host shutdown so late worker threads cannot re-arm a sentinel.
    shutting_down: bool,
}

/// Persistent host-side crash-attribution quarantine store (`<data_root>/font-quarantine.json`).
///
/// Cross-process read-modify-write operations serialize through `<data_root>/.font-quarantine.lock`
/// (`std::fs::File::lock`), and each active instance holds an exclusive lock on
/// `<data_root>/.font-quarantine-owner-<owner_id>.lock`. On startup, only owners whose lock is no
/// longer held (crashed / dead processes) are promoted into `quarantined`; live concurrent
/// processes (`quire serve` + `quire mcp`) never quarantine each other's healthy fonts or clobber
/// each other's Re-enable/Remove updates.
pub(super) struct FontQuarantineStore {
    path: PathBuf,
    owner_id: String,
    owner_lock_path: PathBuf,
    inner: Mutex<QuarantineRuntime>,
}

impl Drop for FontQuarantineStore {
    fn drop(&mut self) {
        let mut rt = self.lock();
        if rt.owner_lock.take().is_some() {
            let _ = fs::remove_file(&self.owner_lock_path);
        }
    }
}

impl FontQuarantineStore {
    pub(super) fn open(path: PathBuf) -> Self {
        let seq = OWNER_INSTANCE_SEQ.fetch_add(1, Ordering::Relaxed);
        let owner_id = format!("p{}-{seq}", std::process::id());
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let owner_lock_path = parent.join(format!(".font-quarantine-owner-{owner_id}.lock"));

        let state = if path.exists() || parent.exists() {
            // Single unified lock order everywhere: in-process mutex (none during open) ->
            // `.font-quarantine.lock` -> owner lock files and `font-quarantine.json`.
            let _file_lock = acquire_state_lock(&path);
            let loaded = if path.exists() {
                let mut loaded = load_state_from_disk(&path);
                let live_owners = detect_live_owners(parent, &loaded);
                let had_legacy = !loaded.in_flight.is_empty();
                let dead_owner_ids: Vec<String> = loaded
                    .in_flight_by_owner
                    .keys()
                    .filter(|id| !live_owners.contains(*id))
                    .cloned()
                    .collect();
                let promoted = loaded.promote_dead_owners(&live_owners);
                if !promoted.is_empty() || had_legacy || !dead_owner_ids.is_empty() {
                    let _ = save_state_to_disk(&path, &loaded);
                    for dead_id in dead_owner_ids {
                        cleanup_owner_lock_file(parent, &dead_id);
                    }
                }
                loaded
            } else {
                FontQuarantineState::default()
            };
            sweep_unlocked_owner_lock_files(parent, &owner_lock_path);
            loaded
        } else {
            FontQuarantineState::default()
        };

        let last_file_stamp = read_file_stamp(&path);
        Self {
            path,
            owner_id,
            owner_lock_path,
            inner: Mutex::new(QuarantineRuntime {
                state,
                last_file_stamp,
                next_token: 1,
                active_compiles: BTreeMap::new(),
                owner_lock: None,
                shutting_down: false,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, QuarantineRuntime> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Refreshes cached state from disk when `font-quarantine.json` exists so sibling processes
    /// sharing `<data_root>` observe each other's Re-enable/Remove/quarantine changes.
    fn refresh_locked(&self, rt: &mut QuarantineRuntime) {
        let stamp = read_file_stamp(&self.path);
        if stamp.is_some() {
            rt.state = load_state_from_disk(&self.path);
        } else {
            rt.state = FontQuarantineState::default();
        }
        rt.last_file_stamp = stamp;
    }

    pub(super) fn disk_changed(&self) -> bool {
        read_file_stamp(&self.path) != self.lock().last_file_stamp
    }

    fn ensure_owner_lock(&self, rt: &mut QuarantineRuntime) {
        if rt.owner_lock.is_some() {
            return;
        }
        if let Some(parent) = self.owner_lock_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(meta) = fs::symlink_metadata(&self.owner_lock_path)
            && !meta.file_type().is_file()
        {
            return;
        }
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&self.owner_lock_path)
            && file.try_lock().is_ok()
        {
            rt.owner_lock = Some(file);
        }
    }

    pub(super) fn list_quarantined(&self) -> Vec<QuarantinedFontEntry> {
        let mut rt = self.lock();
        if rt.last_file_stamp.is_some() || self.path.exists() {
            let _file_lock = acquire_state_lock(&self.path);
            self.refresh_locked(&mut rt);
        }
        rt.state.quarantined.clone()
    }

    pub(super) fn quarantined_digests(&self) -> HashSet<String> {
        let mut rt = self.lock();
        if rt.last_file_stamp.is_some() || self.path.exists() {
            let _file_lock = acquire_state_lock(&self.path);
            self.refresh_locked(&mut rt);
        }
        rt.state.quarantined_digests()
    }

    /// Library edits hold the asset lock. A compile may have changed the
    /// in-flight owners since validation, so replace only the reviewed entries.
    pub(super) fn replace_quarantined(
        &self,
        entries: &[QuarantinedFontEntry],
    ) -> Result<(), HostOpError> {
        let mut rt = self.lock();
        let _file_lock = acquire_state_lock(&self.path)
            .ok_or_else(|| HostOpError::io("lock font quarantine"))?;
        self.refresh_locked(&mut rt);
        let mut state = rt.state.clone();
        state.quarantined = entries.to_vec();
        save_state_to_disk(&self.path, &state)?;
        rt.state = state;
        rt.last_file_stamp = read_file_stamp(&self.path);
        Ok(())
    }

    pub(super) fn begin_compile(&self, active_fonts: Vec<ActiveFontRef>) -> Option<u64> {
        if active_fonts.is_empty() {
            return None;
        }
        let mut rt = self.lock();
        if rt.shutting_down {
            return None;
        }
        let token = rt.next_token;
        rt.next_token = rt.next_token.wrapping_add(1).max(1);
        rt.active_compiles.insert(token, active_fonts);
        let owner_refs = union_active_refs(&rt.active_compiles);

        // Acquire `.font-quarantine.lock` BEFORE creating/locking the owner lock file so no
        // sibling startup sweep can unlink this owner lock between open and `try_lock`.
        let _file_lock = acquire_state_lock(&self.path);
        self.ensure_owner_lock(&mut rt);
        self.refresh_locked(&mut rt);
        rt.state.set_owner_in_flight(&self.owner_id, owner_refs);
        let _ = save_state_to_disk(&self.path, &rt.state);
        rt.last_file_stamp = read_file_stamp(&self.path);
        Some(token)
    }

    /// Returns newly quarantined fonts so stale actions cannot clear the crash record.
    pub(super) fn end_compile(&self, token: u64, panicking: bool) -> Vec<QuarantinedFontEntry> {
        let mut rt = self.lock();
        let Some(refs) = rt.active_compiles.remove(&token) else {
            return Vec::new();
        };
        let remaining_refs = union_active_refs(&rt.active_compiles);

        let _file_lock = acquire_state_lock(&self.path);
        self.refresh_locked(&mut rt);
        let promoted = if panicking {
            rt.state.promote_refs(&refs)
        } else {
            Vec::new()
        };
        if remaining_refs.is_empty() {
            rt.state.clear_owner_in_flight(&self.owner_id);
        } else {
            rt.state.set_owner_in_flight(&self.owner_id, remaining_refs);
        }
        let _ = save_state_to_disk(&self.path, &rt.state);
        rt.last_file_stamp = read_file_stamp(&self.path);
        promoted
    }

    /// Clears this host instance's in-flight sentinel on deliberate shutdown (Ctrl-C, SIGTERM,
    /// `/api/shutdown`, or stdio EOF) so stopping mid-compile is never misclassified as a crash.
    pub(super) fn abandon_in_flight_on_shutdown(&self) {
        let mut rt = self.lock();
        rt.shutting_down = true;
        let had_active = !rt.active_compiles.is_empty();
        rt.active_compiles.clear();
        if had_active || self.path.exists() || rt.owner_lock.is_some() {
            let _file_lock = acquire_state_lock(&self.path);
            if had_active || self.path.exists() {
                self.refresh_locked(&mut rt);
                if rt.state.clear_owner_in_flight(&self.owner_id) {
                    let _ = save_state_to_disk(&self.path, &rt.state);
                }
            }
            if rt.owner_lock.take().is_some() {
                let _ = fs::remove_file(&self.owner_lock_path);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn simulate_crash_release_owner_lock(&self) {
        let mut rt = self.lock();
        rt.owner_lock.take();
    }
}

fn union_active_refs(active: &BTreeMap<u64, Vec<ActiveFontRef>>) -> Vec<ActiveFontRef> {
    active
        .values()
        .flat_map(|refs| refs.iter().cloned())
        .collect()
}

fn owner_lock_path_for(parent: &Path, owner_id: &str) -> Option<PathBuf> {
    if !is_safe_path_segment(owner_id, 64, false) {
        return None;
    }
    Some(parent.join(format!(".font-quarantine-owner-{owner_id}.lock")))
}

fn detect_live_owners(parent: &Path, state: &FontQuarantineState) -> HashSet<String> {
    let mut live = HashSet::new();
    for owner_id in state.in_flight_by_owner.keys() {
        let Some(path) = owner_lock_path_for(parent, owner_id) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        if matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
            live.insert(owner_id.clone());
        }
    }
    live
}

fn cleanup_owner_lock_file(parent: &Path, owner_id: &str) {
    if let Some(path) = owner_lock_path_for(parent, owner_id)
        && let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_file()
    {
        let _ = fs::remove_file(path);
    }
}

/// Removes stale unlocked `.font-quarantine-owner-*.lock` files left behind by prior processes
/// that exited after clean compiles without running `Drop` (e.g. `SIGKILL` or fast exit).
fn sweep_unlocked_owner_lock_files(parent: &Path, own_lock_path: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == own_lock_path {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(".font-quarantine-owner-") || !name.ends_with(".lock") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        if file.try_lock().is_ok() {
            drop(file);
            let _ = fs::remove_file(&path);
        }
    }
}

fn acquire_state_lock(path: &Path) -> Option<File> {
    lock_store(path.parent()?, "font-quarantine", File::lock).ok()
}

fn load_state_from_disk(path: &Path) -> FontQuarantineState {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => m,
        _ => return FontQuarantineState::default(),
    };
    if meta.len() as usize > MAX_QUARANTINE_FILE_BYTES {
        return FontQuarantineState::default();
    }
    let Ok(bytes) = fs::read(path) else {
        return FontQuarantineState::default();
    };
    if bytes.len() > MAX_QUARANTINE_FILE_BYTES {
        return FontQuarantineState::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_state_to_disk(path: &Path, state: &FontQuarantineState) -> Result<(), HostOpError> {
    if state.is_empty() && !path.exists() {
        return Ok(());
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.file_type().is_file()
    {
        return Err(HostOpError::invalid_input(
            "refusing to overwrite non-regular file at font-quarantine.json path",
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| HostOpError::io(format!("create font quarantine directory: {e}")))?;
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| HostOpError::io(format!("serialize font quarantine state: {e}")))?;
    atomic_write(path, &bytes)
}
