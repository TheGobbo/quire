//! `reset_settings`: each book's own defaults, reset by patch field name.

use quire_core::command::{CoreCommand, CoreOutput, ResetSettingsArgs};
use quire_core::error::SessionError;
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::{ImpositionFormat, LayoutSpec, PageDirection, PageSizeMode, TextDirection};
use quire_core::session::{
    ImpositionPatch, QuireSession, SettingFields, TypographyPatch, VolumeSettingsView,
    book_defaults, resettable_settings,
};
use serde_json::json;

use crate::common;

const PLAIN: &str = "# One\n\nThe first chapter has a few sentences of plain prose.\n\n# Two\n\nThe second chapter is shorter.";
const WITH_PARTS: &str = "# Part I\n\n## One\n\nFirst body paragraph.\n\n## Two\n\nSecond body paragraph.\n\n# Part II\n\n## Three\n\nThird body paragraph.";

/// Settings that reset only together; every other setting resets alone.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "typography",
        &[
            "margin_inner_mm",
            "margin_outer_mm",
            "margin_top_mm",
            "margin_bottom_mm",
        ],
    ),
    (
        "typography",
        &["page_size", "trim_width_mm", "trim_height_mm"],
    ),
    ("imposition", &["sheet_width_mm", "sheet_height_mm"]),
    (
        "imposition",
        &[
            "print_offset_x_mm",
            "print_offset_y_mm",
            "back_offset_x_mm",
            "back_offset_y_mm",
            "printer_checked",
        ],
    ),
];

fn book(markdown: &str, language: Option<&str>) -> QuireSession {
    let mut work = MarkdownImporter.import(markdown.as_bytes()).unwrap();
    work.metadata.language = language.map(Into::into);
    common::make_session(work, false).unwrap()
}

fn pdf_book() -> QuireSession {
    let pdf = quire_core::impose::generate_calibration_sheet_pdf(&Default::default()).unwrap();
    let mut session = QuireSession::new();
    session.import_pdf(Some("source.pdf"), pdf).unwrap();
    session
}

fn view(session: &QuireSession) -> VolumeSettingsView {
    session.get_volume_settings(1).unwrap()
}

fn typography(patch: serde_json::Value) -> TypographyPatch {
    serde_json::from_value(patch).unwrap()
}

fn imposition(patch: serde_json::Value) -> ImpositionPatch {
    serde_json::from_value(patch).unwrap()
}

fn sheet(width: f64, height: f64, format: &str) -> ImpositionPatch {
    imposition(json!({ "sheet_width_mm": width, "sheet_height_mm": height, "format": format }))
}

fn reset(
    session: &mut QuireSession,
    typography: &[&str],
    imposition: &[&str],
) -> Result<VolumeSettingsView, SessionError> {
    let names = |fields: &[&str]| fields.iter().map(|f| (*f).to_string()).collect();
    match session.execute(CoreCommand::ResetSettings(ResetSettingsArgs {
        volume_id: 1,
        typography: names(typography),
        imposition: names(imposition),
        expected_state_version: None,
    }))? {
        CoreOutput::VolumeSettings(settings) => Ok(*settings),
        _ => panic!("reset_settings returns the volume settings"),
    }
}

/// Moves every setting a fixture allows off its default. A PDF takes no typography.
fn scramble(session: &mut QuireSession) {
    if session_is_epub(session) {
        let fleuron = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><path d="M0 5 H20"/></svg>"#;
        session
            .add_custom_asset("fleuron", "image/svg+xml", fleuron.to_vec())
            .unwrap();
        session
            .set_typography(
                1,
                serde_json::from_str::<TypographyPatch>(
                    r##"{
                    "margin_inner_mm": 21, "margin_outer_mm": 17, "margin_top_mm": 19,
                    "margin_bottom_mm": 23, "font_size_pt": 12.5, "leading_pt": 16,
                    "indent_em": 1.5, "language": "fr", "text_direction": "rtl",
                    "chapter_start": "same_page", "chapter_break_space_mm": 20,
                    "chapter_top_space_mm": 40, "chapter_heading_style": "left",
                    "chapter_title_size_pt": 20, "chapter_title_case": "uppercase",
                    "chapter_title_tracking_em": 0.1, "accent_color": "#8B2626",
                    "accent_targets": { "running_head": true }, "chapter_label_mode": "roman",
                    "chapter_label_text": "Book", "opening_lead_in": "words",
                    "opening_lead_in_words": 4, "opening_lead_in_style": "uppercase",
                    "chapter_ornament_gap_mm": 5, "chapter_after_space_mm": 9,
                    "chapter_heading_ornament_asset": "fleuron",
                    "chapter_heading_ornament_position": "above",
                    "chapter_heading_ornament_height_mm": 12,
                    "chapter_heading_ornament_opacity": 0.5, "include_title_page": false,
                    "justify": false, "hyphenate": false, "widow_orphan_control": false,
                    "running_headers": false, "page_number_position": "top_outer",
                    "running_head_size_pt": 10, "running_head_case": "uppercase",
                    "running_head_italic": false, "running_head_tracking_em": 0.1,
                    "running_head_recto": "book",
                    "toc": { "enabled": true, "title": "Index", "style": "compact", "depth": 3 },
                    "scene_break_glyph": "~", "scene_break_asset": "fleuron",
                    "scene_break_height_mm": 9,
                    "title_page_ornament": { "asset": "fleuron", "show_rule": true },
                    "divider_ornament": {
                        "asset": "fleuron", "position": "above", "height_mm": 20,
                        "opacity": 0.5, "gap_mm": 9, "show_rule": false
                    },
                    "end_page_ornament": { "position": "behind", "gap_mm": 4 },
                    "include_end_page": true,
                    "drop_cap": { "mode": "typographic", "lines": 3, "gap_mm": 1 }
                }"##,
                )
                .unwrap(),
            )
            .unwrap();
    }
    session
        .set_imposition(
            1,
            serde_json::from_str::<ImpositionPatch>(
                r#"{
                "sheets_per_signature": 2, "balance_signatures": false,
                "uniform_signatures": true, "custom_signatures": [1, 2], "flip_edge": "short_edge",
                "duplex_mode": "manual_duplex", "reverse_manual_backs": false, "creep_mm": 0.4,
                "creep_mode": "auto", "print_offset_x_mm": 1.5, "back_offset_y_mm": -0.5,
                "printer_checked": true, "sheet_margin_mm": 3, "scaling_mode": "fit",
                "page_positioning": "centered", "fold_marks": true, "trim_marks": true,
                "collation_marks": false, "spine_bounds_marks": true, "mark_tone": "dark_gray",
                "mark_line_style": "dashed",
                "sewing_marks": { "mode": "all_folios", "stations": 3, "style": "tick" },
                "page_direction": "rtl", "blank_placement": "split", "front_flyleaves": 1,
                "back_flyleaves": 2, "page_range": "1-", "source_rotation": "cw90",
                "paper_caliper_mm": 0.2
            }"#,
            )
            .unwrap(),
        )
        .unwrap();
}

fn session_is_epub(session: &QuireSession) -> bool {
    !session.project().unwrap().is_pdf()
}

/// The fixtures every invariant runs on: each a different source or page and paper.
fn fixtures() -> Vec<(&'static str, QuireSession)> {
    let mut a3_quarto = book(PLAIN, None);
    a3_quarto
        .set_imposition(1, sheet(420.0, 297.0, "quarto"))
        .unwrap();
    let mut a3_octavo = book(PLAIN, None);
    a3_octavo
        .set_imposition(1, sheet(420.0, 297.0, "octavo"))
        .unwrap();
    let mut fixed = book(PLAIN, None);
    fixed
        .set_typography(
            1,
            typography(json!({ "trim_width_mm": 120, "trim_height_mm": 190 })),
        )
        .unwrap();
    let mut held = book(PLAIN, None);
    held.set_typography(
        1,
        typography(json!({
            "margin_inner_mm": 62, "margin_outer_mm": 62, "margin_top_mm": 62,
            "margin_bottom_mm": 62,
        })),
    )
    .unwrap();
    // Quarto turns the sheet to keep the page upright, which leaves too little width.
    held.set_imposition(1, imposition(json!({ "format": "quarto" })))
        .unwrap();
    assert!(view(&held).margins_held.is_some(), "held fixture");
    let mut calibrated = book(PLAIN, None);
    calibrated
        .set_imposition(
            1,
            imposition(json!({
                "print_offset_x_mm": 1.5, "print_offset_y_mm": -1, "back_offset_x_mm": 0.5,
                "printer_checked": true,
            })),
        )
        .unwrap();
    vec![
        ("epub", book(PLAIN, None)),
        ("pdf", pdf_book()),
        ("rtl", book(PLAIN, Some("he"))),
        ("parts", book(WITH_PARTS, None)),
        ("a3 quarto", a3_quarto),
        ("a3 octavo", a3_octavo),
        ("fixed page", fixed),
        ("held margins", held),
        ("calibrated", calibrated),
    ]
}

/// Each setting `reset_settings` takes, as the smallest set it resets: a group or one field.
fn reset_units(fields: &SettingFields) -> Vec<(Vec<&str>, Vec<&str>)> {
    let mut units = Vec::new();
    for (side, names) in [
        ("typography", &fields.typography),
        ("imposition", &fields.imposition),
    ] {
        for name in names {
            let group = GROUPS
                .iter()
                .find(|(s, g)| *s == side && g.contains(&name.as_str()))
                .map(|(_, g)| g.to_vec());
            if group.as_ref().is_some_and(|g| g[0] != name.as_str()) {
                continue;
            }
            let unit = group.unwrap_or_else(|| vec![name.as_str()]);
            units.push(if side == "typography" {
                (unit, Vec::new())
            } else {
                (Vec::new(), unit)
            });
        }
    }
    units
}

#[test]
fn a_new_book_has_every_setting_at_its_default() {
    for (name, session) in fixtures().into_iter().take(4) {
        assert_eq!(
            view(&session).non_default,
            SettingFields::default(),
            "{name}"
        );
    }
}

#[test]
fn every_reset_leaves_its_fields_at_their_default_and_undoes_in_one_step() {
    let all = resettable_settings();
    for (name, mut session) in fixtures() {
        scramble(&mut session);
        let is_pdf = !session_is_epub(&session);
        let scrambled = view(&session);
        for (typography, imposition) in reset_units(&all) {
            if is_pdf && !typography.is_empty() {
                continue;
            }
            let case = format!("{name}: {typography:?} {imposition:?}");
            let depth = session.undo_depth();
            let was_off = typography
                .iter()
                .any(|f| scrambled.non_default.typography.iter().any(|n| n == f))
                || imposition
                    .iter()
                    .any(|f| scrambled.non_default.imposition.iter().any(|n| n == f));
            let after = reset(&mut session, &typography, &imposition)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            for f in &typography {
                assert!(
                    !after.non_default.typography.iter().any(|n| n == f),
                    "{case}: {f} still off its default in {:?}",
                    after.non_default
                );
            }
            for f in &imposition {
                assert!(
                    !after.non_default.imposition.iter().any(|n| n == f),
                    "{case}: {f} still off its default in {:?}",
                    after.non_default
                );
            }
            if was_off {
                assert_eq!(session.undo_depth(), depth + 1, "{case}: one undo step");
                session.undo().unwrap();
                let undone = view(&session);
                assert_eq!(
                    undone.layout, scrambled.layout,
                    "{case}: undo restores the page"
                );
                assert_eq!(undone.imposition, scrambled.imposition, "{case}: undo");
                assert_eq!(undone.toc, scrambled.toc, "{case}: undo");
                assert_eq!(undone.non_default, scrambled.non_default, "{case}: undo");
            } else {
                assert_eq!(session.undo_depth(), depth, "{case}: nothing to reset");
            }
        }
    }
}

#[test]
fn a_reset_of_settings_already_at_their_default_changes_nothing() {
    let all = resettable_settings();
    for (name, mut session) in fixtures() {
        let is_pdf = !session_is_epub(&session);
        let before = view(&session);
        let typography: Vec<&str> = if is_pdf {
            Vec::new()
        } else {
            all.typography
                .iter()
                .map(String::as_str)
                .filter(|f| !before.non_default.typography.iter().any(|n| n == f))
                .collect()
        };
        // A whole group stays out when one of its fields is off.
        let typography: Vec<&str> = typography
            .into_iter()
            .filter(|f| {
                GROUPS.iter().all(|(_, g)| {
                    !g.contains(f) || g.iter().all(|m| typography_is_default(&before, m))
                })
            })
            .collect();
        let imposition: Vec<&str> = all
            .imposition
            .iter()
            .map(String::as_str)
            .filter(|f| !before.non_default.imposition.iter().any(|n| n == f))
            .collect();
        let depth = session.undo_depth();
        let after =
            reset(&mut session, &typography, &imposition).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(after.state_version, before.state_version, "{name}");
        assert_eq!(session.undo_depth(), depth, "{name}");
        assert_eq!(after.layout, before.layout, "{name}");
        assert_eq!(after.imposition, before.imposition, "{name}");
    }
}

fn typography_is_default(view: &VolumeSettingsView, field: &str) -> bool {
    !view.non_default.typography.iter().any(|n| n == field)
}

#[test]
fn every_resettable_field_has_a_default_and_the_rest_have_none() {
    let mut session = book(PLAIN, None);
    scramble(&mut session);
    let (typography, imposition) = {
        let project = session.project().unwrap();
        book_defaults(project, project.volume(1).unwrap())
    };
    let set = |value: serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, v)| !v.is_null() && **v != json!({}))
            .map(|(k, _)| k.clone())
            .collect();
        keys.sort();
        keys
    };
    let all = resettable_settings();
    // Fields whose default is "none set" serialize as null, like a field left out.
    let typography_listed = set(serde_json::to_value(&typography).unwrap());
    for key in &typography_listed {
        assert!(
            all.typography.contains(key),
            "{key} has a default but no reset"
        );
    }
    let imposition_listed = set(serde_json::to_value(&imposition).unwrap());
    let mut all_imposition = all.imposition.clone();
    all_imposition.retain(|k| k != "custom_signatures" && k != "page_range");
    all_imposition.sort();
    assert_eq!(imposition_listed, all_imposition);
    for kept in [
        "title",
        "subtitle",
        "author_line",
        "added_pages",
        "page_direction",
    ] {
        assert!(
            !all.typography.iter().any(|k| k == kept),
            "{kept} never resets"
        );
    }
}

#[test]
fn an_rtl_book_resets_to_right_to_left() {
    let mut session = book(PLAIN, Some("he"));
    let fresh = view(&session);
    assert_eq!(fresh.layout.text_direction, TextDirection::Rtl);
    assert_eq!(fresh.imposition.page_direction, PageDirection::Rtl);
    session
        .set_typography(1, typography(json!({ "text_direction": "ltr" })))
        .unwrap();
    session
        .set_imposition(1, imposition(json!({ "page_direction": "ltr" })))
        .unwrap();
    let ltr = view(&session);
    assert_eq!(ltr.layout.page_direction, PageDirection::Ltr);
    assert_eq!(ltr.non_default.typography, ["text_direction"]);
    assert_eq!(ltr.non_default.imposition, ["page_direction"]);

    let back = reset(&mut session, &["text_direction"], &["page_direction"]).unwrap();
    assert_eq!(back.layout.text_direction, TextDirection::Rtl);
    assert_eq!(
        back.layout.page_direction,
        PageDirection::Rtl,
        "binding follows"
    );
    assert_eq!(back.imposition.page_direction, PageDirection::Rtl);
    assert_eq!(back.non_default, SettingFields::default());
}

#[test]
fn a_book_with_parts_lists_chapters_under_its_parts_by_default() {
    let mut session = book(WITH_PARTS, None);
    assert_eq!(view(&session).toc.depth, 2, "a new book");
    session
        .set_typography(
            1,
            typography(json!({ "toc": { "enabled": true, "depth": 1 } })),
        )
        .unwrap();
    let back = reset(&mut session, &["toc"], &[]).unwrap();
    assert_eq!(back.toc.depth, 2);
    assert!(!back.toc.enabled);
    assert_eq!(
        view(&book(PLAIN, None)).toc.depth,
        1,
        "a book without parts"
    );
}

#[test]
fn resetting_margins_on_a3_quarto_keeps_the_paper_and_gives_the_default_share() {
    let mut session = book(PLAIN, None);
    session
        .set_imposition(1, sheet(420.0, 297.0, "quarto"))
        .unwrap();
    let quarto = view(&session);
    session
        .set_typography(
            1,
            typography(json!({
                "margin_inner_mm": 30, "margin_outer_mm": 12, "margin_top_mm": 9,
                "margin_bottom_mm": 40,
            })),
        )
        .unwrap();
    let custom = view(&session);
    assert!(
        custom
            .non_default
            .typography
            .contains(&"margin_top_mm".to_string())
    );

    let after = reset(
        &mut session,
        &[
            "margin_inner_mm",
            "margin_outer_mm",
            "margin_top_mm",
            "margin_bottom_mm",
        ],
        &[],
    )
    .unwrap();
    assert_eq!(after.imposition, quarto.imposition, "paper and fold stay");
    assert_eq!(after.layout.page_size, PageSizeMode::FitSheet);
    assert_eq!(
        (after.layout.trim_width_mm, after.layout.trim_height_mm),
        (quarto.layout.trim_width_mm, quarto.layout.trim_height_mm),
        "the page stays"
    );
    assert_eq!(
        [
            after.layout.margin_inner_mm,
            after.layout.margin_outer_mm,
            after.layout.margin_top_mm,
            after.layout.margin_bottom_mm,
        ],
        [
            quarto.layout.margin_inner_mm,
            quarto.layout.margin_outer_mm,
            quarto.layout.margin_top_mm,
            quarto.layout.margin_bottom_mm,
        ],
        "the margins an untouched A3 Quarto book has"
    );
    assert_eq!(
        after.layout.margin_anchor,
        Some(LayoutSpec::default().current_margins())
    );
    assert_eq!(after.non_default, quarto.non_default);
    assert!(after.non_default.typography.is_empty());
}

#[test]
fn a_mixed_reset_is_one_undo_step() {
    let mut session = book(PLAIN, None);
    scramble(&mut session);
    session
        .set_imposition(1, sheet(420.0, 297.0, "octavo"))
        .unwrap();
    let before = view(&session);
    let depth = session.undo_depth();
    let after = reset(
        &mut session,
        &[
            "font_size_pt",
            "toc",
            "page_size",
            "trim_width_mm",
            "trim_height_mm",
        ],
        &[
            "format",
            "sheet_width_mm",
            "sheet_height_mm",
            "creep_mode",
            "sewing_marks",
        ],
    )
    .unwrap();
    assert_eq!(after.imposition.format, ImpositionFormat::Folio);
    assert_eq!(session.undo_depth(), depth + 1);
    session.undo().unwrap();
    let undone = view(&session);
    assert_eq!(undone.layout, before.layout);
    assert_eq!(undone.imposition, before.imposition);
    assert_eq!(undone.toc, before.toc);
    assert_eq!(undone.paper_caliper_mm, before.paper_caliper_mm);
}

#[test]
fn a_sheet_reset_leaves_the_printer_check_alone_and_a_printer_reset_clears_it() {
    let mut session = book(PLAIN, None);
    session
        .set_imposition(
            1,
            imposition(json!({
                "print_offset_x_mm": 1.5, "back_offset_y_mm": 0.5, "printer_checked": true,
                "format": "quarto", "sheet_margin_mm": 4,
            })),
        )
        .unwrap();
    let layout_section = [
        "sheet_width_mm",
        "sheet_height_mm",
        "format",
        "page_direction",
        "sheet_margin_mm",
        "scaling_mode",
        "page_positioning",
        "source_rotation",
    ];
    let sheet_reset = reset(&mut session, &[], &layout_section).unwrap();
    assert_eq!(sheet_reset.imposition.format, ImpositionFormat::Folio);
    assert_eq!(sheet_reset.imposition.print_offset_x_mm, 1.5);
    assert!(sheet_reset.imposition.printer_checked);
    assert!(sheet_reset.imposition.calibrated_portrait.is_some());

    let printer = reset(
        &mut session,
        &[],
        &[
            "print_offset_x_mm",
            "print_offset_y_mm",
            "back_offset_x_mm",
            "back_offset_y_mm",
            "printer_checked",
        ],
    )
    .unwrap();
    assert!(!printer.imposition.is_calibrated());
    assert!(!printer.imposition.printer_checked);
    assert_eq!(printer.imposition.calibrated_portrait, None);
    assert!(printer.non_default.imposition.is_empty());
}

#[test]
fn a_reset_refuses_unknown_unresettable_partial_and_pdf_typography_fields() {
    let mut session = book(PLAIN, None);
    scramble(&mut session);
    let version = view(&session).state_version;
    let refused = |result: Result<VolumeSettingsView, SessionError>, case: &str| match result {
        Err(SessionError::InvalidInput(message)) => message,
        other => panic!("{case}: expected InvalidInput, got {other:?}"),
    };
    let message = refused(reset(&mut session, &["no_such_field"], &[]), "unknown");
    assert!(
        message.contains("font_size_pt"),
        "names the fields: {message}"
    );
    refused(reset(&mut session, &["title"], &[]), "title");
    refused(
        reset(&mut session, &["page_direction"], &[]),
        "typography alias",
    );
    refused(reset(&mut session, &["margin_inner_mm"], &[]), "one margin");
    refused(
        reset(&mut session, &["page_size"], &[]),
        "page without trim",
    );
    refused(reset(&mut session, &[], &["sheet_width_mm"]), "width alone");
    refused(
        reset(&mut session, &[], &["printer_checked"]),
        "printer alone",
    );
    assert_eq!(view(&session).state_version, version, "nothing applied");

    // A PDF refuses a typography reset with the code every other typography change gives it.
    let mut pdf = pdf_book();
    let result = reset(&mut pdf, &["font_size_pt"], &[]);
    assert!(
        matches!(result, Err(SessionError::UnsupportedForPdf(_))),
        "pdf typography: {result:?}"
    );
    let set = pdf.set_typography(1, Default::default());
    assert_eq!(
        set.err().map(|e| e.code()),
        result.err().map(|e| e.code()),
        "reset and set refuse a PDF alike"
    );
}

/// Studio reads the gap between two versions to tell whether another write came between them.
#[test]
fn an_accepted_settings_write_counts_as_one_version_and_an_unchanged_one_as_none() {
    for (name, mut session) in fixtures() {
        let check = |session: &mut QuireSession, what: &str, advance: u64| {
            let before = view(session).state_version;
            let after = match what {
                "paper" => {
                    session.set_imposition(1, imposition(json!({ "paper_caliper_mm": 0.21 })))
                }
                // A Fit page follows the sheet, so this one can typeset the book again.
                "sheet" => session.set_imposition(1, sheet(330.0, 483.0, "folio")),
                "body" => session.set_typography(1, typography(json!({ "font_size_pt": 9.5 }))),
                _ => reset(session, &[], &["paper_caliper_mm"]),
            }
            .unwrap_or_else(|e| panic!("{name}: {what}: {e}"));
            assert_eq!(after.state_version, before + advance, "{name}: {what}");
            assert_eq!(view(session).state_version, after.state_version);
        };
        let typeset = session_is_epub(&session);
        for what in ["paper", "sheet", "body", "reset"] {
            if what == "body" && !typeset {
                continue;
            }
            for advance in [1, 0] {
                check(&mut session, what, advance);
            }
        }
    }
}

#[test]
fn a_stale_version_refuses_the_reset() {
    let mut session = book(PLAIN, None);
    scramble(&mut session);
    let version = view(&session).state_version;
    let result = session.execute(CoreCommand::ResetSettings(ResetSettingsArgs {
        volume_id: 1,
        typography: vec!["font_size_pt".into()],
        imposition: Vec::new(),
        expected_state_version: Some(version - 1),
    }));
    assert!(matches!(result, Err(SessionError::StalePreview { .. })));
    assert_eq!(view(&session).state_version, version);
}

#[test]
fn a_page_range_the_typeset_book_outgrew_never_blocks_a_reset() {
    let work = MarkdownImporter.import(PLAIN.as_bytes()).unwrap();
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    session
        .set_imposition(
            1,
            imposition(json!({ "page_range": "1-400", "fold_marks": true })),
        )
        .unwrap();
    session
        .set_typography(1, typography(json!({ "chapter_start": "next_page" })))
        .unwrap();
    let pages = session.compile_and_inspect(1).unwrap().total_pages;
    assert!(pages < 400, "the range now names pages the book lacks");

    // Neither reset names the range, so neither checks it against the typeset pages.
    let after = reset(&mut session, &["chapter_start"], &[]).unwrap();
    assert_eq!(
        after.layout.chapter_start,
        LayoutSpec::default().chapter_start
    );
    let after = reset(&mut session, &[], &["fold_marks"]).unwrap();
    assert!(!after.imposition.fold_marks);
    assert_eq!(after.imposition.page_range.as_deref(), Some("1-400"));
    assert_eq!(after.non_default.imposition, ["page_range"]);

    // A reset of the range itself clears it.
    let after = reset(&mut session, &[], &["page_range"]).unwrap();
    assert_eq!(after.imposition.page_range, None);
    assert!(after.non_default.imposition.is_empty());
}

#[test]
fn a_blank_contents_title_is_the_default_title() {
    let mut session = book(PLAIN, None);
    for blank in ["", "   ", " Contents "] {
        let settings = session
            .set_typography(1, typography(json!({ "toc": { "title": blank } })))
            .unwrap();
        assert!(
            settings.non_default.typography.is_empty(),
            "{blank:?} prints the default heading"
        );
    }
    let settings = session
        .set_typography(1, typography(json!({ "toc": { "title": "Index" } })))
        .unwrap();
    assert_eq!(settings.non_default.typography, ["toc"]);
}
