use super::{HistoryEntry, ProjectSnapshot, QuireSession, SessionError};
use crate::archive::{EditCapacity, json_bytes};
use crate::edit::EditError;
use crate::model::{ChapterExclusions, PhysicalBook};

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

/// Only the inputs read by the archive fallback scan can change which
/// embedded families travel with an otherwise unchanged manuscript.
pub(super) fn same_fallback_inputs(before: &PhysicalBook, after: &PhysicalBook) -> bool {
    let a = &before.layout;
    let b = &after.layout;
    before.node_ids == after.node_ids
        && before.title == after.title
        && before.subtitle == after.subtitle
        && before.author_line == after.author_line
        && before.toc == after.toc
        && a.font_family == b.font_family
        && a.added_pages == b.added_pages
        && a.include_end_page == b.include_end_page
        && a.end_page_title == b.end_page_title
        && a.end_page_subtitle == b.end_page_subtitle
        && a.chapter_label_mode == b.chapter_label_mode
        && a.chapter_label_text == b.chapter_label_text
        && a.scene_break_asset == b.scene_break_asset
        && a.scene_break_glyph == b.scene_break_glyph
}

impl QuireSession {
    /// Once the baseline is warm, a layout preview or edit normally visits
    /// just this book's settings. Only a change in file selection needs a rescan.
    pub(super) fn book_edit_capacity(
        &self,
        candidate: &PhysicalBook,
    ) -> Result<EditCapacity, SessionError> {
        let project = self.project()?;
        let old = project
            .volume(candidate.id)
            .ok_or(SessionError::VolumeNotFound(candidate.id))?;
        let same_art = project.custom_assets.is_empty()
            || old.layout.layout_artwork_assets() == candidate.layout.layout_artwork_assets();
        let same_fonts = (self.user_fonts.is_empty() && self.archive_fonts.is_empty())
            || (old
                .layout
                .selected_fonts()
                .eq(candidate.layout.selected_fonts())
                && (self.archive_fonts.is_empty() || same_fallback_inputs(old, candidate)));
        if same_art && same_fonts {
            return self
                .edit_archive_capacity()?
                .after(json_bytes(candidate) - json_bytes(old))
                .map_err(|limit| EditError::ArchiveFull(limit).into());
        }
        let mut volumes = project.volumes.clone();
        let index = volumes
            .iter()
            .position(|book| book.id == candidate.id)
            .expect("volume checked");
        volumes[index] = candidate.clone();
        self.books_edit_capacity(&volumes, &self.exclusions)
    }

    pub(super) fn books_edit_capacity(
        &self,
        volumes: &[PhysicalBook],
        exclusions: &ChapterExclusions,
    ) -> Result<EditCapacity, SessionError> {
        let project = self.project()?;
        let before = self.edit_archive_capacity()?;
        if self.user_fonts.is_empty()
            && self.archive_fonts.is_empty()
            && project.custom_assets.is_empty()
            && exclusions == &self.exclusions
        {
            return before
                .after(json_bytes(volumes) - json_bytes(&project.volumes))
                .map_err(|limit| EditError::ArchiveFull(limit).into());
        }
        let after = self.capacity_for_books(project, volumes, exclusions);
        after.check_change(before).map_err(EditError::ArchiveFull)?;
        Ok(after)
    }

    pub(super) fn commit_book(
        &mut self,
        action: &'static str,
        candidate: PhysicalBook,
        invalidate: fn(&mut Self, u32),
    ) -> Result<(), SessionError> {
        let after = self.book_edit_capacity(&candidate)?;
        let before = self
            .capture_meta_snapshot(action)
            .ok_or(SessionError::NoProject)?;
        let id = candidate.id;
        *self
            .project_mut_preserving_work()?
            .volume_mut(id)
            .ok_or(SessionError::VolumeNotFound(id))? = candidate;
        self.push_snapshot(before);
        invalidate(self, id);
        self.edit_capacity = after.into();
        Ok(())
    }

    /// Most edits can be validated from their exact text and metadata growth.
    /// Only if changing embedded fallbacks can affect the result do we need to
    /// materialize the edit for a preview and roll it back before returning.
    pub(super) fn checked_text_edit<T>(
        &mut self,
        dry_run: bool,
        snapshot: &mut Option<ProjectSnapshot>,
        capture: impl Fn(&Self) -> Option<ProjectSnapshot>,
        apply: impl FnMut(&mut super::Project, bool, EditCapacity) -> Result<(T, bool), EditError>,
    ) -> Result<T, SessionError> {
        self.checked_text_edit_with_cache_mode(dry_run, false, snapshot, capture, apply)
            .map(|(output, _)| output)
    }

    /// Runs a capacity-checked text edit. The returned `bool` is `true` when fallback-font
    /// verification re-measured the full archive capacity (already refreshing `WorkMetricsCache`
    /// with the post-edit `work_json_bytes`).
    pub(super) fn checked_text_edit_with_cache_mode<T>(
        &mut self,
        dry_run: bool,
        preserve_work_cache: bool,
        snapshot: &mut Option<ProjectSnapshot>,
        capture: impl Fn(&Self) -> Option<ProjectSnapshot>,
        mut apply: impl FnMut(&mut super::Project, bool, EditCapacity) -> Result<(T, bool), EditError>,
    ) -> Result<(T, bool), SessionError> {
        let before = self.edit_archive_capacity()?;
        let reserve = self.reserve_fallbacks(self.project()?, before);
        if !dry_run {
            *snapshot = capture(self);
        }
        let budget = reserve.unwrap_or(before);
        let attempt = match budget.check_change(before) {
            Ok(()) => {
                let project = if preserve_work_cache || dry_run {
                    self.project_mut_preserving_work()?
                } else {
                    self.project_mut()?
                };
                apply(project, dry_run, budget)
            }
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
                    let project = if preserve_work_cache && !verify {
                        self.project_mut_preserving_work()?
                    } else {
                        self.project_mut()?
                    };
                    project.refresh_book_subtitles()?;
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
        Ok((output, verify))
    }

    pub(super) fn begin_edit(
        &mut self,
        snapshot: Option<ProjectSnapshot>,
    ) -> Result<PendingEdit, SessionError> {
        Ok(PendingEdit {
            history: HistoryEntry::new(
                snapshot.ok_or(SessionError::NoProject)?,
                self.exclusions.clone(),
            ),
            next_node_id: self.project()?.work().and_then(|w| w.next_node_id),
            capacity: self.edit_archive_capacity()?,
        })
    }

    pub(super) fn check_archive_change(
        &self,
        before: EditCapacity,
    ) -> Result<EditCapacity, SessionError> {
        let after = self.measure_archive_capacity()?;
        after
            .check_change(before)
            .map_err(|limit| SessionError::from(EditError::ArchiveFull(limit)))?;
        Ok(after)
    }

    /// Validate the complete candidate before invalidating a preview, publishing
    /// a new version or dropping redo history. Return the history budget outcome and post-edit
    /// capacity so callers can keep `edit_capacity` warm across `invalidate_compiled_all`.
    pub(super) fn finish_edit<T>(
        &mut self,
        edit: PendingEdit,
        result: Result<T, SessionError>,
    ) -> Result<(T, bool), SessionError> {
        let (value, after, kept_history) = self.finish_edit_with_capacity(edit, result)?;
        self.edit_capacity = after.into();
        Ok((value, kept_history))
    }

    pub(super) fn finish_edit_with_capacity<T>(
        &mut self,
        edit: PendingEdit,
        result: Result<T, SessionError>,
    ) -> Result<(T, EditCapacity, bool), SessionError> {
        let (value, after) = match result.and_then(|value| {
            let after = self.check_archive_change(edit.capacity)?;
            Ok((value, after))
        }) {
            Ok(pair) => pair,
            Err(error) => {
                self.roll_back_edit(edit.history, edit.next_node_id)?;
                return Err(error);
            }
        };
        let HistoryEntry {
            snap, exclusions, ..
        } = edit.history;
        let kept_history = self.push_snapshot_with_meta(snap, exclusions);
        Ok((value, after, kept_history))
    }

    pub(super) fn finish_structure_edit<T>(
        &mut self,
        edit: Option<PendingEdit>,
        result: Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let Some(edit) = edit else {
            return result;
        };
        let (value, after, _) = self.finish_edit_with_capacity(edit, result)?;
        self.invalidate_compiled_all();
        self.edit_capacity = after.into();
        Ok(value)
    }

    fn swap_history_entry(
        &mut self,
        entry: HistoryEntry,
    ) -> Result<(String, HistoryEntry), SessionError> {
        let (action, inverse_snap) = self.apply_snapshot_to_project(entry.snap)?;
        let inverse_excluded = std::mem::replace(&mut self.exclusions, entry.exclusions);
        Ok((action, HistoryEntry::new(inverse_snap, inverse_excluded)))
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
        let after = match self.check_archive_change(before) {
            Ok(after) => after,
            Err(error) => {
                let original = self.roll_back_edit(inverse, next_node_id)?;
                match step {
                    HistoryStep::Undo => self.undo_stack.push_back(original),
                    HistoryStep::Redo => self.redo_stack.push_back(original),
                }
                return Err(error);
            }
        };
        self.invalidate_compiled_all();
        self.edit_capacity = after.into();
        Ok((action, inverse))
    }
}
