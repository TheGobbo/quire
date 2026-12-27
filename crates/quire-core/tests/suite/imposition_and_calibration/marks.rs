use super::{
    Document, DuplexMode, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec, MM_TO_PT,
    PageDirection, ScalingMode, SourceRotation, decode_page_ops, impose_folio_pdf,
    preview_imposition, synthetic_pdf,
};
use quire_core::diagnostics::{ClipSide, WarningCode, WarningDetail};
use quire_core::session::{ImpositionPatch, QuireSession};

#[test]
fn stepped_bars_stay_on_the_trimmed_spine_and_separate_in_the_printed_pdf() {
    use ImpositionFormat::{Folio, Octavo, Quarto, Sextodecimo};

    for (format, count, width, height, margin) in [
        (Folio, 9, 148., 210., 0.),
        (Folio, 56, 148., 210., 0.),
        (Folio, 56, 36., 54., 0.),
        (Quarto, 40, 48., 52., 0.),
        (Octavo, 3, 72., 5., 0.),
        (Sextodecimo, 1, 148., 210., 19.),
        (Sextodecimo, 20, 148., 210., 19.),
    ] {
        // Extra signatures exercise the same staircase on blank sheets as on pages with ink.
        let pdf = synthetic_pdf(1, width, height);
        for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
            let mut spec = ImpositionSpec {
                format,
                page_direction,
                custom_signatures: Some(vec![1; count]),
                duplex_mode: DuplexMode::FrontsOnly,
                collation_marks: true,
                ..Default::default()
            };
            if margin > 0. {
                spec.sheet_width_mm = 100.;
                spec.sheet_height_mm = 100.;
                spec.sheet_margin_mm = margin;
                spec.scaling_mode = ScalingMode::Fit;
            }
            let imposed = impose_folio_pdf(&pdf, &spec).unwrap();
            let doc = Document::load_mem(&imposed.pdf_bytes).unwrap();
            let dense = imposed
                .structured_warnings
                .iter()
                .any(|w| w.code == WarningCode::CollationMarksDense);
            let mut previous_bottom = f64::INFINITY;
            for sig_index in 0..count {
                let preview = preview_imposition(
                    &spec,
                    &ImpositionPreviewQuery {
                        logical_pages: Some(1),
                        sig_index: Some(sig_index),
                        source_page_w_mm: Some(width),
                        source_page_h_mm: Some(height),
                        ..Default::default()
                    },
                )
                .unwrap();
                let [bar] = preview.sheet.marks.collation.as_slice() else {
                    panic!("expected one collation bar for {format:?} signature {sig_index}");
                };
                let cell = &preview.sheet.cells[0];
                assert!(bar.y >= cell.y && bar.y + bar.h <= cell.y + cell.h);
                assert_eq!(dense, bar.h < 1.);
                assert_eq!(
                    preview
                        .structured_warnings
                        .iter()
                        .any(|w| w.code == WarningCode::CollationMarksDense),
                    dense
                );

                let ops = decode_page_ops(&doc, sig_index as u32 + 1);
                let rect = ops.lines().find(|l| l.ends_with(" re f")).unwrap();
                let mut values = rect
                    .split_whitespace()
                    .take(4)
                    .map(|v| v.parse::<f64>().unwrap() / MM_TO_PT);
                let [x, y, w, h] = std::array::from_fn(|_| values.next().unwrap());
                // The folded preview measures from the tail of each trimmed gathering.
                let spine = preview.summary.collation_layout.unwrap();
                let centre = spine.first_centre_mm - sig_index as f64 * spine.step_mm;
                assert!((spine.spine_height_mm - cell.h).abs() < 0.001);
                assert!((spine.bar_height_mm - h).abs() < 0.001);
                assert!((cell.y + centre - (y + h * 0.5)).abs() < 0.001);
                for (actual, expected) in [(x, bar.x), (y, bar.y), (w, bar.w), (h, bar.h)] {
                    assert!(
                        (actual - expected).abs() < 0.001,
                        "{format:?} {bar:?} {rect}"
                    );
                }
                assert!(
                    h > 0. && y + h < previous_bottom,
                    "{format:?} {sig_index} {rect}"
                );
                previous_bottom = y;
            }
        }
    }
}

#[test]
fn collation_warnings_follow_the_ink_left_after_sewing_on_each_signature() {
    use super::{SewingMarksMode, SewingMarksSpec, impose_pdf_with_options};
    use quire_core::diagnostics::StructuredWarning;
    use quire_core::impose::SewingMarkStyle;

    fn obscured(warnings: &[StructuredWarning]) -> &[usize] {
        warnings
            .iter()
            .find_map(|warning| match &warning.detail {
                Some(WarningDetail::CollationMarksObscured { signatures }) => {
                    Some(signatures.as_slice())
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    let pdf = synthetic_pdf(1, 32., 30.);
    for format in [
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
    ] {
        for (mode, style, pitch, duplex_mode) in [
            (
                SewingMarksMode::SpineOutside,
                SewingMarkStyle::Tick,
                0.4,
                DuplexMode::FrontsOnly,
            ),
            (
                SewingMarksMode::AllFolios,
                SewingMarkStyle::Tick,
                0.45,
                DuplexMode::Duplex,
            ),
            (
                SewingMarksMode::SignatureCenter,
                SewingMarkStyle::Tick,
                0.4,
                DuplexMode::ManualDuplex,
            ),
            (
                SewingMarksMode::AllFolios,
                SewingMarkStyle::Ring,
                0.6,
                DuplexMode::FrontsOnly,
            ),
            (
                SewingMarksMode::SpineOutside,
                SewingMarkStyle::Tick,
                0.4,
                DuplexMode::BacksOnly,
            ),
        ] {
            let spec = ImpositionSpec {
                format,
                duplex_mode,
                custom_signatures: Some(vec![1; 11]),
                collation_marks: true,
                sewing_marks: SewingMarksSpec {
                    mode,
                    style,
                    stations: 11,
                    margin_mm: (30. - 10. * pitch) / 2.,
                    ..Default::default()
                },
                ..Default::default()
            };
            let output = impose_folio_pdf(&pdf, &spec).unwrap();
            let doc = Document::load_mem(&output.pdf_bytes).unwrap();
            // Compare to the printed rectangles, independently of the preview cutout logic.
            let mut lost = vec![];
            if duplex_mode != DuplexMode::BacksOnly {
                for signature in 1..=11 {
                    let front = if duplex_mode == DuplexMode::Duplex {
                        signature * 2 - 1
                    } else {
                        signature
                    };
                    let ink = decode_page_ops(&doc, front as u32);
                    let survives = ink.lines().filter(|op| op.ends_with(" re f")).any(|op| {
                        op.split_whitespace()
                            .skip(2)
                            .take(2)
                            .all(|n| n.parse::<f64>().unwrap() >= 0.3)
                    });
                    if !survives {
                        lost.push(signature);
                    }
                }
            }
            assert_eq!(
                lost.contains(&6),
                matches!(duplex_mode, DuplexMode::Duplex | DuplexMode::FrontsOnly)
                    && style == SewingMarkStyle::Tick
            );
            let preview = preview_imposition(
                &spec,
                &ImpositionPreviewQuery {
                    logical_pages: Some(1),
                    source_page_w_mm: Some(32.),
                    source_page_h_mm: Some(30.),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(obscured(&output.structured_warnings), lost);
            assert_eq!(obscured(&preview.structured_warnings), lost);
            for index in [1, 6, 11] {
                let reprint = impose_pdf_with_options(&pdf, &spec, 0.1, Some(index)).unwrap();
                assert_eq!(
                    obscured(&reprint.structured_warnings),
                    lost.contains(&index).then_some(index).as_slice()
                );
            }
        }
    }
}

#[test]
fn trim_and_spine_notices_follow_the_marks_available_for_the_print_pass() {
    for format in [
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
    ] {
        let (cols, rows) = format.grid_dims();
        let mut session = QuireSession::new();
        let info = session
            .import_pdf(Some("turned.pdf"), synthetic_pdf(1, 100., 75.))
            .unwrap()
            .pdf_source
            .unwrap();
        let query = ImpositionPreviewQuery {
            logical_pages: Some(info.page_count),
            source_page_w_mm: Some(info.page_width_mm),
            source_page_h_mm: Some(info.page_height_mm),
            ..Default::default()
        };
        for (margin, enabled, mode) in [
            (0., true, DuplexMode::Duplex),
            (2.49, true, DuplexMode::Duplex),
            (2.5, true, DuplexMode::FrontsOnly),
            (3., true, DuplexMode::FrontsOnly),
            (4.5, true, DuplexMode::ManualDuplex),
            (5., true, DuplexMode::ManualDuplex),
            (0., true, DuplexMode::BacksOnly),
            (0., false, DuplexMode::Duplex),
        ] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        format: Some(format),
                        sheet_width_mm: Some(75. * cols as f64),
                        sheet_height_mm: Some(100. * rows as f64),
                        sheet_margin_mm: Some(margin),
                        source_rotation: Some(SourceRotation::Cw90),
                        scaling_mode: Some(ScalingMode::Fit),
                        duplex_mode: Some(mode),
                        trim_marks: Some(enabled),
                        spine_bounds_marks: Some(enabled),
                        collation_marks: Some(false),
                        ..Default::default()
                    },
                )
                .unwrap();
            let preview = preview_imposition(&settings.imposition, &query).unwrap();
            let diagnostics = session.compile_and_inspect(1).unwrap();
            let imposed = session.impose_volume(1).unwrap();
            let marks = &preview.sheet.marks;
            let missing_tail = margin < 4.5;
            let missing_head = missing_tail && rows == 1;
            let missing_trim = margin < 2.5;
            assert_eq!(
                preview.summary.spine_bounds_suppressed,
                missing_head && missing_tail
            );
            assert_eq!(preview.summary.trim_suppressed, missing_trim);
            let ticks = if enabled {
                usize::from(!missing_tail) + usize::from(!missing_head)
            } else {
                0
            };
            assert_eq!(marks.spine_bounds.len(), ticks);
            assert_eq!(
                marks.trim.len(),
                if enabled && !missing_trim { 8 } else { 0 }
            );

            let prints_front = mode != DuplexMode::BacksOnly;
            let ops = decode_page_ops(&Document::load_mem(&imposed.pdf_bytes).unwrap(), 1);
            let lines = ops.lines().filter(|l| l.ends_with(" l S")).count();
            assert_eq!(
                lines,
                marks.trim.len() + if prints_front { ticks } else { 0 }
            );

            let omitted_ticks =
                (enabled && prints_front && missing_tail).then_some((missing_head, missing_tail));
            for warnings in [
                &settings.structured_warnings,
                &preview.structured_warnings,
                &diagnostics.structured_warnings,
                &imposed.structured_warnings,
            ] {
                let suppressed = warnings
                    .iter()
                    .filter_map(|w| match w.detail {
                        Some(WarningDetail::SpineBoundsSuppressed { head, tail }) => {
                            Some((head, tail))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    suppressed,
                    omitted_ticks.as_slice(),
                    "{format:?} {mode:?} {margin} mm: {warnings:?}"
                );
                assert_eq!(
                    warnings
                        .iter()
                        .filter(|w| w.code == WarningCode::TrimMarksSuppressed)
                        .count(),
                    usize::from(enabled && missing_trim)
                );
            }
        }
    }
}

#[test]
fn registration_notices_identify_the_back_guides_crossing_the_paper_edge() {
    use super::{FlipEdge, SewingMarksMode, SewingMarksSpec, side_matrix};
    use quire_core::impose::SewingMarkStyle;

    for format in [ImpositionFormat::Folio, ImpositionFormat::Quarto] {
        let pages = format.pages_per_sheet();
        let pdf = synthetic_pdf(pages, 128., 190.);
        let query = ImpositionPreviewQuery {
            logical_pages: Some(pages),
            source_page_w_mm: Some(128.),
            source_page_h_mm: Some(190.),
            is_back: true,
            ..Default::default()
        };
        for (mode, dx, dy) in [
            (DuplexMode::Duplex, 0., 0.),
            (DuplexMode::FrontsOnly, 15., -15.),
            (DuplexMode::BacksOnly, -9., 0.),
            (DuplexMode::ManualDuplex, 0., 5.25),
            (DuplexMode::Duplex, 0., -9.),
            (DuplexMode::Duplex, 0., 15.),
        ] {
            // The page has 10 mm of clearance on every exposed side. Guides can
            // leave the sheet before any placed page does.
            let spec = ImpositionSpec {
                format,
                sheet_width_mm: 276.,
                sheet_height_mm: if format == ImpositionFormat::Folio {
                    210.
                } else {
                    400.
                },
                flip_edge: if dy < 0. {
                    FlipEdge::ShortEdge
                } else {
                    FlipEdge::LongEdge
                },
                duplex_mode: mode,
                back_offset_x_mm: dx,
                back_offset_y_mm: dy,
                trim_marks: true,
                fold_marks: true,
                collation_marks: false,
                sewing_marks: SewingMarksSpec {
                    mode: SewingMarksMode::SignatureCenter,
                    style: SewingMarkStyle::Tick,
                    margin_mm: 2.,
                    ..Default::default()
                },
                ..Default::default()
            };
            let preview = preview_imposition(&spec, &query).unwrap();
            let imposed = impose_folio_pdf(&pdf, &spec).unwrap();
            let doc = Document::load_mem(&imposed.pdf_bytes).unwrap();
            let page = if mode == DuplexMode::BacksOnly || mode == DuplexMode::FrontsOnly {
                1
            } else {
                2
            };
            let [a, _, _, d, tx, ty] = side_matrix(&doc, page);
            let outside = |x: f64, y: f64| {
                let x = (a * x + tx) / MM_TO_PT;
                let y = (d * y + ty) / MM_TO_PT;
                x < -0.001
                    || y < -0.001
                    || x > spec.sheet_width_mm + 0.001
                    || y > spec.sheet_height_mm + 0.001
            };
            let ops = decode_page_ops(&doc, page);
            let mut lines = ops.lines().filter(|l| l.ends_with(" l S")).map(|l| {
                let parts: Vec<_> = l.split_whitespace().collect();
                let v = |i: usize| parts[i].parse::<f64>().unwrap();
                outside(v(0), v(1)) || outside(v(3), v(4))
            });
            let marks = &preview.sheet.marks;
            let mut clipped = |n| lines.by_ref().take(n).filter(|v| *v).count() > 0;
            let fold = clipped(marks.fold.len());
            let trim = clipped(marks.trim.len());
            let sewing = clipped(marks.sewing_lines.len());
            let expected = (fold || trim || sewing).then_some((fold, trim, sewing));
            for warnings in [&preview.structured_warnings, &imposed.structured_warnings] {
                let actual = warnings
                    .iter()
                    .filter_map(|w| match w.detail {
                        Some(WarningDetail::BackMarksClipped {
                            side: ClipSide::Back,
                            fold,
                            trim,
                            sewing,
                            ..
                        }) => Some((fold, trim, sewing)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    actual,
                    expected.as_slice(),
                    "{format:?}, {mode:?}, offset {dx} {dy}"
                );
            }
        }
    }
}
