use std::collections::BTreeMap;
use std::io::Cursor;

use image::{ColorType, DynamicImage, GrayImage, ImageFormat, Luma, Rgb, Rgba};
use serde::{Deserialize, Serialize};

use crate::model::{Asset, AssetId, ImagePlacement, ImageSpec, LayoutSpec};

const MM_PER_INCH: f64 = 25.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DpiSeverity {
    Ok,
    Low,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageDiagnostic {
    pub asset_id: AssetId,
    pub mime: String,
    pub size_bytes: usize,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_px: Option<u32>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub height_px: Option<u32>,
    pub placement: ImagePlacement,
    pub grayscale: bool,
    pub contrast: f64,
    pub brightness: f64,
    pub width_percent: f64,
    pub cap_to_natural_size: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub caption_override: Option<String>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_dpi: Option<f64>,
    pub severity: DpiSeverity,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub note: Option<String>,
}

/// Computes the effective inline print width (mm) for a raster image,
/// capping tiny images so they never upscale below 150 DPI when `spec.cap_to_natural_size` is true.
pub fn effective_inline_width_mm(w_px: Option<u32>, body_w_mm: f64, spec: &ImageSpec) -> f64 {
    let pct_w = body_w_mm * (spec.width_percent.clamp(5.0, 100.0) / 100.0);
    if spec.cap_to_natural_size
        && let Some(px) = w_px
        && px > 0
    {
        let natural_150dpi_mm = (f64::from(px) / 150.0 * MM_PER_INCH).max(10.0);
        pct_w.min(natural_150dpi_mm)
    } else {
        pct_w
    }
}

/// Computes the exact inline print box `(width_mm, height_mm)` bounded to BOTH column width
/// and body text height so tall illustrations never overflow into the bottom margin or folio,
/// and `inspect_images` DPI matches the exact printed dimensions.
pub fn effective_inline_box_mm(
    w_px: Option<u32>,
    h_px: Option<u32>,
    body_w_mm: f64,
    body_h_mm: f64,
    spec: &ImageSpec,
    has_caption: bool,
) -> (f64, Option<f64>) {
    let w = effective_inline_width_mm(w_px, body_w_mm, spec);
    let max_h = (body_h_mm * if has_caption { 0.74 } else { 0.82 }).max(24.0);
    match (w_px, h_px) {
        (Some(wp), Some(hp)) if wp > 0 && hp > 0 => {
            let aspect = f64::from(hp) / f64::from(wp);
            let h = (w * aspect).min(max_h);
            let actual_w = (h / aspect.max(1e-6)).min(w);
            (actual_w, Some(h))
        }
        _ => (w.min(max_h * 2.0), None),
    }
}

/// Verifies that raw image bytes can actually be decoded cleanly (catching truncated PNGs,
/// garbage JPEGs, unsupported CMYK JPEGs, and malformed SVGs before Typst compile).
/// Returns `Ok(Some((w, h)))` for valid raster images, `Ok(None)` for valid SVG, or `Err(reason)`.
pub fn validate_image_bytes(mime: &str, bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
    if bytes.is_empty() {
        return Err("empty image file (0 bytes)".into());
    }
    if mime.eq_ignore_ascii_case("image/svg+xml") {
        let txt = std::str::from_utf8(bytes)
            .map_err(|_| "SVG asset is not valid UTF-8 text".to_string())?;
        if !txt.contains("<svg") {
            return Err("SVG asset is missing a root <svg> element".into());
        }
        return Ok(None);
    }
    let decoded = image::load_from_memory(bytes)
        .map_err(|e| format!("failed to decode raster image: {e}"))?;
    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err("raster image has zero width or height".into());
    }
    Ok(Some((w, h)))
}

/// Inspects an image asset's pixel dimensions and computes its effective print DPI
/// at the configured placement and trim geometry.
pub fn inspect_image(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
) -> ImageDiagnostic {
    inspect_image_with_caption(asset_id, asset, spec, layout, false)
}

/// Inspects an image asset while accounting for whether the block carries an inline/paired caption
/// (which reduces the vertical height budget identically to `typeset.rs`).
pub fn inspect_image_with_caption(
    asset_id: &AssetId,
    asset: &Asset,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    block_has_caption: bool,
) -> ImageDiagnostic {
    if asset.mime.eq_ignore_ascii_case("image/svg+xml") {
        if let Err(reason) = validate_image_bytes(&asset.mime, &asset.bytes) {
            return ImageDiagnostic {
                asset_id: asset_id.clone(),
                mime: asset.mime.clone(),
                size_bytes: asset.bytes.len(),
                width_px: None,
                height_px: None,
                placement: spec.placement,
                grayscale: spec.grayscale,
                contrast: spec.contrast,
                brightness: spec.brightness,
                width_percent: spec.width_percent,
                cap_to_natural_size: spec.cap_to_natural_size,
                caption_override: spec.caption_override.clone(),
                effective_dpi: None,
                severity: DpiSeverity::Critical,
                note: Some(format!("unreadable SVG image: {reason}")),
            };
        }
        return ImageDiagnostic {
            asset_id: asset_id.clone(),
            mime: asset.mime.clone(),
            size_bytes: asset.bytes.len(),
            width_px: None,
            height_px: None,
            placement: spec.placement,
            grayscale: spec.grayscale,
            contrast: spec.contrast,
            brightness: spec.brightness,
            width_percent: spec.width_percent,
            cap_to_natural_size: spec.cap_to_natural_size,
            caption_override: spec.caption_override.clone(),
            effective_dpi: None,
            severity: DpiSeverity::Ok,
            note: Some("vector SVG (resolution-independent)".into()),
        };
    }

    let (w_px, h_px) = match validate_image_bytes(&asset.mime, &asset.bytes) {
        Ok(Some(dims)) => dims,
        Ok(None) => unreachable!("non-SVG image always returns raster dimensions"),
        Err(reason) => {
            return ImageDiagnostic {
                asset_id: asset_id.clone(),
                mime: asset.mime.clone(),
                size_bytes: asset.bytes.len(),
                width_px: None,
                height_px: None,
                placement: spec.placement,
                grayscale: spec.grayscale,
                contrast: spec.contrast,
                brightness: spec.brightness,
                width_percent: spec.width_percent,
                cap_to_natural_size: spec.cap_to_natural_size,
                caption_override: spec.caption_override.clone(),
                effective_dpi: None,
                severity: DpiSeverity::Critical,
                note: Some(format!(
                    "undecodable raster image ({reason}); replace or set placement to 'hidden'"
                )),
            };
        }
    };

    let body_w_mm =
        (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(10.0);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(10.0);
    let has_caption = block_has_caption
        || spec
            .caption_override
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty());

    let mut height_clamped_note: Option<String> = None;
    let (target_w_mm, target_h_mm) = match spec.placement {
        ImagePlacement::Hidden => {
            return ImageDiagnostic {
                asset_id: asset_id.clone(),
                mime: asset.mime.clone(),
                size_bytes: asset.bytes.len(),
                width_px: Some(w_px),
                height_px: Some(h_px),
                placement: spec.placement,
                grayscale: spec.grayscale,
                contrast: spec.contrast,
                brightness: spec.brightness,
                width_percent: spec.width_percent,
                cap_to_natural_size: spec.cap_to_natural_size,
                caption_override: spec.caption_override.clone(),
                effective_dpi: None,
                severity: DpiSeverity::Ok,
                note: Some("hidden from print".into()),
            };
        }
        ImagePlacement::Inline => {
            let requested_w = effective_inline_width_mm(Some(w_px), body_w_mm, spec);
            let (actual_w, actual_h) = effective_inline_box_mm(
                Some(w_px),
                Some(h_px),
                body_w_mm,
                body_h_mm,
                spec,
                has_caption,
            );
            if actual_w + 0.5 < requested_w {
                height_clamped_note = Some(format!(
                    "effective width clamped from {requested_w:.1} mm to {actual_w:.1} mm to fit page height budget"
                ));
            }
            (actual_w, actual_h.unwrap_or(body_h_mm * 0.82))
        }
        ImagePlacement::FullPagePlate => {
            // Match Typst's exact plate height budget (94% uncaptioned, 86% with caption).
            let plate_h_mm = body_h_mm * if has_caption { 0.86 } else { 0.94 };
            let aspect = f64::from(h_px) / f64::from(w_px.max(1));
            let w_from_h = plate_h_mm / aspect.max(1e-6);
            if w_from_h <= body_w_mm {
                (w_from_h, plate_h_mm)
            } else {
                (body_w_mm, body_w_mm * aspect)
            }
        }
    };

    let dpi_x = f64::from(w_px) / (target_w_mm / MM_PER_INCH).max(0.01);
    let dpi_y = f64::from(h_px) / (target_h_mm / MM_PER_INCH).max(0.01);
    // Round to 0.1 DPI BEFORE threshold comparisons so exact 150.0 DPI images never
    // trigger false "150 DPI < 150" critical alerts due to IEEE-754 rounding noise.
    let dpi = (dpi_x.min(dpi_y) * 10.0).round() / 10.0;

    let (severity, mut note) = if dpi < 150.0 {
        let advice = if spec.cap_to_natural_size && w_px < 60 {
            format!(
                "low print resolution ({dpi:.0} DPI < 150; tiny {w_px}x{h_px}px source hits 10 mm minimum inline size — use a higher-res asset, set an explicit small width_percent, or hide)"
            )
        } else {
            format!(
                "low print resolution ({dpi:.0} DPI < 150); reduce width_percent or use a higher-res source"
            )
        };
        (DpiSeverity::Critical, Some(advice))
    } else if dpi < 200.0 {
        (
            DpiSeverity::Low,
            Some(format!(
                "borderline print resolution ({dpi:.0} DPI < 200; 300 DPI recommended for laser print)"
            )),
        )
    } else {
        (DpiSeverity::Ok, None)
    };
    if let Some(clamp_msg) = height_clamped_note {
        note = Some(match note {
            Some(existing) => format!("{existing}; {clamp_msg}"),
            None => clamp_msg,
        });
    }

    ImageDiagnostic {
        asset_id: asset_id.clone(),
        mime: asset.mime.clone(),
        size_bytes: asset.bytes.len(),
        width_px: Some(w_px),
        height_px: Some(h_px),
        placement: spec.placement,
        grayscale: spec.grayscale,
        contrast: spec.contrast,
        brightness: spec.brightness,
        width_percent: spec.width_percent,
        cap_to_natural_size: spec.cap_to_natural_size,
        caption_override: spec.caption_override.clone(),
        effective_dpi: Some(dpi),
        severity,
        note,
    }
}

/// Applies B&W laser grayscale conversion (compositing alpha over white paper) and
/// brightness/contrast levels cleanup while preserving channel compactness.
/// Returns `(mime, bytes)` ready for Typst embedding.
pub fn prepare_image_for_print(asset: &Asset, spec: &ImageSpec) -> (String, Vec<u8>) {
    let needs_processing =
        spec.grayscale || (spec.contrast - 1.0).abs() > 1e-3 || spec.brightness.abs() > 1e-3;

    if !needs_processing || asset.mime.eq_ignore_ascii_case("image/svg+xml") {
        return (asset.mime.clone(), asset.bytes.clone());
    }

    let Ok(img) = image::load_from_memory(&asset.bytes) else {
        return (asset.mime.clone(), asset.bytes.clone());
    };

    let contrast = spec.contrast.clamp(0.1, 5.0) as f32;
    let brightness = (spec.brightness.clamp(-1.0, 1.0) * 255.0) as f32;

    let adjust = |v: u8| -> u8 {
        let centered = (f32::from(v) - 128.0) * contrast + 128.0 + brightness;
        centered.clamp(0.0, 255.0).round() as u8
    };

    let processed: DynamicImage = if spec.grayscale {
        // Composite any alpha channel onto white paper (#FFFFFF) before luminance conversion
        // so transparent PNGs print on clean white paper instead of solid black toner blocks.
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let mut gray: GrayImage = image::ImageBuffer::new(w, h);
        for (dst, Rgba([r, g, b, a])) in gray.pixels_mut().zip(rgba.pixels()) {
            let alpha = f32::from(*a) / 255.0;
            let inv = 1.0 - alpha;
            let rr = f32::from(*r) * alpha + 255.0 * inv;
            let gg = f32::from(*g) * alpha + 255.0 * inv;
            let bb = f32::from(*b) * alpha + 255.0 * inv;
            let luma = (0.2126 * rr + 0.7152 * gg + 0.0722 * bb)
                .clamp(0.0, 255.0)
                .round() as u8;
            *dst = Luma([adjust(luma)]);
        }
        DynamicImage::ImageLuma8(gray)
    } else if matches!(img.color(), ColorType::L8 | ColorType::L16) {
        // Preserve 1-channel grayscale when applying levels without forcing grayscale=true.
        let mut gray = img.to_luma8();
        for Luma([p]) in gray.pixels_mut() {
            *p = adjust(*p);
        }
        DynamicImage::ImageLuma8(gray)
    } else if !img.color().has_alpha() {
        // Preserve 3-channel RGB without fabricating an unused alpha channel.
        let mut rgb = img.to_rgb8();
        for Rgb([r, g, b]) in rgb.pixels_mut() {
            *r = adjust(*r);
            *g = adjust(*g);
            *b = adjust(*b);
        }
        DynamicImage::ImageRgb8(rgb)
    } else {
        let mut rgba = img.to_rgba8();
        for Rgba([r, g, b, _]) in rgba.pixels_mut() {
            *r = adjust(*r);
            *g = adjust(*g);
            *b = adjust(*b);
        }
        DynamicImage::ImageRgba8(rgba)
    };

    let mut out = Cursor::new(Vec::new());
    if processed.write_to(&mut out, ImageFormat::Png).is_ok() {
        ("image/png".to_string(), out.into_inner())
    } else {
        (asset.mime.clone(), asset.bytes.clone())
    }
}

/// Inspects all image assets referenced by a set of blocks/nodes, accounting for inline captions.
pub fn inspect_referenced_images(
    referenced: &[(AssetId, bool)],
    assets: &crate::model::AssetStore,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
) -> Vec<ImageDiagnostic> {
    let mut captioned: BTreeMap<&AssetId, bool> = BTreeMap::new();
    for (id, has_cap) in referenced {
        let entry = captioned.entry(id).or_insert(false);
        *entry |= *has_cap;
    }
    let mut out = Vec::new();
    for (id, has_cap) in captioned {
        if let Some(asset) = assets.get(id) {
            let spec = overrides.get(id).cloned().unwrap_or_default();
            out.push(inspect_image_with_caption(
                id, asset, &spec, layout, has_cap,
            ));
        }
    }
    out
}
