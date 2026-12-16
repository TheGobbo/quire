/// Reading / binding progression of physical pages across spreads and signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum PageDirection {
    /// Left-bound book (spine on the left; odd pages on the right; pages turn right-to-left).
    #[default]
    Ltr,
    /// Right-bound book (spine on the right; odd pages on the left; pages turn left-to-right).
    Rtl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(pps =>
        ensures pps == capacity(self), pps > 0, pps % 2 == 0,
    ))]
    pub const fn pages_per_sheet(self) -> usize {
        match self {
            Self::Folio => 4,
            Self::Quarto => 8,
            Self::Octavo => 16,
            Self::Sextodecimo => 32,
        }
    }

    /// Returns `(cols, rows)` of cells on each printed side of the physical sheet.
    #[cfg_attr(verus_keep_ghost, verus_spec(dims =>
        ensures dims == dimensions(self),
    ))]
    pub const fn grid_dims(self) -> (usize, usize) {
        match self {
            Self::Folio => (2, 1),
            Self::Quarto => (2, 2),
            Self::Octavo => (4, 2),
            Self::Sextodecimo => (4, 4),
        }
    }

    /// Paper layers wrapped by the spine fold.
    #[cfg_attr(verus_keep_ghost, verus_spec(layers =>
        ensures 4 * layers == capacity(self),
    ))]
    pub const fn spine_fold_layers(self) -> usize {
        match self {
            Self::Folio => 1,
            Self::Quarto => 2,
            Self::Octavo => 4,
            Self::Sextodecimo => 8,
        }
    }
}
