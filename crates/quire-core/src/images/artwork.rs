//! Print resolution of book pages, ornaments and illustrated initials. A layout slot may
//! reuse an illustration, but it has its own size and its own position in the finished book.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{
    DPI_LOW_THRESHOLD, DPI_OK_THRESHOLD, DpiSeverity, ImageDiagnostic, ImageIntrinsicDims,
    ImageLimits, ImageRole, MM_PER_INCH, asset_loads, body_width_mm, classify_dpi,
    compute_effective_dpi, compute_framed_geometry, decode_or_finish, fit_contain_mm,
    page_artwork_frame_mm, resolve_asset,
};
use crate::model::bounds::{DROP_CAP_LINES_DEFAULT, PAGE_ARTWORK_ZOOM_MIN};
use crate::model::{
    AddedPagePosition, Asset, AssetId, AssetStore, Block, DropCapStyle, ImageAlignment,
    ImagePlacement, ImageRotation, ImageSpec, LayoutSpec, LiteraryNode, NodeId, PageArtworkFit,
    PageArtworkFraming, PhysicalBook, Work,
};
use crate::structure::{VolumeDivider, VolumeOpenings, volume_openings};
use crate::typeset::unwrapped_ornament_height_mm;

/// The `quire-marker` kind each title ornament prints with, which records the page it is on.
const ORNAMENT_MARKERS: [(ImageRole, &str); 4] = [
    (ImageRole::ChapterHeadingOrnament, "heading-ornament"),
    (ImageRole::TitlePageOrnament, "title-page-ornament"),
    (ImageRole::DividerOrnament, "divider-ornament"),
    (ImageRole::EndPageOrnament, "end-page-ornament"),
];

impl ImageRole {
    pub(crate) fn ornament_marker(self) -> Option<&'static str> {
        let mut markers = ORNAMENT_MARKERS.iter();
        markers
            .find(|(role, _)| *role == self)
            .map(|(_, kind)| *kind)
    }

    pub(crate) fn from_ornament_marker(kind: &str) -> Option<Self> {
        let mut markers = ORNAMENT_MARKERS.iter();
        markers
            .find(|(_, marker)| *marker == kind)
            .map(|(role, _)| *role)
    }
}

#[derive(Default)]
pub(crate) struct PrintedDecorations {
    ornaments: BTreeMap<ImageRole, Ornament>,
    pub(crate) scene: Option<usize>,
    initials: BTreeMap<(Option<NodeId>, AssetId), Initial>,
}

#[derive(Clone, Copy)]
struct Ornament {
    height_mm: f64,
    page: usize,
}

#[derive(Clone, Copy)]
struct Initial {
    lines: u8,
    page: usize,
}

impl PrintedDecorations {
    /// Keeps the tallest print of the ornament of `role`, which has the lowest resolution, on its
    /// first page. A page with little room beside its words prints it lower than it is set.
    pub(crate) fn record_ornament(&mut self, role: ImageRole, height_mm: f64, page: usize) {
        let print = Ornament { height_mm, page };
        let tallest = self.ornaments.entry(role).or_insert(print);
        // Two prints at one height can differ in the last bits of their arithmetic.
        if height_mm > tallest.height_mm + 1e-6 {
            *tallest = print;
        }
    }

    // The largest initial has the lowest resolution. Short opening paragraphs may
    // reduce the line count even when they use the same image as later chapters.
    pub(crate) fn record_initial(
        &mut self,
        owner: Option<NodeId>,
        asset: AssetId,
        lines: u8,
        page: usize,
    ) {
        let print = Initial { lines, page };
        self.initials
            .entry((owner, asset))
            .and_modify(|previous| {
                if lines > previous.lines || (lines == previous.lines && page < previous.page) {
                    *previous = print;
                }
            })
            .or_insert(print);
    }
}

/// Whether the ornament of `role` prints in a volume with these `openings`. Full-page artwork takes
/// the place of the words it would print with, but only when it `loads`.
pub(crate) fn prints_ornament(
    layout: &LayoutSpec,
    role: ImageRole,
    openings: &VolumeOpenings,
    loads: &dyn Fn(&AssetId) -> bool,
) -> bool {
    match role {
        ImageRole::ChapterHeadingOrnament => openings.has_heading,
        ImageRole::DividerOrnament => titled_dividers(layout, &openings.dividers, loads)
            .next()
            .is_some(),
        _ => {
            let artwork = layout.ornament_page_artwork(role);
            layout.includes_ornament_page(role) && !artwork.is_some_and(loads)
        }
    }
}

/// The `dividers` that print their title, because they have no full-page artwork that `loads`.
fn titled_dividers<'a>(
    layout: &'a LayoutSpec,
    dividers: &'a [VolumeDivider],
    loads: &'a dyn Fn(&AssetId) -> bool,
) -> impl Iterator<Item = &'a VolumeDivider> {
    dividers.iter().filter(move |divider| {
        let artwork = layout.divider_page_assets.get(&divider.id);
        !artwork.is_some_and(loads)
    })
}

/// Inspects the book's layout artwork at the exact boxes the typesetter prints it in: custom
/// title, divider and end pages (contained in the trim box), the ornaments of chapter headings, of
/// those pages and of scene breaks (contained in the body width by the ornament height) and
/// woodcut drop-cap initials (scaled to the cap height). `nodes` are the book's expanded nodes in
/// reading order; a divider prints only for containers not in `continued_containers`.
pub fn inspect_layout_artwork(
    work: &Work,
    extra_assets: &AssetStore,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    continued_containers: &BTreeSet<NodeId>,
) -> Vec<ImageDiagnostic> {
    inspect_placed_artwork(work, extra_assets, book, nodes, continued_containers, None)
}

/// Before typesetting, the settings controls need dimensions for every configured asset.
/// Once typeset, use only decorations the layout actually emitted.
pub(crate) fn inspect_placed_artwork(
    work: &Work,
    extra_assets: &AssetStore,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    continued_containers: &BTreeSet<NodeId>,
    placed: Option<&PrintedDecorations>,
) -> Vec<ImageDiagnostic> {
    let ancestors = LazyCell::new(|| work.ancestor_containers_map());
    let mut out = Vec::new();
    visit_artwork(
        work,
        book,
        nodes,
        continued_containers,
        placed.map_or(ArtworkUse::Settings, ArtworkUse::Printed),
        &|id| asset_loads(id, &work.assets, extra_assets),
        &|| LazyCell::force(&ancestors),
        &mut |id, inspect| {
            if let Some(diag) = resolve_asset(id, &work.assets, extra_assets).and_then(inspect) {
                out.push(diag);
            }
        },
    );
    out
}

pub(super) enum ArtworkUse<'a> {
    Settings,
    Printed(&'a PrintedDecorations),
    Review(&'a BTreeMap<AssetId, ImageSpec>),
}

fn has_scene_break(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::SceneBreak => true,
        Block::BlockQuote(inner) => has_scene_break(inner),
        _ => false,
    })
}

type Ancestors<'a> = HashMap<NodeId, Vec<(NodeId, &'a str)>>;

type InspectSlot<'a> = dyn Fn(&Asset) -> Option<ImageDiagnostic> + 'a;

/// Visits each slot once, so a batch measures its files against the slots that print them.
/// `readable` tells whether the typesetter can print the file with an ID.
#[allow(clippy::too_many_arguments)]
pub(super) fn visit_artwork<'a>(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    continued_containers: &BTreeSet<NodeId>,
    usage: ArtworkUse<'_>,
    readable: &dyn Fn(&AssetId) -> bool,
    ancestors: &dyn Fn() -> &'a Ancestors<'a>,
    visit: &mut dyn FnMut(&AssetId, &InspectSlot<'_>),
) {
    let placed = match usage {
        ArtworkUse::Printed(d) => Some(d),
        _ => None,
    };
    let reviewing = matches!(usage, ArtworkUse::Review(_));
    let in_settings = matches!(usage, ArtworkUse::Settings);
    let layout = &book.layout;
    let mut inspect_page = |role: ImageRole,
                            node_id: Option<NodeId>,
                            added_page_id: Option<&str>,
                            asset_id: &AssetId,
                            framing: &PageArtworkFraming| {
        visit(asset_id, &|asset| {
            let (frame_w, frame_h) = page_artwork_frame_mm(layout, framing.fit);
            let geometry = |w, h, zoom| {
                compute_framed_geometry(
                    w,
                    h,
                    frame_w,
                    frame_h,
                    framing.fit,
                    framing.rotation,
                    zoom,
                    PAGE_ARTWORK_ZOOM_MIN,
                    framing.offset_x,
                    framing.offset_y,
                )
            };
            let mut diagnostic = inspect_artwork(
                role,
                node_id,
                added_page_id.map(str::to_owned),
                asset_id,
                asset,
                ImagePlacement::FullPagePlate,
                Some(framing),
                &|w_px, h_px| {
                    let geom = geometry(f64::from(w_px), f64::from(h_px), framing.zoom);
                    (geom.vis_w_mm, geom.vis_h_mm)
                },
            );
            // Keep fractional SVG viewports and viewBox-only sizes in their original units.
            if let Ok(dims @ ImageIntrinsicDims::Svg { .. }) = asset.cached_intrinsic_dims() {
                let (w, h) = dims.aspect_dims();
                let minimum = geometry(w, h, PAGE_ARTWORK_ZOOM_MIN);
                diagnostic.limits = Some(Box::new(ImageLimits {
                    plate_frame_mm: Some((frame_w, frame_h)),
                    ..ImageLimits::geometry(Some(dims), body_width_mm(layout), minimum.vis_w_mm)
                }));
            }
            Some(diagnostic)
        });
    };

    if layout.include_title_page
        && let Some(aid) = &layout.title_page_asset
    {
        inspect_page(
            ImageRole::TitlePage,
            None,
            None,
            aid,
            &layout.title_page_framing,
        );
    }

    let openings = LazyCell::new(|| volume_openings(nodes, ancestors(), continued_containers));
    if !layout.divider_page_assets.is_empty() {
        let default_framing = PageArtworkFraming::default();
        for divider in &openings.dividers {
            if let Some(aid) = layout.divider_page_assets.get(&divider.id) {
                let framing = layout
                    .divider_page_framings
                    .get(&divider.id)
                    .unwrap_or(&default_framing);
                inspect_page(ImageRole::DividerPage, Some(divider.id), None, aid, framing);
            }
        }
    }

    if layout.include_end_page
        && let Some(aid) = &layout.end_page_asset
    {
        inspect_page(
            ImageRole::EndPage,
            None,
            None,
            aid,
            &layout.end_page_framing,
        );
    }

    for page in &layout.added_pages {
        if page.enabled
            && let Some(aid) = &page.asset_id
        {
            if let AddedPagePosition::AfterDivider { node_id } = page.position
                && !(openings.dividers.iter()).any(|divider| divider.id == node_id)
            {
                continue;
            }
            inspect_page(
                ImageRole::AddedPage,
                None,
                Some(&page.id),
                aid,
                &page.framing,
            );
        }
    }

    let mut inspect = |role: ImageRole,
                       node_id: Option<NodeId>,
                       asset_id: &AssetId,
                       page: Option<usize>,
                       prints: bool,
                       target: &dyn Fn(u32, u32) -> (f64, f64)| {
        visit(asset_id, &|asset| {
            let mut diag = inspect_artwork(
                role,
                node_id,
                None,
                asset_id,
                asset,
                ImagePlacement::Inline,
                None,
                target,
            );
            // A failed decode also suppresses the marker. Keep the failure actionable.
            if prints || diag.unreadable {
                diag.page = page;
                Some(diag)
            } else {
                None
            }
        });
    };

    let box_w = body_width_mm(layout);
    // The settings report the ornaments of headings and dividers even while the manuscript has no
    // place for them.
    let prints = |role: ImageRole| match role {
        ImageRole::DividerOrnament | ImageRole::ChapterHeadingOrnament => {
            in_settings || prints_ornament(layout, role, &openings, readable)
        }
        _ => prints_ornament(layout, role, &VolumeOpenings::default(), readable),
    };
    for ornament in layout.title_ornaments() {
        if !prints(ornament.role) {
            continue;
        }
        let print = placed.and_then(|p| p.ornaments.get(&ornament.role));
        let height_mm = match placed {
            Some(_) => print.map(|p| p.height_mm),
            // Of several titles, the one that leaves its ornament the most room: of two dividers
            // the one with the smaller title, of headings one printed under text.
            None => unwrapped_ornament_height_mm(
                work,
                book,
                &ornament,
                || {
                    titled_dividers(layout, &openings.dividers, readable)
                        .map(|divider| divider.level)
                        .max()
                        .unwrap_or(1)
                },
                || openings.has_heading_after_text,
            ),
        };
        inspect(
            ornament.role,
            None,
            ornament.asset,
            print.map(|p| p.page),
            height_mm.is_some(),
            &|w_px, h_px| fit_contain_mm(w_px, h_px, box_w, height_mm.unwrap_or_default()),
        );
    }

    if let Some(aid) = &layout.scene_break_asset
        && (!reviewing || nodes.iter().any(|n| has_scene_break(&n.blocks)))
    {
        let box_h = layout.scene_break_height_mm.clamp(4.0, 35.0);
        inspect(
            ImageRole::SceneBreak,
            None,
            aid,
            placed.and_then(|p| p.scene),
            placed.is_none_or(|p| p.scene.is_some()),
            &|w_px, h_px| fit_contain_mm(w_px, h_px, box_w, box_h),
        );
    }

    let mut inspect_initial = |owner: Option<NodeId>, aid: &AssetId, lines: u8| {
        let print = placed.and_then(|p| p.initials.get(&(owner, aid.clone())));
        let lines = print.map_or(lines, |p| p.lines).clamp(2, 5);
        // Matches the cap box in quire-dropcap, including a shortened opening.
        let height = (layout.leading_pt * f64::from(lines - 1) + layout.font_size_pt * 0.72)
            * MM_PER_INCH
            / 72.0;
        inspect(
            ImageRole::DropCap,
            owner,
            aid,
            print.map(|p| p.page),
            placed.is_none() || print.is_some(),
            &|w, h| (height * f64::from(w.max(1)) / f64::from(h.max(1)), height),
        );
    };
    if let ArtworkUse::Review(overrides) = usage {
        let mut largest = BTreeMap::new();
        for node in nodes {
            if let Some((aid, lines)) =
                crate::typeset::markup::printed_initial(node, layout, overrides)
            {
                let entry = largest.entry(aid).or_insert(lines);
                *entry = (*entry).max(lines);
            }
        }
        for (aid, lines) in largest {
            inspect_initial(None, aid, lines);
        }
        return;
    }
    for node in nodes {
        if let Some(aid) = layout
            .chapter_overrides
            .get(&node.id)
            .and_then(|o| o.drop_cap_asset.as_ref())
        {
            inspect_initial(Some(node.id), aid, DROP_CAP_LINES_DEFAULT as u8);
        }
    }
    if let DropCapStyle::WoodcutImages {
        assets_by_letter,
        lines,
        ..
    } = &layout.drop_cap
    {
        let mut seen = BTreeSet::new();
        for aid in assets_by_letter.values() {
            if seen.insert(aid) {
                inspect_initial(None, aid, *lines);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn inspect_artwork(
    role: ImageRole,
    node_id: Option<NodeId>,
    added_page_id: Option<String>,
    asset_id: &AssetId,
    asset: &Asset,
    placement: ImagePlacement,
    framing: Option<&PageArtworkFraming>,
    target: &dyn Fn(u32, u32) -> (f64, f64),
) -> ImageDiagnostic {
    let rotation = framing.map(|f| f.rotation).unwrap_or(ImageRotation::Deg0);
    let plate_fit = framing.map(|f| f.fit).unwrap_or(PageArtworkFit::Contain);
    let zoom = framing.map(|f| f.zoom).unwrap_or(1.0);
    let offset_x = framing.map(|f| f.offset_x).unwrap_or(0.0);
    let offset_y = framing.map(|f| f.offset_y).unwrap_or(0.0);
    let base = ImageDiagnostic {
        role,
        node_id,
        added_page_id,
        occurrence_key: None,
        used_in_node_ids: Vec::new(),
        occurrences: Vec::new(),
        asset_id: asset_id.clone(),
        mime: asset.mime.clone(),
        unreadable: false,
        dpi_cap_eligible: false,
        size_bytes: asset.bytes.len(),
        width_px: None,
        height_px: None,
        placement,
        grayscale: false,
        contrast: 1.0,
        brightness: 0.0,
        width_percent: 100.0,
        cap_to_natural_size: false,
        rotation,
        alignment: ImageAlignment::Center,
        plate_fit,
        zoom,
        offset_x,
        offset_y,
        caption_override: None,
        source_caption: None,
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
    let (w_px, h_px) = match decode_or_finish(asset, &base, "replace or remove the artwork") {
        Ok(dims) => dims,
        Err(finished) => return *finished,
    };
    let (rot_w, rot_h) = rotation.rotated_dims_u32(w_px, h_px);
    let (target_w_mm, target_h_mm) = target(w_px, h_px);
    let dpi = compute_effective_dpi(rot_w, rot_h, target_w_mm, target_h_mm);
    let severity = classify_dpi(dpi);
    let note = (severity != DpiSeverity::Ok).then(|| {
        let level = if severity == DpiSeverity::Critical {
            "low print resolution"
        } else {
            "borderline print resolution"
        };
        let threshold = if severity == DpiSeverity::Critical {
            DPI_LOW_THRESHOLD
        } else {
            DPI_OK_THRESHOLD
        };
        let px_200 = |mm: f64| (mm / MM_PER_INCH * DPI_OK_THRESHOLD).ceil();
        let advice = match role {
            ImageRole::TitlePage
            | ImageRole::DividerPage
            | ImageRole::EndPage
            | ImageRole::AddedPage => format!(
                "full-page artwork prints at {target_w_mm:.0} x {target_h_mm:.0} mm; use a source of at least {:.0}x{:.0} px ({DPI_OK_THRESHOLD}+ DPI recommended)",
                px_200(target_w_mm),
                px_200(target_h_mm),
            ),
            ImageRole::SceneBreak
            | ImageRole::ChapterHeadingOrnament
            | ImageRole::TitlePageOrnament
            | ImageRole::DividerOrnament
            | ImageRole::EndPageOrnament => format!(
                "ornament prints {target_h_mm:.1} mm tall ({DPI_OK_THRESHOLD}+ DPI recommended); lower the ornament height or use a higher-res source"
            ),
            ImageRole::DropCap if node_id.is_none() => format!(
                "initial prints {target_h_mm:.1} mm tall ({DPI_OK_THRESHOLD}+ DPI recommended); use fewer drop-cap lines or a higher-res source"
            ),
            ImageRole::DropCap => format!(
                "initial prints {target_h_mm:.1} mm tall ({DPI_OK_THRESHOLD}+ DPI recommended); use a higher-res source"
            ),
            ImageRole::Illustration => {
                format!("use a higher-res source ({DPI_OK_THRESHOLD}+ DPI recommended)")
            }
        };
        format!("{level} ({dpi} DPI < {threshold}); {advice}")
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
