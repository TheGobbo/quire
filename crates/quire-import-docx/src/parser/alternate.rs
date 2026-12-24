//! `mc:AlternateContent`: one thing in several forms, of which a reader shows the first that it can.

use std::io::Read;

use quire_core::importer::budget::ImportWarningLog;

use super::DocxParseContext;
use super::media::UnsupportedMedia;

/// The pictures that a part of the document lost, as the import is to report them.
#[derive(Default)]
struct LostPictures {
    warnings: ImportWarningLog,
    unsupported: UnsupportedMedia,
}

impl LostPictures {
    fn is_empty(&self) -> bool {
        self.warnings.is_empty() && self.unsupported.count == 0
    }
}

/// An open `mc:AlternateContent`. The first branch that yields anything stands for the element, and
/// the branches after it are skipped.
pub(super) struct AltContentFrame {
    /// The XML depth of the element. Only its own tags and those of its branches act on the frame,
    /// so nothing nested in it can end it, whichever parser reads the tag.
    depth: usize,
    /// What the import had yielded where the open branch starts.
    branch_start: usize,
    settled: bool,
    /// The pictures that the open branch lost.
    branch_lost: LostPictures,
    /// The lost pictures to report for the element: those of the branch that stands for it, or of
    /// the first one that lost any when none does.
    lost: LostPictures,
}

/// Every `depth` here is the XML depth of the element that the tag belongs to, for its start and
/// its end alike.
impl<R: Read + std::io::Seek> DocxParseContext<'_, R> {
    /// Where the warning about a lost picture goes. Inside `mc:AlternateContent` it waits, since
    /// another branch may hold the picture.
    pub(super) fn picture_warnings(&mut self) -> &mut ImportWarningLog {
        match self.alt_stack.last_mut() {
            Some(frame) => &mut frame.branch_lost.warnings,
            None => self.warnings,
        }
    }

    /// Where a picture in a format that the book cannot show is counted. It waits like the warnings
    /// of [`Self::picture_warnings`].
    pub(super) fn unsupported_media(&mut self) -> &mut UnsupportedMedia {
        match self.alt_stack.last_mut() {
            Some(frame) => &mut frame.branch_lost.unsupported,
            None => &mut self.stats.unsupported_media,
        }
    }

    pub(super) fn open_alternate(&mut self, depth: usize) {
        self.alt_stack.push(AltContentFrame {
            depth,
            branch_start: 0,
            settled: false,
            branch_lost: LostPictures::default(),
            lost: LostPictures::default(),
        });
    }

    /// Whether the branch at `depth` comes after the one that stands for its element.
    pub(super) fn branch_is_superseded(&self, depth: usize) -> bool {
        self.alt_stack
            .last()
            .is_some_and(|frame| frame.settled && frame.depth + 1 == depth)
    }

    /// Starts the branch at `depth`. `parsed` counts the content that the caller holds so far.
    pub(super) fn open_branch(&mut self, depth: usize, parsed: usize) {
        let start = self.yielded(parsed);
        if let Some(frame) = self.frame_of_branch(depth) {
            frame.branch_start = start;
        }
    }

    /// Ends the branch at `depth`, which stands for its element if it yielded anything.
    pub(super) fn close_branch(&mut self, depth: usize, parsed: usize) {
        let end = self.yielded(parsed);
        if let Some(frame) = self.frame_of_branch(depth) {
            let lost = std::mem::take(&mut frame.branch_lost);
            frame.settled = end > frame.branch_start;
            if frame.settled || frame.lost.is_empty() {
                frame.lost = lost;
            }
        }
    }

    pub(super) fn close_alternate(&mut self, depth: usize) {
        if let Some(frame) = self.alt_stack.pop_if(|frame| frame.depth == depth) {
            self.picture_warnings()
                .merge_from(frame.lost.warnings, None);
            self.unsupported_media().merge_from(frame.lost.unsupported);
        }
    }

    fn frame_of_branch(&mut self, depth: usize) -> Option<&mut AltContentFrame> {
        self.alt_stack
            .last_mut()
            .filter(|frame| frame.depth + 1 == depth)
    }

    /// `parsed` and everything that the import left out or changed with a notice of its own. A lost
    /// picture is none of it, whatever the reason, since the next branch may hold the picture.
    fn yielded(&self, parsed: usize) -> usize {
        parsed
            .saturating_add(self.stats.text_boxes_dropped)
            .saturating_add(self.stats.shapes_omitted)
            .saturating_add(self.stats.equations_flattened)
    }
}
