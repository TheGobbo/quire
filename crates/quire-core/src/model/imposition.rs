use serde::{Deserialize, Serialize};

use super::bounds::{
    BACK_OFFSET_MAX_MM, BACK_OFFSET_MIN_MM, SEWING_MARGIN_MAX_MM, SEWING_MARGIN_MIN_MM,
    SEWING_STATIONS_MIN, SEWING_TAPE_MAX_MM, SEWING_TAPE_MIN_MM, SHEET_DIM_MAX_MM,
    SHEET_DIM_MIN_MM, SHEET_HEIGHT_DEFAULT_MM, SHEET_MARGIN_MAX_MM, SHEET_MARGIN_MIN_MM,
    SHEET_WIDTH_DEFAULT_MM, SHEETS_PER_SIG_MIN,
};
use super::layout::{PageDirection, format_f64_compact};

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

fn default_folio_pages_per_sheet() -> usize {
    4
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImpositionFormat {
    /// 2-up (1 vertical fold, 4 pages per sheet). Classic A4 landscape → A5 signatures.
    #[default]
    Folio,
    /// 4-up (2 folds: horizontal head bolt + vertical spine, 8 pages per sheet, 2×2 grid).
    Quarto,
    /// 8-up (3 folds: fore-edge + horizontal head bolt + vertical spines, 16 pages per sheet, 4×2 grid).
    Octavo,
    /// 16-up (4 right-angle folds, 32 pages per sheet, 4×4 grid).
    Sextodecimo,
}

impl ImpositionFormat {
    pub const fn pages_per_sheet(self) -> usize {
        match self {
            Self::Folio => 4,
            Self::Quarto => 8,
            Self::Octavo => 16,
            Self::Sextodecimo => 32,
        }
    }

    /// Returns `(cols, rows)` of cells on each printed side of the physical sheet.
    pub const fn grid_dims(self) -> (usize, usize) {
        match self {
            Self::Folio => (2, 1),
            Self::Quarto => (2, 2),
            Self::Octavo => (4, 2),
            Self::Sextodecimo => (4, 4),
        }
    }

    /// Paper layers wrapped by the spine fold.
    pub const fn spine_fold_layers(self) -> usize {
        match self {
            Self::Folio => 1,
            Self::Quarto => 2,
            Self::Octavo => 4,
            Self::Sextodecimo => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FlipEdge {
    /// Flip along the shorter physical sheet edge (landscape book-turn duplex; portrait flips vertically).
    ShortEdge,
    /// Flip along the longer physical sheet edge (portrait book-turn duplex; landscape flips vertically).
    LongEdge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DuplexMode {
    /// Standard automatic duplex: interleaved Front 1, Back 1, Front 2, Back 2, …
    #[default]
    Duplex,
    /// Single-sided / manual duplex: all Fronts first, then all Backs (optionally reversed).
    ManualDuplex,
    /// Emit only Front sides (first pass of a two-file manual duplex print).
    FrontsOnly,
    /// Emit only Back sides (second pass of a two-file manual duplex print).
    BacksOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ScalingMode {
    /// True 1:1 print when pages fit the cell; shrinks proportionally only if oversized (with warning).
    #[default]
    Original,
    /// Scale proportionally (up or down, never distorting aspect ratio) to fit the cell minus sheet margin.
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CreepMode {
    /// Use `creep_mm` as the total creep (default).
    #[default]
    Manual,
    /// Derive the total creep from the paper caliper and the largest signature of the plan:
    /// one caliper per bifolium. `creep_mm` is kept but not applied.
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PagePositioning {
    /// Align pages directly against their spine fold (and head-to-head fold in Quarto/Octavo/Sextodecimo).
    #[default]
    SpineAligned,
    /// Center each page horizontally and vertically inside its cell.
    Centered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SewingMarkStyle {
    /// Horizontal hairline tick with center piercing dot (classic awl target).
    #[default]
    Crosshair,
    /// Minimal horizontal hairline tick only (no center square).
    Tick,
    /// Subtle micro-dot centered right on the spine fold (disappears under the awl hole).
    MicroDot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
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
    /// Visual glyph style for sewing station marks (`crosshair`, `tick`, or `micro_dot`).
    #[serde(default)]
    pub style: SewingMarkStyle,
}

impl Default for SewingMarksSpec {
    fn default() -> Self {
        Self {
            mode: SewingMarksMode::None,
            stations: 5,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            style: SewingMarkStyle::Crosshair,
        }
    }
}

impl SewingMarksSpec {
    pub fn validate(&self) -> Result<(), String> {
        if !(SEWING_STATIONS_MIN..=MAX_SEWING_STATIONS).contains(&self.stations) {
            return Err(format!(
                "sewing_marks.stations must be between 2 and {MAX_SEWING_STATIONS} (got {})",
                self.stations
            ));
        }
        if !self.margin_mm.is_finite()
            || !(SEWING_MARGIN_MIN_MM..=SEWING_MARGIN_MAX_MM).contains(&self.margin_mm)
        {
            return Err(format!(
                "sewing_marks.margin_mm must be between 2 and 60 mm (got {})",
                format_f64_compact(self.margin_mm)
            ));
        }
        if !self.tape_width_mm.is_finite()
            || !(SEWING_TAPE_MIN_MM..=SEWING_TAPE_MAX_MM).contains(&self.tape_width_mm)
        {
            return Err(format!(
                "sewing_marks.tape_width_mm must be between 0 and 25 mm (got {})",
                format_f64_compact(self.tape_width_mm)
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BlankPlacement {
    /// Place all printer padding blanks at the end of the book (default).
    #[default]
    AllAtBack,
    /// Split printer padding blanks between front and back, rounding leading blanks down to even whole leaves so page 1 starts on a recto.
    Split,
    /// Place roughly 2/3 of blank leaves at the front (rounded up to whole even leaves, so 1 or 2 blank leaves all go at the front while keeping page 1 on a recto) and the remainder at the back.
    MoreInFront,
    /// Place up to ~1/3 of blank leaves at the front (rounded down to even whole leaves so page 1 starts on a recto) and the remainder at the back.
    MoreInBack,
    /// Place all printer padding blanks at the front of the book (exact count; odd blank counts place page 1 on a verso).
    AllAtFront,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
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
    pub fn swaps_dimensions(self) -> bool {
        self != Self::None
    }
}

/// Physical imposition specification (defaults to A4 duplex → A5 folio 16-page signatures).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionSpec {
    #[cfg_attr(feature = "schemars", schemars(range(min = 100.0, max = 1000.0)))]
    pub sheet_width_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 100.0, max = 1000.0)))]
    pub sheet_height_mm: f64,
    /// Folding format: Folio (2-up, 4 pp/sheet), Quarto (4-up, 8 pp/sheet), Octavo (8-up, 16 pp/sheet), or Sextodecimo (16-up, 32 pp/sheet).
    #[serde(default)]
    pub format: ImpositionFormat,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 64)))]
    pub sheets_per_signature: usize,
    pub balance_signatures: bool,
    /// Pad the final signature with blank sheets so every signature has the exact same
    /// `sheets_per_signature` count (e.g. `30 × 4` sheets instead of `29 × 4 + 1 × 3`).
    #[serde(default)]
    pub uniform_signatures: bool,
    /// Optional explicit sheets-per-signature schedule (e.g. `[4, 4, 4, 3]`), overriding `sheets_per_signature` + `balance_signatures`.
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(schema_with = "custom_signatures_schema")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub custom_signatures: Option<Vec<usize>>,
    pub flip_edge: FlipEdge,
    /// Duplex vs manual single-sided printing order.
    #[serde(default)]
    pub duplex_mode: DuplexMode,
    /// For `manual_duplex` and `backs_only`, reverse back-side order so re-fed paper stacks match front-to-back.
    #[serde(default = "default_true")]
    pub reverse_manual_backs: bool,
    /// Total inward creep compensation (mm) from outermost bifolium (0) to innermost bifolium (`creep_mm`).
    /// Applied when `creep_mode` is `manual`.
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 15.0)))]
    pub creep_mm: f64,
    /// `manual` applies `creep_mm`; `auto` derives the total from the paper caliper and the plan.
    #[serde(default)]
    pub creep_mode: CreepMode,
    /// Back-side registration calibration offsets (mm).
    #[cfg_attr(feature = "schemars", schemars(range(min = -25.0, max = 25.0)))]
    pub back_offset_x_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = -25.0, max = 25.0)))]
    pub back_offset_y_mm: f64,
    /// Outer non-printing margin inset (mm) around the sheet perimeter.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 40.0)))]
    pub sheet_margin_mm: f64,
    /// True 1:1 (`original`) vs proportional cell fit (`fit`).
    #[serde(default)]
    pub scaling_mode: ScalingMode,
    /// Hug spine/head folds (`spine_aligned`) vs center inside each cell (`centered`).
    #[serde(default)]
    pub page_positioning: PagePositioning,
    pub fold_marks: bool,
    pub trim_marks: bool,
    pub collation_marks: bool,
    /// Print subtle head/tail spine boundary ticks along the outer spine fold.
    #[serde(default)]
    pub spine_bounds_marks: bool,
    /// Ink tone/strength for bindery marks (`black`, `dark_gray`, or `light_gray`).
    #[serde(default)]
    pub mark_tone: MarkTone,
    /// Stroke style for fold, trim, and spine-bound guide lines (`solid`, `dashed`, or `dotted`).
    #[serde(default)]
    pub mark_line_style: MarkLineStyle,
    /// Needle-station and kettle-stitch sewing guides along the signature fold.
    #[serde(default)]
    pub sewing_marks: SewingMarksSpec,
    /// Physical page progression direction (`ltr` = left-bound, `rtl` = right-bound).
    #[serde(default)]
    pub page_direction: PageDirection,
    /// Where printer padding blank pages are placed relative to the book's text.
    #[serde(default)]
    pub blank_placement: BlankPlacement,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very front of the first signature.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 8)))]
    pub front_flyleaves: usize,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very back of the last signature.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 8)))]
    pub back_flyleaves: usize,
    /// Optional 1-based source page range filter for test prints or reprints (e.g. `"1-16"` or `"1-8, 25-32"`).
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page_range: Option<String>,
    /// Quarter turn applied to imported PDF source pages before placement (ignored for EPUB).
    #[serde(default)]
    pub source_rotation: SourceRotation,
}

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

    /// Whether the back PDF page must be pre-rotated 180° to come out upright after the printer's duplex flip.
    ///
    /// Horizontal book-turn flipping rotates around the vertical axis (length `sheet_height_mm`):
    /// - Landscape (`W >= H`): vertical axis is the SHORT edge → `ShortEdge` is upright, `LongEdge` rotates 180°.
    /// - Portrait  (`H > W`):  vertical axis is the LONG  edge → `LongEdge` is upright, `ShortEdge` rotates 180°.
    pub fn back_needs_180_rotation(&self) -> bool {
        let is_portrait = self.sheet_height_mm > self.sheet_width_mm;
        match self.flip_edge {
            FlipEdge::LongEdge => !is_portrait,
            FlipEdge::ShortEdge => is_portrait,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.sheet_width_mm.is_finite()
            || !(SHEET_DIM_MIN_MM..=SHEET_DIM_MAX_MM).contains(&self.sheet_width_mm)
        {
            return Err(format!(
                "sheet_width_mm must be between {SHEET_DIM_MIN_MM} and {SHEET_DIM_MAX_MM} mm (got {})",
                format_f64_compact(self.sheet_width_mm)
            ));
        }
        if !self.sheet_height_mm.is_finite()
            || !(SHEET_DIM_MIN_MM..=SHEET_DIM_MAX_MM).contains(&self.sheet_height_mm)
        {
            return Err(format!(
                "sheet_height_mm must be between {SHEET_DIM_MIN_MM} and {SHEET_DIM_MAX_MM} mm (got {})",
                format_f64_compact(self.sheet_height_mm)
            ));
        }
        if !(SHEETS_PER_SIG_MIN..=MAX_SHEETS_PER_SIGNATURE).contains(&self.sheets_per_signature) {
            return Err(format!(
                "sheets_per_signature must be between 1 and {MAX_SHEETS_PER_SIGNATURE} (got {})",
                self.sheets_per_signature
            ));
        }
        if let Some(ref custom) = self.custom_signatures {
            if custom.is_empty() || custom.len() > MAX_CUSTOM_SIGNATURES {
                return Err(format!(
                    "custom_signatures must contain between 1 and {MAX_CUSTOM_SIGNATURES} signature entries (got {}); pass null to return to automatic signatures",
                    custom.len()
                ));
            }
            for (idx, &sheets) in custom.iter().enumerate() {
                if !(SHEETS_PER_SIG_MIN..=MAX_SHEETS_PER_SIGNATURE).contains(&sheets) {
                    return Err(format!(
                        "custom_signatures[{idx}] must be between 1 and {MAX_SHEETS_PER_SIGNATURE} (got {sheets})"
                    ));
                }
            }
        }
        if !self.creep_mm.is_finite() || !(0.0..=MAX_CREEP_MM).contains(&self.creep_mm) {
            return Err(format!(
                "creep_mm must be between 0 and {} mm (got {})",
                format_f64_compact(MAX_CREEP_MM),
                format_f64_compact(self.creep_mm)
            ));
        }
        if !self.back_offset_x_mm.is_finite()
            || !(BACK_OFFSET_MIN_MM..=BACK_OFFSET_MAX_MM).contains(&self.back_offset_x_mm)
        {
            return Err(format!(
                "back_offset_x_mm must be between {BACK_OFFSET_MIN_MM} and {BACK_OFFSET_MAX_MM} mm (got {})",
                format_f64_compact(self.back_offset_x_mm)
            ));
        }
        if !self.back_offset_y_mm.is_finite()
            || !(BACK_OFFSET_MIN_MM..=BACK_OFFSET_MAX_MM).contains(&self.back_offset_y_mm)
        {
            return Err(format!(
                "back_offset_y_mm must be between {BACK_OFFSET_MIN_MM} and {BACK_OFFSET_MAX_MM} mm (got {})",
                format_f64_compact(self.back_offset_y_mm)
            ));
        }
        if !self.sheet_margin_mm.is_finite()
            || !(SHEET_MARGIN_MIN_MM..=SHEET_MARGIN_MAX_MM).contains(&self.sheet_margin_mm)
        {
            return Err(format!(
                "sheet_margin_mm must be between {SHEET_MARGIN_MIN_MM} and {SHEET_MARGIN_MAX_MM} mm (got {})",
                format_f64_compact(self.sheet_margin_mm)
            ));
        }
        let (cols, rows) = self.format.grid_dims();
        let min_cell_w = self.sheet_width_mm / cols as f64;
        let min_cell_h = if rows == 1 {
            self.sheet_height_mm * 0.5
        } else {
            self.sheet_height_mm / rows as f64
        };
        if self.sheet_margin_mm >= min_cell_w.min(min_cell_h) - 5.0 {
            return Err(format!(
                "sheet_margin_mm ({:.1} mm) leaves too little printable cell space on a {:.1}×{:.1} mm sheet",
                self.sheet_margin_mm, self.sheet_width_mm, self.sheet_height_mm
            ));
        }
        self.sewing_marks.validate()?;
        if self.front_flyleaves > MAX_FLYLEAVES {
            return Err(format!(
                "front_flyleaves must be between 0 and {MAX_FLYLEAVES} (got {})",
                self.front_flyleaves
            ));
        }
        if self.back_flyleaves > MAX_FLYLEAVES {
            return Err(format!(
                "back_flyleaves must be between 0 and {MAX_FLYLEAVES} (got {})",
                self.back_flyleaves
            ));
        }
        if let Some(ref raw) = self.page_range {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                validate_page_range_syntax(trimmed)?;
            }
        }
        Ok(())
    }
}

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
            flip_edge: FlipEdge::ShortEdge,
            duplex_mode: DuplexMode::Duplex,
            reverse_manual_backs: true,
            creep_mm: 0.0,
            creep_mode: CreepMode::Manual,
            back_offset_x_mm: 0.0,
            back_offset_y_mm: 0.0,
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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SignaturePlan {
    pub logical_pages: usize,
    pub padded_pages: usize,
    pub blank_pages: usize,
    #[serde(default = "default_folio_pages_per_sheet")]
    pub pages_per_sheet: usize,
    #[serde(default)]
    pub front_flyleaf_pages: usize,
    #[serde(default)]
    pub back_flyleaf_pages: usize,
    #[serde(default)]
    pub leading_blank_pages: usize,
    #[serde(default)]
    pub trailing_blank_pages: usize,
    pub total_sheets: usize,
    /// Number of folded sheets per signature (each sheet = `pages_per_sheet` pages: 4 Folio, 8 Quarto, 16 Octavo, 32 Sextodecimo).
    pub sheets_per_sig: Vec<usize>,
}

/// One parsed 1-based page range entry (`start..=end`, where `end = None` extends to the last page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageRangeSegment {
    pub(crate) start: usize,
    pub(crate) end: Option<usize>,
}

/// Parses and validates the syntax of a 1-based page range string such as `"1-16"` or `"1-8, 25-32, 40-"`.
pub(crate) fn parse_page_range_segments(raw: &str) -> Result<Vec<PageRangeSegment>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("page_range cannot be empty".into());
    }
    let mut segments = Vec::new();
    for part in trimmed.split(',') {
        let tok = part.trim();
        if tok.is_empty() {
            return Err(format!("page_range '{raw}' contains an empty range entry"));
        }
        if let Some((start_s, end_s)) = tok.split_once('-') {
            let start: usize = start_s.trim().parse().map_err(|_| {
                format!("page_range '{raw}': invalid start page '{start_s}' in '{tok}'")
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
                    format!("page_range '{raw}': invalid end page '{end_s}' in '{tok}'")
                })?;
                if end < start {
                    return Err(format!(
                        "page_range '{raw}': end page {end} is smaller than start page {start}"
                    ));
                }
                Some(end)
            };
            segments.push(PageRangeSegment { start, end });
        } else {
            let single: usize = tok
                .parse()
                .map_err(|_| format!("page_range '{raw}': invalid page number '{tok}'"))?;
            if single == 0 {
                return Err(format!(
                    "page_range '{raw}': page numbers are 1-based (got 0)"
                ));
            }
            segments.push(PageRangeSegment {
                start: single,
                end: Some(single),
            });
        }
    }
    Ok(segments)
}

/// Validates syntax of a 1-based page range string such as `"1-16"` or `"1-8, 25-32, 40-"`.
pub fn validate_page_range_syntax(raw: &str) -> Result<(), String> {
    parse_page_range_segments(raw).map(|_| ())
}
