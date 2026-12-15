//! The lazy sequence of front and back sides of one signature.
use super::layout::{checked, checked_format, filled, layout_for, templates};
use super::{FoldCellTemplate, assembly};
use crate::packing::signatures as packing;
use crate::signature::first_page;
use vstd::prelude::*;
use vstd::std_specs::iter::IteratorSpec;

include!("../src/impose/fold/pairing.rs");

verus! {
    proof fn span_fits(sizes: Seq<usize>, pps: usize, index: usize, start: usize)
        requires
            index < sizes.len(), pps >= 2,
            packing::at_boundary(sizes, pps, index as int, start),
        ensures
            start + sizes[index as int] * pps == packing::offset(sizes, pps, index + 1) <= usize::MAX,
            2 * sizes[index as int] <= usize::MAX,
    {
        packing::step_fits(sizes, pps, index as int);
        assert(2 * sizes[index as int] <= sizes[index as int] * pps) by (nonlinear_arith)
            requires pps >= 2;
    }

    proof fn ready(
        grid: FoldLayout, back: bool, sheets: usize, n: usize, sheet: usize, pages: CellPages,
    )
        requires checked(grid), n == sheets * grid.pages_per_sheet, sheet < sheets, assembly::fits(pages, n),
        ensures assembly::printable(templates(grid, back), grid.cols, grid.pages_per_sheet, n, sheet, pages),
    {
        let pps = grid.pages_per_sheet;
        assert(n == sheets * (pps as int / 2) * 2) by (nonlinear_arith)
            requires n == sheets * pps, pps == 2 * (pps as int / 2);
        assembly::either_side(grid.front_cells_ltr@, grid.back_cells_ltr@, back, grid.cols, grid.rows,
            grid.pages_per_sheet, n, sheets, sheet, pages);
    }

    pub(crate) open spec fn face(
        grid: FoldLayout, direction: PageDirection, index: int, sheets: usize, n: usize,
        pages: CellPages, i: int, side: SheetSide,
    ) -> bool {
        &&& side.sig_index == index && side.sheets_in_sig == sheets
        &&& side.sheet_in_sig < sheets
        &&& i == 2 * side.sheet_in_sig + if side.is_back { 1int } else { 0 }
        &&& side.cols == grid.cols && side.rows == grid.rows
        &&& filled(grid, direction, side.is_back, n, side.sheet_in_sig, pages, side.cells@)
    }

    // Verus tracks which values the caller consumes from the lazy map.
    // Preflight may stop before requesting the rest of the signature.
    pub(crate) open spec fn paired(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan, index: int,
        out: Seq<SheetSide>, produced: Seq<bool>,
    ) -> bool {
        let sizes = plan.sheets_per_sig@;
        let sheets = sizes[index];
        let n = (sheets * grid.pages_per_sheet) as usize;
        let pages = CellPages::Reading {
            offset: packing::offset(sizes, grid.pages_per_sheet, index) as usize,
            content_start: first_page(plan) as usize, logical_pages: plan.logical_pages,
        };
        &&& out.len() == 2 * sheets
        &&& produced.len() == out.len()
        &&& forall|i: int| 0 <= i < out.len() && produced[i] ==>
            face(grid, direction, index, sheets, n, pages, i, #[trigger] out[i])
    }

    // Connect a chosen occurrence to the real sheet side at its print index.
    pub(crate) open spec fn carries(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan, index: int,
        sheet: usize, back: bool, t: FoldCellTemplate, page: usize,
    ) -> bool {
        let i = 2 * sheet + if back { 1int } else { 0 };
        let j = assembly::position(t, grid.cols, direction is Rtl);
        &&& 0 <= i < 2 * plan.sheets_per_sig@[index]
        &&& forall|out: Seq<SheetSide>, produced: Seq<bool>|
            #[trigger] paired(grid, direction, plan, index, out, produced)
            && produced[i] ==> {
                let side = out[i];
                &&& side.sig_index == index && side.sheet_in_sig == sheet && side.is_back == back
                &&& 0 <= j < side.cells.len()
                &&& side.cells@[j].page == Some(page)
            }
    }
}
