use super::{
    FoldLayout, ImpositionFormat, ImpositionSpec, PageDirection, SheetSide, SignaturePlan,
    order_sides_for_output, signature_window,
};

/// Every sheet in signature order, front then back.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires ready(*plan, format),
    ensures interleaved(*plan, format, page_direction, None, out@),
))]
pub fn build_sheet_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
) -> Vec<SheetSide> {
    collect_sides(plan, format, page_direction, None)
}

/// Select the signature before building cells. Apply manual pass ordering
/// to the whole job so that reversing the backs also reverses signature order.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires ready(*plan, spec.format),
    ensures printed(*plan, *spec, chosen, out@),
))]
pub(crate) fn sides_for_print(
    plan: &SignaturePlan,
    spec: &ImpositionSpec,
    chosen: Option<usize>,
) -> Vec<SheetSide> {
    let sides = collect_sides(plan, spec.format, spec.page_direction, chosen);
    order_sides_for_output(sides, spec.duplex_mode, spec.reverse_manual_backs, None)
}

#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires ready(*plan, format),
    ensures interleaved(*plan, format, direction, chosen, out@),
))]
fn collect_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    direction: PageDirection,
    chosen: Option<usize>,
) -> Vec<SheetSide> {
    let layout = format.layout();
    #[cfg(verus_keep_ghost)]
    proof! { job_fits(*plan, *layout, format); }
    let (signatures, mut offset) =
        signature_window(&plan.sheets_per_sig, layout.pages_per_sheet, chosen);
    let sheets = match chosen {
        None => plan.total_sheets,
        Some(_) if signatures.start < signatures.end => plan.sheets_per_sig[signatures.start],
        Some(_) => 0,
    };
    let mut out = Vec::with_capacity(sheets * 2);
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant
            ready(*plan, format), layout_for(*layout, format), layout.format == format,
            signatures.start <= signatures.end <= plan.sheets_per_sig.len(),
            partial(*layout, direction, *plan, signatures.start as int, signatures.start + iter.index@, offset, out@),
    ))]
    for sig_index in signatures {
        layout.append_signature(plan, sig_index, &mut offset, direction, &mut out);
    }
    out
}

impl FoldLayout {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        requires
            layout_for(*self, self.format), sig_index < plan.sheets_per_sig.len(),
            first_page(*plan) <= usize::MAX,
            packing::at_boundary(plan.sheets_per_sig@, self.pages_per_sheet, sig_index as int, *old(offset)),
        ensures
            packing::at_boundary(plan.sheets_per_sig@, self.pages_per_sheet, sig_index + 1, *final(offset)),
            forall|start: int|
                #[trigger] partial(*self, direction, *plan, start, sig_index as int, *old(offset), old(out)@)
                ==> partial(*self, direction, *plan, start, sig_index + 1, *final(offset), final(out)@),
    ))]
    fn append_signature(
        &self,
        plan: &SignaturePlan,
        sig_index: usize,
        offset: &mut usize,
        direction: PageDirection,
        out: &mut Vec<SheetSide>,
    ) {
        let sides = self.signature_sides(plan, sig_index, offset, direction);
        #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
            invariant
                iter.iter.obeys_prophetic_iter_laws(),
                paired(*self, direction, *plan, sig_index as int, sides.remaining(), sides.produces()),
                out@ == old(out)@ + sides.remaining().take(iter.index@),
                forall|i: int| 0 <= i < iter.index@ ==> #[trigger] sides.produces()[i],
        ))]
        for side in sides {
            out.push(side);
        }
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(out@ =~= old(out)@ + sides.remaining());
            joined(*self, direction, *plan, sig_index as int, *old(offset), *offset, old(out)@, sides.remaining());
        }
    }
}
