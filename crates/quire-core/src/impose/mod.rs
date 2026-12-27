pub mod calibration;
mod duplex;
pub mod fold;
pub mod geometry;
mod packing;
pub(crate) mod pdf_writer;
mod placement;
pub mod plan;
mod preflight;
pub mod render;
pub(crate) mod resources;
mod sewing;

pub(crate) use crate::model::MM_TO_PT;

pub use crate::model::{
    BlankPlacement, CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec,
    MAX_CUSTOM_SIGNATURES, MAX_FLYLEAVES, MAX_PAGE_RANGE_PAGES, MAX_PREVIEW_LOGICAL_PAGES,
    MAX_SEWING_STATIONS, MAX_SHEETS_PER_SIGNATURE, MAX_SOURCE_PDF_BYTES, MarkLineStyle, MarkTone,
    PageDirection, PagePositioning, ScalingMode, SewingMarkStyle, SewingMarksMode, SewingMarksSpec,
    SignaturePlan, SourceRotation, TRIM_MIN_MARGIN_MM, validate_page_range_syntax,
};
pub use crate::pdf::{
    ImposeError, InspectedPdf, LoadedPdf, extract_pdf_pages, inspect_pdf, is_pdf_bytes,
    load_pdf_for_imposition,
};
pub use calibration::generate_calibration_sheet_pdf;
pub use fold::{
    FoldCellTemplate, FoldLayout, SheetCell, SheetHalf, SheetSide, build_sheet_sides,
    order_sides_for_output,
};
pub use geometry::{
    CollationLayout, ImpositionPreviewQuery, ImpositionPreviewResult, ImpositionSummary,
    LightTableGeometry, MarkBox, MarkLine, PageFitFixes, PlacedCellGeometry, PreviewSheetTarget,
    SheetGeometry, SheetMarksGeometry, SheetPresetFit, SourceTurnSuggestion, ThroughCellGeometry,
    compute_imposition_summary, compute_sheet_geometry, effective_creep_mm, page_fit_fixes,
    preview_imposition, suggested_creep_mm, upright_page_scale,
};
pub(crate) use geometry::{
    preview_imposition_for_source, sheet_orientation_mismatch_structured_warning,
};
pub use plan::{
    effective_logical_pages, parse_page_range, plan_signatures, plan_signatures_for_document,
    plan_signatures_for_spec, sheet_size_slug,
};
pub(crate) use plan::{imposition_plan_structured_warnings, reset_book_selection};
pub(crate) use preflight::{
    PageSource, book_print_preflight, book_print_warnings, locate_text_warnings, mark_warnings,
    recommended_gutter_mm,
};
pub use render::{
    ImposedResult, impose_folio_pdf, impose_loaded_pdf_with_options, impose_pdf_with_options,
};
pub use sewing::SewingLayout;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::PageRangeErrorKind::{self, Empty, Invalid, OutOfBounds, TooManyPages};
    use crate::pdf::dominant_page_size_pt;
    use std::collections::BTreeSet;

    #[test]
    fn page_ranges_preserve_order_and_repeated_occurrences() {
        for total in 1..=6 {
            let mut entries = Vec::new();
            for start in 1..=total {
                entries.push((start.to_string(), vec![start - 1]));
                for end in start..=total {
                    let expected: Vec<_> = (1..=total)
                        .enumerate()
                        .filter(|(_, p)| (start..=end).contains(p))
                        .map(|(idx, _)| idx)
                        .collect();
                    if end == total {
                        entries.push((format!("{start} -"), expected.clone()));
                    }
                    entries.push((format!("{start} - {end}"), expected));
                }
            }
            for (first, a) in &entries {
                for (second, b) in &entries {
                    let range = format!(" {first} , {second} ");
                    let selected = parse_page_range(&range, total).unwrap();
                    assert!(selected.iter().eq(a.iter().chain(b)), "{range} of {total}");
                }
            }
        }
        let last = usize::MAX;
        let range = format!("{}-, {last}", last - 1);
        assert_eq!(
            parse_page_range(&range, last).unwrap(),
            [last - 2, last - 1, last - 1]
        );
    }

    #[test]
    fn page_range_errors_report_the_first_exceeded_bound_after_syntax_validation() {
        use crate::diagnostics::WarningDetail;
        let cap = MAX_PAGE_RANGE_PAGES;
        assert_eq!(parse_page_range("1-", cap).unwrap().len(), cap);
        for (raw, total, expected, bound) in [
            ("1-", 0, OutOfBounds, Some(0)),
            ("3-", 2, OutOfBounds, Some(2)),
            ("2,1-4", 3, OutOfBounds, Some(3)),
            ("1-,1", cap, TooManyPages, Some(cap)),
            ("1-", usize::MAX, TooManyPages, Some(cap)),
            ("1-,1-0", cap + 1, Invalid, None),
            ("3-,0", 2, Invalid, None),
            (&format!("1-{}", cap + 1), cap, OutOfBounds, Some(cap)),
            (&format!("1-,{}", cap + 2), cap + 1, TooManyPages, Some(cap)),
        ] {
            let err = plan::parse_page_range_structured(raw, total).unwrap_err();
            assert!(
                matches!(
                    err.detail,
                    Some(WarningDetail::PageRangeInvalid { reason, limit })
                        if reason == expected && limit == bound
                ),
                "{raw} of {total}"
            );
        }
    }

    fn page_range_reason(raw: &str, total: usize) -> Option<PageRangeErrorKind> {
        use crate::diagnostics::WarningDetail;
        match plan::parse_page_range_structured(raw, total) {
            Ok(_) => None,
            Err(err) => match err.detail {
                Some(WarningDetail::PageRangeInvalid { reason, .. }) => Some(reason),
                other => panic!("{raw} of {total}: {other:?}"),
            },
        }
    }

    #[test]
    fn excluded_pages_leave_every_other_selected_copy_in_request_order() {
        for (raw, total, expected) in [
            ("!1", 5, vec![1, 2, 3, 4]),
            ("! 1", 3, vec![1, 2]),
            ("!1-3, !10-", 12, (3..9).collect()),
            (
                "1-20, !5, !12-14",
                20,
                (0..4).chain(5..11).chain(14..20).collect(),
            ),
            ("1-4, 3-6, !3", 6, vec![0, 1, 3, 3, 4, 5]),
            ("9-10, !2, 1-3, !2", 10, vec![8, 9, 0, 2]),
        ] {
            assert_eq!(parse_page_range(raw, total).unwrap(), expected, "{raw}");
        }
        let both_ends = parse_page_range("!1, !200", 200).unwrap();
        assert!(both_ends.iter().copied().eq(1..199));

        // Every small mix of entries and exclusions matches a page-by-page filter.
        let entries = ["1", "2", "3", "1-2", "2-4", "1-", "3-", "4-4"];
        for total in 1..=4 {
            for mask in 0_u32..1 << (2 * entries.len()) {
                let mut parts = Vec::new();
                let mut kept = Vec::new();
                let mut dropped = Vec::new();
                for (bit, entry) in entries.iter().enumerate() {
                    if mask & (1 << bit) != 0 {
                        parts.push(entry.to_string());
                        kept.push(*entry);
                    }
                    if mask & (1 << (bit + entries.len())) != 0 {
                        parts.push(format!("!{entry}"));
                        dropped.push(*entry);
                    }
                }
                if dropped.is_empty() || mask.count_ones() > 4 {
                    continue;
                }
                let raw = parts.join(", ");
                let pages = |entry: &str| {
                    let (start, end) = entry.split_once('-').unwrap_or((entry, entry));
                    let start: usize = start.parse().unwrap();
                    let end = end.parse().unwrap_or(total);
                    start..=end
                };
                let fits = |e: &&str| {
                    let span = pages(e);
                    *span.start() <= total && *span.end() <= total
                };
                if !kept.iter().chain(&dropped).all(fits) {
                    let reason = page_range_reason(&raw, total);
                    assert_eq!(reason, Some(OutOfBounds), "{raw} of {total}");
                    continue;
                }
                let requested: Vec<usize> = if kept.is_empty() {
                    (1..=total).collect()
                } else {
                    kept.iter().flat_map(|e| pages(e)).collect()
                };
                let expected: Vec<usize> = requested
                    .into_iter()
                    .filter(|p| !dropped.iter().any(|e| pages(e).contains(p)))
                    .map(|p| p - 1)
                    .collect();
                match parse_page_range(&raw, total) {
                    Ok(selected) => assert_eq!(selected, expected, "{raw} of {total}"),
                    Err(_) => {
                        assert!(expected.is_empty(), "{raw} of {total}");
                        let reason = page_range_reason(&raw, total);
                        assert_eq!(reason, Some(Empty), "{raw} of {total}");
                    }
                }
            }
        }
    }

    #[test]
    fn exclusions_are_checked_against_the_document_and_never_ignored() {
        let cap = MAX_PAGE_RANGE_PAGES;
        for (raw, total, expected) in [
            ("!", 5, Some(Invalid)),
            ("1, !", 5, Some(Invalid)),
            ("!!1", 5, Some(Invalid)),
            ("!0", 5, Some(Invalid)),
            ("!5-3", 5, Some(Invalid)),
            ("1-!5", 5, Some(Invalid)),
            ("!-3", 5, Some(Invalid)),
            ("1 !2", 5, Some(Invalid)),
            ("!200", 150, Some(OutOfBounds)),
            ("1-5, !6", 5, Some(OutOfBounds)),
            ("6, !1", 5, Some(OutOfBounds)),
            ("!3-", 2, Some(OutOfBounds)),
            ("1-4, !1-4", 4, Some(Empty)),
            ("1-4, 2, !1-", 4, Some(Empty)),
            ("!1-", 4, Some(Empty)),
            ("!1-2, !3-", 4, Some(Empty)),
            // The document bound applies before the selection cap.
            (&format!("1-, 1-, !{}", cap + 2), cap + 1, Some(OutOfBounds)),
            (&format!("1-{}, !1", cap + 1), cap + 1, None),
            (&format!("1-{}, !1", cap + 2), cap + 2, Some(TooManyPages)),
            ("!1", usize::MAX, Some(TooManyPages)),
            ("!2-", usize::MAX, None),
            (&format!("!{}", usize::MAX), usize::MAX, Some(TooManyPages)),
        ] {
            assert_eq!(page_range_reason(raw, total), expected, "{raw} of {total}");
        }
        assert_eq!(
            parse_page_range(&format!("1-{}, !1", cap + 1), cap + 1)
                .unwrap()
                .len(),
            cap
        );
    }

    #[test]
    fn exclusion_work_is_bounded_by_entry_counts_and_the_selection_cap() {
        let cap = MAX_PAGE_RANGE_PAGES;
        // Odd pages survive between cap exclusions, so the whole huge document
        // selects exactly the cap without visiting the excluded tail page by page.
        let mut exclusions: Vec<String> = (1..cap).map(|k| format!("!{}", 2 * k)).collect();
        exclusions.push(format!("!{}-", 2 * cap));
        let raw = exclusions.join(",");
        let selected = parse_page_range(&raw, usize::MAX).unwrap();
        assert!(selected.iter().copied().eq((0..cap).map(|k| 2 * k)));

        // Cap entries against cap exclusions, with every entry inside the gaps.
        let entries = vec!["1"; cap].join(",");
        let gaps: Vec<String> = (1..=cap).map(|k| format!("!{}", 2 * k)).collect();
        let crossed = format!("{entries},{}", gaps.join(","));
        assert_eq!(parse_page_range(&crossed, 2 * cap).unwrap(), vec![0; cap]);

        // One exclusion past the cap is refused, whatever its position.
        for extra in ["!1", "!3-"] {
            let over = format!("{extra},{raw}");
            assert_eq!(
                page_range_reason(&over, usize::MAX),
                Some(Invalid),
                "{extra}"
            );
            let error = validate_page_range_syntax(&over).unwrap_err();
            assert!(
                error.contains(&format!("more than the {cap} allowed")),
                "{error}"
            );
        }
        // A syntax error still wins over the exclusion count.
        assert!(
            validate_page_range_syntax(&format!("{raw},!0,!1"))
                .unwrap_err()
                .contains("1-based")
        );
    }

    #[test]
    fn entries_past_the_cap_beside_exclusions_are_refused_never_dropped() {
        let cap = MAX_PAGE_RANGE_PAGES;
        // Excluded entries select nothing, so the entries after them would
        // otherwise go unread: a surviving page, or a page past the document.
        let excluded_ones = "1,".repeat(cap);
        for (raw, total) in [
            (format!("{excluded_ones}2,3,!1"), 3),
            (format!("{excluded_ones}1,99999,!1"), 3),
        ] {
            assert_eq!(page_range_reason(&raw, total), Some(Invalid));
            let error = validate_page_range_syntax(&raw).unwrap_err();
            assert!(
                error.contains(&format!("alongside '!' exclusions, more than the {cap}")),
                "{error}"
            );
        }
        // The cap itself still fits, and the entry after the excluded ones is read.
        let at_cap = format!("{}3,!1", "1,".repeat(cap - 1));
        assert_eq!(parse_page_range(&at_cap, 3).unwrap(), vec![2]);
        let out_of_bounds = format!("{}99999,!1", "1,".repeat(cap - 1));
        assert_eq!(page_range_reason(&out_of_bounds, 3), Some(OutOfBounds));
        // Without exclusions every entry selects a page, so the selection cap reports it.
        let plain = "1,".repeat(cap + 1);
        assert_eq!(
            page_range_reason(plain.trim_end_matches(','), 3),
            Some(TooManyPages)
        );
        // A syntax error still wins over the entry count.
        let late_typo = format!("{excluded_ones}2,!1,!0");
        assert!(
            validate_page_range_syntax(&late_typo)
                .unwrap_err()
                .contains("1-based")
        );
    }

    #[test]
    fn an_uncompiled_range_with_exclusions_fails_only_when_no_book_length_keeps_a_page() {
        use crate::error::SpecError;
        let check = |raw: &str| {
            let range = crate::model::parse_page_range_segments(raw).unwrap();
            plan::checked_page_range(&range, None)
        };
        for raw in ["!1", "!1, !200", "1-, !1-10", "!2-", "3-, !1-5", "1-3, !2"] {
            assert!(check(raw).is_ok(), "{raw}");
        }
        for raw in ["!1-", "1-5, !1-5", "5-, !5-", "2, 2, !1-3"] {
            assert_eq!(check(raw).unwrap_err(), SpecError::EmptyPageRange, "{raw}");
        }
        assert_eq!(
            check(&format!("1-{}, !1", MAX_PAGE_RANGE_PAGES + 2)).unwrap_err(),
            SpecError::TooManySelectedPages(MAX_PAGE_RANGE_PAGES)
        );
    }

    #[test]
    fn signature_balancing_avoids_one_sheet_stubs() {
        let p = plan_signatures(50, 4, true);
        assert_eq!(p.total_sheets, 13);
        assert_eq!(p.padded_pages, 52);
        assert_eq!(p.blank_pages, 2);
        assert_eq!(p.pages_per_sheet, 4);
        assert_eq!(p.sheets_per_sig, vec![4, 3, 3, 3]);
    }

    #[test]
    fn uniform_signatures_pads_final_gathering_to_exact_sheet_count() {
        let spec = ImpositionSpec {
            sheets_per_signature: 4,
            uniform_signatures: true,
            ..Default::default()
        };
        let p = plan_signatures_for_spec(476, &spec);
        assert_eq!(p.total_sheets, 120);
        assert_eq!(p.padded_pages, 480);
        assert_eq!(p.blank_pages, 4);
        assert_eq!(p.sheets_per_sig, vec![4; 30]);
    }

    #[test]
    fn explicit_gatherings_and_uniform_padding_take_precedence_over_balancing() {
        use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};

        fn check(
            plan: &SignaturePlan,
            prefix: &[usize],
            cap: usize,
            uniform: bool,
            balanced: bool,
        ) {
            let sheets = plan.minimum_sheets;
            let covered = prefix.iter().sum::<usize>();
            let tail_size = prefix.last().copied().unwrap_or(cap);
            let sizes = &plan.sheets_per_sig;
            let tail = sizes.strip_prefix(prefix).unwrap();
            let needed = sheets.saturating_sub(covered);
            assert_eq!(tail.len(), needed.div_ceil(tail_size));
            assert!(tail.iter().all(|n| (1..=tail_size).contains(n)));
            if prefix.is_empty() && uniform {
                assert!(tail.iter().all(|&n| n == cap));
            } else {
                assert_eq!(plan.total_sheets, sheets.max(covered));
                if prefix.is_empty() && balanced {
                    assert!(tail.is_sorted_by(|a, b| a >= b));
                    assert!(tail[0] - tail[tail.len() - 1] <= 1);
                } else {
                    assert!(tail.iter().rev().skip(1).all(|&n| n == tail_size));
                }
            }
            assert_eq!(plan.total_sheets, sizes.iter().sum::<usize>());
            assert_eq!(plan.padded_pages, plan.total_sheets * plan.pages_per_sheet);
        }

        let max = MAX_SHEETS_PER_SIGNATURE;
        // Validation rejects invalid sizes. The planner itself clamps them.
        for (custom, prefix) in [
            (None, vec![]),
            (Some(vec![]), vec![]),
            (Some(vec![2, 5]), vec![2, 5]),
            (Some(vec![5, 0]), vec![5, 1]),
            (Some(vec![0, usize::MAX]), vec![1, max]),
            (Some(vec![max, 1, 3]), vec![max, 1, 3]),
        ] {
            for (target, cap) in [(0, 1), (4, 4), (usize::MAX, max)] {
                for (uniform, balanced) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    for format in [Folio, Quarto, Octavo, Sextodecimo] {
                        let spec = ImpositionSpec {
                            format,
                            sheets_per_signature: target,
                            custom_signatures: custom.clone(),
                            uniform_signatures: uniform,
                            balance_signatures: balanced,
                            ..Default::default()
                        };
                        for sheets in [1_usize, 7, 13, 18, max + 3, 2 * max + 2] {
                            let pps = format.pages_per_sheet();
                            let plan = plan_signatures_for_spec(sheets * pps - 1, &spec);
                            assert_eq!(plan.minimum_sheets, sheets);
                            check(&plan, &prefix, cap, uniform, balanced);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn folio_sheet_order_for_8_page_signature() {
        let plan = plan_signatures(8, 2, true);
        let sides = build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Ltr);
        assert_eq!(sides.len(), 4);
        // Outer sheet: front [8 | 1], back [2 | 7] (0-indexed: [7 | 0], [1 | 6])
        assert_eq!(
            (sides[0].cells[0].page, sides[0].cells[1].page),
            (Some(7), Some(0))
        );
        assert_eq!(
            (sides[1].cells[0].page, sides[1].cells[1].page),
            (Some(1), Some(6))
        );
        // Inner sheet: front [6 | 3], back [4 | 5] (0-indexed: [5 | 2], [3 | 4])
        assert_eq!(
            (sides[2].cells[0].page, sides[2].cells[1].page),
            (Some(5), Some(2))
        );
        assert_eq!(
            (sides[3].cells[0].page, sides[3].cells[1].page),
            (Some(3), Some(4))
        );
    }

    #[test]
    fn signature_reprints_match_every_side_and_source_page_of_the_full_job() {
        use DuplexMode::{BacksOnly, Duplex, FrontsOnly, ManualDuplex};
        use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};

        for format in [Folio, Quarto, Octavo, Sextodecimo] {
            let pps = format.pages_per_sheet();
            let total = 5 * pps + 4;
            let range = format!("3-{},1-{},3", 3 * pps + 2, 2 * pps);
            let sources = parse_page_range(&range, total).unwrap();
            for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
                let spec = ImpositionSpec {
                    format,
                    page_direction,
                    page_range: Some(range.clone()),
                    front_flyleaves: 1,
                    back_flyleaves: 1,
                    blank_placement: BlankPlacement::Split,
                    // Oversized at both ends to include entirely blank signatures.
                    custom_signatures: Some(vec![1, 1, 3, 2, 1, 1]),
                    ..Default::default()
                };
                let plan = plan_signatures_for_document(total, &spec);
                let full = build_sheet_sides(&plan, format, page_direction);
                let inspected: Vec<_> =
                    fold::preflight_sides(&plan, format, page_direction).collect();
                assert_eq!(inspected, full);
                for mode in [Duplex, ManualDuplex, FrontsOnly, BacksOnly] {
                    for reverse in [false, true] {
                        let pass = ImpositionSpec {
                            duplex_mode: mode,
                            reverse_manual_backs: reverse,
                            ..spec.clone()
                        };
                        let output = order_sides_for_output(full.clone(), mode, reverse, None);
                        assert_eq!(fold::sides_for_print(&plan, &pass, None), output);
                        for chosen in 0..=plan.sheets_per_sig.len() + 1 {
                            let reprint = fold::sides_for_print(&plan, &pass, Some(chosen));
                            let expected =
                                output.iter().filter(|side| side.sig_index + 1 == chosen);
                            assert!(
                                reprint.iter().eq(expected),
                                "{format:?}, {page_direction:?}, {mode:?}, reverse {reverse}, signature {chosen}"
                            );
                        }
                    }
                }
                for side in full {
                    let preview = preview_imposition(
                        &spec,
                        &ImpositionPreviewQuery {
                            sig_index: Some(side.sig_index),
                            sheet_in_sig: Some(side.sheet_in_sig),
                            is_back: side.is_back,
                            logical_pages: Some(total),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                    let printed = side
                        .cells
                        .iter()
                        .map(|cell| cell.page.map(|i| sources[i] + 1));
                    let displayed = preview.sheet.cells.iter().map(|cell| cell.source_page);
                    assert!(printed.eq(displayed));
                }
            }
        }
    }

    #[test]
    fn duplex_passes_select_whole_sides_and_reverse_only_the_back_stack() {
        use DuplexMode::{BacksOnly, Duplex, FrontsOnly, ManualDuplex};

        fn check(input: &[SheetSide]) {
            for mode in [Duplex, ManualDuplex, FrontsOnly, BacksOnly] {
                for reverse in [false, true] {
                    for chosen in [None, Some(0), Some(1), Some(2), Some(3)] {
                        let mut expected: Vec<_> = input
                            .iter()
                            .enumerate()
                            .filter(|(_, side)| {
                                chosen.is_none_or(|n| n == side.sig_index + 1)
                                    && match mode {
                                        FrontsOnly => !side.is_back,
                                        BacksOnly => side.is_back,
                                        _ => true,
                                    }
                            })
                            .collect();
                        expected.sort_by_key(|&(i, side)| {
                            let second = mode != Duplex && side.is_back;
                            let position = if second && reverse {
                                input.len() - i
                            } else {
                                i
                            };
                            (second, position)
                        });
                        let actual = order_sides_for_output(input.to_vec(), mode, reverse, chosen);
                        assert!(
                            actual.iter().eq(expected.into_iter().map(|(_, side)| side)),
                            "{mode:?}, reverse {reverse}, signature {chosen:?}, input {input:?}"
                        );
                    }
                }
            }
        }

        // Two sheets in the first signature, one in the second. Try every sequence
        // of up to four sides, including missing, repeated and out-of-order sides.
        fn visit(sides: &[SheetSide], input: &mut Vec<SheetSide>) {
            check(input);
            if input.len() < 4 {
                for side in sides {
                    input.push(side.clone());
                    visit(sides, input);
                    input.pop();
                }
            }
        }
        let plan = plan_signatures(12, 2, false);
        let sides = build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Ltr);
        assert_eq!(sides.len(), 6);
        visit(&sides, &mut Vec::new());
    }

    #[test]
    fn schematic_previews_reserve_flyleaves_before_distributing_blank_pages() {
        use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};

        for logical_pages in [None, Some(0)] {
            let query = ImpositionPreviewQuery {
                logical_pages,
                sheet_target: Some(PreviewSheetTarget::InnermostOfLargest),
                ..Default::default()
            };
            for format in [Folio, Quarto, Octavo, Sextodecimo] {
                for (target, front, back) in [
                    (1, 1, 0),
                    (4, 0, 0),
                    (3, 0, 2),
                    (1, MAX_FLYLEAVES, MAX_FLYLEAVES),
                ] {
                    let spec = ImpositionSpec {
                        format,
                        sheets_per_signature: target,
                        custom_signatures: Some(vec![2, 5]),
                        front_flyleaves: front,
                        back_flyleaves: back,
                        blank_placement: BlankPlacement::AllAtFront,
                        ..Default::default()
                    };
                    let preview = preview_imposition(&spec, &query).unwrap();
                    let p = preview.plan;
                    assert_eq!(preview.sheet_index + 1, target);
                    assert_eq!(p.logical_pages, 0);
                    assert_eq!(
                        (p.front_flyleaf_pages, p.back_flyleaf_pages),
                        (2 * front, 2 * back)
                    );
                    assert_eq!(p.padded_pages, 2 * (front + back) + p.blank_pages);
                    assert_eq!(
                        (p.leading_blank_pages, p.trailing_blank_pages),
                        (p.blank_pages, 0)
                    );
                    assert_eq!(p.total_sheets, p.sheets_per_sig.iter().sum::<usize>());
                    assert!(p.sheets_per_sig.iter().all(|&size| size == target));
                    let capacity = target * format.pages_per_sheet();
                    assert_eq!(p.padded_pages, p.sheets_per_sig.len() * capacity);
                    assert_eq!(
                        p.sheets_per_sig.len(),
                        (2 * (front + back)).div_ceil(capacity).max(1)
                    );
                }
            }
            for spec in [
                ImpositionSpec {
                    sheets_per_signature: 0,
                    ..Default::default()
                },
                ImpositionSpec {
                    custom_signatures: Some(vec![0]),
                    ..Default::default()
                },
                ImpositionSpec {
                    page_range: Some("3-1".into()),
                    ..Default::default()
                },
            ] {
                assert!(preview_imposition(&spec, &query).is_err());
            }
        }
    }

    #[test]
    fn preview_imposition_matches_fold_layout_and_suggests_source_rotation() {
        // Landscape PDF on portrait A4 Folio cells -> suggests 90° turn.
        let spec = ImpositionSpec {
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            format: ImpositionFormat::Folio,
            sheets_per_signature: 4,
            trim_marks: true,
            ..Default::default()
        };
        let preview = preview_imposition(
            &spec,
            &ImpositionPreviewQuery {
                is_back: false,
                sheet_in_sig: Some(0),
                sig_index: Some(0),
                sheet_target: None,
                logical_pages: Some(32),
                source_page_w_mm: Some(210.0),
                source_page_h_mm: Some(148.0),
                upright_source: false,
                caliper_mm: Some(0.105),
                margin_inner_mm: None,
                margin_outer_mm: None,
                include_light_table: true,
            },
        )
        .expect("valid preview query");
        assert_eq!(preview.sheet.cells.len(), 2);
        assert_eq!(preview.plan.sheets_per_sig, vec![4, 4]);
        let turn = preview
            .summary
            .source_turn_suggestion
            .expect("landscape PDF on portrait A5 cell should suggest 90° turn");
        assert!(turn.turned_scale > turn.scale + 0.1);
        assert!(preview.light_table.is_some());
    }

    #[test]
    fn preview_query_rejects_unknown_keys() {
        let err = serde_json::from_str::<ImpositionPreviewQuery>(
            r#"{"include_registration_front":true}"#,
        )
        .expect_err("a renamed or unknown key must not be ignored");
        assert!(
            err.to_string().contains("include_registration_front"),
            "{err}"
        );
        serde_json::from_str::<ImpositionPreviewQuery>(r#"{"include_light_table":true}"#)
            .expect("known keys still parse");
    }

    #[test]
    fn preview_imposition_rejects_invalid_dimensions_and_extreme_page_counts() {
        // Negative / zero sheet dimensions must return Err instead of panicking on clamp().
        for bad_w in [-1.0, 0.0, f64::NAN] {
            let bad_spec = ImpositionSpec {
                sheet_width_mm: bad_w,
                sheet_margin_mm: 10.0,
                trim_marks: true,
                page_positioning: PagePositioning::Centered,
                ..Default::default()
            };
            assert!(
                preview_imposition(&bad_spec, &ImpositionPreviewQuery::default()).is_err(),
                "expected Err for sheet_width_mm={bad_w}"
            );
        }

        // Extreme logical_pages must fail validation instead of exhausting memory.
        let valid_spec = ImpositionSpec {
            duplex_mode: DuplexMode::ManualDuplex,
            ..Default::default()
        };
        assert!(
            preview_imposition(
                &valid_spec,
                &ImpositionPreviewQuery {
                    logical_pages: Some(2_000_000_000),
                    ..Default::default()
                },
            )
            .is_err()
        );

        // Modal reference page size ignores a single odd-sized cover page.
        let modal = dominant_page_size_pt([
            (612.0, 792.0), // 1 Letter cover
            (419.5, 595.3), // 7 A5 body pages
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
        ]);
        assert_eq!(modal, Some((419.5, 595.3)));
    }

    #[test]
    fn fold_layout_tables_are_internally_consistent() {
        for fmt in [
            ImpositionFormat::Folio,
            ImpositionFormat::Quarto,
            ImpositionFormat::Octavo,
            ImpositionFormat::Sextodecimo,
        ] {
            let l = fmt.layout();
            assert_eq!(fmt.grid_dims(), (l.cols, l.rows));
            assert_eq!(fmt.pages_per_sheet(), l.pages_per_sheet);
            assert_eq!(fmt.spine_fold_layers(), l.spine_fold_layers);
            assert_eq!(l.pages_per_sheet, l.cols * l.rows * 2);
            assert_eq!(l.spine_fold_layers, l.pages_per_sheet / 4);
            assert_eq!(l.front_cells_ltr.len(), l.cols * l.rows);
            assert_eq!(l.back_cells_ltr.len(), l.cols * l.rows);
            assert!(l.centerfold_row < l.rows);
            assert_eq!(l.spine_fold_fracs.len(), l.cols / 2);

            let mut seen_pages = BTreeSet::new();
            for side in [l.front_cells_ltr, l.back_cells_ltr] {
                for (i, c) in side.iter().enumerate() {
                    assert_eq!((c.row, c.col), (i / l.cols, i % l.cols), "{fmt:?}");
                    assert!(c.leaf_depth(l.pages_per_sheet) < l.spine_fold_layers);
                    let p = c.sig_page(l.pages_per_sheet, l.pages_per_sheet, 0);
                    assert!(p < l.pages_per_sheet);
                    assert!(seen_pages.insert(p), "duplicate sig_page in {fmt:?}");
                }
            }
            assert_eq!(seen_pages.len(), l.pages_per_sheet);
        }
    }
}
