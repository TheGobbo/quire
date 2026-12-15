use super::packing::{advance_signature, selected_page, signature_window};
use crate::model::{ImpositionFormat, ImpositionSpec, PageDirection, SignaturePlan};

mod assembly;
mod cells;
mod layout;
mod pairing;
pub use super::duplex::{SheetCell, SheetSide, order_sides_for_output};
pub(super) use assembly::CellPages;
pub use cells::{FoldCellTemplate, SheetHalf};
pub use layout::FoldLayout;

/// Generates the full interleaved sequence of `SheetSide`s (Front, Back, Front, Back, …)
/// for any `ImpositionFormat` in either left-bound (`ltr`) or right-bound (`rtl`) order,
/// driven directly by `ImpositionFormat::layout()`.
pub fn build_sheet_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
) -> Vec<SheetSide> {
    let mut sides = Vec::with_capacity(plan.total_sheets * 2);
    sides.extend(planned_sides(plan, format, page_direction, None));
    sides
}

/// Stream sides for preflight. A reprint skips other signatures before
/// allocating their cells, but their page spans still contribute to the offset.
pub(super) fn planned_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
    signature_1based: Option<usize>,
) -> impl Iterator<Item = SheetSide> + '_ {
    let layout = format.layout();
    let sizes = &plan.sheets_per_sig;
    let (signatures, mut offset) =
        signature_window(sizes, layout.pages_per_sheet, signature_1based);
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let logical_pages = plan.logical_pages;
    signatures.flat_map(move |sig_index| {
        layout.signature_sides(
            sizes,
            sig_index,
            &mut offset,
            page_direction,
            content_start,
            logical_pages,
        )
    })
}

/// Returns the X coordinate of the signature's primary outer spine fold on the bottom row.
pub(super) fn primary_spine_fold_x(spec: &ImpositionSpec, sheet_w: f64) -> f64 {
    sheet_w * spec.format.layout().primary_spine_frac(spec.page_direction)
}

/// Creep shift (in the same unit as `total_creep`) between two adjacent bifolia of a signature
/// whose largest gathering has `max_sheets_in_sig` sheets of `format`.
pub(super) fn creep_step(
    total_creep: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let total_bifolia = max_sheets_in_sig.max(1) * format.spine_fold_layers();
    if total_bifolia <= 1 {
        return 0.0;
    }
    total_creep / (total_bifolia - 1) as f64
}

/// Nesting index of the bifolium that holds a leaf at `leaf_depth` on sheet `sheet_in_sig` of a
/// signature of `format`: `0` is the outermost bifolium, and the index grows toward the centerfold.
pub(super) fn bifolium_index(
    sheet_in_sig: usize,
    leaf_depth: usize,
    format: ImpositionFormat,
) -> usize {
    sheet_in_sig * format.spine_fold_layers() + leaf_depth
}

/// Creep shift of every bifolium of the largest signature, outermost first: entry `i` is the shift
/// `cell_creep` gives the bifolium with `bifolium_index` `i`. The ladder starts at `0` and ends at
/// `total_creep`. It holds `max_sheets_in_sig * spine_fold_layers` entries, at most
/// `MAX_SHEETS_PER_SIGNATURE * 8 = 512`.
pub(super) fn bifolium_creeps(
    total_creep: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> Vec<f64> {
    let step = creep_step(total_creep, max_sheets_in_sig, format);
    let count = max_sheets_in_sig.max(1) * format.spine_fold_layers();
    (0..count).map(|i| step * i as f64).collect()
}

/// Computes the horizontal creep shift (in the same unit as `total_creep`) for a cell at
/// `(sheet_in_sig, leaf_depth)` inside a signature whose largest gathering has `max_sheets_in_sig`
/// sheets of `format`. Each nested bifolium inside Quarto, Octavo, and Sextodecimo sheets shifts
/// individually by its true nesting depth from outside (`0`) to centerfold (`total_bifolia - 1`).
pub(super) fn cell_creep(
    total_creep: f64,
    sheet_in_sig: usize,
    leaf_depth: usize,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let bifolium_idx = bifolium_index(sheet_in_sig, leaf_depth, format);
    creep_step(total_creep, max_sheets_in_sig, format) * bifolium_idx as f64
}
