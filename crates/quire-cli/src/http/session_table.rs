use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::files::{FileStore, generate_opaque_token};
use crate::host::HostServices;
use crate::mcp::McpServer;

use super::ServerEndpoints;
use super::parser::{BodyMemoryBudget, MAX_INFLIGHT_BODY_BYTES};

pub(super) const MAX_CONNS: usize = 32;
pub(super) const MAX_SESSIONS: usize = 32;
/// Maximum concurrent HTTP requests targeting or waiting on one session's mutex. Prevents a burst
/// against one compiling/busy session from holding all `MAX_CONNS` global slots and starving
/// `/health` or other clients' `initialize`.
pub(super) const MAX_INFLIGHT_PER_SESSION: usize = 4;

/// TTL for empty sessions that never loaded a book (generous enough for users browsing the
/// Welcome/Tutorial screen, while oldest empty sessions are still evicted first under capacity).
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(15 * 60);
/// Generous TTL for sessions holding a loaded book project so a binder pausing work doesn't lose edits.
const PROJECT_SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// When all session slots hold loaded projects, evict the oldest session idle for at least 30
/// minutes before returning 503 so abandoned sessions never lock out active users for 8 hours.
pub(super) const IDLE_LOADED_EVICT_AFTER: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionOccupancy {
    /// Currently executing a tool call (mutex locked on another thread): never evict.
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

/// Idle time after which a session expires. `None` while a tool call holds its lock.
fn idle_ttl(occupancy: SessionOccupancy) -> Option<Duration> {
    match occupancy {
        SessionOccupancy::Busy => None,
        SessionOccupancy::Loaded => Some(PROJECT_SESSION_TTL),
        SessionOccupancy::Empty => Some(EMPTY_SESSION_TTL),
    }
}

fn is_expired(entry: &SessionEntry, occupancy: SessionOccupancy, now: Instant) -> bool {
    idle_ttl(occupancy).is_some_and(|ttl| now.saturating_duration_since(entry.last_active) >= ttl)
}

pub(super) type SharedSession = Arc<Mutex<McpServer>>;

pub(super) struct SessionEntry {
    pub server: SharedSession,
    pub inflight: Arc<AtomicUsize>,
    pub last_active: Instant,
}

/// RAII permit capping concurrent in-flight requests per session ID.
pub(super) struct SessionInflightGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for SessionInflightGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) enum SessionAcquire {
    Ok(SharedSession, SessionInflightGuard),
    NotFound,
    Busy,
}

#[derive(Debug)]
pub(super) enum CreateSessionError {
    AtCapacity,
    Internal(String),
}

pub(super) struct SessionTable {
    pub map: HashMap<String, SessionEntry>,
}

impl SessionTable {
    /// Reclaims expired sessions using two-tier TTL (short for empty sessions, long for loaded
    /// projects). Uses `try_lock()` so creating a new session never blocks behind another
    /// session's compile.
    fn reap_expired(&mut self, now: Instant, verbose: bool, revoked_sids: &mut Vec<String>) {
        self.map.retain(|sid, entry| {
            let occ = session_occupancy(entry);
            let keep = !is_expired(entry, occ, now);
            if !keep {
                if verbose {
                    let has_project = occ == SessionOccupancy::Loaded;
                    eprintln!("[quire session] expired sid={sid} has_project={has_project}");
                }
                revoked_sids.push(sid.clone());
            }
            keep
        });
    }

    /// Picks the best eviction candidate when at capacity: oldest idle `Empty` session first so
    /// bare `initialize` bursts cannot lock out active books; otherwise oldest idle `Loaded`
    /// session idle for at least `IDLE_LOADED_EVICT_AFTER`. Returns `(sid, is_empty)`.
    fn find_eviction_candidate(&self, now: Instant) -> Option<(String, bool)> {
        if let Some(id) = self
            .map
            .iter()
            .filter(|(_, entry)| session_occupancy(entry) == SessionOccupancy::Empty)
            .min_by_key(|(_, entry)| entry.last_active)
            .map(|(k, _)| k.clone())
        {
            return Some((id, true));
        }
        self.map
            .iter()
            .filter(|(_, entry)| {
                session_occupancy(entry) == SessionOccupancy::Loaded
                    && now.saturating_duration_since(entry.last_active) >= IDLE_LOADED_EVICT_AFTER
            })
            .min_by_key(|(_, entry)| entry.last_active)
            .map(|(k, _)| (k.clone(), false))
    }
}

pub(super) struct ConnGuard {
    state: Arc<HttpAppState>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.state.active_conns.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) struct HttpAppState {
    pub endpoints: ServerEndpoints,
    pub verbose: bool,
    pub host: Arc<HostServices>,
    pub(super) sessions: Mutex<SessionTable>,
    active_conns: AtomicUsize,
    pub body_budget: Arc<BodyMemoryBudget>,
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
            body_budget: Arc::new(BodyMemoryBudget::new(MAX_INFLIGHT_BODY_BYTES)),
            files: Arc::new(FileStore::new()?),
            shutdown,
        })
    }

    /// Acquires one connection slot from the bounded loopback pool (`MAX_CONNS`).
    pub(super) fn try_acquire_conn(self: &Arc<Self>) -> Option<ConnGuard> {
        self.active_conns
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                (cur < MAX_CONNS).then_some(cur + 1)
            })
            .ok()?;
        Some(ConnGuard {
            state: Arc::clone(self),
        })
    }

    pub(super) fn total_active_conns(&self) -> usize {
        self.active_conns.load(Ordering::Acquire)
    }

    pub(super) fn create_session(&self) -> Result<(String, SharedSession), CreateSessionError> {
        self.create_session_at(Instant::now())
    }

    pub(super) fn create_session_at(
        &self,
        now: Instant,
    ) -> Result<(String, SharedSession), CreateSessionError> {
        let verbose = self.verbose;

        // Phase 1: reap expired sessions and verify capacity BEFORE constructing a new
        // `QuireSession` + loading fonts so rejected requests do not waste CPU or memory on a
        // throwaway session, while still keeping font disk I/O outside `self.sessions`.
        let mut pre_revoked = Vec::new();
        let has_capacity = {
            let mut table = self.sessions.lock().map_err(|_| {
                CreateSessionError::Internal("session table lock poisoned".to_string())
            })?;
            table.reap_expired(now, verbose, &mut pre_revoked);
            table.map.len() < MAX_SESSIONS || table.find_eviction_candidate(now).is_some()
        };
        for evicted in &pre_revoked {
            self.files.revoke_session(evicted);
        }
        if !has_capacity {
            return Err(CreateSessionError::AtCapacity);
        }

        let token = generate_opaque_token().map_err(CreateSessionError::Internal)?;
        let srv = Arc::new(Mutex::new(McpServer::with_host(
            Arc::clone(&self.host),
            verbose,
        )));

        // Phase 2: re-check capacity and evict if needed to stay race-free.
        let mut revoked_sids = Vec::new();
        let sid = format!("quire-{token}");
        {
            let mut table = self.sessions.lock().map_err(|_| {
                CreateSessionError::Internal("session table lock poisoned".to_string())
            })?;
            table.reap_expired(now, verbose, &mut revoked_sids);
            if table.map.len() >= MAX_SESSIONS {
                if let Some((evict_id, is_empty)) = table.find_eviction_candidate(now) {
                    if verbose {
                        if is_empty {
                            eprintln!("[quire session] evicted empty sid={evict_id} (capacity)");
                        } else {
                            eprintln!(
                                "[quire session] evicted idle loaded sid={evict_id} (capacity)"
                            );
                        }
                    }
                    table.map.remove(&evict_id);
                    revoked_sids.push(evict_id);
                } else {
                    drop(table);
                    for sid in &revoked_sids {
                        self.files.revoke_session(sid);
                    }
                    return Err(CreateSessionError::AtCapacity);
                }
            }
            table.map.insert(
                sid.clone(),
                SessionEntry {
                    server: Arc::clone(&srv),
                    inflight: Arc::new(AtomicUsize::new(0)),
                    last_active: now,
                },
            );
        }
        for evicted in &revoked_sids {
            self.files.revoke_session(evicted);
        }
        Ok((sid, srv))
    }

    pub(super) fn get_session(&self, sid: &str) -> Option<SharedSession> {
        self.get_session_at(sid, Instant::now())
    }

    /// Looks up a live session and acquires one bounded per-session in-flight slot before the
    /// caller blocks on the session mutex. Returns `SessionAcquire::Busy` immediately when
    /// `MAX_INFLIGHT_PER_SESSION` requests are already active or waiting on `sid`.
    pub(super) fn try_acquire_session(&self, sid: &str) -> SessionAcquire {
        self.try_acquire_session_at(sid, Instant::now())
    }

    fn try_acquire_session_at(&self, sid: &str, now: Instant) -> SessionAcquire {
        let mut expired = false;
        let outcome = {
            let Ok(mut table) = self.sessions.lock() else {
                return SessionAcquire::NotFound;
            };
            let Some(entry) = table.map.get_mut(sid) else {
                return SessionAcquire::NotFound;
            };
            let occ = session_occupancy(entry);
            if is_expired(entry, occ, now) {
                if self.verbose {
                    let has_project = occ == SessionOccupancy::Loaded;
                    eprintln!("[quire session] expired sid={sid} has_project={has_project}");
                }
                table.map.remove(sid);
                expired = true;
                SessionAcquire::NotFound
            } else {
                entry.last_active = now;
                let acquired = entry
                    .inflight
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                        (cur < MAX_INFLIGHT_PER_SESSION).then_some(cur + 1)
                    })
                    .is_ok();
                if acquired {
                    SessionAcquire::Ok(
                        Arc::clone(&entry.server),
                        SessionInflightGuard {
                            counter: Arc::clone(&entry.inflight),
                        },
                    )
                } else {
                    SessionAcquire::Busy
                }
            }
        };
        if expired {
            self.files.revoke_session(sid);
        }
        outcome
    }

    /// Looks up a live session and refreshes its idle clock. A session past its TTL is removed
    /// here, with its upload and download tokens, so an expired id stops working on its own
    /// instead of staying valid until another client creates a session.
    pub(super) fn get_session_at(&self, sid: &str, now: Instant) -> Option<SharedSession> {
        let found = {
            let mut table = self.sessions.lock().ok()?;
            let entry = table.map.get_mut(sid)?;
            let occ = session_occupancy(entry);
            if is_expired(entry, occ, now) {
                if self.verbose {
                    let has_project = occ == SessionOccupancy::Loaded;
                    eprintln!("[quire session] expired sid={sid} has_project={has_project}");
                }
                table.map.remove(sid);
                None
            } else {
                entry.last_active = now;
                Some(Arc::clone(&entry.server))
            }
        };
        if found.is_none() {
            self.files.revoke_session(sid);
        }
        found
    }

    pub(super) fn delete_session(&self, sid: Option<&str>) -> bool {
        let Some(id) = sid else { return false };
        let removed = if let Ok(mut table) = self.sessions.lock() {
            table.map.remove(id).is_some()
        } else {
            false
        };
        // Revoke any stored tokens for this session after dropping the session table lock.
        self.files.revoke_session(id);
        removed
    }

    pub(super) fn session_count(&self) -> usize {
        self.sessions.lock().map(|t| t.map.len()).unwrap_or(0)
    }
}
