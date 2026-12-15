//! Print settings belong to an illustration, including when several books share it.
use std::collections::{BTreeMap, HashSet};

use serde::Serialize;

use super::QuireSession;
use crate::error::SessionError;
use crate::images::collect_image_usages;
use crate::model::{
    Asset, AssetId, ImagePlacement, ImageSpec, ImageSpecPatch, MAX_OCCURRENCE_CAPTION_OVERRIDES,
    NodeId, Work,
};
use crate::trace::Stopwatch;

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageDpiCapsReport {
    pub eligible: usize,
    pub changed: usize,
}

pub(super) fn dpi_cap_eligible(
    included: &HashSet<NodeId>,
    used_in: &[NodeId],
    asset: &Asset,
    spec: &ImageSpec,
) -> bool {
    spec.placement == ImagePlacement::Inline
        && used_in.iter().any(|node| included.contains(node))
        && asset
            .cached_intrinsic_dims()
            .is_ok_and(|dims| dims.raster_px().is_some())
}

impl QuireSession {
    // All validation precedes this point. One accepted edit invalidates all books and
    // creates one undo entry, regardless of how many assets or occurrences changed.
    fn edit_image_specs(
        &mut self,
        action: &'static str,
        edit: impl FnOnce(&mut BTreeMap<AssetId, ImageSpec>),
    ) -> Result<(), SessionError> {
        let snapshot = self
            .capture_meta_snapshot(action)
            .ok_or(SessionError::NoProject)?;
        edit(&mut self.project_mut()?.image_overrides);
        self.invalidate_compiled_all();
        self.push_snapshot(snapshot);
        Ok(())
    }

    /// Merges a partial `ImageSpecPatch` into the asset's existing print configuration
    /// and validates all bounds before committing.
    pub fn configure_image(
        &mut self,
        asset_id: AssetId,
        patch: ImageSpecPatch,
    ) -> Result<ImageSpec, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("configure_image")?;
            let project = self.project()?;
            if project
                .work()
                .is_none_or(|w| w.assets.get(&asset_id).is_none())
                && project.custom_assets.get(&asset_id).is_none()
            {
                return Err(SessionError::AssetNotFound(asset_id.0));
            }
            let mut patch_occ_keys: Vec<String> = Vec::new();
            if let Some(Some(ref entries)) = patch.occurrence_caption_overrides {
                if entries.len() > MAX_OCCURRENCE_CAPTION_OVERRIDES * 2 {
                    return Err(SessionError::InvalidInput(format!(
                        "occurrence_caption_overrides exceeds maximum of {MAX_OCCURRENCE_CAPTION_OVERRIDES} entries (got {})",
                        entries.len()
                    )));
                }
                patch_occ_keys.extend(entries.keys().cloned());
            }
            let current = project
                .image_overrides
                .get(&asset_id)
                .unwrap_or(ImageSpec::default_ref());
            let mut merged = current.clone();
            merged.apply_patch(patch);
            merged.validate().map_err(SessionError::from)?;
            if !patch_occ_keys.is_empty() || !merged.occurrence_caption_overrides.is_empty() {
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("configure_image"))?;
                let node_map = work.node_map();
                for key in patch_occ_keys
                    .iter()
                    .chain(merged.occurrence_caption_overrides.keys())
                {
                    if ImageSpec::parse_occurrence_key(key).is_none() {
                        return Err(SessionError::InvalidInput(format!(
                            "invalid occurrence_caption_overrides key '{key}'; expected '<node_id>:<block_index>'"
                        )));
                    }
                    if Work::image_asset_at_occurrence_key_with_map(&node_map, key)
                        != Some(&asset_id)
                    {
                        return Err(SessionError::InvalidInput(format!(
                            "occurrence_caption_overrides key '{key}' does not match an image block for asset '{}'",
                            asset_id.0
                        )));
                    }
                }
            }
            if merged != *current {
                self.edit_image_specs("configure_image", |overrides| {
                    overrides.insert(asset_id, merged.clone());
                })?;
            }
            Ok(merged)
        })();
        self.record_result("configure_image", &sw, res, |_| {
            "updated image print spec".to_string()
        })
    }

    /// Changes only the natural-size cap of inline raster illustrations used in any book.
    pub fn set_image_dpi_caps(
        &mut self,
        enabled: bool,
    ) -> Result<ImageDpiCapsReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("set_image_dpi_caps"))?;
            let included = project.included_leaf_set(work);
            let mut usages = BTreeMap::new();
            for node in work.reading_order_nodes() {
                collect_image_usages(node.id, &node.blocks, &mut usages);
            }
            let mut eligible = 0;
            let mut changes = Vec::new();
            for (id, nodes) in usages {
                let Some(asset) = work.assets.get(&id) else {
                    continue;
                };
                let spec = project
                    .image_overrides
                    .get(&id)
                    .unwrap_or(ImageSpec::default_ref());
                if dpi_cap_eligible(&included, &nodes, asset, spec) {
                    eligible += 1;
                    if spec.cap_to_natural_size != enabled {
                        changes.push(id);
                    }
                }
            }
            let changed = changes.len();
            if changed > 0 {
                self.edit_image_specs("set_image_dpi_caps", |overrides| {
                    for id in changes {
                        overrides.entry(id).or_default().cap_to_natural_size = enabled;
                    }
                })?;
            }
            Ok(ImageDpiCapsReport { eligible, changed })
        })();
        self.record_result("set_image_dpi_caps", &sw, res, |r| {
            format!(
                "updated {} of {} illustration DPI limits",
                r.changed, r.eligible
            )
        })
    }
}
