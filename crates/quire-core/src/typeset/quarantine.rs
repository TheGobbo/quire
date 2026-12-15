use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::library_rules::reviewed_quarantined_font;
use crate::policy::MAX_ASSET_HISTORY_ENTRIES;
use crate::sha256::sha256_hex;

/// Content-addressed identity for an active non-bundled font participating in a compile or export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ActiveFontRef {
    /// Lowercase hex SHA-256 digest of the font file bytes.
    pub digest: String,
    /// Display filename, archive entry name, or OS font filename shown to the user if quarantined.
    pub name: String,
    /// `true` when this font was discovered from the host OS rather than uploaded or archived.
    #[serde(default)]
    pub is_system_font: bool,
}

/// Persistent record for a non-bundled font automatically skipped after a crash during compile or export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct QuarantinedFontEntry {
    /// Lowercase hex SHA-256 digest of the font file bytes.
    pub digest: String,
    /// Display filename or archive entry name shown in the Studio notice and font library.
    pub name: String,
    /// `true` when this font belongs to the host OS font directory (cannot be deleted by Quire).
    #[serde(default)]
    pub is_system_font: bool,
}

/// A digest, never a filename, identifies the user's decision. An ordinary
/// library removal permits retention without re-enabling a disabled book copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum FontDecision {
    Removed,
    Purged,
    Reenabled,
}

impl FontDecision {
    pub fn valid_digest(digest: &str) -> bool {
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }
}

/// Persistent crash-attribution state shared across Local Native (`font-quarantine.json`)
/// and Browser Mode (`localStorage`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct FontQuarantineState {
    /// Legacy unowned in-flight list (promoted unconditionally on startup for backwards compatibility).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub in_flight: Vec<ActiveFontRef>,
    /// Owner-keyed in-flight compile sentinels (`pid-...` on Native, `tab-...` in Browser Mode).
    /// Only owners confirmed no longer alive are promoted on startup so live concurrent tabs or
    /// sibling CLI/server processes never quarantine each other's healthy fonts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub in_flight_by_owner: BTreeMap<String, Vec<ActiveFontRef>>,
    /// Fonts skipped automatically on subsequent loads until the user re-enables or removes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<QuarantinedFontEntry>,
    /// Canonical digest set of the most recent browser `wasm_oom` failure so a repeated OOM on
    /// the exact same active non-bundled fonts is attributed and quarantined, while a one-off
    /// giant-book OOM does not turn off healthy fonts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_oom_key: Option<String>,
    /// Hosts without a separate asset history keep the latest decision per digest here.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions: BTreeMap<String, (u64, FontDecision)>,
    /// Changes only on a decision or a new quarantine, never on ordinary compile activity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_revision: Option<u64>,
    /// Readers older than this revision may have missed a purge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purge_floor: Option<u64>,
}

/// Computes the canonical lowercase hex SHA-256 digest used to identify a font file in quarantine.
pub fn font_bytes_digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

fn dedupe_and_sort_refs(refs: Vec<ActiveFontRef>) -> Vec<ActiveFontRef> {
    let mut deduped: Vec<ActiveFontRef> = Vec::with_capacity(refs.len());
    for font_ref in refs {
        let digest = font_ref.digest.trim().to_ascii_lowercase();
        if digest.is_empty() {
            continue;
        }
        if let Some(existing) = deduped
            .iter_mut()
            .find(|e| e.digest.eq_ignore_ascii_case(&digest))
        {
            if existing.name.is_empty() && !font_ref.name.trim().is_empty() {
                existing.name = font_ref.name.trim().to_string();
            }
            // Prefer non-system classification if the same bytes exist in the user library too.
            existing.is_system_font &= font_ref.is_system_font;
            continue;
        }
        deduped.push(ActiveFontRef {
            digest,
            name: font_ref.name.trim().to_string(),
            is_system_font: font_ref.is_system_font,
        });
    }
    deduped.sort_by(|a, b| a.digest.cmp(&b.digest).then_with(|| a.name.cmp(&b.name)));
    deduped
}

fn canonical_refs_key(refs: &[ActiveFontRef]) -> Option<String> {
    let mut digests: Vec<String> = refs
        .iter()
        .map(|r| r.digest.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    digests.sort();
    digests.dedup();
    (!digests.is_empty()).then(|| digests.join(","))
}

impl FontQuarantineState {
    /// Promotes any legacy `in_flight` entries AND every `in_flight_by_owner` entry whose owner
    /// is NOT in `live_owners`. Leaves live sibling owners untouched.
    pub fn promote_dead_owners(
        &mut self,
        live_owners: &HashSet<String>,
    ) -> Vec<QuarantinedFontEntry> {
        let mut to_promote = std::mem::take(&mut self.in_flight);
        let dead_keys: Vec<String> = self
            .in_flight_by_owner
            .keys()
            .filter(|owner| !live_owners.contains(*owner))
            .cloned()
            .collect();
        for key in dead_keys {
            if let Some(refs) = self.in_flight_by_owner.remove(&key) {
                to_promote.extend(refs);
            }
        }
        if to_promote.is_empty() {
            return Vec::new();
        }
        self.promote_refs(&to_promote)
    }

    /// Promotes `refs` into `quarantined`, deduplicating by lowercase digest.
    /// Returns the entries newly added to `quarantined`.
    pub fn promote_refs(&mut self, refs: &[ActiveFontRef]) -> Vec<QuarantinedFontEntry> {
        let mut added = Vec::new();
        for font_ref in refs {
            let digest = font_ref.digest.trim().to_ascii_lowercase();
            if digest.is_empty() {
                continue;
            }
            self.decisions.remove(&digest);
            let name = font_ref.name.trim().to_string();
            if let Some(existing) = self
                .quarantined
                .iter_mut()
                .find(|entry| entry.digest.eq_ignore_ascii_case(&digest))
            {
                if existing.name.is_empty() && !name.is_empty() {
                    existing.name = name;
                }
                existing.is_system_font &= font_ref.is_system_font;
                continue;
            }
            let entry = QuarantinedFontEntry {
                digest,
                name,
                is_system_font: font_ref.is_system_font,
            };
            added.push(entry.clone());
            self.quarantined.push(entry);
        }
        self.quarantined
            .sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.digest.cmp(&b.digest)));
        added
    }

    /// Updates ONLY `owner_id`'s in-flight sentinel without touching other live tabs/processes.
    pub fn set_owner_in_flight(&mut self, owner_id: &str, refs: Vec<ActiveFontRef>) {
        let owner = owner_id.trim();
        if owner.is_empty() {
            return;
        }
        let deduped = dedupe_and_sort_refs(refs);
        if deduped.is_empty() {
            self.in_flight_by_owner.remove(owner);
        } else {
            self.in_flight_by_owner.insert(owner.to_string(), deduped);
        }
    }

    /// Clears ONLY `owner_id`'s in-flight sentinel after clean completion.
    pub fn clear_owner_in_flight(&mut self, owner_id: &str) -> bool {
        self.in_flight_by_owner.remove(owner_id.trim()).is_some()
    }

    /// Records ONE browser `wasm_oom` fatal event across all simultaneously executing `owner_ids`:
    /// removes their in-flight sentinels, computes the deduplicated union of their active fonts,
    /// and on first occurrence remembers its canonical digest key without quarantining; a second
    /// consecutive OOM event on the exact same active font set promotes them to `quarantined`.
    pub fn record_oom_for_owners(&mut self, owner_ids: &[String]) -> Vec<QuarantinedFontEntry> {
        let mut combined = Vec::new();
        for owner_id in owner_ids {
            if let Some(refs) = self.in_flight_by_owner.remove(owner_id.trim()) {
                combined.extend(refs);
            }
        }
        let refs = dedupe_and_sort_refs(combined);
        let Some(key) = canonical_refs_key(&refs) else {
            return Vec::new();
        };
        if self.last_oom_key.as_deref() == Some(key.as_str()) {
            self.last_oom_key = None;
            self.promote_refs(&refs)
        } else {
            self.last_oom_key = Some(key);
            Vec::new()
        }
    }

    /// Clears any recorded OOM suspect key after a clean compile completion.
    pub fn clear_oom_suspect(&mut self) -> bool {
        self.last_oom_key.take().is_some()
    }

    /// Returns the set of quarantined lowercase hex SHA-256 digests.
    pub fn quarantined_digests(&self) -> HashSet<String> {
        self.quarantined
            .iter()
            .map(|entry| entry.digest.to_ascii_lowercase())
            .collect()
    }

    /// A missed purge still excludes that digest. An open book retains an
    /// earlier block until an explicit approval, even after history expires.
    pub fn blocked_digests(
        &self,
        decisions: &BTreeMap<String, (u64, FontDecision)>,
        book: impl IntoIterator<Item = QuarantinedFontEntry>,
    ) -> HashSet<String> {
        let mut blocked = self.quarantined_digests();
        for (digest, (_, decision)) in decisions {
            if *decision == FontDecision::Purged {
                blocked.insert(digest.clone());
            }
        }
        for entry in book {
            if !matches!(
                decisions.get(&entry.digest),
                Some((_, FontDecision::Reenabled))
            ) {
                blocked.insert(entry.digest);
            }
        }
        blocked
    }

    fn advance_policy(&mut self) -> u64 {
        let revision = self
            .policy_revision
            .unwrap_or_default()
            .wrapping_add(1)
            .max(1);
        self.policy_revision = Some(revision);
        revision
    }

    /// A later crash supersedes any earlier approval of these bytes.
    pub fn record_promotions(&mut self, added: &[QuarantinedFontEntry]) {
        if !added.is_empty() {
            self.advance_policy();
        }
    }

    /// Journal a successful decision alongside the crash state when the host
    /// has no separate asset journal. A fresh install clears only a prior purge.
    pub fn record_decision(&mut self, digest: String, decision: FontDecision) {
        self.save_decision(digest, decision, MAX_ASSET_HISTORY_ENTRIES);
    }

    fn save_decision(&mut self, digest: String, decision: FontDecision, limit: usize) {
        let revision = self.advance_policy();
        self.decisions.insert(digest, (revision, decision));
        if self.decisions.len() > limit
            && let Some((digest, &(old, decision))) =
                self.decisions.iter().min_by_key(|(_, (rev, _))| *rev)
        {
            if decision == FontDecision::Purged {
                self.purge_floor = Some(old);
            }
            let digest = digest.clone();
            self.decisions.remove(&digest);
        }
    }

    /// A v1 state without a journal is valid. An approval contradicting an
    /// active quarantine, or one with no trustworthy revision, is never usable.
    pub fn valid_decisions(&self) -> bool {
        let Some(revision) = self.policy_revision else {
            return self.decisions.is_empty() && self.purge_floor.is_none();
        };
        if revision == 0
            || self
                .purge_floor
                .is_some_and(|floor| floor == 0 || floor > revision)
            || self.decisions.len() > MAX_ASSET_HISTORY_ENTRIES
        {
            return false;
        }
        let active = self.quarantined_digests();
        self.decisions.iter().all(|(digest, (rev, decision))| {
            (1..=revision).contains(rev)
                && FontDecision::valid_digest(digest)
                && (*decision != FontDecision::Reenabled || !active.contains(digest))
        })
    }

    /// A warm session can no longer verify whether its files survived a purge.
    /// A cold load starts from the currently available library instead.
    pub fn follows(&self, prior: &Self) -> bool {
        let seen = prior.policy_revision.unwrap_or_default();
        if self.policy_revision.unwrap_or_default() < seen
            || self.purge_floor.is_some_and(|floor| floor > seen)
        {
            return false;
        }
        // A previously unseen approval cannot predate the reader's snapshot,
        // even if its last disabled copy is now held by an open book alone.
        if self.decisions.iter().any(|(digest, decision)| {
            decision.1 == FontDecision::Reenabled
                && decision.0 <= seen
                && prior.decisions.get(digest) != Some(decision)
        }) {
            return false;
        }
        let active = self.quarantined_digests();
        prior.quarantined.iter().all(|entry| {
            active.contains(&entry.digest)
                || self
                    .decisions
                    .get(&entry.digest)
                    .is_some_and(|(rev, _)| *rev > seen)
        })
    }

    /// An existing open book is not a fresh installation of a purged file.
    pub fn reinstalled(&mut self, digest: &str) -> bool {
        if !matches!(self.decisions.get(digest), Some((_, FontDecision::Purged))) {
            return false;
        }
        self.record_decision(digest.to_owned(), FontDecision::Removed);
        true
    }

    /// An ambiguous name cannot authorize a decision.
    pub fn find_quarantined(&self, query: &str) -> Option<&QuarantinedFontEntry> {
        reviewed_quarantined_font(query, &self.quarantined)
            .ok()
            .flatten()
    }

    fn take_quarantined(
        &mut self,
        query: &str,
        allow_system: bool,
    ) -> Option<QuarantinedFontEntry> {
        let mut entry = self.find_quarantined(query)?.clone();
        if entry.is_system_font && !allow_system {
            return None;
        }
        entry.digest.make_ascii_lowercase();
        self.quarantined
            .retain(|other| !other.digest.eq_ignore_ascii_case(&entry.digest));
        Some(entry)
    }

    /// Re-enable the selected user, archive or system font.
    pub fn reenable(&mut self, query: &str) -> Option<QuarantinedFontEntry> {
        self.take_quarantined(query, true)
    }

    /// Removal cannot lift a block on a system font that Quire cannot delete.
    pub fn remove_matching(&mut self, query: &str) -> Vec<QuarantinedFontEntry> {
        self.take_quarantined(query, false).into_iter().collect()
    }

    /// Returns `true` when no state needs to be kept on disk.
    pub fn is_empty(&self) -> bool {
        self.in_flight.is_empty()
            && self.in_flight_by_owner.is_empty()
            && self.quarantined.is_empty()
            && self.last_oom_key.is_none()
            && self.policy_revision.is_none()
            && self.purge_floor.is_none()
            && self.decisions.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font_ref(payload: &[u8], name: &str, is_system_font: bool) -> ActiveFontRef {
        ActiveFontRef {
            digest: font_bytes_digest(payload),
            name: name.into(),
            is_system_font,
        }
    }

    #[test]
    fn dead_owner_promotion_preserves_live_sibling_owners() {
        let d_dead = font_bytes_digest(b"dead-tab-font");
        let d_live = font_bytes_digest(b"live-tab-font");
        let mut state = FontQuarantineState::default();
        state.set_owner_in_flight(
            "tab-dead",
            vec![font_ref(b"dead-tab-font", "Dead.ttf", false)],
        );
        state.set_owner_in_flight(
            "tab-live",
            vec![font_ref(b"live-tab-font", "Live.ttf", false)],
        );

        let live: HashSet<String> = ["tab-live".to_string()].into_iter().collect();
        let promoted = state.promote_dead_owners(&live);
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].digest, d_dead);
        let q = state.quarantined_digests();
        assert!(q.contains(&d_dead));
        assert!(!q.contains(&d_live));
        assert!(state.in_flight_by_owner.contains_key("tab-live"));
        assert!(!state.in_flight_by_owner.contains_key("tab-dead"));
    }

    #[test]
    fn repeated_oom_promotes_only_on_second_consecutive_event_even_with_overlapping_owners() {
        let d = font_bytes_digest(b"oom-font");
        let mut state = FontQuarantineState::default();
        // Two overlapping owners in ONE fatal OOM event must count as a single strike, never two.
        state.set_owner_in_flight("tab-1", vec![font_ref(b"oom-font", "Huge.ttf", false)]);
        state.set_owner_in_flight("tab-2", vec![font_ref(b"oom-font", "Huge.ttf", false)]);
        assert!(
            state
                .record_oom_for_owners(&["tab-1".into(), "tab-2".into()])
                .is_empty()
        );
        assert!(!state.quarantined_digests().contains(&d));
        assert!(state.in_flight_by_owner.is_empty());

        // A second consecutive OOM event on the exact same active font set promotes it.
        state.set_owner_in_flight("tab-3", vec![font_ref(b"oom-font", "Huge.ttf", false)]);
        let promoted = state.record_oom_for_owners(&["tab-3".into()]);
        assert_eq!(promoted.len(), 1);
        assert!(state.quarantined_digests().contains(&d));
    }

    #[test]
    fn system_font_cannot_be_unquarantined_by_remove_only_by_reenable() {
        let d = font_bytes_digest(b"os-font");
        let mut state = FontQuarantineState::default();
        state.promote_refs(&[font_ref(b"os-font", "SystemBad.ttf", true)]);
        assert!(state.remove_matching(&d).is_empty());
        assert!(state.quarantined_digests().contains(&d));
        let restored = state.reenable(&d).expect("reenable system font");
        assert!(restored.is_system_font);
        assert!(!state.quarantined_digests().contains(&d));
    }

    #[test]
    fn reenable_and_remove_match_by_digest_or_case_folded_name() {
        let d1 = font_bytes_digest(b"font-one");
        let d2 = font_bytes_digest(b"font-two");
        let mut state = FontQuarantineState::default();
        state.promote_refs(&[
            font_ref(b"font-one", "Cafe\u{0301}.ttf", false),
            font_ref(b"font-two", "Second.otf", false),
        ]);

        let restored = state.reenable("caf\u{00e9}.ttf").expect("reenable by name");
        assert_eq!(restored.digest, d1);
        let q = state.quarantined_digests();
        assert!(!q.contains(&d1));
        assert!(q.contains(&d2));

        let removed = state.remove_matching(&d2.to_ascii_uppercase());
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].name, "Second.otf");
        assert!(state.quarantined.is_empty());
    }

    #[test]
    fn a_font_digest_never_selects_a_filename_in_any_order() {
        let regular = font_ref(b"regular", "Book.ttf", false);
        for id in [regular.digest.clone(), regular.digest.to_ascii_uppercase()] {
            for system in [false, true] {
                let alias = font_ref(b"italic", &id, false);
                let mut selected = regular.clone();
                selected.is_system_font = system;
                let mut state = FontQuarantineState::default();
                state.promote_refs(&[alias, selected]);
                for _ in 0..2 {
                    state.quarantined.reverse();
                    let mut approval = state.clone();
                    assert_eq!(
                        approval.find_quarantined(&id).unwrap().digest,
                        regular.digest
                    );
                    assert_eq!(approval.reenable(&id).unwrap().digest, regular.digest);
                    assert!(approval.find_quarantined(&id).is_none());
                    assert!(approval.reenable(&id).is_none());
                    let mut removal = state.clone();
                    let removed = removal.remove_matching(&id);
                    if system {
                        assert!(removed.is_empty());
                        assert_eq!(removal, state);
                    } else {
                        assert_eq!(removed, [state.find_quarantined(&id).unwrap().clone()]);
                        assert_eq!(removal, approval);
                    }
                    assert!(removal.remove_matching(&id).is_empty());
                }
            }
        }
    }

    #[test]
    fn a_shared_normalized_filename_cannot_choose_between_different_bytes() {
        for system in [false, true] {
            let mut state = FontQuarantineState::default();
            state.promote_refs(&[
                font_ref(b"regular", "Café.ttf", false),
                font_ref(b"italic", "CAFE\u{301}.TTF", system),
            ]);
            for name in ["Café.ttf", "cafe\u{301}.ttf"] {
                state.quarantined.reverse();
                let before = state.clone();
                assert!(state.find_quarantined(name).is_none());
                assert!(state.reenable(name).is_none());
                assert!(state.remove_matching(name).is_empty());
                assert_eq!(state, before);
            }
        }
    }

    #[test]
    fn the_last_decision_follows_bytes_across_missed_transitions_and_expiry() {
        let mut state = FontQuarantineState::default();
        let regular = font_ref(b"body", "Body.ttf", false);
        let italic = font_ref(b"italic", "Body-Italic.ttf", false);
        let mut held = state.promote_refs(std::slice::from_ref(&regular));
        state.record_promotions(&held);
        held[0].name = "Book.ttf".into();
        let digest = regular.digest.clone();
        let blocked = |s: &FontQuarantineState, held: &[QuarantinedFontEntry]| {
            s.blocked_digests(&s.decisions, held.iter().cloned())
                .contains(&digest)
        };
        for _ in 0..2 {
            assert!(blocked(&state, &[]));
            state.remove_matching(&digest);
            state.save_decision(digest.clone(), FontDecision::Purged, 1);
            assert!(blocked(&state, &[]));
            assert!(blocked(&state, &held));
            assert!(!state.reinstalled(&italic.digest));
            let purge_revision = state.policy_revision;
            let current = state.clone();
            let mut reinstall = state.clone();
            assert!(reinstall.reinstalled(&digest));
            assert!(!blocked(&reinstall, &[]));
            assert!(blocked(&reinstall, &held));
            state.save_decision(italic.digest.clone(), FontDecision::Reenabled, 1);
            assert_eq!(state.purge_floor, purge_revision);
            assert!(!state.follows(&FontQuarantineState::default()));
            assert!(state.follows(&current));
            assert_eq!(state.decisions.len(), 1);
            assert!(blocked(&state, &held));
            state.save_decision(digest.clone(), FontDecision::Reenabled, 1);
            assert!(!blocked(&state, &held));
            let added = state.promote_refs(std::slice::from_ref(&regular));
            state.record_promotions(&added);
            assert!(!state.decisions.contains_key(&digest));
        }
    }

    #[test]
    fn legacy_quarantine_json_keeps_its_shape_until_a_decision() {
        let legacy =
            br#"{"quarantined":[{"digest":"aa","name":"body.ttf","is_system_font":false}]}"#;
        let mut state: FontQuarantineState = serde_json::from_slice(legacy).unwrap();
        assert_eq!(serde_json::to_vec(&state).unwrap(), legacy);
        assert_eq!(
            serde_json::to_vec(&FontQuarantineState::default()).unwrap(),
            b"{}"
        );
        state.record_decision("bb".repeat(32), FontDecision::Purged);
        let revision = state.policy_revision;
        state.set_owner_in_flight("owner", vec![font_ref(b"a", "A.ttf", false)]);
        state.clear_owner_in_flight("owner");
        assert_eq!(state.policy_revision, revision);
        let stored = serde_json::to_vec(&state).unwrap();
        assert_eq!(
            serde_json::from_slice::<FontQuarantineState>(&stored).unwrap(),
            state
        );
    }

    #[test]
    fn an_unverifiable_history_cannot_approve_previously_disabled_bytes() {
        let mut state = FontQuarantineState::default();
        let regular = font_ref(b"body", "Body.ttf", false);
        let digest = regular.digest.clone();
        assert!(state.valid_decisions());
        state.record_decision(digest.clone(), FontDecision::Reenabled);
        let old = state.clone();
        let added = state.promote_refs(std::slice::from_ref(&regular));
        state.record_promotions(&added);
        assert!(state.valid_decisions());
        assert!(!state.decisions.contains_key(&digest));
        assert!(!old.follows(&state));
        assert!(!FontQuarantineState::default().follows(&state));

        let mut stale = state.clone();
        stale.decisions = old.decisions;
        assert!(!stale.valid_decisions());
        stale.quarantined.clear();
        assert!(!stale.follows(&state));
        stale.record_decision(digest, FontDecision::Reenabled);
        assert!(stale.valid_decisions());
        assert!(stale.follows(&state));
        let mut purged = state.clone();
        purged.quarantined.clear();
        purged.record_decision(regular.digest.clone(), FontDecision::Purged);
        assert!(!stale.follows(&purged));
        let approved = stale.clone();
        stale.record_decision("b".repeat(64), FontDecision::Purged);
        assert!(stale.follows(&approved));

        for bad in ["x".into(), "A".repeat(64), "g".repeat(64)] {
            let mut malformed = stale.clone();
            malformed.record_decision(bad, FontDecision::Reenabled);
            assert!(!malformed.valid_decisions());
        }
        for rev in [None, Some(0), Some(1)] {
            let mut malformed = stale.clone();
            malformed.policy_revision = rev;
            assert!(!malformed.valid_decisions());
        }
        stale.purge_floor = Some(100);
        assert!(!stale.valid_decisions());
        stale.purge_floor = None;
        stale.decisions = (0..=MAX_ASSET_HISTORY_ENTRIES)
            .map(|i| (format!("{i:064x}"), (1, FontDecision::Reenabled)))
            .collect();
        assert!(!stale.valid_decisions());
    }
}
