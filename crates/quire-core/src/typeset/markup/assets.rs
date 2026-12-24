use std::collections::{BTreeMap, HashMap, HashSet};

use typst::foundations::Bytes;

use crate::images::{
    FramedImageGeometry, compute_framed_geometry, fade_image_for_print, image_mime_to_ext,
    page_artwork_frame_mm, prepare_image_for_print, sniff_safe_image_mime,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::model::Asset;
use crate::model::{
    AssetId, AssetStore, Block, DropCapStyle, ImagePlacement, ImageRotation, ImageSpec, LayoutSpec,
    LiteraryNode, PageArtworkFit, PageArtworkFraming, PageOrnamentSpec, PhysicalBook,
};

use super::inlines::escape_typst_string;

/// Prepared virtual asset metadata passed into Typst markup generation.
#[derive(Debug, Clone)]
pub struct PreparedAsset {
    pub vpath: String,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
    /// Intrinsic aspect dimensions (pixels for raster, viewBox units for SVG).
    pub intrinsic_size: Option<(f64, f64)>,
    /// Copies faded for the ornaments that print behind a title, keyed by the bits of their
    /// opacity: chapter headings and divider pages can share one picture at two strengths.
    pub faded_vpaths: BTreeMap<u64, String>,
}

impl PreparedAsset {
    /// The copy faded to `opacity`, or `None` when the picture could not be faded.
    pub fn faded_vpath(&self, opacity: f64) -> Option<&str> {
        self.faded_vpaths
            .get(&opacity.to_bits())
            .map(String::as_str)
    }

    pub fn aspect_dims(&self) -> Option<(f64, f64)> {
        self.intrinsic_size.or_else(|| {
            self.width_px
                .zip(self.height_px)
                .map(|(w, h)| (f64::from(w), f64::from(h)))
        })
    }
}

pub(super) fn format_framed_image_box(vpath: &str, geom: FramedImageGeometry) -> String {
    let escaped = escape_typst_string(vpath);
    let img = format!(
        "#box(width: {}mm, height: {}mm)[#image(\"{escaped}\", width: {}mm, height: {}mm, fit: \"contain\")]",
        geom.pre_rot_w_mm, geom.pre_rot_h_mm, geom.pre_rot_w_mm, geom.pre_rot_h_mm,
    );
    // Rotate with `origin: top + left, reflow: false` so Typst applies a pure rotation around
    // `(0, 0)` without measuring/clamping overflowing boxes against the clipped frame's region.
    let (place_dx, place_dy, rotated) = match geom.rotation {
        ImageRotation::Deg0 => (geom.dx_mm, geom.dy_mm, img),
        ImageRotation::Deg90 => (
            geom.dx_mm + geom.vis_w_mm,
            geom.dy_mm,
            format!("#rotate(90deg, origin: top + left, reflow: false)[{img}]"),
        ),
        ImageRotation::Deg180 => (
            geom.dx_mm + geom.vis_w_mm,
            geom.dy_mm + geom.vis_h_mm,
            format!("#rotate(180deg, origin: top + left, reflow: false)[{img}]"),
        ),
        ImageRotation::Deg270 => (
            geom.dx_mm,
            geom.dy_mm + geom.vis_h_mm,
            format!("#rotate(270deg, origin: top + left, reflow: false)[{img}]"),
        ),
    };
    format!(
        "#box(width: {}mm, height: {}mm, clip: true)[#place(top + left, dx: {place_dx}mm, dy: {place_dy}mm)[{rotated}]]",
        geom.frame_w_mm, geom.frame_h_mm,
    )
}

pub(super) fn format_page_art_content(
    pa: &PreparedAsset,
    layout: &LayoutSpec,
    framing: &PageArtworkFraming,
) -> (String, bool) {
    let (frame_w, frame_h) = page_artwork_frame_mm(layout, framing.fit);
    let bleed = framing.fit != PageArtworkFit::Margins;
    if let Some((src_w, src_h)) = pa.aspect_dims() {
        let geom = compute_framed_geometry(
            src_w,
            src_h,
            frame_w,
            frame_h,
            framing.fit,
            framing.rotation,
            framing.zoom,
            0.25,
            framing.offset_x,
            framing.offset_y,
        );
        (format_framed_image_box(&pa.vpath, geom), bleed)
    } else {
        let fit_str = match framing.fit {
            PageArtworkFit::Cover => "cover",
            PageArtworkFit::Contain | PageArtworkFit::Margins => "contain",
        };
        let escaped = escape_typst_string(&pa.vpath);
        let img = format!("#image(\"{escaped}\", width: 100%, height: 100%, fit: \"{fit_str}\")");
        let rotated = match framing.rotation.degrees() {
            0 => img,
            deg => format!("#rotate({deg}deg, reflow: true)[{img}]"),
        };
        (
            format!(
                "#box(width: {frame_w:.3}mm, height: {frame_h:.3}mm, clip: true)[#align(center + horizon)[{rotated}]]"
            ),
            bleed,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PreparedAssetCacheKey {
    asset_id: AssetId,
    raw_len: usize,
    raw_hash: u64,
    grayscale: bool,
    contrast_bits: u64,
    brightness_bits: u64,
    fade_opacity_bits: Option<u64>,
}

/// Bounded LRU cache for print-prepared and faded image `Bytes` across repeated compiles and
/// previews within a session so grayscale/levels/faded raster assets are not re-decoded and
/// re-encoded on unrelated typography tweaks.
#[derive(Debug, Default)]
pub(crate) struct PreparedAssetCache {
    entries: HashMap<PreparedAssetCacheKey, (String, Bytes, u64)>,
    seq: u64,
    total_bytes: usize,
    max_bytes: usize,
}

impl PreparedAssetCache {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
            total_bytes: 0,
            max_bytes,
        }
    }

    pub(crate) fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes;
        self.evict_to_fit(0);
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn get(&mut self, key: &PreparedAssetCacheKey) -> Option<(String, Bytes)> {
        let next = self.next_seq();
        let entry = self.entries.get_mut(key)?;
        entry.2 = next;
        Some((entry.0.clone(), entry.1.clone()))
    }

    fn evict_to_fit(&mut self, incoming: usize) {
        if self.max_bytes == 0 {
            self.clear();
            return;
        }
        while self.total_bytes.saturating_add(incoming) > self.max_bytes && !self.entries.is_empty()
        {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, old, _)) = self.entries.remove(&oldest_key) {
                self.total_bytes = self.total_bytes.saturating_sub(old.len());
            }
        }
    }

    fn insert(&mut self, key: PreparedAssetCacheKey, mime: String, bytes: Bytes) {
        if self.max_bytes == 0 || bytes.len() > self.max_bytes {
            return;
        }
        if let Some((_, old, _)) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.len());
        }
        self.evict_to_fit(bytes.len());
        let used = self.next_seq();
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        self.entries.insert(key, (mime, bytes, used));
    }
}

type PreparedAssetsBundle = (
    HashMap<String, Vec<u8>>,
    HashMap<AssetId, PreparedAsset>,
    HashMap<AssetId, String>,
);

pub(crate) type PreparedAssetsBytesBundle = (
    HashMap<String, Bytes>,
    HashMap<AssetId, PreparedAsset>,
    HashMap<AssetId, String>,
);

#[cfg(test)]
pub(crate) fn prepare_virtual_assets(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
    filter: Option<&HashSet<AssetId>>,
) -> PreparedAssetsBundle {
    prepare_virtual_assets_with_prefix(
        work_assets,
        extra_assets,
        image_overrides,
        layout,
        filter,
        "/assets/",
    )
}

pub(crate) fn prepare_virtual_assets_bytes(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
    filter: Option<&HashSet<AssetId>>,
    cache: Option<&mut PreparedAssetCache>,
    parallel_enabled: bool,
) -> PreparedAssetsBytesBundle {
    prepare_virtual_assets_bytes_with_prefix(
        work_assets,
        extra_assets,
        image_overrides,
        layout,
        filter,
        "/assets/",
        cache,
        parallel_enabled,
    )
}

pub(crate) fn prepare_virtual_assets_with_prefix(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
    filter: Option<&HashSet<AssetId>>,
    asset_prefix: &str,
) -> PreparedAssetsBundle {
    let (vbytes, prepared, bad_assets) = prepare_virtual_assets_bytes_with_prefix(
        work_assets,
        extra_assets,
        image_overrides,
        layout,
        filter,
        asset_prefix,
        None,
        true,
    );
    let virtual_files = vbytes
        .into_iter()
        .map(|(k, b)| (k, b.as_slice().to_vec()))
        .collect();
    (virtual_files, prepared, bad_assets)
}

#[allow(clippy::too_many_arguments)]
fn prepare_virtual_assets_bytes_with_prefix(
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
    filter: Option<&HashSet<AssetId>>,
    asset_prefix: &str,
    mut cache: Option<&mut PreparedAssetCache>,
    parallel_enabled: bool,
) -> PreparedAssetsBytesBundle {
    #[cfg(target_arch = "wasm32")]
    let _ = parallel_enabled;
    let layout_artwork: HashSet<&AssetId> = layout.layout_artwork_assets().into_iter().collect();
    let fades: Vec<(&AssetId, f64)> = layout
        .title_ornaments()
        .filter_map(|orn| orn.fade().map(|opacity| (orn.asset, opacity)))
        .collect();
    let mut virtual_files: HashMap<String, Bytes> = HashMap::new();
    let mut prepared: HashMap<AssetId, PreparedAsset> = HashMap::new();
    let mut bad_assets: HashMap<AssetId, String> = HashMap::new();
    let mut seq = 0usize;

    #[cfg(not(target_arch = "wasm32"))]
    let mut precomputed_processed: HashMap<AssetId, (String, Bytes)> = HashMap::new();

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut to_probe: Vec<&Asset> = Vec::new();
        let mut seen: HashSet<&AssetId> = HashSet::new();
        let mut eligible: Vec<(&AssetId, &Asset, &ImageSpec)> = Vec::new();
        for store in [work_assets, extra_assets] {
            for (id, asset) in &store.items {
                if !seen.insert(id) {
                    continue;
                }
                if let Some(allowed) = filter
                    && !allowed.contains(id)
                {
                    continue;
                }
                let spec = image_overrides.get(id).unwrap_or(ImageSpec::default_ref());
                if spec.placement == ImagePlacement::Hidden && !layout_artwork.contains(id) {
                    continue;
                }
                if !asset.has_cached_intrinsic_dims() {
                    to_probe.push(asset);
                }
                eligible.push((id, asset, spec));
            }
        }
        if to_probe.len() > 1 {
            let _ = crate::images::par_map_rgba_budgeted(
                to_probe,
                parallel_enabled,
                |asset| crate::images::estimate_decoded_rgba_bytes(asset),
                |asset| {
                    let _ = asset.cached_intrinsic_dims();
                },
            );
        }
        // Run uncached grayscale/levels raster transforms in RGBA-budgeted batches across cores
        // (or sequentially in Low Memory mode) while keeping virtual-path numbering deterministic.
        let mut to_process: Vec<(&AssetId, &Asset, &ImageSpec, Option<PreparedAssetCacheKey>)> =
            Vec::new();
        for (id, asset, spec) in eligible {
            if asset.cached_intrinsic_dims().is_err() {
                continue;
            }
            let needs_processing = (spec.grayscale
                || (spec.contrast - 1.0).abs() > 1e-3
                || spec.brightness.abs() > 1e-3)
                && !asset.mime.eq_ignore_ascii_case("image/svg+xml");
            if !needs_processing {
                continue;
            }
            let key = cache.as_ref().map(|_| PreparedAssetCacheKey {
                asset_id: id.clone(),
                raw_len: asset.bytes.len(),
                raw_hash: asset.fast_hash(),
                grayscale: spec.grayscale,
                contrast_bits: spec.contrast.to_bits(),
                brightness_bits: spec.brightness.to_bits(),
                fade_opacity_bits: None,
            });
            if let (Some(c), Some(k)) = (cache.as_deref_mut(), key.as_ref())
                && let Some(hit) = c.get(k)
            {
                precomputed_processed.insert(id.clone(), hit);
                continue;
            }
            to_process.push((id, asset, spec, key));
        }
        if to_process.len() > 1 {
            // Transforming a raster allocates both decoded source and converted buffer (~2x RGBA).
            let results: Vec<(AssetId, Option<PreparedAssetCacheKey>, String, Bytes)> =
                crate::images::par_map_rgba_budgeted(
                    to_process,
                    parallel_enabled,
                    |(_, asset, _, _)| {
                        crate::images::estimate_decoded_rgba_bytes(asset).saturating_mul(2)
                    },
                    |(id, asset, spec, key)| {
                        let (m, raw_vec) = prepare_image_for_print(asset, spec);
                        (id.clone(), key, m, Bytes::new(raw_vec))
                    },
                );
            for (id, key, m, b) in results {
                if let (Some(c), Some(k)) = (cache.as_deref_mut(), key) {
                    c.insert(k, m.clone(), b.clone());
                }
                precomputed_processed.insert(id, (m, b));
            }
        }
    }

    for store in [work_assets, extra_assets] {
        for (id, asset) in &store.items {
            if prepared.contains_key(id) || bad_assets.contains_key(id) {
                continue;
            }
            if let Some(allowed) = filter
                && !allowed.contains(id)
            {
                continue;
            }
            let spec = image_overrides.get(id).unwrap_or(ImageSpec::default_ref());
            // Hiding a book image inline does not hide it as layout chrome (page art, ornaments, drop caps).
            if spec.placement == ImagePlacement::Hidden && !layout_artwork.contains(id) {
                continue;
            }
            let dims = match asset.cached_intrinsic_dims() {
                Ok(d) => d,
                Err(reason) => {
                    bad_assets.insert(id.clone(), reason.to_string());
                    continue;
                }
            };
            let needs_processing = (spec.grayscale
                || (spec.contrast - 1.0).abs() > 1e-3
                || spec.brightness.abs() > 1e-3)
                && !asset.mime.eq_ignore_ascii_case("image/svg+xml");
            let wants_fade = fades.iter().any(|(faded, _)| *faded == id);
            let raw_hash = if cache.is_some() && (needs_processing || wants_fade) {
                Some(asset.fast_hash())
            } else {
                None
            };
            let (mime, bytes): (String, Bytes) = if needs_processing {
                #[cfg(not(target_arch = "wasm32"))]
                let precomputed = precomputed_processed.remove(id);
                #[cfg(target_arch = "wasm32")]
                let precomputed: Option<(String, Bytes)> = None;
                if let Some(ready) = precomputed {
                    ready
                } else {
                    let key = raw_hash.map(|h| PreparedAssetCacheKey {
                        asset_id: id.clone(),
                        raw_len: asset.bytes.len(),
                        raw_hash: h,
                        grayscale: spec.grayscale,
                        contrast_bits: spec.contrast.to_bits(),
                        brightness_bits: spec.brightness.to_bits(),
                        fade_opacity_bits: None,
                    });
                    if let (Some(c), Some(k)) = (cache.as_deref_mut(), key.as_ref())
                        && let Some(hit) = c.get(k)
                    {
                        hit
                    } else {
                        let (m, raw_vec) = prepare_image_for_print(asset, spec);
                        let b = Bytes::new(raw_vec);
                        if let (Some(c), Some(k)) = (cache.as_deref_mut(), key) {
                            c.insert(k, m.clone(), b.clone());
                        }
                        (m, b)
                    }
                }
            } else {
                // O(1) Arc refcount bump via `SharedBytes` (zero byte copies on unmodified images).
                (asset.mime.clone(), asset.bytes.to_typst_bytes())
            };
            let effective_mime = sniff_safe_image_mime(bytes.as_slice()).unwrap_or(&mime);
            let ext = image_mime_to_ext(effective_mime);
            seq += 1;
            let vpath = format!("{asset_prefix}a{seq:04}.{ext}");
            let raster_px = dims.raster_px();
            let mut faded_vpaths = BTreeMap::new();
            for opacity in fades
                .iter()
                .filter(|(faded, _)| *faded == id)
                .map(|(_, opacity)| *opacity)
            {
                if faded_vpaths.contains_key(&opacity.to_bits()) {
                    continue;
                }
                let fade_key = raw_hash.map(|h| PreparedAssetCacheKey {
                    asset_id: id.clone(),
                    raw_len: asset.bytes.len(),
                    raw_hash: h,
                    grayscale: spec.grayscale,
                    contrast_bits: spec.contrast.to_bits(),
                    brightness_bits: spec.brightness.to_bits(),
                    fade_opacity_bits: Some(opacity.to_bits()),
                });
                let faded_entry = if let (Some(c), Some(k)) =
                    (cache.as_deref_mut(), fade_key.as_ref())
                    && let Some(hit) = c.get(k)
                {
                    Some(hit)
                } else {
                    fade_image_for_print(effective_mime, bytes.as_slice(), opacity).map(
                        |(fm, fb)| {
                            let b = Bytes::new(fb);
                            if let (Some(c), Some(k)) = (cache.as_deref_mut(), fade_key) {
                                c.insert(k, fm.clone(), b.clone());
                            }
                            (fm, b)
                        },
                    )
                };
                if let Some((faded_mime, faded_bytes)) = faded_entry {
                    let copy = faded_vpaths.len() + 1;
                    let faded_path = format!(
                        "{asset_prefix}a{seq:04}-faded{copy}.{}",
                        image_mime_to_ext(&faded_mime)
                    );
                    virtual_files.insert(faded_path.clone(), faded_bytes);
                    faded_vpaths.insert(opacity.to_bits(), faded_path);
                }
            }
            prepared.insert(
                id.clone(),
                PreparedAsset {
                    vpath: vpath.clone(),
                    width_px: raster_px.map(|(w, _)| w),
                    height_px: raster_px.map(|(_, h)| h),
                    intrinsic_size: Some(dims.aspect_dims()),
                    faded_vpaths,
                },
            );
            virtual_files.insert(vpath, bytes);
        }
    }
    (virtual_files, prepared, bad_assets)
}

pub(crate) fn collect_book_needed_assets(
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    let layout = &book.layout;
    if layout.include_title_page
        && let Some(ref tp) = layout.title_page_asset
    {
        ids.insert(tp.clone());
    }
    if layout.include_end_page
        && let Some(ref ep) = layout.end_page_asset
    {
        ids.insert(ep.clone());
    }
    for asset_id in layout.divider_page_assets.values() {
        ids.insert(asset_id.clone());
    }
    for page in &layout.added_pages {
        if page.enabled
            && let Some(ref aid) = page.asset_id
        {
            ids.insert(aid.clone());
        }
    }
    ids.extend(
        layout
            .title_ornaments()
            .filter(|orn| layout.includes_ornament_page(orn.role))
            .map(|orn| orn.asset.clone()),
    );
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    for node in nodes {
        if let Some(ov) = layout.chapter_overrides.get(&node.id)
            && let Some(ref dc) = ov.drop_cap_asset
        {
            ids.insert(dc.clone());
        }
        collect_block_assets(&node.blocks, &mut ids);
    }
    ids
}

/// The pictures a title, divider or end page can print. Its ornament is included beside its own
/// full-page artwork, because artwork that does not load falls back to the words and the ornament.
pub(in crate::typeset) fn collect_page_needed_assets(
    artwork: Option<&AssetId>,
    ornament: &PageOrnamentSpec,
) -> HashSet<AssetId> {
    artwork
        .into_iter()
        .chain(ornament.asset.as_ref())
        .cloned()
        .collect()
}

/// The pictures one chapter can print. A chapter preview never prints a divider page.
pub(in crate::typeset) fn collect_needed_assets(
    node: &LiteraryNode,
    layout: &LayoutSpec,
) -> HashSet<AssetId> {
    let mut ids = HashSet::new();
    if let Some(ref orn) = layout.chapter_heading_ornament_asset {
        ids.insert(orn.clone());
    }
    if let Some(ref orn) = layout.scene_break_asset {
        ids.insert(orn.clone());
    }
    if let Some(ov) = layout.chapter_overrides.get(&node.id)
        && let Some(ref dc) = ov.drop_cap_asset
    {
        ids.insert(dc.clone());
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter, ..
    } = &layout.drop_cap
    {
        for id in assets_by_letter.values() {
            ids.insert(id.clone());
        }
    }
    collect_block_assets(&node.blocks, &mut ids);
    ids
}

fn collect_block_assets(blocks: &[Block], out: &mut HashSet<AssetId>) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                out.insert(asset_id.clone());
            }
            Block::BlockQuote(inner) => collect_block_assets(inner, out),
            _ => {}
        }
    }
}
