use super::{
    CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec,
    PageDirection, PagePositioning, ScalingMode, SewingMarksMode, SewingMarksSpec,
    impose_folio_pdf, impose_pdf_with_options, preview_imposition, synthetic_pdf,
    synthetic_pdf_with_sizes,
};
use quire_core::diagnostics::{
    ClipSide, ImpositionShiftField, StructuredWarning, WarningCode, WarningDetail,
};
use quire_core::session::{ImpositionPatch, QuireSession};

const FORMATS: [ImpositionFormat; 4] = [
    ImpositionFormat::Folio,
    ImpositionFormat::Quarto,
    ImpositionFormat::Octavo,
    ImpositionFormat::Sextodecimo,
];

fn find(warnings: &[StructuredWarning], code: WarningCode) -> Option<&StructuredWarning> {
    let mut matches = warnings.iter().filter(|w| w.code == code);
    let first = matches.next();
    assert!(matches.next().is_none(), "duplicate {code:?}");
    first
}

fn query(pages: usize, w: f64, h: f64) -> ImpositionPreviewQuery {
    ImpositionPreviewQuery {
        logical_pages: Some(pages),
        source_page_w_mm: Some(w),
        source_page_h_mm: Some(h),
        ..Default::default()
    }
}

#[test]
fn registration_checks_only_occupied_back_rectangles_in_the_requested_pass() {
    for format in FORMATS {
        let pps = format.pages_per_sheet();
        let (cols, rows) = format.grid_dims();
        let pdf = synthetic_pdf(pps, 100., 150.);
        for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
            for (dx, dy, pass, expected) in [
                (0., 0., DuplexMode::Duplex, false),
                (0., -8., DuplexMode::ManualDuplex, true),
                (-8., 0., DuplexMode::BacksOnly, true),
                (8., 8., DuplexMode::FrontsOnly, false),
                (8., 8., DuplexMode::Duplex, true),
            ] {
                let spec = ImpositionSpec {
                    format,
                    page_direction,
                    back_offset_x_mm: dx,
                    back_offset_y_mm: dy,
                    sheet_width_mm: 100. * cols as f64,
                    sheet_height_mm: 150. * rows as f64,
                    duplex_mode: pass,
                    flip_edge: FlipEdge::LongEdge,
                    ..Default::default()
                };
                let preview = preview_imposition(&spec, &query(pps, 100., 150.)).unwrap();
                let result = impose_folio_pdf(&pdf, &spec).unwrap();
                let warning = find(&result.structured_warnings, WarningCode::BackPageClipped);
                assert_eq!(
                    warning,
                    find(&preview.structured_warnings, WarningCode::BackPageClipped)
                );
                assert_eq!(warning.is_some(), expected, "{format:?} {pass:?}");
                if let Some(w) = warning {
                    assert!((1..=pps).contains(&w.page.unwrap()));
                    assert_eq!(
                        w.detail,
                        Some(WarningDetail::BackPageClipped {
                            side: ClipSide::Back,
                            horizontal: dx != 0.,
                            vertical: dy != 0.,
                            hidden_signatures: vec![],
                            fields: [
                                (dx != 0.).then_some(ImpositionShiftField::BackOffsetX),
                                (dy != 0.).then_some(ImpositionShiftField::BackOffsetY),
                            ]
                            .into_iter()
                            .flatten()
                            .collect(),
                            ink_unknown: true,
                        })
                    );
                }
            }
        }
    }
}

#[test]
fn checks_follow_selected_source_pages_through_archive_restore_and_signature_exports() {
    // One oversize, full-bleed page on the back of the first sheet. Every
    // other page fits at 1:1 with room for the requested back correction.
    let pdf = synthetic_pdf_with_sizes(8, |i| if i == 1 { (160., 260.) } else { (100., 180.) });
    let mut session = QuireSession::new();
    session.import_pdf(Some("mixed.pdf"), pdf).unwrap();
    session
        .set_imposition(
            1,
            ImpositionPatch {
                custom_signatures: Some(Some(vec![1, 1])),
                back_offset_y_mm: Some(8.),
                ..Default::default()
            },
        )
        .unwrap();
    let bytes = session.export_project_archive().unwrap();
    let mut restored = QuireSession::new();
    restored.load_project_archive(&bytes).unwrap();
    for book in [&mut session, &mut restored] {
        for (range, pass, affected) in [
            (None, DuplexMode::Duplex, Some(1)),
            (Some("3-8,1"), DuplexMode::Duplex, None),
            (Some("1,3-6,2,7-8"), DuplexMode::Duplex, Some(2)),
            (None, DuplexMode::FrontsOnly, None),
        ] {
            let settings = book
                .set_imposition(
                    1,
                    ImpositionPatch {
                        page_range: Some(range.map(str::to_owned)),
                        duplex_mode: Some(pass),
                        ..Default::default()
                    },
                )
                .unwrap();
            let diag = book.compile_and_inspect(1).unwrap();
            let imposed = book.impose_volume(1).unwrap();
            for code in [WarningCode::BackPageClipped, WarningCode::PagesScaledDown] {
                for warnings in [
                    &settings.structured_warnings,
                    &diag.structured_warnings,
                    &imposed.structured_warnings,
                ] {
                    assert_eq!(
                        find(warnings, code).map(|w| w.page),
                        affected.map(|_| Some(2)),
                        "{range:?} {pass:?} {code:?}"
                    );
                }
                for index in 1..=2 {
                    let sig = book.impose_volume_signature(1, Some(index)).unwrap();
                    assert_eq!(
                        find(&sig.structured_warnings, code).is_some(),
                        affected == Some(index)
                    );
                }
            }
        }
    }
}

#[test]
fn creep_checks_the_printed_gutter_at_occupied_depths_including_swapped_margins() {
    for dir in [PageDirection::Ltr, PageDirection::Rtl] {
        for (format, width, height, creep, positioning, range, swap, risk) in [
            (
                ImpositionFormat::Folio,
                297.,
                210.,
                15.,
                PagePositioning::SpineAligned,
                "1-8",
                false,
                false,
            ),
            (
                ImpositionFormat::Folio,
                297.,
                210.,
                15.,
                PagePositioning::SpineAligned,
                "2-9",
                true,
                true,
            ),
            (
                ImpositionFormat::Folio,
                297.,
                210.,
                15.,
                PagePositioning::SpineAligned,
                "1-3,7-11",
                true,
                true,
            ),
            (
                ImpositionFormat::Folio,
                420.,
                297.,
                15.,
                PagePositioning::Centered,
                "2-9",
                true,
                false,
            ),
            (
                ImpositionFormat::Octavo,
                297.,
                210.,
                12.,
                PagePositioning::SpineAligned,
                "1-16",
                false,
                true,
            ),
        ] {
            let spec = ImpositionSpec {
                format,
                sheet_width_mm: width,
                sheet_height_mm: height,
                creep_mm: creep,
                page_direction: dir,
                page_positioning: positioning,
                page_range: Some(range.into()),
                ..Default::default()
            };
            let q = ImpositionPreviewQuery {
                upright_source: true,
                margin_inner_mm: Some(25.),
                margin_outer_mm: Some(12.),
                ..query(16, 148., 210.)
            };
            let warnings = preview_imposition(&spec, &q).unwrap().structured_warnings;
            assert_eq!(
                find(&warnings, WarningCode::PageSidesSwapped).is_some(),
                swap
            );
            let clip = find(&warnings, WarningCode::CreepExcessive);
            assert_eq!(clip.is_some(), risk, "{range} {format:?} {positioning:?}");
            if let Some(w) = clip {
                assert!(w.page.is_some());
                let Some(WarningDetail::CreepExcessive {
                    margin_inner_mm, ..
                }) = w.detail
                else {
                    panic!()
                };
                assert_eq!(margin_inner_mm, if swap { 12. } else { 12.5 });
            }
        }
    }
}

#[test]
fn an_entire_page_can_be_lost_even_without_a_known_text_margin() {
    for format in FORMATS {
        let pps = format.pages_per_sheet();
        for (width, height, margin, scaling, sheet) in [
            (12., 38., 0., ScalingMode::Original, 297.),
            (148., 210., 19., ScalingMode::Fit, 100.),
        ] {
            let pdf = synthetic_pdf(2 * pps, width, height);
            let spec = ImpositionSpec {
                format,
                scaling_mode: scaling,
                sheets_per_signature: 2,
                sheet_width_mm: sheet,
                sheet_height_mm: sheet,
                sheet_margin_mm: margin,
                creep_mm: 15.,
                ..Default::default()
            };
            let preview = preview_imposition(
                &spec,
                &ImpositionPreviewQuery {
                    sheet_in_sig: Some(1),
                    ..query(2 * pps, width, height)
                },
            )
            .unwrap();
            let imposed = impose_pdf_with_options(&pdf, &spec, 0.105, None).unwrap();
            let full_loss = preview.sheet.cells.iter().any(|c| c.w < 0.0001);
            if margin == 0. {
                assert!(full_loss);
            }
            for warnings in [&preview.structured_warnings, &imposed.structured_warnings] {
                let warn = find(warnings, WarningCode::CreepClipsPage).unwrap();
                assert!(warn.page.is_some());
                assert!(
                    matches!(warn.detail,Some(WarningDetail::CreepClipsPage{ref hidden_signatures,..}) if !hidden_signatures.is_empty()==full_loss)
                );
            }
        }
    }
}

#[test]
fn automatic_limits_and_inactive_tape_pairs_are_visible_without_clipping_blank_sheets() {
    let spec = ImpositionSpec {
        custom_signatures: Some(vec![64]),
        creep_mode: CreepMode::Auto,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::SignatureCenter,
            stations: 2,
            tape_width_mm: 10.,
            ..Default::default()
        },
        ..Default::default()
    };
    let preview = preview_imposition(
        &spec,
        &ImpositionPreviewQuery {
            margin_inner_mm: Some(8.),
            caliper_mm: Some(0.3),
            ..query(1, 148., 210.)
        },
    )
    .unwrap();
    let imposed = impose_pdf_with_options(&synthetic_pdf(1, 148., 210.), &spec, 0.3, None).unwrap();
    for warnings in [&preview.structured_warnings, &imposed.structured_warnings] {
        assert!(find(warnings, WarningCode::CreepExcessive).is_none());
        assert!(find(warnings, WarningCode::CreepClipsPage).is_none());
        assert!(find(warnings, WarningCode::SewingTapeIgnored).is_some());
        assert_eq!(
            find(warnings, WarningCode::CreepLimited).unwrap().detail,
            Some(WarningDetail::CreepLimited {
                required_mm: 18.9,
                applied_mm: 15.
            })
        );
    }
}

#[test]
fn a_missing_page_blocks_final_output_only_for_the_affected_signatures() {
    let mut session = QuireSession::new();
    // Two signatures of different depths. Only the second has a nested sheet.
    session
        .import_pdf(Some("small.pdf"), synthetic_pdf(12, 12., 38.))
        .unwrap();
    for (creep, blocked) in [(15., true), (3., false), (0., false)] {
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    custom_signatures: Some(Some(vec![1, 2])),
                    creep_mm: Some(creep),
                    ..Default::default()
                },
            )
            .unwrap();
        let proof = session.impose_volume(1).unwrap();
        assert!(!proof.pdf_bytes.is_empty());
        assert_eq!(proof.ensure_pages_visible().is_err(), blocked);
        if blocked {
            let warning = find(&proof.structured_warnings, WarningCode::CreepClipsPage).unwrap();
            assert_eq!(warning.hidden_page_signatures(), &[2]);
        }
        assert!(session.impose_volume_signature(1, Some(1)).is_ok());
        assert_eq!(
            session.impose_volume_signature(1, Some(2)).is_err(),
            blocked
        );
        assert_eq!(session.export_all_signatures_zip(1).is_err(), blocked);
    }
}
