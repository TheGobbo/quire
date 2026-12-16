//! From a requested occurrence to its signature, sheet and cell.
//! `p` is the one-based source page in segment `i`. Both `k` in the
//! expanded selection and `local` in the padded signature are zero-based.
use crate::duplex::sides::{SheetSide, prints};
use crate::fold::assembly::{self, CellPages};
use crate::fold::cells;
use crate::fold::layout::{self, FoldLayout, binding::PageDirection};
use crate::fold::{output, pairing};
use crate::orientation;
use crate::packing::{
    model::{FlipEdge, ImpositionSpec},
    signatures as packing,
};
use crate::page_range::selection;
use crate::physical;
use crate::signature::{BlankPlacement, SignaturePlan, first_page, resolves};
use vstd::prelude::*;

verus! {
    spec fn within_document(plan: SignaturePlan, total: usize) -> bool {
        match plan.source_page_indices {
            Some(pages) => selection::bounded(pages@, total),
            None => plan.logical_pages == total,
        }
    }

    // A printed source is zero-based. A one-based preview label names the
    // same source. A blank slot never exposes either index.
    spec fn agree(
        plan: SignaturePlan, total: usize, base: usize, local: usize, printed: Option<usize>,
    ) -> bool {
        let position = (local + 1) as usize;
        &&& local + 1 <= usize::MAX
        &&& packing::can_preview(plan, base, position)
        &&& match printed {
            None => forall|shown: Option<usize>| #[trigger] packing::displays(plan, base, position, shown)
                ==> shown.is_none(),
            Some(k) => {
                &&& k < plan.logical_pages
                &&& exists|source: usize| #[trigger] resolves(plan, k, source)
                &&& forall|source: usize| #[trigger] resolves(plan, k, source) ==> {
                    &&& source < total
                    &&& forall|shown: Option<usize>| #[trigger] packing::displays(plan, base, position, shown)
                        ==> shown == Some((source + 1) as usize)
                }
            }
        }
    }

    proof fn slot_agreement(
        plan: SignaturePlan, placement: BlankPlacement, total: usize, sig: int, local: usize,
        printed: Option<usize>,
    )
        requires
            packing::packed(plan, placement), within_document(plan, total),
            0 <= sig < plan.sheets_per_sig.len(),
            local < plan.sheets_per_sig@[sig] * plan.pages_per_sheet,
            packing::matches_selection(
                packing::offset(plan.sheets_per_sig@, plan.pages_per_sheet, sig) + local,
                first_page(plan) as usize, plan.logical_pages, printed,
            ),
        ensures agree(plan, total, packing::offset(plan.sheets_per_sig@, plan.pages_per_sheet, sig) as usize,
            local, printed),
    {
        packing::step_fits(plan.sheets_per_sig@, plan.pages_per_sheet, sig);
        if let Some(k) = printed {
            match plan.source_page_indices {
                Some(pages) => assert(resolves(plan, k, pages@[k as int])),
                None => assert(resolves(plan, k, k)),
            }
        }
    }

    spec fn cell_agreement(
        plan: SignaturePlan, total: usize, grid: FoldLayout, direction: PageDirection, s: SheetSide, slot: int,
    ) -> bool {
        let sig = s.sig_index as int;
        let ts = layout::templates(grid, s.is_back);
        let j = assembly::position(ts[slot], grid.cols, direction is Rtl);
        let n = (plan.sheets_per_sig@[sig] * plan.pages_per_sheet) as usize;
        let base = packing::offset(plan.sheets_per_sig@, plan.pages_per_sheet, sig) as usize;
        let c = s.cells@[slot];
        let rtl = direction is Rtl;
        &&& 0 <= j < ts.len()
        &&& exists|local: usize| {
            &&& #[trigger] cells::is_page(ts[j], n, plan.pages_per_sheet, s.sheet_in_sig, local)
            &&& agree(plan, total, base, local, c.page)
            &&& forall|edge: FlipEdge, portrait: bool| physical::reads_at(
                #[trigger] orientation::folded(c, s.cols, s.rows, s.is_back, rtl, edge, portrait),
                s.cols * s.rows, s.sheets_in_sig, s.sheet_in_sig, local,
            )
            &&& orientation::matches_preview(plan, total, base, local, c)
        }
    }

    // Work backwards from any cell the iterator produced. This also covers
    // jobs with no selection and signatures with only flyleaves or padding.
    proof fn printed_cell(
        plan: SignaturePlan, placement: BlankPlacement, total: usize, sig: int,
        grid: FoldLayout, direction: PageDirection, out: Seq<SheetSide>, produced: Seq<bool>,
        side: int, slot: int,
    )
        requires
            packing::packed(plan, placement), within_document(plan, total),
            plan.pages_per_sheet == grid.pages_per_sheet, 0 <= sig < plan.sheets_per_sig.len(),
            layout::layout_for(grid, grid.format), pairing::paired(grid, direction, plan, sig, out, produced),
            0 <= side < out.len(), produced[side], 0 <= slot < out[side].cells.len(),
        ensures cell_agreement(plan, total, grid, direction, out[side], slot),
    {
        let sizes = plan.sheets_per_sig@;
        let pps = plan.pages_per_sheet;
        packing::step_fits(sizes, pps, sig);
        let base = packing::offset(sizes, pps, sig) as usize;
        let n = (sizes[sig] * pps) as usize;
        let s = out[side];
        let ts = layout::templates(grid, s.is_back);
        let rtl = direction is Rtl;
        let j = assembly::position(ts[slot], grid.cols, rtl);
        let t = ts[j];
        let c = s.cells@[slot];
        let printed = c.page;
        let local = choose|local: usize| #[trigger] cells::is_page(t, n, pps, s.sheet_in_sig, local)
            && packing::matches_selection(base + local, first_page(plan) as usize, plan.logical_pages, printed);
        slot_agreement(plan, placement, total, sig, local, printed);

        // Recover the original template from either face, including mirrored columns.
        layout::checked_format(grid, grid.format);
        assembly::reflection(ts, grid.cols, rtl, slot);
        orientation::compensated(c, t, s.cols, s.rows, s.is_back, rtl);
        let front = grid.front_cells_ltr@;
        let cs = front + grid.back_cells_ltr@;
        let i = if s.is_back { front.len() + j } else { j };
        let sheets = sizes[sig];
        assert(n == sheets * (pps as int / 2) * 2) by (nonlinear_arith)
            requires n == sheets * pps, pps == 2 * (pps as int / 2);
        cells::each_cell_is_valid(cs, n, pps, sheets, i, s.sheet_in_sig);
        physical::nested_position(cs, s.cols as int, s.rows as int, i, rtl,
            n, pps, sheets, s.sheet_in_sig, local);
    }

    // The format and source bounds used by the two cell proofs follow
    // from the planner, the selected ranges and the matching fold layout.
    proof fn document_ready(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize,
        sources: Option<Vec<usize>>, spec: ImpositionSpec, plan: SignaturePlan, grid: FoldLayout,
    )
        requires
            sources.is_some() ==> selection::exact(segments, total, limit, Ok(sources.unwrap())),
            packing::planned(total, sources, spec, plan), layout::layout_for(grid, spec.format),
        ensures
            layout::layout_for(grid, grid.format), plan.pages_per_sheet == grid.pages_per_sheet,
            packing::packed(plan, spec.blank_placement), within_document(plan, total),
            plan.source_page_indices == sources, output::ready(plan, spec.format),
    {
        layout::format_matches(grid, spec.format);
        output::plan_ready(total, sources, spec, plan);
    }

    // A cell in the final, ordered vector still refers to the same source
    // as its preview. No page is required for a flyleaf or a blank signature.
    proof fn rendered_cell(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize, sources: Option<Vec<usize>>,
        spec: ImpositionSpec, plan: SignaturePlan, chosen: Option<usize>, out: Seq<SheetSide>, side: int, slot: int,
    )
        requires
            sources.is_some() ==> selection::exact(segments, total, limit, Ok(sources.unwrap())),
            packing::planned(total, sources, spec, plan), output::printed(plan, spec, chosen, out),
            0 <= side < out.len(), 0 <= slot < out[side].cells.len(),
        ensures
            chosen.is_some() ==> out[side].sig_index + 1 == chosen.unwrap(),
            prints(spec.duplex_mode, out[side].is_back),
            exists|grid: FoldLayout| #[trigger] layout::layout_for(grid, spec.format)
                && cell_agreement(plan, total, grid, spec.page_direction, out[side], slot),
    {
        let (grid, part, index) = output::emitted(plan, spec, chosen, out, side);
        document_ready(segments, total, limit, sources, spec, plan, grid);
        printed_cell(plan, spec.blank_placement, total, out[side].sig_index as int, grid,
            spec.page_direction, part, Seq::new(part.len(), |_: int| true), index, slot);
    }

    // The planner counts occurrences, including deliberate copies of a page.
    proof fn selected_occurrence(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize, pages: Vec<usize>,
        i: int, p: usize, plan: SignaturePlan, placement: BlankPlacement,
        grid: FoldLayout, direction: PageDirection,
    )
        requires
            selection::exact(segments, total, limit, Ok(pages)),
            0 <= i < segments.len(),
            segments[i].start <= p <= selection::last(segments[i], total),
            layout::layout_for(grid, grid.format),
            packing::packed(plan, placement), plan.pages_per_sheet == grid.pages_per_sheet,
            plan.source_page_indices == Some(pages),
        ensures ({
            let sizes = plan.sheets_per_sig@;
            let start = first_page(plan) as usize;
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
            &&& resolves(plan, k as usize, (p - 1) as usize)
            &&& exists|sig: int, local: usize, cell: int, sheet: usize| {
                let n = (sizes[sig] * pps) as usize;
                let base = packing::offset(sizes, pps, sig) as usize;
                let ts = if cell >= front.len() { back } else { front };
                &&& #[trigger] packing::maps_to(
                    sizes, pps, start, pages.len() as usize, sig, local, k as usize,
                )
                &&& local + 1 <= usize::MAX
                &&& packing::can_preview(plan, base, (local + 1) as usize)
                &&& forall|shown: Option<usize>| #[trigger] packing::displays(
                    plan, base, (local + 1) as usize, shown,
                ) ==> shown == Some(p)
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
                    grid, direction, plan, sig, sheet,
                    cell >= front.len(), cs[cell], k as usize,
                )
            }
        }),
    {
        layout::checked_format(grid, grid.format);
        let sizes = plan.sheets_per_sig@;
        let start = first_page(plan) as usize;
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
        slot_agreement(plan, placement, total, sig, local, Some(k as usize));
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

    // Earlier segments stay earlier in the folded book, even when both
    // occurrences refer to the same source page and cross a signature.
    proof fn ordered_copies(
        segments: Seq<selection::PageRangeSegment>, total: usize, limit: usize, pages: Vec<usize>,
        i: int, p: usize, j: int, q: usize, spec: ImpositionSpec, plan: SignaturePlan, grid: FoldLayout,
    )
        requires
            selection::exact(segments, total, limit, Ok(pages)), 0 <= i < j < segments.len(),
            segments[i].start <= p <= selection::last(segments[i], total),
            segments[j].start <= q <= selection::last(segments[j], total),
            packing::planned(total, Some(pages), spec, plan), layout::layout_for(grid, spec.format),
        ensures ({
            let k = selection::position(segments, total, i, p as int) as usize;
            let l = selection::position(segments, total, j, q as int) as usize;
            let sizes = plan.sheets_per_sig@;
            let pps = plan.pages_per_sheet;
            let start = first_page(plan) as usize;
            let count = plan.logical_pages;
            &&& k < l < count
            &&& resolves(plan, k, (p - 1) as usize) && resolves(plan, l, (q - 1) as usize)
            &&& exists|a: int, x: usize| #[trigger] packing::maps_to(sizes, pps, start, count, a, x, k)
            &&& exists|b: int, y: usize| #[trigger] packing::maps_to(sizes, pps, start, count, b, y, l)
            &&& forall|a: int, x: usize, b: int, y: usize|
                #[trigger] packing::maps_to(sizes, pps, start, count, a, x, k)
                && #[trigger] packing::maps_to(sizes, pps, start, count, b, y, l)
                ==> a < b || (a == b && x < y)
        }),
    {
        document_ready(segments, total, limit, Some(pages), spec, plan, grid);
        selection::ordered_occurrences(segments, total, i, p as int, j, q as int);
        selected_occurrence(segments, total, limit, pages, i, p, plan, spec.blank_placement, grid, spec.page_direction);
        selected_occurrence(segments, total, limit, pages, j, q, plan, spec.blank_placement, grid, spec.page_direction);
        let k = selection::position(segments, total, i, p as int) as usize;
        let l = selection::position(segments, total, j, q as int) as usize;
        let sizes = plan.sheets_per_sig@;
        let pps = plan.pages_per_sheet;
        let start = first_page(plan) as usize;
        let count = plan.logical_pages;
        assert forall|a: int, x: usize, b: int, y: usize|
            #[trigger] packing::maps_to(sizes, pps, start, count, a, x, k)
            && #[trigger] packing::maps_to(sizes, pps, start, count, b, y, l)
            implies a < b || (a == b && x < y) by {
            if b < a || (b == a && y < x) {
                packing::page_order(sizes, pps, start, count, b, y, l, a, x, k);
            }
        }
    }
}
