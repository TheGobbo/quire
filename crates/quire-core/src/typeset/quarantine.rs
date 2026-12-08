use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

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
}

/// Computes the canonical lowercase hex SHA-256 digest used to identify a font file in quarantine.
pub fn font_bytes_digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

fn normalized_font_match_key(name: &str) -> String {
    name.nfc()
        .collect::<String>()
        .to_lowercase()
        .nfc()
        .collect()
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

    /// Looks up a quarantined font entry by exact digest (case-insensitive) or normalized filename.
    pub fn find_quarantined(&self, digest_or_name: &str) -> Option<&QuarantinedFontEntry> {
        let query = digest_or_name.trim();
        if query.is_empty() {
            return None;
        }
        let norm_key = normalized_font_match_key(query);
        self.quarantined.iter().find(|entry| {
            entry.digest.eq_ignore_ascii_case(query)
                || (!entry.name.is_empty() && normalized_font_match_key(&entry.name) == norm_key)
        })
    }

    /// Re-enables a quarantined font (user, archive, or OS system font) by digest or filename.
    pub fn reenable(&mut self, digest_or_name: &str) -> Option<QuarantinedFontEntry> {
        let query = digest_or_name.trim();
        if query.is_empty() {
            return None;
        }
        let norm_key = normalized_font_match_key(query);
        let idx = self.quarantined.iter().position(|entry| {
            entry.digest.eq_ignore_ascii_case(query)
                || (!entry.name.is_empty() && normalized_font_match_key(&entry.name) == norm_key)
        })?;
        Some(self.quarantined.remove(idx))
    }

    /// Removes matching user/archive quarantine entries by digest or normalized filename.
    /// OS system fonts (`is_system_font == true`) are never un-quarantined by `remove` because
    /// Quire does not delete host OS font files; use `reenable` to turn them back on.
    pub fn remove_matching(&mut self, digest_or_name: &str) -> Vec<QuarantinedFontEntry> {
        let query = digest_or_name.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let norm_key = normalized_font_match_key(query);
        let mut removed = Vec::new();
        self.quarantined.retain(|entry| {
            if entry.is_system_font {
                return true;
            }
            let matches = entry.digest.eq_ignore_ascii_case(query)
                || (!entry.name.is_empty() && normalized_font_match_key(&entry.name) == norm_key);
            if matches {
                removed.push(entry.clone());
                false
            } else {
                true
            }
        });
        removed
    }

    /// Returns `true` when no state needs to be kept on disk.
    pub fn is_empty(&self) -> bool {
        self.in_flight.is_empty()
            && self.in_flight_by_owner.is_empty()
            && self.quarantined.is_empty()
            && self.last_oom_key.is_none()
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
}
