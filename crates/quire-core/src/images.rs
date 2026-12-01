use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::OnceLock;

use image::{ColorType, DynamicImage, GrayImage, ImageFormat, Luma, Rgb, Rgba};
use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult, LoadedWithin};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::loading::{LoadSource, Loaded};
use typst::syntax::{FileId, RootedPath, Source, Spanned, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::visualize::SvgImage;
use typst::{Library, LibraryExt, World};

use crate::model::{
    Asset, AssetId, AssetStore, Block, Caption, DropCapStyle, ImagePlacement, ImageSpec,
    LayoutSpec, LiteraryNode, NodeId, PhysicalBook, Work, image_source_caption,
};

const MM_PER_INCH: f64 = 25.4;

/// Maximum allowed single image asset size (matches `.quire` archive per-entry cap: 64 MiB).
pub const MAX_IMAGE_ASSET_BYTES: usize = crate::archive::MAX_ARCHIVE_ENTRY_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DpiSeverity {
    Ok,
    Low,
    Critical,
}

/// Where an inspected image prints: a chapter illustration, or one of the book's layout artwork
/// slots (custom title, divider and end pages, scene-break ornament, woodcut drop-cap initial).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageRole {
    #[default]
    Illustration,
    TitlePage,
    DividerPage,
    EndPage,
    SceneBreak,
    DropCap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageDiagnostic {
    #[serde(default)]
    pub role: ImageRole,
    /// The divider page's container, or the chapter whose override sets a drop-cap initial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub node_id: Option<NodeId>,
    /// Reading-order literary node IDs where this book illustration is referenced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub used_in_node_ids: Vec<NodeId>,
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
    /// The caption the image carries from its source: its own caption, else a paired
    /// figure-caption paragraph. `caption_override` replaces or hides it in print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_caption: Option<String>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_dpi: Option<f64>,
    /// Printed width as a percentage of the body column for inline raster illustrations, after
    /// the natural-size cap and the page-height budget. Below `width_percent` when either applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_width_percent: Option<f64>,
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
/// and body text height so tall illustrations never overflow into the bottom margin or page number,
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

/// The `(width_mm, height_mm)` an image of `w_px` x `h_px` takes when fitted with `fit: "contain"`
/// inside a `box_w_mm` x `box_h_mm` box.
pub fn fit_contain_mm(w_px: u32, h_px: u32, box_w_mm: f64, box_h_mm: f64) -> (f64, f64) {
    let aspect = f64::from(h_px.max(1)) / f64::from(w_px.max(1));
    if box_w_mm * aspect <= box_h_mm {
        (box_w_mm, box_w_mm * aspect)
    } else {
        (box_h_mm / aspect, box_h_mm)
    }
}

/// The lower of the horizontal and vertical print DPI, rounded to 0.1 DPI.
pub fn compute_effective_dpi(w_px: u32, h_px: u32, target_w_mm: f64, target_h_mm: f64) -> f64 {
    let dpi_x = f64::from(w_px) / (target_w_mm / MM_PER_INCH).max(0.01);
    let dpi_y = f64::from(h_px) / (target_h_mm / MM_PER_INCH).max(0.01);
    // Rounding before the threshold comparison keeps an exact 150.0 DPI image out of
    // `Critical` when IEEE-754 noise yields 149.99999.
    (dpi_x.min(dpi_y) * 10.0).round() / 10.0
}

pub fn classify_dpi(dpi: f64) -> DpiSeverity {
    if dpi < 150.0 {
        DpiSeverity::Critical
    } else if dpi < 200.0 {
        DpiSeverity::Low
    } else {
        DpiSeverity::Ok
    }
}

/// Looks an asset up in the same order the typesetter does: book assets, then custom assets.
pub fn resolve_asset<'a>(
    id: &AssetId,
    work_assets: &'a AssetStore,
    extra_assets: &'a AssetStore,
) -> Option<&'a Asset> {
    work_assets.get(id).or_else(|| extra_assets.get(id))
}

/// Maps a canonical image MIME type to its lowercase file extension (`"bin"` if unrecognized).
pub fn image_mime_to_ext(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => "bin",
    }
}

/// Validates image bytes and normalizes their MIME type to a canonical value matching the
/// decoded payload (PNG, JPEG, GIF, WebP, or SVG).
pub fn canonical_image_mime(mime_hint: &str, bytes: &[u8]) -> Result<&'static str, String> {
    if bytes.is_empty() {
        return Err("empty image file (0 bytes)".into());
    }
    if bytes.len() > MAX_IMAGE_ASSET_BYTES {
        return Err(format!(
            "image file exceeds maximum size of {MAX_IMAGE_ASSET_BYTES} bytes"
        ));
    }
    // Sniff raster magic bytes first so a valid PNG/JPEG/GIF/WebP misnamed `.svg` still
    // decodes cleanly instead of failing UTF-8 SVG validation.
    if let Ok(fmt) = image::guess_format(bytes) {
        let canonical = match fmt {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
            ImageFormat::WebP => "image/webp",
            other => {
                return Err(format!(
                    "unsupported raster image format {other:?}; use PNG, JPEG, WebP, GIF, or SVG"
                ));
            }
        };
        validate_image_bytes(canonical, bytes)?;
        return Ok(canonical);
    }
    let trimmed_hint = mime_hint.trim();
    if trimmed_hint.eq_ignore_ascii_case("image/svg+xml") {
        validate_image_bytes("image/svg+xml", bytes)?;
        return Ok("image/svg+xml");
    }
    if trimmed_hint.is_empty() || trimmed_hint.eq_ignore_ascii_case("application/octet-stream") {
        let looks_like_markup = std::str::from_utf8(bytes).ok().is_some_and(|s| {
            s.trim_start_matches('\u{feff}')
                .trim_start()
                .starts_with('<')
        });
        if looks_like_markup {
            validate_svg_text(bytes)?;
            return Ok("image/svg+xml");
        }
    }
    validate_image_bytes(trimmed_hint, bytes)?;
    match trimmed_hint.to_ascii_lowercase().as_str() {
        "image/png" => Ok("image/png"),
        "image/jpeg" | "image/jpg" => Ok("image/jpeg"),
        "image/gif" => Ok("image/gif"),
        "image/webp" => Ok("image/webp"),
        "image/svg+xml" => Ok("image/svg+xml"),
        other => Err(format!(
            "unsupported image MIME type '{other}'; use PNG, JPEG, WebP, GIF, or SVG"
        )),
    }
}

/// Empty virtual Typst `World` used solely to parse SVGs through Typst's exact `usvg` + linked-image
/// resolver before storing them, preventing compile-breaking SVGs from entering the project.
struct SvgValidationWorld {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    main: FileId,
    source: Source,
}

impl SvgValidationWorld {
    fn shared() -> &'static Self {
        static WORLD: OnceLock<SvgValidationWorld> = OnceLock::new();
        WORLD.get_or_init(|| {
            let vpath = VirtualPath::new("svg-validate.typ").expect("valid virtual path");
            let main = RootedPath::new(VirtualRoot::Project, vpath).intern();
            Self {
                library: LazyHash::new(Library::default()),
                book: LazyHash::new(FontBook::new()),
                main,
                source: Source::new(main, String::new()),
            }
        })
    }
}

impl World for SvgValidationWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        Err(FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, _index: usize) -> Option<Font> {
        None
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn validate_svg_text(bytes: &[u8]) -> Result<(), String> {
    let txt =
        std::str::from_utf8(bytes).map_err(|_| "SVG asset is not valid UTF-8 text".to_string())?;
    let trimmed = txt.trim_start_matches('\u{feff}').trim();
    if !trimmed.starts_with('<') {
        return Err("SVG asset is not valid XML markup".into());
    }
    let data = Bytes::new(bytes.to_vec());
    let world = SvgValidationWorld::shared();
    let tracked = comemo::Track::track(world as &dyn World);
    SvgImage::with_fonts_images(data.clone(), tracked, &[], Some(world.main())).map_err(|err| {
        let diag = err.within(&Loaded::new(Spanned::detached(LoadSource::Bytes), data));
        format!("invalid SVG image: {}", diag.message)
    })?;
    Ok(())
}

/// Verifies that raw image bytes can actually be decoded cleanly (catching truncated PNGs,
/// garbage JPEGs, unsupported CMYK JPEGs, and malformed SVGs before Typst compile).
/// Returns `Ok(Some((w, h)))` for valid raster images, `Ok(None)` for valid SVG, or `Err(reason)`.
pub fn validate_image_bytes(mime: &str, bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
    if bytes.is_empty() {
        return Err("empty image file (0 bytes)".into());
    }
    if mime.eq_ignore_ascii_case("image/svg+xml") {
        validate_svg_text(bytes)?;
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
    let has_caption = spec
        .resolve_caption(source_caption.as_deref().map(Caption::Text))
        .is_some();
    let base = ImageDiagnostic {
        role: ImageRole::Illustration,
        node_id: None,
        used_in_node_ids: Vec::new(),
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
        source_caption,
        effective_dpi: None,
        effective_width_percent: None,
        severity: DpiSeverity::Ok,
        note: None,
    };

    let (w_px, h_px) = match decode_or_finish(asset, &base, "replace or set placement to 'hidden'")
    {
        Ok(dims) => dims,
        Err(finished) => return *finished,
    };
    let base = ImageDiagnostic {
        width_px: Some(w_px),
        height_px: Some(h_px),
        ..base
    };

    let body_w_mm = body_width_mm(layout);
    let body_h_mm =
        (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(10.0);
    let mut height_clamped_note: Option<String> = None;
    let mut effective_width_percent = None;
    let (target_w_mm, target_h_mm) = match spec.placement {
        ImagePlacement::Hidden => {
            return ImageDiagnostic {
                note: Some("hidden from print".into()),
                ..base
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
            effective_width_percent =
                Some((((actual_w / body_w_mm) * 1000.0).round() / 10.0).clamp(0.0, 100.0));
            (actual_w, actual_h.unwrap_or(body_h_mm * 0.82))
        }
        // Typst's plate height budget: 94% of the body uncaptioned, 86% with a caption.
        ImagePlacement::FullPagePlate => fit_contain_mm(
            w_px,
            h_px,
            body_w_mm,
            body_h_mm * if has_caption { 0.86 } else { 0.94 },
        ),
    };

    let dpi = compute_effective_dpi(w_px, h_px, target_w_mm, target_h_mm);
    let severity = classify_dpi(dpi);
    let mut note = match severity {
        DpiSeverity::Critical if spec.cap_to_natural_size && w_px < 60 => Some(format!(
            "low print resolution ({dpi:.0} DPI < 150; 200+ DPI recommended; tiny {w_px}x{h_px}px source hits 10 mm minimum inline size; use a higher-res asset, set an explicit small width_percent, or hide)"
        )),
        DpiSeverity::Critical => Some(format!(
            "low print resolution ({dpi:.0} DPI < 150; 200+ DPI recommended); reduce width_percent or use a higher-res source"
        )),
        DpiSeverity::Low => Some(format!(
            "borderline print resolution ({dpi:.0} DPI < 200; 200+ DPI recommended)"
        )),
        DpiSeverity::Ok => None,
    };
    if let Some(clamp_msg) = height_clamped_note {
        note = Some(match note {
            Some(existing) => format!("{existing}; {clamp_msg}"),
            None => clamp_msg,
        });
    }

    ImageDiagnostic {
        effective_dpi: Some(dpi),
        effective_width_percent,
        severity,
        note,
        ..base
    }
}

fn body_width_mm(layout: &LayoutSpec) -> f64 {
    (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(10.0)
}

/// Decodes the asset for inspection. `Ok` carries raster pixel dimensions; `Err` carries the
/// finished diagnostic for an SVG (resolution-independent) or for bytes that do not decode,
/// where `raster_fix` is the advice appended to the undecodable-raster note.
fn decode_or_finish(
    asset: &Asset,
    base: &ImageDiagnostic,
    raster_fix: &str,
) -> Result<(u32, u32), Box<ImageDiagnostic>> {
    let is_svg = asset.mime.eq_ignore_ascii_case("image/svg+xml");
    match validate_image_bytes(&asset.mime, &asset.bytes) {
        Ok(Some(dims)) => Ok(dims),
        Ok(None) => Err(Box::new(ImageDiagnostic {
            note: Some("vector SVG (resolution-independent)".into()),
            ..base.clone()
        })),
        Err(reason) if is_svg => Err(Box::new(ImageDiagnostic {
            severity: DpiSeverity::Critical,
            note: Some(format!("unreadable SVG image: {reason}")),
            ..base.clone()
        })),
        Err(reason) => Err(Box::new(ImageDiagnostic {
            severity: DpiSeverity::Critical,
            note: Some(format!("undecodable raster image ({reason}); {raster_fix}")),
            ..base.clone()
        })),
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

/// Records `node_id` against every image `AssetId` referenced in `blocks` (including inside
/// blockquotes), preserving reading order and deduplicating per asset.
pub fn collect_image_usages(
    node_id: NodeId,
    blocks: &[Block],
    out: &mut BTreeMap<AssetId, Vec<NodeId>>,
) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                let nodes = out.entry(asset_id.clone()).or_default();
                if nodes.last() != Some(&node_id) && !nodes.contains(&node_id) {
                    nodes.push(node_id);
                }
            }
            Block::BlockQuote(inner) => collect_image_usages(node_id, inner, out),
            _ => {}
        }
    }
}

/// Collects each referenced image's first non-empty source caption.
pub fn collect_source_captions(blocks: &[Block], out: &mut BTreeMap<AssetId, Option<String>>) {
    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Image { asset_id, .. } => {
                let entry = out.entry(asset_id.clone()).or_default();
                if entry.is_none() {
                    *entry = image_source_caption(blocks, idx).map(|c| c.plain_text());
                }
            }
            Block::BlockQuote(inner) => collect_source_captions(inner, out),
            _ => {}
        }
    }
}

/// Inspects each referenced image asset (see `collect_source_captions`).
pub fn inspect_referenced_images(
    referenced: &BTreeMap<AssetId, Option<String>>,
    assets: &crate::model::AssetStore,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
) -> Vec<ImageDiagnostic> {
    referenced
        .iter()
        .filter_map(|(id, source_caption)| {
            let asset = assets.get(id)?;
            let spec = overrides.get(id).cloned().unwrap_or_default();
            Some(inspect_image_with_caption(
                id,
                asset,
                &spec,
                layout,
                source_caption.clone(),
            ))
        })
        .collect()
}

/// Inspects the book's layout artwork at the exact boxes the typesetter prints it in: custom
/// title, divider and end pages (contained in the trim box), the scene-break ornament (contained
/// in the body width by the ornament height) and woodcut drop-cap initials (scaled to the cap
/// height). `nodes` are the book's expanded nodes in reading order; a divider prints only for
/// containers not in `continued_containers`.
pub fn inspect_layout_artwork(
    work: &Work,
    extra_assets: &AssetStore,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    continued_containers: &BTreeSet<NodeId>,
) -> Vec<ImageDiagnostic> {
    let layout = &book.layout;
    let trim = (layout.trim_width_mm, layout.trim_height_mm);
    let full_page = |w_px, h_px| fit_contain_mm(w_px, h_px, trim.0, trim.1);
    let mut out = Vec::new();
    let mut inspect = |role: ImageRole,
                       node_id: Option<NodeId>,
                       asset_id: &AssetId,
                       placement: ImagePlacement,
                       target: &dyn Fn(u32, u32) -> (f64, f64)| {
        if let Some(asset) = resolve_asset(asset_id, &work.assets, extra_assets) {
            out.push(inspect_artwork(
                role, node_id, asset_id, asset, placement, target,
            ));
        }
    };

    if layout.include_title_page
        && let Some(aid) = &layout.title_page_asset
    {
        inspect(
            ImageRole::TitlePage,
            None,
            aid,
            ImagePlacement::FullPagePlate,
            &full_page,
        );
    }

    if !layout.divider_page_assets.is_empty() {
        let mut dividers: Vec<NodeId> = Vec::new();
        for node in nodes {
            for (cid, _) in work.ancestor_containers(node.id).into_iter().take(2) {
                if !continued_containers.contains(&cid) && !dividers.contains(&cid) {
                    dividers.push(cid);
                }
            }
        }
        for cid in dividers {
            if let Some(aid) = layout.divider_page_assets.get(&cid) {
                inspect(
                    ImageRole::DividerPage,
                    Some(cid),
                    aid,
                    ImagePlacement::FullPagePlate,
                    &full_page,
                );
            }
        }
    }

    if layout.include_end_page
        && let Some(aid) = &layout.end_page_asset
    {
        inspect(
            ImageRole::EndPage,
            None,
            aid,
            ImagePlacement::FullPagePlate,
            &full_page,
        );
    }

    if let Some(aid) = &layout.scene_break_asset {
        let box_w = body_width_mm(layout);
        let box_h = layout.scene_break_height_mm.clamp(4.0, 35.0);
        inspect(
            ImageRole::SceneBreak,
            None,
            aid,
            ImagePlacement::Inline,
            &|w_px, h_px| fit_contain_mm(w_px, h_px, box_w, box_h),
        );
    }

    // Matches `quire-dropcap`: the initial is scaled to `leading * (lines - 1) + cap height`.
    let cap_height_mm = |lines: u8| {
        (layout.leading_pt * f64::from(lines - 1) + layout.font_size_pt * 0.72) * MM_PER_INCH / 72.0
    };
    let cap_box = |cap_h_mm: f64| {
        move |w_px: u32, h_px: u32| {
            (
                cap_h_mm * f64::from(w_px.max(1)) / f64::from(h_px.max(1)),
                cap_h_mm,
            )
        }
    };
    // A chapter's own drop-cap asset always prints at 3 lines.
    let override_box = cap_box(cap_height_mm(3));
    for node in nodes {
        if let Some(aid) = layout
            .chapter_overrides
            .get(&node.id)
            .and_then(|o| o.drop_cap_asset.as_ref())
        {
            inspect(
                ImageRole::DropCap,
                Some(node.id),
                aid,
                ImagePlacement::Inline,
                &override_box,
            );
        }
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter,
        lines,
        ..
    } = &layout.drop_cap
    {
        let woodcut_box = cap_box(cap_height_mm((*lines).clamp(2, 5)));
        let mut seen: BTreeSet<&AssetId> = BTreeSet::new();
        for aid in assets_by_letter.values() {
            if seen.insert(aid) {
                inspect(
                    ImageRole::DropCap,
                    None,
                    aid,
                    ImagePlacement::Inline,
                    &woodcut_box,
                );
            }
        }
    }

    out
}

fn inspect_artwork(
    role: ImageRole,
    node_id: Option<NodeId>,
    asset_id: &AssetId,
    asset: &Asset,
    placement: ImagePlacement,
    target: &dyn Fn(u32, u32) -> (f64, f64),
) -> ImageDiagnostic {
    let base = ImageDiagnostic {
        role,
        node_id,
        used_in_node_ids: Vec::new(),
        asset_id: asset_id.clone(),
        mime: asset.mime.clone(),
        size_bytes: asset.bytes.len(),
        width_px: None,
        height_px: None,
        placement,
        grayscale: false,
        contrast: 1.0,
        brightness: 0.0,
        width_percent: 100.0,
        cap_to_natural_size: false,
        caption_override: None,
        source_caption: None,
        effective_dpi: None,
        effective_width_percent: None,
        severity: DpiSeverity::Ok,
        note: None,
    };
    let (w_px, h_px) = match decode_or_finish(asset, &base, "replace or remove the artwork") {
        Ok(dims) => dims,
        Err(finished) => return *finished,
    };
    let (target_w_mm, target_h_mm) = target(w_px, h_px);
    let dpi = compute_effective_dpi(w_px, h_px, target_w_mm, target_h_mm);
    let severity = classify_dpi(dpi);
    let note = (severity != DpiSeverity::Ok).then(|| {
        let level = if severity == DpiSeverity::Critical {
            "low print resolution"
        } else {
            "borderline print resolution"
        };
        let threshold = if severity == DpiSeverity::Critical {
            150
        } else {
            200
        };
        let px_200 = |mm: f64| (mm / MM_PER_INCH * 200.0).ceil();
        let advice = match role {
            ImageRole::TitlePage | ImageRole::DividerPage | ImageRole::EndPage => format!(
                "full-page artwork prints at {target_w_mm:.0} x {target_h_mm:.0} mm; use a source of at least {:.0}x{:.0} px (200+ DPI recommended)",
                px_200(target_w_mm),
                px_200(target_h_mm),
            ),
            ImageRole::SceneBreak => format!(
                "ornament prints {target_h_mm:.1} mm tall (200+ DPI recommended); lower the ornament height or use a higher-res source"
            ),
            ImageRole::DropCap if node_id.is_none() => format!(
                "initial prints {target_h_mm:.1} mm tall (200+ DPI recommended); use fewer drop-cap lines or a higher-res source"
            ),
            ImageRole::DropCap => format!(
                "initial prints {target_h_mm:.1} mm tall (200+ DPI recommended); use a higher-res source"
            ),
            ImageRole::Illustration => {
                "use a higher-res source (200+ DPI recommended)".to_string()
            }
        };
        format!("{level} ({dpi:.0} DPI < {threshold}); {advice}")
    });
    ImageDiagnostic {
        width_px: Some(w_px),
        height_px: Some(h_px),
        effective_dpi: Some(dpi),
        severity,
        note,
        ..base
    }
}
