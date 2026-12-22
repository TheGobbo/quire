use std::fmt::Debug;

use quire_core::command::SetSessionLimitsArgs;
use quire_core::error::{ErrorCode, ErrorReason, RoomShortfall, StructuredError};
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::ImageSpecPatch;
use quire_core::model::bounds::BOUNDS;
use quire_core::session::{
    ChapterOverridePatch, ImpositionPatch, QuireSession, TypographyPatch, VolumeSettingsView,
    resettable_settings,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::common;

fn new_book() -> QuireSession {
    let work = MarkdownImporter
        .import(b"# One\n\nA short chapter.\n\n# Two\n\nAnother one.")
        .unwrap();
    common::make_session(work, false).unwrap()
}

fn typography(
    session: &mut QuireSession,
    patch: Value,
) -> Option<Result<(), Box<StructuredError>>> {
    let patch: TypographyPatch = serde_json::from_value(patch).ok()?;
    Some(settled(session.set_typography(1, patch)))
}

fn imposition(
    session: &mut QuireSession,
    patch: Value,
) -> Option<Result<(), Box<StructuredError>>> {
    let patch: ImpositionPatch = serde_json::from_value(patch).ok()?;
    Some(settled(session.set_imposition(1, patch)))
}

fn settled(
    res: Result<VolumeSettingsView, quire_core::error::SessionError>,
) -> Result<(), Box<StructuredError>> {
    res.map(drop).map_err(|err| Box::new(err.to_structured()))
}

/// A patch means the same after a trip through JSON: what it leaves out stays out, and what it
/// clears with `null` is still cleared.
#[test]
fn a_patch_sent_as_json_never_clears_a_setting_it_leaves_out() {
    fn resent<P: Serialize + DeserializeOwned + Debug>(patch: Value) {
        let built: P = serde_json::from_value(patch.clone()).unwrap();
        let sent = serde_json::to_value(&built).unwrap();
        let received: P = serde_json::from_value(sent).unwrap();
        assert_eq!(format!("{received:?}"), format!("{built:?}"), "{patch}");
    }
    let fields = resettable_settings();
    for field in &fields.typography {
        resent::<TypographyPatch>(json!({ field: null }));
    }
    for field in &fields.imposition {
        resent::<ImpositionPatch>(json!({ field: null }));
    }
    for field in ["title", "subtitle", "author_line"] {
        resent::<TypographyPatch>(json!({ field: null }));
    }
    for field in ["caption_override", "occurrence_caption_overrides"] {
        resent::<ImageSpecPatch>(json!({ field: null }));
    }
    resent::<ChapterOverridePatch>(json!({ "drop_cap_asset": null }));
    resent::<SetSessionLimitsArgs>(json!({ "max_compile_pages": null }));
    // Each field above is left out here, by all of the patches.
    resent::<TypographyPatch>(json!({}));
    resent::<ImpositionPatch>(json!({}));
    resent::<ImageSpecPatch>(json!({}));
    resent::<ChapterOverridePatch>(json!({}));
    resent::<SetSessionLimitsArgs>(json!({}));
}

/// The refusal is typed and points at `field` through its range or its room, never only through
/// English text.
fn assert_names(case: &str, field: &str, res: Option<Result<(), Box<StructuredError>>>) {
    let Some(res) = res else {
        panic!("{case}: the patch must parse");
    };
    let err = res.expect_err(case);
    assert_eq!(err.code, ErrorCode::InvalidInput, "{case}: {err:?}");
    assert_eq!(err.reason, Some(ErrorReason::InvalidSettings), "{case}");
    let named = err.range.as_ref().is_some_and(|r| r.field == field)
        || err
            .room
            .as_ref()
            .is_some_and(|room| room.fields().iter().any(|f| f == field));
    assert!(named, "{case}: refusal must name {field}: {err:?}");
}

/// Patch JSON that sets one bounded setting, keyed by its `ContractBounds` name.
fn patch_for(field: &str, value: f64) -> Value {
    match field.strip_prefix("sewing_") {
        Some("stations") => json!({ "sewing_marks": { "stations": value } }),
        Some(nested @ ("margin_mm" | "tape_width_mm")) => {
            json!({ "sewing_marks": { nested: value } })
        }
        _ => json!({ field: value }),
    }
}

fn refused_field(field: &str) -> String {
    field
        .strip_prefix("sewing_")
        .map_or_else(|| field.into(), |nested| format!("sewing_marks.{nested}"))
}

#[test]
fn every_numeric_setting_past_its_bounds_is_refused_by_name() {
    let bounds = serde_json::to_value(BOUNDS).unwrap();
    let mut checked = 0;
    for (group, apply) in [
        (
            "layout",
            typography as fn(&mut QuireSession, Value) -> Option<Result<(), Box<StructuredError>>>,
        ),
        ("imposition", imposition),
    ] {
        for (field, bound) in bounds[group].as_object().unwrap() {
            let (Some(min), Some(max)) = (
                bound.get("min").and_then(Value::as_f64),
                bound.get("max").and_then(Value::as_f64),
            ) else {
                continue;
            };
            for value in [min - 1.0, max + 1.0] {
                let mut session = new_book();
                let version = session.state_version();
                // A field the patch does not offer, or a negative count, does not parse.
                let Some(res) = apply(&mut session, patch_for(field, value)) else {
                    continue;
                };
                assert_names(
                    &format!("{group}.{field} = {value}"),
                    &refused_field(field),
                    Some(res),
                );
                assert_eq!(session.state_version(), version, "{field}: nothing applied");
                checked += 1;
            }
        }
    }
    assert!(checked >= 40, "only {checked} refusals checked");
}

#[test]
fn a_fit_page_below_the_smallest_page_names_every_setting_of_the_sheet_room() {
    let sextodecimo = json!({ "format": "sextodecimo", "sheet_margin_mm": 3.0 });
    let narrow = json!({ "sheet_width_mm": 100.0, "sheet_height_mm": 297.0, "format": "octavo" });
    let short =
        json!({ "sheet_width_mm": 297.0, "sheet_height_mm": 100.0, "format": "sextodecimo" });
    for (field, patch) in [
        ("format", &sextodecimo),
        ("sheet_margin_mm", &sextodecimo),
        ("sheet_width_mm", &narrow),
        ("sheet_height_mm", &short),
    ] {
        let mut session = new_book();
        assert_names(field, field, imposition(&mut session, patch.clone()));
    }
}

#[test]
fn margins_and_sheet_margins_without_room_name_every_setting_of_that_room() {
    let page = new_book().get_volume_settings(1).unwrap().layout;
    let cases = [
        (
            "margin_inner_mm",
            json!({ "margin_inner_mm": page.trim_width_mm - 30.0 }),
        ),
        (
            "margin_outer_mm",
            json!({ "margin_outer_mm": page.trim_width_mm - 30.0 }),
        ),
        (
            "margin_top_mm",
            json!({ "margin_top_mm": page.trim_height_mm - 30.0 }),
        ),
        (
            "margin_bottom_mm",
            json!({ "margin_bottom_mm": page.trim_height_mm - 30.0 }),
        ),
        ("trim_width_mm", json!({ "trim_width_mm": 50.0 })),
        ("trim_height_mm", json!({ "trim_height_mm": 50.0 })),
    ];
    for (field, patch) in cases {
        let mut session = new_book();
        assert_names(field, field, typography(&mut session, patch));
    }
    let mut session = new_book();
    assert_names(
        "sheet margin on a small sextodecimo",
        "sheet_margin_mm",
        imposition(
            &mut session,
            json!({
                "sheet_width_mm": 100.0,
                "sheet_height_mm": 100.0,
                "format": "sextodecimo",
                "sheet_margin_mm": 30.0,
            }),
        ),
    );
}

#[test]
fn a_sheet_margin_without_room_names_the_fold_and_sheet_that_make_the_cell() {
    let mut session = new_book();
    // A typed page, so the sheet margin is refused for the cell and not for a Fit page.
    typography(
        &mut session,
        json!({ "trim_width_mm": 100.0, "trim_height_mm": 150.0 }),
    )
    .unwrap()
    .unwrap();
    let err = imposition(
        &mut session,
        json!({
            "sheet_width_mm": 100.0,
            "sheet_height_mm": 100.0,
            "format": "sextodecimo",
            "sheet_margin_mm": 30.0,
        }),
    )
    .unwrap()
    .unwrap_err();
    let Some(RoomShortfall::SheetMargin { fields, .. }) = &err.room else {
        panic!("expected a sheet margin refusal: {err:?}");
    };
    let mut fields = fields.clone();
    fields.sort();
    assert_eq!(
        fields,
        [
            "format",
            "sheet_height_mm",
            "sheet_margin_mm",
            "sheet_width_mm"
        ]
    );
}
