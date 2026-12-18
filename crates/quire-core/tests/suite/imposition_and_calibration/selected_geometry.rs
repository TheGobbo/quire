use super::{
    Document, DuplexMode, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec, MM_TO_PT,
    Object, ScalingMode, SourceRotation, impose_pdf_with_options, page_placements, placed_bbox,
    preview_imposition, quarter_turn, synthetic_pdf_with_sizes, units::page_boxes,
};
use quire_core::command::{CoreCommand, CoreOutput, PreviewImpositionArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode};
use quire_core::impose::{ImpositionPreviewResult, PreviewSheetTarget};
use quire_core::session::{ImpositionPatch, QuireSession};

#[test]
fn a_preview_draws_the_requested_sheet_or_reports_an_invalid_address() {
    for sizes in [vec![1, 3, 2], vec![4, 1, 4], vec![2], vec![1, 1, 3, 5]] {
        let spec = ImpositionSpec {
            custom_signatures: Some(sizes.clone()),
            ..Default::default()
        };
        let query = |sig_index, sheet_in_sig, sheet_target| {
            preview_imposition(
                &spec,
                &ImpositionPreviewQuery {
                    logical_pages: Some(
                        sizes.iter().sum::<usize>() * spec.format.pages_per_sheet(),
                    ),
                    sig_index,
                    sheet_in_sig,
                    sheet_target,
                    include_light_table: true,
                    ..Default::default()
                },
            )
        };
        for (i, &sheets) in sizes.iter().enumerate() {
            for j in 0..sheets {
                let p = query(Some(i), Some(j), None).unwrap();
                assert_eq!((p.sig_index, p.sheet_index), (i, j));
            }
            for j in [sheets, usize::MAX] {
                assert!(query(Some(i), Some(j), None).is_err());
            }
            let last = query(Some(i), None, Some(PreviewSheetTarget::Innermost)).unwrap();
            let exact = query(Some(i), Some(sheets - 1), None).unwrap();
            assert_eq!(
                serde_json::to_value(last).unwrap(),
                serde_json::to_value(exact).unwrap()
            );
        }
        for i in [sizes.len(), usize::MAX] {
            assert!(query(Some(i), Some(0), None).is_err());
            assert!(query(Some(i), None, Some(PreviewSheetTarget::Innermost)).is_err());
        }
        let largest = sizes
            .iter()
            .position(|n| n == sizes.iter().max().unwrap())
            .unwrap();
        let deepest = query(None, None, Some(PreviewSheetTarget::InnermostOfLargest)).unwrap();
        assert_eq!(
            (deepest.sig_index, deepest.sheet_index),
            (largest, sizes[largest] - 1)
        );
        assert!(query(None, Some(0), Some(PreviewSheetTarget::Innermost)).is_err());
        assert!(query(Some(0), None, Some(PreviewSheetTarget::InnermostOfLargest)).is_err());
    }
}

pub(super) fn preview(
    session: &mut QuireSession,
    spec: &ImpositionSpec,
    query: ImpositionPreviewQuery,
) -> Box<ImpositionPreviewResult> {
    let args = PreviewImpositionArgs {
        spec: spec.clone(),
        query,
        source_volume_id: Some(1),
    };
    let CoreOutput::ImpositionPreview(result) = session
        .execute(CoreCommand::PreviewImposition(Box::new(args)))
        .unwrap()
    else {
        panic!("expected sheet preview")
    };
    result
}

fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.001, "{actual} vs {expected}");
}

#[test]
fn selected_cells_and_light_table_match_the_page_matrices_in_a_reprint() {
    let pages = [(140., 90.), (95., 190.)];
    let pdf = synthetic_pdf_with_sizes(10, |i| if i < 8 { (100., 130.) } else { pages[i - 8] });
    let mut session = QuireSession::new();
    session.import_pdf(Some("mixed.pdf"), pdf.clone()).unwrap();
    for scaling_mode in [ScalingMode::Original, ScalingMode::Fit] {
        for source_rotation in [SourceRotation::None, SourceRotation::OddCwEvenCcw] {
            for (range, sig, order) in [(None, 1, [0, 1]), (Some("10,9"), 0, [1, 0])] {
                let spec = ImpositionSpec {
                    format: ImpositionFormat::Quarto,
                    sheets_per_signature: 1,
                    page_range: range.map(str::to_owned),
                    scaling_mode,
                    source_rotation,
                    ..Default::default()
                };
                let imposed = impose_pdf_with_options(&pdf, &spec, 0.1, Some(sig + 1)).unwrap();
                let doc = Document::load_mem(&imposed.pdf_bytes).unwrap();
                for (side, page) in order.into_iter().enumerate() {
                    let query = ImpositionPreviewQuery {
                        is_back: side == 1,
                        sig_index: Some(sig),
                        include_light_table: true,
                        ..Default::default()
                    };
                    let preview = preview(&mut session, &spec, query);
                    assert_eq!(preview.plan, imposed.plan);
                    let cell = preview
                        .sheet
                        .cells
                        .iter()
                        .find(|c| c.label == side + 1)
                        .unwrap();
                    let table = preview.light_table.as_ref().unwrap();
                    let placements = page_placements(&doc, side as u32 + 1);
                    assert_eq!(cell.source_page, Some(9 + page));
                    assert_eq!(
                        preview
                            .sheet
                            .cells
                            .iter()
                            .filter(|slot| slot.source_page.is_some())
                            .count(),
                        placements.len()
                    );
                    assert_eq!(placements.len(), 1);
                    let m = &placements[0].m;
                    let (w, h) = pages[page];
                    let [x, y, r, t] = placed_bbox(m, w * MM_TO_PT, h * MM_TO_PT);
                    near(cell.x, x / MM_TO_PT);
                    near(cell.y, y / MM_TO_PT);
                    near(cell.w, (r - x) / MM_TO_PT);
                    near(cell.h, (t - y) / MM_TO_PT);
                    assert_eq!(cell.quarter_turn, quarter_turn(m));
                    if side == 1 {
                        let through = table.back.iter().find(|c| c.label == 2).unwrap();
                        assert_eq!(through.source_page, cell.source_page);
                        near(through.x, preview.sheet.sheet_w - r / MM_TO_PT);
                        near(through.y, cell.y);
                        near(through.w, cell.w);
                        near(through.h, cell.h);
                        assert_eq!(through.quarter_turn, -cell.quarter_turn);
                    }
                }
            }
        }
    }
}

fn has(warnings: &[StructuredWarning], code: WarningCode) -> bool {
    warnings.iter().any(|warning| warning.code == code)
}

#[test]
fn turn_advice_and_registration_warnings_follow_only_the_printed_faces() {
    let mut session = QuireSession::new();
    let pdf = synthetic_pdf_with_sizes(10, |i| if i == 8 { (100., 200.) } else { (140., 90.) });
    session.import_pdf(Some("mixed.pdf"), pdf).unwrap();
    for (range, pass, scaled, clipped, turn) in [
        ("9", DuplexMode::Duplex, true, false, true),
        ("9,10", DuplexMode::ManualDuplex, true, true, false),
        ("9,10", DuplexMode::FrontsOnly, true, false, true),
        ("9,10", DuplexMode::BacksOnly, false, true, false),
        ("10,9", DuplexMode::BacksOnly, true, false, true),
        ("9", DuplexMode::BacksOnly, false, false, false),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    format: Some(ImpositionFormat::Quarto),
                    sheets_per_signature: Some(1),
                    duplex_mode: Some(pass),
                    back_offset_x_mm: Some(-15.),
                    page_range: Some(Some(range.to_owned())),
                    ..Default::default()
                },
            )
            .unwrap();
        let preview = preview(
            &mut session,
            &settings.imposition,
            ImpositionPreviewQuery::default(),
        );
        let diag = session.compile_and_inspect(1).unwrap();
        let out = session.impose_volume(1).unwrap();
        for warnings in [
            &settings.structured_warnings,
            &preview.structured_warnings,
            &diag.structured_warnings,
            &out.structured_warnings,
        ] {
            let orientation = warnings
                .iter()
                .find(|w| w.code == WarningCode::SheetOrientationMismatch);
            assert_eq!(orientation.map(|w| w.page.unwrap()), turn.then_some(9));
            for (code, expected) in [
                (WarningCode::PagesScaledDown, scaled),
                (WarningCode::BackPageClipped, clipped),
            ] {
                assert_eq!(has(warnings, code), expected, "{range} {pass:?} {code:?}");
            }
        }
        for summary in [&settings.imposition_summary, &preview.summary] {
            assert_eq!(summary.source_turn_suggestion.is_some(), turn);
            if let Some(suggestion) = summary.source_turn_suggestion {
                near(suggestion.scale, out.scale_factor);
                near(suggestion.turned_scale, 148.5 / 200.);
            }
        }
    }
}

#[test]
fn inspected_pdf_boxes_bypass_only_the_schematic_trim_bounds() {
    for (span, unit) in [(1, 1), (14_400, 1), (14_400, 75_000)] {
        let pdf = page_boxes([0, 0, span, span].map(Object::Integer), None, unit, 90);
        let mut session = QuireSession::new();
        session.import_pdf(Some("units.pdf"), pdf.clone()).unwrap();
        let size = (span * unit) as f64 / MM_TO_PT;
        for scaling_mode in [ScalingMode::Original, ScalingMode::Fit] {
            let spec = ImpositionSpec {
                scaling_mode,
                ..Default::default()
            };
            let query = ImpositionPreviewQuery {
                source_page_w_mm: Some(size),
                source_page_h_mm: Some(size),
                ..Default::default()
            };
            assert!(preview_imposition(&spec, &query).is_err());
            let out = impose_pdf_with_options(&pdf, &spec, 0.1, None).unwrap();
            let measured = preview(&mut session, &spec, ImpositionPreviewQuery::default());
            assert_eq!(measured.plan, out.plan);
            for cell in &measured.sheet.cells {
                near(cell.w, size * out.scale_factor);
                near(cell.h, size * out.scale_factor);
            }
        }
    }
}

#[test]
fn a_turn_uses_the_new_limiting_page_and_never_promises_a_gain_on_a_tie() {
    // The tall page limits the original scale. The square has exactly
    // the same fit in both orientations and limits the rotated pair.
    for (square_pt, improves) in [(646., true), (900., false)] {
        let pdf = synthetic_pdf_with_sizes(2, |i| {
            if i == 0 {
                (420. / MM_TO_PT, 900. / MM_TO_PT)
            } else {
                (square_pt / MM_TO_PT, square_pt / MM_TO_PT)
            }
        });
        let mut session = QuireSession::new();
        session.import_pdf(Some("turn.pdf"), pdf.clone()).unwrap();
        for range in ["1,2", "2,1"] {
            let mut spec = ImpositionSpec {
                format: ImpositionFormat::Quarto,
                page_range: Some(range.into()),
                ..Default::default()
            };
            let view = preview(&mut session, &spec, ImpositionPreviewQuery::default());
            let original = impose_pdf_with_options(&pdf, &spec, 0.1, None).unwrap();
            spec.source_rotation = SourceRotation::Cw90;
            let rotated = impose_pdf_with_options(&pdf, &spec, 0.1, None).unwrap();
            assert_eq!(rotated.scale_factor > original.scale_factor, improves);
            assert_eq!(
                has(
                    &original.structured_warnings,
                    WarningCode::SheetOrientationMismatch
                ),
                improves
            );
            assert_eq!(view.summary.source_turn_suggestion.is_some(), improves);
            if let Some(offer) = view.summary.source_turn_suggestion {
                assert_eq!(offer.scale, original.scale_factor);
                assert_eq!(offer.turned_scale, rotated.scale_factor);
            }
        }
    }
}

fn mixed_page(warnings: &[StructuredWarning]) -> Option<usize> {
    let mut mixed = warnings
        .iter()
        .filter(|w| w.code == WarningCode::MixedPageSizes);
    let page = mixed.next()?.page.unwrap();
    assert!(mixed.next().is_none());
    Some(page)
}

#[test]
fn mixed_size_tolerance_is_independent_of_which_page_comes_first() {
    for delta in [1., 2.] {
        for vertical in [false, true] {
            for first in 0..3 {
                let pdf = synthetic_pdf_with_sizes(3, |i| {
                    let v = [300., 300. - delta, 300. + delta][(i + first) % 3] / MM_TO_PT;
                    if vertical { (120., v) } else { (v, 120.) }
                });
                let source = quire_core::impose::inspect_pdf(&pdf, None).unwrap();
                let mixed = 2. * delta > MM_TO_PT;
                assert_eq!(source.info.mixed_page_sizes, mixed);
                assert_eq!(mixed_page(&source.warnings).is_some(), mixed);
            }
        }
    }
}

#[test]
fn mixed_size_examples_follow_the_printed_pages_across_passes_and_reprints() {
    use quire_core::command::ImposePdfArgs;

    let pdf = synthetic_pdf_with_sizes(8, |i| match i + 1 {
        5 | 7 => (110., 194.),
        6 => (132., 145.),
        _ => (100., 150.),
    });
    let mut session = QuireSession::new();
    let report = session.import_pdf(Some("mixed.pdf"), pdf).unwrap();
    assert_eq!(mixed_page(&report.structured_import_warnings), Some(5));

    for (range, pass, expected) in [
        ("1-4", DuplexMode::Duplex, None),
        ("7,1,2,5", DuplexMode::FrontsOnly, None),
        ("7,1,2,5", DuplexMode::BacksOnly, None),
        ("7,1,2,5", DuplexMode::ManualDuplex, Some(5)),
        ("7,6,2,3", DuplexMode::FrontsOnly, Some(7)),
        ("7,6,2,3", DuplexMode::BacksOnly, Some(6)),
        ("7,6,2,3", DuplexMode::Duplex, Some(7)),
        ("1-4,7,5,7,5", DuplexMode::Duplex, Some(5)),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    page_range: Some(Some(range.into())),
                    duplex_mode: Some(pass),
                    sheets_per_signature: Some(1),
                    source_rotation: Some(SourceRotation::OddCwEvenCcw),
                    ..Default::default()
                },
            )
            .unwrap();
        let view = preview(
            &mut session,
            &settings.imposition,
            ImpositionPreviewQuery::default(),
        );
        let diag = session.compile_and_inspect(1).unwrap();
        let out = session.impose_volume(1).unwrap();
        for warnings in [
            &settings.structured_warnings,
            settings.compiled_structured_warnings.as_ref().unwrap(),
            &view.structured_warnings,
            &diag.structured_warnings,
            &out.structured_warnings,
        ] {
            assert_eq!(mixed_page(warnings), expected, "{range} {pass:?}");
        }
    }

    // Neither gathering alone mixes sizes, but the combined print run does.
    for index in [1, 2] {
        let sig = session.impose_volume_signature(1, Some(index)).unwrap();
        assert_eq!(mixed_page(&sig.structured_warnings), None);
    }
    let CoreOutput::ImposedSignaturesZip {
        structured_warnings,
        ..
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
    assert_eq!(mixed_page(&structured_warnings), Some(5));
}

#[test]
fn the_summary_page_scale_is_the_scale_the_sheets_print_at() {
    // The third page is the largest, so it sets the scale for every page.
    let pdf = synthetic_pdf_with_sizes(8, |i| if i == 2 { (160., 230.) } else { (140., 200.) });
    let mut session = QuireSession::new();
    session.import_pdf(Some("mixed.pdf"), pdf).unwrap();
    for format in [ImpositionFormat::Folio, ImpositionFormat::Quarto] {
        for scaling_mode in [ScalingMode::Original, ScalingMode::Fit] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        format: Some(format),
                        scaling_mode: Some(scaling_mode),
                        ..Default::default()
                    },
                )
                .unwrap();
            let view = preview(
                &mut session,
                &settings.imposition,
                ImpositionPreviewQuery::default(),
            );
            let out = session.impose_volume(1).unwrap();
            near(settings.imposition_summary.page_scale, out.scale_factor);
            near(view.summary.page_scale, out.scale_factor);
        }
    }
}

#[test]
fn a_page_that_fits_its_cell_keeps_scale_one_unless_fit_mode_resizes_it() {
    let scale = |format, scaling_mode, (w, h): (f64, f64)| {
        let spec = ImpositionSpec {
            format,
            scaling_mode,
            ..Default::default()
        };
        let query = ImpositionPreviewQuery {
            source_page_w_mm: Some(w),
            source_page_h_mm: Some(h),
            upright_source: true,
            ..Default::default()
        };
        let (cell_w, cell_h) = spec.cell_available_mm();
        let summary = preview_imposition(&spec, &query).unwrap().summary;
        (summary.page_scale, (cell_w / w).min(cell_h / h))
    };
    // An A5 page on an A4 folio fills its cell exactly; a smaller page keeps its size.
    for page in [(148.5, 210.), (120., 180.)] {
        let (kept, _) = scale(ImpositionFormat::Folio, ScalingMode::Original, page);
        assert_eq!(kept, 1.0);
    }
    // Too big for the cell: both modes shrink to the tighter side.
    let a5 = (148.5, 210.);
    let (shrunk, ratio) = scale(ImpositionFormat::Quarto, ScalingMode::Original, a5);
    assert!(shrunk < 1.0);
    near(shrunk, ratio);
    let (fit, ratio) = scale(ImpositionFormat::Quarto, ScalingMode::Fit, a5);
    near(fit, ratio);
    // Fit mode also enlarges a small page to its cell.
    let (grown, ratio) = scale(ImpositionFormat::Folio, ScalingMode::Fit, (120., 180.));
    assert!(grown > 1.0);
    near(grown, ratio);
}

#[test]
fn each_trim_preset_reports_the_scale_its_page_would_print_at() {
    use quire_core::model::TrimPreset;
    use quire_core::session::TypographyPatch;
    let mut session = QuireSession::new();
    session
        .import_source(&quire_core::importer::MarkdownImporter, b"# One\n\nA")
        .unwrap();
    // Folio and quarto on A4 put A5 on both sides of its cell; the larger sheets leave room.
    for (sheet_w, sheet_h) in [(210., 297.), (297., 210.), (305., 457.)] {
        for format in [ImpositionFormat::Folio, ImpositionFormat::Quarto] {
            for scaling_mode in [ScalingMode::Original, ScalingMode::Fit] {
                let settings = session
                    .set_imposition(
                        1,
                        ImpositionPatch {
                            sheet_width_mm: Some(sheet_w),
                            sheet_height_mm: Some(sheet_h),
                            format: Some(format),
                            scaling_mode: Some(scaling_mode),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                let presets = settings.trim_presets.clone();
                assert_eq!(
                    presets.iter().map(|fit| fit.preset).collect::<Vec<_>>(),
                    TrimPreset::ALL
                );
                for fit in &presets {
                    assert_eq!((fit.width_mm, fit.height_mm), fit.preset.size_mm());
                    let picked = session
                        .set_typography(
                            1,
                            TypographyPatch {
                                trim_width_mm: Some(fit.width_mm),
                                trim_height_mm: Some(fit.height_mm),
                                ..Default::default()
                            },
                        )
                        .unwrap();
                    // The page size the user picks prints at the scale its preset promised.
                    near(picked.imposition_summary.page_scale, fit.page_scale);
                    // The other presets do not depend on the current page size.
                    assert_eq!(picked.trim_presets, presets);
                }
            }
        }
    }
}

#[test]
fn a_pdf_book_offers_no_trim_presets() {
    let pdf = synthetic_pdf_with_sizes(4, |_| (140., 200.));
    let mut session = QuireSession::new();
    session.import_pdf(Some("book.pdf"), pdf).unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .trim_presets
            .is_empty()
    );
}

#[test]
fn the_page_room_is_the_largest_page_that_keeps_its_size() {
    for format in [
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
    ] {
        for sheet_margin_mm in [0.0, 5.0] {
            let spec = ImpositionSpec {
                format,
                sheet_margin_mm,
                ..Default::default()
            };
            let scale = |w: f64, h: f64| {
                let query = ImpositionPreviewQuery {
                    source_page_w_mm: Some(w),
                    source_page_h_mm: Some(h),
                    upright_source: true,
                    ..Default::default()
                };
                preview_imposition(&spec, &query).unwrap().summary
            };
            let (room_w, room_h) = spec.cell_available_mm();
            let summary = scale(room_w, room_h);
            assert_eq!(
                (summary.page_room_width_mm, summary.page_room_height_mm),
                (room_w, room_h)
            );
            assert_eq!(summary.page_scale, 1.0);
            assert!(scale(room_w + 1.0, room_h).page_scale < 1.0);
            assert!(scale(room_w, room_h + 1.0).page_scale < 1.0);
        }
    }
}

#[test]
fn the_fit_fixes_name_the_largest_smaller_fold_and_the_smallest_paper_that_keep_the_page_size() {
    use quire_core::impose::{page_fit_fixes, plan::SHEET_PRESETS};
    use quire_core::model::TrimPreset;
    const FOLDS: [ImpositionFormat; 4] = [
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
    ];
    let full_size = |spec: &ImpositionSpec, (w, h): (f64, f64)| {
        let original = ImpositionSpec {
            scaling_mode: ScalingMode::Original,
            ..spec.clone()
        };
        let query = ImpositionPreviewQuery {
            source_page_w_mm: Some(w),
            source_page_h_mm: Some(h),
            upright_source: true,
            ..Default::default()
        };
        preview_imposition(&original, &query)
            .unwrap()
            .summary
            .page_scale
            >= 1.0
    };
    let pages = TrimPreset::ALL
        .map(TrimPreset::size_mm)
        .into_iter()
        .chain([(74.0, 105.0), (210.0, 297.0)]);
    let mut seen = [0; 4];
    for page in pages {
        for &(_, long, short, _) in SHEET_PRESETS {
            for (sheet_width_mm, sheet_height_mm) in [(long, short), (short, long)] {
                for format in FOLDS {
                    for scaling_mode in [ScalingMode::Original, ScalingMode::Fit] {
                        for sheet_margin_mm in [0.0, 5.0] {
                            let spec = ImpositionSpec {
                                sheet_width_mm,
                                sheet_height_mm,
                                format,
                                scaling_mode,
                                sheet_margin_mm,
                                ..Default::default()
                            };
                            let at = format!(
                                "{page:?} on {sheet_width_mm}x{sheet_height_mm} {format:?} {scaling_mode:?} {sheet_margin_mm}"
                            );
                            let fixes = page_fit_fixes(&spec, page.0, page.1);
                            // A page that keeps its size needs no fix, in either scaling mode.
                            assert_eq!(fixes.is_none(), full_size(&spec, page), "{at}");
                            let Some(fixes) = fixes else {
                                seen[0] += 1;
                                continue;
                            };

                            let folds_fitting = |f: ImpositionFormat| {
                                f.pages_per_sheet() < format.pages_per_sheet()
                                    && full_size(
                                        &ImpositionSpec {
                                            format: f,
                                            ..spec.clone()
                                        },
                                        page,
                                    )
                            };
                            let fitting: Vec<_> =
                                FOLDS.into_iter().filter(|&f| folds_fitting(f)).collect();
                            assert_eq!(fixes.format, fitting.last().copied(), "{at}");

                            let landscape = sheet_width_mm >= sheet_height_mm;
                            let papers = SHEET_PRESETS.iter().map(|&(name, long, short, _)| {
                                let (w, h) = if landscape {
                                    (long, short)
                                } else {
                                    (short, long)
                                };
                                (name, w, h)
                            });
                            let paper_fits = |w: f64, h: f64| {
                                full_size(
                                    &ImpositionSpec {
                                        sheet_width_mm: w,
                                        sheet_height_mm: h,
                                        ..spec.clone()
                                    },
                                    page,
                                )
                            };
                            match &fixes.sheet {
                                Some(paper) => {
                                    assert!(
                                        papers.clone().any(|p| p
                                            == (
                                                paper.name.as_str(),
                                                paper.width_mm,
                                                paper.height_mm
                                            )),
                                        "{at}"
                                    );
                                    assert!(paper_fits(paper.width_mm, paper.height_mm), "{at}");
                                    let area = paper.width_mm * paper.height_mm;
                                    assert!(
                                        papers
                                            .clone()
                                            .filter(|&(_, w, h)| w * h < area)
                                            .all(|(_, w, h)| !paper_fits(w, h)),
                                        "{at}"
                                    );
                                }
                                None => assert!(
                                    papers.clone().all(|(_, w, h)| !paper_fits(w, h)),
                                    "{at}"
                                ),
                            }
                            seen[1
                                + usize::from(fixes.format.is_some())
                                + usize::from(fixes.sheet.is_some())] += 1;
                        }
                    }
                }
            }
        }
    }
    // Pages that fit, pages with no fix, one fix, and both.
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
}

#[test]
fn a_manuscript_names_the_fixes_for_its_own_page_and_a_pdf_none() {
    use quire_core::impose::{SheetPresetFit, page_fit_fixes};
    use quire_core::session::TypographyPatch;
    let mut session = QuireSession::new();
    session
        .import_source(&quire_core::importer::MarkdownImporter, b"# One\n\nA")
        .unwrap();
    // Pocket on A4 folded three times prints at 58%: folded once it keeps its size.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(110.0),
                trim_height_mm: Some(178.0),
                ..Default::default()
            },
        )
        .unwrap();
    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(297.0),
                sheet_height_mm: Some(210.0),
                format: Some(ImpositionFormat::Octavo),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(settings.imposition_summary.page_scale < 1.0);
    let fixes = settings.page_fit_fixes.clone().unwrap();
    assert_eq!(fixes.format, Some(ImpositionFormat::Folio));
    assert_eq!(fixes.sheet, None);
    assert_eq!(
        Some(fixes),
        page_fit_fixes(&settings.imposition, 110.0, 178.0)
    );

    // A5 on A4 portrait folded twice: no fold of A4 portrait holds it, A3 folded twice does.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(148.0),
                trim_height_mm: Some(210.0),
                ..Default::default()
            },
        )
        .unwrap();
    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(210.0),
                sheet_height_mm: Some(297.0),
                format: Some(ImpositionFormat::Quarto),
                ..Default::default()
            },
        )
        .unwrap();
    let fixes = settings.page_fit_fixes.unwrap();
    assert_eq!(fixes.format, None);
    assert_eq!(
        fixes.sheet,
        Some(SheetPresetFit {
            name: "A3".into(),
            width_mm: 297.0,
            height_mm: 420.0
        })
    );

    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(297.0),
                sheet_height_mm: Some(210.0),
                format: Some(ImpositionFormat::Folio),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(settings.imposition_summary.page_scale, 1.0);
    assert_eq!(settings.page_fit_fixes, None);

    let pdf = synthetic_pdf_with_sizes(4, |_| (300., 400.));
    let mut session = QuireSession::new();
    session.import_pdf(Some("book.pdf"), pdf).unwrap();
    assert_eq!(session.get_volume_settings(1).unwrap().page_fit_fixes, None);
}
