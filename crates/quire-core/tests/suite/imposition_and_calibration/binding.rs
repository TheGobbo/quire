use super::{
    CreepMode, DuplexMode, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec, PageDirection,
    PagePositioning, ScalingMode, impose_pdf_with_options, placement_warnings::zip_warnings,
    preview_imposition, selected_geometry::preview, synthetic_pdf,
};
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::model::{ChapterStart, NodeId};
use quire_core::session::{ImpositionPatch, QuireSession, TocPatch, TypographyPatch};

fn manuscript(pages: usize, inner: f64, caliper: f64) -> ImpositionPreviewQuery {
    ImpositionPreviewQuery {
        logical_pages: Some(pages),
        source_page_w_mm: Some(148.),
        source_page_h_mm: Some(210.),
        upright_source: true,
        margin_inner_mm: Some(inner),
        margin_outer_mm: Some(9.),
        caliper_mm: Some(caliper),
        ..Default::default()
    }
}

// One entry per signature, with its worst source page and displayed margin.
fn check_gutter(
    warnings: &[StructuredWarning],
    spine: f64,
    expected: &[(usize, usize, f64, bool)],
) {
    let mut found = warnings.iter().filter_map(|w| {
        let WarningDetail::PrintedGutterNarrow {
            inner_mm,
            spine_mm,
            recommended_mm,
            signature_margins,
        } = w.detail.as_ref()?
        else {
            return None;
        };
        assert_eq!(w.code, WarningCode::InnerGutterNarrow);
        assert_eq!(*spine_mm, spine);
        let minimum = (spine * 0.35 + 4.).max(8.);
        assert!(*recommended_mm >= minimum && *recommended_mm < minimum + 0.1);
        let actual: Vec<_> = signature_margins
            .iter()
            .map(|m| (m.signature, m.page, m.inner_mm, m.uses_outer))
            .collect();
        assert_eq!(actual, expected);
        Some((w.page.unwrap(), *inner_mm))
    });
    let worst = expected
        .iter()
        .min_by(|a, b| a.2.total_cmp(&b.2).then(a.1.cmp(&b.1)))
        .map(|&(_, page, mm, _)| (page, mm));
    assert_eq!(found.next(), worst);
    assert_eq!(found.next(), None);
}

#[test]
fn the_fold_keeps_the_centre_gap_after_trimming_and_only_the_page_margin_scales() {
    for trim_marks in [false, true] {
        for (position, creep_mm, expected) in [
            (PagePositioning::SpineAligned, 0., Some((1, 7.))),
            (PagePositioning::Centered, 0., None),
            // Centring A5 in 175 mm leaves an extra 13.5 mm at the fold.
            (PagePositioning::Centered, 12.5, None),
            (PagePositioning::Centered, 14., Some((7, 6.5))),
        ] {
            let spec = ImpositionSpec {
                sheet_width_mm: 350.,
                sheet_height_mm: 240.,
                page_positioning: position,
                creep_mm,
                trim_marks,
                ..Default::default()
            };
            let p = preview_imposition(&spec, &manuscript(16, 7., 0.1)).unwrap();
            check_gutter(
                &p.structured_warnings,
                0.8,
                expected.map(|(page, mm)| (1, page, mm, false)).as_slice(),
            );
        }
    }

    // A5 in A4 quarto is height-limited. The eighth bifolium moves seven calipers.
    for creep_mode in [CreepMode::Auto, CreepMode::Manual] {
        let spec = ImpositionSpec {
            sheet_width_mm: 210.,
            sheet_height_mm: 297.,
            format: ImpositionFormat::Quarto,
            scaling_mode: ScalingMode::Fit,
            balance_signatures: false,
            creep_mode,
            ..Default::default()
        };
        let p = preview_imposition(&spec, &manuscript(208, 18., 0.28)).unwrap();
        // Six four-sheet signatures followed by a two-sheet one. The
        // last signature only uses three steps of automatic compensation.
        let mut expected: Vec<_> = (0..6)
            .map(|i| match creep_mode {
                CreepMode::Manual => (i + 1, 32 * i + 1, 12.7, false),
                CreepMode::Auto => (i + 1, 32 * i + 15, 10.8, false),
            })
            .collect();
        expected.push(match creep_mode {
            CreepMode::Manual => (7, 193, 12.7, false),
            CreepMode::Auto => (7, 199, 11.9, false),
        });
        check_gutter(&p.structured_warnings, 29.1, &expected);
    }
}

#[test]
fn only_the_printed_pass_counts_and_swapping_parity_can_move_ink_past_the_fold() {
    for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
        for (duplex_mode, range, dx, expected) in [
            (DuplexMode::FrontsOnly, "3-9", 0., Some((9, 6., false))),
            (DuplexMode::BacksOnly, "3-9", 5., None),
            (DuplexMode::ManualDuplex, "4-10", -5., Some((10, 0., true))),
            (DuplexMode::BacksOnly, "4-10", 5., Some((9, 1., true))),
        ] {
            let spec = ImpositionSpec {
                page_direction,
                duplex_mode,
                page_range: Some(range.into()),
                custom_signatures: Some(vec![4]),
                creep_mm: 12.,
                back_offset_x_mm: dx,
                ..Default::default()
            };
            let p = preview_imposition(&spec, &manuscript(16, 18., 0.1)).unwrap();
            check_gutter(
                &p.structured_warnings,
                0.8,
                expected
                    .map(|(page, mm, outer)| (1, page, mm, outer))
                    .as_slice(),
            );
        }
    }
}

#[test]
fn reprints_keep_the_whole_spine_but_only_report_occupied_pages_of_their_signature() {
    let mut session = QuireSession::new();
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
                margin_inner_mm: Some(10.),
                margin_outer_mm: Some(6.),
                ..Default::default()
            },
        )
        .unwrap();
    session.compile_and_inspect(1).unwrap();
    assert_eq!(
        session.compiled_diagnostics(1).unwrap().blank_verso_pages,
        [2, 4]
    );

    // In the unselected run the first signature is pure flyleaves, the
    // first occupied slot is a blank verso, and page 5 has no back.
    let range = Some("2,4,2,4,3,5,1,4,1,2,3,4");
    for (pass, selection, caliper, spine, page, mm, third) in [
        (DuplexMode::ManualDuplex, None, 0.16, 19.2, 1, 10., Some(5)),
        (DuplexMode::BacksOnly, None, 0.16, 19.2, 3, 10., None),
        (DuplexMode::ManualDuplex, range, 0.16, 19.2, 5, 6., Some(1)),
        (DuplexMode::ManualDuplex, range, 0.08, 9.6, 5, 6., None),
        (DuplexMode::ManualDuplex, None, 0.4, 48., 1, 10., Some(5)),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    custom_signatures: Some(Some(vec![1, 1, 1, 1, 56])),
                    paper_caliper_mm: Some(caliper),
                    front_flyleaves: Some(if selection.is_some() { 0 } else { 2 }),
                    page_range: Some(selection.map(str::to_owned)),
                    duplex_mode: Some(pass),
                    ..Default::default()
                },
            )
            .unwrap();
        let mut proposed = |caliper_mm| {
            preview(
                &mut session,
                &settings.imposition,
                ImpositionPreviewQuery {
                    caliper_mm,
                    ..Default::default()
                },
            )
        };
        let p = proposed(None);
        assert_eq!(
            p.structured_warnings,
            proposed(Some(caliper)).structured_warnings
        );
        // On the thinner stock only the swapped outside edge is too narrow.
        let thinner = proposed(Some(0.04));
        let swapped = selection.map(|_| (2, 5, 6., true));
        check_gutter(&thinner.structured_warnings, 4.8, swapped.as_slice());
        check_spine(&thinner.structured_warnings, None);
        assert_eq!(
            session.get_volume_settings(1).unwrap().paper_caliper_mm,
            caliper
        );
        let full = session.impose_volume(1).unwrap();
        let zip = zip_warnings(&mut session);
        let mut affected = vec![(2, page, mm, selection.is_some())];
        affected.extend(third.map(|p| (3, p, 10., false)));
        for warnings in [&p.structured_warnings, &full.structured_warnings, &zip] {
            check_gutter(warnings, spine, &affected);
        }
        let second = session.impose_volume_signature(1, Some(2)).unwrap();
        check_gutter(&second.structured_warnings, spine, &affected[..1]);
        let last = session.impose_volume_signature(1, Some(3)).unwrap();
        check_gutter(&last.structured_warnings, spine, &affected[1..]);
        for warnings in [&p.structured_warnings, &second.structured_warnings, &zip] {
            check_spine(warnings, (spine > 40.).then_some((spine, false)));
        }
    }
}

#[test]
fn proof_margins_keep_the_requested_page_numbers_and_round_like_the_preview() {
    let mut session = QuireSession::new();
    session.add_font_bytes(crate::common::load_test_font_bytes().unwrap());
    let paragraphs = "The tide ran swiftly past the long quay and into the bay.\n\n".repeat(600);
    session
        .import_source(
            &quire_core::importer::MarkdownImporter,
            format!("# Tide\n\n{paragraphs}").as_bytes(),
        )
        .unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                // A typed A5 trim, so the centred page leaves a gap at the fold.
                trim_width_mm: Some(148.),
                trim_height_mm: Some(210.),
                margin_inner_mm: Some(7.),
                ..Default::default()
            },
        )
        .unwrap();
    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                page_positioning: Some(PagePositioning::Centered),
                page_range: Some(Some("1-4".into())),
                ..Default::default()
            },
        )
        .unwrap();
    session.compile_and_inspect(1).unwrap();
    // A5 centred on A4 leaves exactly 7.25 mm. PDF MediaBox precision
    // must not change the displayed tenth of a millimetre.
    let p = preview(
        &mut session,
        &settings.imposition,
        ImpositionPreviewQuery::default(),
    );
    let full = session.impose_volume(1).unwrap();
    for warnings in [&p.structured_warnings, &full.structured_warnings] {
        check_gutter(warnings, 0.2, &[(1, 1, 7.3, false)]);
    }
    for node_id in [None, Some(NodeId(1))] {
        for (page, first) in [(6, 5), (10, 9)] {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    page,
                    node_id,
                    imposed_sheet: true,
                }))
                .unwrap()
            else {
                panic!("missing test print")
            };
            check_gutter(&structured_warnings, 0.2, &[(1, first, 7.3, false)]);
        }
    }
}

fn check_spine(warnings: &[StructuredWarning], expected: Option<(f64, bool)>) {
    let mut found = warnings.iter().filter_map(|w| match w.detail {
        Some(WarningDetail::PrintedSpineThick {
            spine_mm,
            limit_mm,
            is_pdf,
        }) => {
            assert_eq!(w.code, WarningCode::SpineThick);
            assert_eq!(limit_mm, 40.);
            Some((spine_mm, is_pdf))
        }
        _ => None,
    });
    assert_eq!(found.next(), expected);
    assert_eq!(found.next(), None);
}

#[test]
fn imported_pages_have_a_spine_but_no_declared_gutter_and_schematics_have_neither() {
    let spec = ImpositionSpec {
        custom_signatures: Some(vec![1, 59]),
        ..Default::default()
    };
    let query = ImpositionPreviewQuery {
        logical_pages: Some(4),
        source_page_w_mm: Some(148.),
        source_page_h_mm: Some(210.),
        caliper_mm: Some(0.4),
        ..Default::default()
    };
    let p = preview_imposition(&spec, &query).unwrap();
    let single =
        impose_pdf_with_options(&synthetic_pdf(4, 148., 210.), &spec, 0.4, Some(1)).unwrap();
    for warnings in [&p.structured_warnings, &single.structured_warnings] {
        check_spine(warnings, Some((48., true)));
        check_gutter(warnings, 48., &[]);
    }
    for q in [
        ImpositionPreviewQuery {
            logical_pages: None,
            ..query
        },
        ImpositionPreviewQuery {
            source_page_w_mm: None,
            source_page_h_mm: None,
            ..manuscript(4, 7., 0.4)
        },
    ] {
        let p = preview_imposition(&spec, &q).unwrap();
        check_spine(&p.structured_warnings, None);
        check_gutter(&p.structured_warnings, 0., &[]);
    }
}
