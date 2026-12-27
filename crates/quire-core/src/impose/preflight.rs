use super::SheetSide;
use super::fold::preflight_sides;
use super::geometry::{
    ImpositionSummary, SourceFit, caliper_creep_mm, effective_creep_mm, imposition_summary,
    orientation_warning,
};
use super::placement::{PlacedPage, PlacementGrid};
use super::{CreepMode, PagePositioning, ScalingMode, SignaturePlan};
use crate::diagnostics::{
    ClipSide, ImpositionShiftField, SignatureMargin, StructuredWarning, WarningDetail,
};
use crate::model::{LayoutSpec, MAX_CREEP_MM, PdfSourceInfo};
use crate::policy::SPINE_THICKNESS_WARNING_MM;
use crate::structure::estimate_spine_thickness_mm;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::geometry::{
    MarkOverhang, PAGE_SIZE_TOLERANCE_PT, PrintMarkVisibility, mark_overhang,
    placed_row_vertical_span,
};
use super::{ImpositionSpec, SewingLayout, SewingMarksMode, SheetCell};

/// A page with a text warning may be repeated, omitted by a page range or
/// printed only on a different pass. Follow the same side and cell iterator
/// as the renderer. Clean books do not need a second traversal.
pub(crate) fn locate_text_warnings(
    warnings: &mut [StructuredWarning],
    spec: &ImpositionSpec,
    plan: &SignaturePlan,
) {
    let mut affected = std::collections::HashMap::new();
    for warning in warnings {
        if let Some(
            WarningDetail::TextOutsideTrim { signatures, .. }
            | WarningDetail::ChapterFolioOverlap { signatures, .. }
            | WarningDetail::AddedPageTextOverflow { signatures, .. },
        ) = &mut warning.detail
            && let Some(page) = warning.page
        {
            signatures.clear();
            affected
                .entry(page)
                .or_insert_with(Vec::new)
                .push(signatures);
        }
    }
    if affected.is_empty() {
        return;
    }
    for side in preflight_sides(plan, spec.format, spec.page_direction) {
        if !spec.duplex_mode.prints_side(side.is_back) {
            continue;
        }
        let sig = side.sig_index + 1;
        for index in side.cells.iter().filter_map(|cell| cell.page) {
            let page = plan.source_page_index(index) + 1;
            if let Some(targets) = affected.get_mut(&page) {
                for signatures in targets {
                    if signatures.last() != Some(&sig) {
                        signatures.push(sig);
                    }
                }
            }
        }
    }
}

/// Marks use the book's reference trim even on odd-sized covers, blank sides
/// and reprints. Judge only the faces included in this print pass.
pub(crate) fn mark_warnings(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    signatures: usize,
    reprint: Option<usize>,
) -> Vec<StructuredWarning> {
    let (w, h) = SourceFit::new(spec, source_page_mm, upright_source).placed_mm();
    let marks = PrintMarkVisibility::for_placed_page(spec, w, h);
    let front = spec.duplex_mode.prints_side(false);
    let mut warnings = Vec::new();
    let sewing_on_back = spec.sewing_marks.mode == SewingMarksMode::SignatureCenter
        && spec.format.layout().centerfold_is_back;
    if spec.duplex_mode.prints_side(sewing_on_back) {
        let layout = SewingLayout::for_sheet(spec, h);
        warnings.extend(SewingLayout::warning(&spec.sewing_marks, layout.as_ref()));
        if let Some(layout) = layout {
            if spec.sewing_marks.stations == 2 && spec.sewing_marks.tape_width_mm > 0.0 {
                warnings.push(StructuredWarning::from(WarningDetail::SewingTapeIgnored));
            }
            if front && spec.collation_marks {
                let hidden = marks.obscured_collation_steps(spec, &layout, signatures, reprint);
                if !hidden.is_empty() {
                    warnings.push(StructuredWarning::from(
                        WarningDetail::CollationMarksObscured { signatures: hidden },
                    ));
                }
            }
        }
    }
    if spec.trim_marks && marks.trim_suppressed {
        warnings.push(StructuredWarning::from(WarningDetail::TrimMarksSuppressed));
    }
    if front
        && spec.spine_bounds_marks
        && (marks.spine_head_suppressed || marks.spine_tail_suppressed)
    {
        warnings.push(StructuredWarning::from(
            WarningDetail::SpineBoundsSuppressed {
                head: marks.spine_head_suppressed,
                tail: marks.spine_tail_suppressed,
            },
        ));
    }
    if front && spec.collation_marks && signatures > marks.collation_capacity {
        warnings.push(StructuredWarning::from(
            WarningDetail::CollationMarksDense {
                signatures,
                threshold: marks.collation_capacity,
            },
        ));
    }

    let [front, back] =
        [false, true].map(|is_back| mark_overhang(spec, is_back, w, h, signatures, reprint));
    let any = |m: &MarkOverhang| m.axes[0] || m.axes[1];
    if let Some(side) = ClipSide::of(any(&front), any(&back)) {
        warnings.push(StructuredWarning::from(WarningDetail::BackMarksClipped {
            side,
            fold: front.fold || back.fold,
            trim: front.trim || back.trim,
            sewing: front.sewing || back.sewing,
            spine_bounds: front.spine_bounds || back.spine_bounds,
            collation: front.collation || back.collation,
            fields: ImpositionShiftField::reducing(spec, front.axes, back.axes),
        }));
    }
    warnings
}

/// Only the compiled text has known facing margins. A stateless schematic
/// may know a nominal trim without knowing the individual PDF page sizes.
#[derive(Clone, Copy)]
pub(crate) struct PageSource<'a> {
    pub nominal: Option<(f64, f64)>,
    pub upright: bool,
    pub margins: Option<(f64, f64)>,
    /// Where a compiled typeset page can print. Without it any part of a page can.
    pub ink: Option<TypesetInk<'a>>,
    pub sizes: &'a [(f64, f64)],
    /// Ascending, one-based page numbers from the typeset document.
    pub blank_pages: &'a [usize],
}

/// What a compile knows about the ink of its pages.
#[derive(Clone, Copy)]
pub(crate) struct TypesetInk<'a> {
    /// Blank strips at the trim's head and foot, outside the running-head and
    /// folio lines, as `(top, bottom)` in mm.
    pub head_foot: (f64, f64),
    /// Ascending, one-based pages whose artwork can print up to the trim.
    pub art_pages: &'a [usize],
}

impl<'a> TypesetInk<'a> {
    pub fn new(layout: &LayoutSpec, art_pages: &'a [usize]) -> Self {
        Self {
            head_foot: crate::typeset::markup::marginal_clearance_mm(layout),
            art_pages,
        }
    }
}

impl<'a> PageSource<'a> {
    pub fn for_pdf(pdf: &'a PdfSourceInfo) -> Self {
        Self {
            nominal: Some((pdf.page_width_mm, pdf.page_height_mm)),
            upright: false,
            margins: None,
            ink: None,
            sizes: &pdf.page_sizes_mm,
            blank_pages: &[],
        }
    }

    /// `art_pages` comes from a compile, which also knows the blank pages.
    pub fn for_manuscript(
        layout: &LayoutSpec,
        blank_pages: &'a [usize],
        art_pages: Option<&'a [usize]>,
    ) -> Self {
        Self {
            nominal: Some((layout.trim_width_mm, layout.trim_height_mm)),
            upright: true,
            margins: Some((layout.margin_inner_mm, layout.margin_outer_mm)),
            ink: art_pages.map(|art| TypesetInk::new(layout, art)),
            sizes: &[],
            blank_pages,
        }
    }
}

/// Checks shared by compile, settings and re-imposition. Resolve the
/// original page numbers before diagnosing any selected range.
pub(crate) fn book_print_warnings(
    total_pages: usize,
    spec: &ImpositionSpec,
    caliper: f64,
    plan: &SignaturePlan,
    source: PageSource<'_>,
) -> Vec<StructuredWarning> {
    book_print_preflight(total_pages, spec, caliper, plan, source).1
}

pub(crate) fn book_print_preflight(
    total_pages: usize,
    spec: &ImpositionSpec,
    caliper: f64,
    plan: &SignaturePlan,
    source: PageSource<'_>,
) -> (ImpositionSummary, Vec<StructuredWarning>) {
    let mut warnings =
        super::imposition_plan_structured_warnings(total_pages, spec, plan, source.blank_pages);
    let (summary, placement, _) = print_preflight(spec, caliper, plan, source);
    warnings.extend(placement);
    (summary, warnings)
}

/// All sheets share the book's trim. A cut marked on one sheet can
/// remove artwork on another, even when reprinting a single signature.
pub(super) struct PrintGuides<'a> {
    pub spec: Cow<'a, ImpositionSpec>,
    pub warning: Option<StructuredWarning>,
}

#[derive(Default)]
struct CutConflicts {
    trim_page: Option<usize>,
    spine_page: Option<usize>,
}

impl CutConflicts {
    fn check(
        &mut self,
        grid: &PlacementGrid<'_>,
        reference: &PrintMarkVisibility,
        height: f64,
        cell: &super::SheetCell,
        placed: &PlacedPage,
        page: usize,
    ) {
        if placed.w <= EDGE_EPSILON || placed.h <= EDGE_EPSILON {
            return;
        }
        // A side's offset moves its marks and page together, on either face.
        // Check them in their common upright frame, after clipping creep to
        // the cell.
        let inset = if cell.col.is_multiple_of(2) {
            placed.x - placed.clip_x
        } else {
            placed.clip_x + grid.cell_w - placed.x - placed.w
        };
        let (bottom, top) = placed_row_vertical_span(grid.spec, cell.row, height);
        // Converting exact half-point differences to millimetres can
        // round either way. Resolve ties at the PDF writer's precision.
        let tolerance = PAGE_SIZE_TOLERANCE_PT / super::MM_TO_PT + EDGE_EPSILON;
        let past_end = placed.y < bottom - tolerance || placed.y + placed.h > top + tolerance;
        if past_end || inset < reference.left_x - tolerance {
            self.trim_page.get_or_insert(page);
        }
        if past_end {
            self.spine_page.get_or_insert(page);
        }
    }

    fn apply<'a>(
        self,
        spec: &'a ImpositionSpec,
        visibility: &PrintMarkVisibility,
    ) -> PrintGuides<'a> {
        let trim = spec.trim_marks && !visibility.trim_suppressed && self.trim_page.is_some();
        let hide_spine = spec.spine_bounds_marks
            && !(visibility.spine_head_suppressed && visibility.spine_tail_suppressed)
            && self.spine_page.is_some();
        // A light table can show the opposite pass. Keep its guides in
        // sync, but report only omissions from the requested print pass.
        let mut effective = Cow::Borrowed(spec);
        if trim || hide_spine {
            let marks = effective.to_mut();
            marks.trim_marks &= !trim;
            marks.spine_bounds_marks &= !hide_spine;
        }
        let spine = hide_spine && spec.duplex_mode.prints_side(false);
        let page = if spine {
            self.spine_page
        } else {
            self.trim_page.filter(|_| trim)
        };
        let warning =
            page.map(|page| StructuredWarning::mixed_size_marks_suppressed(page, trim, spine));
        PrintGuides {
            spec: effective,
            warning,
        }
    }
}

/// The PDF writer checks the cut once per job. The preview and settings
/// also collect placement warnings during the same traversal.
pub(super) fn print_guides<'a>(
    spec: &'a ImpositionSpec,
    caliper: f64,
    plan: &SignaturePlan,
    source: PageSource<'_>,
    mut checks: Option<&mut PlacementChecks>,
) -> PrintGuides<'a> {
    let (w, h) = SourceFit::new(spec, source.nominal, source.upright).placed_mm();
    let reference = PrintMarkVisibility::for_placed_page(spec, w, h);
    let check_trim = !source.sizes.is_empty() && (spec.trim_marks || spec.spine_bounds_marks);
    let mut conflicts = CutConflicts::default();
    if check_trim || (checks.is_some() && (source.nominal.is_some() || source.margins.is_some())) {
        let max_sheets = plan.sheets_per_sig.iter().copied().max().unwrap_or(1);
        let grid = PlacementGrid::new(spec, caliper, max_sheets);
        let uniform = source.sizes.is_empty()
            && spec.side_offset_mm(false) == (0.0, 0.0)
            && spec.side_offset_mm(true) == (0.0, 0.0)
            && effective_creep_mm(spec, caliper, max_sheets) == 0.0
            && (plan.source_page_indices.is_none() || source.margins.is_none());
        'sides: for side in preflight_sides(plan, spec.format, spec.page_direction) {
            // Fronts and backs can be printed in separate passes. The cut
            // always goes through both, even when the other pass is blank.
            let printed = spec.duplex_mode.prints_side(side.is_back);
            if !printed && !check_trim {
                continue;
            }
            for cell in &side.cells {
                let Some(index) = cell.page else { continue };
                let src = plan.source_page_index(index);
                let size = source.sizes.get(src).copied().or(source.nominal);
                let placed = grid.place(cell, side.sheet_in_sig, size, source.upright);
                if printed && let Some(checks) = checks.as_deref_mut() {
                    checks.observe(spec, &side, cell, index, src, &placed, &source);
                    // A narrow fold needs the other affected signatures. Scale
                    // and orientation ties go to the first printed source page.
                    if uniform
                        && checks.narrow.is_empty()
                        && src == 0
                        && source.blank_pages.binary_search(&(src + 1)).is_err()
                    {
                        break 'sides;
                    }
                }
                if check_trim {
                    conflicts.check(&grid, &reference, h, cell, &placed, src + 1);
                }
            }
        }
    }
    conflicts.apply(spec, &reference)
}

pub(super) fn print_preflight<'a>(
    spec: &'a ImpositionSpec,
    caliper: f64,
    plan: &SignaturePlan,
    source: PageSource<'_>,
) -> (
    ImpositionSummary,
    Vec<StructuredWarning>,
    Cow<'a, ImpositionSpec>,
) {
    let max_sheets = plan.sheets_per_sig.iter().copied().max().unwrap_or(1);
    let mut checks = PlacementChecks::new(plan, caliper, source);
    let guides = print_guides(spec, caliper, plan, source, Some(&mut checks));
    let mut warnings = Vec::new();
    let mut summary = imposition_summary(
        spec,
        source.nominal,
        source.upright,
        caliper,
        max_sheets,
        plan.sheets_per_sig.len(),
    );
    // Placement saw every printed page size; the PDF prints at the smallest of their scales.
    if let Some(reduced) = &checks.scale {
        summary.page_scale = reduced.fit.scale;
    }
    if plan.logical_pages == 0 {
        // A schematic with no book still has a proposed trim.
        warnings.extend(super::sheet_orientation_mismatch_structured_warning(
            spec,
            source.nominal,
            source.upright,
        ));
    } else {
        warnings.extend(checks.orientation_warning(spec));
        if !source.upright {
            summary.source_turn_suggestion = checks
                .turn_fit()
                .and_then(|(page, turned)| page.fit.turn_suggestion(spec, turned));
        }
    }
    warnings.extend(spec.calibration_turned_from().map(|calibrated_portrait| {
        StructuredWarning::from(WarningDetail::CalibrationSheetTurned {
            calibrated_portrait,
        })
    }));
    warnings.extend(guides.warning);
    warnings.extend(mark_warnings(
        &guides.spec,
        source.nominal,
        source.upright,
        plan.sheets_per_sig.len(),
        None,
    ));
    warnings.extend(checks.warnings(spec));
    if !source.upright {
        warnings.extend(checks.scaling_warning(spec, false));
    }
    warnings.extend(creep_limit_warning(spec, caliper, max_sheets));
    (summary, warnings, guides.spec)
}

pub(super) fn creep_limit_warning(
    spec: &ImpositionSpec,
    caliper: f64,
    max_sheets: usize,
) -> Option<StructuredWarning> {
    if spec.creep_mode != CreepMode::Auto {
        return None;
    }
    let required = caliper_creep_mm(caliper, max_sheets, spec.format);
    (required > MAX_CREEP_MM + EDGE_EPSILON)
        .then(|| StructuredWarning::creep_limited(required, MAX_CREEP_MM))
}

pub(crate) fn recommended_gutter_mm(spine_mm: f64) -> f64 {
    (spine_mm * 0.35 + 4.0).max(8.0)
}

// Only typeset pages have a known gutter. With an imported PDF the
// fold can remove artwork even when the clipped strip is narrow.
const GUTTER_RESERVE_MM: f64 = 2.0;
// Endpoints within one thousandth of a PDF point are indistinguishable at
// the precision used for the content stream and media box.
const EDGE_EPSILON: f64 = 0.001 / super::MM_TO_PT;

/// The part of a placed page that can hold ink, clipped to its cell, as
/// `[x0, y0, x1, y1]` in the side's upright frame. A compiled typeset page
/// keeps its text, running head and folio inside the side margins and the
/// blank head and foot strips. A page with edge artwork or from an imported
/// PDF can print to its edge.
fn ink_box(
    placed: &PlacedPage,
    cell: &SheetCell,
    page: usize,
    margins: Option<(f64, f64)>,
    ink: Option<TypesetInk<'_>>,
) -> Option<[f64; 4]> {
    let s = placed.fit.scale;
    let (mut x0, mut x1) = (placed.page_x, placed.page_x + placed.page_w);
    let (mut y0, mut y1) = (placed.page_y, placed.page_y + placed.page_h);
    if let (Some((fold, open)), Some(ink)) = (margins, ink)
        && ink.art_pages.binary_search(&page).is_err()
    {
        // An even column meets its fold with its right edge, whatever the row's turn.
        let (left, right) = if cell.col.is_multiple_of(2) {
            (open, fold)
        } else {
            (fold, open)
        };
        x0 += left * s;
        x1 -= right * s;
        let (top, bottom) = ink.head_foot;
        let (low, high) = if cell.rotate_180 {
            (top, bottom)
        } else {
            (bottom, top)
        };
        y0 += low * s;
        y1 -= high * s;
    }
    let ink = [
        x0.max(placed.x),
        y0.max(placed.y),
        x1.min(placed.x + placed.w),
        y1.min(placed.y + placed.h),
    ];
    (ink[0] < ink[2] && ink[1] < ink[3]).then_some(ink)
}

/// One representative page per risk, even for very long books. A page that
/// disappears completely always takes priority over a partly cropped one.
#[derive(Default)]
pub(super) struct PlacementChecks {
    spine: Option<PrintedSpine>,
    narrow: BTreeMap<usize, SignatureMargin>,
    edge: Option<EdgeClip>,
    gutter: Option<GutterClip>,
    sizes: crate::pdf::PageSizeRange,
    scale: Option<Reduction>,
    turned_scale: Option<f64>,
    turn_shrinks_page: bool,
    swapped: Option<usize>,
    edge_hidden: BTreeSet<usize>,
    gutter_hidden: BTreeSet<usize>,
}

struct PrintedSpine {
    mm: f64,
    is_pdf: bool,
}

struct EdgeClip {
    page: usize,
    /// The axes `[horizontal, vertical]` each face is clipped on.
    front: [bool; 2],
    back: [bool; 2],
    hidden: bool,
    /// Without known ink the whole page box was checked; see `WarningDetail::BackPageClipped`.
    ink_unknown: bool,
}

struct GutterClip {
    page: usize,
    creep: f64,
    margin: Option<f64>,
    lost: f64,
    hidden: bool,
}

struct Reduction {
    page: usize,
    fit: SourceFit,
}

impl PlacementChecks {
    pub fn new(plan: &SignaturePlan, caliper: f64, source: PageSource<'_>) -> Self {
        // A reprinted signature goes back into the same text block.
        let spine = (plan.logical_pages > 0 && source.nominal.is_some()).then(|| PrintedSpine {
            mm: estimate_spine_thickness_mm(plan.padded_pages, caliper),
            is_pdf: source.margins.is_none(),
        });
        Self {
            spine,
            ..Self::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &mut self,
        spec: &ImpositionSpec,
        side: &SheetSide,
        cell: &SheetCell,
        index: usize,
        src: usize,
        placed: &PlacedPage,
        source: &PageSource<'_>,
    ) {
        let page = src + 1;
        if let (Some(&size), Some(reference)) = (source.sizes.get(src), source.nominal) {
            self.sizes.observe(page, size, reference);
        }
        let fit = placed.fit;
        let turned = fit.turned_scale(spec);
        self.turned_scale = Some(self.turned_scale.map_or(turned, |old| old.min(turned)));
        self.turn_shrinks_page |= turned < fit.scale;
        if self
            .scale
            .as_ref()
            .is_none_or(|s| (fit.scale, page) < (s.fit.scale, s.page))
        {
            self.scale = Some(Reduction { page, fit });
        }
        // A blank verso still occupies a slot at the book's print scale,
        // but has no ink to clip and no facing margin to exchange.
        if source.blank_pages.binary_search(&page).is_ok() {
            return;
        }
        // Front flyleaves and leading blanks come in pairs. A range that
        // exchanges recto and verso puts the outside edge against the fold.
        let uses_outer = index % 2 != src % 2;
        // `(fold side, open side)` of this page as printed.
        let margins = source.margins.map(|(inner, outer)| {
            if uses_outer {
                if inner != outer {
                    self.swapped = Some(self.swapped.map_or(page, |old| old.min(page)));
                }
                (outer, inner)
            } else {
                (inner, outer)
            }
        });
        let facing_margin = margins.map(|(fold, _)| fold);
        let signature = side.sig_index + 1;
        let remaining = self.check_gutter(spec, signature, page, placed, facing_margin);
        if let (Some(spine), Some(inner)) = (&self.spine, remaining)
            && inner + EDGE_EPSILON < recommended_gutter_mm(spine.mm)
        {
            // Manual duplex may visit the same pages in reverse order.
            let candidate = SignatureMargin {
                signature,
                page,
                inner_mm: inner,
                uses_outer,
            };
            let worst = self.narrow.entry(signature).or_insert(candidate);
            if (inner, page, uses_outer) < (worst.inner_mm, worst.page, worst.uses_outer) {
                *worst = candidate;
            }
        }
        if placed.w > EDGE_EPSILON && placed.h > EDGE_EPSILON {
            let ink = ink_box(placed, cell, page, margins, source.ink);
            let ink_unknown = source.ink.is_none();
            self.check_edge(
                spec,
                side.is_back,
                signature,
                page,
                placed,
                ink,
                ink_unknown,
            );
        }
    }

    fn check_gutter(
        &mut self,
        spec: &ImpositionSpec,
        signature: usize,
        page: usize,
        placed: &PlacedPage,
        facing_margin: Option<f64>,
    ) -> Option<f64> {
        let creep = placed.creep_dx.abs();
        // Only the source margin scales. A centred page retains the gap
        // beside the fold after trimming. Registration moves the ink and
        // fold guides together. Keep the signed distance even past the fold.
        let gap = match spec.page_positioning {
            PagePositioning::SpineAligned => 0.0,
            PagePositioning::Centered => (spec.cell_available_mm().0 - placed.page_w) * 0.5,
        };
        let margin = facing_margin.map(|m| m * placed.fit.scale + gap);
        if creep > 0.0 {
            let lost = (creep - gap).min(placed.page_w).max(0.0);
            let hidden = placed.w <= EDGE_EPSILON;
            if hidden {
                self.gutter_hidden.insert(signature);
            }
            let unsafe_gutter = match margin {
                Some(m) => creep + GUTTER_RESERVE_MM >= m - EDGE_EPSILON,
                None => lost > EDGE_EPSILON,
            };
            if (hidden || unsafe_gutter)
                && self.gutter.as_ref().is_none_or(|old| {
                    let loss = margin.map_or(lost, |m| creep - m);
                    let old_loss = old.margin.map_or(old.lost, |m| old.creep - m);
                    (hidden, loss, std::cmp::Reverse(page))
                        > (old.hidden, old_loss, std::cmp::Reverse(old.page))
                })
            {
                self.gutter = Some(GutterClip {
                    page,
                    creep,
                    margin,
                    lost,
                    hidden,
                });
            }
        }
        margin.map(|m| m - creep)
    }

    #[allow(clippy::too_many_arguments)]
    fn check_edge(
        &mut self,
        spec: &ImpositionSpec,
        is_back: bool,
        signature: usize,
        page: usize,
        placed: &PlacedPage,
        ink: Option<[f64; 4]>,
        ink_unknown: bool,
    ) {
        let (dx, dy) = spec.side_offset_mm(is_back);
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        // Each side moves in its upright frame. The optional 180° turn of a
        // back preserves these overhangs, only exchanging the affected edges.
        let (w, h) = (spec.sheet_width_mm, spec.sheet_height_mm);
        let crosses = |[x0, y0, x1, y1]: [f64; 4]| {
            (
                x0 + dx < -EDGE_EPSILON || x1 + dx > w + EDGE_EPSILON,
                y0 + dy < -EDGE_EPSILON || y1 + dy > h + EDGE_EPSILON,
            )
        };
        let page_box = [placed.x, placed.y, placed.x + placed.w, placed.y + placed.h];
        let hidden = page_box[2] + dx <= EDGE_EPSILON
            || page_box[0] + dx >= w - EDGE_EPSILON
            || page_box[3] + dy <= EDGE_EPSILON
            || page_box[1] + dy >= h - EDGE_EPSILON;
        let (horizontal, vertical) = match (hidden, ink) {
            (true, _) => crosses(page_box),
            (false, Some(ink)) => crosses(ink),
            (false, None) => return,
        };
        if !(horizontal || vertical) {
            return;
        }
        if hidden {
            self.edge_hidden.insert(signature);
        }
        let clip = self.edge.get_or_insert(EdgeClip {
            page,
            front: [false; 2],
            back: [false; 2],
            hidden,
            ink_unknown,
        });
        let axes = if is_back {
            &mut clip.back
        } else {
            &mut clip.front
        };
        axes[0] |= horizontal;
        axes[1] |= vertical;
        if (hidden && !clip.hidden) || (hidden == clip.hidden && page < clip.page) {
            clip.page = page;
            clip.hidden = hidden;
        }
    }

    // One turn changes every printed page. Offer it only if none shrinks,
    // and quote the weakest fit after turning, which may be a different page.
    fn turn_fit(&self) -> Option<(&Reduction, f64)> {
        if self.turn_shrinks_page {
            return None;
        }
        Some((self.scale.as_ref()?, self.turned_scale?))
    }

    pub fn orientation_warning(&self, spec: &ImpositionSpec) -> Option<StructuredWarning> {
        let (page, turned) = self.turn_fit()?;
        orientation_warning(spec, page.fit, turned).map(|w| w.on_page(Some(page.page)))
    }

    pub fn scale(&self) -> f64 {
        self.scale.as_ref().map_or(1.0, |s| s.fit.scale)
    }

    pub fn has_hidden_pages(&self) -> bool {
        !self.edge_hidden.is_empty() || !self.gutter_hidden.is_empty()
    }

    pub fn warnings(&self, spec: &ImpositionSpec) -> Vec<StructuredWarning> {
        let mut warnings = Vec::new();
        warnings.extend(self.sizes.warning());
        if let Some(e) = &self.edge
            && let Some(side) = ClipSide::of(e.front != [false; 2], e.back != [false; 2])
        {
            warnings.push(
                StructuredWarning::from(WarningDetail::BackPageClipped {
                    side,
                    horizontal: e.front[0] || e.back[0],
                    vertical: e.front[1] || e.back[1],
                    hidden_signatures: self.edge_hidden.iter().copied().collect(),
                    fields: ImpositionShiftField::reducing(spec, e.front, e.back),
                    ink_unknown: e.ink_unknown,
                })
                .on_page(Some(e.page)),
            );
        }
        if let Some(g) = &self.gutter {
            let warning = match g.margin {
                Some(m) if !g.hidden => StructuredWarning::creep_excessive(g.creep, m),
                _ => StructuredWarning::creep_clips_page(
                    g.lost,
                    self.gutter_hidden.iter().copied().collect(),
                ),
            };
            warnings.push(warning.on_page(Some(g.page)));
        }
        if let Some(spine) = &self.spine {
            if spine.mm > SPINE_THICKNESS_WARNING_MM {
                warnings.push(StructuredWarning::from(WarningDetail::PrintedSpineThick {
                    spine_mm: spine.mm,
                    limit_mm: SPINE_THICKNESS_WARNING_MM,
                    is_pdf: spine.is_pdf,
                }));
            }
            if let Some(worst) = self
                .narrow
                .values()
                .min_by(|a, b| a.inner_mm.total_cmp(&b.inner_mm).then(a.page.cmp(&b.page)))
            {
                warnings.push(
                    StructuredWarning::printed_gutter_narrow(
                        worst.inner_mm,
                        spine.mm,
                        recommended_gutter_mm(spine.mm),
                        self.narrow.values().copied(),
                    )
                    .on_page(Some(worst.page)),
                );
            }
        }
        if let Some(page) = self.swapped {
            warnings
                .push(StructuredWarning::from(WarningDetail::PageSidesSwapped).on_page(Some(page)));
        }
        warnings
    }

    pub fn scaling_warning(
        &self,
        spec: &ImpositionSpec,
        exported: bool,
    ) -> Option<StructuredWarning> {
        let reduced = self.scale.as_ref()?;
        if spec.scaling_mode != ScalingMode::Original || reduced.fit.scale >= 0.999 {
            return None;
        }
        let (page_w, page_h) = reduced.fit.source_mm;
        let (cell_w, cell_h) = spec.cell_available_mm();
        let (subject, scale_percent) = if exported {
            ("source pages", Some(reduced.fit.scale * 100.0))
        } else {
            ("PDF page size", None)
        };
        let warning = StructuredWarning::pages_scaled_down(
            subject,
            [page_w, page_h],
            [cell_w, cell_h],
            spec.format,
            scale_percent,
        );
        Some(warning.on_page(Some(reduced.page)))
    }
}
