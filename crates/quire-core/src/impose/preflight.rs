use crate::diagnostics::StructuredWarning;

use super::geometry::{PrintMarkVisibility, back_mark_overhang, placed_source_mm};
use super::{ImpositionSpec, SewingLayout, SewingMarksMode};

/// Marks use the book's reference trim even on odd-sized covers, blank sides
/// and reprints. Judge only the faces included in this print pass.
pub(crate) fn mark_warnings(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    signatures: usize,
) -> Vec<StructuredWarning> {
    let (w, h, _) = placed_source_mm(spec, source_page_mm, upright_source);
    let marks = PrintMarkVisibility::for_placed_page(spec, w, h);
    let front = spec.duplex_mode.prints_side(false);
    let mut warnings = Vec::new();
    let sewing_on_back = spec.sewing_marks.mode == SewingMarksMode::SignatureCenter
        && spec.format.layout().centerfold_is_back;
    if spec.duplex_mode.prints_side(sewing_on_back) {
        let layout = SewingLayout::for_sheet(spec, h);
        warnings.extend(SewingLayout::warning(&spec.sewing_marks, layout.as_ref()));
    }
    if spec.trim_marks && marks.trim_suppressed {
        warnings.push(StructuredWarning::trim_marks_suppressed());
    }
    if front
        && spec.spine_bounds_marks
        && (marks.spine_head_suppressed || marks.spine_tail_suppressed)
    {
        warnings.push(StructuredWarning::spine_bounds_suppressed(
            marks.spine_head_suppressed,
            marks.spine_tail_suppressed,
        ));
    }
    if front && spec.collation_marks && signatures > marks.collation_capacity {
        warnings.push(StructuredWarning::collation_marks_dense(
            signatures,
            marks.collation_capacity,
        ));
    }

    let clipped = back_mark_overhang(spec, w, h);
    if clipped.fold || clipped.trim || clipped.sewing {
        warnings.push(StructuredWarning::back_marks_clipped(
            clipped.fold,
            clipped.trim,
            clipped.sewing,
        ));
    }
    warnings
}
