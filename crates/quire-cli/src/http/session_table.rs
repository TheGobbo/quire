use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::files::{FileStore, generate_opaque_token};
use crate::host::HostServices;
use crate::mcp::McpServer;

use super::ServerEndpoints;

pub(super) const MAX_ACTIVE_SESSIONS: usize = 32;
/// TTL for empty sessions that never loaded a book (generous enough for users browsing the
/// Welcome/Tutorial screen, while oldest empty sessions are still evicted first under capacity).
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(15 * 60);
/// Generous TTL for sessions holding a loaded book project so a binder pausing work doesn't lose edits.
const PROJECT_SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// When all 32 slots hold loaded projects, evict the oldest session idle for at least 30 minutes
/// before returning 503 so abandoned sessions never lock out active users for 8 hours.
pub(super) const IDLE_LOADED_EVICT_AFTER: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionOccupancy {
    /// Currently executing a tool call (mutex locked on another thread) — never evict.
    Busy,
    /// Idle with a loaded book project.
    Loaded,
    /// Idle with no loaded project (or poisoned lock).
    Empty,
}

fn session_occupancy(entry: &SessionEntry) -> SessionOccupancy {
    match entry.server.try_lock() {
        Ok(guard) => {
            if guard.session.has_project() {
                SessionOccupancy::Loaded
            } else {
                SessionOccupancy::Empty
            }
        }
        Err(TryLockError::WouldBlock) => SessionOccupancy::Busy,
        Err(TryLockError::Poisoned(_)) => SessionOccupancy::Empty,
    }
}

pub(super) type SharedSession = Arc<Mutex<McpServer>>;

pub(super) struct SessionEntry {
    pub server: SharedSession,
    pub last_active: Instant,
}

pub(super) enum CreateSessionError {
    AtCapacity,
    Internal(String),
}

pub(super) struct SessionTable {
    pub map: HashMap<String, SessionEntry>,
}

pub(super) struct HttpAppState {
    pub endpoints: ServerEndpoints,
    pub verbose: bool,
    pub host: Arc<HostServices>,
    pub(super) sessions: Mutex<SessionTable>,
    pub active_conns: AtomicUsize,
    pub files: Arc<FileStore>,
    pub shutdown: Arc<AtomicBool>,
}

impl HttpAppState {
    pub(super) fn new(
        endpoints: ServerEndpoints,
        verbose: bool,
        shutdown: Arc<AtomicBool>,
        host: Arc<HostServices>,
    ) -> Result<Self, String> {
        Ok(Self {
            endpoints,
            verbose,
            host,
            sessions: Mutex::new(SessionTable {
                map: HashMap::new(),
            }),
            active_conns: AtomicUsize::new(0),
            files: Arc::new(FileStore::new()?),
            shutdown,
        })
    }

    pub(super) fn create_session(&self) -> Result<(String, SharedSession), CreateSessionError> {
        self.create_session_at(Instant::now())
    }

    pub(super) fn create_session_at(
        &self,
        now: Instant,
    ) -> Result<(String, SharedSession), CreateSessionError> {
        // Initialize the session and load default/user fonts BEFORE locking `self.sessions` so
        // disk/font I/O never stalls concurrent session lookups or health checks.
        let srv = Arc::new(Mutex::new(McpServer::with_host(
            Arc::clone(&self.host),
            self.verbose,
        )));

        let mut table = self
            .sessions
            .lock()
            .map_err(|_| CreateSessionError::Internal("session table lock poisoned".to_string()))?;

        // 1. Reclaim expired sessions using two-tier TTL (short for empty sessions, long for loaded projects).
        //    Uses `try_lock()` so creating a new session never blocks behind another session's compile.
        let verbose = self.verbose;
        table.map.retain(|sid, entry| {
            let occ = session_occupancy(entry);
            if occ == SessionOccupancy::Busy {
                return true;
            }
            let has_project = occ == SessionOccupancy::Loaded;
            let ttl = if has_project {
                PROJECT_SESSION_TTL
            } else {
                EMPTY_SESSION_TTL
            };
            let keep = now.saturating_duration_since(entry.last_active) < ttl;
            if !keep && verbose {
                eprintln!("[quire session] expired sid={sid} has_project={has_project}");
            }
            keep
        });

        // 2. If still at capacity, evict the oldest idle EMPTY (no-project) session first so bare
        //    `initialize` floods can never lock out real users; if all slots hold loaded/busy sessions,
        //    evict the oldest idle loaded session idle for >= 30 minutes before returning 503.
        if table.map.len() >= MAX_ACTIVE_SESSIONS {
            let oldest_empty = table
                .map
                .iter()
                .filter(|(_, entry)| session_occupancy(entry) == SessionOccupancy::Empty)
                .min_by_key(|(_, entry)| entry.last_active)
                .map(|(k, _)| k.clone());
            if let Some(evict_id) = oldest_empty {
                if verbose {
                    eprintln!("[quire session] evicted empty sid={evict_id} (capacity)");
                }
                table.map.remove(&evict_id);
            } else {
                let oldest_idle_loaded = table
                    .map
                    .iter()
                    .filter(|(_, entry)| {
                        session_occupancy(entry) == SessionOccupancy::Loaded
                            && now.saturating_duration_since(entry.last_active)
                                >= IDLE_LOADED_EVICT_AFTER
                    })
                    .min_by_key(|(_, entry)| entry.last_active)
                    .map(|(k, _)| k.clone());
                if let Some(evict_id) = oldest_idle_loaded {
                    if verbose {
                        eprintln!("[quire session] evicted idle loaded sid={evict_id} (capacity)");
                    }
                    table.map.remove(&evict_id);
                } else {
                    return Err(CreateSessionError::AtCapacity);
                }
            }
        }

        let token = generate_opaque_token().map_err(CreateSessionError::Internal)?;
        let sid = format!("quire-{token}");
        table.map.insert(
            sid.clone(),
            SessionEntry {
                server: Arc::clone(&srv),
                last_active: now,
            },
        );
        Ok((sid, srv))
    }

    pub(super) fn get_session(&self, sid: &str) -> Option<SharedSession> {
        let mut table = self.sessions.lock().ok()?;
        let entry = table.map.get_mut(sid)?;
        entry.last_active = Instant::now();
        Some(Arc::clone(&entry.server))
    }

    pub(super) fn delete_session(&self, sid: Option<&str>) -> bool {
        let Some(id) = sid else { return false };
        if let Ok(mut table) = self.sessions.lock() {
            return table.map.remove(id).is_some();
        }
        false
    }

    pub(super) fn session_count(&self) -> usize {
        self.sessions.lock().map(|t| t.map.len()).unwrap_or(0)
    }
}
