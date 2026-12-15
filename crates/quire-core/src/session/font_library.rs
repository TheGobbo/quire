use super::*;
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

    pub(super) fn book_font_tiers(&self) -> BTreeMap<BookFontTier, Vec<(&str, &UserFontEntry)>> {
        let mut tiers = BTreeMap::<_, Vec<_>>::new();
        for (key, font) in &self.archive_fonts {
            tiers
                .entry(key.tier)
                .or_default()
                .push((key.name.as_str(), font));
        }
        tiers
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
        let removal = self.removed_font_pins(names);
        if let Some(files) = reload {
            let previous = self.user_fonts.keys().cloned().collect::<Vec<_>>();
            let kept = files
                .iter()
                .filter(|(name, _)| !removal.names.contains(name))
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice()));
            self.project_font_change(&previous, kept, &removal.superseded, &[], &removal.pins)?;
        } else {
            self.project_font_change(requested, [], &removal.superseded, &[], &removal.pins)?;
        }
        Ok(removal)
    }

    // A successful library delete precedes an independently guarded typography
    // edit. Keep selected faces available through a failed edit, Undo and Redo.
    // A later save only packs faces actually used by that revision of the book.
    fn removed_font_pins(&self, names: BTreeSet<String>) -> FontRemoval {
        let mut removal = FontRemoval {
            names,
            pins: Vec::new(),
            superseded: Vec::new(),
        };
        let Some(project) = self.project.as_ref().filter(|book| !book.is_pdf()) else {
            return removal;
        };
        let mut referenced = project.referenced_font_families();
        for entry in self.undo_stack.iter().chain(&self.redo_stack) {
            referenced.extend(project.referenced_font_families_for(&entry.snap.volumes));
        }
        let mut digests = HashSet::new();
        let mut retained = FontShadowState::default();
        for name in &removal.names {
            let Some(font) = self.user_fonts.get(name) else {
                continue;
            };
            if !font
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
                    name: import_export::escape_rank_zero_font_name(name),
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

    pub fn apply_font_removal(&mut self, removal: FontRemoval) {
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

    /// A full disk reload may include changes deferred by this session earlier.
    pub fn check_font_reload_capacity(
        &mut self,
        files: &[(String, Vec<u8>)],
        remove_archive: &[String],
        reenable: &[String],
    ) -> Result<(), SessionError> {
        let previous: Vec<_> = self.user_fonts.keys().cloned().collect();
        self.check_font_library_change(
            &previous,
            files
                .iter()
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
            remove_archive,
            reenable,
        )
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
        self.project_font_change(replaced, files, remove_archive, reenable, &[])
    }

    fn project_font_change<'a>(
        &mut self,
        replaced: &[String],
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
        remove_archive: &[String],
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
                .is_some_and(|font| font.bytes == bytes)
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
                    self.user_font_entry(&name.name, font.bytes.clone()),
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
        let result = self.check_archive_change(before);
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
