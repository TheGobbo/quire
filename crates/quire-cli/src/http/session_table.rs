use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::files::{FileStore, generate_opaque_token};
use crate::host::HostServices;
use crate::mcp::McpServer;

use super::ServerEndpoints;
use super::parser::{BodyMemoryBudget, MAX_INFLIGHT_BODY_BYTES, MAX_LAN_INFLIGHT_BODY_BYTES};
use super::security::is_loopback_peer;

pub(super) const MAX_LOOPBACK_CONNS: usize = 32;
pub(super) const MAX_LAN_CONNS: usize = 24;
pub(super) const MAX_CONNS_PER_LAN_IP: usize = 8;

/// Maximum concurrent sessions reserved for loopback (host machine) clients.
pub(super) const MAX_LOOPBACK_SESSIONS: usize = 32;
/// Separate session pool cap for non-loopback LAN clients so LAN peers can never starve loopback.
pub(super) const MAX_LAN_SESSIONS: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SessionPool {
    Loopback,
    Lan,
}

impl SessionPool {
    pub(super) const fn from_loopback(is_loopback: bool) -> Self {
        if is_loopback {
            Self::Loopback
        } else {
            Self::Lan
        }
    }

    pub(super) const fn capacity(self) -> usize {
        match self {
            Self::Loopback => MAX_LOOPBACK_SESSIONS,
            Self::Lan => MAX_LAN_SESSIONS,
        }
    }
}
/// TTL for empty sessions that never loaded a book (generous enough for users browsing the
/// Welcome/Tutorial screen, while oldest empty sessions are still evicted first under capacity).
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(15 * 60);
/// Generous TTL for sessions holding a loaded book project so a binder pausing work doesn't lose edits.
const PROJECT_SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// When all slots in a session pool hold loaded projects, evict the oldest session in that pool
/// idle for at least 30 minutes before returning 503 so abandoned sessions never lock out active
/// users for 8 hours.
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
    pub last_active: Instant,
    pub pool: SessionPool,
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

    fn pool_count(&self, pool: SessionPool) -> usize {
        self.map.values().filter(|entry| entry.pool == pool).count()
    }

    /// Picks the best eviction candidate within `pool` when that pool is at capacity: oldest idle
    /// `Empty` session first so bare `initialize` floods cannot lock out active books; otherwise
    /// oldest idle `Loaded` session idle for at least `IDLE_LOADED_EVICT_AFTER`. Returns `(sid, is_empty)`.
    fn find_eviction_candidate(&self, pool: SessionPool, now: Instant) -> Option<(String, bool)> {
        if let Some(id) = self
            .map
            .iter()
            .filter(|(_, entry)| {
                entry.pool == pool && session_occupancy(entry) == SessionOccupancy::Empty
            })
            .min_by_key(|(_, entry)| entry.last_active)
            .map(|(k, _)| k.clone())
        {
            return Some((id, true));
        }
        self.map
            .iter()
            .filter(|(_, entry)| {
                entry.pool == pool
                    && session_occupancy(entry) == SessionOccupancy::Loaded
                    && now.saturating_duration_since(entry.last_active) >= IDLE_LOADED_EVICT_AFTER
            })
            .min_by_key(|(_, entry)| entry.last_active)
            .map(|(k, _)| (k.clone(), false))
    }
}

#[derive(Default)]
struct LanConnState {
    total: usize,
    per_ip: HashMap<IpAddr, usize>,
}

#[derive(Clone, Copy)]
enum ConnSlot {
    Loopback,
    Lan(IpAddr),
}

pub(super) struct ConnGuard {
    state: Arc<HttpAppState>,
    slot: ConnSlot,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        match self.slot {
            ConnSlot::Loopback => {
                self.state
                    .active_loopback_conns
                    .fetch_sub(1, Ordering::AcqRel);
            }
            ConnSlot::Lan(canonical_ip) => {
                let mut lan = self
                    .state
                    .lan_conns
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                lan.total = lan.total.saturating_sub(1);
                if let Some(count) = lan.per_ip.get_mut(&canonical_ip) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        lan.per_ip.remove(&canonical_ip);
                    }
                }
            }
        }
    }
}

pub(super) struct HttpAppState {
    pub endpoints: ServerEndpoints,
    pub verbose: bool,
    pub host: Arc<HostServices>,
    pub(super) sessions: Mutex<SessionTable>,
    active_loopback_conns: AtomicUsize,
    lan_conns: Mutex<LanConnState>,
    pub loopback_body_budget: Arc<BodyMemoryBudget>,
    pub lan_body_budget: Arc<BodyMemoryBudget>,
    pub files: Arc<FileStore>,
    pub shutdown: Arc<AtomicBool>,
}

/// Groups IPv6 LAN peers by their `/64` prefix so a single device rotating IPv6 privacy
/// addresses shares one per-peer connection cap instead of filling the entire LAN pool.
fn lan_peer_bucket(canonical_ip: IpAddr) -> IpAddr {
    match canonical_ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let masked = u128::from(v6) & 0xffff_ffff_ffff_ffff_0000_0000_0000_0000;
            IpAddr::V6(std::net::Ipv6Addr::from(masked))
        }
    }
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
            active_loopback_conns: AtomicUsize::new(0),
            lan_conns: Mutex::new(LanConnState::default()),
            loopback_body_budget: Arc::new(BodyMemoryBudget::new(MAX_INFLIGHT_BODY_BYTES)),
            lan_body_budget: Arc::new(BodyMemoryBudget::new(MAX_LAN_INFLIGHT_BODY_BYTES)),
            files: Arc::new(FileStore::new()?),
            shutdown,
        })
    }

    /// Selects the independent raw-body memory budget for loopback vs. LAN peers so remote peers
    /// can never block the host machine's own requests.
    pub(super) fn body_budget_for_peer(&self, is_loopback: bool) -> &Arc<BodyMemoryBudget> {
        if is_loopback {
            &self.loopback_body_budget
        } else {
            &self.lan_body_budget
        }
    }

    /// Acquires a connection slot isolated by loopback vs. LAN pool (with a per-LAN-IP cap)
    /// so unauthenticated LAN peers can never starve host loopback connections or each other.
    pub(super) fn try_acquire_conn(self: &Arc<Self>, peer_ip: IpAddr) -> Option<ConnGuard> {
        let canonical = peer_ip.to_canonical();
        if is_loopback_peer(canonical) {
            self.active_loopback_conns
                .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                    (cur < MAX_LOOPBACK_CONNS).then_some(cur + 1)
                })
                .ok()?;
            Some(ConnGuard {
                state: Arc::clone(self),
                slot: ConnSlot::Loopback,
            })
        } else {
            let mut lan = self
                .lan_conns
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if lan.total >= MAX_LAN_CONNS {
                return None;
            }
            let bucket = lan_peer_bucket(canonical);
            let ip_count = lan.per_ip.get(&bucket).copied().unwrap_or(0);
            if ip_count >= MAX_CONNS_PER_LAN_IP {
                return None;
            }
            lan.total += 1;
            lan.per_ip.insert(bucket, ip_count + 1);
            Some(ConnGuard {
                state: Arc::clone(self),
                slot: ConnSlot::Lan(bucket),
            })
        }
    }

    pub(super) fn total_active_conns(&self) -> usize {
        let loopback = self.active_loopback_conns.load(Ordering::Acquire);
        let lan = self
            .lan_conns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .total;
        loopback + lan
    }

    #[cfg(test)]
    pub(super) fn create_session(&self) -> Result<(String, SharedSession), CreateSessionError> {
        self.create_session_for_pool_at(SessionPool::Loopback, Instant::now())
    }

    pub(super) fn create_session_for_peer(
        &self,
        is_loopback: bool,
    ) -> Result<(String, SharedSession), CreateSessionError> {
        self.create_session_for_pool_at(SessionPool::from_loopback(is_loopback), Instant::now())
    }

    #[cfg(test)]
    pub(super) fn create_session_at(
        &self,
        now: Instant,
    ) -> Result<(String, SharedSession), CreateSessionError> {
        self.create_session_for_pool_at(SessionPool::Loopback, now)
    }

    pub(super) fn create_session_for_pool_at(
        &self,
        pool: SessionPool,
        now: Instant,
    ) -> Result<(String, SharedSession), CreateSessionError> {
        let verbose = self.verbose;
        let capacity = pool.capacity();

        // Phase 1: reap expired sessions and verify pool capacity BEFORE constructing a new
        // `QuireSession` + loading fonts so rejected requests do not waste CPU or memory on a
        // throwaway session, while still keeping font disk I/O outside `self.sessions`.
        let mut pre_revoked = Vec::new();
        let has_capacity = {
            let mut table = self.sessions.lock().map_err(|_| {
                CreateSessionError::Internal("session table lock poisoned".to_string())
            })?;
            table.reap_expired(now, verbose, &mut pre_revoked);
            table.pool_count(pool) < capacity || table.find_eviction_candidate(pool, now).is_some()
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

        // Phase 2: re-check pool capacity and evict within the same pool if needed to stay race-free.
        let mut revoked_sids = Vec::new();
        let sid = format!("quire-{token}");
        {
            let mut table = self.sessions.lock().map_err(|_| {
                CreateSessionError::Internal("session table lock poisoned".to_string())
            })?;
            table.reap_expired(now, verbose, &mut revoked_sids);
            if table.pool_count(pool) >= capacity {
                if let Some((evict_id, is_empty)) = table.find_eviction_candidate(pool, now) {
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
                    last_active: now,
                    pool,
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
