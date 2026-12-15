use super::{HistoryEntry, ProjectSnapshot, QuireSession, SessionError};
use crate::archive::EditCapacity;
use crate::edit::EditError;

pub(super) enum HistoryStep {
    Undo,
    Redo,
}

/// The undo entry doubles as the rollback state until the edit is accepted.
/// Failed edits must also return any node IDs they tentatively allocated.
pub(super) struct PendingEdit {
    pub history: HistoryEntry,
    next_node_id: Option<u32>,
    capacity: EditCapacity,
}

impl QuireSession {
    /// Most edits can be validated from their exact text and metadata growth.
    /// Only if changing embedded fallbacks can affect the result do we need to
    /// materialize the edit for a preview and roll it back before returning.
    pub(super) fn checked_text_edit<T>(
        &mut self,
        dry_run: bool,
        snapshot: &mut Option<ProjectSnapshot>,
        capture: impl Fn(&Self) -> Option<ProjectSnapshot>,
        mut apply: impl FnMut(&mut super::Project, bool, EditCapacity) -> Result<(T, bool), EditError>,
    ) -> Result<T, SessionError> {
        let before = self.edit_archive_capacity()?;
        let reserve = self.reserve_fallbacks(self.project()?);
        if !dry_run {
            *snapshot = capture(self);
        }
        let first = before.after(reserve.unwrap_or(0));
        let attempt = match first {
            Ok(budget) => apply(self.project_mut()?, dry_run, budget),
            Err(limit) => Err(EditError::ArchiveFull(limit)),
        };
        let (output, refresh, verify) = match attempt {
            Ok((output, refresh)) => (output, refresh, false),
            Err(EditError::ArchiveFull(_)) if reserve.is_some() => {
                if dry_run {
                    *snapshot = capture(self);
                }
                let project = self.project_mut()?;
                let work = project.work().expect("editable project");
                let budget = crate::edit::EditBudget::manuscript(work, &project.image_overrides);
                let (output, refresh) = apply(project, false, budget.capacity)?;
                (output, refresh, true)
            }
            Err(error) => return Err(error.into()),
        };
        if !dry_run || verify {
            let result = (|| {
                if refresh {
                    self.project_mut()?.refresh_book_subtitles()?;
                }
                if verify {
                    self.check_archive_change(before)?;
                }
                Ok::<_, SessionError>(())
            })();
            if (dry_run || result.is_err())
                && let Some(previous) = snapshot.take()
            {
                self.apply_snapshot_to_project(previous)?;
            }
            result?;
        }
        Ok(output)
    }

    pub(super) fn begin_edit(
        &mut self,
        snapshot: Option<ProjectSnapshot>,
    ) -> Result<PendingEdit, SessionError> {
        Ok(PendingEdit {
            history: HistoryEntry {
                snap: snapshot.ok_or(SessionError::NoProject)?,
                exclusions: self.exclusions.clone(),
                merged_heading_kinds: self.merged_heading_kinds.clone(),
            },
            next_node_id: self.project()?.work().and_then(|w| w.next_node_id),
            capacity: self.edit_archive_capacity()?,
        })
    }

    pub(super) fn check_archive_change(&self, before: EditCapacity) -> Result<(), SessionError> {
        self.measure_archive_capacity()?
            .check_change(before)
            .map_err(|limit| EditError::ArchiveFull(limit).into())
    }

    /// Validate the complete candidate before invalidating a preview, publishing
    /// a new version or dropping redo history. Return the history budget outcome.
    pub(super) fn finish_edit<T>(
        &mut self,
        edit: PendingEdit,
        result: Result<T, SessionError>,
    ) -> Result<(T, bool), SessionError> {
        let value = match result.and_then(|value| {
            self.check_archive_change(edit.capacity)?;
            Ok(value)
        }) {
            Ok(value) => value,
            Err(error) => {
                self.roll_back_edit(edit.history, edit.next_node_id)?;
                return Err(error);
            }
        };
        let HistoryEntry {
            snap,
            exclusions,
            merged_heading_kinds,
        } = edit.history;
        Ok((
            value,
            self.push_snapshot_with_meta(snap, exclusions, merged_heading_kinds),
        ))
    }

    pub(super) fn finish_structure_edit<T>(
        &mut self,
        edit: Option<PendingEdit>,
        result: Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let Some(edit) = edit else {
            return result;
        };
        let (value, _) = self.finish_edit(edit, result)?;
        self.invalidate_compiled_all();
        Ok(value)
    }

    fn swap_history_entry(
        &mut self,
        entry: HistoryEntry,
    ) -> Result<(String, HistoryEntry), SessionError> {
        let (action, inverse_snap) = self.apply_snapshot_to_project(entry.snap)?;
        let inverse_excluded = std::mem::replace(&mut self.exclusions, entry.exclusions);
        let inverse_merged_kinds =
            std::mem::replace(&mut self.merged_heading_kinds, entry.merged_heading_kinds);
        Ok((
            action,
            HistoryEntry {
                snap: inverse_snap,
                exclusions: inverse_excluded,
                merged_heading_kinds: inverse_merged_kinds,
            },
        ))
    }

    fn roll_back_edit(
        &mut self,
        previous: HistoryEntry,
        next_node_id: Option<u32>,
    ) -> Result<HistoryEntry, SessionError> {
        let (_, candidate) = self.swap_history_entry(previous)?;
        if let Some(work) = self.project_mut()?.work_mut() {
            work.next_node_id = next_node_id;
        }
        Ok(candidate)
    }

    /// Font or artwork availability can change outside the project history.
    /// Reuse the inverse delta to restore a rejected transition and its stack.
    pub(super) fn step_history(
        &mut self,
        step: HistoryStep,
    ) -> Result<(String, HistoryEntry), SessionError> {
        let before = self.edit_archive_capacity()?;
        let next_node_id = self.project()?.work().and_then(|w| w.next_node_id);
        let entry = match step {
            HistoryStep::Undo => self
                .undo_stack
                .pop_back()
                .ok_or(SessionError::NothingToUndo)?,
            HistoryStep::Redo => self
                .redo_stack
                .pop_back()
                .ok_or(SessionError::NothingToRedo)?,
        };
        let (action, inverse) = self.swap_history_entry(entry)?;
        if let Err(error) = self.check_archive_change(before) {
            let original = self.roll_back_edit(inverse, next_node_id)?;
            match step {
                HistoryStep::Undo => self.undo_stack.push_back(original),
                HistoryStep::Redo => self.redo_stack.push_back(original),
            }
            return Err(error);
        }
        self.invalidate_compiled_all();
        Ok((action, inverse))
    }
}
