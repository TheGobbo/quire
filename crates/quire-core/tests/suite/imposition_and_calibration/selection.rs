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
