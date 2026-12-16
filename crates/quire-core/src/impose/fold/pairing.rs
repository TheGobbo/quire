use super::{CellPages, FoldLayout, PageDirection, SheetSide, SignaturePlan, advance_signature};

impl FoldLayout {
    /// Advance the book offset once. Both faces of every sheet use the same start.
    #[cfg_attr(verus_keep_ghost, verus_spec(sides =>
        requires
            layout_for(*self, self.format), sig_index < plan.sheets_per_sig.len(),
            first_page(*plan) <= usize::MAX,
            packing::at_boundary(plan.sheets_per_sig@, self.pages_per_sheet, sig_index as int, *old(offset)),
        ensures
            packing::at_boundary(plan.sheets_per_sig@, self.pages_per_sheet, sig_index + 1, *final(offset)),
            sides.obeys_prophetic_iter_laws(), sides.decrease().is_some(),
            paired(*self, direction, *plan, sig_index as int, sides.remaining(), sides.produces()),
    ))]
    pub(super) fn signature_sides<'a>(
        &'a self,
        plan: &SignaturePlan,
        sig_index: usize,
        offset: &mut usize,
        direction: PageDirection,
    ) -> impl Iterator<Item = SheetSide> + use<'a> {
        let sheets = plan.sheets_per_sig[sig_index];
        #[cfg(verus_keep_ghost)]
        proof! {
            checked_format(*self, self.format);
            span_fits(plan.sheets_per_sig@, self.pages_per_sheet, sig_index, *offset);
        }
        let (start, sig_pages) = advance_signature(offset, sheets, self.pages_per_sheet);
        let pages = CellPages::Reading {
            offset: start,
            content_start: plan.content_start(),
            logical_pages: plan.logical_pages,
        };
        (0..sheets * 2).map(
            #[cfg_attr(verus_keep_ghost, verus_spec(out: SheetSide =>
                requires side < sheets * 2,
                ensures face(*self, direction, sig_index as int, sheets, sig_pages, pages, side as int, out),
            ))]
            move |side| {
                let sheet_in_sig = side / 2;
                let is_back = side % 2 == 1;
                #[cfg(verus_keep_ghost)]
                proof! { ready(*self, is_back, sheets, sig_pages, sheet_in_sig, pages); }
                let cells = self.side_cells(is_back, direction, sig_pages, sheet_in_sig, pages);
                SheetSide {
                    sig_index,
                    sheet_in_sig,
                    sheets_in_sig: sheets,
                    is_back,
                    cols: self.cols,
                    rows: self.rows,
                    cells,
                }
            },
        )
    }
}
