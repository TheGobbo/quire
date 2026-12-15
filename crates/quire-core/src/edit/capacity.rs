use std::collections::{BTreeMap, HashMap};

use super::EditError;
use crate::archive::{EditCapacity, json_bytes};
use crate::model::{AssetId, ImageSpec, NodeId, PhysicalBook, Work};
use crate::structure::subtitles;

/// The free editing functions only own a manuscript. A session supplies the
/// complete archive capacity and the books whose generated lines can change.
#[derive(Clone, Copy)]
pub(crate) struct EditBudget<'a> {
    pub capacity: EditCapacity,
    pub books: &'a [PhysicalBook],
}

impl EditBudget<'_> {
    pub fn manuscript(work: &Work, overrides: &BTreeMap<AssetId, ImageSpec>) -> Self {
        Self {
            capacity: EditCapacity::new(
                json_bytes(work) + json_bytes(overrides),
                work.assets.total_bytes(),
            ),
            books: &[],
        }
    }

    pub(super) fn check(self, work: &Work, mut change: EditGrowth) -> Result<(), EditError> {
        if !change.titles.is_empty() {
            for (index, line) in subtitles::revised_lines(work, self.books, change.titles)? {
                change.bytes += json_bytes(&line) - json_bytes(&self.books[index].subtitle);
            }
        }
        self.capacity
            .after(change.bytes)
            .map(|_| ())
            .map_err(EditError::ArchiveFull)
    }
}

/// Add signed deltas and check the final size, since a later change can free
/// space consumed earlier in the same atomic edit.
#[derive(Default)]
pub(super) struct EditGrowth {
    pub bytes: i64,
    pub titles: HashMap<NodeId, String>,
}

impl EditGrowth {
    pub fn text(&mut self, before: &str, after: &str) {
        self.bytes += json_bytes(after) - json_bytes(before);
    }
}
