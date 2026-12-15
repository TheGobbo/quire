use std::collections::{BTreeMap, HashSet};

use crate::archive::json_bytes;
use crate::model::{
    AssetId, Block, ImagePlacement, ImageSpec, MAX_OCCURRENCE_CAPTION_OVERRIDES, NodeId, Work,
};

use super::{ImageCaptionState, image_caption_state, replace::SelectionFilter};

/// A shared override has one match owner (the first use in the preview scope).
/// When only some placements should change, keep the shared value and store
/// the edit on those placements. Explicit per-placement captions stay independent.
#[derive(Default)]
pub(super) struct CaptionScope {
    pub seen: HashSet<AssetId>,
    partial: BTreeMap<AssetId, CaptionTargets>,
}

#[derive(Default)]
struct CaptionTargets {
    keys: Vec<String>,
    outside: bool,
    owner: Option<NodeId>,
    before: String,
    capacity: usize,
}

impl CaptionScope {
    pub fn new(
        work: &Work,
        overrides: &BTreeMap<AssetId, ImageSpec>,
        scope: Option<&HashSet<NodeId>>,
        filter: &SelectionFilter,
    ) -> Self {
        let only = filter.is_only();
        let mut plan = Self::default();
        if (scope.is_none() && !only)
            || !overrides
                .values()
                .any(|s| s.placement != ImagePlacement::Hidden && s.caption_override.is_some())
        {
            return plan;
        }

        let mut path = Vec::new();
        for node in work.reading_order_nodes() {
            let in_scope = scope.is_none_or(|ids| ids.contains(&node.id));
            visit_images(&node.blocks, &mut path, &mut |id, path| {
                let Some(spec) = overrides.get(id) else {
                    return;
                };
                let key = ImageSpec::occurrence_key_path(node.id, path);
                let ImageCaptionState::Override(text) = image_caption_state(overrides, id, &key)
                else {
                    return;
                };
                if text.trim().is_empty() {
                    return;
                }
                let targets = plan
                    .partial
                    .entry(id.clone())
                    .or_insert_with(|| CaptionTargets {
                        before: text.to_owned(),
                        capacity: MAX_OCCURRENCE_CAPTION_OVERRIDES
                            .saturating_sub(spec.occurrence_caption_overrides.len()),
                        ..Default::default()
                    });
                if !in_scope || (only && targets.owner.is_some()) {
                    targets.outside = true;
                    return;
                }
                targets.owner.get_or_insert(node.id);
                if targets.keys.len() <= targets.capacity {
                    targets.keys.push(key);
                }
            });
        }
        plan.partial.retain(|id, targets| {
            let Some(owner) = targets.owner else {
                return false;
            };
            // Filtering by node must not reassign an earlier owner's caption
            // to an unselected image, shifting later ordinals in a blockquote.
            if !filter.allows_node(owner) {
                plan.seen.insert(id.clone());
                return false;
            }
            targets.outside
        });
        plan
    }

    pub fn split(&self, asset: &AssetId) -> bool {
        self.partial.contains_key(asset)
    }

    /// A scoped edit leaves the shared string intact. Measure the added fields,
    /// including the occurrence map itself when it was absent on export.
    pub fn copy_bytes(
        &self,
        asset: &AssetId,
        spec: &ImageSpec,
        edited: &str,
    ) -> Result<i64, String> {
        let targets = &self.partial[asset];
        if targets.before == edited {
            return Ok(0);
        }
        if targets.keys.len() > targets.capacity {
            return Err(format!(
                "caption edit on image '{}' would exceed the maximum of {MAX_OCCURRENCE_CAPTION_OVERRIDES} per-occurrence captions",
                asset.0
            ));
        }
        let mut candidate = spec.clone();
        targets.copy_into(&mut candidate, edited);
        Ok(json_bytes(&candidate) - json_bytes(spec))
    }

    pub fn commit(self, overrides: &mut BTreeMap<AssetId, ImageSpec>) {
        for (id, targets) in self.partial {
            let Some(spec) = overrides.get_mut(&id) else {
                continue;
            };
            let Some(shared) = spec.caption_override.as_mut() else {
                continue;
            };
            if *shared == targets.before {
                continue;
            }
            let edited = std::mem::replace(shared, targets.before.clone());
            targets.copy_into(spec, &edited);
        }
    }
}

impl CaptionTargets {
    fn copy_into(&self, spec: &mut ImageSpec, edited: &str) {
        for key in &self.keys {
            spec.occurrence_caption_overrides
                .insert(key.clone(), edited.to_owned());
        }
    }
}

fn visit_images(
    blocks: &[Block],
    path: &mut Vec<usize>,
    visit: &mut impl FnMut(&AssetId, &[usize]),
) {
    for (idx, block) in blocks.iter().enumerate() {
        path.push(idx);
        match block {
            Block::Image { asset_id, .. } => visit(asset_id, path),
            Block::BlockQuote(children) => visit_images(children, path, visit),
            _ => {}
        }
        path.pop();
    }
}
