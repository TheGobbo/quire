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
