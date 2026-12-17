use super::*;
use quire_core::library_rules::{
    check_font_conflicts, extract_font_upload_zip, font_upload_name, is_font_zip_upload,
    validate_font_upload,
};
use quire_core::typeset::{ExtractedFontFile, FontZipExtraction};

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
        let extracted = if is_font_zip_upload(raw_filename, &bytes) {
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
        let mut quarantined = st.blocked_digests(session.quarantined_book_fonts());
        let digests = extracted
            .fonts
            .iter()
            .map(|font| font_bytes_digest(&font.bytes))
            .collect::<Vec<_>>();
        let retries: Vec<_> = digests
            .iter()
            .filter(|digest| {
                st.fonts.was_purged(digest) && quarantine.find_quarantined(digest).is_none()
            })
            .cloned()
            .collect();
        let existing_files = if retries.is_empty() {
            None
        } else {
            Some(read_user_font_files(&self.root)?)
        };
        let reinstalled = session.superseded_font_digests(
            retries,
            existing_files
                .iter()
                .flatten()
                .map(|(_, bytes)| font_bytes_digest(bytes)),
        );
        for digest in &reinstalled {
            quarantined.remove(digest);
        }
        let lifted = session.stage_font_quarantine(&quarantined);
        let mut admission_records = Vec::new();
        let mut faces_added = 0usize;
        for (font, digest) in extracted.fonts.iter().zip(digests) {
            if !quarantined.contains(&digest) {
                let record = validate_font_upload(&font.bytes)?;
                faces_added = faces_added.saturating_add(record.face_count);
                admission_records.push(record);
            } else if quarantine.find_quarantined(&digest).is_none() {
                quarantine.quarantined.push(QuarantinedFontEntry {
                    digest,
                    name: font.filename.clone(),
                    is_system_font: false,
                });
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
                .chain(stored_names.iter().chain(&reinstalled).map(String::as_str)),
        )?;
        check_font_conflicts(&stored_names, overwrite)?;
        let replaced_count = stored_names.len();

        // Overwriting reloads the whole library. Read it before any write so
        // deferred sibling changes are included and a failed read changes nothing.
        let reload = !stored_names.is_empty() || !reinstalled.is_empty();
        let mut replaced_digests = Vec::new();
        let mut files = match existing_files {
            Some(files) if reload => files,
            _ if reload => read_user_font_files(&self.root)?,
            _ => Vec::new(),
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
        let removal = if reload {
            let removal = session
                .prepare_font_reload(&files, &[], &lifted)
                .map_err(HostOpError::from_session)?;
            Self::check_font_pins(&st, session, &removal, &[])?;
            Some(removal)
        } else {
            session
                .check_font_upload_capacity(
                    &[],
                    files.iter().map(|(n, b)| (n.as_str(), b.as_slice())),
                )
                .map_err(HostOpError::from_session)?;
            None
        };

        let additions = &files[retained..];
        st.check_fonts(
            expected_revision,
            replaced_digests.iter().map(String::as_str),
        )?;
        let mut next = st.clone();
        next.fonts.reinstalled(&reinstalled);
        let mut decisions = Vec::new();
        let superseded = session.superseded_font_digests(
            replaced_digests
                .into_iter()
                .filter(|digest| quarantine.find_quarantined(digest).is_some()),
            files.iter().map(|(_, bytes)| font_bytes_digest(bytes)),
        );
        for digest in superseded {
            for entry in quarantine.remove_matching(&digest) {
                decisions.push((entry.digest.clone(), FontDecision::Purged));
                stored_names.extend([entry.name, entry.digest]);
            }
        }
        let filenames: Vec<_> = additions.iter().map(|(name, _)| name.clone()).collect();
        let update_quarantine = quarantine.quarantined != st.quarantined;
        if update_quarantine {
            st.check_fonts(expected_revision, stored_names.iter().map(String::as_str))?;
        }
        next.quarantined = quarantine.quarantined;
        let font_rev = next.fonts.record_fonts(
            filenames.iter().chain(&stored_names).map(String::as_str),
            decisions,
        );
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
        if let Some(removal) = removal {
            self.replace_session_fonts(
                session,
                files,
                st.blocked_digests(session.quarantined_book_fonts()),
                removal,
            );
        } else {
            for (name, bytes) in files {
                if !quarantined.contains(&font_bytes_digest(&bytes)) {
                    let _ = session.add_user_font_bytes(name, bytes);
                }
            }
        }
        Ok(InstalledFontsReport {
            replaced_count,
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
        let lifted =
            session.stage_font_quarantine(&st.blocked_digests(session.quarantined_book_fonts()));
        let mut files = read_user_font_files(&self.root)?;
        let removal = session
            .prepare_font_removal_with_lifts(names, expected_state_version, Some(&files), &lifted)
            .map_err(HostOpError::from_session)?;
        Self::check_font_pins(&st, session, &removal, names)?;
        let dir = self.root.join("fonts");
        let paths = names.iter().map(|name| dir.join(name)).collect();
        let mut next = st.clone();
        let decisions = files
            .iter()
            .filter(|(name, _)| removal.contains(name))
            .map(|(_, bytes)| (font_bytes_digest(bytes), FontDecision::Removed));
        next.fonts
            .record_fonts(names.iter().map(String::as_str), decisions);
        if let Err(error) = self.publish(&mut st, next, |_| delete_font_files(paths, || Ok(()))) {
            if matches!(error, HostOpError::RecoveryRequired(_)) {
                retain_missing_faces(session, &dir, &files, removal);
            }
            return Err(error);
        }
        files.retain(|(name, _)| !removal.contains(name));
        self.replace_session_fonts(
            session,
            files,
            st.blocked_digests(session.quarantined_book_fonts()),
            removal,
        );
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

/// Retain only the faces missing after a failed restore, before the next
/// library sync replaces this session's registry with the surviving files.
fn retain_missing_faces(
    session: &mut QuireSession,
    dir: &Path,
    files: &[(String, Vec<u8>)],
    checked: FontRemoval,
) {
    let missing: Vec<_> = files
        .iter()
        .filter(|(name, _)| checked.contains(name) && !is_regular_non_symlink_file(&dir.join(name)))
        .map(|(name, _)| name.clone())
        .collect();
    if !missing.is_empty() {
        // A surviving alias can make the partial change exceed archive capacity.
        // Keep the validated book snapshot until that reload fits.
        let recovery = session
            .prepare_font_removal(&missing, None, Some(files))
            .unwrap_or(checked);
        session.apply_font_removal(recovery);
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
    let mut respelled = Vec::new();
    for ((name, bytes), existing) in prepared.iter().zip(existing_paths) {
        let dst = dir.join(name);
        let pending = stage(&dst, bytes)?;
        let undo = if let Some(old) = existing {
            let backup = BackupFile::prepare(&old)?;
            // On case-insensitive filesystems both spellings can name the
            // same entry. Delete an old spelling only for a distinct new file.
            if dst
                .try_exists()
                .map_err(|e| HostOpError::io(format!("stat font destination: {e}")))?
            {
                respelled.push((old, dst));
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
    publish_font_files(writes, superseded, finish)?;
    for (old, new) in respelled {
        adopt_spelling(&old, &new);
    }
    Ok(())
}

pub(super) fn delete_font_files(
    paths: Vec<PathBuf>,
    finish: impl FnOnce() -> Result<(), HostOpError>,
) -> Result<(), PublishFailure> {
    let mut deletes = Vec::with_capacity(paths.len());
    for path in paths {
        let backup = BackupFile::prepare(&path)?;
        deletes.push((path, backup));
    }
    publish_font_files(Vec::new(), deletes, finish)
}

enum Undo {
    Remove(PathBuf),
    Restore(BackupFile),
}

fn publish_font_files(
    writes: Vec<(PendingFile, Undo)>,
    deletes: Vec<(PathBuf, BackupFile)>,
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
        let mut recoveries = Vec::new();
        for undo in applied.into_iter().rev() {
            let restored = match undo {
                Undo::Remove(path) => fs::remove_file(path)
                    .map_err(|e| HostOpError::io(format!("remove new font: {e}"))),
                Undo::Restore(file) => file.restore(),
            };
            match restored {
                Ok(()) => {}
                Err(HostOpError::RecoveryRequired(message)) => recoveries.push(message),
                Err(err) => failure = Some(err),
            }
        }
        if !recoveries.is_empty() {
            return PublishFailure::Rollback(HostOpError::RecoveryRequired(recoveries.join("\n")));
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
    fn recovery_preserves_the_book_and_leaves_surviving_library_faces_live() {
        let root = std::env::temp_dir().join(format!("quire-missing-faces-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let files = system_fonts::BUNDLED_LIBERATION_SERIF
            .iter()
            .enumerate()
            .map(|(i, bytes)| (format!("Face{i}.ttf"), bytes.to_vec()))
            .collect::<Vec<_>>();
        let names: Vec<_> = files.iter().map(|(name, _)| name.clone()).collect();
        let mut session = crate::assets::tests::session_with_project();
        for (name, bytes) in &files {
            fs::write(root.join(name), bytes).unwrap();
            session.add_user_font_bytes(name, bytes.clone());
        }
        let key = session.archive_font_key();
        assert_eq!(key.len(), files.len());
        let plan = session
            .prepare_font_removal(&names, None, Some(&files))
            .unwrap();
        fs::remove_file(root.join(&names[1])).unwrap();
        retain_missing_faces(&mut session, &root, &files, plan);
        assert_eq!(session.archive_font_key(), key);
        session.clear_fonts();
        assert_eq!(session.archive_font_key(), vec![key[1].clone()]);
        let mut replacement = files[1].1.clone();
        replacement.extend([0; 4]);
        session.add_user_font_bytes(&names[1], replacement.clone());
        assert_eq!(
            session.archive_font_key(),
            vec![(names[1].clone(), font_bytes_digest(&replacement))]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_rollback_names_every_recoverable_file_and_hides_it_from_the_library() {
        let root = std::env::temp_dir().join(format!("quire-font-recovery-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("fonts");
        fs::create_dir_all(&dir).unwrap();
        let mut deletes = Vec::new();
        for name in ["A.ttf", "B.ttf"] {
            let path = dir.join(name);
            fs::write(&path, name.as_bytes()).unwrap();
            deletes.push((path.clone(), BackupFile::prepare(&path).unwrap()));
        }
        let result = publish_font_files(Vec::new(), deletes, || {
            for name in ["A.ttf", "B.ttf"] {
                fs::create_dir(dir.join(name)).unwrap();
            }
            Err(HostOpError::io("quarantine write failed"))
        });
        let Err(PublishFailure::Rollback(HostOpError::RecoveryRequired(report))) = result else {
            panic!("expected recovery instructions");
        };
        let lib = AssetLibrary::with_system_fonts(root.clone(), Arc::new(FontRegistry::new()));
        assert!(lib.list().fonts.is_empty());
        assert!(read_user_font_files(&root).unwrap().is_empty());
        let mut originals = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let name = path.file_name().unwrap().to_str().unwrap();
                assert!(name.starts_with('.') && name.contains(".backup-"));
                assert!(report.contains(name));
                originals.push(fs::read_to_string(path).unwrap());
            }
        }
        originals.sort();
        assert_eq!(originals, ["A.ttf", "B.ttf"]);
        fs::remove_dir_all(root).unwrap();
    }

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
                let backup = BackupFile::prepare(&path).unwrap();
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
