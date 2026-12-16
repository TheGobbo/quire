use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::hash::{BuildHasher, RandomState};
use std::io::{ErrorKind, Read};
use std::path::Path;

use quire_core::library_rules::normalized_asset_key;
use quire_core::policy::MAX_SAFE_FILENAME_LEN;
use quire_core::sha256::sha256_bytes;
use quire_core::typeset::{FontDecision, FontQuarantineState, QuarantinedFontEntry};
use serde::{Deserialize, Serialize};

use crate::host::{HostOpError, atomic_write, is_regular_non_symlink_file};

// Each history counts names and font decisions against the same entry limit.
// A decision (64 hex digits, revision and enum) fits a single name allowance.
// Allow six JSON bytes per filename byte, 20 digits plus punctuation per
// revision, a full quarantine snapshot and 1 KiB for the envelope.
const HISTORY_BYTES: usize =
    2 * super::MAX_ASSET_HISTORY_ENTRIES * (6 * MAX_SAFE_FILENAME_LEN + 24)
        + super::quarantine::MAX_QUARANTINE_FILE_BYTES
        + 1024;
const HISTORY_FILE: &str = ".quire-history-v1";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct AssetLibraryState {
    #[serde(skip)]
    instance: u64,
    #[serde(skip)]
    checksum: Option<[u8; 32]>,
    epoch: u64,
    pub(super) quarantined: Vec<QuarantinedFontEntry>,
    pub(super) fonts: ChangeHistory,
    pub(super) craft: ChangeHistory,
}

/// A listing observes both histories under the same lock. Automatic session
/// sync must never advance a pending user's comparison point.
impl AssetLibraryState {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            // Scope version numbers to this server lifetime, not an authorization secret.
            instance: RandomState::new().hash_one(()),
            checksum: None,
            epoch: RandomState::new().hash_one(()),
            quarantined: Vec::new(),
            // A synced font revision of zero triggers a retry after a failed read.
            fonts: ChangeHistory::new(1, limit),
            craft: ChangeHistory::new(0, limit),
        }
    }

    /// On ordinary commands read just the checksum, independent of timestamp
    /// resolution. A listing or write always checks the complete file under lock.
    pub(super) fn changed(&self, root: &Path) -> bool {
        let path = root.join(HISTORY_FILE);
        let mut header = [0; 32];
        let on_disk = (is_regular_non_symlink_file(&path)
            && File::open(path)
                .and_then(|mut f| f.read_exact(&mut header))
                .is_ok())
        .then_some(header);
        on_disk != self.checksum
    }

    fn valid(&self) -> bool {
        self.fonts.valid() && self.craft.valid()
    }

    fn load(root: &Path) -> Result<Option<Self>, HostOpError> {
        let path = root.join(HISTORY_FILE);
        let io = |e| HostOpError::io(format!("read asset history: {e}"));
        let meta = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
            Ok(m) if m.is_file() && m.len() > HISTORY_BYTES as u64 => return Ok(None),
            Ok(m) if m.is_file() => m,
            _ => return Err(HostOpError::io("invalid asset history file")),
        };
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        File::open(path)
            .and_then(|f| f.take(HISTORY_BYTES as u64).read_to_end(&mut bytes))
            .map_err(io)?;
        if let Some((checksum, payload)) = bytes.split_first_chunk::<32>()
            && sha256_bytes(payload) == *checksum
            && let Ok(mut state) = serde_json::from_slice::<Self>(payload)
            && state.valid()
        {
            state.checksum = Some(*checksum);
            return Ok(Some(state));
        }
        Ok(None)
    }

    pub(super) fn save(&mut self, root: &Path) -> Result<(), HostOpError> {
        // Publishing an unreadable decision would erase unrelated purge
        // evidence when the next reader replaces the damaged history.
        if !self.valid() {
            return Err(HostOpError::io("invalid asset history"));
        }
        let mut bytes = vec![0; 32];
        let encode = |out: &mut Vec<u8>, state: &Self| {
            serde_json::to_writer(out, state)
                .map_err(|e| HostOpError::io(format!("encode asset history: {e}")))
        };
        encode(&mut bytes, self)?;
        if bytes.len() > HISTORY_BYTES {
            // Legacy and system font names need not obey upload bounds.
            // Expire older listings instead of blocking subsequent edits.
            self.fonts.expire();
            self.craft.expire();
            bytes.truncate(32);
            encode(&mut bytes, self)?;
        }
        if bytes.len() > HISTORY_BYTES {
            return Err(HostOpError::io("asset history exceeds its size limit"));
        }
        let checksum = sha256_bytes(&bytes[32..]);
        bytes[..32].copy_from_slice(&checksum);
        atomic_write(&root.join(HISTORY_FILE), &bytes)?;
        self.checksum = Some(checksum);
        Ok(())
    }

    /// A missing, damaged or rewound journal starts a new epoch. A token
    /// from the previous epoch must fail even if its counters happen to match.
    pub(super) fn refresh(
        &self,
        root: &Path,
        quarantined: Vec<QuarantinedFontEntry>,
    ) -> Result<Self, HostOpError> {
        let mut next = Self::load(root)?
            .filter(|disk| {
                disk.epoch != self.epoch
                    || (disk.fonts.rev >= self.fonts.rev && disk.craft.rev >= self.craft.rev)
            })
            .unwrap_or_else(|| {
                let mut state = Self::new(self.fonts.limit);
                if self.checksum.is_some() {
                    state.fonts.lost_decisions = true;
                    state.fonts.reset_after(self.fonts.rev);
                    state.craft.reset_after(self.craft.rev);
                }
                state
            });
        if self.checksum.is_some() && next.epoch != self.epoch {
            // Another process may already have replaced the broken history.
            next.fonts.lost_decisions = true;
            if next.fonts.rev == self.fonts.rev {
                next.fonts.record([]);
            }
            next.checksum = None;
        }
        next.instance = self.instance;
        next.fonts.limit = self.fonts.limit;
        next.craft.limit = self.craft.limit;
        // Boot and panic promotion can commit even after an interrupted edit.
        // Compare only quarantined entries, never active compile sentinels.
        if next.quarantined != quarantined {
            let keys = |entries: &[QuarantinedFontEntry]| {
                entries
                    .iter()
                    .map(|e| (e.digest.clone(), e.name.clone(), e.is_system_font))
                    .collect::<HashSet<_>>()
            };
            let old = keys(&next.quarantined);
            let new = keys(&quarantined);
            // A new crash always supersedes a previous approval.
            for (digest, _, _) in new.difference(&old) {
                next.fonts.decisions.remove(digest);
            }
            next.fonts.record(
                old.symmetric_difference(&new)
                    .flat_map(|(digest, name, _)| [digest.as_str(), name.as_str()]),
            );
            next.quarantined = quarantined;
            next.checksum = None;
        }
        if next.checksum.is_none() {
            next.save(root)?;
        }
        Ok(next)
    }

    pub(super) fn quarantine(&self) -> FontQuarantineState {
        FontQuarantineState {
            quarantined: self.quarantined.clone(),
            ..Default::default()
        }
    }

    /// Keep crash evidence for readers that missed both quarantine and removal.
    /// A book that already disabled a face needs an explicit approval to lift it.
    pub(super) fn blocked_digests(&self, book: Vec<QuarantinedFontEntry>) -> HashSet<String> {
        self.quarantine()
            .blocked_digests(&self.fonts.decisions, book)
    }

    pub(super) fn revision(&self) -> String {
        format!(
            "{:x}.{:x}.{}.{}",
            self.instance, self.epoch, self.craft.rev, self.fonts.rev
        )
    }

    fn parse_revision(&self, token: &str) -> Result<(u64, u64), HostOpError> {
        let mut parts = token.split('.');
        if parts.next().and_then(|s| u64::from_str_radix(s, 16).ok()) == Some(self.instance)
            && parts.next().and_then(|s| u64::from_str_radix(s, 16).ok()) == Some(self.epoch)
            && let Some(craft) = parts.next().and_then(|s| s.parse().ok())
            && let Some(fonts) = parts.next().and_then(|s| s.parse().ok())
            && parts.next().is_none()
            && craft <= self.craft.rev
            && fonts <= self.fonts.rev
        {
            return Ok((craft, fonts));
        }
        Err(HostOpError::AssetLibraryChanged)
    }

    pub(super) fn check_craft(&self, expected: Option<&str>, id: &str) -> Result<(), HostOpError> {
        if let Some(token) = expected {
            self.craft.check(self.parse_revision(token)?.0, [id])?;
        }
        Ok(())
    }

    pub(super) fn check_fonts<'a>(
        &self,
        expected: Option<&str>,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), HostOpError> {
        if let Some(token) = expected {
            self.fonts.check(self.parse_revision(token)?.1, names)?;
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct ChangeHistory {
    pub(super) rev: u64,
    pub(super) floor: u64,
    pub(super) touched: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    decisions: BTreeMap<String, (u64, FontDecision)>,
    #[serde(default)]
    lost_decisions: bool,
    #[serde(skip)]
    limit: usize,
}

impl ChangeHistory {
    fn new(rev: u64, limit: usize) -> Self {
        Self {
            rev,
            floor: 0,
            touched: BTreeMap::new(),
            decisions: BTreeMap::new(),
            lost_decisions: false,
            limit,
        }
    }

    fn valid(&self) -> bool {
        self.floor <= self.rev
            && self.touched.len() + self.decisions.len() <= super::MAX_ASSET_HISTORY_ENTRIES
            && self
                .decisions
                .iter()
                .all(|(digest, (rev, _))| *rev <= self.rev && FontDecision::valid_digest(digest))
            && self.touched.values().all(|r| *r <= self.rev)
    }

    fn reset_after(&mut self, previous: u64) {
        self.rev = previous.wrapping_add(1).max(1);
        self.expire();
    }

    fn expire(&mut self) {
        self.floor = self.rev;
        self.touched.clear();
        self.lost_decisions |= self
            .decisions
            .values()
            .any(|(_, d)| *d == FontDecision::Purged);
        self.decisions.clear();
    }

    pub(super) fn was_purged(&self, digest: &str) -> bool {
        matches!(self.decisions.get(digest), Some((_, FontDecision::Purged)))
    }

    /// Reinstalling after a complete purge is a new admission, never an
    /// approval of another book's disabled copy.
    pub(super) fn reinstalled(&mut self, digests: &[String]) {
        for digest in digests {
            self.decisions.remove(digest);
        }
    }

    pub(super) fn may_retain(&self, digest: &str) -> bool {
        match self.decisions.get(digest) {
            Some((_, decision)) => *decision != FontDecision::Purged,
            None => !self.lost_decisions,
        }
    }

    pub(super) fn record<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> u64 {
        self.record_fonts(names, [])
    }

    pub(super) fn record_fonts<'a>(
        &mut self,
        names: impl IntoIterator<Item = &'a str>,
        decisions: impl IntoIterator<Item = (String, FontDecision)>,
    ) -> u64 {
        self.rev = self.rev.wrapping_add(1).max(1);
        for name in names {
            self.touched.insert(name.to_owned(), self.rev);
            self.evict_oldest();
        }
        for (digest, decision) in decisions {
            // A file deletion alone can neither grant nor revoke approval.
            let decision = match (decision, self.decisions.get(&digest)) {
                (FontDecision::Removed, Some((_, previous))) => *previous,
                _ => decision,
            };
            self.decisions.insert(digest, (self.rev, decision));
            self.evict_oldest();
        }
        self.rev
    }

    fn evict_oldest(&mut self) {
        if self.touched.len() + self.decisions.len() <= self.limit {
            return;
        }
        // Prefer the decision to any number of aliases at the same revision.
        let oldest = self
            .touched
            .iter()
            .map(|(name, rev)| (*rev, false, name))
            .chain(
                self.decisions
                    .iter()
                    .map(|(digest, (rev, _))| (*rev, true, digest)),
            )
            .min();
        if let Some((rev, decision, key)) = oldest {
            let key = key.clone();
            if decision {
                self.lost_decisions |=
                    matches!(self.decisions.remove(&key), Some((_, FontDecision::Purged)));
            } else {
                self.touched.remove(&key);
                self.floor = self.floor.max(rev);
            }
        }
    }

    fn check<'a>(
        &self,
        since: u64,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), HostOpError> {
        if since == self.rev {
            return Ok(());
        }
        // Replay needs exact spellings to remove renamed IDs from books. Only
        // the write guard folds names across case and Unicode aliases.
        let requested: HashSet<_> = names.into_iter().map(normalized_asset_key).collect();
        if since < self.floor
            || self
                .touched
                .iter()
                .any(|(name, rev)| *rev > since && requested.contains(&normalized_asset_key(name)))
        {
            return Err(HostOpError::AssetLibraryChanged);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_decisions_do_not_share_names_and_expire_conservatively() {
        let digest = "a".repeat(64);
        let legacy = format!(":off:{digest}");
        let mut state = AssetLibraryState::new(1);
        state.fonts.record([legacy.as_str()]);
        assert!(state.blocked_digests(Vec::new()).is_empty());
        // A v1 journal without decision fields remains usable.
        let mut old = serde_json::to_value(&state).unwrap();
        for history in ["fonts", "craft"] {
            old[history]
                .as_object_mut()
                .unwrap()
                .remove("lost_decisions");
        }
        let mut state: AssetLibraryState = serde_json::from_value(old).unwrap();
        assert!(state.fonts.valid());
        assert!(state.fonts.may_retain(&digest));
        state.fonts.limit = 1;
        state.fonts.record_fonts(
            [legacy.as_str(), "A.ttf", "B.ttf", "C.ttf"],
            [(digest.clone(), FontDecision::Purged)],
        );
        assert!(state.blocked_digests(Vec::new()).contains(&digest));
        assert!(!state.fonts.may_retain(&digest));
        let name = format!(":on:{digest}");
        state.fonts.record([name.as_str()]);
        let disabled = vec![QuarantinedFontEntry {
            name,
            digest: digest.clone(),
            is_system_font: false,
        }];
        assert!(state.blocked_digests(disabled.clone()).contains(&digest));
        assert!(!state.fonts.may_retain(&digest));
        state
            .fonts
            .record_fonts(["A.ttf"], [(digest.clone(), FontDecision::Removed)]);
        assert!(state.fonts.may_retain(&digest));
        assert!(state.blocked_digests(disabled.clone()).contains(&digest));
        state
            .fonts
            .record_fonts(["A.ttf"], [(digest.clone(), FontDecision::Reenabled)]);
        assert!(state.blocked_digests(disabled).is_empty());
    }

    #[test]
    fn an_unreadable_new_decision_cannot_replace_an_earlier_purge() {
        let nonce = RandomState::new().hash_one(());
        let root = std::env::temp_dir().join(format!("quire-purge-{nonce}"));
        fs::create_dir(&root).unwrap();
        let digest = "a".repeat(64);
        let mut current = AssetLibraryState::new(8);
        current
            .fonts
            .record_fonts(["Book.ttf"], [(digest.clone(), FontDecision::Purged)]);
        current.save(&root).unwrap();
        let bytes = fs::read(root.join(HISTORY_FILE)).unwrap();
        for malformed in ["aa".to_owned(), "g".repeat(64)] {
            for decision in [FontDecision::Purged, FontDecision::Reenabled] {
                let mut next = current.clone();
                next.fonts
                    .record_fonts(["Other.ttf"], [(malformed.clone(), decision)]);
                assert!(next.save(&root).is_err());
                assert_eq!(fs::read(root.join(HISTORY_FILE)).unwrap(), bytes);
                let retained = AssetLibraryState::load(&root).unwrap().unwrap();
                assert!(retained.fonts.was_purged(&digest));
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn damaged_and_oversized_histories_expire_stale_tokens_without_blocking_fresh_edits() {
        let root = std::env::temp_dir().join(format!("quire-journal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join(HISTORY_FILE);
        let mut state = AssetLibraryState::new(super::super::MAX_ASSET_HISTORY_ENTRIES)
            .refresh(&root, Vec::new())
            .unwrap();
        for damage in ["missing", "truncated", "rewound"] {
            let snapshot = fs::read(&path).unwrap();
            state.craft.record(["Petal"]);
            state.save(&root).unwrap();
            let observed = state.revision();
            match damage {
                "missing" => fs::remove_file(&path).unwrap(),
                "truncated" => fs::write(&path, &snapshot[..32]).unwrap(),
                _ => fs::write(&path, snapshot).unwrap(),
            }
            state = state.refresh(&root, Vec::new()).unwrap();
            assert_eq!(
                state.check_craft(Some(&observed), "Petal"),
                Err(HostOpError::AssetLibraryChanged)
            );
            state.check_craft(Some(&state.revision()), "Petal").unwrap();
            let digest = "b".repeat(64);
            assert!(!state.fonts.may_retain(&digest));
            state
                .fonts
                .record_fonts(["Body.ttf"], [(digest.clone(), FontDecision::Removed)]);
            assert!(state.fonts.may_retain(&digest));
            state.save(&root).unwrap();
        }
        let observed = state.revision();
        let escaped = "\0".repeat(HISTORY_BYTES / 5);
        state.fonts.record([escaped.as_str()]);
        state.save(&root).unwrap();
        assert!(fs::metadata(&path).unwrap().len() < HISTORY_BYTES as u64);
        assert_eq!(
            state.check_fonts(Some(&observed), ["Old.ttf"]),
            Err(HostOpError::AssetLibraryChanged)
        );
        let current = state.refresh(&root, Vec::new()).unwrap();
        current
            .check_fonts(Some(&state.revision()), ["New.ttf"])
            .unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_foreign_or_evicted_listing_cannot_authorize_writes() {
        let mut state = AssetLibraryState::new(2);
        let foreign = AssetLibraryState::new(2).revision();
        let initial = state.revision();
        state.craft.record(["first"]);
        let recent = state.revision();
        state.craft.record(["second", "third"]);
        for invalid in ["", "malformed", &foreign, &initial] {
            assert_eq!(
                state.check_craft(Some(invalid), "new"),
                Err(HostOpError::AssetLibraryChanged)
            );
        }
        state.check_craft(Some(&recent), "first").unwrap();
        state.check_fonts(Some(&initial), ["first.ttf"]).unwrap();
        state.check_craft(None, "first").unwrap();
    }
}
