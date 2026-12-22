//! `mc:AlternateContent`: one thing in several forms, of which a reader shows the first that it can.

use std::io::Read;

use quire_core::importer::budget::ImportWarningLog;

use super::DocxParseContext;

/// An open `mc:AlternateContent`. The first branch that yields anything stands for the element, and
/// the branches after it are skipped.
#[derive(Default)]
pub(super) struct AltContentFrame {
    /// What the import had yielded where the open branch starts.
    branch_start: usize,
    settled: bool,
    /// The pictures that the open branch lost.
    branch_pictures: ImportWarningLog,
    /// The lost pictures to report for the element: those of the branch that stands for it, or of
    /// the first one that lost any when none does.
    lost_pictures: ImportWarningLog,
}

impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
    /// Where the warning about a lost picture goes. Inside `mc:AlternateContent` it waits, since
    /// another branch may hold the picture.
    pub(super) fn picture_warnings(&mut self) -> &mut ImportWarningLog {
        match self.alt_stack.last_mut() {
            Some(frame) => &mut frame.branch_pictures,
            None => self.warnings,
        }
    }

    pub(super) fn open_alternate(&mut self) {
        self.alt_stack.push(AltContentFrame::default());
    }

    /// Whether a branch already stands for the innermost element.
    pub(super) fn alternate_is_settled(&self) -> bool {
        self.alt_stack.last().is_some_and(|frame| frame.settled)
    }

    /// Starts a branch. `parsed` counts the content that the caller holds so far.
    pub(super) fn open_branch(&mut self, parsed: usize) {
        let start = self.yielded(parsed);
        if let Some(frame) = self.alt_stack.last_mut() {
            frame.branch_start = start;
        }
    }

    /// Ends a branch, which stands for the element if it yielded anything since it started.
    pub(super) fn close_branch(&mut self, parsed: usize) {
        let end = self.yielded(parsed);
        if let Some(frame) = self.alt_stack.last_mut() {
            let lost = std::mem::take(&mut frame.branch_pictures);
            frame.settled = end > frame.branch_start;
            if frame.settled || frame.lost_pictures.is_empty() {
                frame.lost_pictures = lost;
            }
        }
    }

    pub(super) fn close_alternate(&mut self) {
        if let Some(frame) = self.alt_stack.pop() {
            self.picture_warnings()
                .merge_from(frame.lost_pictures, None);
        }
    }

    /// `parsed` and everything that the import left out or changed with a notice of its own.
    fn yielded(&self, parsed: usize) -> usize {
        parsed
            .saturating_add(self.stats.text_boxes_dropped)
            .saturating_add(self.stats.shapes_omitted)
            .saturating_add(self.stats.unsupported_media_count)
            .saturating_add(self.stats.equations_flattened)
    }
}
