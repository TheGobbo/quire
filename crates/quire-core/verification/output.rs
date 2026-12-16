//! Concatenation of full signature vectors and the pass order sent to the renderer.
use super::layout::{binding::capacity, format_matches, layout_for};
use super::pairing::paired;
use crate::duplex::sides::{from_input, ordered, prints};
use crate::packing::signatures as packing;
use crate::signature::first_page;
use vstd::prelude::*;
use vstd::std_specs::iter::IteratorSpec;

include!("../src/impose/fold/output.rs");

verus! {
    pub closed spec fn ready(plan: SignaturePlan, format: ImpositionFormat) -> bool {
        let sizes = plan.sheets_per_sig@;
        &&& first_page(plan) <= usize::MAX
        &&& capacity(format) == plan.pages_per_sheet
        &&& plan.total_sheets == packing::allocated(sizes, sizes.len() as int)
        &&& packing::offset(sizes, plan.pages_per_sheet, sizes.len() as int) <= usize::MAX
    }

    // A lazy iterator promises a face only when consumed. A collected
    // signature has consumed every position, including entirely blank sides.
    pub(crate) open spec fn complete(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan, sig: int, out: Seq<SheetSide>,
    ) -> bool {
        paired(grid, direction, plan, sig, out, Seq::new(out.len(), |_: int| true))
    }

    // Index in this output vector, relative to the first selected signature.
    // Page offsets in the cell proof remain relative to the whole book.
    spec fn rank(plan: SignaturePlan, start: int, index: int) -> int {
        let sizes = plan.sheets_per_sig@;
        2 * (packing::allocated(sizes, index) - packing::allocated(sizes, start))
    }

    spec fn partial(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan,
        start: int, end: int, offset: usize, out: Seq<SheetSide>,
    ) -> bool {
        &&& 0 <= start <= end <= plan.sheets_per_sig.len()
        &&& packing::at_boundary(plan.sheets_per_sig@, grid.pages_per_sheet, end, offset)
        &&& out.len() == rank(plan, start, end)
        &&& forall|i: int| start <= i < end ==> #[trigger] in_place(grid, direction, plan, start, i, out)
    }

    spec fn in_place(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan,
        start: int, i: int, out: Seq<SheetSide>,
    ) -> bool {
        let a = rank(plan, start, i);
        let b = rank(plan, start, i + 1);
        &&& 0 <= a <= b <= out.len()
        &&& complete(grid, direction, plan, i, out.subrange(a, b))
    }

    pub closed spec fn interleaved(
        plan: SignaturePlan, format: ImpositionFormat, direction: PageDirection,
        chosen: Option<usize>, out: Seq<SheetSide>,
    ) -> bool {
        exists|grid: FoldLayout, start: usize, end: usize, base: usize, offset: usize|
            layout_for(grid, format)
            && #[trigger] packing::signature_range(plan.sheets_per_sig@, grid.pages_per_sheet, chosen, start, end, base)
            && #[trigger] partial(grid, direction, plan, start as int, end as int, offset, out)
    }

    pub(crate) open spec fn printed(
        plan: SignaturePlan, spec: ImpositionSpec, chosen: Option<usize>, out: Seq<SheetSide>,
    ) -> bool {
        exists|all: Seq<SheetSide>| #[trigger] interleaved(plan, spec.format, spec.page_direction, chosen, all)
            && out == ordered(all, spec.duplex_mode, spec.reverse_manual_backs, None)
    }

    pub(crate) proof fn plan_ready(
        total: usize, sources: Option<Vec<usize>>, spec: ImpositionSpec, plan: SignaturePlan,
    )
        requires packing::planned(total, sources, spec, plan),
        ensures ready(plan, spec.format),
    {
        let sizes = plan.sheets_per_sig@;
        let pps = plan.pages_per_sheet;
        assert(packing::allocated(sizes, sizes.len() as int) == plan.total_sheets) by (nonlinear_arith)
            requires pps > 0, packing::allocated(sizes, sizes.len() as int) * pps == plan.total_sheets * pps;
    }

    proof fn locate(plan: SignaturePlan, start: int, end: int, k: int)
        requires 0 <= start <= end <= plan.sheets_per_sig.len(), 0 <= k < rank(plan, start, end),
        ensures exists|i: int| start <= i < end && #[trigger] rank(plan, start, i) <= k < rank(plan, start, i + 1),
        decreases end - start,
    {
        if k < rank(plan, start, end - 1) {
            locate(plan, start, end - 1, k);
        } else {
            assert(rank(plan, start, end - 1) <= k < rank(plan, start, end));
        }
    }

    // A pass may filter or reverse sides, but each surviving side still
    // comes from a complete signature at its original book offset.
    pub(crate) proof fn emitted(
        plan: SignaturePlan, spec: ImpositionSpec, chosen: Option<usize>, out: Seq<SheetSide>, side: int,
    ) -> (witness: (FoldLayout, Seq<SheetSide>, int))
        requires printed(plan, spec, chosen, out), 0 <= side < out.len(),
        ensures ({
            let s = out[side];
            let (grid, part, k) = witness;
            &&& layout_for(grid, spec.format)
            &&& s.sig_index < plan.sheets_per_sig.len()
            &&& chosen.is_some() ==> s.sig_index + 1 == chosen.unwrap()
            &&& prints(spec.duplex_mode, s.is_back)
            &&& complete(grid, spec.page_direction, plan, s.sig_index as int, part)
            &&& 0 <= k < part.len() && part[k] == s
        }),
    {
        let all = choose|all: Seq<SheetSide>| #[trigger] interleaved(plan, spec.format, spec.page_direction, chosen, all)
            && out == ordered(all, spec.duplex_mode, spec.reverse_manual_backs, None);
        from_input(all, spec.duplex_mode, spec.reverse_manual_backs, side);
        let j = choose|j: int| 0 <= j < all.len() && all[j] == out[side];
        let (grid, first, end, base, offset) = choose|grid: FoldLayout, first: usize, end: usize, base: usize, offset: usize|
            layout_for(grid, spec.format)
            && #[trigger] packing::signature_range(plan.sheets_per_sig@, grid.pages_per_sheet, chosen, first, end, base)
            && #[trigger] partial(grid, spec.page_direction, plan, first as int, end as int, offset, all);
        let start = first as int;
        locate(plan, start, end as int, j);
        let i = choose|i: int| start <= i < end && #[trigger] rank(plan, start, i) <= j < rank(plan, start, i + 1);
        assert(in_place(grid, spec.page_direction, plan, start, i, all));
        let part = all.subrange(rank(plan, start, i), rank(plan, start, i + 1));
        let k = j - rank(plan, start, i);
        assert(part[k] == out[side]);
        (grid, part, k)
    }

    proof fn job_fits(plan: SignaturePlan, grid: FoldLayout, format: ImpositionFormat)
        requires ready(plan, format), layout_for(grid, format),
        ensures
            grid.pages_per_sheet == plan.pages_per_sheet,
            2 * plan.total_sheets <= usize::MAX,
            forall|i: int| 0 <= i < plan.sheets_per_sig.len() ==>
                2 * #[trigger] plan.sheets_per_sig@[i] <= usize::MAX,
    {
        format_matches(grid, format);
        let pps = plan.pages_per_sheet;
        let sizes = plan.sheets_per_sig@;
        assert(2 <= pps);
        assert(2 * plan.total_sheets <= plan.total_sheets * pps) by (nonlinear_arith)
            requires 2 <= pps;
        assert forall|i: int| 0 <= i < sizes.len() implies 2 * #[trigger] sizes[i] <= usize::MAX by {
            packing::step_fits(sizes, pps, i);
            assert(2 * sizes[i] <= sizes[i] * pps) by (nonlinear_arith) requires 2 <= pps;
        }
    }

    // Appending one complete signature preserves every earlier slice.
    proof fn joined(
        grid: FoldLayout, direction: PageDirection, plan: SignaturePlan, sig: int,
        before: usize, after: usize, prior: Seq<SheetSide>, part: Seq<SheetSide>,
    )
        requires
            packing::at_boundary(plan.sheets_per_sig@, grid.pages_per_sheet, sig + 1, after),
            complete(grid, direction, plan, sig, part),
        ensures forall|start: int|
            #[trigger] partial(grid, direction, plan, start, sig, before, prior)
            ==> partial(grid, direction, plan, start, sig + 1, after, prior + part),
    {
        let out = prior + part;
        assert forall|start: int|
            #[trigger] partial(grid, direction, plan, start, sig, before, prior)
            implies partial(grid, direction, plan, start, sig + 1, after, out) by {
            assert(out.len() == rank(plan, start, sig + 1));
            assert forall|i: int| start <= i < sig + 1
                implies #[trigger] in_place(grid, direction, plan, start, i, out) by {
                let a = rank(plan, start, i);
                let b = rank(plan, start, i + 1);
                if i < sig {
                    assert(in_place(grid, direction, plan, start, i, prior));
                    assert(out.subrange(a, b) =~= prior.subrange(a, b));
                } else {
                    assert(out.subrange(a, b) =~= part);
                }
            }
        }
    }
}
