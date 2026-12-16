use super::{FoldCellTemplate, SheetCell, selected_page};

/// The preview labels every position. Printed sides leave flyleaves and padding empty.
#[derive(Clone, Copy)]
pub(crate) enum CellPages {
    Signature,
    Reading {
        offset: usize,
        content_start: usize,
        logical_pages: usize,
    },
}

/// The tables are in grid order. For right binding, read the opposite column
/// of the same row so that the output stays in grid order without a sort.
#[cfg_attr(verus_keep_ghost, verus_spec(cells =>
    requires printable(templates@, cols, pps, sig_pages, sheet_in_sig, pages),
    ensures
        cells.len() == templates.len(),
        placed(templates@, cols, rtl, pps, sig_pages, sheet_in_sig, pages, cells@),
))]
pub(super) fn assemble_cells(
    templates: &[FoldCellTemplate],
    cols: usize,
    rtl: bool,
    pps: usize,
    sig_pages: usize,
    sheet_in_sig: usize,
    pages: CellPages,
) -> Vec<SheetCell> {
    let mut cells = Vec::with_capacity(templates.len());
    #[cfg_attr(verus_keep_ghost, verus_spec(iter =>
        invariant
            printable(templates@, cols, pps, sig_pages, sheet_in_sig, pages),
            cells.len() == iter.index@,
            placed(templates@, cols, rtl, pps, sig_pages, sheet_in_sig, pages, cells@),
    ))]
    for slot in templates {
        let t = if rtl {
            &templates[slot.row * cols + slot.mirrored_column(cols)]
        } else {
            slot
        };
        let local = t.sig_page(sig_pages, pps, sheet_in_sig);
        let page = match pages {
            CellPages::Signature => Some(local),
            CellPages::Reading {
                offset,
                content_start,
                logical_pages,
            } => selected_page(offset, local, content_start, logical_pages),
        };
        cells.push(SheetCell {
            col: slot.col,
            row: slot.row,
            rotate_180: t.rotate_180,
            leaf_depth: t.leaf_depth(pps),
            page,
        });
    }
    cells
}
