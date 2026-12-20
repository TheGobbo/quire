#[cfg(not(verus_keep_ghost))]
mod duplex;
#[cfg(not(verus_keep_ghost))]
mod signature;
pub use duplex::DuplexMode;
pub use signature::{BlankPlacement, SignaturePlan};

pub use super::binding::ImpositionFormat;
use super::binding::PageDirection;
#[cfg(not(verus_keep_ghost))]
use super::bounds::{BOUNDS, SHEET_HEIGHT_DEFAULT_MM, SHEET_WIDTH_DEFAULT_MM};
#[cfg(not(verus_keep_ghost))]
use super::page_range::{PageRangeSegment, ParsedPageRange};
#[cfg(not(verus_keep_ghost))]
use crate::error::{RangeUnit, RoomShortfall, SpecError};

pub const MAX_SHEETS_PER_SIGNATURE: usize = 64;
pub const MAX_CUSTOM_SIGNATURES: usize = 512;
/// Maximum total inward creep compensation (mm), shared by validation and auto-creep capping.
pub const MAX_CREEP_MM: f64 = 15.0;

#[cfg(feature = "schemars")]
pub(crate) fn custom_signatures_schema(_gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": ["array", "null"],
        "minItems": 1,
        "maxItems": MAX_CUSTOM_SIGNATURES,
        "items": {
            "type": "integer",
            "format": "uint",
            "minimum": 1,
            "maximum": MAX_SHEETS_PER_SIGNATURE
        }
    })
}
pub const MAX_FLYLEAVES: usize = 8;
pub const MAX_SEWING_STATIONS: usize = 12;
pub const MAX_PAGE_RANGE_PAGES: usize = 10_000;
/// Upper bound on `ImpositionPreviewQuery::logical_pages` to prevent unbounded preview allocations.
pub const MAX_PREVIEW_LOGICAL_PAGES: usize = 100_000;
/// Minimum clearance between placed pages and the physical sheet edge required to draw corner trim marks.
pub const TRIM_MIN_MARGIN_MM: f64 = 2.5;
/// Maximum raw source PDF size accepted for direct import and `.quire` archival (128 MiB).
pub const MAX_SOURCE_PDF_BYTES: usize = 128 * 1024 * 1024;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum FlipEdge {
    /// Flip along the shorter physical sheet edge (landscape book-turn duplex; portrait flips vertically).
    ShortEdge,
    /// Flip along the longer physical sheet edge (portrait book-turn duplex; landscape flips vertically).
    LongEdge,
}

impl FlipEdge {
    #[cfg_attr(verus_keep_ghost, verus_spec(turn =>
        ensures turn == orientation::side_turn(self, portrait, back),
    ))]
    fn turn_side(self, portrait: bool, back: bool) -> bool {
        back && match self {
            Self::LongEdge => !portrait,
            Self::ShortEdge => portrait,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ScalingMode {
    /// True 1:1 print when pages fit the cell; shrinks proportionally only if oversized (with warning).
    #[default]
    Original,
    /// Scale proportionally (up or down, never distorting aspect ratio) to fit the cell minus sheet margin.
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum CreepMode {
    /// Use `creep_mm` as the total creep (default).
    #[default]
    Manual,
    /// Derive the total creep from the paper caliper and the largest signature of the plan:
    /// one caliper per bifolium. `creep_mm` is kept but not applied.
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum PagePositioning {
    /// Align pages directly against their spine fold (and head-to-head fold in Quarto/Octavo/Sextodecimo).
    #[default]
    SpineAligned,
    /// Center each page horizontally and vertically inside its cell.
    Centered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum MarkTone {
    /// Solid 100% black (sharpest on B&W laser printers with zero halftone dither).
    #[default]
    Black,
    /// Medium-dark neutral gray (~65% ink) for subtler guides.
    DarkGray,
    /// Light neutral gray (~38% ink) for barely-there fold and trim cues.
    LightGray,
}

impl MarkTone {
    pub const fn pdf_gray(self) -> f64 {
        match self {
            Self::Black => 0.0,
            Self::DarkGray => 0.35,
            Self::LightGray => 0.62,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum MarkLineStyle {
    /// Continuous hairline strokes (default).
    #[default]
    Solid,
    /// Crisp short dashes (`[2.5 2]`): stays visually light even in pure black on laser printers.
    Dashed,
    /// Fine pinpoint dots (`[0.7 1.5]`): ultra-subtle without grayscale halftoning.
    Dotted,
}

impl MarkLineStyle {
    pub const fn pdf_dash_op(self) -> &'static str {
        match self {
            Self::Solid => "[] 0 d",
            Self::Dashed => "[2.5 2] 0 d",
            Self::Dotted => "[0.7 1.5] 0 d",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SewingMarkStyle {
    /// A small hollow target centred on the fold.
    #[default]
    Ring,
    /// Horizontal hairline tick with center piercing dot (classic awl target).
    Crosshair,
    /// Minimal horizontal hairline tick only (no center square).
    Tick,
    /// Subtle micro-dot centered right on the spine fold (disappears under the awl hole).
    MicroDot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SewingMarksMode {
    /// Do not print sewing needle-station guides (default).
    #[default]
    None,
    /// Print needle-station guides along the outside spine fold of each signature's outermost sheet.
    SpineOutside,
    /// Print needle-station guides inside the centerfold sewing valley of each signature.
    SignatureCenter,
    /// Print needle-station guides along every sheet's spine fold.
    AllFolios,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SewingMarksSpec {
    pub mode: SewingMarksMode,
    /// Total sewing stations along the spine (2..=12; outer 2 are kettle-stitch stations).
    #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 12)))]
    pub stations: usize,
    /// Distance (mm) from head and tail of the trimmed page to the outer kettle-stitch marks.
    #[cfg_attr(feature = "schemars", schemars(range(min = 2.0, max = 60.0)))]
    pub margin_mm: f64,
    /// Width of linen sewing tapes (mm). `0.0` prints single holes; `> 0` prints paired holes straddling each inner tape.
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 25.0)))]
    pub tape_width_mm: f64,
    /// Visual glyph style for sewing station marks (`ring`, `crosshair`, `tick`, or `micro_dot`).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub style: SewingMarkStyle,
}

#[cfg(not(verus_keep_ghost))]
impl Default for SewingMarksSpec {
    fn default() -> Self {
        Self {
            mode: crate::model::bounds::BOUNDS.imposition.default_sewing_mode,
            stations: 5,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            style: crate::model::bounds::BOUNDS.imposition.default_sewing_style,
        }
    }
}

#[cfg(not(verus_keep_ghost))]
impl SewingMarksSpec {
    pub fn validate(&self) -> Result<(), SpecError> {
        let b = BOUNDS.imposition;
        let mm = Some(RangeUnit::Mm);
        b.sewing_stations.check(
            "sewing_marks.stations",
            self.stations,
            Some(RangeUnit::Stations),
        )?;
        b.sewing_margin_mm
            .check("sewing_marks.margin_mm", self.margin_mm, mm)?;
        b.sewing_tape_width_mm
            .check("sewing_marks.tape_width_mm", self.tape_width_mm, mm)
    }
}

/// Quarter turn applied to every imported source PDF page before it is scaled and placed in its
/// sheet cell (for example a landscape calendar or top-bound pad on a portrait cell).
///
/// The turn is composed after the page's own `/Rotate` (the page is first shown as a PDF viewer
/// shows it) and before the automatic 180° turns for head-to-head rows and back sides.
///
/// Odd and even refer to the 1-based page number in the source PDF, not to the position inside
/// `page_range`: `page_range` only selects pages and never renumbers them, so a test print of
/// pages `5-8` turns each page the same way as the full book.
///
/// Applies to PDF sources only. EPUB-typeset pages are always typeset upright and the session
/// ignores this value for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum SourceRotation {
    /// Place pages as they are (default).
    #[default]
    None,
    /// Turn every page 90° clockwise.
    Cw90,
    /// Turn every page 90° counter-clockwise.
    Ccw90,
    /// Turn odd pages 90° clockwise and even pages 90° counter-clockwise.
    OddCwEvenCcw,
    /// Turn odd pages 90° counter-clockwise and even pages 90° clockwise.
    OddCcwEvenCw,
}

impl SourceRotation {
    /// Quarter turns (`1` = 90° clockwise, `-1` = 90° counter-clockwise, `0` = none) for a
    /// 1-based source PDF page number.
    #[cfg_attr(verus_keep_ghost, verus_spec(turns =>
        ensures turns == orientation::source_turn(self, source_page_1based as int),
    ))]
    pub fn quarter_turns_for_page(self, source_page_1based: usize) -> i8 {
        let odd = source_page_1based % 2 == 1;
        match self {
            Self::None => 0,
            Self::Cw90 => 1,
            Self::Ccw90 => -1,
            Self::OddCwEvenCcw => {
                if odd {
                    1
                } else {
                    -1
                }
            }
            Self::OddCcwEvenCw => {
                if odd {
                    -1
                } else {
                    1
                }
            }
        }
    }

    /// Whether every page is turned a quarter, so its width and height swap on the sheet.
    #[cfg_attr(verus_keep_ghost, verus_spec(swaps =>
        ensures swaps == !(self is None),
    ))]
    pub fn swaps_dimensions(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Physical imposition specification (defaults to A4 duplex → A5 folio 16-page signatures).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionSpec {
    #[cfg_attr(feature = "schemars", schemars(range(min = 100.0, max = 1000.0)))]
    pub sheet_width_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 100.0, max = 1000.0)))]
    pub sheet_height_mm: f64,
    /// Folding format: Folio (2-up, 4 pp/sheet), Quarto (4-up, 8 pp/sheet), Octavo (8-up, 16 pp/sheet), or Sextodecimo (16-up, 32 pp/sheet).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub format: ImpositionFormat,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 64)))]
    pub sheets_per_signature: usize,
    pub balance_signatures: bool,
    /// Use the same sheet count for every signature. Added pages follow `blank_placement`.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub uniform_signatures: bool,
    /// Optional explicit sheets-per-signature schedule (e.g. `[4, 4, 4, 3]`), overriding `sheets_per_signature` + `balance_signatures`.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(
        feature = "schemars",
        schemars(schema_with = "custom_signatures_schema")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub custom_signatures: Option<Vec<usize>>,
    pub flip_edge: FlipEdge,
    /// Duplex vs manual single-sided printing order.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub duplex_mode: DuplexMode,
    /// For `manual_duplex` and `backs_only`, reverse back-side order so re-fed paper stacks match front-to-back.
    #[cfg_attr(not(verus_keep_ghost), serde(default = "default_true"))]
    pub reverse_manual_backs: bool,
    /// Total inward creep compensation (mm) from outermost bifolium (0) to innermost bifolium (`creep_mm`).
    /// Applied when `creep_mode` is `manual`.
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 15.0)))]
    pub creep_mm: f64,
    /// `manual` applies `creep_mm`; `auto` derives the total from the paper caliper and the plan.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub creep_mode: CreepMode,
    /// Back-side registration offsets (mm), relative to the front. The back
    /// also moves by the print correction: see `side_offset_mm`.
    #[cfg_attr(feature = "schemars", schemars(range(min = -25.0, max = 25.0)))]
    pub back_offset_x_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = -25.0, max = 25.0)))]
    pub back_offset_y_mm: f64,
    /// Whole-print correction (mm) in the front's upright frame. Both sides move together.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "schemars", schemars(range(min = -5.0, max = 5.0)))]
    pub print_offset_x_mm: f64,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "schemars", schemars(range(min = -5.0, max = 5.0)))]
    pub print_offset_y_mm: f64,
    /// Whether the printer position was checked with the calibration sheet. Only an explicit
    /// patch sets it; offsets alone never do.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub printer_checked: bool,
    /// Page inset from the sheet edge (mm), applied before the print correction moves
    /// either side. Marks can print in it.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 40.0)))]
    pub sheet_margin_mm: f64,
    /// True 1:1 (`original`) vs proportional cell fit (`fit`).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub scaling_mode: ScalingMode,
    /// Hug spine/head folds (`spine_aligned`) vs center inside each cell (`centered`).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub page_positioning: PagePositioning,
    pub fold_marks: bool,
    pub trim_marks: bool,
    pub collation_marks: bool,
    /// Print subtle head/tail spine boundary ticks along the outer spine fold.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub spine_bounds_marks: bool,
    /// Ink tone/strength for bindery marks (`black`, `dark_gray`, or `light_gray`).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub mark_tone: MarkTone,
    /// Stroke style for fold, trim, and spine-bound guide lines (`solid`, `dashed`, or `dotted`).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub mark_line_style: MarkLineStyle,
    /// Needle-station and kettle-stitch sewing guides along the signature fold.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub sewing_marks: SewingMarksSpec,
    /// Physical page progression direction (`ltr` = left-bound, `rtl` = right-bound).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub page_direction: PageDirection,
    /// Where printer padding blank pages are placed relative to the book's text.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub blank_placement: BlankPlacement,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very front of the first signature.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 8)))]
    pub front_flyleaves: usize,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very back of the last signature.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 8)))]
    pub back_flyleaves: usize,
    /// Rebuild signatures from a 1-based page selection, such as `1-8, 25-32`. A `!` entry drops
    /// pages, so `!1` keeps every page but the first. For an exact reprint, export the original signature.
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page_range: Option<String>,
    /// Quarter turn applied to imported PDF source pages before placement (ignored for EPUB).
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub source_rotation: SourceRotation,
    /// Sheet orientation the calibration offsets were set on (`true` = portrait). Absent while
    /// the sheet is not calibrated, or when it was calibrated before Quire recorded this. Kept in
    /// the schema: a stored spec sent back, as to the imposition preview, must be accepted.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub calibrated_portrait: Option<bool>,
}

#[cfg(not(verus_keep_ghost))]
impl ImpositionSpec {
    /// Size of a source page as it lands on the sheet after `source_rotation`.
    pub fn placed_source_dims<T: Copy>(&self, width: T, height: T) -> (T, T) {
        if self.source_rotation.swaps_dimensions() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Returns `(avail_w_mm, avail_h_mm)` printable space for a single imposed page cell.
    pub fn cell_available_mm(&self) -> (f64, f64) {
        let (cols, rows) = self.format.grid_dims();
        let m = self.sheet_margin_mm.max(0.0);
        let avail_w = (self.sheet_width_mm / cols as f64 - m).max(1.0);
        let avail_h = if rows == 1 {
            (self.sheet_height_mm - 2.0 * m).max(1.0)
        } else {
            (self.sheet_height_mm / rows as f64 - m).max(1.0)
        };
        (avail_w, avail_h)
    }

    /// Whether the sheet is taller than it is wide.
    pub fn is_portrait(&self) -> bool {
        self.sheet_height_mm > self.sheet_width_mm
    }

    /// The same sheet turned a quarter.
    pub fn turned(&self) -> Self {
        Self {
            sheet_width_mm: self.sheet_height_mm,
            sheet_height_mm: self.sheet_width_mm,
            ..self.clone()
        }
    }

    /// Whether the printer corrections differ from zero. The offsets stay as entered when the
    /// sheet turns, since printer drivers rotate landscape pages in different ways.
    pub fn is_calibrated(&self) -> bool {
        self.print_offset_x_mm != 0.0
            || self.print_offset_y_mm != 0.0
            || self.back_offset_x_mm != 0.0
            || self.back_offset_y_mm != 0.0
    }

    /// Keeps `calibrated_portrait` on the orientation the offsets were measured on, after a
    /// change from `before`. Offsets just set record the current orientation; a sheet that turns
    /// with offsets but no record keeps the orientation it turned from.
    pub(crate) fn record_calibration(&mut self, before: &Self, offsets_set: bool) {
        self.calibrated_portrait = if !self.is_calibrated() {
            None
        } else if offsets_set {
            Some(self.is_portrait())
        } else if self.calibrated_portrait.is_none() && self.is_portrait() != before.is_portrait() {
            Some(before.is_portrait())
        } else {
            self.calibrated_portrait
        };
    }

    /// The orientation the sheet was calibrated on (`true` = portrait), while the sheet has
    /// turned away from it.
    pub fn calibration_turned_from(&self) -> Option<bool> {
        self.calibrated_portrait
            .filter(|&portrait| self.is_calibrated() && portrait != self.is_portrait())
    }

    /// Whether the back PDF page must be pre-rotated 180° to come out upright after the printer's duplex flip.
    ///
    /// Horizontal book-turn flipping rotates around the vertical axis (length `sheet_height_mm`):
    /// - Landscape (`W >= H`): vertical axis is the SHORT edge → `ShortEdge` is upright, `LongEdge` rotates 180°.
    /// - Portrait  (`H > W`):  vertical axis is the LONG  edge → `LongEdge` is upright, `ShortEdge` rotates 180°.
    pub fn back_needs_180_rotation(&self) -> bool {
        self.side_needs_180_rotation(true)
    }

    /// Translation (mm) of one side in its upright reading frame. The book
    /// turn mirrors X, so the back undoes the front's X correction to keep
    /// `back_offset_*` relative to the front.
    pub fn side_offset_mm(&self, is_back: bool) -> (f64, f64) {
        let (cx, cy) = (self.print_offset_x_mm, self.print_offset_y_mm);
        if is_back {
            (self.back_offset_x_mm - cx, self.back_offset_y_mm + cy)
        } else {
            (cx, cy)
        }
    }

    pub(crate) fn side_needs_180_rotation(&self, is_back: bool) -> bool {
        self.flip_edge
            .turn_side(self.sheet_height_mm > self.sheet_width_mm, is_back)
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        self.validate_and_parse_range().map(drop)
    }

    pub(crate) fn validate_and_parse_range(&self) -> Result<Option<ParsedPageRange>, SpecError> {
        let b = BOUNDS.imposition;
        let mm = Some(RangeUnit::Mm);
        b.sheet_width_mm
            .check("sheet_width_mm", self.sheet_width_mm, mm)?;
        b.sheet_height_mm
            .check("sheet_height_mm", self.sheet_height_mm, mm)?;
        b.sheets_per_signature
            .check("sheets_per_signature", self.sheets_per_signature, None)?;
        if let Some(ref custom) = self.custom_signatures {
            if custom.is_empty() || custom.len() > MAX_CUSTOM_SIGNATURES {
                return Err(SpecError::Settings(format!(
                    "custom_signatures must contain between 1 and {MAX_CUSTOM_SIGNATURES} signature entries (got {}); pass null to return to automatic signatures",
                    custom.len()
                )));
            }
            for (idx, &sheets) in custom.iter().enumerate() {
                b.sheets_per_signature
                    .check(&format!("custom_signatures[{idx}]"), sheets, None)?;
            }
        }
        b.creep_mm.check("creep_mm", self.creep_mm, mm)?;
        b.back_offset_x_mm
            .check("back_offset_x_mm", self.back_offset_x_mm, mm)?;
        b.back_offset_y_mm
            .check("back_offset_y_mm", self.back_offset_y_mm, mm)?;
        b.print_offset_x_mm
            .check("print_offset_x_mm", self.print_offset_x_mm, mm)?;
        b.print_offset_y_mm
            .check("print_offset_y_mm", self.print_offset_y_mm, mm)?;
        b.sheet_margin_mm
            .check("sheet_margin_mm", self.sheet_margin_mm, mm)?;
        let (cols, rows) = self.format.grid_dims();
        let min_cell_w = self.sheet_width_mm / cols as f64;
        let min_cell_h = if rows == 1 {
            self.sheet_height_mm * 0.5
        } else {
            self.sheet_height_mm / rows as f64
        };
        let margin_limit = min_cell_w.min(min_cell_h) - 5.0;
        if self.sheet_margin_mm >= margin_limit {
            return Err(SpecError::Room(RoomShortfall::SheetMargin {
                fields: [
                    "sheet_margin_mm",
                    "format",
                    "sheet_width_mm",
                    "sheet_height_mm",
                ]
                .map(String::from)
                .to_vec(),
                value_mm: self.sheet_margin_mm,
                max_mm: (((margin_limit * 10.0).ceil() - 1.0) / 10.0).max(0.0),
                sheet_width_mm: self.sheet_width_mm,
                sheet_height_mm: self.sheet_height_mm,
            }));
        }
        self.sewing_marks.validate()?;
        b.front_flyleaves
            .check("front_flyleaves", self.front_flyleaves, None)?;
        b.back_flyleaves
            .check("back_flyleaves", self.back_flyleaves, None)?;
        self.page_range
            .as_deref()
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
            .map(parse_page_range_segments)
            .transpose()
            .map_err(SpecError::InvalidPageRange)
    }
}

#[cfg(not(verus_keep_ghost))]
impl Default for ImpositionSpec {
    fn default() -> Self {
        Self {
            sheet_width_mm: SHEET_WIDTH_DEFAULT_MM,
            sheet_height_mm: SHEET_HEIGHT_DEFAULT_MM,
            format: ImpositionFormat::Folio,
            sheets_per_signature: 4,
            balance_signatures: true,
            uniform_signatures: false,
            custom_signatures: None,
            flip_edge: FlipEdge::LongEdge,
            duplex_mode: DuplexMode::Duplex,
            reverse_manual_backs: true,
            creep_mm: 0.0,
            creep_mode: CreepMode::Manual,
            back_offset_x_mm: 0.0,
            back_offset_y_mm: 0.0,
            print_offset_x_mm: 0.0,
            print_offset_y_mm: 0.0,
            printer_checked: false,
            sheet_margin_mm: 0.0,
            scaling_mode: ScalingMode::Original,
            page_positioning: PagePositioning::SpineAligned,
            fold_marks: false,
            trim_marks: false,
            collation_marks: true,
            spine_bounds_marks: false,
            mark_tone: MarkTone::Black,
            mark_line_style: MarkLineStyle::Solid,
            sewing_marks: SewingMarksSpec::default(),
            page_direction: PageDirection::Ltr,
            blank_placement: BlankPlacement::AllAtBack,
            front_flyleaves: 0,
            back_flyleaves: 0,
            page_range: None,
            source_rotation: SourceRotation::None,
            calibrated_portrait: None,
        }
    }
}

/// Parses and validates the syntax of a 1-based page range string such as `"1-16"`,
/// `"1-8, 25-32, 40-"` or `"!1, !200"`. A `!` before an entry excludes its pages.
#[cfg(not(verus_keep_ghost))]
pub(crate) fn parse_page_range_segments(raw: &str) -> Result<ParsedPageRange, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("page_range cannot be empty".into());
    }
    let mut range = ParsedPageRange {
        includes: Vec::new(),
        excludes: Vec::new(),
    };
    let (mut included_entries, mut excluded_entries) = (0usize, 0usize);
    for part in trimmed.split(',') {
        let entry = part.trim();
        let (excluded, tok) = match entry.strip_prefix('!') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, entry),
        };
        if tok.is_empty() {
            return Err(if excluded {
                format!("page_range '{raw}' has a '!' with no page after it")
            } else {
                format!("page_range '{raw}' contains an empty range entry")
            });
        }
        let segment = if let Some((start_s, end_s)) = tok.split_once('-') {
            let start: usize = start_s.trim().parse().map_err(|_| {
                format!("page_range '{raw}': invalid start page '{start_s}' in '{entry}'")
            })?;
            if start == 0 {
                return Err(format!(
                    "page_range '{raw}': page numbers are 1-based (got 0)"
                ));
            }
            let end_trimmed = end_s.trim();
            let end = if end_trimmed.is_empty() {
                None
            } else {
                let end: usize = end_trimmed.parse().map_err(|_| {
                    format!("page_range '{raw}': invalid end page '{end_s}' in '{entry}'")
                })?;
                if end < start {
                    return Err(format!(
                        "page_range '{raw}': end page {end} is smaller than start page {start}"
                    ));
                }
                Some(end)
            };
            PageRangeSegment { start, end }
        } else {
            let single: usize = tok
                .parse()
                .map_err(|_| format!("page_range '{raw}': invalid page number '{entry}'"))?;
            if single == 0 {
                return Err(format!(
                    "page_range '{raw}': page numbers are 1-based (got 0)"
                ));
            }
            PageRangeSegment {
                start: single,
                end: Some(single),
            }
        };
        if excluded {
            // Dropping an exclusion would print a page the user excluded, so
            // too many of them is an error, reported after any syntax error.
            excluded_entries += 1;
            if excluded_entries <= MAX_PAGE_RANGE_PAGES {
                range.excludes.push(segment);
            }
        } else {
            // Without exclusions each entry selects at least one page, so the first
            // excess entry already exceeds the selection cap. Syntax errors anywhere
            // in the input still take priority.
            included_entries += 1;
            if included_entries <= MAX_PAGE_RANGE_PAGES + 1 {
                range.includes.push(segment);
            }
        }
    }
    if excluded_entries > MAX_PAGE_RANGE_PAGES {
        return Err(format!(
            "page_range has {excluded_entries} '!' entries, more than the {MAX_PAGE_RANGE_PAGES} allowed"
        ));
    }
    // An exclusion can remove every page of an entry, so a later entry may still
    // select or name a page. Dropping it would change the selection silently.
    if excluded_entries > 0 && included_entries > MAX_PAGE_RANGE_PAGES {
        return Err(format!(
            "page_range has {included_entries} entries alongside '!' exclusions, more than the {MAX_PAGE_RANGE_PAGES} allowed"
        ));
    }
    Ok(range)
}

/// Validates syntax of a 1-based page range string such as `"1-16"`, `"1-8, 25-32, 40-"` or `"!1"`.
#[cfg(not(verus_keep_ghost))]
pub fn validate_page_range_syntax(raw: &str) -> Result<(), String> {
    parse_page_range_segments(raw).map(|_| ())
}
