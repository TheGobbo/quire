use super::synthetic_pdf;
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs, ImposePdfArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::model::NodeId;
use quire_core::session::{ImpositionPatch, QuireSession};
use quire_core::structure::PhysicalSplitSpec;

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
