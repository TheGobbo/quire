use std::collections::{BTreeMap, HashSet};
use std::hash::{BuildHasher, RandomState};

use quire_core::library_rules::normalized_asset_key;

use crate::host::HostOpError;

pub(super) struct AssetLibraryState {
    instance: u64,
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
            // A synced font revision of zero triggers a retry after a failed read.
            fonts: ChangeHistory::new(1, limit),
            craft: ChangeHistory::new(0, limit),
        }
    }

    pub(super) fn revision(&self) -> String {
        format!("{:x}.{}.{}", self.instance, self.craft.rev, self.fonts.rev)
    }

    fn parse_revision(&self, token: &str) -> Result<(u64, u64), HostOpError> {
        let mut parts = token.split('.');
        if parts.next().and_then(|s| u64::from_str_radix(s, 16).ok()) == Some(self.instance)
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

pub(super) struct ChangeHistory {
    pub(super) rev: u64,
    pub(super) floor: u64,
    pub(super) touched: BTreeMap<String, u64>,
    limit: usize,
}

impl ChangeHistory {
    fn new(rev: u64, limit: usize) -> Self {
        Self {
            rev,
            floor: 0,
            touched: BTreeMap::new(),
            limit,
        }
    }

    pub(super) fn record<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> u64 {
        self.rev = self.rev.wrapping_add(1).max(1);
        for name in names {
            self.touched.insert(name.to_owned(), self.rev);
            if self.touched.len() > self.limit
                && let Some((oldest_id, oldest_rev)) = self
                    .touched
                    .iter()
                    .min_by_key(|(_, r)| **r)
                    .map(|(k, r)| (k.clone(), *r))
            {
                self.touched.remove(&oldest_id);
                self.floor = self.floor.max(oldest_rev);
            }
        }
        self.rev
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
