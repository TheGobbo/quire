use quire_core::command::{CoreCommand, CoreOutput, SetImpositionArgs};
use quire_core::diagnostics::{WarningCode, WarningDetail};
use quire_core::error::{RoomShortfall, StructuredError};
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::impose::plan::SHEET_PRESETS;
use quire_core::model::bounds::{TEXT_BLOCK_MIN_MM, TRIM_HEIGHT_MIN_MM, TRIM_WIDTH_MIN_MM};
use quire_core::model::{
    ImpositionFormat, ImpositionSpec, LayoutSpec, MM_TO_PT, MarginAnchor, PageSizeMode,
};
use quire_core::policy::{LETTERS_PER_EM, NARROW_MEASURE_MIN_EM};
use quire_core::session::{
    ImpositionPatch, MarginsHeld, QuireSession, TypographyPatch, VolumeSettingsView,
};

use crate::common;

const FOLDS: [ImpositionFormat; 4] = [
    ImpositionFormat::Folio,
    ImpositionFormat::Quarto,
    ImpositionFormat::Octavo,
    ImpositionFormat::Sextodecimo,
];

const MANUSCRIPT: &[u8] = b"# One\n\nThe first chapter has a few sentences of plain prose, long enough to fill some lines on a narrow page and to show how the column sets.\n\n# Two\n\nThe second chapter is shorter.";

fn new_book() -> QuireSession {
    common::make_session(MarkdownImporter.import(MANUSCRIPT).unwrap(), false).unwrap()
}

fn view(session: &QuireSession) -> VolumeSettingsView {
    session.get_volume_settings(1).unwrap()
}

fn margins(m: f64) -> TypographyPatch {
    TypographyPatch {
        margin_inner_mm: Some(m),
        margin_outer_mm: Some(m),
        margin_top_mm: Some(m),
        margin_bottom_mm: Some(m),
        ..Default::default()
    }
}

fn margins_of(layout: &LayoutSpec) -> [f64; 4] {
    [
        layout.margin_inner_mm,
        layout.margin_outer_mm,
        layout.margin_top_mm,
        layout.margin_bottom_mm,
    ]
}

fn fold(
    session: &mut QuireSession,
    format: ImpositionFormat,
) -> Result<VolumeSettingsView, Box<StructuredError>> {
    session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(format),
                ..Default::default()
            },
        )
        .map_err(|err| Box::new(err.to_structured()))
}

/// A Fit page is the room one page has on the sheet, prints at its own size and keeps the text
/// block floor on both axes.
fn assert_fits(case: &str, settings: &VolumeSettingsView) {
    let layout = &settings.layout;
    assert_eq!(layout.page_size, PageSizeMode::FitSheet, "{case}");
    assert_eq!(
        (layout.trim_width_mm, layout.trim_height_mm),
        settings.imposition.cell_available_mm(),
        "{case}: the page is the room"
    );
    assert_eq!(settings.imposition_summary.page_scale, 1.0, "{case}: 100%");
    assert!(
        layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm
            >= TEXT_BLOCK_MIN_MM - 1e-9,
        "{case}: text width {layout:?}"
    );
    assert!(
        layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm
            >= TEXT_BLOCK_MIN_MM - 1e-9,
        "{case}: text height {layout:?}"
    );
}

#[test]
fn a_new_book_page_is_the_room_its_default_sheet_gives_one_page() {
    let layout = LayoutSpec::default();
    assert_eq!(layout.page_size, PageSizeMode::FitSheet);
    assert_eq!(
        (layout.trim_width_mm, layout.trim_height_mm),
        ImpositionSpec::default().cell_available_mm()
    );
    assert_fits("new book", &view(&new_book()));
}

#[test]
fn every_fold_on_every_listed_sheet_prints_the_page_at_its_own_size_or_names_the_page_floor() {
    for &(name, long, short, _) in SHEET_PRESETS {
        for (width, height) in [(long, short), (short, long)] {
            for sheet_margin in [0.0, 3.0] {
                for hand_margins in [None, Some(37.0), Some(64.0)] {
                    for format in FOLDS {
                        let case = format!(
                            "{name} {width}×{height} margin {sheet_margin} hand {hand_margins:?} {format:?}"
                        );
                        let mut session = new_book();
                        if let Some(m) = hand_margins {
                            session.set_typography(1, margins(m)).unwrap();
                        }
                        let paper = session
                            .set_imposition(
                                1,
                                ImpositionPatch {
                                    sheet_width_mm: Some(width),
                                    sheet_height_mm: Some(height),
                                    sheet_margin_mm: Some(sheet_margin),
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                        assert_fits(&format!("{case} paper"), &paper);
                        let before = session.project().unwrap().volumes.clone();
                        let version = session.state_version();
                        match fold(&mut session, format) {
                            Ok(settings) => {
                                assert_fits(&case, &settings);
                                let (w, h) = settings.imposition.cell_available_mm();
                                assert!(w >= TRIM_WIDTH_MIN_MM && h >= TRIM_HEIGHT_MIN_MM);
                            }
                            Err(err) => {
                                let Some(RoomShortfall::FitPage {
                                    fields,
                                    room_width_mm,
                                    room_height_mm,
                                    format: refused,
                                    ..
                                }) = &err.room
                                else {
                                    panic!("{case}: untyped refusal {err:?}");
                                };
                                assert_eq!(*refused, format, "{case}");
                                assert!(fields.iter().any(|f| f == "format"), "{case}");
                                assert!(
                                    *room_width_mm < TRIM_WIDTH_MIN_MM
                                        || *room_height_mm < TRIM_HEIGHT_MIN_MM,
                                    "{case}: refused with room {room_width_mm}×{room_height_mm}"
                                );
                                // Refused only when turning the sheet would not make room either.
                                let mut probe = before[0].imposition.clone();
                                probe.format = format;
                                for sheet in [probe.clone(), probe.turned()] {
                                    let (w, h) = sheet.cell_available_mm();
                                    assert!(
                                        w < TRIM_WIDTH_MIN_MM || h < TRIM_HEIGHT_MIN_MM,
                                        "{case}: refused though a {}×{} sheet has room {w}×{h}",
                                        sheet.sheet_width_mm,
                                        sheet.sheet_height_mm
                                    );
                                }
                                assert_eq!(session.project().unwrap().volumes, before, "{case}");
                                assert_eq!(session.state_version(), version, "{case}");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn hand_set_margins_return_exactly_after_a_round_trip_through_every_fold_and_an_archive() {
    for hand in [37.0, 12.35] {
        let mut session = new_book();
        session.set_typography(1, margins(hand)).unwrap();
        let start = view(&session);
        let mut pages = Vec::new();
        for format in [ImpositionFormat::Quarto, ImpositionFormat::Octavo] {
            let settings = fold(&mut session, format).unwrap();
            assert_fits(&format!("{format:?}"), &settings);
            pages.push(settings.layout.trim_width_mm);
        }
        let archive = session.export_project_archive().unwrap();
        let mut session = QuireSession::new();
        session.load_project_archive(&archive).unwrap();
        assert_eq!(
            view(&session).layout.margin_anchor,
            Some(start.layout.current_margins()),
            "the archive keeps the hand-set margins"
        );
        for format in [ImpositionFormat::Sextodecimo, ImpositionFormat::Folio] {
            let settings = fold(&mut session, format).unwrap();
            assert_fits(&format!("{format:?}"), &settings);
            pages.push(settings.layout.trim_width_mm);
        }
        let end = view(&session);
        assert_eq!(margins_of(&end.layout), [hand; 4], "pages {pages:?}");
        assert_eq!(
            (end.layout.trim_width_mm, end.layout.trim_height_mm),
            (start.layout.trim_width_mm, start.layout.trim_height_mm)
        );
        assert_eq!(
            (
                end.imposition.sheet_width_mm,
                end.imposition.sheet_height_mm
            ),
            (
                start.imposition.sheet_width_mm,
                start.imposition.sheet_height_mm
            )
        );
    }
}

#[test]
fn a_fold_change_turns_the_sheet_to_keep_the_page_shape_in_one_undo_step() {
    let mut session = new_book();
    let mut seen = vec![view(&session)];
    for format in [
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
        ImpositionFormat::Folio,
    ] {
        let depth = session.undo_depth();
        let settings = fold(&mut session, format).unwrap();
        assert_eq!(session.undo_depth(), depth + 1, "{format:?}: one step");
        assert!(
            settings.layout.trim_height_mm > settings.layout.trim_width_mm,
            "{format:?}: a portrait book stays portrait"
        );
        seen.push(settings);
    }
    let expected_sheets = [
        (297.0, 210.0),
        (210.0, 297.0),
        (297.0, 210.0),
        (210.0, 297.0),
        (297.0, 210.0),
    ];
    for (settings, sheet) in seen.iter().zip(expected_sheets) {
        assert_eq!(
            (
                settings.imposition.sheet_width_mm,
                settings.imposition.sheet_height_mm
            ),
            sheet,
            "{:?}",
            settings.imposition.format
        );
    }
    for earlier in seen.iter().rev().skip(1) {
        session.undo().unwrap();
        let now = view(&session);
        assert_eq!(
            now.imposition, earlier.imposition,
            "undo restores the sheet"
        );
        assert_eq!(
            now.layout, earlier.layout,
            "undo restores the page and margins"
        );
    }
}

#[test]
fn a_sheet_turned_by_hand_wins_and_the_page_turns_with_it() {
    let mut session = new_book();
    let portrait = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert_eq!(portrait.imposition.sheet_width_mm, 210.0);
    let landscape = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(297.0),
                sheet_height_mm: Some(210.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_fits("turned by hand", &landscape);
    assert!(landscape.layout.trim_width_mm > landscape.layout.trim_height_mm);
    // The same fold keeps the sheet as set.
    let kept = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert_eq!(kept.imposition.sheet_width_mm, 297.0);
}

#[test]
fn a_typed_trim_fixes_the_page_and_a_fold_change_turns_the_sheet_to_print_it_largest() {
    let mut session = new_book();
    session.set_typography(1, margins(15.0)).unwrap();
    let fixed = session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(148.0),
                trim_height_mm: Some(210.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(fixed.layout.page_size, PageSizeMode::Fixed);
    assert_eq!(fixed.layout.margin_anchor, None);
    assert_eq!(
        margins_of(&fixed.layout),
        [15.0; 4],
        "margins stay as they are"
    );
    for format in [ImpositionFormat::Quarto, ImpositionFormat::Sextodecimo] {
        let settings = fold(&mut session, format).unwrap();
        assert_eq!(
            (
                settings.layout.trim_width_mm,
                settings.layout.trim_height_mm
            ),
            (148.0, 210.0),
            "{format:?} keeps the trim"
        );
        let turned = settings.imposition.turned();
        let scale =
            |spec: &ImpositionSpec| quire_core::impose::upright_page_scale(spec, 148.0, 210.0);
        assert!(
            scale(&settings.imposition) >= scale(&turned),
            "{format:?} prints the page largest"
        );
        assert!(settings.imposition.is_portrait(), "{format:?}");
    }
}

#[test]
fn turning_fit_back_on_fits_the_page_from_the_margins_on_the_typed_trim() {
    let mut session = new_book();
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(110.0),
                trim_height_mm: Some(178.0),
                margin_inner_mm: Some(12.0),
                ..Default::default()
            },
        )
        .unwrap();
    let fit = session
        .set_typography(
            1,
            TypographyPatch {
                page_size: Some(PageSizeMode::FitSheet),
                ..Default::default()
            },
        )
        .unwrap();
    assert_fits("fit again", &fit);
    let anchor = fit.layout.margin_anchor.unwrap();
    assert_eq!((anchor.page_width_mm, anchor.inner_mm), (110.0, 12.0));
    assert_eq!(
        fit.layout.margin_inner_mm, 16.2,
        "12 mm on 110 is 16.2 on 148.5"
    );
    let both = session.set_typography(
        1,
        TypographyPatch {
            page_size: Some(PageSizeMode::FitSheet),
            trim_width_mm: Some(120.0),
            ..Default::default()
        },
    );
    assert!(both.is_err(), "a Fit page takes no typed trim");
}

#[test]
fn a_book_saved_before_page_size_modes_keeps_its_typed_trim() {
    let mut layout = serde_json::to_value(LayoutSpec::default()).unwrap();
    layout["trim_width_mm"] = 148.0.into();
    let fields = layout.as_object_mut().unwrap();
    fields.remove("page_size");
    fields.remove("margin_anchor");
    let old: LayoutSpec = serde_json::from_value(layout).unwrap();
    assert_eq!(old.page_size, PageSizeMode::Fixed);
    assert_eq!(old.margin_anchor, None);
    assert_eq!(old.trim_width_mm, 148.0);

    let mut sheet = serde_json::to_value(ImpositionSpec {
        back_offset_x_mm: 1.5,
        calibrated_portrait: Some(true),
        ..Default::default()
    })
    .unwrap();
    sheet.as_object_mut().unwrap().remove("calibrated_portrait");
    let old: ImpositionSpec = serde_json::from_value(sheet).unwrap();
    assert_eq!(old.calibrated_portrait, None);
    assert!(
        !serde_json::to_string(&ImpositionSpec::default())
            .unwrap()
            .contains("calibrated_portrait"),
        "an uncalibrated sheet stores no orientation"
    );
}

fn turned_warning(settings: &VolumeSettingsView) -> Option<bool> {
    settings.structured_warnings.iter().find_map(|w| {
        (w.code == WarningCode::CalibrationSheetTurned).then(|| match w.detail {
            Some(WarningDetail::CalibrationSheetTurned {
                calibrated_portrait,
            }) => calibrated_portrait,
            ref other => panic!("{other:?}"),
        })
    })
}

#[test]
fn turning_a_calibrated_sheet_warns_until_it_turns_back_or_is_calibrated_again() {
    let mut session = new_book();
    let calibrated = session
        .set_imposition(
            1,
            ImpositionPatch {
                back_offset_x_mm: Some(1.5),
                back_offset_y_mm: Some(-0.5),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(calibrated.imposition.calibrated_portrait, Some(false));
    assert_eq!(turned_warning(&calibrated), None);

    let turned = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert!(turned.imposition.is_portrait());
    assert_eq!(
        (
            turned.imposition.back_offset_x_mm,
            turned.imposition.back_offset_y_mm
        ),
        (1.5, -0.5),
        "offsets stay as stored"
    );
    assert_eq!(turned_warning(&turned), Some(false));

    let back = fold(&mut session, ImpositionFormat::Folio).unwrap();
    assert_eq!(turned_warning(&back), None, "turned back");

    fold(&mut session, ImpositionFormat::Quarto).unwrap();
    let recalibrated = session
        .set_imposition(
            1,
            ImpositionPatch {
                back_offset_x_mm: Some(1.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(recalibrated.imposition.calibrated_portrait, Some(true));
    assert_eq!(turned_warning(&recalibrated), None, "calibrated again");

    let cleared = session
        .set_imposition(
            1,
            ImpositionPatch {
                back_offset_x_mm: Some(0.0),
                back_offset_y_mm: Some(0.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cleared.imposition.calibrated_portrait, None);
}

#[test]
fn a_paper_middle_correction_alone_counts_as_calibrated_when_the_sheet_turns() {
    let mut session = new_book();
    let calibrated = session
        .set_imposition(
            1,
            ImpositionPatch {
                print_offset_y_mm: Some(1.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(calibrated.imposition.is_calibrated());
    assert_eq!(calibrated.imposition.calibrated_portrait, Some(false));

    let turned = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert_eq!(turned.imposition.print_offset_y_mm, 1.0, "stays as stored");
    assert_eq!(turned_warning(&turned), Some(false));

    let cleared = session
        .set_imposition(
            1,
            ImpositionPatch {
                print_offset_y_mm: Some(0.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cleared.imposition.calibrated_portrait, None);
    assert_eq!(turned_warning(&cleared), None);
}

#[test]
fn a_sheet_calibrated_before_the_record_keeps_the_orientation_it_turned_from() {
    let mut session = new_book();
    let mut project = session.project().unwrap().clone();
    project.volumes[0].imposition.back_offset_y_mm = 2.0;
    let archive = quire_core::archive::export_project_archive(&project).unwrap();
    session.load_project_archive(&archive).unwrap();
    assert_eq!(view(&session).imposition.calibrated_portrait, None);
    let turned = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert_eq!(turned.imposition.calibrated_portrait, Some(false));
    assert_eq!(turned_warning(&turned), Some(false));
}

#[test]
fn a_compiled_fit_book_warns_of_a_narrow_column_exactly_below_the_measure_floor() {
    let Some(mut session) =
        common::make_session(MarkdownImporter.import(MANUSCRIPT).unwrap(), true)
    else {
        return;
    };
    let mut narrow_cases = Vec::new();
    for (paper, width, height) in [("A4", 297.0, 210.0), ("Letter", 279.4, 215.9)] {
        for format in FOLDS {
            session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        sheet_width_mm: Some(width),
                        sheet_height_mm: Some(height),
                        format: Some(ImpositionFormat::Folio),
                        ..Default::default()
                    },
                )
                .unwrap();
            let settings = fold(&mut session, format).unwrap();
            assert_fits(&format!("{paper} {format:?}"), &settings);
            let layout = &settings.layout;
            let measure_em =
                (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm) * MM_TO_PT
                    / layout.font_size_pt;
            let diagnostics = session.compile_and_inspect(1).unwrap();
            let narrow = diagnostics
                .structured_warnings
                .iter()
                .find(|w| w.code == WarningCode::NarrowTextColumn);
            assert_eq!(
                narrow.is_some(),
                measure_em < NARROW_MEASURE_MIN_EM,
                "{paper} {format:?}: {measure_em} em"
            );
            if let Some(WarningDetail::NarrowTextColumn {
                min_em,
                font_size_pt,
                letters,
                ..
            }) = narrow.and_then(|w| w.detail.clone())
            {
                assert_eq!(min_em, NARROW_MEASURE_MIN_EM);
                assert_eq!(font_size_pt, layout.font_size_pt);
                assert_eq!(letters, (measure_em * LETTERS_PER_EM).round() as u32);
            }
            narrow_cases.push(narrow.is_some());
        }
    }
    assert!(narrow_cases.contains(&true) && narrow_cases.contains(&false));
}

/// The narrow column warning is about justified word gaps in a spaced script, so a ragged-right
/// or Chinese, Japanese or Korean book does not raise it.
#[test]
fn a_narrow_column_warns_only_for_justified_text_in_a_spaced_script() {
    let Some(mut session) =
        common::make_session(MarkdownImporter.import(MANUSCRIPT).unwrap(), true)
    else {
        return;
    };
    fold(&mut session, ImpositionFormat::Sextodecimo).unwrap();
    let mut warns = |patch: TypographyPatch| {
        session.set_typography(1, patch).unwrap();
        session
            .compile_and_inspect(1)
            .unwrap()
            .structured_warnings
            .iter()
            .any(|w| w.code == WarningCode::NarrowTextColumn)
    };
    assert!(warns(TypographyPatch::default()), "justified");
    assert!(
        !warns(TypographyPatch {
            justify: Some(false),
            ..Default::default()
        }),
        "ragged right"
    );
    for lang in ["ja", "zh-Hant", "ko"] {
        assert!(
            !warns(TypographyPatch {
                justify: Some(true),
                language: Some(Some(lang.into())),
                ..Default::default()
            }),
            "{lang}"
        );
    }
    assert!(
        warns(TypographyPatch {
            language: Some(Some("en".into())),
            ..Default::default()
        }),
        "justified again"
    );
}

#[test]
fn margins_held_for_the_text_block_are_reported_and_come_back_on_a_larger_page() {
    let Some(mut session) =
        common::make_session(MarkdownImporter.import(MANUSCRIPT).unwrap(), true)
    else {
        return;
    };
    session.set_typography(1, margins(62.0)).unwrap();
    let held = fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert_fits("held", &held);
    assert_eq!(held.layout.margins_held_for_text(), Some((true, false)));
    assert_eq!(
        held.margins_held,
        Some(MarginsHeld {
            horizontal: true,
            vertical: false,
            text_mm: TEXT_BLOCK_MIN_MM,
        })
    );
    let diagnostics = session.compile_and_inspect(1).unwrap();
    let detail = diagnostics
        .structured_warnings
        .iter()
        .find(|w| w.code == WarningCode::MarginsHeldForText)
        .and_then(|w| w.detail.clone());
    assert_eq!(
        detail,
        Some(WarningDetail::MarginsHeldForText {
            horizontal: true,
            vertical: false,
            text_mm: TEXT_BLOCK_MIN_MM,
        })
    );
    let back = fold(&mut session, ImpositionFormat::Folio).unwrap();
    assert_eq!(margins_of(&back.layout), [62.0; 4]);
    assert_eq!(back.layout.margins_held_for_text(), Some((false, false)));
    assert_eq!(back.margins_held, None);
}

/// Margins that fit the text block floor once scaled are not held, even when rounding them to
/// 0.1 mm would overflow it: the side that rounded up steps down instead.
#[test]
fn margins_that_fit_before_rounding_are_carried_not_held() {
    let anchored = [29.9, 30.1];
    for sheet_width in [100.0, 100.08] {
        let mut layout = LayoutSpec {
            margin_anchor: Some(MarginAnchor {
                inner_mm: anchored[0],
                outer_mm: anchored[1],
                page_width_mm: 100.0,
                ..LayoutSpec::default().current_margins()
            }),
            ..LayoutSpec::default()
        };
        let sheet = ImpositionSpec {
            sheet_width_mm: sheet_width,
            sheet_height_mm: 210.0,
            ..ImpositionSpec::default()
        };
        layout.fit_to_sheet(&sheet).unwrap();
        let page = layout.trim_width_mm;
        let carried = [layout.margin_inner_mm, layout.margin_outer_mm];
        let case = format!("{page} mm page: {carried:?}");
        assert_eq!(page, sheet_width / 2.0);
        assert_eq!(
            layout.margins_held_for_text(),
            Some((false, false)),
            "{case}"
        );
        assert!(
            carried[0] + carried[1] <= page - TEXT_BLOCK_MIN_MM,
            "{case}: leaves the text block floor"
        );
        for (m, a) in carried.into_iter().zip(anchored) {
            let scaled = a * page / 100.0;
            assert!((m - scaled).abs() < 0.1, "{case}: {m} carries {scaled}");
            assert!(
                ((m * 10.0).round() - m * 10.0).abs() < 1e-9,
                "{case}: 0.1 mm steps"
            );
        }
    }
}

#[test]
fn fitting_a_page_ends_on_any_stored_anchor() {
    let mut layout = LayoutSpec {
        margin_anchor: Some(MarginAnchor {
            inner_mm: -1e16,
            outer_mm: 1e16 + 250.0,
            ..LayoutSpec::default().current_margins()
        }),
        ..LayoutSpec::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let fitted = layout.fit_to_sheet(&ImpositionSpec::default());
        tx.send((fitted, layout.margin_anchor)).unwrap();
    });
    let (fitted, anchor) = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("fitting must finish");
    // A library caller gets the damaged anchor refused by name, and the layout keeps it as it was.
    let err = fitted.expect_err("a damaged anchor is refused");
    assert!(err.to_string().contains("margin_anchor"), "{err}");
    assert_eq!(anchor.map(|a| a.inner_mm), Some(-1e16));
}

/// `set_imposition` with its reset switch on, through the command the MCP tool and both Studio
/// runtimes send.
fn reset_then(session: &mut QuireSession, patch: ImpositionPatch) -> VolumeSettingsView {
    match session
        .execute(CoreCommand::SetImposition(Box::new(SetImpositionArgs {
            volume_id: 1,
            patch,
            reset_page_paper: true,
        })))
        .unwrap()
    {
        CoreOutput::VolumeSettings(settings) => *settings,
        _ => panic!("set_imposition returns the volume settings"),
    }
}

fn reset_page_paper(session: &mut QuireSession) -> VolumeSettingsView {
    reset_then(session, ImpositionPatch::default())
}

/// The history name of the newest undo step, read by undoing and redoing it.
fn last_step(session: &mut QuireSession) -> String {
    let action = session.undo().unwrap().reverted_action;
    session.redo().unwrap();
    action
}

#[test]
fn page_and_paper_reset_returns_a_new_books_sheet_and_page_in_one_undo_step() {
    let fresh = view(&new_book());
    let mut session = new_book();
    session.set_typography(1, margins(30.0)).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(120.0),
                trim_height_mm: Some(190.0),
                ..Default::default()
            },
        )
        .unwrap();
    let changed = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(279.4),
                sheet_height_mm: Some(215.9),
                format: Some(ImpositionFormat::Octavo),
                sheet_margin_mm: Some(8.0),
                creep_mm: Some(0.4),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(changed.layout.page_size, PageSizeMode::Fixed);

    let depth = session.undo_depth();
    let reset = reset_page_paper(&mut session);
    assert_eq!(session.undo_depth(), depth + 1, "one undo step");
    assert_eq!(last_step(&mut session), "reset_page_paper");
    let defaults = &reset.imposition_defaults;
    assert_eq!(*defaults, ImpositionSpec::default());
    assert_eq!(
        (
            reset.imposition.sheet_width_mm,
            reset.imposition.sheet_height_mm,
            reset.imposition.format,
            reset.imposition.sheet_margin_mm,
        ),
        (
            defaults.sheet_width_mm,
            defaults.sheet_height_mm,
            defaults.format,
            defaults.sheet_margin_mm,
        )
    );
    assert_eq!(reset.imposition.creep_mm, 0.4, "other sheet settings stay");
    assert_eq!(
        reset.layout.margin_anchor,
        Some(LayoutSpec::default().current_margins()),
        "the default margins are anchored on the default page"
    );
    assert_eq!(margins_of(&reset.layout), margins_of(&fresh.layout));
    assert_eq!(
        (reset.layout.trim_width_mm, reset.layout.trim_height_mm),
        (fresh.layout.trim_width_mm, fresh.layout.trim_height_mm)
    );
    assert_fits("reset", &reset);

    session.undo().unwrap();
    let undone = view(&session);
    assert_eq!(
        undone.imposition, changed.imposition,
        "undo restores the sheet"
    );
    assert_eq!(undone.layout, changed.layout, "undo restores the page");

    session.redo().unwrap();
    let depth = session.undo_depth();
    reset_page_paper(&mut session);
    assert_eq!(
        session.undo_depth(),
        depth,
        "a second reset changes nothing"
    );
}

#[test]
fn the_settings_name_the_smallest_page_the_margins_allow() {
    let mut session = new_book();
    let settings = session.set_typography(1, margins(25.0)).unwrap();
    assert_eq!(
        (settings.page_floor_width_mm, settings.page_floor_height_mm),
        (50.0 + TEXT_BLOCK_MIN_MM, 50.0 + TEXT_BLOCK_MIN_MM)
    );
}

#[test]
fn the_reset_switch_applies_the_patch_to_the_reset_book_in_the_same_undo_step() {
    let mut session = new_book();
    session.set_typography(1, margins(30.0)).unwrap();
    let changed = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(279.4),
                sheet_height_mm: Some(215.9),
                sheet_margin_mm: Some(8.0),
                ..Default::default()
            },
        )
        .unwrap();

    // The same result as a reset followed by the patch, but in one step.
    let mut two_steps = new_book();
    two_steps.set_typography(1, margins(30.0)).unwrap();
    two_steps
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(279.4),
                sheet_height_mm: Some(215.9),
                sheet_margin_mm: Some(8.0),
                ..Default::default()
            },
        )
        .unwrap();
    reset_page_paper(&mut two_steps);
    let expected = fold(&mut two_steps, ImpositionFormat::Quarto).unwrap();

    let depth = session.undo_depth();
    let quarto = ImpositionPatch {
        format: Some(ImpositionFormat::Quarto),
        ..Default::default()
    };
    let both = reset_then(&mut session, quarto);
    assert_eq!(session.undo_depth(), depth + 1, "one undo step");
    assert_eq!(last_step(&mut session), "reset_page_paper");
    assert_eq!(both.imposition, expected.imposition);
    assert_eq!(both.layout, expected.layout);
    assert_eq!(
        both.imposition.sheet_margin_mm,
        ImpositionSpec::default().sheet_margin_mm
    );
    assert_eq!(both.layout.page_size, PageSizeMode::FitSheet);
    assert_fits("reset then quarto", &both);

    session.undo().unwrap();
    let undone = view(&session);
    assert_eq!(
        undone.imposition, changed.imposition,
        "nothing half-applied"
    );
    assert_eq!(undone.layout, changed.layout, "nothing half-applied");
}

#[test]
fn a_refused_patch_leaves_the_book_unreset() {
    let mut session = new_book();
    let before = session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(ImpositionFormat::Octavo),
                ..Default::default()
            },
        )
        .unwrap();
    let depth = session.undo_depth();
    let refused = session.execute(CoreCommand::SetImposition(Box::new(SetImpositionArgs {
        volume_id: 1,
        patch: ImpositionPatch {
            sheet_margin_mm: Some(10_000.0),
            ..Default::default()
        },
        reset_page_paper: true,
    })));
    assert!(refused.is_err());
    assert_eq!(session.undo_depth(), depth);
    let after = view(&session);
    assert_eq!(after.imposition, before.imposition);
    assert_eq!(after.layout, before.layout);
}

#[test]
fn a_pdf_book_resets_only_its_sheet() {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("a5.pdf"), super::synthetic_pdf(16, 148.0, 210.0))
        .unwrap();
    let page = view(&session).layout;
    let changed = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(279.4),
                sheet_height_mm: Some(215.9),
                format: Some(ImpositionFormat::Quarto),
                sheet_margin_mm: Some(6.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(changed.imposition.format, ImpositionSpec::default().format);

    let depth = session.undo_depth();
    let reset = reset_page_paper(&mut session);
    assert_eq!(session.undo_depth(), depth + 1, "one undo step");
    let defaults = ImpositionSpec::default();
    assert_eq!(
        (
            reset.imposition.sheet_width_mm,
            reset.imposition.sheet_height_mm,
            reset.imposition.format,
            reset.imposition.sheet_margin_mm,
        ),
        (
            defaults.sheet_width_mm,
            defaults.sheet_height_mm,
            defaults.format,
            defaults.sheet_margin_mm,
        )
    );
    assert_eq!(reset.layout, page, "the page is the source's");
}

#[test]
fn the_settings_say_whether_a_page_and_paper_reset_would_change_anything() {
    let mut session = new_book();
    assert!(view(&session).page_paper_at_defaults, "a new book");

    fold(&mut session, ImpositionFormat::Quarto).unwrap();
    assert!(!view(&session).page_paper_at_defaults, "another fold");
    reset_page_paper(&mut session);
    assert!(view(&session).page_paper_at_defaults, "after a reset");

    session.set_typography(1, margins(30.0)).unwrap();
    assert!(!view(&session).page_paper_at_defaults, "hand margins");
    reset_page_paper(&mut session);

    let typed = TypographyPatch {
        trim_width_mm: Some(120.0),
        ..Default::default()
    };
    session.set_typography(1, typed).unwrap();
    assert!(!view(&session).page_paper_at_defaults, "a typed page");
    reset_page_paper(&mut session);

    let margin = ImpositionPatch {
        sheet_margin_mm: Some(5.0),
        ..Default::default()
    };
    session.set_imposition(1, margin).unwrap();
    assert!(!view(&session).page_paper_at_defaults, "a sheet margin");
    reset_page_paper(&mut session);
    assert!(
        view(&session).page_paper_at_defaults,
        "after the last reset"
    );

    let pdf =
        quire_core::impose::generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    let mut pdf_session = QuireSession::new();
    pdf_session.import_pdf(Some("source.pdf"), pdf).unwrap();
    assert!(
        view(&pdf_session).page_paper_at_defaults,
        "a PDF keeps its own page"
    );
}

/// What the core stores for a calibrated sheet that turned is what the Studio sends back for the
/// sheet preview: the command the browser runtime parses takes it as stored.
#[test]
fn a_calibrated_turned_sheet_previews_from_its_stored_spec() {
    let mut session = new_book();
    let calibrate = ImpositionPatch {
        print_offset_x_mm: Some(1.0),
        ..Default::default()
    };
    session.set_imposition(1, calibrate).unwrap();
    let flat = view(&session).imposition;
    let turn = ImpositionPatch {
        sheet_width_mm: Some(flat.sheet_height_mm),
        sheet_height_mm: Some(flat.sheet_width_mm),
        ..Default::default()
    };
    session.set_imposition(1, turn).unwrap();
    let stored = view(&session).imposition;
    let stored_json = serde_json::to_value(&stored).unwrap();
    assert!(
        stored_json.get("calibrated_portrait").is_some(),
        "{stored_json}"
    );
    let command: CoreCommand = serde_json::from_value(serde_json::json!({
        "preview_imposition": { "spec": stored_json, "source_volume_id": 1 }
    }))
    .unwrap();
    let CoreOutput::ImpositionPreview(preview) = session.execute(command).unwrap() else {
        panic!("preview_imposition returns a preview");
    };
    // The preview reads the field: the sheet was calibrated landscape and now prints portrait.
    assert!(
        preview
            .structured_warnings
            .iter()
            .any(|w| w.code == WarningCode::CalibrationSheetTurned),
        "{:?}",
        preview.structured_warnings
    );
}
