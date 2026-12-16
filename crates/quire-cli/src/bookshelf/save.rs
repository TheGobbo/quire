//! A shelf save runs under the exclusive shelf lock. No fallible step may
//! remain after current.quire is replaced. Unpublished writes remove only the
//! checkpoints created by this attempt, keeping the previous restore points.
use super::{
    BookshelfEntry, HostOpError, checkpoint_retention, list_checkpoints, prune_old_checkpoints,
    unique_checkpoint_name,
};
use crate::host::{BackupFile, PendingFile, atomic_write};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct PendingSave<'a> {
    dir: &'a Path,
    created_dir: bool,
    checkpoints: Vec<PathBuf>,
    published: bool,
}

impl<'a> PendingSave<'a> {
    pub(super) fn start(dir: &'a Path) -> Result<Self, HostOpError> {
        let save = Self {
            dir,
            created_dir: !dir
                .try_exists()
                .map_err(|e| HostOpError::io(format!("read bookshelf dir: {e}")))?,
            checkpoints: Vec::new(),
            published: false,
        };
        fs::create_dir_all(dir.join("checkpoints"))
            .map_err(|e| HostOpError::io(format!("create bookshelf dir: {e}")))?;
        Ok(save)
    }

    pub(super) fn checkpoint(
        &mut self,
        now: u64,
        tag: &str,
        prepare: impl FnOnce(&Path) -> Result<PendingFile, HostOpError>,
    ) -> Result<(), HostOpError> {
        let dir = self.dir.join("checkpoints");
        let path = dir.join(unique_checkpoint_name(&dir, now, tag)?);
        prepare(&path)?.commit()?;
        self.checkpoints.push(path);
        Ok(())
    }

    pub(super) fn publish(
        mut self,
        mut entry: BookshelfEntry,
        current: Option<PendingFile>,
    ) -> Result<BookshelfEntry, HostOpError> {
        let dir = self.dir.join("checkpoints");
        let names = list_checkpoints(&dir);
        let (retained, obsolete) = if self.checkpoints.is_empty() {
            (names, Vec::new())
        } else {
            checkpoint_retention(names)
        };
        entry.checkpoints = retained;
        let bytes =
            serde_json::to_vec_pretty(&entry).map_err(|e| HostOpError::io(e.to_string()))?;
        let meta = self.dir.join("meta.json");
        // Reserve space for rollback before changing the published metadata.
        let previous = if current.is_some()
            && meta
                .try_exists()
                .map_err(|e| HostOpError::io(format!("read bookshelf metadata: {e}")))?
        {
            Some(BackupFile::prepare(&meta)?)
        } else {
            None
        };
        atomic_write(&meta, &bytes)?;
        if let Some(next) = current
            && let Err(error) = next.commit()
        {
            match previous {
                Some(file) => file.restore()?,
                None => fs::remove_file(&meta)
                    .map_err(|e| HostOpError::io(format!("roll back bookshelf metadata: {e}")))?,
            }
            return Err(error);
        }
        self.published = true;
        if !obsolete.is_empty() {
            prune_old_checkpoints(&dir, obsolete);
            entry.checkpoints = list_checkpoints(&dir);
        }
        Ok(entry)
    }
}

impl Drop for PendingSave<'_> {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        for path in &self.checkpoints {
            let _ = fs::remove_file(path);
        }
        if self.created_dir {
            let _ = fs::remove_dir(self.dir.join("checkpoints"));
            let _ = fs::remove_dir(self.dir);
        }
    }
}
