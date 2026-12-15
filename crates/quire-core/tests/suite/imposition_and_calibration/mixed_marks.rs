use super::{
    Document, DuplexMode, ImpositionPreviewQuery, MM_TO_PT, SourceRotation, decode_page_ops,
    selected_geometry::preview, synthetic_pdf_with_sizes,
};
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs, ImposePdfArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::session::{ImpositionPatch, QuireSession};
use std::io::{Cursor, Read};

const WIDTH_PT: f64 = 244.;

fn book(page: usize, size: (f64, f64)) -> QuireSession {
    let pdf = synthetic_pdf_with_sizes(8, |i| {
        if i + 1 == page {
            size
        } else {
            (WIDTH_PT / MM_TO_PT, 130.)
        }
    });
    let mut session = QuireSession::new();
    session.import_pdf(Some("mixed.pdf"), pdf).unwrap();
    session
}

fn marks() -> ImpositionPatch {
    ImpositionPatch {
        sheets_per_signature: Some(1),
        fold_marks: Some(false),
        collation_marks: Some(false),
        trim_marks: Some(true),
        spine_bounds_marks: Some(true),
        ..Default::default()
    }
}

fn omitted(warnings: &[StructuredWarning]) -> Option<(usize, bool, bool)> {
    let mut matches = warnings
        .iter()
        .filter(|w| w.code == WarningCode::MixedSizeMarksSuppressed);
    let warning = matches.next()?;
    assert!(matches.next().is_none());
    assert!(!warning.is_informational());
    let Some(WarningDetail::MixedSizeMarksSuppressed { trim, spine }) = warning.detail else {
        panic!("missing mark detail")
    };
    Some((warning.page.unwrap(), trim, spine))
}

fn printed_lines(pdf: &[u8]) -> Vec<usize> {
    let doc = Document::load_mem(pdf).unwrap();
    doc.get_pages()
        .keys()
        .map(|&n| {
            decode_page_ops(&doc, n)
                .lines()
                .filter(|l| l.ends_with(" l S"))
                .count()
        })
        .collect()
}

#[test]
fn a_cut_through_the_stack_must_be_safe_on_every_sheet_and_reprint() {
    let mut session = book(6, (130., 190.));
    let settings = session.set_imposition(1, marks()).unwrap();
    let expected = Some((6, true, true));
    assert!(settings.imposition.trim_marks && settings.imposition.spine_bounds_marks);
    assert_eq!(omitted(&settings.structured_warnings), expected);
    assert_eq!(
        omitted(&session.compile_and_inspect(1).unwrap().structured_warnings),
        expected
    );
    for sig_index in 0..2 {
        for is_back in [false, true] {
            let query = ImpositionPreviewQuery {
                sig_index: Some(sig_index),
                is_back,
                include_light_table: true,
                ..Default::default()
            };
            let view = preview(&mut session, &settings.imposition, query);
            assert_eq!(omitted(&view.structured_warnings), expected);
            for sheet in [&view.sheet, &view.light_table.as_ref().unwrap().front] {
                assert!(sheet.marks.trim.is_empty());
                assert!(sheet.marks.spine_bounds.is_empty());
            }
        }
        let reprint = session
            .impose_volume_signature(1, Some(sig_index + 1))
            .unwrap();
        assert_eq!(omitted(&reprint.structured_warnings), expected);
        assert_eq!(printed_lines(&reprint.pdf_bytes), [0, 0]);
    }
    let CoreOutput::ImposedSignaturesZip {
        zip_bytes,
        signature_count,
        structured_warnings,
    } = session
        .execute(CoreCommand::ImposePdf(ImposePdfArgs {
            volume_id: 1,
            signature_index: None,
            all_signatures_zip: true,
        }))
        .unwrap()
    else {
        panic!("missing ZIP")
    };
    assert_eq!(omitted(&structured_warnings), expected);
    assert_eq!(signature_count, 2);
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    assert_eq!(archive.len(), signature_count);
    for i in 0..signature_count {
        let mut file = Vec::new();
        archive.by_index(i).unwrap().read_to_end(&mut file).unwrap();
        assert_eq!(printed_lines(&file), [0, 0]);
    }

    // Narrowing the selection restores both guides automatically. Test
    // sheets have their own selection, independent of the book's range.
    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(Some("1-4".into())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(omitted(&settings.structured_warnings), None);
    assert_eq!(
        printed_lines(&session.impose_volume(1).unwrap().pdf_bytes),
        [10, 8]
    );
    for page in [1, 6] {
        let CoreOutput::TestPrintPdf {
            pdf_bytes,
            structured_warnings,
        } = session
            .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                volume_id: 1,
                page,
                node_id: None,
                imposed_sheet: true,
            }))
            .unwrap()
        else {
            panic!("missing test sheet")
        };
        assert_eq!(
            omitted(&structured_warnings),
            if page == 6 { expected } else { None }
        );
        assert_eq!(
            printed_lines(&pdf_bytes),
            if page == 6 { [0, 0] } else { [10, 8] }
        );
    }
}

#[test]
fn separate_passes_protect_both_faces_but_diagnose_only_printed_placement() {
    for page in [5, 6] {
        let mut session = book(page, (160., 190.));
        for pass in [
            DuplexMode::ManualDuplex,
            DuplexMode::FrontsOnly,
            DuplexMode::BacksOnly,
        ] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        duplex_mode: Some(pass),
                        back_offset_x_mm: Some(-25.),
                        ..marks()
                    },
                )
                .unwrap();
            let view = preview(
                &mut session,
                &settings.imposition,
                ImpositionPreviewQuery {
                    is_back: pass == DuplexMode::BacksOnly,
                    include_light_table: true,
                    ..Default::default()
                },
            );
            let out = session.impose_volume(1).unwrap();
            assert!(view.sheet.marks.trim.is_empty());
            let through = &view.light_table.as_ref().unwrap().front;
            assert!(through.marks.spine_bounds.is_empty());
            assert!(printed_lines(&out.pdf_bytes).iter().all(|n| *n == 0));
            for warnings in [
                &settings.structured_warnings,
                &view.structured_warnings,
                &out.structured_warnings,
            ] {
                let front = pass != DuplexMode::BacksOnly;
                let back = pass != DuplexMode::FrontsOnly;
                assert_eq!(omitted(warnings), Some((page, true, front)));
                let has = |code| warnings.iter().any(|w| w.code == code);
                assert_eq!(
                    has(WarningCode::PagesScaledDown),
                    if page == 5 { front } else { back }
                );
                assert_eq!(has(WarningCode::BackPageClipped), page == 6 && back);
                assert!(!has(WarningCode::BackMarksClipped));
            }
        }
    }
}

#[test]
fn only_overhanging_placed_edges_cancel_guides_and_subpoint_jitter_is_harmless() {
    for (delta_pt, rotation, loss, strokes) in [
        (-12., SourceRotation::None, None, [10, 8]),
        (0.49, SourceRotation::None, None, [10, 8]),
        (0.5, SourceRotation::None, None, [10, 8]),
        (0.51, SourceRotation::None, Some((6, true, false)), [2, 0]),
        (1.5, SourceRotation::None, Some((6, true, false)), [2, 0]),
        (1.5, SourceRotation::Cw90, Some((6, true, true)), [0, 0]),
    ] {
        let mut session = book(6, ((WIDTH_PT + delta_pt) / MM_TO_PT, 130.));
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    source_rotation: Some(rotation),
                    ..marks()
                },
            )
            .unwrap();
        let view = preview(
            &mut session,
            &settings.imposition,
            ImpositionPreviewQuery::default(),
        );
        let out = session.impose_volume(1).unwrap();
        for warnings in [
            &settings.structured_warnings,
            &view.structured_warnings,
            &out.structured_warnings,
        ] {
            assert_eq!(omitted(warnings), loss, "{delta_pt} {rotation:?}");
        }
        assert_eq!(view.sheet.marks.trim.len(), strokes[1]);
        assert_eq!(view.sheet.marks.spine_bounds.len(), strokes[0] - strokes[1]);
        assert_eq!(printed_lines(&out.pdf_bytes), strokes.repeat(2));
    }
}
