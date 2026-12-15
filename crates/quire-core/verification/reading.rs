//! From a requested occurrence to its signature, sheet and cell.
//! `p` is the one-based source page in segment `i`. Both `k` in the
//! expanded selection and `local` in the padded signature are zero-based.
use crate::fold::assembly::{self, CellPages};
use crate::fold::cells;
use crate::fold::layout::{self, FoldLayout, binding::PageDirection};
use crate::fold::pairing;
use crate::packing::signatures as packing;
use crate::page_range::selection;
use crate::physical;
use vstd::prelude::*;

verus! {
    // The planner counts occurrences, including deliberate copies of a page.
    proof fn selected_occurrence(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize, pages: Vec<usize>,
        i: int, p: usize, sizes: Seq<usize>, start: usize, grid: FoldLayout, direction: PageDirection,
    )
        requires
            selection::exact(segments, total, limit, Ok(pages)),
            0 <= i < segments.len(),
            segments[i].start <= p <= selection::last(segments[i], total),
            layout::layout_for(grid, grid.format),
            start + pages.len() <= packing::offset(sizes, grid.pages_per_sheet, sizes.len() as int)
                <= usize::MAX,
        ensures ({
            let pps = grid.pages_per_sheet;
            let cols = grid.cols;
            let rows = grid.rows;
            let front = grid.front_cells_ltr@;
            let back = grid.back_cells_ltr@;
            let rtl = direction is Rtl;
            let cs = front + back;
            let k = selection::position(segments, total, i, p as int);
            &&& 0 <= k < pages.len()
            &&& pages@[k] + 1 == p
            &&& exists|sig: int, local: usize, cell: int, sheet: usize| {
                let n = (sizes[sig] * pps) as usize;
                let ts = if cell >= front.len() { back } else { front };
                &&& #[trigger] packing::maps_to(
                    sizes, pps, start, pages.len() as usize, sig, local, k as usize,
                )
                &&& 0 <= cell < cs.len() && sheet < sizes[sig]
                &&& cells::valid_address(cs[cell], n, pps, sheet)
                &&& cells::is_page(cs[cell], n, pps, sheet, local)
                &&& #[trigger] physical::reads_upright(
                    cs, cols as int, rows as int, cell, rtl, sizes[sig], sheet, local,
                )
                &&& assembly::prints(
                    ts, cols, rtl, pps, n, sheet, CellPages::Signature, cs[cell], Some(local),
                )
                &&& assembly::prints(
                    ts, cols, rtl, pps, n, sheet,
                    CellPages::Reading {
                        offset: packing::offset(sizes, pps, sig) as usize,
                        content_start: start, logical_pages: pages.len() as usize,
                    },
                    cs[cell], Some(k as usize),
                )
                &&& pairing::carries(
                    grid, direction, sizes, sig, start, pages.len() as usize, sheet,
                    cell >= front.len(), cs[cell], k as usize,
                )
            }
        }),
    {
        layout::checked_format(grid, grid.format);
        let pps = grid.pages_per_sheet;
        let cols = grid.cols;
        let rows = grid.rows;
        let front = grid.front_cells_ltr@;
        let back = grid.back_cells_ltr@;
        let rtl = direction is Rtl;
        selection::occurrence(segments, total, segments.len() as int, i, p as int);
        let k = selection::position(segments, total, i, p as int);
        let count = pages.len() as usize;
        packing::every_page(sizes, pps, start, count, k as usize);
        let (sig, local) = choose|sig: int, local: usize|
            #[trigger] packing::maps_to(sizes, pps, start, count, sig, local, k as usize);

        packing::step_fits(sizes, pps, sig);
        let sheets = sizes[sig];
        let n = (sheets * pps) as usize;
        let w = pps as int / 2;
        assert(n == sheets * w * 2) by (nonlinear_arith)
            requires n == sheets * pps, pps == 2 * w;

        let cs = front + back;
        cells::every_page(cs, n, pps, local, sheets);
        let (cell, sheet) = choose|cell: int, sheet: usize| 0 <= cell < cs.len() && sheet < sheets
            && cells::valid_address(cs[cell], n, pps, sheet)
            && #[trigger] cells::is_page(cs[cell], n, pps, sheet, local);
        physical::nested_position(cs, cols as int, rows as int, cell, rtl, n, pps, sheets, sheet, local);

        // The physical model indexes the concatenation. The builder indexes one side.
        let is_back = cell >= front.len();
        let ts = if is_back { back } else { front };
        let slot = if is_back { cell - front.len() } else { cell };
        let labels = CellPages::Reading {
            offset: packing::offset(sizes, pps, sig) as usize,
            content_start: start, logical_pages: count,
        };
        assembly::either_side(front, back, is_back, cols, rows, pps, n, sheets, sheet, labels);
        assembly::printed_position(
            ts, cols, rtl, pps, n, sheet, CellPages::Signature, slot, local, Some(local),
        );
        assembly::printed_position(
            ts, cols, rtl, pps, n, sheet, labels, slot, local, Some(k as usize),
        );
    }
}
