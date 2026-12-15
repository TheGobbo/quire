//! Actual printed cells in grid order, after choosing a side and its templates.
use super::cells::{self, is_depth, is_page, row_order, valid_address};
use crate::packing::signatures::matches_selection;
use vstd::prelude::*;

include!("../src/impose/fold/assembly.rs");

verus! {
    pub(crate) open spec fn fits(pages: CellPages, n: usize) -> bool {
        match pages {
            CellPages::Reading { offset, .. } => offset + n <= usize::MAX,
            CellPages::Signature => true,
        }
    }

    pub(crate) open spec fn printable(
        ts: Seq<FoldCellTemplate>, cols: usize, pps: usize, n: usize, sheet: usize, pages: CellPages,
    ) -> bool {
        &&& fits(pages, n)
        &&& row_order(ts, cols as int)
        &&& forall|i: int| 0 <= i < ts.len() ==> valid_address(#[trigger] ts[i], n, pps, sheet)
    }

    // Both arrays passed to the builder meet its preconditions for every sheet.
    pub(crate) proof fn either_side(
        front: Seq<FoldCellTemplate>, back: Seq<FoldCellTemplate>, is_back: bool,
        cols: usize, rows: usize, pps: usize, n: usize, sheets: usize, sheet: usize,
        pages: CellPages,
    )
        requires
            cells::grid(front, cols as int, rows as int),
            cells::grid(back, cols as int, rows as int),
            cells::entries(front + back, pps as int / 2),
            n == sheets * (pps as int / 2) * 2, sheet < sheets,
            fits(pages, n),
        ensures printable(if is_back { back } else { front }, cols, pps, n, sheet, pages),
    {
        let ts = if is_back { back } else { front };
        assert forall|i: int| 0 <= i < ts.len() implies valid_address(#[trigger] ts[i], n, pps, sheet) by {
            let j = if is_back { front.len() + i } else { i };
            cells::each_cell_is_valid(front + back, n, pps, sheets, j, sheet);
        }
    }

    pub(crate) open spec fn numbered(pages: CellPages, local: usize, page: Option<usize>) -> bool {
        match pages {
            CellPages::Signature => page == Some(local),
            CellPages::Reading { offset, content_start, logical_pages } =>
                matches_selection(offset + local, content_start, logical_pages, page),
        }
    }

    pub(crate) open spec fn assigned(
        t: FoldCellTemplate, pps: usize, n: usize, sheet: usize, pages: CellPages, c: SheetCell,
    ) -> bool {
        &&& c.rotate_180 == t.rotate_180
        &&& is_depth(t, pps, c.leaf_depth)
        &&& exists|local: usize| #[trigger] is_page(t, n, pps, sheet, local)
            && numbered(pages, local, c.page)
    }

    pub(crate) open spec fn position(t: FoldCellTemplate, cols: usize, rtl: bool) -> int {
        t.row * cols + if rtl { cols - 1 - t.col } else { t.col as int }
    }

    pub(crate) open spec fn placed(
        ts: Seq<FoldCellTemplate>, cols: usize, rtl: bool, pps: usize, n: usize, sheet: usize,
        pages: CellPages, cells: Seq<SheetCell>,
    ) -> bool {
        forall|i: int| 0 <= i < cells.len() ==> {
            let c = #[trigger] cells[i];
            let slot = ts[i];
            let j = position(slot, cols, rtl);
            let t = ts[j];
            &&& 0 <= j < ts.len()
            &&& c.col == slot.col && c.row == slot.row
            &&& assigned(t, pps, n, sheet, pages, c)
        }
    }

    // Reflection is its own inverse. A template and its printed cell agree
    // on the row, with the same column for LTR and the opposite one for RTL.
    pub(crate) proof fn reflection(ts: Seq<FoldCellTemplate>, cols: usize, rtl: bool, i: int)
        requires row_order(ts, cols as int), 0 <= i < ts.len(),
        ensures ({
            let j = position(ts[i], cols, rtl);
            &&& 0 <= j < ts.len()
            &&& position(ts[j], cols, rtl) == i
            &&& ts[j].row == ts[i].row
            &&& if rtl { ts[j].col + ts[i].col + 1 == cols } else { ts[j].col == ts[i].col }
        }),
    {
        let j = position(ts[i], cols, rtl);
        let x = if rtl { cols - 1 - ts[i].col } else { ts[i].col as int };
        assert(0 <= j < ts.len());
        let a = ts[i];
        let b = ts[j];
        assert(a.row == b.row) by (nonlinear_arith)
            requires a.row * cols + x == b.row * cols + b.col,
                0 <= x < cols, b.col < cols;
    }

    // Every output satisfying the builder contract has the requested page
    // at the template's physical position and orientation.
    pub(crate) open spec fn prints(
        ts: Seq<FoldCellTemplate>, cols: usize, rtl: bool, pps: usize, n: usize, sheet: usize,
        pages: CellPages, t: FoldCellTemplate, page: Option<usize>,
    ) -> bool {
        let j = position(t, cols, rtl);
        &&& printable(ts, cols, pps, n, sheet, pages)
        &&& 0 <= j < ts.len()
        &&& forall|out: Seq<SheetCell>| out.len() == ts.len() &&
            #[trigger] placed(ts, cols, rtl, pps, n, sheet, pages, out) ==> {
                let c = out[j];
                &&& c.row == t.row
                &&& if rtl { c.col + t.col + 1 == cols } else { c.col == t.col }
                &&& c.rotate_180 == t.rotate_180
                &&& is_depth(t, pps, c.leaf_depth)
                &&& c.page == page
            }
    }

    pub(crate) proof fn printed_position(
        ts: Seq<FoldCellTemplate>, cols: usize, rtl: bool, pps: usize, n: usize, sheet: usize,
        pages: CellPages, i: int, local: usize, page: Option<usize>,
    )
        requires
            printable(ts, cols, pps, n, sheet, pages),
            0 <= i < ts.len(), is_page(ts[i], n, pps, sheet, local),
            numbered(pages, local, page),
        ensures prints(ts, cols, rtl, pps, n, sheet, pages, ts[i], page),
    {
        reflection(ts, cols, rtl, i);
        let t = ts[i];
        let j = position(t, cols, rtl);
        assert forall|out: Seq<SheetCell>| out.len() == ts.len() &&
            #[trigger] placed(ts, cols, rtl, pps, n, sheet, pages, out) implies out[j].page == page by {
            let p = choose|p: usize| #[trigger] is_page(t, n, pps, sheet, p)
                && numbered(pages, p, out[j].page);
            cells::unique_page(n, pps, local, p, t, sheet);
        }
    }
}
