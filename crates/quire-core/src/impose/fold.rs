use crate::model::{DuplexMode, ImpositionFormat, ImpositionSpec, PageDirection, SignaturePlan};

/// Which half of a signature's pages on sheet `s` a fold cell draws from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetHalf {
    /// First half of the signature's pages on sheet `s`: `half_pages * s + offset`.
    Front,
    /// Second half of the signature's pages on sheet `s`: `sig_pages - half_pages - half_pages * s + offset`.
    Back,
}

/// Declarative template for one cell on a left-bound (`ltr`) printed sheet side.
/// Right-bound (`rtl`) imposition mirrors `col -> cols - 1 - col` automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldCellTemplate {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub half: SheetHalf,
    pub offset: usize,
}

impl FoldCellTemplate {
    /// Returns the 0-based page index inside a signature of `sig_pages` pages for sheet `s`.
    pub const fn sig_page(self, sig_pages: usize, pages_per_sheet: usize, s: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => half * s + self.offset,
            SheetHalf::Back => sig_pages - half - half * s + self.offset,
        }
    }

    /// Returns the nested leaf depth within a single folded sheet (`0` = outermost leaf).
    pub const fn leaf_depth(self, pages_per_sheet: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => self.offset / 2,
            SheetHalf::Back => (half - 1 - self.offset) / 2,
        }
    }
}

/// Single declarative geometry table for a sewn-signature fold format.
/// Drives page ordering, fold/trim/collation/sewing marks, diagnostics descriptions, and Studio preview.
#[derive(Debug, Clone, Copy)]
pub struct FoldLayout {
    pub format: ImpositionFormat,
    pub cols: usize,
    pub rows: usize,
    pub pages_per_sheet: usize,
    /// Paper layers wrapped by the spine fold (doubles for every fold made before the spine fold).
    pub spine_fold_layers: usize,
    pub cell_desc_short: &'static str,
    pub cell_desc_long: &'static str,
    /// Vertical fold axes as fractions of `sheet_width_mm`.
    pub vertical_fold_fracs: &'static [f64],
    /// Vertical spine fold axes (subset of `vertical_fold_fracs` where sheets are sewn/trimmed along spines).
    pub spine_fold_fracs: &'static [f64],
    /// Horizontal fold axes as fractions of `sheet_height_mm`.
    pub horizontal_fold_fracs: &'static [f64],
    /// Primary outer spine fold X fraction for left-bound (`ltr`) signatures.
    pub primary_spine_frac_ltr: f64,
    /// Primary outer spine fold X fraction for right-bound (`rtl`) signatures.
    pub primary_spine_frac_rtl: f64,
    /// Whether the innermost signature centerfold valley appears on the BACK side (`true` for Folio, `false` for Quarto/Octavo/Sextodecimo).
    pub centerfold_is_back: bool,
    /// Grid row holding the signature centerfold valley for `SewingMarksMode::SignatureCenter`.
    pub centerfold_row: usize,
    pub front_cells_ltr: &'static [FoldCellTemplate],
    pub back_cells_ltr: &'static [FoldCellTemplate],
}

const FOLIO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
];

const FOLIO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 0,
    },
];

const QUARTO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 3,
    },
];

const QUARTO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
];

const OCTAVO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 3,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 4,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 7,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 4,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 7,
    },
];

const OCTAVO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 6,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 5,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 6,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 5,
    },
];

const SEXTODECIMO_FRONT_LTR: &[FoldCellTemplate] = &[
    // Row 0 (bottom, upright): (col 0..3) = pages 8, 25, 32, 1
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 7,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 8,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 15,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    // Row 1 (head-to-head upside down): (col 0..3) = pages 9, 24, 17, 16 (centerfold 16|17 at x=0.75)
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 8,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 7,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 15,
    },
    // Row 2 (upright): (col 0..3) = pages 12, 21, 20, 13
    FoldCellTemplate {
        col: 0,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 11,
    },
    FoldCellTemplate {
        col: 1,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 4,
    },
    FoldCellTemplate {
        col: 2,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 3,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 12,
    },
    // Row 3 (head-to-head upside down): (col 0..3) = pages 5, 28, 29, 4
    FoldCellTemplate {
        col: 0,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 4,
    },
    FoldCellTemplate {
        col: 1,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 11,
    },
    FoldCellTemplate {
        col: 2,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 12,
    },
    FoldCellTemplate {
        col: 3,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 3,
    },
];

const SEXTODECIMO_BACK_LTR: &[FoldCellTemplate] = &[
    // Row 0 (bottom, upright): (col 0..3) = pages 2, 31, 26, 7
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 14,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 9,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 6,
    },
    // Row 1 (head-to-head upside down): (col 0..3) = pages 15, 18, 23, 10
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 14,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 6,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 9,
    },
    // Row 2 (upright): (col 0..3) = pages 14, 19, 22, 11
    FoldCellTemplate {
        col: 0,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 13,
    },
    FoldCellTemplate {
        col: 1,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 2,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 5,
    },
    FoldCellTemplate {
        col: 3,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 10,
    },
    // Row 3 (head-to-head upside down): (col 0..3) = pages 3, 30, 27, 6
    FoldCellTemplate {
        col: 0,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 1,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 13,
    },
    FoldCellTemplate {
        col: 2,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 10,
    },
    FoldCellTemplate {
        col: 3,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 5,
    },
];

static FOLIO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Folio,
    cols: 2,
    rows: 1,
    pages_per_sheet: 4,
    spine_fold_layers: 1,
    cell_desc_short: "half of sheet",
    cell_desc_long: "half of the configured imposition sheet",
    vertical_fold_fracs: &[0.5],
    spine_fold_fracs: &[0.5],
    horizontal_fold_fracs: &[],
    primary_spine_frac_ltr: 0.5,
    primary_spine_frac_rtl: 0.5,
    centerfold_is_back: true,
    centerfold_row: 0,
    front_cells_ltr: FOLIO_FRONT_LTR,
    back_cells_ltr: FOLIO_BACK_LTR,
};

static QUARTO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Quarto,
    cols: 2,
    rows: 2,
    pages_per_sheet: 8,
    spine_fold_layers: 2,
    cell_desc_short: "quarter of sheet (Quarto 2×2)",
    cell_desc_long: "a quarter of the configured Quarto sheet (2×2)",
    vertical_fold_fracs: &[0.5],
    spine_fold_fracs: &[0.5],
    horizontal_fold_fracs: &[0.5],
    primary_spine_frac_ltr: 0.5,
    primary_spine_frac_rtl: 0.5,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: QUARTO_FRONT_LTR,
    back_cells_ltr: QUARTO_BACK_LTR,
};

static OCTAVO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Octavo,
    cols: 4,
    rows: 2,
    pages_per_sheet: 16,
    spine_fold_layers: 4,
    cell_desc_short: "eighth of sheet (Octavo 4×2)",
    cell_desc_long: "an eighth of the configured Octavo sheet (4×2)",
    vertical_fold_fracs: &[0.25, 0.5, 0.75],
    spine_fold_fracs: &[0.25, 0.75],
    horizontal_fold_fracs: &[0.5],
    primary_spine_frac_ltr: 0.75,
    primary_spine_frac_rtl: 0.25,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: OCTAVO_FRONT_LTR,
    back_cells_ltr: OCTAVO_BACK_LTR,
};

static SEXTODECIMO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Sextodecimo,
    cols: 4,
    rows: 4,
    pages_per_sheet: 32,
    spine_fold_layers: 8,
    cell_desc_short: "sixteenth of sheet (Sextodecimo 4×4)",
    cell_desc_long: "a sixteenth of the configured Sextodecimo sheet (4×4)",
    vertical_fold_fracs: &[0.25, 0.5, 0.75],
    spine_fold_fracs: &[0.25, 0.75],
    horizontal_fold_fracs: &[0.25, 0.5, 0.75],
    primary_spine_frac_ltr: 0.75,
    primary_spine_frac_rtl: 0.25,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: SEXTODECIMO_FRONT_LTR,
    back_cells_ltr: SEXTODECIMO_BACK_LTR,
};

impl FoldLayout {
    pub const fn primary_spine_frac(&self, dir: PageDirection) -> f64 {
        match dir {
            PageDirection::Ltr => self.primary_spine_frac_ltr,
            PageDirection::Rtl => self.primary_spine_frac_rtl,
        }
    }

    pub const fn side_templates(&self, is_back: bool) -> &'static [FoldCellTemplate] {
        if is_back {
            self.back_cells_ltr
        } else {
            self.front_cells_ltr
        }
    }
}

impl ImpositionFormat {
    /// Returns the single declarative geometry table for this fold format.
    pub const fn layout(self) -> &'static FoldLayout {
        match self {
            Self::Folio => &FOLIO_LAYOUT,
            Self::Quarto => &QUARTO_LAYOUT,
            Self::Octavo => &OCTAVO_LAYOUT,
            Self::Sextodecimo => &SEXTODECIMO_LAYOUT,
        }
    }
}

/// One grid cell on an imposed sheet side (driven by `FoldLayout`).
///
/// `col` runs left-to-right (`0..cols`), `row` runs bottom-to-top (`0` = bottom row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetCell {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub leaf_depth: usize,
    pub page: Option<usize>,
}

/// One physical printed sheet side (Front or Back) carrying all placed page cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSide {
    pub sig_index: usize,
    pub sheet_in_sig: usize,
    pub sheets_in_sig: usize,
    pub is_back: bool,
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<SheetCell>,
}

/// Builds the ordered `(row, col)` cells for one printed side of sheet `s` in a `k`-sheet signature.
pub(super) fn build_side_cells_from_layout(
    layout: &FoldLayout,
    page_direction: PageDirection,
    sig_pages: usize,
    sheet_in_sig: usize,
    is_back: bool,
    mut map_page: impl FnMut(usize) -> Option<usize>,
) -> Vec<SheetCell> {
    let templates = layout.side_templates(is_back);
    let mut cells: Vec<SheetCell> = templates
        .iter()
        .map(|t| {
            let col = match page_direction {
                PageDirection::Ltr => t.col,
                PageDirection::Rtl => layout.cols - 1 - t.col,
            };
            let local = t.sig_page(sig_pages, layout.pages_per_sheet, sheet_in_sig);
            SheetCell {
                col,
                row: t.row,
                rotate_180: t.rotate_180,
                leaf_depth: t.leaf_depth(layout.pages_per_sheet),
                page: map_page(local),
            }
        })
        .collect();
    cells.sort_by_key(|c| (c.row, c.col));
    cells
}

/// Generates the full interleaved sequence of `SheetSide`s (Front, Back, Front, Back, …)
/// for any `ImpositionFormat` in either left-bound (`ltr`) or right-bound (`rtl`) order,
/// driven directly by `ImpositionFormat::layout()`.
pub fn build_sheet_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
) -> Vec<SheetSide> {
    let mut sides = Vec::with_capacity(plan.total_sheets * 2);
    sides.extend(planned_sides(plan, format, page_direction, None));
    sides
}

/// Stream sides for preflight. A reprint skips other signatures before
/// allocating their cells, but their page spans still contribute to the offset.
pub(super) fn planned_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
    signature_1based: Option<usize>,
) -> impl Iterator<Item = SheetSide> + '_ {
    let layout = format.layout();
    let mut offset = 0;
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content = content_start..content_start + plan.logical_pages;
    plan.sheets_per_sig
        .iter()
        .enumerate()
        .flat_map(move |(sig_index, &count)| {
            let sig_pages = count * layout.pages_per_sheet;
            let start = offset;
            offset += sig_pages;
            let included = signature_1based.is_none_or(|chosen| sig_index + 1 == chosen);
            let sides = if included { count * 2 } else { 0 };
            let content = content.clone();
            (0..sides).map(move |side| {
                let sheet_in_sig = side / 2;
                let is_back = side % 2 == 1;
                let cells = build_side_cells_from_layout(
                    layout,
                    page_direction,
                    sig_pages,
                    sheet_in_sig,
                    is_back,
                    |local| {
                        let global = start + local;
                        content.contains(&global).then(|| global - content.start)
                    },
                );
                SheetSide {
                    sig_index,
                    sheet_in_sig,
                    sheets_in_sig: count,
                    is_back,
                    cols: layout.cols,
                    rows: layout.rows,
                    cells,
                }
            })
        })
}

/// Orders interleaved `[F0, B0, F1, B1, ...]` sheet sides according to `DuplexMode`
/// and optional 1-based `signature_index` filter.
pub fn order_sides_for_output(
    all_sides: Vec<SheetSide>,
    duplex_mode: DuplexMode,
    reverse_manual_backs: bool,
    signature_index: Option<usize>,
) -> Vec<SheetSide> {
    let filtered: Vec<SheetSide> = match signature_index {
        Some(sig_1based) => all_sides
            .into_iter()
            .filter(|s| s.sig_index + 1 == sig_1based)
            .collect(),
        None => all_sides,
    };

    match duplex_mode {
        DuplexMode::Duplex => filtered,
        DuplexMode::FrontsOnly => filtered.into_iter().filter(|s| !s.is_back).collect(),
        DuplexMode::BacksOnly => {
            let mut backs: Vec<SheetSide> = filtered.into_iter().filter(|s| s.is_back).collect();
            if reverse_manual_backs {
                backs.reverse();
            }
            backs
        }
        DuplexMode::ManualDuplex => {
            let mut fronts = Vec::with_capacity(filtered.len() / 2);
            let mut backs = Vec::with_capacity(filtered.len() / 2);
            for s in filtered {
                if s.is_back {
                    backs.push(s);
                } else {
                    fronts.push(s);
                }
            }
            if reverse_manual_backs {
                backs.reverse();
            }
            fronts.extend(backs);
            fronts
        }
    }
}

/// Returns the X coordinate of the signature's primary outer spine fold on the bottom row.
pub(super) fn primary_spine_fold_x(spec: &ImpositionSpec, sheet_w: f64) -> f64 {
    sheet_w * spec.format.layout().primary_spine_frac(spec.page_direction)
}

/// Creep shift (in the same unit as `total_creep`) between two adjacent bifolia of a signature
/// whose largest gathering has `max_sheets_in_sig` sheets of `format`.
pub(super) fn creep_step(
    total_creep: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let total_bifolia = max_sheets_in_sig.max(1) * format.spine_fold_layers();
    if total_bifolia <= 1 {
        return 0.0;
    }
    total_creep / (total_bifolia - 1) as f64
}

/// Nesting index of the bifolium that holds a leaf at `leaf_depth` on sheet `sheet_in_sig` of a
/// signature of `format`: `0` is the outermost bifolium, and the index grows toward the centerfold.
pub(super) fn bifolium_index(
    sheet_in_sig: usize,
    leaf_depth: usize,
    format: ImpositionFormat,
) -> usize {
    sheet_in_sig * format.spine_fold_layers() + leaf_depth
}

/// Creep shift of every bifolium of the largest signature, outermost first: entry `i` is the shift
/// `cell_creep` gives the bifolium with `bifolium_index` `i`. The ladder starts at `0` and ends at
/// `total_creep`. It holds `max_sheets_in_sig * spine_fold_layers` entries, at most
/// `MAX_SHEETS_PER_SIGNATURE * 8 = 512`.
pub(super) fn bifolium_creeps(
    total_creep: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> Vec<f64> {
    let step = creep_step(total_creep, max_sheets_in_sig, format);
    let count = max_sheets_in_sig.max(1) * format.spine_fold_layers();
    (0..count).map(|i| step * i as f64).collect()
}

/// Computes the horizontal creep shift (in the same unit as `total_creep`) for a cell at
/// `(sheet_in_sig, leaf_depth)` inside a signature whose largest gathering has `max_sheets_in_sig`
/// sheets of `format`. Each nested bifolium inside Quarto, Octavo, and Sextodecimo sheets shifts
/// individually by its true nesting depth from outside (`0`) to centerfold (`total_bifolia - 1`).
pub(super) fn cell_creep(
    total_creep: f64,
    sheet_in_sig: usize,
    leaf_depth: usize,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let bifolium_idx = bifolium_index(sheet_in_sig, leaf_depth, format);
    creep_step(total_creep, max_sheets_in_sig, format) * bifolium_idx as f64
}
