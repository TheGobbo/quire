//! From a requested occurrence to its signature, sheet and cell.
//! `p` is the one-based source page in segment `i`. Both `k` in the
//! expanded selection and `local` in the padded signature are zero-based.
use crate::fold::cells::{self, FoldCellTemplate};
use crate::packing::signatures as packing;
use crate::page_range::selection;
use crate::physical;
use vstd::prelude::*;

verus! {
    // The planner counts occurrences, including deliberate copies of a page.
    proof fn selected_occurrence(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize, pages: Vec<usize>,
        i: int, p: usize, sizes: Seq<usize>, pps: usize, start: usize,
        cs: Seq<FoldCellTemplate>, cols: int, rows: int, rtl: bool,
    )
        requires
            selection::exact(segments, total, limit, Ok(pages)),
            0 <= i < segments.len(),
            segments[i].start <= p <= selection::last(segments[i], total),
            start + pages.len() <= packing::offset(sizes, pps, sizes.len() as int) <= usize::MAX,
            pps == 2 * (cols * rows), pps >= 2,
            cells::entries(cs, cols * rows), physical::folds_upright(cs, cols, rows),
        ensures ({
            let k = selection::position(segments, total, i, p as int);
            &&& 0 <= k < pages.len()
            &&& pages@[k] + 1 == p
            &&& exists|sig: int, local: usize, cell: int, sheet: usize| {
                let n = (sizes[sig] * pps) as usize;
                &&& #[trigger] packing::maps_to(
                    sizes, pps, start, pages.len() as usize, sig, local, k as usize,
                )
                &&& 0 <= cell < cs.len() && sheet < sizes[sig]
                &&& cells::valid_address(cs[cell], n, pps, sheet)
                &&& cells::is_page(cs[cell], n, pps, sheet, local)
                &&& #[trigger] physical::reads_upright(
                    cs, cols, rows, cell, rtl, sizes[sig], sheet, local,
                )
            }
        }),
    {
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

        cells::every_page(cs, n, pps, local, sheets);
        let (cell, sheet) = choose|cell: int, sheet: usize| 0 <= cell < cs.len() && sheet < sheets
            && cells::valid_address(cs[cell], n, pps, sheet)
            && #[trigger] cells::is_page(cs[cell], n, pps, sheet, local);
        physical::nested_position(cs, cols, rows, cell, rtl, n, pps, sheets, sheet, local);
    }
}
