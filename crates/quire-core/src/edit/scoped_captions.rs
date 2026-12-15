use std::collections::{BTreeMap, HashSet};

use crate::archive::json_bytes;
use crate::model::{
    AssetId, Block, ImagePlacement, ImageSpec, MAX_OCCURRENCE_CAPTION_OVERRIDES, NodeId, Work,
};

use super::{ImageCaptionState, image_caption_state, replace::SelectionFilter};

/// The default command counts a shared caption once. With placement selection
/// each image has its own ordinals. Both modes leave explicit captions independent.
#[derive(Default)]
pub(super) struct CaptionScope {
    pub seen: HashSet<AssetId>,
    partial: BTreeMap<AssetId, CaptionTargets>,
    placements: BTreeMap<AssetId, PlacementChanges>,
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
        per_placement: bool,
    ) -> Self {
        let only = filter.is_only();
        let mut plan = Self::default();
        if (scope.is_none() && !only && !per_placement)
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
                if per_placement {
                    // Count outside uses too so narrower scopes cannot alter their captions.
                    plan.placements.entry(id.clone()).or_default().total += 1;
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

    pub fn by_placement(&self, asset: &AssetId) -> bool {
        self.placements.contains_key(asset)
    }

    pub fn record(&mut self, asset: &AssetId, key: String, original: &str, caption: String) {
        if let Some(changes) = self.placements.get_mut(asset) {
            changes.record(key, original, caption);
        }
    }

    pub fn placement_bytes(&self, specs: &BTreeMap<AssetId, ImageSpec>) -> Result<i64, String> {
        let mut bytes = 0;
        for (id, changes) in &self.placements {
            if changes.changed == 0 {
                continue;
            }
            let Some(spec) = specs.get(id) else { continue };
            if !changes.use_shared(spec)
                && changes.changed + spec.occurrence_caption_overrides.len()
                    > MAX_OCCURRENCE_CAPTION_OVERRIDES
            {
                return Err(capacity_error(id));
            }
            let mut candidate = spec.clone();
            changes.apply(&mut candidate);
            bytes += json_bytes(&candidate) - json_bytes(spec);
        }
        Ok(bytes)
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
            return Err(capacity_error(asset));
        }
        let mut candidate = spec.clone();
        targets.copy_into(&mut candidate, edited);
        Ok(json_bytes(&candidate) - json_bytes(spec))
    }

    pub fn commit(self, overrides: &mut BTreeMap<AssetId, ImageSpec>) {
        for (id, changes) in self.placements {
            if let Some(spec) = overrides.get_mut(&id) {
                changes.apply(spec);
            }
        }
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

fn capacity_error(asset: &AssetId) -> String {
    format!(
        "caption edit on image '{}' would exceed the maximum of {MAX_OCCURRENCE_CAPTION_OVERRIDES} per-occurrence captions",
        asset.0
    )
}

/// One full-manuscript replacement can affect many thousands of identical captions.
/// Retain only bounded lists of changed and protected placements.
#[derive(Default)]
struct PlacementChanges {
    total: usize,
    changed: usize,
    results: BTreeMap<String, Vec<String>>,
    kept: Vec<String>,
}

impl PlacementChanges {
    fn record(&mut self, key: String, original: &str, caption: String) {
        if caption == original {
            if self.kept.len() < MAX_OCCURRENCE_CAPTION_OVERRIDES {
                self.kept.push(key);
            }
            return;
        }
        self.changed += 1;
        if self.changed <= MAX_OCCURRENCE_CAPTION_OVERRIDES {
            self.results.entry(caption).or_default().push(key);
        } else if self.results.len() == 1 {
            // After the cap only a uniform edit can be committed.
            self.results.entry(caption).or_default();
        }
    }

    fn use_shared(&self, spec: &ImageSpec) -> bool {
        let room = MAX_OCCURRENCE_CAPTION_OVERRIDES
            .saturating_sub(spec.occurrence_caption_overrides.len());
        // If changing hundreds of copies would overflow, protect the few skipped
        // ones instead. This requires having reviewed every placement in scope.
        self.results.len() == 1
            && (self.changed == self.total
                || (self.changed > room
                    && self.kept.len() <= room
                    && self.changed + self.kept.len() == self.total))
    }

    fn apply(&self, spec: &mut ImageSpec) {
        for (text, keys) in &self.results {
            if self.use_shared(spec) {
                if let Some(original) = spec.caption_override.replace(text.clone()) {
                    for key in &self.kept {
                        spec.occurrence_caption_overrides
                            .insert(key.clone(), original.clone());
                    }
                }
            } else {
                for key in keys {
                    spec.occurrence_caption_overrides
                        .insert(key.clone(), text.clone());
                }
            }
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
