// The optional Verus target checks this module directly. Its predicates
// and the scope of the proof live in verification/fold.rs and verification/README.md.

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
    #[cfg_attr(verus_keep_ghost, verifier::nonlinear)]
    #[cfg_attr(verus_keep_ghost, verus_spec(p =>
        requires valid_address(self, sig_pages, pages_per_sheet, s),
        ensures is_page(self, sig_pages, pages_per_sheet, s, p),
    ))]
    pub const fn sig_page(self, sig_pages: usize, pages_per_sheet: usize, s: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => half * s + self.offset,
            SheetHalf::Back => sig_pages - half - half * s + self.offset,
        }
    }

    /// Reflecting a sheet swaps the binding edge and preserves its row.
    #[cfg_attr(verus_keep_ghost, verus_spec(col =>
        requires self.col < cols,
        ensures col < cols, col + self.col + 1 == cols,
    ))]
    pub(super) const fn mirrored_column(self, cols: usize) -> usize {
        cols - 1 - self.col
    }

    /// Returns the nested leaf depth within a single folded sheet (`0` = outermost leaf).
    #[cfg_attr(verus_keep_ghost, verus_spec(d =>
        requires self.offset < pages_per_sheet as int / 2,
        ensures is_depth(self, pages_per_sheet, d),
    ))]
    pub const fn leaf_depth(self, pages_per_sheet: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => self.offset / 2,
            SheetHalf::Back => (half - 1 - self.offset) / 2,
        }
    }
}

pub(super) const FOLIO_FRONT_LTR: &[FoldCellTemplate; 2] = &[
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

pub(super) const FOLIO_BACK_LTR: &[FoldCellTemplate; 2] = &[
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

pub(super) const QUARTO_FRONT_LTR: &[FoldCellTemplate; 4] = &[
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

pub(super) const QUARTO_BACK_LTR: &[FoldCellTemplate; 4] = &[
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

pub(super) const OCTAVO_FRONT_LTR: &[FoldCellTemplate; 8] = &[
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

pub(super) const OCTAVO_BACK_LTR: &[FoldCellTemplate; 8] = &[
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

pub(super) const SEXTODECIMO_FRONT_LTR: &[FoldCellTemplate; 16] = &[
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

pub(super) const SEXTODECIMO_BACK_LTR: &[FoldCellTemplate; 16] = &[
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
