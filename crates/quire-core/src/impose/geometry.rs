use serde::{Deserialize, Serialize};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::model::bounds::{BOUNDS, PREVIEW_CALIPER_MAX_MM, PREVIEW_CALIPER_MIN_MM};
use crate::model::{
    CreepMode, DEFAULT_PAPER_CALIPER_MM, ImpositionFormat, ImpositionSpec, MAX_CREEP_MM,
    MAX_PREVIEW_LOGICAL_PAGES, MAX_SEWING_STATIONS, PagePositioning, ScalingMode, SewingMarksMode,
    SignaturePlan, SourceRotation, TRIM_MIN_MARGIN_MM,
};

use super::fold::{CellPages, bifolium_creeps, bifolium_index, creep_step, primary_spine_fold_x};
use super::plan::{
    imposition_plan_structured_warnings, plan_signatures_for_document, plan_signatures_for_spec,
};
use super::{MM_TO_PT, PageSource, SewingLayout};

// PDF generators round nominally equal boxes differently. Use the same
// half-point tolerance for 1:1 placement and for the common cut lines.
pub(super) const PAGE_SIZE_TOLERANCE_PT: f64 = 0.5;

pub(super) fn compute_placement_scale(
    src_w: f64,
    src_h: f64,
    avail_w: f64,
    avail_h: f64,
    mode: ScalingMode,
) -> f64 {
    match mode {
        ScalingMode::Original => {
            if src_w <= avail_w + PAGE_SIZE_TOLERANCE_PT
                && src_h <= avail_h + PAGE_SIZE_TOLERANCE_PT
            {
                1.0
            } else {
                (avail_w / src_w).min(avail_h / src_h)
            }
        }
        ScalingMode::Fit => (avail_w / src_w).min(avail_h / src_h),
    }
}

/// Computes the unclamped bottom-left `(px0, py0)` placement origin for one cell.
/// Unit-agnostic (points or millimetres as long as every length shares the same unit) and shared
/// identically by PDF page placement and `compute_sheet_geometry` so preview and PDF cannot drift.
#[allow(clippy::too_many_arguments)]
pub(super) fn cell_origin(
    spec: &ImpositionSpec,
    col: usize,
    row: usize,
    rows: usize,
    cell_w: f64,
    cell_h: f64,
    avail_w: f64,
    avail_h: f64,
    margin: f64,
    placed_w: f64,
    placed_h: f64,
    creep: f64,
) -> (f64, f64) {
    let pair = col / 2;
    let pair_fold_x = (2 * pair + 1) as f64 * cell_w;
    let is_left_of_spine = col.is_multiple_of(2);
    let safe_x0 = if is_left_of_spine {
        pair_fold_x - avail_w
    } else {
        pair_fold_x
    };
    let px0 = match spec.page_positioning {
        PagePositioning::SpineAligned => {
            if is_left_of_spine {
                pair_fold_x - placed_w + creep
            } else {
                pair_fold_x - creep
            }
        }
        PagePositioning::Centered => {
            let base = safe_x0 + (avail_w - placed_w) * 0.5;
            if is_left_of_spine {
                base + creep
            } else {
                base - creep
            }
        }
    };
    let py0 = if rows == 1 {
        margin + (avail_h - placed_h) * 0.5
    } else if spec.page_positioning == PagePositioning::Centered {
        // Mirror across every head fold (even rows upright, odd rows upside-down) so all 2 or 4
        // rows register head-to-head and foot-to-foot with zero vertical offset when folded.
        let safe_y0 = if row.is_multiple_of(2) {
            row as f64 * cell_h + margin
        } else {
            row as f64 * cell_h
        };
        safe_y0 + (avail_h - placed_h) * 0.5
    } else {
        let pair_mid_y = (2 * (row / 2) + 1) as f64 * cell_h;
        if row.is_multiple_of(2) {
            pair_mid_y - placed_h
        } else {
            pair_mid_y
        }
    };
    (px0, py0)
}

/// Vertical extent of the trimmed page in a row, clipped to the physical sheet (mm).
pub(super) fn placed_row_vertical_span(
    spec: &ImpositionSpec,
    row: usize,
    placed_h: f64,
) -> (f64, f64) {
    let rows = spec.format.layout().rows;
    let sheet_h = spec.sheet_height_mm;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (_, avail_h) = spec.cell_available_mm();
    let (_, raw_bot) = cell_origin(
        spec, 0, row, rows, 0.0, cell_h, 0.0, avail_h, margin, 0.0, placed_h, 0.0,
    );
    let bot = raw_bot.max(0.0);
    let top = (raw_bot + placed_h).min(sheet_h);
    (bot, top)
}

/// Vector stroke segment in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarkLine {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Stroke width in PDF points.
    pub width_pt: f64,
    /// Whether the PDF applies `mark_line_style` dashing to this stroke.
    pub styled: bool,
}

/// Filled rectangle in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarkBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Complete vector print-mark geometry for one sheet side, shared identically by the PDF imposer
/// and the Studio sheet preview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SheetMarksGeometry {
    pub fold: Vec<MarkLine>,
    pub trim: Vec<MarkLine>,
    pub spine_bounds: Vec<MarkLine>,
    pub collation: Vec<MarkBox>,
    pub sewing_lines: Vec<MarkLine>,
    pub sewing_dots: Vec<MarkBox>,
}

/// One placed cell on an imposed sheet side in millimetres (PDF bottom-left origin).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PlacedCellGeometry {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    /// `source_rotation` turn of this page (`-1` = 90° CCW, `0` = upright, `1` = 90° CW).
    #[cfg_attr(feature = "ts-rs", ts(type = "-1 | 0 | 1"))]
    pub quarter_turn: i8,
    /// 1-based page number within the signature.
    pub label: usize,
    /// Placed page rectangle, already clipped to its cell.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Unclipped left edge (mm) of the placed page, creep included. `x` is this value clipped to
    /// the cell, which hides the creep of pages that start at their spine fold.
    pub page_x: f64,
    /// Unclipped width (mm) of the placed page. `w` is this value clipped to the cell, so a page
    /// that creeps across its spine fold has `w < page_w`.
    pub page_w: f64,
    /// Signed horizontal creep shift (mm) included in `page_x`: positive moves the page right.
    /// Its magnitude is this page's creep toward its spine fold.
    pub creep_dx_mm: f64,
    /// Nesting index of this page's bifolium in its signature (`0` = outermost). It indexes
    /// `ImpositionPreviewResult::bifolium_creep_mm`.
    pub bifolium: usize,
    // One-based after range selection. Blank and schematic slots have no source.
    pub source_page: Option<usize>,
}

/// Full sheet-side geometry returned to the Studio preview (exact mirror of what `impose_pdf` draws).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SheetGeometry {
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub cols: usize,
    pub rows: usize,
    pub margin: f64,
    pub cells: Vec<PlacedCellGeometry>,
    /// Whole side is turned 180° in the PDF (`back_needs_180_rotation`).
    pub rotate_180: bool,
    /// Side translation in its upright frame, from `ImpositionSpec::side_offset_mm`.
    pub off_x: f64,
    pub off_y: f64,
    pub vertical_folds: Vec<f64>,
    pub horizontal_folds: Vec<f64>,
    pub marks: SheetMarksGeometry,
}

/// One page of the other side of a sheet as seen through the paper from the front face, at
/// perfect registration, in the front face's sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ThroughCellGeometry {
    /// 1-based page number within the signature.
    pub label: usize,
    /// The page is printed head-to-head (turned 180°) in its own side's upright frame.
    pub rotate_180: bool,
    /// Quarter turn of the page as seen through the paper: the back cell's `quarter_turn`,
    /// negated, because the mirror reverses the sense of rotation.
    #[cfg_attr(feature = "ts-rs", ts(type = "-1 | 0 | 1"))]
    pub quarter_turn: i8,
    /// Placed page rectangle, already clipped to its cell and mirrored left to right.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    // One-based, unchanged by the through-paper mirror.
    pub source_page: Option<usize>,
}

/// A sheet held to the light: its front face and the other side's pages seen through the paper.
///
/// The back is always a left-to-right mirror of the back's upright frame, for both flip edges.
/// `render.rs` draws back content in that upright frame, then applies the side matrix: a plain
/// translation by the back's `(off_x, off_y)` (`side_offset_mm(true)`), or, when
/// `back_needs_180_rotation`, `[-1 0 0 -1 W-off_x H-off_y]`. The printer then turns the sheet over
/// its flip axis. With no 180° turn that axis is vertical (a book turn), so a PDF point `(X, Y)` lies
/// behind front point `(W - X, Y)`: back point `(x, y)` shows at `(W - x - off_x, y + off_y)`. With
/// the 180° turn the axis is horizontal (a calendar turn), so `(X, Y)` lies behind `(X, H - Y)`, and
/// back point `(x, y)` reaches `(W - x - off_x, H - (H - y - off_y)) = (W - x - off_x, y + off_y)`.
/// Both cases give the same map, so a back page moves `-1` mm right and `+1` mm up in this view
/// per mm of its translation. The front moves by its own `off_x`, `off_y`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct LightTableGeometry {
    /// Front face of the sheet.
    pub front: SheetGeometry,
    /// The other side's pages with neither side translated.
    pub back: Vec<ThroughCellGeometry>,
    /// The back's translation in its upright frame (`side_offset_mm(true)`).
    pub back_off_x: f64,
    pub back_off_y: f64,
    /// Millimetres a back page moves right in this view per mm of `back_off_x`.
    pub shift_per_offset_x: f64,
    /// Millimetres a back page moves up in this view per mm of `back_off_y`.
    pub shift_per_offset_y: f64,
}

/// Offset map derived on `LightTableGeometry`; `light_table_back_matches_the_exported_pdf` in
/// `tests/imposition_and_calibration.rs` proves it against the exported PDF.
const LIGHT_TABLE_SHIFT_PER_OFFSET_X: f64 = -1.0;
const LIGHT_TABLE_SHIFT_PER_OFFSET_Y: f64 = 1.0;

fn light_table_geometry(front: SheetGeometry, back: &SheetGeometry) -> LightTableGeometry {
    let (sheet_w, back_off_x, back_off_y) = (back.sheet_w, back.off_x, back.off_y);
    let back = back
        .cells
        .iter()
        .map(|c| ThroughCellGeometry {
            label: c.label,
            rotate_180: c.rotate_180,
            quarter_turn: -c.quarter_turn,
            x: sheet_w - (c.x + c.w),
            y: c.y,
            w: c.w,
            h: c.h,
            source_page: c.source_page,
        })
        .collect();
    LightTableGeometry {
        front,
        back,
        back_off_x,
        back_off_y,
        shift_per_offset_x: LIGHT_TABLE_SHIFT_PER_OFFSET_X,
        shift_per_offset_y: LIGHT_TABLE_SHIFT_PER_OFFSET_Y,
    }
}

/// Suggested 90° turn for an imported PDF whose pages lie cross-grain against the sheet cell.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SourceTurnSuggestion {
    pub scale: f64,
    pub turned_scale: f64,
}

/// Positions of the collation bars before sewing cutouts. Measure the first
/// centre from the tail of the trimmed spine, then step towards the tail.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CollationLayout {
    pub spine_height_mm: f64,
    pub first_centre_mm: f64,
    pub step_mm: f64,
    pub bar_height_mm: f64,
}

/// Lightweight engine-computed imposition metrics embedded in `VolumeSettingsView` and
/// `ImpositionPreviewResult` so UI controls never duplicate Rust geometry or bindery math.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionSummary {
    pub pages_per_sheet: usize,
    pub spine_fold_layers: usize,
    pub max_sewing_stations: usize,
    pub back_needs_180: bool,
    pub centerfold_is_back: bool,
    pub vertical_fold_fracs: Vec<f64>,
    pub horizontal_fold_fracs: Vec<f64>,
    /// True when placed pages leave less than `trim_min_margin_mm` to the sheet edge, so corner
    /// trim marks would be omitted if `trim_marks` is enabled.
    pub trim_suppressed: bool,
    pub trim_clearance_mm: f64,
    pub trim_min_margin_mm: f64,
    /// True when neither head/tail spine tick has room to print (both trim edges lie within
    /// `SPINE_TICK_DEAD_ZONE_MM` of the sheet edge), so `spine_bounds_marks` prints nothing.
    pub spine_bounds_suppressed: bool,
    pub suggested_creep_mm: f64,
    /// Total creep (mm) the imposer applies to the innermost bifolium of the largest signature:
    /// `creep_mm` in `manual` mode, the caliper-derived total in `auto` mode.
    pub effective_creep_mm: f64,
    /// Shift (mm) between two adjacent bifolia at `effective_creep_mm`.
    pub creep_step_mm: f64,
    /// Scale the imposer applies to the book's pages on this sheet and fold, as the PDF prints
    /// them: `1.0` when they keep their own size. With mixed page sizes, the page that shrinks most.
    pub page_scale: f64,
    /// Room for one page in its cell on this sheet and fold (`ImpositionSpec::cell_available_mm`):
    /// a page up to this size keeps its own size in Original scaling.
    pub page_room_width_mm: f64,
    pub page_room_height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_turn_suggestion: Option<SourceTurnSuggestion>,
    // Absent when sewing marks are off or the requested holes cannot be printed distinctly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub sewing_layout: Option<SewingLayout>,
    // Absent when collation marks are off or there is no signature plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub collation_layout: Option<CollationLayout>,
}

// A relative selection follows changes to the plan without guessing an index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PreviewSheetTarget {
    Innermost,
    InnermostOfLargest,
}

/// Stateless query describing which sheet side and book context to preview. Nothing stores it,
/// so it rejects unknown keys: a renamed field fails loudly instead of being ignored.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields = nullable))]
#[serde(deny_unknown_fields)]
pub struct ImpositionPreviewQuery {
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub is_back: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub sheet_in_sig: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub sig_index: Option<usize>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 100_000)))]
    pub logical_pages: Option<usize>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 5000.0)))]
    pub source_page_w_mm: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 5000.0)))]
    pub source_page_h_mm: Option<f64>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub upright_source: bool,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = PREVIEW_CALIPER_MIN_MM, max = PREVIEW_CALIPER_MAX_MM)))]
    pub caliper_mm: Option<f64>,
    /// Inner (gutter) margin of the typeset page. When set, the result reports `creep_excessive`
    /// against it. Leave unset for imported PDFs, whose margins are unknown.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0)))]
    pub margin_inner_mm: Option<f64>,
    /// Adds `light_table` to the result: the queried sheet's front face with the other side seen
    /// through the paper.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_light_table: bool,
    // The outer edge faces the fold when a range exchanges recto and verso.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0)))]
    pub margin_outer_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_target: Option<PreviewSheetTarget>,
}

impl ImpositionPreviewQuery {
    // An omitted index defaults to zero. An explicit one must be honored, even if it is zero.
    fn resolve_sheet(&self, sizes: &[usize], largest: usize) -> Result<(usize, usize), String> {
        let signature = match (self.sheet_target, self.sig_index) {
            (Some(PreviewSheetTarget::InnermostOfLargest), Some(_)) => {
                return Err("innermost_of_largest cannot specify a signature index".into());
            }
            (Some(PreviewSheetTarget::InnermostOfLargest), None) => largest,
            (_, index) => index.unwrap_or(0),
        };
        let Some(&sheets) = sizes.get(signature) else {
            return Err(format!(
                "signature index {signature} is out of range ({} signatures, zero-based)",
                sizes.len()
            ));
        };
        let sheet = match (self.sheet_target, self.sheet_in_sig) {
            (Some(_), Some(_)) => {
                return Err("a relative sheet target cannot specify a sheet index".into());
            }
            (Some(_), None) => sheets - 1,
            (None, index) => index.unwrap_or(0),
        };
        if sheet >= sheets {
            return Err(format!(
                "sheet index {sheet} is out of range for signature index {signature} ({sheets} sheets, zero-based)"
            ));
        }
        Ok((signature, sheet))
    }
}

/// Single-source-of-truth imposition preview payload returned by Rust to the Studio UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionPreviewResult {
    pub sheet: SheetGeometry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub light_table: Option<LightTableGeometry>,
    pub plan: SignaturePlan,
    /// Creep shift (mm) of every bifolium of the largest signature, outermost first. A placed
    /// cell's `bifolium` indexes it.
    pub bifolium_creep_mm: Vec<f64>,
    pub summary: ImpositionSummary,
    /// Warnings for the previewed spec that the query gave enough context to judge.
    pub structured_warnings: Vec<StructuredWarning>,
    // Zero-based position actually drawn, including for a relative selection.
    pub sig_index: usize,
    pub sheet_index: usize,
}

/// Creep (mm) that aligns the fore-edges of the largest signature: the innermost bifolium
/// wraps `max_sheets_in_sig * spine_fold_layers - 1` outer layers of paper, pushing out by
/// roughly one leaf caliper per wrapped layer. Keep the uncapped value for preflight.
pub(super) fn caliper_creep_mm(
    caliper_mm: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let total_bifolia = max_sheets_in_sig * format.spine_fold_layers();
    if total_bifolia <= 1 || !caliper_mm.is_finite() || caliper_mm <= 0.0 {
        return 0.0;
    }
    caliper_mm * (total_bifolia - 1) as f64
}

/// `caliper_creep_mm` rounded to 0.05 mm, offered as a starting value for manual `creep_mm`.
pub fn suggested_creep_mm(
    caliper_mm: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    (caliper_creep_mm(caliper_mm, max_sheets_in_sig, format).min(MAX_CREEP_MM) * 20.0).round()
        / 20.0
}

/// Total creep (mm) the imposer applies for `spec` on a plan whose largest signature has
/// `max_sheets_in_sig` sheets. The PDF imposer, the sheet preview, the summary and the
/// `creep_excessive` warning all read this value.
pub fn effective_creep_mm(spec: &ImpositionSpec, caliper_mm: f64, max_sheets_in_sig: usize) -> f64 {
    if max_sheets_in_sig * spec.format.spine_fold_layers() <= 1 {
        return 0.0;
    }
    match spec.creep_mode {
        CreepMode::Manual => spec.creep_mm,
        CreepMode::Auto => {
            caliper_creep_mm(caliper_mm, max_sheets_in_sig, spec.format).min(MAX_CREEP_MM)
        }
    }
}

/// Quarto and Sextodecimo have square grids. Swapping the sheet axes
/// changes the fit exactly as a quarter turn of every placed page would.
pub(super) fn orientation_warning(
    spec: &ImpositionSpec,
    fit: SourceFit,
    turned_scale: f64,
) -> Option<StructuredWarning> {
    let (page_w, page_h) = fit.source_mm;
    if !matches!(
        spec.format,
        ImpositionFormat::Quarto | ImpositionFormat::Sextodecimo
    ) || spec.sheet_width_mm <= spec.sheet_height_mm + 0.5
        || page_h <= page_w + 0.5
        || fit.scale >= 0.999
        || turned_scale.min(1.0) <= fit.scale + 0.01
    {
        return None;
    }
    Some(StructuredWarning::sheet_orientation_mismatch(
        spec.format,
        spec.sheet_width_mm,
        spec.sheet_height_mm,
        page_w,
        page_h,
    ))
}

pub(crate) fn sheet_orientation_mismatch_structured_warning(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
) -> Option<StructuredWarning> {
    let fit = SourceFit::new(spec, Some(source_page_mm?), upright_source);
    orientation_warning(spec, fit, fit.turned_scale(spec))
}

/// Keep the measured size after the source turn. Recovering it by dividing
/// scaled lengths can make a square page appear to shrink when turned.
#[derive(Clone, Copy)]
pub(super) struct SourceFit {
    pub source_mm: (f64, f64),
    pub scale: f64,
}

impl SourceFit {
    pub fn new(spec: &ImpositionSpec, source: Option<(f64, f64)>, upright: bool) -> Self {
        let (w, h) = match source {
            Some((w, h)) if !upright => spec.placed_source_dims(w, h),
            Some(size) => size,
            None => spec.cell_available_mm(),
        };
        Self {
            source_mm: (w, h),
            scale: Self::scale_mm(spec, w, h),
        }
    }

    fn scale_mm(spec: &ImpositionSpec, w: f64, h: f64) -> f64 {
        let (avail_w, avail_h) = spec.cell_available_mm();
        compute_placement_scale(
            w * MM_TO_PT,
            h * MM_TO_PT,
            avail_w * MM_TO_PT,
            avail_h * MM_TO_PT,
            spec.scaling_mode,
        )
    }

    pub fn placed_mm(self) -> (f64, f64) {
        (self.source_mm.0 * self.scale, self.source_mm.1 * self.scale)
    }

    pub fn turned_scale(self, spec: &ImpositionSpec) -> f64 {
        Self::scale_mm(spec, self.source_mm.1, self.source_mm.0)
    }

    pub fn turn_suggestion(
        self,
        spec: &ImpositionSpec,
        turned_scale: f64,
    ) -> Option<SourceTurnSuggestion> {
        let (avail_w, avail_h) = spec.cell_available_mm();
        let (w, h) = self.source_mm;
        (spec.source_rotation == SourceRotation::None
            && (w > h) != (avail_w > avail_h)
            && self.scale < 0.999
            && turned_scale > self.scale + 0.005)
            .then_some(SourceTurnSuggestion {
                scale: self.scale,
                turned_scale,
            })
    }
}

/// Computes `ImpositionSummary` for a volume or preview without generating a full PDF.
pub fn compute_imposition_summary(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    caliper_mm: f64,
    max_sheets_in_sig: usize,
) -> ImpositionSummary {
    imposition_summary(
        spec,
        source_page_mm,
        upright_source,
        caliper_mm,
        max_sheets_in_sig,
        0,
    )
}

pub(super) fn imposition_summary(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    caliper_mm: f64,
    max_sheets_in_sig: usize,
    signature_count: usize,
) -> ImpositionSummary {
    let layout = spec.format.layout();
    let fit = SourceFit::new(spec, source_page_mm, upright_source);
    let (placed_w, placed_h) = fit.placed_mm();
    let marks = PrintMarkVisibility::for_placed_page(spec, placed_w, placed_h);
    let source_turn_suggestion = if !upright_source && source_page_mm.is_some() {
        fit.turn_suggestion(spec, fit.turned_scale(spec))
    } else {
        None
    };

    let total_creep = effective_creep_mm(spec, caliper_mm, max_sheets_in_sig);
    let (page_room_width_mm, page_room_height_mm) = spec.cell_available_mm();
    ImpositionSummary {
        pages_per_sheet: layout.pages_per_sheet,
        spine_fold_layers: layout.spine_fold_layers,
        max_sewing_stations: MAX_SEWING_STATIONS,
        sewing_layout: SewingLayout::for_sheet(spec, placed_h),
        collation_layout: (spec.collation_marks && signature_count > 0)
            .then(|| marks.collation_layout(signature_count)),
        back_needs_180: spec.back_needs_180_rotation(),
        centerfold_is_back: layout.centerfold_is_back,
        vertical_fold_fracs: layout.vertical_fold_fracs.to_vec(),
        horizontal_fold_fracs: layout.horizontal_fold_fracs.to_vec(),
        trim_suppressed: marks.trim_suppressed,
        trim_clearance_mm: marks.trim_clearance_mm,
        trim_min_margin_mm: TRIM_MIN_MARGIN_MM,
        spine_bounds_suppressed: marks.spine_head_suppressed && marks.spine_tail_suppressed,
        suggested_creep_mm: suggested_creep_mm(caliper_mm, max_sheets_in_sig, spec.format),
        effective_creep_mm: total_creep,
        creep_step_mm: creep_step(total_creep, max_sheets_in_sig, spec.format),
        page_scale: fit.scale,
        page_room_width_mm,
        page_room_height_mm,
        source_turn_suggestion,
    }
}

/// The scale an upright page of this size prints at on the sheet: `page_scale` for a manuscript
/// with this trim.
pub fn upright_page_scale(spec: &ImpositionSpec, width_mm: f64, height_mm: f64) -> f64 {
    SourceFit::new(spec, Some((width_mm, height_mm)), true).scale
}

/// A listed paper (`SHEET_PRESETS`) in the orientation the page needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SheetPresetFit {
    pub name: String,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// What would print a page at its own size when this sheet and fold shrink it, by the placement
/// rule behind `page_scale` in Original scaling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PageFitFixes {
    /// The fold with the most pages per sheet, among those with fewer folds than this one, that
    /// holds the page at its own size on this paper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub format: Option<ImpositionFormat>,
    /// The smallest listed paper, in this sheet's orientation, that holds the page at its own size
    /// with this fold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub sheet: Option<SheetPresetFit>,
}

/// `None` when an upright page of this size already prints at its own size on this sheet and
/// fold; otherwise the smaller fold and the listed paper that would print it so, if any.
pub fn page_fit_fixes(
    spec: &ImpositionSpec,
    width_mm: f64,
    height_mm: f64,
) -> Option<PageFitFixes> {
    let full_size = |candidate: ImpositionSpec| {
        let original = ImpositionSpec {
            scaling_mode: ScalingMode::Original,
            ..candidate
        };
        upright_page_scale(&original, width_mm, height_mm) >= 1.0
    };
    if full_size(spec.clone()) {
        return None;
    }
    let format = [
        ImpositionFormat::Sextodecimo,
        ImpositionFormat::Octavo,
        ImpositionFormat::Quarto,
        ImpositionFormat::Folio,
    ]
    .into_iter()
    .filter(|f| f.pages_per_sheet() < spec.format.pages_per_sheet())
    .find(|&format| {
        full_size(ImpositionSpec {
            format,
            ..spec.clone()
        })
    });
    let landscape = spec.sheet_width_mm >= spec.sheet_height_mm;
    let sheet = super::plan::SHEET_PRESETS
        .iter()
        .map(|&(name, long, short, _)| {
            let (w, h) = if landscape {
                (long, short)
            } else {
                (short, long)
            };
            (name, w, h)
        })
        .filter(|&(_, w, h)| {
            full_size(ImpositionSpec {
                sheet_width_mm: w,
                sheet_height_mm: h,
                ..spec.clone()
            })
        })
        .min_by(|a, b| (a.1 * a.2).total_cmp(&(b.1 * b.2)))
        .map(|(name, width_mm, height_mm)| SheetPresetFit {
            name: name.to_owned(),
            width_mm,
            height_mm,
        });
    Some(PageFitFixes { format, sheet })
}

// PDF mark coordinates use thousandths of a point. A smaller round-trip
// difference in nominally exact sheet margins must not change mark visibility.
const MARK_PRECISION_MM: f64 = 0.001 / MM_TO_PT;

/// Space available for the requested marks, independent of the chosen print pass.
pub(crate) struct PrintMarkVisibility {
    pub trim_suppressed: bool,
    pub trim_clearance_mm: f64,
    pub spine_head_suppressed: bool,
    pub spine_tail_suppressed: bool,
    pub collation_capacity: usize,
    pub(super) left_x: f64,
    right_x: f64,
    bot_y: f64,
    top_y: f64,
    spine_head_y: f64,
    collation_top_y: f64,
    collation_span_mm: f64,
}

impl PrintMarkVisibility {
    /// The remaining 28% separates adjacent bars. Below 1 mm we flag dense bars
    /// but keep scaling them down so their printed positions stay distinct.
    const BAR_FRACTION: f64 = 0.72;
    const READABLE_BAR_MM: f64 = 1.0;

    pub(crate) fn for_placed_page(
        spec: &ImpositionSpec,
        placed_w_mm: f64,
        placed_h_mm: f64,
    ) -> Self {
        let layout = spec.format.layout();
        let (avail_w, _) = spec.cell_available_mm();
        let left_x = match spec.page_positioning {
            PagePositioning::SpineAligned => {
                spec.sheet_width_mm * layout.spine_fold_fracs[0] - placed_w_mm
            }
            PagePositioning::Centered => spec.sheet_margin_mm + (avail_w - placed_w_mm) * 0.5,
        }
        .max(0.0);
        let (bot_y, spine_head_y) = placed_row_vertical_span(spec, 0, placed_h_mm);
        let (_, top_y) = placed_row_vertical_span(spec, layout.rows - 1, placed_h_mm);
        let trim_clearance_mm = left_x.min(bot_y);
        const SPINE_TICK_DEAD_ZONE_MM: f64 = 4.5;
        let tick_suppressed =
            |y: f64| y.min(spec.sheet_height_mm - y) + MARK_PRECISION_MM < SPINE_TICK_DEAD_ZONE_MM;

        let spine_height = spine_head_y - bot_y;
        let pad = 22.0_f64.min(spine_height * 0.16);
        let collation_span_mm = spine_height - 2.0 * pad;
        let collation_capacity =
            (collation_span_mm * Self::BAR_FRACTION / Self::READABLE_BAR_MM).floor() as usize;
        Self {
            trim_suppressed: trim_clearance_mm + MARK_PRECISION_MM < TRIM_MIN_MARGIN_MM,
            trim_clearance_mm,
            spine_head_suppressed: tick_suppressed(spine_head_y),
            spine_tail_suppressed: tick_suppressed(bot_y),
            collation_capacity,
            left_x,
            right_x: spec.sheet_width_mm - left_x,
            bot_y,
            top_y,
            spine_head_y,
            collation_top_y: spine_head_y - pad,
            collation_span_mm,
        }
    }

    fn collation_bar(&self, fold_x: f64, sig_index: usize, num_sigs: usize) -> MarkBox {
        let count = num_sigs.max(1);
        let pitch = self.collation_span_mm / count as f64;
        let h = (pitch * Self::BAR_FRACTION).min(4.0);
        let step = if count > 1 {
            ((self.collation_span_mm - h) / (count - 1) as f64).min(6.0)
        } else {
            0.0
        };
        let w = 1.4;
        MarkBox {
            x: fold_x - w * 0.5,
            y: self.collation_top_y - sig_index.min(count - 1) as f64 * step - h,
            w,
            h,
        }
    }

    fn collation_layout(&self, count: usize) -> CollationLayout {
        // The printer clamps the second bar to the first for a single gathering.
        let first = self.collation_bar(0.0, 0, count);
        let next = self.collation_bar(0.0, 1, count);
        CollationLayout {
            spine_height_mm: self.spine_head_y - self.bot_y,
            first_centre_mm: first.y - self.bot_y + first.h * 0.5,
            step_mm: first.y - next.y,
            bar_height_mm: first.h,
        }
    }

    /// Only the outer front carries a collation step. Replay the cutouts at
    /// its fold, using the same geometry as the printer, including tape pairs.
    pub(super) fn obscured_collation_steps(
        &self,
        spec: &ImpositionSpec,
        sewing: &SewingLayout,
        count: usize,
        reprint: Option<usize>,
    ) -> Vec<usize> {
        if !matches!(
            spec.sewing_marks.mode,
            SewingMarksMode::SpineOutside | SewingMarksMode::AllFolios
        ) {
            return Vec::new();
        }
        let mut obscured = Vec::new();
        let mut ink = SheetMarksGeometry::default();
        let x = primary_spine_fold_x(spec, spec.sheet_width_mm);
        let signatures = reprint.map_or(1..=count, |n| n..=n);
        for signature in signatures {
            let bar = self.collation_bar(x, signature - 1, count);
            // Count surviving ink at least as thick as one tick. If the
            // original bar was already finer, density has its own warning.
            let stroke = bar.h.min(super::sewing::TICK_PT / MM_TO_PT);
            ink.collation.clear();
            ink.sewing_lines.clear();
            ink.sewing_dots.clear();
            ink.collation.push(bar);
            sewing.add_marks(&mut ink, spec.sewing_marks.style, x, self.bot_y);
            if !ink
                .collation
                .iter()
                .any(|b| b.w.min(b.h) + MARK_PRECISION_MM >= stroke)
            {
                obscured.push(signature);
            }
        }
        obscured
    }
}

/// Computes all vector print-mark primitives in sheet millimetres (PDF bottom-left origin).
/// Shared as the single source of truth between PDF rendering (`draw_print_marks`) and Studio preview.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_sheet_marks_mm(
    spec: &ImpositionSpec,
    is_back: bool,
    sig_index: usize,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    num_sigs: usize,
    placed_w_mm: f64,
    placed_h_mm: f64,
) -> SheetMarksGeometry {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let rows = layout.rows;
    let primary_fold_x = primary_spine_fold_x(spec, sheet_w);

    let line = |x1: f64, y1: f64, x2: f64, y2: f64, width_pt: f64, styled: bool| MarkLine {
        x1,
        y1,
        x2,
        y2,
        width_pt,
        styled,
    };

    let mut marks = SheetMarksGeometry::default();

    if spec.fold_marks {
        let inset = 5.5;
        let len = 5.0;
        for &frac in layout.vertical_fold_fracs {
            let fx = sheet_w * frac;
            marks
                .fold
                .push(line(fx, inset, fx, inset + len, 0.25, true));
            marks.fold.push(line(
                fx,
                sheet_h - inset - len,
                fx,
                sheet_h - inset,
                0.25,
                true,
            ));
        }
        for &hfrac in layout.horizontal_fold_fracs {
            let fy = sheet_h * hfrac;
            marks
                .fold
                .push(line(inset, fy, inset + len, fy, 0.25, true));
            marks.fold.push(line(
                sheet_w - inset - len,
                fy,
                sheet_w - inset,
                fy,
                0.25,
                true,
            ));
            let cross = 2.5;
            for &vfrac in layout.vertical_fold_fracs {
                let fx = sheet_w * vfrac;
                marks
                    .fold
                    .push(line(fx - cross, fy, fx + cross, fy, 0.25, true));
                marks
                    .fold
                    .push(line(fx, fy - cross, fx, fy + cross, 0.25, true));
            }
        }
    }

    let visibility = PrintMarkVisibility::for_placed_page(spec, placed_w_mm, placed_h_mm);
    if spec.trim_marks && !visibility.trim_suppressed {
        let gap = 1.5;
        let len = 3.5;
        let mut draw_corner = |cx: f64, cy: f64, sx: f64, sy: f64| {
            let hx0 = (cx + sx * gap).clamp(0.0, sheet_w);
            let hx1 = (cx + sx * (gap + len)).clamp(0.0, sheet_w);
            let vy0 = (cy + sy * gap).clamp(0.0, sheet_h);
            let vy1 = (cy + sy * (gap + len)).clamp(0.0, sheet_h);
            marks.trim.push(line(hx0, cy, hx1, cy, 0.25, true));
            marks.trim.push(line(cx, vy0, cx, vy1, 0.25, true));
        };
        draw_corner(visibility.left_x, visibility.bot_y, -1.0, -1.0);
        draw_corner(visibility.right_x, visibility.bot_y, 1.0, -1.0);
        draw_corner(visibility.left_x, visibility.top_y, -1.0, 1.0);
        draw_corner(visibility.right_x, visibility.top_y, 1.0, 1.0);
    }

    let outer_front = !is_back && sheet_in_sig == 0;
    if spec.spine_bounds_marks && outer_front {
        let half_tick = 2.2;
        let (seg_bot, seg_top) = (visibility.bot_y, visibility.spine_head_y);
        if !visibility.spine_tail_suppressed {
            marks.spine_bounds.push(line(
                primary_fold_x - half_tick,
                seg_bot,
                primary_fold_x + half_tick,
                seg_bot,
                0.4,
                true,
            ));
        }
        if !visibility.spine_head_suppressed {
            let hits_hfold = spec.fold_marks
                && layout
                    .horizontal_fold_fracs
                    .iter()
                    .any(|&hf| (seg_top - sheet_h * hf).abs() * MM_TO_PT < 1.0);
            if hits_hfold {
                let inner_gap = 3.2;
                let outer_end = 5.4;
                marks.spine_bounds.push(line(
                    primary_fold_x - outer_end,
                    seg_top,
                    primary_fold_x - inner_gap,
                    seg_top,
                    0.4,
                    true,
                ));
                marks.spine_bounds.push(line(
                    primary_fold_x + inner_gap,
                    seg_top,
                    primary_fold_x + outer_end,
                    seg_top,
                    0.4,
                    true,
                ));
            } else {
                marks.spine_bounds.push(line(
                    primary_fold_x - half_tick,
                    seg_top,
                    primary_fold_x + half_tick,
                    seg_top,
                    0.4,
                    true,
                ));
            }
        }
    }

    if spec.collation_marks && outer_front {
        marks
            .collation
            .push(visibility.collation_bar(primary_fold_x, sig_index, num_sigs));
    }

    if let Some(sewing) = SewingLayout::for_sheet(spec, placed_h_mm) {
        let mut add_row = |row, x| {
            let (tail, _) = placed_row_vertical_span(spec, row, placed_h_mm);
            sewing.add_marks(&mut marks, spec.sewing_marks.style, x, tail);
        };
        match spec.sewing_marks.mode {
            SewingMarksMode::SpineOutside if outer_front => add_row(0, primary_fold_x),
            SewingMarksMode::SignatureCenter
                if is_back == layout.centerfold_is_back && sheet_in_sig + 1 == sheets_in_sig =>
            {
                add_row(layout.centerfold_row, primary_fold_x);
            }
            SewingMarksMode::AllFolios if !is_back => {
                for row in 0..rows {
                    for &frac in layout.spine_fold_fracs {
                        add_row(row, sheet_w * frac);
                    }
                }
            }
            _ => {}
        }
    }

    marks
}

#[derive(Default)]
pub(crate) struct MarkOverhang {
    pub fold: bool,
    pub trim: bool,
    pub sewing: bool,
    pub spine_bounds: bool,
    pub collation: bool,
    /// The marks cross a side edge (`[0]`) or the head or foot edge (`[1]`).
    pub axes: [bool; 2],
}

/// A side's translation is in its upright sheet coordinates. Turning the
/// whole back by 180° preserves whether a stroke crosses the paper edge.
/// The collation bar steps down the spine, one step per signature, so the
/// first and last of `num_sigs` (or the one `reprint` signature) bound it.
pub(crate) fn mark_overhang(
    spec: &ImpositionSpec,
    is_back: bool,
    placed_w_mm: f64,
    placed_h_mm: f64,
    num_sigs: usize,
    reprint: Option<usize>,
) -> MarkOverhang {
    let (dx, dy) = spec.side_offset_mm(is_back);
    if !spec.duplex_mode.prints_side(is_back) || (dx == 0.0 && dy == 0.0) {
        return MarkOverhang::default();
    }

    // A one-sheet signature is both the outer and the innermost sheet, so it
    // carries every guide either face can print. The rest repeat on each sheet.
    let num_sigs = num_sigs.max(1);
    let [first, last] = reprint.map_or([0, num_sigs - 1], |n| [n.saturating_sub(1); 2]);
    let side_marks =
        |sig| compute_sheet_marks_mm(spec, is_back, sig, 0, 1, num_sigs, placed_w_mm, placed_h_mm);
    let mut marks = side_marks(first);
    if last != first {
        marks.collation.extend(side_marks(last).collation);
    }
    let outside = |x: f64, y: f64| {
        [
            x + dx < -MARK_PRECISION_MM || x + dx > spec.sheet_width_mm + MARK_PRECISION_MM,
            y + dy < -MARK_PRECISION_MM || y + dy > spec.sheet_height_mm + MARK_PRECISION_MM,
        ]
    };
    let either = |a: [bool; 2], b: [bool; 2]| [a[0] || b[0], a[1] || b[1]];
    let clipped = |line: &MarkLine| {
        // PDF butt caps extend only across the stroke, never past its ends.
        let half = line.width_pt * 0.5 / MM_TO_PT;
        let (rx, ry) = if line.x1 == line.x2 {
            (half, 0.)
        } else {
            (0., half)
        };
        either(
            outside(line.x1.min(line.x2) - rx, line.y1.min(line.y2) - ry),
            outside(line.x1.max(line.x2) + rx, line.y1.max(line.y2) + ry),
        )
    };
    let fold = marks.fold.iter().map(clipped).fold([false; 2], either);
    let trim = marks.trim.iter().map(clipped).fold([false; 2], either);
    let sewing = marks
        .sewing_lines
        .iter()
        .map(clipped)
        .chain(
            marks
                .sewing_dots
                .iter()
                .map(|b| either(outside(b.x, b.y), outside(b.x + b.w, b.y + b.h))),
        )
        .fold([false; 2], either);
    let spine_bounds = marks
        .spine_bounds
        .iter()
        .map(clipped)
        .fold([false; 2], either);
    let collation = marks
        .collation
        .iter()
        .map(|b| either(outside(b.x, b.y), outside(b.x + b.w, b.y + b.h)))
        .fold([false; 2], either);
    let crossed = |axes: [bool; 2]| axes[0] || axes[1];
    MarkOverhang {
        fold: crossed(fold),
        trim: crossed(trim),
        sewing: crossed(sewing),
        spine_bounds: crossed(spine_bounds),
        collation: crossed(collation),
        axes: [fold, trim, sewing, spine_bounds, collation]
            .into_iter()
            .fold([false; 2], either),
    }
}

/// Computes the exact `SheetGeometry` for a single sheet side in millimetres.
#[allow(clippy::too_many_arguments)]
pub fn compute_sheet_geometry(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    max_sheets_in_sig: usize,
    caliper_mm: f64,
    sig_index: usize,
    num_sigs: usize,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    source_page_of: Option<&dyn Fn(usize) -> Option<usize>>,
) -> SheetGeometry {
    sheet_geometry(
        spec,
        is_back,
        sheet_in_sig,
        sheets_in_sig,
        max_sheets_in_sig,
        caliper_mm,
        sig_index,
        num_sigs,
        PageSource {
            nominal: source_page_mm,
            upright: upright_source,
            margins: None,
            ink: None,
            sizes: &[],
            blank_pages: &[],
        },
        source_page_of,
    )
}

#[allow(clippy::too_many_arguments)]
fn sheet_geometry(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    max_sheets_in_sig: usize,
    caliper_mm: f64,
    sig_index: usize,
    num_sigs: usize,
    source: PageSource<'_>,
    source_page_of: Option<&dyn Fn(usize) -> Option<usize>>,
) -> SheetGeometry {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let cols = layout.cols;
    let rows = layout.rows;
    let margin = spec.sheet_margin_mm.max(0.0);
    let effective_rotation = if source.upright {
        SourceRotation::None
    } else {
        spec.source_rotation
    };
    let (placed_w, placed_h) = SourceFit::new(spec, source.nominal, source.upright).placed_mm();

    let sheets_in_sig = sheets_in_sig.max(1);
    let sheet_in_sig = sheet_in_sig.min(sheets_in_sig - 1);
    let max_sheets_in_sig = max_sheets_in_sig.max(sheets_in_sig);
    let grid = super::placement::PlacementGrid::new(spec, caliper_mm, max_sheets_in_sig);

    let sig_pages = sheets_in_sig * layout.pages_per_sheet;
    let side_cells = layout.side_cells(
        is_back,
        spec.page_direction,
        sig_pages,
        sheet_in_sig,
        CellPages::Signature,
    );

    let cells = side_cells
        .into_iter()
        .map(|c| {
            let sig_page_1based = c.page.unwrap_or(0) + 1;
            let src_page = source_page_of.and_then(|resolve| resolve(sig_page_1based));
            // Blank slots and print marks retain the book's reference trim.
            let size = src_page
                .and_then(|page| page.checked_sub(1))
                .and_then(|index| source.sizes.get(index).copied())
                .or(source.nominal);
            let placed = grid.place(&c, sheet_in_sig, size, source.upright);
            PlacedCellGeometry {
                col: c.col,
                row: c.row,
                rotate_180: c.rotate_180,
                quarter_turn: effective_rotation
                    .quarter_turns_for_page(src_page.unwrap_or(sig_page_1based)),
                label: sig_page_1based,
                x: placed.x,
                y: placed.y,
                w: placed.w,
                h: placed.h,
                page_x: placed.page_x,
                page_w: placed.page_w,
                creep_dx_mm: placed.creep_dx,
                bifolium: bifolium_index(sheet_in_sig, c.leaf_depth, spec.format),
                source_page: src_page,
            }
        })
        .collect();

    let marks = compute_sheet_marks_mm(
        spec,
        is_back,
        sig_index,
        sheet_in_sig,
        sheets_in_sig,
        num_sigs.max(1),
        placed_w,
        placed_h,
    );

    let vertical_folds: Vec<f64> = layout
        .vertical_fold_fracs
        .iter()
        .map(|&f| sheet_w * f)
        .collect();
    let horizontal_folds: Vec<f64> = layout
        .horizontal_fold_fracs
        .iter()
        .map(|&f| sheet_h * f)
        .collect();

    SheetGeometry {
        sheet_w,
        sheet_h,
        cols,
        rows,
        margin,
        cells,
        rotate_180: spec.side_needs_180_rotation(is_back),
        off_x: spec.side_offset_mm(is_back).0,
        off_y: spec.side_offset_mm(is_back).1,
        vertical_folds,
        horizontal_folds,
        marks,
    }
}

/// Computes the complete, single-source-of-truth imposition preview payload for the Studio UI.
/// Validates `spec` and bounds `query` so malformed or extreme inputs fail cleanly without
/// panicking or exhausting memory.
pub fn preview_imposition(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
) -> Result<ImpositionPreviewResult, String> {
    let source = PageSource {
        nominal: query.source_page_w_mm.zip(query.source_page_h_mm),
        upright: query.upright_source,
        margins: query
            .margin_inner_mm
            .map(|inner| (inner, query.margin_outer_mm.unwrap_or(inner))),
        // Only a compile knows the running heads and edge artwork.
        ink: None,
        sizes: &[],
        blank_pages: &[],
    };
    preview_with_source(spec, query, source)
}

/// Measured or compiled sources carry their own page count and geometry.
/// An imported page can exceed the limits of a manually entered trim.
pub(crate) fn preview_imposition_for_source(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
    total_pages: usize,
    source: PageSource<'_>,
) -> Result<ImpositionPreviewResult, String> {
    let measured = ImpositionPreviewQuery {
        logical_pages: Some(total_pages),
        source_page_w_mm: None,
        source_page_h_mm: None,
        ..query.clone()
    };
    preview_with_source(spec, &measured, source)
}

fn preview_with_source(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
    source: PageSource<'_>,
) -> Result<ImpositionPreviewResult, String> {
    spec.validate()?;

    if let Some(total) = query.logical_pages
        && total > MAX_PREVIEW_LOGICAL_PAGES
    {
        return Err(format!(
            "logical_pages exceeds preview limit of {MAX_PREVIEW_LOGICAL_PAGES} (got {total})"
        ));
    }
    if let Some(w) = query.source_page_w_mm
        && (!w.is_finite() || !(1.0..=5000.0).contains(&w))
    {
        return Err(format!(
            "source_page_w_mm must be between 1 and 5000 mm (got {})",
            crate::model::format_f64_compact(w)
        ));
    }
    if let Some(h) = query.source_page_h_mm
        && (!h.is_finite() || !(1.0..=5000.0).contains(&h))
    {
        return Err(format!(
            "source_page_h_mm must be between 1 and 5000 mm (got {})",
            crate::model::format_f64_compact(h)
        ));
    }
    if let Some(c) = query.caliper_mm
        && (!c.is_finite() || !(PREVIEW_CALIPER_MIN_MM..=PREVIEW_CALIPER_MAX_MM).contains(&c))
    {
        return Err(format!(
            "caliper_mm must be between {PREVIEW_CALIPER_MIN_MM} and {PREVIEW_CALIPER_MAX_MM} mm (got {})",
            crate::model::format_f64_compact(c)
        ));
    }

    for (name, margin) in [
        ("margin_inner_mm", query.margin_inner_mm),
        ("margin_outer_mm", query.margin_outer_mm),
    ] {
        if let Some(m) = margin
            && (!m.is_finite() || m < 0.0)
        {
            return Err(format!(
                "{name} must be finite and >= 0 (got {})",
                crate::model::format_f64_compact(m)
            ));
        }
    }
    let caliper = query.caliper_mm.unwrap_or(DEFAULT_PAPER_CALIPER_MM);

    let raw_pages = query.logical_pages;
    let mut structured_warnings = Vec::new();
    let saved = BOUNDS.imposition.paper_caliper_mm;
    if !(saved.min..=saved.max).contains(&caliper) {
        structured_warnings.push(StructuredWarning::from(WarningDetail::CaliperPreviewOnly {
            caliper_mm: caliper,
            min_mm: saved.min,
            max_mm: saved.max,
        }));
    }
    let plan = match raw_pages {
        Some(total) if total > 0 => {
            let plan = plan_signatures_for_document(total, spec);
            structured_warnings.extend(imposition_plan_structured_warnings(
                total,
                spec,
                &plan,
                source.blank_pages,
            ));
            plan
        }
        // With no book, show the requested gathering at full depth. Reserve
        // real flyleaves first, even when they need more than one gathering.
        _ => plan_signatures_for_spec(
            0,
            &ImpositionSpec {
                format: spec.format,
                sheets_per_signature: spec.sheets_per_signature,
                uniform_signatures: true,
                front_flyleaves: spec.front_flyleaves,
                back_flyleaves: spec.back_flyleaves,
                blank_placement: spec.blank_placement,
                ..Default::default()
            },
        ),
    };

    let num_sigs = plan.sheets_per_sig.len();
    // Prefer the first gathering on ties, as in reading order.
    let (largest, &max_sheets_in_sig) = plan
        .sheets_per_sig
        .iter()
        .enumerate()
        .max_by_key(|(i, size)| (**size, std::cmp::Reverse(*i)))
        .ok_or("the preview has no signatures")?;
    let (sig_index, sheet_in_sig) = query.resolve_sheet(&plan.sheets_per_sig, largest)?;
    let sheets_in_sig = plan.sheets_per_sig[sig_index];

    let (_, sig_page_offset) = super::packing::signature_window(
        &plan.sheets_per_sig,
        plan.pages_per_sheet,
        Some(sig_index + 1),
    );
    let resolve_source_page =
        |page| super::packing::preview_source_page(&plan, sig_page_offset, page);
    let source_fn: Option<&dyn Fn(usize) -> Option<usize>> = raw_pages
        .filter(|&p| p > 0)
        .map(|_| &resolve_source_page as _);

    let (summary, placement, mark_spec) =
        super::preflight::print_preflight(spec, caliper, &plan, source);
    structured_warnings.extend(placement);
    let side = |is_back| {
        sheet_geometry(
            &mark_spec,
            is_back,
            sheet_in_sig,
            sheets_in_sig,
            max_sheets_in_sig,
            caliper,
            sig_index,
            num_sigs,
            source,
            source_fn,
        )
    };
    let sheet = side(query.is_back);

    let light_table = query.include_light_table.then(|| {
        let other = side(!query.is_back);
        if query.is_back {
            light_table_geometry(other, &sheet)
        } else {
            light_table_geometry(sheet.clone(), &other)
        }
    });

    let bifolium_creep_mm = bifolium_creeps(
        effective_creep_mm(spec, caliper, max_sheets_in_sig),
        max_sheets_in_sig,
        spec.format,
    );
    Ok(ImpositionPreviewResult {
        sig_index,
        sheet_index: sheet_in_sig,
        sheet,
        light_table,
        plan,
        bifolium_creep_mm,
        summary,
        structured_warnings,
    })
}
