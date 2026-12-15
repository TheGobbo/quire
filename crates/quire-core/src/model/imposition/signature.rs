#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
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
    /// Place every whole blank leaf at the front of the book so page 1 starts on a recto; an odd leftover blank page goes at the back.
    AllAtFront,
}

#[cfg(not(verus_keep_ghost))]
fn default_folio_pages_per_sheet() -> usize {
    4
}

/// `minimum_sheets` fits the selected pages and flyleaves before any gathering
/// padding. `sheets_per_sig` lists the folded sheets in each actual gathering.
/// Each sheet holds `pages_per_sheet` pages (4 Folio, 8 Quarto, 16 Octavo, 32 Sextodecimo).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SignaturePlan {
    pub logical_pages: usize,
    // Zero-based source page for each logical position in an explicit, valid range.
    // Repetitions are intentional. Without a mapping, positions follow the source in order.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub source_page_indices: Option<Vec<usize>>,
    pub padded_pages: usize,
    pub blank_pages: usize,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default = "default_folio_pages_per_sheet")
    )]
    pub pages_per_sheet: usize,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub front_flyleaf_pages: usize,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub back_flyleaf_pages: usize,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub leading_blank_pages: usize,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub trailing_blank_pages: usize,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub minimum_sheets: usize,
    pub total_sheets: usize,
    pub sheets_per_sig: Vec<usize>,
}

impl SignaturePlan {
    /// Zero-based offset of the first reading page in the padded book.
    #[cfg_attr(verus_keep_ghost, verus_spec(start =>
        requires self.front_flyleaf_pages + self.leading_blank_pages <= usize::MAX,
        ensures start == first_page(*self),
    ))]
    pub(crate) fn content_start(&self) -> usize {
        self.front_flyleaf_pages + self.leading_blank_pages
    }

    /// A repeated source page still has a separate logical index for every copy.
    #[cfg_attr(verus_keep_ghost, verus_spec(source =>
        requires indexed(*self), logical < self.logical_pages,
        ensures resolves(*self, logical, source),
    ))]
    pub(crate) fn source_page_index(&self, logical: usize) -> usize {
        match &self.source_page_indices {
            Some(pages) => pages[logical],
            None => logical,
        }
    }
}
