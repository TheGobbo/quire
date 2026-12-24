mod history;

use super::*;
use crate::library_rules::{LibraryRuleError, normalized_asset_key, reviewed_quarantined_font};
use crate::typeset::{FontQuarantineState, QuarantinedFontEntry};
use std::cmp::Reverse;

/// A retained library tier still shadows the original book, including an
/// embedded file with the same name. Reinstallations take precedence over
/// earlier removals. Serialized ranks stay owned by the normal archive writer.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum BookFontTier {
    Retained(Reverse<u64>),
    Embedded(u32),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct BookFontKey {
    tier: BookFontTier,
    name: String,
}

impl BookFontKey {
    pub(super) fn embedded(name: String) -> Self {
        Self {
            tier: BookFontTier::Embedded(import_export::supplemental_font_rank(&name)),
            name,
        }
    }
}

/// Swap only changed entries so projecting an upload never clones the entire
/// library. Applying the same swap twice restores the original map.
fn exchange<K: Ord + Clone>(
    current: &mut BTreeMap<K, UserFontEntry>,
    changes: &mut BTreeMap<K, Option<UserFontEntry>>,
) {
    for (name, slot) in changes {
        *slot = match slot.take() {
            Some(font) => current.insert(name.clone(), font),
            None => current.remove(name),
        };
    }
}

/// A checked library change held while a host publishes its storage transaction.
/// The session is exclusively owned until commit. The plan contains no font bytes.
pub struct FontRemoval {
    names: BTreeSet<String>,
    pins: Vec<(String, BookFontKey)>,
    superseded: Vec<String>,
}

impl FontRemoval {
    pub fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

impl QuireSession {
    // The library owns the active variants, but an identical book copy can
    // have the earlier rank-zero name. Keep that name for shaping and saving
    // until another file claims it. Supplemental ranks never promote a file.
    fn portable_library_name(&self, name: &str, font: &UserFontEntry) -> String {
        self.portable_library_name_for(&self.archive_fonts, name, font)
    }

    fn portable_library_name_for(
        &self,
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
        name: &str,
        font: &UserFontEntry,
    ) -> String {
        let escaped = import_export::escape_rank_zero_font_name(name);
        let Some((key, _)) = archive_fonts.iter().find(|(key, entry)| {
            key.tier <= BookFontTier::Embedded(0)
                && key.name < escaped
                && entry.digest == font.digest
        }) else {
            return escaped;
        };
        let raw = key
            .name
            .strip_prefix("~sys~")
            .map(|tail| format!("~sys{tail}"));
        let claimed = crate::library_rules::find_colliding_name(
            self.user_fonts.keys().map(String::as_str),
            raw.as_deref().unwrap_or(&key.name),
        );
        if claimed.is_some_and(|live| self.user_fonts[live].digest != font.digest) {
            escaped
        } else {
            key.name.clone()
        }
    }

    pub(super) fn active_library_fonts_for(
        &self,
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
    ) -> Vec<(&str, String, &UserFontEntry)> {
        let mut seen = HashSet::new();
        let mut files = Vec::new();
        for (name, font) in &self.user_fonts {
            if !self.is_font_quarantined(&font.digest) && seen.insert(&font.digest) {
                files.push((
                    name.as_str(),
                    self.portable_library_name_for(archive_fonts, name, font),
                    font,
                ));
            }
        }
        files.sort_by(|a, b| (a.2.face_count != 1, &a.1).cmp(&(b.2.face_count != 1, &b.1)));
        files
    }

    pub(super) fn named_custom_fonts(&self) -> impl Iterator<Item = (&str, &UserFontEntry)> {
        self.user_fonts
            .iter()
            .map(|(name, font)| (name.as_str(), font))
            .chain(
                self.archive_fonts
                    .iter()
                    .map(|(key, font)| (key.name.as_str(), font)),
            )
    }

    pub(super) fn candidate_archive_font_meta(
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
    ) -> impl Iterator<Item = (&str, &str)> {
        archive_fonts
            .iter()
            .map(|(key, entry)| (key.name.as_str(), entry.mime.as_str()))
    }

    pub(super) fn book_font_tiers_from(
        archive_fonts: &BTreeMap<BookFontKey, UserFontEntry>,
    ) -> BTreeMap<BookFontTier, Vec<(&str, &UserFontEntry)>> {
        let mut tiers = BTreeMap::<_, Vec<_>>::new();
        for (key, font) in archive_fonts {
            tiers
                .entry(key.tier)
                .or_default()
                .push((key.name.as_str(), font));
        }
        tiers
    }

    /// An archive in this session may still own bytes that were removed from
    /// the library and another book. Keep its recovery actions available.
    pub fn quarantined_book_fonts(&self) -> Vec<QuarantinedFontEntry> {
        self.archive_fonts
            .iter()
            .filter(|(_, font)| self.is_font_quarantined(&font.digest))
            .map(|(key, font)| QuarantinedFontEntry {
                name: key.name.clone(),
                digest: font.digest.clone(),
                is_system_font: false,
            })
            .collect()
    }

    /// A library purge can leave an open book with its own disabled copy.
    /// Offer one recovery action per digest, preferring the library's label.
    pub fn include_quarantined_book_fonts(&self, entries: &mut Vec<QuarantinedFontEntry>) {
        let mut present: HashSet<_> = entries.iter().map(|e| e.digest.clone()).collect();
        entries.extend(
            self.quarantined_book_fonts()
                .into_iter()
                .filter(|e| present.insert(e.digest.clone())),
        );
    }

    /// Resolve against the same rows as the listing. A book-only row may join
    /// this transaction by digest without publishing any other book copies.
    pub fn review_font_quarantine(
        &self,
        state: &mut FontQuarantineState,
        query: &str,
    ) -> Result<(), LibraryRuleError> {
        let mut entries = state.quarantined.clone();
        self.include_quarantined_book_fonts(&mut entries);
        if let Some(entry) = reviewed_quarantined_font(query, &entries)?
            && entry.digest.eq_ignore_ascii_case(query.trim())
            && state.find_quarantined(query).is_none()
        {
            state.quarantined.push(entry.clone());
        }
        Ok(())
    }

    /// Replacing one filename cannot approve another copy of the same
    /// crash bytes. An open archive counts even when its face is inactive.
    pub fn superseded_font_digests(
        &self,
        candidates: impl IntoIterator<Item = String>,
        remaining: impl IntoIterator<Item = String>,
    ) -> Vec<String> {
        let mut gone: BTreeSet<_> = candidates.into_iter().collect();
        if !gone.is_empty() {
            for font in self.archive_fonts.values() {
                gone.remove(&font.digest);
            }
            for digest in remaining {
                gone.remove(&digest);
                if gone.is_empty() {
                    break;
                }
            }
        }
        gone.into_iter().collect()
    }

    /// Never delay a new crash quarantine, even on an unreadable or full
    /// library. Lifting a quarantine waits for the checked reload to commit.
    pub fn stage_font_quarantine(&mut self, blocked: &HashSet<String>) -> Vec<String> {
        let lifted = self
            .quarantined_font_digests
            .difference(blocked)
            .cloned()
            .collect();
        if !blocked.is_subset(&self.quarantined_font_digests) {
            self.set_quarantined_font_digests(
                self.quarantined_font_digests
                    .union(blocked)
                    .cloned()
                    .collect(),
            );
        }
        lifted
    }

    /// Check the exact reviewed spellings as a unit. A family action never purges
    /// an embedded or quarantined face. Native reloads also include any deferred
    /// library changes, whereas browser storage stays scoped to the current tab.
    pub fn prepare_font_removal(
        &mut self,
        requested: &[String],
        expected_state_version: Option<u64>,
        reload: Option<&[(String, Vec<u8>)]>,
    ) -> Result<FontRemoval, SessionError> {
        self.prepare_font_removal_with_lifts(requested, expected_state_version, reload, &[])
    }

    /// Native writes can also observe a peer's approval after a deferred reload.
    /// Preflight newly active aliases with the rest of the resulting library.
    pub fn prepare_font_removal_with_lifts(
        &mut self,
        requested: &[String],
        expected_state_version: Option<u64>,
        reload: Option<&[(String, Vec<u8>)]>,
        reenable: &[String],
    ) -> Result<FontRemoval, SessionError> {
        self.check_expected_state_version(expected_state_version)?;
        if requested.is_empty() {
            return Err(SessionError::InvalidInput(
                "filenames must not be empty".into(),
            ));
        }
        let mut names = BTreeSet::new();
        for name in requested {
            crate::library_rules::validate_asset_id(name)
                .map_err(|err| SessionError::InvalidInput(err.message))?;
            if !names.insert(name.clone()) {
                return Err(SessionError::InvalidInput("duplicate font filename".into()));
            }
        }
        let mut pending = names.clone();
        if let Some(files) = reload {
            for (name, bytes) in files {
                if pending.contains(name) && !self.is_font_quarantined(&font_bytes_digest(bytes)) {
                    pending.remove(name);
                }
            }
        } else {
            pending.retain(|name| {
                self.user_fonts
                    .get(name)
                    .is_none_or(|entry| self.is_font_quarantined(&entry.digest))
            });
        }
        if let Some(missing) = pending.pop_first() {
            return Err(SessionError::AssetNotFound(missing));
        }
        if let Some(files) = reload {
            self.plan_font_reload(files, names, &[], reenable)
        } else {
            self.plan_font_change(names, requested, [], &[], reenable)
        }
    }

    /// A filename removes a library entry. Only a confirmed quarantine digest
    /// can remove a book copy, including one already turned off in the library.
    pub fn prepare_file_removal(
        &mut self,
        names: &[String],
        purge: &[String],
    ) -> Result<FontRemoval, SessionError> {
        self.plan_font_change(names.iter().cloned().collect(), names, [], purge, purge)
    }

    /// Project the complete on-disk candidate, including changes this session
    /// deferred earlier. A replacement under the same logical name is an
    /// install, even when its spelling or bytes changed.
    pub fn prepare_font_reload(
        &mut self,
        files: &[(String, Vec<u8>)],
        purge: &[String],
        reenable: &[String],
    ) -> Result<FontRemoval, SessionError> {
        self.plan_font_reload(files, BTreeSet::new(), purge, reenable)
    }

    fn plan_font_reload(
        &mut self,
        files: &[(String, Vec<u8>)],
        mut removed: BTreeSet<String>,
        purge: &[String],
        reenable: &[String],
    ) -> Result<FontRemoval, SessionError> {
        let kept: Vec<_> = files
            .iter()
            .filter(|(name, _)| !removed.contains(name))
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let present: HashSet<_> = kept
            .iter()
            .map(|(name, _)| normalized_asset_key(name))
            .collect();
        let previous: Vec<_> = self.user_fonts.keys().cloned().collect();
        removed.extend(
            previous
                .iter()
                .filter(|name| !present.contains(&normalized_asset_key(name)))
                .cloned(),
        );
        self.plan_font_change(removed, &previous, kept, purge, reenable)
    }

    fn plan_font_change<'a>(
        &mut self,
        removed: BTreeSet<String>,
        replaced: &[String],
        kept: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        purge: &[String],
        reenable: &[String],
    ) -> Result<FontRemoval, SessionError> {
        let removal = self.removed_font_pins(removed, purge);
        let discarded = removal
            .superseded
            .iter()
            .chain(purge)
            .map(String::as_str)
            .collect::<Vec<_>>();
        self.project_font_change(replaced, kept, &discarded, reenable, &removal.pins)?;
        Ok(removal)
    }

    // A successful library delete precedes an independently guarded typography
    // edit. Keep selected faces available through a failed edit, Undo and Redo.
    // A later save only packs faces actually used by that revision of the book.
    fn removed_font_pins(&self, names: BTreeSet<String>, purge: &[String]) -> FontRemoval {
        let mut removal = FontRemoval {
            names,
            pins: Vec::new(),
            superseded: Vec::new(),
        };
        if removal.names.is_empty() {
            return removal;
        }
        let Some(project) = self.project.as_ref().filter(|book| !book.is_pdf()) else {
            return removal;
        };
        let referenced = self.removal_font_families(project, &removal.names);
        let mut digests = HashSet::new();
        let mut retained = FontShadowState::default();
        for name in &removal.names {
            let Some(font) = self.user_fonts.get(name) else {
                continue;
            };
            if self.is_font_quarantined(&font.digest)
                || purge.contains(&font.digest)
                || !font
                    .families_lower
                    .iter()
                    .any(|family| referenced.contains(family))
                || !digests.insert(&font.digest)
            {
                continue;
            }
            for (family, variant, variable) in font.parsed.face_variants() {
                retained.record(family, variant, variable);
            }
            removal.pins.push((
                name.clone(),
                BookFontKey {
                    tier: BookFontTier::Retained(Reverse(self.font_rev)),
                    name: self.portable_library_name(name, font),
                },
            ));
        }
        // Move identical bytes instead of keeping two copies. Repeated
        // replacements can also release older pins fully covered by the new
        // tier. Keep original archive entries and partially covered collections.
        for (key, font) in &self.archive_fonts {
            let covered = matches!(key.tier, BookFontTier::Retained(_))
                && !self.is_font_quarantined(&font.digest)
                && font
                    .parsed
                    .face_variants()
                    .iter()
                    .all(|(family, variant, variable)| {
                        retained.is_shadowed(family, *variant, *variable)
                    });
            if digests.contains(&font.digest) || covered {
                removal.superseded.push(font.digest.clone());
            }
        }
        removal
    }

    /// Hosts with incomplete history can verify the provenance of pending
    /// library copies before committing a reload that would retain them.
    pub fn pending_font_pins<'a>(
        &'a self,
        removal: &'a FontRemoval,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        removal
            .pins
            .iter()
            .map(|(name, _)| (name.as_str(), self.user_fonts[name].digest.as_str()))
    }

    pub fn apply_font_removal(&mut self, removal: FontRemoval) {
        if removal.names.is_empty() {
            return;
        }
        self.archive_fonts
            .retain(|_, font| !removal.superseded.contains(&font.digest));
        for (name, key) in removal.pins {
            if let Some(font) = self.user_fonts.remove(&name) {
                self.archive_fonts.insert(key, font);
            }
        }
        self.user_fonts
            .retain(|name, _| !removal.names.contains(name));
        self.invalidate_rendering();
        self.rebuild_fonts();
    }

    pub fn check_font_upload_capacity<'a>(
        &mut self,
        replaced: &[String],
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(), SessionError> {
        self.check_font_library_change(replaced, files, &[], &[])
    }

    /// Resolve a complete library change before the host publishes any part.
    /// Removing a file can select a longer alias or expose an embedded face.
    /// The candidate must leave revisions, cached output and history untouched.
    pub fn check_font_library_change<'a>(
        &mut self,
        replaced: &[String],
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        remove_archive: &[String],
        reenable: &[String],
    ) -> Result<(), SessionError> {
        let discarded = remove_archive
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        self.project_font_change(replaced, files, &discarded, reenable, &[])
    }

    fn project_font_change<'a>(
        &mut self,
        replaced: &[String],
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        remove_archive: &[&str],
        reenable: &[String],
        pins: &[(String, BookFontKey)],
    ) -> Result<(), SessionError> {
        if self.project.as_ref().is_none_or(Project::is_pdf) {
            return Ok(());
        }
        let before = self.edit_archive_capacity()?;
        let lifted: Vec<_> = reenable
            .iter()
            .filter_map(|digest| self.quarantined_font_digests.take(digest))
            .collect();
        let mut changes: BTreeMap<_, _> =
            replaced.iter().cloned().map(|name| (name, None)).collect();
        for (name, bytes) in files {
            if !self.quarantined_font_digests.is_empty()
                && self.is_font_quarantined(&font_bytes_digest(bytes))
            {
                continue;
            }
            if self
                .user_fonts
                .get(name)
                .is_some_and(|font| font.bytes.as_slice() == bytes)
            {
                changes.remove(name);
                continue;
            }
            changes.insert(name.to_owned(), self.user_font_entry(name, bytes.to_vec()));
        }
        let mut embedded = BTreeMap::new();
        for (name, font) in &self.archive_fonts {
            if remove_archive
                .iter()
                .any(|digest| digest.eq_ignore_ascii_case(&font.digest))
            {
                embedded.insert(name.clone(), None);
            } else if font.face_count == 0 && lifted.contains(&font.digest) {
                embedded.insert(
                    name.clone(),
                    self.user_font_entry(&name.name, font.bytes.as_slice().to_vec()),
                );
            }
        }
        if changes.is_empty() && embedded.is_empty() && lifted.is_empty() {
            return Ok(());
        }
        exchange(&mut self.user_fonts, &mut changes);
        exchange(&mut self.archive_fonts, &mut embedded);
        for (name, key) in pins {
            if let Some(font) = changes.get_mut(name).and_then(Option::take) {
                self.archive_fonts.insert(key.clone(), font);
            }
        }
        let candidate = self.resolved_fonts();
        let fonts = std::mem::replace(&mut self.fonts, candidate);
        let result = self.check_archive_change(before).map(|_| ());
        self.fonts = fonts;
        for (name, key) in pins {
            changes.insert(name.clone(), self.archive_fonts.remove(key));
        }
        exchange(&mut self.archive_fonts, &mut embedded);
        exchange(&mut self.user_fonts, &mut changes);
        self.quarantined_font_digests.extend(lifted);
        result
    }
}
