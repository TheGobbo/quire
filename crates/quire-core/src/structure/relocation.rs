//! One record of where top-level blocks moved after a structural edit, applied once to every
//! table keyed by block position.
//!
//! Merge, split, and block deletion change which node owns a block and at which index. Settings
//! that name a block by `(NodeId, block_index)` (`keep_with_next_blocks` and per-occurrence image
//! caption overrides) must follow the block they tagged, or vanish with it. Each edit describes
//! its moves once as a [`BlockRelocation`]; [`BlockRelocation::apply`] updates every table.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{AssetId, ImageSpec, NodeId, PhysicalBook};

/// A half-open run of old block indices `[start, next run's start)` that moved together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    start: usize,
    /// Where the block at `start` now lives, or `None` when the run's blocks were consumed.
    dest: Option<(NodeId, usize)>,
}

/// Where every top-level block of the edited source nodes moved. Nodes not listed kept all of
/// their blocks in place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BlockRelocation {
    sources: BTreeMap<NodeId, Vec<Run>>,
}

impl BlockRelocation {
    /// Every block of `merged` now follows the first `block_shift` blocks of `target`.
    pub(crate) fn merge(merged: NodeId, target: NodeId, block_shift: usize) -> Self {
        let mut relocation = Self::default();
        relocation.push_run(merged, 0, Some((target, block_shift)));
        relocation
    }

    /// `deleted` lists the removed block indices of `node`, in any order.
    pub(crate) fn delete(node: NodeId, deleted: &[usize]) -> Self {
        let mut sorted = deleted.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let mut relocation = Self::default();
        relocation.push_run(node, 0, Some((node, 0)));
        for (removed_before, &index) in sorted.iter().enumerate() {
            relocation.push_run(node, index, None);
            relocation.push_run(node, index + 1, Some((node, index - removed_before)));
        }
        relocation
    }

    /// Records that old blocks of `source` from `start` up to the next recorded run moved to
    /// consecutive indices beginning at `dest`, or were consumed when `dest` is `None`. Runs of
    /// one source are pushed in ascending `start`; a later run with the same `start` replaces
    /// an earlier empty one.
    pub(crate) fn push_run(&mut self, source: NodeId, start: usize, dest: Option<(NodeId, usize)>) {
        let runs = self.sources.entry(source).or_default();
        debug_assert!(runs.last().is_none_or(|run| run.start <= start));
        if runs.last().is_some_and(|run| run.start == start) {
            runs.pop();
        }
        runs.push(Run { start, dest });
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// `None` when `node` is not a relocated source (its blocks stayed put); otherwise the new
    /// home of block `index`, or `Some(None)` when the block was consumed.
    pub(crate) fn locate(&self, node: NodeId, index: usize) -> Option<Option<(NodeId, usize)>> {
        let runs = self.sources.get(&node)?;
        let at = runs.partition_point(|run| run.start <= index);
        let Some(run) = at.checked_sub(1).map(|i| runs[i]) else {
            return Some(None);
        };
        Some(
            run.dest
                .map(|(dest, first)| (dest, first + (index - run.start))),
        )
    }

    /// Moves every position-keyed entry of the relocated sources to its block's new home and
    /// drops entries whose block was consumed.
    pub(crate) fn apply(
        &self,
        volumes: &mut [PhysicalBook],
        image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    ) {
        if self.is_empty() {
            return;
        }
        for vol in volumes {
            let kwn = &mut vol.layout.keep_with_next_blocks;
            // Lift every source set out before inserting, so a source that also receives blocks
            // (a split's first half, a merge target) is never relocated twice.
            let lifted: Vec<(NodeId, BTreeSet<usize>)> = self
                .sources
                .keys()
                .filter_map(|id| kwn.remove(id).map(|set| (*id, set)))
                .collect();
            for (source, set) in lifted {
                for index in set {
                    if let Some(Some((dest, moved))) = self.locate(source, index) {
                        kwn.entry(dest).or_default().insert(moved);
                    }
                }
            }
        }
        for spec in image_overrides.values_mut() {
            let touched = spec.occurrence_caption_overrides.keys().any(|key| {
                ImageSpec::parse_occurrence_key(key)
                    .is_some_and(|(id, _)| self.sources.contains_key(&id))
            });
            if !touched {
                continue;
            }
            let mut next = BTreeMap::new();
            for (key, value) in std::mem::take(&mut spec.occurrence_caption_overrides) {
                let Some((node, mut path)) = ImageSpec::parse_occurrence_key(&key) else {
                    next.insert(key, value);
                    continue;
                };
                match self.locate(node, path[0]) {
                    None => {
                        next.insert(key, value);
                    }
                    Some(Some((dest, moved))) => {
                        path[0] = moved;
                        next.insert(ImageSpec::occurrence_key_path(dest, &path), value);
                    }
                    Some(None) => {}
                }
            }
            spec.occurrence_caption_overrides = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_relocation_shifts_survivors_down_and_drops_deleted_blocks() {
        let node = NodeId(4);
        let relocation = BlockRelocation::delete(node, &[5, 0, 2, 2]);
        let moved: Vec<_> = (0..7).map(|i| relocation.locate(node, i)).collect();
        assert_eq!(
            moved,
            vec![
                Some(None),
                Some(Some((node, 0))),
                Some(None),
                Some(Some((node, 1))),
                Some(Some((node, 2))),
                Some(None),
                Some(Some((node, 3))),
            ]
        );
        assert_eq!(relocation.locate(NodeId(5), 0), None);
    }

    #[test]
    fn merge_relocation_appends_every_block_after_the_target_prefix() {
        let relocation = BlockRelocation::merge(NodeId(2), NodeId(1), 3);
        assert_eq!(relocation.locate(NodeId(2), 0), Some(Some((NodeId(1), 3))));
        assert_eq!(relocation.locate(NodeId(2), 9), Some(Some((NodeId(1), 12))));
        assert_eq!(relocation.locate(NodeId(1), 0), None);
    }
}
