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
