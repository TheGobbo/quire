//! Match the scanner's source spans to the editor's actual ordinals. One extra search
//! match can shift every later ordinal in a block without changing the spelling on screen.

use std::collections::{BTreeMap, HashMap};

use super::{CachedGroup, CachedHit, WordOccurrenceItem, is_url_token};
use crate::edit::replace::{ChangeOccurrence, ReplaceOptions, SampleWindow, search_with_locations};
use crate::model::{AssetId, ImageSpec, NodeId, Work};
use crate::policy::MAX_REVIEW_REPLACEMENT_SKIPS;

fn review_search() -> ReplaceOptions {
    ReplaceOptions {
        case_sensitive: false,
        whole_word: true,
        regex: false,
        include_titles: true,
        samples: SampleWindow {
            limit: 0,
            ..Default::default()
        },
        caption_placements: false,
        own_only: false,
        skip: None,
        only: None,
    }
}

#[derive(Default)]
pub(super) struct WordTargets {
    ordinals: Vec<Option<usize>>,
    // None means at least one hit could not be targeted or the selection cannot be sent intact.
    skip: Option<Vec<ChangeOccurrence>>,
}

impl WordTargets {
    pub(super) fn resolve(
        work: &Work,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        scope: Option<&[NodeId]>,
        group: &CachedGroup,
    ) -> Self {
        if is_url_token(&group.word) || group.word.contains('\u{00ad}') {
            return Self::default();
        }
        let by_span: HashMap<_, _> = group
            .hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| !hit.unreviewed_placement)
            .map(|(i, hit)| (hit.span, i))
            .collect();
        let mut ordinals = vec![None; group.hits.len()];
        let mut skip = Vec::new();
        let search = search_with_locations(
            work,
            image_overrides,
            scope,
            &group.word,
            &review_search(),
            Some(&mut |span, change| {
                if let Some(&i) = by_span.get(&span) {
                    ordinals[i] = Some(change.ordinal);
                } else if skip.len() < MAX_REVIEW_REPLACEMENT_SKIPS {
                    skip.push(change);
                }
            }),
        );
        let Ok(report) = search else {
            return Self::default();
        };
        // Every reviewed hit must be addressable, and the complement must be complete.
        let complete =
            ordinals.iter().all(Option::is_some) && report.matches == ordinals.len() + skip.len();
        Self {
            ordinals,
            skip: complete.then_some(skip),
        }
    }

    pub(super) fn exact(&self) -> bool {
        self.skip.as_ref().is_some_and(Vec::is_empty)
    }

    pub(super) fn skip(&self) -> &[ChangeOccurrence] {
        self.skip.as_deref().unwrap_or_default()
    }

    pub(super) fn ordinal(&self, index: usize) -> Option<usize> {
        self.ordinals.get(index).copied().flatten()
    }
}

/// Only unresolved rows on this page need a second lookup. A literal match has to occupy
/// exactly the scanner's span, even if the same text occurs earlier in the paragraph.
pub(super) fn locate_for_inspection(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    hits: &[CachedHit],
    items: &mut [WordOccurrenceItem],
) {
    let mut by_spelling = HashMap::new();
    for (i, (hit, item)) in hits.iter().zip(items.iter()).enumerate() {
        if item.change_ordinal.is_none() && !item.matched.is_empty() {
            by_spelling
                .entry(item.matched.clone())
                .or_insert_with(HashMap::new)
                .insert(hit.span, i);
        }
    }
    let options = ReplaceOptions {
        case_sensitive: true,
        whole_word: false,
        caption_placements: true,
        own_only: true,
        ..review_search()
    };
    for (text, spans) in by_spelling {
        let mut nodes: Vec<_> = spans.keys().map(|span| span.node_id).collect();
        nodes.sort_unstable();
        nodes.dedup();
        let mut located = Vec::new();
        let search = search_with_locations(
            work,
            image_overrides,
            Some(&nodes),
            &text,
            &options,
            Some(&mut |span, change| {
                if let Some(&i) = spans.get(&span) {
                    located.push((i, change.ordinal));
                }
            }),
        );
        if search.is_ok() {
            for (i, ordinal) in located {
                items[i].inspect_ordinal = Some(ordinal);
            }
        }
    }
}
