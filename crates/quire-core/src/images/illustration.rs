//! One image can print at several sizes. Measure each use in the selected book,
//! then present the lowest resolution and the limits for that same placement.

use std::collections::{BTreeMap, HashMap};

use super::{
    DPI_LOW_THRESHOLD, DPI_OK_THRESHOLD, DpiSeverity, INLINE_MIN_WIDTH_MM, ImageDiagnostic,
    ImageHeldBy, ImageIntrinsicDims, ImageOccurrenceCaption, ImageRole, body_height_mm,
    body_width_mm, classify_dpi, compute_effective_dpi, compute_framed_geometry, decode_or_finish,
    effective_inline_box_f64, effective_inline_width_mm, placement_limits,
    plate_frame_mm_with_caption,
};
use crate::model::bounds::{IMAGE_ZOOM_MAX, IMAGE_ZOOM_MIN};
use crate::model::{Asset, AssetId, Caption, ImagePlacement, ImageSpec, LayoutSpec, NodeId};

impl ImageDiagnostic {
    pub(crate) fn locate_illustration(&mut self, pages: &BTreeMap<String, usize>) {
        self.page = self
            .occurrence_key
            .as_ref()
            .and_then(|key| pages.get(key))
            .copied();
    }
}

/// Inspects an image asset's pixel dimensions and computes its effective print DPI
/// at the configured placement and trim geometry.
pub fn inspect_image(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
) -> ImageDiagnostic {
    inspect_image_with_caption(asset_id, asset, spec, layout, None)
}

/// Inspects an image asset, reducing the height budget identically to `typeset` when a caption prints.
pub fn inspect_image_with_caption(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    source_caption: Option<String>,
) -> ImageDiagnostic {
    inspect_image_with_occurrences(asset_id, asset, spec, layout, source_caption, Vec::new())
}

/// Inspects an image asset with its per-figure occurrences attached.
pub fn inspect_image_with_occurrences(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    source_caption: Option<String>,
    occurrences: Vec<ImageOccurrenceCaption>,
) -> ImageDiagnostic {
    inspect_image_with_occurrences_for_volume(
        asset_id,
        asset,
        spec,
        layout,
        source_caption,
        occurrences,
        None,
    )
}

/// Inspects an image asset with its per-figure occurrences attached, scoping `has_caption` /
/// height-budget calculation to the target volume's included nodes when `volume_node_order` is
/// supplied so `inspect_images(volume)` agrees with `analyze_document` in multi-volume books.
pub(crate) fn inspect_image_with_occurrences_for_volume(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    source_caption: Option<String>,
    occurrences: Vec<ImageOccurrenceCaption>,
    volume_node_order: Option<&HashMap<NodeId, usize>>,
) -> ImageDiagnostic {
    let base = ImageDiagnostic {
        role: ImageRole::Illustration,
        node_id: None,
        added_page_id: None,
        occurrence_key: None,
        used_in_node_ids: Vec::new(),
        occurrences,
        asset_id: asset_id.clone(),
        mime: asset.mime.clone(),
        unreadable: false,
        dpi_cap_eligible: false,
        size_bytes: asset.bytes.len(),
        width_px: None,
        height_px: None,
        placement: spec.placement,
        grayscale: spec.grayscale,
        contrast: spec.contrast,
        brightness: spec.brightness,
        width_percent: spec.width_percent,
        cap_to_natural_size: spec.cap_to_natural_size,
        rotation: spec.rotation,
        alignment: spec.alignment,
        plate_fit: spec.plate_fit,
        zoom: spec.zoom,
        offset_x: spec.offset_x,
        offset_y: spec.offset_y,
        caption_override: spec.caption_override.clone(),
        source_caption,
        effective_dpi: None,
        effective_width_percent: None,
        severity: DpiSeverity::Ok,
        raster_overflow: None,
        note: None,
        export_name: None,
        page: None,
        limits: None,
        warnings: Vec::new(),
        structured_warnings: Vec::new(),
    };

    let mut diag = match decode_or_finish(asset, &base, "replace or set placement to 'hidden'") {
        Ok((w, h)) => ImageDiagnostic {
            width_px: Some(w),
            height_px: Some(h),
            ..base
        },
        Err(finished) => *finished,
    };
    let intrinsic = asset.cached_intrinsic_dims().ok();
    let measure = |caption: Option<&str>| {
        intrinsic.and_then(|dims| measure_placement(dims, spec, layout, caption))
    };

    // Keep the manuscript order of the captions. A physical book may order its chapters differently.
    let representative = diag
        .occurrences
        .iter_mut()
        .enumerate()
        .filter_map(|(index, occ)| {
            let rank = match volume_node_order {
                Some(order) => *order.get(&occ.node_id)?,
                None => index,
            };
            let size = measure(occ.effective_caption.as_deref());
            occ.effective_dpi = size.as_ref().and_then(|s| s.dpi);
            occ.effective_width_percent = size.as_ref().and_then(|s| s.effective_width_percent);
            occ.severity = Some(occ.effective_dpi.map(classify_dpi).unwrap_or(diag.severity));
            Some((index, rank, size))
        })
        .min_by(|(_, a_rank, a), (_, b_rank, b)| {
            let dpi = |size: &Option<PrintSize>| {
                size.as_ref().and_then(|s| s.dpi).unwrap_or(f64::INFINITY)
            };
            dpi(a).total_cmp(&dpi(b)).then(a_rank.cmp(b_rank))
        });

    let (caption, size) = match representative {
        Some((index, _, size)) => {
            let occ = &diag.occurrences[index];
            diag.occurrence_key = Some(occ.occurrence_key.clone());
            (occ.effective_caption.clone(), size)
        }
        None => {
            let caption = match diag.occurrences.first() {
                Some(occ) => occ.effective_caption.clone(),
                None => spec
                    .resolve_caption(diag.source_caption.as_deref().map(Caption::Text))
                    .map(|c| c.plain_text()),
            };
            // The gallery needs editing limits for the whole inventory. Only a standalone
            // placement preview can estimate DPI without an occurrence in this book.
            let size = volume_node_order
                .is_none()
                .then(|| measure(caption.as_deref()))
                .flatten();
            (caption, size)
        }
    };
    diag.limits = Some(Box::new(placement_limits(
        intrinsic,
        spec,
        layout,
        caption.as_deref(),
    )));
    for occ in &mut diag.occurrences {
        if occ.severity.is_some() && occ.effective_caption != caption {
            let limits =
                placement_limits(intrinsic, spec, layout, occ.effective_caption.as_deref());
            if Some(&limits) != diag.limits.as_deref() {
                occ.limits = Some(Box::new(limits));
            }
        }
    }
    if let Some(size) = size {
        diag.effective_width_percent = size.effective_width_percent;
        if let Some(dpi) = size.dpi {
            diag.effective_dpi = Some(dpi);
            diag.severity = classify_dpi(dpi);
            diag.note = size.note(spec, diag.severity, diag.limits.as_ref().map(|l| l.held_by));
        }
    } else if intrinsic.is_some() && spec.placement == ImagePlacement::Hidden {
        diag.note = Some("hidden from print".into());
    }
    diag
}

struct PrintSize {
    dpi: Option<f64>,
    effective_width_percent: Option<f64>,
    clamped_width_mm: Option<(f64, f64)>,
}

fn measure_placement(
    dims: ImageIntrinsicDims,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    caption: Option<&str>,
) -> Option<PrintSize> {
    let raster = dims.raster_px();
    let rotated = raster.map(|(w, h)| spec.rotation.rotated_dims_u32(w, h));
    let (w, h) = dims.aspect_dims();
    let body_w_mm = body_width_mm(layout);
    let body_h_mm = body_height_mm(layout);
    let mut clamped_width_mm = None;
    let mut effective_width_percent = None;
    let (target_w_mm, target_h_mm) = match spec.placement {
        ImagePlacement::Hidden => return None,
        ImagePlacement::Inline => {
            let requested_w = effective_inline_width_mm(rotated.map(|(w, _)| w), body_w_mm, spec);
            let (actual_w, actual_h) = effective_inline_box_f64(
                Some((w, h)),
                raster,
                body_w_mm,
                body_h_mm,
                spec,
                caption.is_some_and(|text| !text.trim().is_empty()),
            );
            if actual_w + 0.5 < requested_w {
                clamped_width_mm = Some((requested_w, actual_w));
            }
            effective_width_percent = Some(((actual_w / body_w_mm) * 100.0).clamp(0.0, 100.0));
            let eff_zoom = spec.zoom.clamp(IMAGE_ZOOM_MIN, IMAGE_ZOOM_MAX);
            (actual_w * eff_zoom, actual_h? * eff_zoom)
        }
        ImagePlacement::FullPagePlate => {
            let ((frame_w, frame_h), _) =
                plate_frame_mm_with_caption(layout, spec.plate_fit, caption);
            let geom = compute_framed_geometry(
                w,
                h,
                frame_w,
                frame_h,
                spec.plate_fit,
                spec.rotation,
                spec.zoom,
                IMAGE_ZOOM_MIN,
                spec.offset_x,
                spec.offset_y,
            );
            (geom.vis_w_mm, geom.vis_h_mm)
        }
    };

    let dpi =
        rotated.map(|(rot_w, rot_h)| compute_effective_dpi(rot_w, rot_h, target_w_mm, target_h_mm));
    Some(PrintSize {
        dpi,
        effective_width_percent,
        clamped_width_mm,
    })
}

impl PrintSize {
    fn note(
        &self,
        spec: &ImageSpec,
        severity: DpiSeverity,
        held_by: Option<ImageHeldBy>,
    ) -> Option<String> {
        let dpi = self.dpi?;
        let resolution = match severity {
            DpiSeverity::Critical => {
                let advice = match (spec.placement, held_by) {
                    (ImagePlacement::FullPagePlate, _) => {
                        "reduce zoom or use a higher-resolution source".into()
                    }
                    (_, Some(ImageHeldBy::MinimumSize)) => format!(
                        "the image reaches the {INLINE_MIN_WIDTH_MM} mm minimum inline width; use a higher-resolution source, a smaller requested width, or hide it"
                    ),
                    _ => "reduce width or use a higher-resolution source".into(),
                };
                Some(format!(
                    "low print resolution ({dpi} DPI < {DPI_LOW_THRESHOLD}; {DPI_OK_THRESHOLD}+ DPI recommended); {advice}"
                ))
            }
            DpiSeverity::Low => Some(format!(
                "borderline print resolution ({dpi} DPI < {DPI_OK_THRESHOLD}; {DPI_OK_THRESHOLD}+ DPI recommended)"
            )),
            DpiSeverity::Ok => None,
        };
        if let Some((requested, actual)) = self.clamped_width_mm {
            let clamp = format!(
                "effective width clamped from {requested:.1} mm to {actual:.1} mm to fit page height budget"
            );
            return Some(match resolution {
                Some(note) => format!("{note}; {clamp}"),
                None => clamp,
            });
        }
        resolution
    }
}
