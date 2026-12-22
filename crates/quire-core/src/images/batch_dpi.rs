//! The lowest-resolution use can change when a landscape image becomes a portrait.
//! Measure both files against the same printed figures, and each against the artwork slots that
//! print with the files of its side.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap};

use super::artwork::{ArtworkUse, visit_artwork};
use super::{
    AssetBatchRow, AssetBatchRowStatus, ImageDiagnostic, collect_image_occurrences_with_title,
    inspect_image_with_occurrences, resolve_asset,
};
use crate::error::SessionError;
use crate::model::{Asset, AssetId, ImagePlacement, ImageSpec, Project, Work};

// A printed SVG has no numeric DPI and severity Ok. A failed decode has Critical.
// Only a side with no printed use leaves both fields empty.
fn record(row: &mut AssetBatchRow, after: bool, diag: &ImageDiagnostic) {
    let (dpi, severity) = if after {
        (&mut row.dpi_after, &mut row.severity_after)
    } else {
        (&mut row.dpi_before, &mut row.severity_before)
    };
    if severity.is_none()
        || diag
            .effective_dpi
            .is_some_and(|value| dpi.is_none_or(|current| value < current))
    {
        *dpi = diag.effective_dpi;
        *severity = Some(diag.severity);
    }
}

pub(crate) fn measure_batch_dpi<'a>(
    project: &Project,
    work: &Work,
    rows: &mut [AssetBatchRow],
    replacements: impl Iterator<Item = (&'a AssetId, &'a Asset)>,
) -> Result<(), SessionError> {
    let replacements: HashMap<_, _> = replacements.collect();
    let mut targets = HashMap::new();
    for row in rows {
        if matches!(
            row.status,
            AssetBatchRowStatus::Matched | AssetBatchRowStatus::Unchanged
        ) && let Some(id) = &row.matched_asset_id
            && let Some((id, original)) = work.assets.items.get_key_value(id)
        {
            let replacement = replacements.get(id).copied().unwrap_or(original);
            targets.insert(id, (original, replacement, row));
        }
    }
    if targets.is_empty() {
        return Ok(());
    }
    let node_map = work.node_map();
    let ancestors = LazyCell::new(|| work.ancestor_containers_map());
    let continued = LazyCell::new(|| project.containers_continued_all_with_map(work, &node_map));
    for book in &project.volumes {
        let nodes: Vec<_> = Work::expand_node_ids_with_map(&book.node_ids, &node_map)
            .map_err(SessionError::InvalidInput)?
            .into_iter()
            .filter_map(|id| node_map.get(&id).copied())
            .collect();
        let mut figures = BTreeMap::new();
        for node in &nodes {
            collect_image_occurrences_with_title(node, "", &project.image_overrides, &mut figures);
        }
        for (id, occurrences) in figures {
            let Some((original, replacement, row)) = targets.get_mut(&id) else {
                continue;
            };
            let spec = project
                .image_overrides
                .get(&id)
                .unwrap_or(ImageSpec::default_ref());
            if spec.placement == ImagePlacement::Hidden {
                continue;
            }
            let inspect = |asset: &Asset, uses| {
                inspect_image_with_occurrences(&id, asset, spec, &book.layout, None, uses)
            };
            let before = inspect(original, occurrences);
            record(row, false, &before);
            if row.status == AssetBatchRowStatus::Unchanged {
                record(row, true, &before);
            } else {
                record(row, true, &inspect(replacement, before.occurrences));
            }
        }
        if !book
            .layout
            .layout_artwork_assets()
            .iter()
            .any(|id| targets.contains_key(*id))
        {
            continue;
        }
        // Artwork that does not load leaves a divider to its title and ornament, so repairing it can
        // end the only use of an ornament. Each side prints from the files it has.
        for after in [false, true] {
            let staged = |id: &AssetId| replacements.get(id).copied().filter(|_| after);
            visit_artwork(
                book,
                &nodes,
                continued.get(&book.id).unwrap_or(&Default::default()),
                ArtworkUse::Review {
                    overrides: &project.image_overrides,
                    readable: &|id| {
                        staged(id)
                            .or_else(|| resolve_asset(id, &work.assets, &project.custom_assets))
                            .is_some_and(|asset| asset.cached_intrinsic_dims().is_ok())
                    },
                },
                &|| LazyCell::force(&ancestors),
                &mut |id, inspect| {
                    if let Some((original, replacement, row)) = targets.get_mut(id)
                        && let Some(diag) = inspect(if after { replacement } else { original })
                    {
                        record(row, after, &diag);
                    }
                },
            );
        }
    }
    Ok(())
}
