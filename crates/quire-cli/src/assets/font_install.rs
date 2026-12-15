use super::*;
use quire_core::library_rules::{
    check_font_conflicts, extract_font_upload_zip, font_upload_name, validate_font_upload,
};
use quire_core::typeset::{ExtractedFontFile, FontZipExtraction, is_zip_bytes};

impl AssetLibrary {
    /// Individual files and ZIPs follow the same admission and publication rules.
    pub fn install_font_upload(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
        expected_revision: Option<&str>,
    ) -> Result<InstalledFontsReport, HostOpError> {
        let extracted =
            if raw_filename.to_ascii_lowercase().ends_with(".zip") || is_zip_bytes(&bytes) {
                extract_font_upload_zip(&bytes)?
            } else {
                let filename = font_upload_name(raw_filename, &bytes)?;
                FontZipExtraction {
                    fonts: vec![ExtractedFontFile { filename, bytes }],
                    skipped_variable_count: 0,
                    skipped_corrupt_count: 0,
                    skipped_corrupt_names: Vec::new(),
                }
            };
        self.install_fonts(
            session,
            extracted,
            overwrite,
            expected_revision,
            PendingFile::write,
        )
    }

    pub(super) fn install_fonts(
        &self,
        session: &mut QuireSession,
        extracted: FontZipExtraction,
        overwrite: bool,
        expected_revision: Option<&str>,
        stage: impl FnMut(&Path, &[u8]) -> Result<PendingFile, HostOpError>,
    ) -> Result<InstalledFontsReport, HostOpError> {
        let (mut st, _lock) = self.locked_state()?;
        let mut quarantine = st.quarantine();
        let quarantined = quarantine.quarantined_digests();
        let mut admission_records = Vec::new();
        let mut faces_added = 0usize;
        for font in &extracted.fonts {
            if !quarantined.contains(&font_bytes_digest(&font.bytes)) {
                let record = validate_font_upload(&font.bytes)?;
                faces_added = faces_added.saturating_add(record.face_count);
                admission_records.push(record);
            }
        }

        let dir = self.root.join("fonts");
        let mut stored_names = Vec::new();
        let mut existing_paths = Vec::with_capacity(extracted.fonts.len());
        for font in &extracted.fonts {
            let existing = find_colliding_font_file(&dir, &font.filename)?;
            if let Some(ref path) = existing {
                stored_names.push(stored_file_name(path, &font.filename));
            }
            existing_paths.push(existing);
        }
        st.check_fonts(
            expected_revision,
            extracted
                .fonts
                .iter()
                .map(|font| font.filename.as_str())
                .chain(stored_names.iter().map(String::as_str)),
        )?;
        check_font_conflicts(&stored_names, overwrite)?;

        // Overwriting reloads the whole library. Read it before any write so
        // deferred sibling changes are included and a failed read changes nothing.
        let reload = !stored_names.is_empty();
        let mut replaced_digests = Vec::new();
        let mut files = if reload {
            read_user_font_files(&self.root)?
        } else {
            Vec::new()
        };
        files.retain(|(name, previous)| {
            let Some(index) = existing_paths.iter().position(|p| {
                p.as_ref()
                    .is_some_and(|p| p.file_name() == Some(name.as_ref()))
            }) else {
                return true;
            };
            if *previous != extracted.fonts[index].bytes {
                replaced_digests.push(font_bytes_digest(previous));
            }
            false
        });
        let retained = files.len();
        files.extend(
            extracted
                .fonts
                .into_iter()
                .map(|font| (font.filename, font.bytes)),
        );
        if reload {
            session.check_font_reload_capacity(&files, &[], &replaced_digests)
        } else {
            session.check_font_upload_capacity(
                &[],
                files.iter().map(|(n, b)| (n.as_str(), b.as_slice())),
            )
        }
        .map_err(HostOpError::from_session)?;

        let additions = &files[retained..];
        st.check_fonts(
            expected_revision,
            replaced_digests.iter().map(String::as_str),
        )?;
        for digest in replaced_digests {
            for entry in quarantine.remove_matching(&digest) {
                stored_names.extend([entry.name, entry.digest]);
            }
        }
        let filenames: Vec<_> = additions.iter().map(|(name, _)| name.clone()).collect();
        let update_quarantine = quarantine.quarantined != st.quarantined;
        if update_quarantine {
            st.check_fonts(expected_revision, stored_names.iter().map(String::as_str))?;
        }
        let mut next = st.clone();
        next.quarantined = quarantine.quarantined;
        let font_rev = next
            .fonts
            .record(filenames.iter().chain(&stored_names).map(String::as_str));
        self.publish(&mut st, next, |after| {
            publish_fonts(&dir, additions, existing_paths, stage, || {
                if update_quarantine {
                    self.quarantine.replace_quarantined(&after.quarantined)?;
                }
                Ok(())
            })
        })
        .inspect_err(|_| self.invalidate_font_meta_cache())?;
        let saved_paths = filenames
            .iter()
            .map(|name| dir.join(name).display().to_string())
            .collect();
        if reload {
            self.replace_session_fonts(session, files, st.quarantine().quarantined_digests());
        } else {
            for (name, bytes) in files {
                if !quarantined.contains(&font_bytes_digest(&bytes)) {
                    let _ = session.add_user_font_bytes(name, bytes);
                }
            }
        }
        Ok(InstalledFontsReport {
            filenames,
            saved_paths,
            faces_added,
            skipped_variable_count: extracted.skipped_variable_count,
            skipped_corrupt_count: extracted.skipped_corrupt_count,
            skipped_corrupt_names: extracted.skipped_corrupt_names,
            admission_records,
            font_rev,
            reloaded_session_fonts: reload,
        })
    }

    /// Guard the complete set against the original listing while holding the
    /// publication lock. Prepare every backup before deleting the first file.
    pub fn remove_fonts(
        &self,
        session: &mut QuireSession,
        names: &[String],
        expected_revision: &str,
        expected_state_version: Option<u64>,
    ) -> Result<u64, HostOpError> {
        let (mut st, _lock) = self.locked_state()?;
        st.check_fonts(Some(expected_revision), names.iter().map(String::as_str))?;
        let mut files = read_user_font_files(&self.root)?;
        let removal = session
            .prepare_font_removal(names, expected_state_version, Some(&files))
            .map_err(HostOpError::from_session)?;
        let dir = self.root.join("fonts");
        let mut deletes = Vec::with_capacity(names.len());
        for name in names {
            let path = dir.join(name);
            let backup = PendingFile::copy(&path, &path)?;
            deletes.push((path, backup));
        }
        let mut next = st.clone();
        next.fonts.record(names.iter().map(String::as_str));
        self.publish(&mut st, next, |_| {
            publish_font_files(Vec::new(), deletes, || Ok(()))
        })?;
        files.retain(|(name, _)| !removal.contains(name));
        session.apply_font_removal(removal);
        self.replace_session_fonts(session, files, st.quarantine().quarantined_digests());
        Ok(st.fonts.rev)
    }

    #[cfg(test)]
    pub fn install_font_bytes(
        &self,
        session: &mut QuireSession,
        raw_filename: &str,
        bytes: Vec<u8>,
        overwrite: bool,
    ) -> Result<(String, usize, u64), HostOpError> {
        let report = self.install_font_upload(session, raw_filename, bytes, overwrite, None)?;
        Ok((
            report.saved_paths[0].clone(),
            report.faces_added,
            report.font_rev,
        ))
    }
}

/// The library write lock covers staging, publication and any rollback. A
/// failed rename must not leave a mixture of old and new faces on disk.
fn publish_fonts(
    dir: &Path,
    prepared: &[(String, Vec<u8>)],
    existing_paths: Vec<Option<PathBuf>>,
    mut stage: impl FnMut(&Path, &[u8]) -> Result<PendingFile, HostOpError>,
    finish: impl FnOnce() -> Result<(), HostOpError>,
) -> Result<(), PublishFailure> {
    fs::create_dir_all(dir).map_err(|e| HostOpError::io(format!("create fonts dir: {e}")))?;
    let mut writes = Vec::with_capacity(prepared.len());
    let mut superseded = Vec::new();
    for ((name, bytes), existing) in prepared.iter().zip(existing_paths) {
        let dst = dir.join(name);
        let pending = stage(&dst, bytes)?;
        let undo = if let Some(old) = existing {
            let backup = PendingFile::copy(&old, &old)?;
            // On case-insensitive filesystems both spellings can name the
            // same entry. Delete an old spelling only for a distinct new file.
            if dst
                .try_exists()
                .map_err(|e| HostOpError::io(format!("stat font destination: {e}")))?
            {
                Undo::Restore(backup)
            } else {
                superseded.push((old, backup));
                Undo::Remove(dst)
            }
        } else {
            Undo::Remove(dst)
        };
        writes.push((pending, undo));
    }
    publish_font_files(writes, superseded, finish)
}

enum Undo {
    Remove(PathBuf),
    Restore(PendingFile),
}

fn publish_font_files(
    writes: Vec<(PendingFile, Undo)>,
    deletes: Vec<(PathBuf, PendingFile)>,
    finish: impl FnOnce() -> Result<(), HostOpError>,
) -> Result<(), PublishFailure> {
    let mut applied = Vec::with_capacity(writes.len() + deletes.len());
    let result = (|| {
        for (pending, undo) in writes {
            pending.commit()?;
            applied.push(undo);
        }
        for (old, backup) in deletes {
            fs::remove_file(&old).map_err(|e| HostOpError::io(format!("remove font: {e}")))?;
            applied.push(Undo::Restore(backup));
        }
        finish()
    })();
    result.map_err(|error| {
        let mut failure = None;
        for undo in applied.into_iter().rev() {
            let restored = match undo {
                Undo::Remove(path) => fs::remove_file(path)
                    .map_err(|e| HostOpError::io(format!("remove new font: {e}"))),
                Undo::Restore(file) => file.commit(),
            };
            if let Err(err) = restored {
                failure = Some(err);
            }
        }
        match failure {
            Some(err) => PublishFailure::Rollback(HostOpError::io(format!(
                "{error}. Font rollback failed: {err}"
            ))),
            None => error.into(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_font_deletions_restore_every_prior_member_and_leave_no_backups() {
        let root = std::env::temp_dir().join(format!("quire-removed-fonts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let names = ["A.ttf", "B.ttf", "C.ttf"];
        for fault in 0..=names.len() {
            let mut deletes = Vec::new();
            for (index, name) in names.iter().enumerate() {
                let path = root.join(name);
                fs::write(&path, name.as_bytes()).unwrap();
                let backup = PendingFile::copy(&path, &path).unwrap();
                // Removing a directory with remove_file fails even for privileged callers.
                let target = if index == fault { root.clone() } else { path };
                deletes.push((target, backup));
            }
            let result = publish_font_files(Vec::new(), deletes, || {
                assert_eq!(fault, names.len());
                Err(HostOpError::io("quarantine write failed"))
            });
            assert!(matches!(result, Err(PublishFailure::Unchanged(_))));
            for name in names {
                assert_eq!(fs::read(root.join(name)).unwrap(), name.as_bytes());
            }
            assert_eq!(fs::read_dir(&root).unwrap().count(), names.len());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
