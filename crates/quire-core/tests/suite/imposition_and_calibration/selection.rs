use super::{
    ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec, plan_signatures_for_document,
    preview_imposition, synthetic_pdf,
};
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs, ImposePdfArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::model::NodeId;
use quire_core::session::{ImpositionPatch, QuireSession};
use quire_core::structure::PhysicalSplitSpec;

#[test]
fn every_document_plan_keeps_the_selected_copies_but_samples_each_repeated_page_once() {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("source.pdf"), synthetic_pdf(12, 148., 210.))
        .unwrap();
    for (range, copies, sample) in [
        ("+7-+8, +3, 5-6", vec![7, 8, 3, 5, 6], vec![]),
        ("10-,5,5-7,7", vec![10, 11, 12, 5, 5, 6, 7, 7], vec![5, 7]),
        ("4,4,4,4,4,4,5,5", vec![4, 4, 4, 4, 4, 4, 5, 5], vec![4, 5]),
        (
            "2-6,4-6,2-4",
            vec![2, 3, 4, 5, 6, 4, 5, 6, 2, 3, 4],
            vec![4, 5, 6, 2],
        ),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    page_range: Some(Some(range.into())),
                    sheets_per_signature: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        let plan = settings.compiled_signature_plan.unwrap();
        let indices: Vec<_> = copies.iter().map(|page| page - 1).collect();
        assert_eq!(plan.logical_pages, copies.len());
        assert_eq!(plan.source_page_indices.as_ref(), Some(&indices));
        let report = session.inspect_structure(0, 1).unwrap();
        assert_eq!(report.volumes[0].estimated_signature_plan, plan);
        assert_eq!(session.compile_and_inspect(1).unwrap().signature_plan, plan);
        let preview = super::selected_geometry::preview(
            &mut session,
            &settings.imposition,
            Default::default(),
        );
        let imposed = session.impose_volume(1).unwrap();
        assert_eq!(preview.plan, plan);
        assert_eq!(imposed.plan, plan);
        let distinct = copies
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        for warnings in [
            settings.structured_warnings,
            preview.structured_warnings,
            imposed.structured_warnings,
        ] {
            let repeats = warnings.iter().find_map(|w| match &w.detail {
                Some(WarningDetail::PageRangeDuplicates {
                    duplicate_count,
                    sample_pages,
                }) => Some((*duplicate_count, sample_pages)),
                _ => None,
            });
            assert_eq!(
                repeats,
                (!sample.is_empty()).then_some((copies.len() - distinct, &sample))
            );
        }
    }
}

// A correct clipping rectangle and matrix can still paint the wrong page.
// Follow each Do operator to the synthetic source's one-based page marker.
fn printed_cells(
    doc: &lopdf::Document,
    page: u32,
    cols: usize,
    rows: usize,
) -> lopdf::Result<Vec<Option<(usize, i8)>>> {
    let id = doc.get_pages()[&page];
    let resources = doc.get_dictionary(id)?.get(b"Resources")?.as_dict()?;
    let mut grid = vec![None; cols * rows];
    for placement in super::page_placements(doc, page) {
        let forms = resources.get(b"XObject")?.as_dict()?;
        let form = forms
            .get_deref(placement.name.as_bytes(), doc)?
            .as_stream()?;
        let text = String::from_utf8(form.get_plain_content()?).unwrap();
        let (_, marker) = text.rsplit_once("% page ").expect("synthetic page marker");
        let source = marker.trim().parse::<usize>().unwrap();
        let [x, y, w, h] = placement.clip;
        let col = (x / w).round() as usize;
        let row = (y / h).round() as usize;
        assert!(col < cols && row < rows);
        let turns = super::quarter_turn(&placement.m);
        assert!(grid[row * cols + col].replace((source, turns)).is_none());
    }
    Ok(grid)
}

#[test]
fn exported_forms_follow_the_selected_copies_on_each_print_pass_and_reprint() -> lopdf::Result<()> {
    use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};
    use quire_core::impose::{
        DuplexMode::*, FlipEdge, PageDirection, SourceRotation, build_sheet_sides,
        impose_loaded_pdf_with_options, load_pdf_for_imposition, order_sides_for_output,
        parse_page_range,
    };

    for format in [Folio, Quarto, Octavo, Sextodecimo] {
        let pps = format.pages_per_sheet();
        let total = 4 * pps;
        let pdf = load_pdf_for_imposition(&synthetic_pdf(total, 40., 45.)).unwrap();
        // Start on an even source page and repeat it in another signature.
        let range = format!("{pps}-,1-{pps}");
        let sources = parse_page_range(&range, total).unwrap();
        for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
            let mut spec = ImpositionSpec {
                format,
                page_direction,
                front_flyleaves: 1,
                custom_signatures: Some(vec![2, 3]),
                source_rotation: SourceRotation::OddCwEvenCcw,
                flip_edge: FlipEdge::LongEdge,
                page_range: Some(range.clone()),
                ..Default::default()
            };
            let plan = plan_signatures_for_document(total, &spec);
            let sides = build_sheet_sides(&plan, format, page_direction);
            for (mode, reverse) in [
                (Duplex, true),
                (ManualDuplex, false),
                (ManualDuplex, true),
                (FrontsOnly, true),
                (BacksOnly, false),
                (BacksOnly, true),
            ] {
                spec.duplex_mode = mode;
                spec.reverse_manual_backs = reverse;
                for chosen in [None, Some(2)] {
                    let expected = order_sides_for_output(sides.clone(), mode, reverse, chosen);
                    let output = impose_loaded_pdf_with_options(&pdf, &spec, 0.1, chosen).unwrap();
                    let doc = lopdf::Document::load_mem(&output.pdf_bytes)?;
                    assert_eq!(doc.get_pages().len(), expected.len());
                    for (page, side) in (1..).zip(expected) {
                        // Landscape, long edge. A reversed manual stack still turns only backs.
                        let turn = super::quarter_turn(&super::side_matrix(&doc, page));
                        assert_eq!(turn, if side.is_back { 2 } else { 0 });
                        let cells: Vec<_> = side
                            .cells
                            .iter()
                            .map(|c| {
                                let source = sources[c.page?] + 1;
                                let turn = if source % 2 == 1 { 1 } else { -1 };
                                Some((source, if c.rotate_180 { -turn } else { turn }))
                            })
                            .collect();
                        assert_eq!(
                            printed_cells(&doc, page, side.cols, side.rows)?,
                            cells,
                            "{format:?} {page_direction:?} {mode:?} reverse={reverse} signature={chosen:?} PDF page={page}",
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn printed_sewing_rings_straddle_the_middle_pages_of_each_signature() -> lopdf::Result<()> {
    use super::{ALL_FORMATS, MM_TO_PT, PageDirection, SewingMarksMode, SewingMarksSpec};

    let depths = [1, 3];
    for format in ALL_FORMATS {
        let (cols, rows) = format.grid_dims();
        let pps = format.pages_per_sheet();
        let pdf = synthetic_pdf(depths.iter().sum::<usize>() * pps, 40., 45.);
        for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
            let spec = ImpositionSpec {
                format,
                page_direction,
                custom_signatures: Some(depths.to_vec()),
                sewing_marks: SewingMarksSpec {
                    mode: SewingMarksMode::SignatureCenter,
                    ..Default::default()
                },
                ..Default::default()
            };
            let imposed = super::impose_folio_pdf(&pdf, &spec).unwrap();
            let doc = lopdf::Document::load_mem(&imposed.pdf_bytes)?;
            let cell_w = spec.sheet_width_mm * MM_TO_PT / cols as f64;
            let cell_h = spec.sheet_height_mm * MM_TO_PT / rows as f64;
            let mut sides = doc.get_pages().into_keys();
            let mut offset = 0;
            for sheets in depths {
                let middle = offset + sheets * pps / 2;
                let mut stations = 0;
                for page in sides.by_ref().take(2 * sheets) {
                    let cells = printed_cells(&doc, page, cols, rows)?;
                    // Each ring's local origin is its piercing point, in sheet points.
                    let ops = super::decode_page_ops(&doc, page);
                    for ring in ops.lines().filter_map(|l| l.strip_prefix("q 1 0 0 1 ")) {
                        let mut coords = ring.split_whitespace().map(|s| s.parse::<f64>().unwrap());
                        let x = coords.next().unwrap();
                        let y = coords.next().unwrap();
                        let col = (x / cell_w).round() as usize;
                        let row = (y / cell_h).floor() as usize;
                        assert!((x - col as f64 * cell_w).abs() < 0.001);
                        assert!((1..cols).contains(&col) && row < rows);
                        let right = row * cols + col;
                        let mut pair = [right - 1, right].map(|i| cells[i].unwrap().0);
                        pair.sort_unstable();
                        assert_eq!(
                            pair,
                            [middle, middle + 1],
                            "{format:?} {page_direction:?} side {page}"
                        );
                        stations += 1;
                    }
                }
                assert_eq!(stations, spec.sewing_marks.stations);
                offset += sheets * pps;
            }
        }
    }
    Ok(())
}

#[test]
fn rejected_ranges_keep_the_confirmed_plan_and_undo_depth_and_report_the_correct_bound() {
    use quire_core::error::{ErrorCode, ErrorReason};
    use quire_core::model::MAX_PAGE_RANGE_PAGES;

    let mut session = QuireSession::new();
    session
        .import_pdf(Some("source.pdf"), synthetic_pdf(12, 148., 210.))
        .unwrap();
    let set_range = |session: &mut QuireSession, range: &str| {
        session.set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(Some(range.into())),
                ..Default::default()
            },
        )
    };
    let valid = set_range(&mut session, "5,3,5").unwrap();
    let depth = session.undo_depth();
    let excessive = "1-,".repeat(MAX_PAGE_RANGE_PAGES / 12) + "1-";
    for raw in [
        "1,,3",
        "0-8",
        "10-4",
        "1-2-3",
        "18446744073709551617",
        "13-",
        "1-13",
        &excessive,
    ] {
        let error = set_range(&mut session, raw).unwrap_err().to_structured();
        assert_eq!(error.code, ErrorCode::InvalidInput);
        if raw == excessive {
            assert_eq!(error.reason, Some(ErrorReason::TooManySelectedPages));
            assert_eq!(error.limit, Some(MAX_PAGE_RANGE_PAGES as u64));
        } else if raw == "13-" || raw == "1-13" {
            let range = error.range.unwrap();
            assert_eq!(range.field, "page_range");
            assert_eq!((range.max, range.got), (12.0, 13.0));
        } else {
            assert_eq!(error.reason, Some(ErrorReason::InvalidPageRange));
        }
        assert_eq!(session.undo_depth(), depth);
        let current = session.get_volume_settings(1).unwrap();
        assert_eq!(current.imposition, valid.imposition);
        assert_eq!(
            current.compiled_signature_plan,
            valid.compiled_signature_plan
        );
    }
    let cleared = set_range(&mut session, " ").unwrap();
    assert!(
        cleared
            .compiled_signature_plan
            .unwrap()
            .source_page_indices
            .is_none()
    );
}

#[test]
fn uncompiled_ranges_reject_only_selections_that_cannot_fit_any_document() {
    use quire_core::error::ErrorReason;
    use quire_core::model::MAX_PAGE_RANGE_PAGES as CAP;

    let mut session = QuireSession::new();
    session
        .import_source(
            &quire_core::importer::MarkdownImporter,
            b"# Opening\n\nText.",
        )
        .unwrap();
    let mut set_range = |raw: &str| {
        session.set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(Some(raw.into())),
                ..Default::default()
            },
        )
    };
    // The estimate cannot tell where an open range will end, or even whether
    // its first page will exist. The highest required page is a lower bound.
    for raw in ["1-".into(), format!("{CAP}-"), format!("1-,{}", CAP - 1)] {
        let settings = set_range(&raw).unwrap();
        assert!(settings.compiled_signature_plan.is_none());
        assert_eq!(
            settings.imposition.page_range.as_deref(),
            Some(raw.as_str())
        );
    }
    for raw in [
        format!("1-{}", CAP + 1),
        format!("1-,{CAP}"),
        "1,".repeat(CAP) + "1",
    ] {
        let error = set_range(&raw).unwrap_err().to_structured();
        assert_eq!(error.reason, Some(ErrorReason::TooManySelectedPages));
        assert_eq!(error.limit, Some(CAP as u64));
    }
    let malformed = "1,".repeat(CAP + 2) + "0";
    assert_eq!(
        set_range(&malformed).unwrap_err().to_structured().reason,
        Some(ErrorReason::InvalidPageRange)
    );
}

#[test]
fn excluded_pages_leave_the_saved_plan_and_a_range_that_keeps_nothing_is_refused() {
    use quire_core::error::{ErrorCode, ErrorReason};

    let mut session = QuireSession::new();
    session
        .import_pdf(Some("source.pdf"), synthetic_pdf(12, 148., 210.))
        .unwrap();
    let set_range = |session: &mut QuireSession, range: &str| {
        session.set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(Some(range.into())),
                ..Default::default()
            },
        )
    };
    for (raw, pages) in [
        ("!1", (2..=12).collect::<Vec<usize>>()),
        ("!1, !12", (2..=11).collect()),
        ("1-6, !2-3, 5", vec![1, 4, 5, 6, 5]),
    ] {
        let plan = set_range(&mut session, raw)
            .unwrap()
            .compiled_signature_plan
            .unwrap();
        let sources: Vec<usize> = plan.source_page_indices.unwrap();
        assert_eq!(
            sources,
            pages.iter().map(|p| p - 1).collect::<Vec<_>>(),
            "{raw}"
        );
        assert_eq!(plan.logical_pages, pages.len(), "{raw}");
    }
    let depth = session.undo_depth();
    let kept = session.get_volume_settings(1).unwrap().imposition;
    for raw in ["!13", "1-4, !1-4", "!1-", "!!1"] {
        let error = set_range(&mut session, raw).unwrap_err().to_structured();
        assert_eq!(error.code, ErrorCode::InvalidInput, "{raw}");
        match raw {
            "!13" => assert_eq!(error.range.map(|r| (r.max, r.got)), Some((12.0, 13.0))),
            "!!1" => assert_eq!(error.reason, Some(ErrorReason::InvalidPageRange)),
            _ => assert_eq!(error.reason, Some(ErrorReason::EmptyPageRange), "{raw}"),
        }
        assert_eq!(session.undo_depth(), depth);
        assert_eq!(session.get_volume_settings(1).unwrap().imposition, kept);
    }

    // Before typesetting, an open entry can still keep a page as the book grows.
    let mut draft = QuireSession::new();
    draft
        .import_source(
            &quire_core::importer::MarkdownImporter,
            b"# Opening\n\nText.",
        )
        .unwrap();
    for raw in ["!1", "!1, !200", "1-, !1-10"] {
        assert!(set_range(&mut draft, raw).is_ok(), "{raw}");
    }
    for raw in ["!1-", "1-5, !1-5", "5-, !5-"] {
        let error = set_range(&mut draft, raw).unwrap_err().to_structured();
        assert_eq!(error.reason, Some(ErrorReason::EmptyPageRange), "{raw}");
    }
}

#[test]
fn one_gathering_uses_only_the_sheets_required_by_selected_pages_and_flyleaves() {
    use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};
    for format in [Folio, Quarto, Octavo, Sextodecimo] {
        let pps = format.pages_per_sheet();
        for count in [1, 2, 4, 5, 63, 64, 65] {
            for surplus in [0, 1, pps - 1] {
                let pages = count * pps - surplus;
                for uniform_signatures in [false, true] {
                    for custom_signatures in [None, Some(vec![8, 8]), Some(vec![64, 1])] {
                        let mut spec = ImpositionSpec {
                            format,
                            uniform_signatures,
                            custom_signatures,
                            page_range: Some(format!("3-{}", pages + 2)),
                            ..Default::default()
                        };
                        let total = pages + 9;
                        for (front, back) in [(0, 0), (1, 2), (3, 1)] {
                            spec.front_flyleaves = front;
                            spec.back_flyleaves = back;
                            let occupied = pages + 2 * (front + back);
                            let plan = plan_signatures_for_document(total, &spec);
                            let needed = plan.minimum_sheets;
                            assert!(needed <= plan.total_sheets);
                            assert!((needed - 1) * pps < occupied && occupied <= needed * pps);
                            let preview = preview_imposition(
                                &spec,
                                &ImpositionPreviewQuery {
                                    logical_pages: Some(total),
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                            assert_eq!(preview.plan, plan);
                            let uniform: Vec<_> = preview
                                .structured_warnings
                                .iter()
                                .filter_map(|w| {
                                    if let Some(WarningDetail::UniformSignaturePadding {
                                        extra_sheets,
                                        extra_blank_pages,
                                    }) = w.detail
                                    {
                                        assert!(!w.is_informational());
                                        Some((extra_sheets, extra_blank_pages))
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            let extra = plan.total_sheets - needed;
                            let expected = (spec.custom_signatures.is_none()
                                && uniform_signatures
                                && extra > 0)
                                .then_some((extra, extra * pps));
                            assert_eq!(uniform, expected.as_slice());
                            if needed <= quire_core::model::MAX_SHEETS_PER_SIGNATURE {
                                let booklet = ImpositionSpec {
                                    sheets_per_signature: needed,
                                    custom_signatures: None,
                                    ..spec.clone()
                                };
                                let single = plan_signatures_for_document(total, &booklet);
                                assert_eq!(single.sheets_per_sig, [needed]);
                                assert!(single.blank_pages < pps);
                                assert_eq!(single.blank_pages + occupied, single.padded_pages);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn empty_passes_follow_the_printed_cells_across_folds_ranges_and_blank_positions() {
    use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};
    use quire_core::impose::{BlankPlacement::*, DuplexMode::*, build_sheet_sides};

    for format in [Folio, Quarto, Octavo, Sextodecimo] {
        let pps = format.pages_per_sheet();
        for selected in [1, 2, 3, pps - 1, pps, pps + 1, 3 * pps + 1] {
            for placement in [AllAtBack, MoreInBack, Split, MoreInFront, AllAtFront] {
                for mode in [FrontsOnly, BacksOnly, Duplex, ManualDuplex] {
                    for (front, back) in [(0, 0), (1, 2), (3, 1)] {
                        let spec = ImpositionSpec {
                            format,
                            duplex_mode: mode,
                            page_range: Some(format!("3-{}", selected + 2)),
                            blank_placement: placement,
                            custom_signatures: Some(vec![2, 1, 1]),
                            front_flyleaves: front,
                            back_flyleaves: back,
                            ..Default::default()
                        };
                        let preview = preview_imposition(
                            &spec,
                            &ImpositionPreviewQuery {
                                logical_pages: Some(selected + 4),
                                ..Default::default()
                            },
                        )
                        .unwrap();
                        let sides = build_sheet_sides(&preview.plan, format, spec.page_direction);
                        let mut expected = Vec::new();
                        for index in 0..preview.plan.sheets_per_sig.len() {
                            let mut first_source = None;
                            let mut printed = false;
                            for side in sides.iter().filter(|s| s.sig_index == index) {
                                for page in side.cells.iter().filter_map(|c| c.page) {
                                    first_source =
                                        Some((page + 3).min(first_source.unwrap_or(usize::MAX)));
                                    printed |= match mode {
                                        FrontsOnly => !side.is_back,
                                        BacksOnly => side.is_back,
                                        Duplex | ManualDuplex => true,
                                    };
                                }
                            }
                            if !printed && let Some(first) = first_source {
                                expected.push((index + 1, first));
                            }
                        }
                        let signatures: Vec<_> = expected.iter().map(|&(sig, _)| sig).collect();
                        expect_blank_output(
                            &preview.structured_warnings,
                            &signatures,
                            &[],
                            mode == BacksOnly,
                        );
                        if let [(_, first)] = expected.as_slice() {
                            let notice = preview
                                .structured_warnings
                                .iter()
                                .find(|w| w.code == WarningCode::EmptySignaturePass)
                                .unwrap();
                            assert_eq!(notice.page, Some(*first), "{spec:?}");
                        }
                    }
                }
            }
        }
    }
}

fn expect_blank_output(
    warnings: &[StructuredWarning],
    empty: &[usize],
    blank: &[usize],
    backs_only: bool,
) {
    let mut seen_pass = false;
    let mut seen_signature = false;
    for warning in warnings
        .iter()
        .filter(|w| w.code == WarningCode::EmptySignaturePass)
    {
        assert!(!warning.is_informational());
        match &warning.detail {
            Some(WarningDetail::EmptySignaturePass {
                signature,
                additional_signatures,
                backs_only: backs,
            }) => {
                assert!(!seen_pass);
                seen_pass = true;
                assert_eq!(backs, &backs_only);
                assert_eq!(
                    Some((signature, additional_signatures.as_slice())),
                    empty.split_first()
                );
                if !additional_signatures.is_empty() {
                    assert!(warning.page.is_none());
                }
            }
            Some(WarningDetail::BlankSignatureSelection { signatures }) => {
                assert!(!seen_signature);
                seen_signature = true;
                assert_eq!(signatures, blank);
            }
            _ => panic!("unexpected empty print report {warning:?}"),
        }
    }
    assert_eq!(seen_pass, !empty.is_empty(), "{warnings:?}");
    assert_eq!(seen_signature, !blank.is_empty(), "{warnings:?}");
}

#[test]
fn compiled_blanks_group_by_pass_and_signature_and_follow_the_requested_reprint() {
    use quire_core::impose::DuplexMode::*;
    use quire_core::model::ChapterStart;
    use quire_core::session::{TocPatch, TypographyPatch};
    let mut session = QuireSession::new();
    session.add_font_bytes(crate::common::load_test_font_bytes().unwrap());
    session
        .import_source(
            &quire_core::importer::MarkdownImporter,
            b"# One\n\nA\n\n# Two\n\nB\n\n# Three\n\nC\n\n# Four\n\nD\n\n# Five\n\nE",
        )
        .unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_start: Some(ChapterStart::Recto),
                include_title_page: Some(false),
                include_end_page: Some(false),
                toc: Some(TocPatch {
                    enabled: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        session.compile_and_inspect(1).unwrap().blank_verso_pages,
        [2, 4, 6, 8]
    );

    for mode in [FrontsOnly, BacksOnly, Duplex, ManualDuplex] {
        let backs = mode == BacksOnly;
        // Single folio sheets carry slots 1 and 4 on the front, 2 and 3 on the back.
        let mixed = if backs { "1,2,4,3" } else { "2,1,3,4" };
        let range = format!("{mixed},2,4,6,8,{mixed},2,4,6,8,1,3,5,7");
        let passes: &[usize] = if matches!(mode, FrontsOnly | BacksOnly) {
            &[1, 3]
        } else {
            &[]
        };
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    format: Some(ImpositionFormat::Folio),
                    sheets_per_signature: Some(1),
                    duplex_mode: Some(mode),
                    page_range: Some(Some(range)),
                    ..Default::default()
                },
            )
            .unwrap();
        let preview = super::selected_geometry::preview(
            &mut session,
            &settings.imposition,
            Default::default(),
        );
        let mut reports = print_reports(&mut session);
        reports.remove(2); // reprints are checked individually below
        reports.push(settings.structured_warnings);
        reports.push(preview.structured_warnings);
        for report in &reports {
            expect_blank_output(report, passes, &[2, 4], backs);
        }
        for signature in 1..=5 {
            let single = session.impose_volume_signature(1, Some(signature)).unwrap();
            let pass = passes.contains(&signature).then_some(signature);
            let blank = [2, 4].contains(&signature).then_some(signature);
            expect_blank_output(
                &single.structured_warnings,
                pass.as_slice(),
                blank.as_slice(),
                backs,
            );
            assert!(
                single
                    .structured_warnings
                    .iter()
                    .filter(|w| w.code == WarningCode::EmptySignaturePass)
                    .all(|w| w.page.is_none())
            );
        }
    }
}

#[test]
fn blank_book_leaves_are_reported_without_a_range_and_padding_alone_is_quiet() {
    use quire_core::session::{TocPatch, TypographyPatch};
    let mut session = QuireSession::new();
    session.add_font_bytes(crate::common::load_test_font_bytes().unwrap());
    session
        .import_source(
            &quire_core::importer::MarkdownImporter,
            b"# Opening\n\nSome text.",
        )
        .unwrap();
    let inserts = (1..=2)
        .map(|i| {
            serde_json::from_value(serde_json::json!({
                "id": format!("insert{i}"), "kind":"blank_leaf", "position":{"slot":"before_title"}
            }))
            .unwrap()
        })
        .collect();
    session
        .set_typography(
            1,
            TypographyPatch {
                added_pages: Some(inserts),
                include_title_page: Some(false),
                include_end_page: Some(false),
                toc: Some(TocPatch {
                    enabled: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .set_imposition(
            1,
            ImpositionPatch {
                custom_signatures: Some(Some(vec![1, 1, 1])),
                blank_placement: Some(quire_core::impose::BlankPlacement::AllAtBack),
                ..Default::default()
            },
        )
        .unwrap();
    for report in print_reports(&mut session) {
        expect_blank_output(&report, &[], &[1], false);
        assert!(
            report
                .iter()
                .all(|w| w.code != WarningCode::PageRangeApplied)
        );
    }
    for signature in [2, 3] {
        let single = session.impose_volume_signature(1, Some(signature)).unwrap();
        expect_blank_output(&single.structured_warnings, &[], &[], false);
    }
}

#[test]
fn a_blank_pass_keeps_its_sheet_but_warns_only_on_affected_exports() {
    use quire_core::impose::DuplexMode;

    let mut session = QuireSession::new();
    session
        .import_pdf(Some("pages.pdf"), synthetic_pdf(9, 128., 190.))
        .unwrap();
    for duplex_mode in [
        DuplexMode::BacksOnly,
        DuplexMode::FrontsOnly,
        DuplexMode::Duplex,
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    duplex_mode: Some(duplex_mode),
                    custom_signatures: Some(Some(vec![2, 1])),
                    ..Default::default()
                },
            )
            .unwrap();
        let second = session.impose_volume_signature(1, Some(2)).unwrap();
        assert_eq!(
            second.output_pdf_pages,
            if duplex_mode == DuplexMode::Duplex {
                2
            } else {
                1
            }
        );
        let mut reports = print_reports(&mut session);
        let first = reports.remove(2);
        assert!(
            !first
                .iter()
                .any(|w| w.code == WarningCode::EmptySignaturePass)
        );
        reports.push(settings.structured_warnings);
        reports.push(second.structured_warnings);
        for report in reports {
            let found: Vec<_> = report
                .iter()
                .filter(|w| w.code == WarningCode::EmptySignaturePass)
                .collect();
            if duplex_mode == DuplexMode::BacksOnly {
                assert_eq!(found.len(), 1, "{report:?}");
                assert_eq!(found[0].page, Some(9));
                assert_eq!(
                    found[0].detail,
                    Some(WarningDetail::EmptySignaturePass {
                        signature: 2,
                        backs_only: true,
                        additional_signatures: Vec::new(),
                    })
                );
            } else {
                assert!(found.is_empty());
            }
        }
    }
}

fn print_reports(session: &mut QuireSession) -> Vec<Vec<StructuredWarning>> {
    let mut reports = vec![session.compile_and_inspect(1).unwrap().structured_warnings];
    for (signature_index, all_signatures_zip) in [(None, false), (Some(1), false), (None, true)] {
        let output = session
            .execute(CoreCommand::ImposePdf(ImposePdfArgs {
                volume_id: 1,
                signature_index,
                all_signatures_zip,
            }))
            .unwrap();
        reports.push(match output {
            CoreOutput::ImposedPdf(result) => result.structured_warnings,
            CoreOutput::ImposedSignaturesZip {
                structured_warnings,
                ..
            } => structured_warnings,
            _ => panic!("missing print report"),
        });
    }
    reports
}

#[test]
fn a_range_counts_distinct_source_pages_across_all_exports_and_never_leaks_into_test_print() {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("pages.pdf"), synthetic_pdf(12, 148., 210.))
        .unwrap();
    for (range, selection) in [
        ("1-", None),
        ("1-4,5-12", None),
        ("1-7", Some((7, false))),
        ("9-,1-8", Some((12, true))),
        ("3,3,1,1", Some((2, true))),
        ("1-6,1-6", Some((6, false))),
        ("", None),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    page_range: Some(Some(range.into())),
                    sheets_per_signature: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut reports = print_reports(&mut session);
        reports.push(settings.structured_warnings);
        for warnings in reports {
            let found: Vec<_> = warnings
                .iter()
                .filter_map(|w| match w.detail {
                    Some(WarningDetail::PageRangeSelection {
                        selected_pages,
                        total_pages,
                        reordered,
                        only_blank: false,
                    }) => {
                        assert_eq!(total_pages, 12);
                        assert_eq!(w.code, WarningCode::PageRangeApplied);
                        assert!(!w.is_informational());
                        Some((selected_pages, reordered))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(found, selection.as_slice(), "{range}");
        }
        for imposed_sheet in [false, true] {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    page: 8,
                    node_id: None,
                    imposed_sheet,
                }))
                .unwrap()
            else {
                panic!("missing sample")
            };
            assert!(
                structured_warnings
                    .iter()
                    .all(|w| w.code != WarningCode::PageRangeApplied)
            );
        }
    }
}

#[test]
fn only_a_compiled_selection_entirely_on_blank_pages_warns_across_print_paths() {
    use quire_core::model::ChapterStart;
    use quire_core::session::{TocPatch, TypographyPatch};
    use quire_core::typeset::MemoryProfile;
    fn selections(report: &[StructuredWarning]) -> Vec<bool> {
        report
            .iter()
            .filter_map(|w| match w.detail {
                Some(WarningDetail::PageRangeSelection { only_blank, .. }) => {
                    assert!(!w.is_informational());
                    Some(only_blank)
                }
                _ => None,
            })
            .collect()
    }
    for profile in [MemoryProfile::Balanced, MemoryProfile::LowMemory] {
        let mut session = QuireSession::new();
        session.set_memory_profile(profile);
        session.add_font_bytes(crate::common::load_test_font_bytes().unwrap());
        session
            .import_source(
                &quire_core::importer::MarkdownImporter,
                b"# First\n\nOne.\n\n# Middle\n\nTwo.\n\n# Last\n\nThree.",
            )
            .unwrap();
        session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_start: Some(ChapterStart::Recto),
                    running_headers: Some(false),
                    include_title_page: Some(false),
                    include_end_page: Some(false),
                    toc: Some(TocPatch {
                        enabled: Some(false),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        for (range, blank, swapped) in [
            ("2", true, None),
            ("2,3", false, Some(3)),
            ("4,2,4", true, None),
            ("1,3", false, Some(3)),
        ] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        page_range: Some(Some(range.into())),
                        ..Default::default()
                    },
                )
                .unwrap();
            if let Some(cached) = &settings.compiled_structured_warnings {
                assert_eq!(selections(cached), [blank]);
                assert_eq!(selections(&settings.structured_warnings), [blank]);
            } else {
                assert!(!selections(&settings.structured_warnings).contains(&true));
            }
            let mut reports = print_reports(&mut session);
            let diag = session.compiled_diagnostics(1).unwrap();
            assert_eq!(diag.blank_verso_pages, [2, 4]);
            reports.push(session.get_volume_settings(1).unwrap().structured_warnings);
            let preview = super::selected_geometry::preview(
                &mut session,
                &settings.imposition,
                ImpositionPreviewQuery::default(),
            );
            reports.push(preview.structured_warnings);
            for report in reports {
                assert_eq!(
                    report
                        .iter()
                        .find(|w| w.code == WarningCode::PageSidesSwapped)
                        .and_then(|w| w.page),
                    swapped,
                    "{profile:?} {range} {report:?}"
                );
                assert_eq!(
                    selections(&report),
                    [blank],
                    "{profile:?} {range} {report:?}"
                );
            }
        }
    }
}

#[test]
fn every_print_report_distinguishes_unassigned_from_deliberately_excluded_chapters() {
    for omitted in [1, 2, 3] {
        let mut session = QuireSession::new();
        session.add_font_bytes(crate::common::load_test_font_bytes().unwrap());
        session
            .import_source(
                &quire_core::importer::MarkdownImporter,
                b"# First\n\nOne.\n\n# Middle\n\nTwo.\n\n# Last\n\nThree.",
            )
            .unwrap();
        let spec = PhysicalSplitSpec {
            title: "Only".into(),
            subtitle: None,
            author_line: None,
            node_ids: (1..=3).filter(|i| *i != omitted).map(NodeId).collect(),
            include_toc: None,
            toc: None,
        };
        session.set_physical_splits(vec![spec]).unwrap();
        for deliberately_excluded in [false, true] {
            if deliberately_excluded {
                session
                    .update_node(NodeId(omitted), None, None, Some(true))
                    .unwrap();
            }
            for report in print_reports(&mut session) {
                let count = report
                    .iter()
                    .filter(|w| {
                        matches!(
                            w.detail,
                            Some(WarningDetail::UnassignedChapters { count: 1 })
                        )
                    })
                    .count();
                assert_eq!(
                    count,
                    usize::from(!deliberately_excluded),
                    "{omitted}: {report:?}"
                );
            }
        }
    }
}
