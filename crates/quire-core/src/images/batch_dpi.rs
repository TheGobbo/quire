//! The lowest-resolution use can change when a landscape image becomes a portrait.
//! Measure both files against the same printed figures, and each against the artwork slots that
//! print with the files of its side. After the edit those are the selected files, so the slots of
//! one illustration can depend on whether another one is selected.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap};

use super::artwork::{ArtworkUse, visit_artwork};
use super::{
    AssetBatchDpi, ImageDiagnostic, collect_image_occurrences_with_title,
    inspect_image_with_occurrences, resolve_asset,
};
use crate::error::SessionError;
use crate::model::{Asset, AssetId, ImagePlacement, ImageSpec, Project, Work};

/// An illustration of a batch and the file the batch has for it.
pub(crate) struct BatchTarget<'a> {
    pub id: &'a AssetId,
    /// `None` when that is the very file the book has.
    pub replacement: Option<&'a Asset>,
    /// Whether the edit puts the file in place. One that is left out is still measured with it, in
    /// the uses that print once the selected files are in place.
    pub selected: bool,
}

// A printed SVG has no numeric DPI and severity Ok. A failed decode has Critical.
// Only a side with no printed use leaves both fields empty.
fn record(row: &mut AssetBatchDpi, after: bool, diag: &ImageDiagnostic) {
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

/// Measures every illustration of a batch, in order.
pub(crate) fn measure_batch_dpi<'a>(
    project: &Project,
    work: &'a Work,
    batch: impl Iterator<Item = BatchTarget<'a>>,
) -> Result<Vec<AssetBatchDpi>, SessionError> {
    let mut rows = Vec::new();
    let mut targets = HashMap::new();
    for target in batch {
        let original = (work.assets.get(target.id))
            .ok_or_else(|| SessionError::AssetNotFound(target.id.0.clone()))?;
        rows.push(AssetBatchDpi::not_printed(target.id.clone()));
        targets.insert(target.id, (rows.len() - 1, original, target));
    }
    if targets.is_empty() {
        return Ok(rows);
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
            let Some((row, original, target)) = targets.get(&id) else {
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
            let row = &mut rows[*row];
            let before = inspect(original, occurrences);
            record(row, false, &before);
            match target.replacement {
                Some(replacement) => record(row, true, &inspect(replacement, before.occurrences)),
                None => record(row, true, &before),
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
            let staged = |id: &AssetId| {
                let (_, _, target) = targets.get(id)?;
                target.replacement.filter(|_| after && target.selected)
            };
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
                    if let Some((row, original, target)) = targets.get(id)
                        && let Some(diag) =
                            inspect(target.replacement.filter(|_| after).unwrap_or(original))
                    {
                        record(&mut rows[*row], after, &diag);
                    }
                },
            );
        }
    }
    Ok(rows)
}
