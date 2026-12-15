//! Check the actual static layouts, format dispatch and cell tables.
use crate::physical::folds_upright;
use vstd::prelude::*;

pub(crate) mod binding {
    use vstd::prelude::*;
    include!("../src/model/binding.rs");
    verus! {
        pub open spec fn dimensions(format: ImpositionFormat) -> (usize, usize) {
            match format {
                ImpositionFormat::Folio => (2, 1),
                ImpositionFormat::Quarto => (2, 2),
                ImpositionFormat::Octavo => (4, 2),
                ImpositionFormat::Sextodecimo => (4, 4),
            }
        }

        pub open spec fn capacity(format: ImpositionFormat) -> int {
            let dims = dimensions(format);
            2 * (dims.0 * dims.1)
        }
    }
}

include!("../src/impose/fold/layout.rs");

verus! {
    pub open spec fn templates(layout: FoldLayout, back: bool) -> Seq<FoldCellTemplate> {
        if back { layout.back_cells_ltr@ } else { layout.front_cells_ltr@ }
    }

    pub(crate) open spec fn filled(
        grid: FoldLayout, direction: PageDirection, back: bool, n: usize, sheet: usize,
        pages: CellPages, out: Seq<SheetCell>,
    ) -> bool {
        let ts = templates(grid, back);
        &&& out.len() == ts.len()
        &&& assembly::placed(ts, grid.cols, direction is Rtl, grid.pages_per_sheet, n, sheet, pages, out)
    }

    pub closed spec fn layout_for(layout: FoldLayout, format: ImpositionFormat) -> bool {
        &&& layout.format == format
        &&& (layout.cols, layout.rows) == binding::dimensions(format)
        &&& layout.pages_per_sheet == binding::capacity(format) == 4 * layout.spine_fold_layers
        &&& (layout.front_cells_ltr@, layout.back_cells_ltr@) == cells::tables(format)
    }

    pub(crate) open spec fn checked(layout: FoldLayout) -> bool {
        let front = layout.front_cells_ltr@;
        let back = layout.back_cells_ltr@;
        let cols = layout.cols as int;
        let rows = layout.rows as int;
        &&& layout.pages_per_sheet == 2 * (cols * rows) && layout.pages_per_sheet >= 2
        &&& cells::grid(front, cols, rows)
        &&& cells::grid(back, cols, rows)
        &&& cells::entries(front + back, cols * rows)
        &&& folds_upright(front + back, cols, rows)
    }

    pub(crate) proof fn format_matches(layout: FoldLayout, format: ImpositionFormat)
        requires layout_for(layout, format),
        ensures layout.format == format, layout.pages_per_sheet == binding::capacity(format),
    {}

    pub(crate) proof fn checked_format(layout: FoldLayout, format: ImpositionFormat)
        requires layout_for(layout, format),
        ensures checked(layout),
    {
        cells::all_formats(format);
    }
}
