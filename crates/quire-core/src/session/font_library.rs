use super::*;

/// Swap only changed entries so projecting an upload never clones the entire
/// library. Applying the same swap twice restores the original map.
fn exchange(
    current: &mut BTreeMap<String, UserFontEntry>,
    changes: &mut BTreeMap<String, Option<UserFontEntry>>,
) {
    for (name, slot) in changes {
        *slot = match slot.take() {
            Some(font) => current.insert(name.clone(), font),
            None => current.remove(name),
        };
    }
}

impl QuireSession {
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
                embedded.insert(name.clone(), self.user_font_entry(name, font.bytes.clone()));
            }
        }
        if changes.is_empty() && embedded.is_empty() && lifted.is_empty() {
            return Ok(());
        }
        exchange(&mut self.user_fonts, &mut changes);
        exchange(&mut self.archive_fonts, &mut embedded);
        let candidate = self.resolved_fonts();
        let fonts = std::mem::replace(&mut self.fonts, candidate);
        let result = self.check_archive_change(before);
        self.fonts = fonts;
        exchange(&mut self.archive_fonts, &mut embedded);
        exchange(&mut self.user_fonts, &mut changes);
        self.quarantined_font_digests.extend(lifted);
        result
    }
}
