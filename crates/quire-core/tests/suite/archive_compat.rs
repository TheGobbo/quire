//! Books saved by earlier releases keep opening, with every setting they stored. Each fixture
//! under `tests/fixtures/archive-<version>/` is the `project.json` that release wrote, frozen.

use std::io::{Cursor, Read, Write};

use quire_core::diagnostics::WarningDetail;
use quire_core::model::{
    Block, ChapterHeadingOrnamentPosition, PageNumberPosition, QUIRE_VERSION, TextAlign,
};
use quire_core::session::QuireSession;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use crate::common::make_png;

const MANIFEST_2026_11_29: &str = include_str!("../fixtures/archive-2026.11.29/project.json");

/// Zips a frozen manifest with a stand-in image for every asset it declares, the way the
/// release that wrote it laid out the archive.
fn archive_from_manifest(manifest: &str) -> Vec<u8> {
    let value: Value = serde_json::from_str(manifest).unwrap();
    let png = make_png(2, 2);
    let mut cursor = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default();
    zip.start_file("project.json", opts).unwrap();
    zip.write_all(manifest.as_bytes()).unwrap();
    for (store, prefix) in [
        (&value["work"]["assets"], "assets"),
        (&value["custom_assets"], "custom_assets"),
    ] {
        for id in store["items"].as_object().unwrap().keys() {
            let key = id.replace('/', "%2F").replace('.', "%2E");
            zip.start_file(format!("{prefix}/{key}"), opts).unwrap();
            zip.write_all(&png).unwrap();
        }
    }
    zip.finish().unwrap();
    cursor.into_inner()
}

fn saved_manifest(session: &mut QuireSession) -> Value {
    let bytes = session.export_project_archive().unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut json = String::new();
    zip.by_name("project.json")
        .unwrap()
        .read_to_string(&mut json)
        .unwrap();
    serde_json::from_str(&json).unwrap()
}

/// Rewrites a 2026.11.29 manifest into the shape this release writes for the same settings:
/// paragraphs carry `{ content }` instead of a bare inline array, and the page number position
/// has its current name. Nothing else may differ.
fn migrate_2026_11_29(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("type") == Some(&json!("paragraph"))
                && let Some(data) = map.get_mut("data")
                && data.is_array()
            {
                *data = json!({ "content": data.take() });
            }
            if let Some(position) = map.remove("folio_position") {
                map.insert("page_number_position".into(), position);
            }
            map.values_mut().for_each(migrate_2026_11_29);
        }
        Value::Array(items) => items.iter_mut().for_each(migrate_2026_11_29),
        _ => {}
    }
}

/// Every value `old` stores is in `new` at the same path. Fields `new` adds are its defaults.
fn assert_preserved(old: &Value, new: &Value, path: &str) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for (key, value) in old {
                let child = format!("{path}.{key}");
                let Some(saved) = new.get(key) else {
                    panic!("{child} was dropped on save (stored {value})");
                };
                assert_preserved(value, saved, &child);
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            assert_eq!(old.len(), new.len(), "{path} changed length");
            for (i, (a, b)) in old.iter().zip(new).enumerate() {
                assert_preserved(a, b, &format!("{path}[{i}]"));
            }
        }
        _ => assert_eq!(old, new, "{path} changed on load"),
    }
}

#[test]
fn a_book_saved_by_2026_11_29_opens_without_warnings_and_keeps_every_setting() {
    let mut session = QuireSession::new();
    let report = session
        .load_project_archive(&archive_from_manifest(MANIFEST_2026_11_29))
        .expect("a 2026.11.29 book opens");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(
        report.structured_warnings.is_empty(),
        "{:?}",
        report.structured_warnings
    );

    let project = session.project().unwrap();
    let layout = &project.volumes[0].layout;
    assert_eq!(layout.page_number_position, PageNumberPosition::TopOuter);
    // Settings that release did not have open at their defaults.
    assert_eq!(layout.divider_ornament_asset, None);
    assert_eq!(
        layout.divider_ornament_position,
        ChapterHeadingOrnamentPosition::Below
    );
    assert_eq!(layout.divider_ornament_height_mm, 14.0);
    assert_eq!(layout.divider_ornament_opacity, 1.0);
    assert_eq!(layout.divider_ornament_gap_mm, 4.0);
    assert!(layout.divider_show_rule);
    let first = &project.work().unwrap().tree[1].children[0].blocks[0];
    assert!(
        matches!(first, Block::Paragraph { content, align: None } if content.len() == 1),
        "{first:?}"
    );

    let mut old: Value = serde_json::from_str(MANIFEST_2026_11_29).unwrap();
    migrate_2026_11_29(&mut old);
    let mut new = saved_manifest(&mut session);
    assert_eq!(
        new["version"], QUIRE_VERSION,
        "a save stamps the release that wrote it"
    );
    for manifest in [&mut old, &mut new] {
        manifest.as_object_mut().unwrap().remove("version");
    }
    assert_preserved(&old, &new, "project");
}

#[test]
fn paragraph_data_reads_both_stored_shapes_in_either_key_order() {
    let inline = json!([{ "type": "text", "data": "Because I could not stop for Death," }]);
    let cases = [
        (json!({ "type": "paragraph", "data": inline }), None),
        (json!({ "data": inline, "type": "paragraph" }), None),
        (
            json!({ "type": "paragraph", "data": { "content": inline, "align": "center" } }),
            Some(TextAlign::Center),
        ),
        (
            json!({ "data": { "align": "center", "content": inline }, "type": "paragraph" }),
            Some(TextAlign::Center),
        ),
    ];
    for (stored, expected_align) in cases {
        let block: Block = serde_json::from_str(&stored.to_string()).unwrap();
        let Block::Paragraph { content, align } = &block else {
            panic!("{stored} read as {block:?}");
        };
        assert_eq!(content.len(), 1);
        assert_eq!(*align, expected_align, "{stored}");
        let written = serde_json::to_value(&block).unwrap();
        assert!(
            written["data"].is_object(),
            "a paragraph always saves its current shape"
        );
    }
}

/// A book from a later release opens when this release can read it, with a warning that the
/// settings that release added are not kept; saving it stamps this release, never the later one.
#[test]
fn a_book_from_a_newer_release_warns_on_open_and_saves_as_this_release() {
    let next_year = format!("{}.06.01", QUIRE_VERSION[..4].parse::<u32>().unwrap() + 1);
    let mut manifest: Value = serde_json::from_str(MANIFEST_2026_11_29).unwrap();
    for (version, warns) in [
        (next_year.as_str(), true),
        (QUIRE_VERSION, false),
        ("2026.11.29", false),
    ] {
        manifest["version"] = version.into();
        let mut session = QuireSession::new();
        let report = session
            .load_project_archive(&archive_from_manifest(&manifest.to_string()))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        let newer: Vec<_> = report
            .structured_warnings
            .iter()
            .filter_map(|w| match &w.detail {
                Some(WarningDetail::ArchiveNewerVersion { found, supported }) => {
                    Some((found.clone(), supported.clone()))
                }
                _ => None,
            })
            .collect();
        let expected = if warns {
            vec![(version.to_string(), QUIRE_VERSION.to_string())]
        } else {
            Vec::new()
        };
        assert_eq!(newer, expected, "{version}");
        assert_eq!(report.warnings.len(), report.structured_warnings.len());
        assert_eq!(
            saved_manifest(&mut session)["version"],
            QUIRE_VERSION,
            "{version}"
        );
    }
}

/// Releases up to 2026.12.20 saved the original kind of a merged chapter as
/// `merged_heading_kinds`. Undo now restores kinds exactly, so the stored list opens without a
/// warning and a later save leaves it out.
#[test]
fn a_book_with_merged_heading_kinds_opens_cleanly_and_saves_without_them() {
    for version in ["2026.11.29", "2026.12.20"] {
        let mut manifest: Value = serde_json::from_str(MANIFEST_2026_11_29).unwrap();
        manifest["version"] = version.into();
        manifest["merged_heading_kinds"] = json!([[5, 0, "back_matter"], [99, 3, "chapter"]]);
        let mut session = QuireSession::new();
        let report = session
            .load_project_archive(&archive_from_manifest(&manifest.to_string()))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        assert!(
            report.warnings.is_empty(),
            "{version}: {:?}",
            report.warnings
        );
        assert!(
            report.structured_warnings.is_empty(),
            "{version}: {:?}",
            report.structured_warnings
        );
        let saved = saved_manifest(&mut session);
        assert!(saved.get("merged_heading_kinds").is_none(), "{version}");
    }
}
