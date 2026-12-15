use super::{
    CellPages, FoldCellTemplate, ImpositionFormat, PageDirection, SheetCell, assembly, cells,
};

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

#[cfg_attr(verus_keep_ghost, verifier::exec)]
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures layout_for(FOLIO_LAYOUT, ImpositionFormat::Folio),
))]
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
    front_cells_ltr: cells::FOLIO_FRONT_LTR,
    back_cells_ltr: cells::FOLIO_BACK_LTR,
};

#[cfg_attr(verus_keep_ghost, verifier::exec)]
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures layout_for(QUARTO_LAYOUT, ImpositionFormat::Quarto),
))]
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
    front_cells_ltr: cells::QUARTO_FRONT_LTR,
    back_cells_ltr: cells::QUARTO_BACK_LTR,
};

#[cfg_attr(verus_keep_ghost, verifier::exec)]
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures layout_for(OCTAVO_LAYOUT, ImpositionFormat::Octavo),
))]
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
    front_cells_ltr: cells::OCTAVO_FRONT_LTR,
    back_cells_ltr: cells::OCTAVO_BACK_LTR,
};

#[cfg_attr(verus_keep_ghost, verifier::exec)]
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures layout_for(SEXTODECIMO_LAYOUT, ImpositionFormat::Sextodecimo),
))]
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
    front_cells_ltr: cells::SEXTODECIMO_FRONT_LTR,
    back_cells_ltr: cells::SEXTODECIMO_BACK_LTR,
};

impl FoldLayout {
    pub const fn primary_spine_frac(&self, dir: PageDirection) -> f64 {
        match dir {
            PageDirection::Ltr => self.primary_spine_frac_ltr,
            PageDirection::Rtl => self.primary_spine_frac_rtl,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(ts =>
        ensures ts@ == templates(*self, is_back),
    ))]
    pub const fn side_templates(&self, is_back: bool) -> &'static [FoldCellTemplate] {
        if is_back {
            self.back_cells_ltr
        } else {
            self.front_cells_ltr
        }
    }

    /// Use the same side, binding direction and grid for preview and print.
    #[cfg_attr(verus_keep_ghost, verus_spec(cells =>
        requires assembly::printable(templates(*self, is_back), self.cols,
            self.pages_per_sheet, sig_pages, sheet_in_sig, pages),
        ensures filled(*self, direction, is_back, sig_pages, sheet_in_sig, pages, cells@),
    ))]
    pub(crate) fn side_cells(
        &self,
        is_back: bool,
        direction: PageDirection,
        sig_pages: usize,
        sheet_in_sig: usize,
        pages: CellPages,
    ) -> Vec<SheetCell> {
        assembly::assemble_cells(
            self.side_templates(is_back),
            self.cols,
            matches!(direction, PageDirection::Rtl),
            self.pages_per_sheet,
            sig_pages,
            sheet_in_sig,
            pages,
        )
    }
}

impl ImpositionFormat {
    /// Returns the single declarative geometry table for this fold format.
    #[cfg_attr(verus_keep_ghost, verus_spec(layout =>
        ensures layout_for(*layout, self), layout.format == self,
    ))]
    pub const fn layout(self) -> &'static FoldLayout {
        match self {
            Self::Folio => &FOLIO_LAYOUT,
            Self::Quarto => &QUARTO_LAYOUT,
            Self::Octavo => &OCTAVO_LAYOUT,
            Self::Sextodecimo => &SEXTODECIMO_LAYOUT,
        }
    }
}
