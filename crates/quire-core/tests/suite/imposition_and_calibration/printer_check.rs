use quire_core::command::{
    CoreCommand, CoreOutput, ExportTestPrintArgs, GenerateCalibrationSheetArgs, ImposePdfArgs,
};
use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::session::{ImpositionPatch, QuireSession};
use serde_json::{Value, json};
use std::io::{Cursor, Read, Write};

use super::{DuplexMode, synthetic_pdf};
use crate::common;

const DUPLEX_MODES: [DuplexMode; 4] = [
    DuplexMode::Duplex,
    DuplexMode::ManualDuplex,
    DuplexMode::FrontsOnly,
    DuplexMode::BacksOnly,
];

fn pdf_book() -> QuireSession {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("pamphlet.pdf"), synthetic_pdf(24, 148.0, 210.0))
        .expect("import pdf");
    session
}

fn checked(session: &QuireSession) -> bool {
    session
        .get_volume_settings(1)
        .unwrap()
        .imposition
        .printer_checked
}

fn patch(session: &mut QuireSession, patch: ImpositionPatch) {
    session.set_imposition(1, patch).expect("set_imposition");
}

/// How often the printer check warning appears. Read through the wire name so the test also pins
/// the code agents and the Studio see.
fn printer_warnings(warnings: &[StructuredWarning]) -> usize {
    warnings
        .iter()
        .filter(|w| serde_json::to_value(w).unwrap()["code"] == "printer_not_checked")
        .count()
}

/// Every printed delivery of the whole sheets: the book settings, the sheets PDF, one signature,
/// the signatures ZIP, and both through the command an MCP agent calls.
fn delivery_counts(session: &mut QuireSession) -> Vec<(&'static str, usize)> {
    let settings = session.get_volume_settings(1).unwrap().structured_warnings;
    let whole = session.impose_volume(1).unwrap().structured_warnings;
    let one = session
        .impose_volume_signature(1, Some(2))
        .unwrap()
        .structured_warnings;
    let mut impose = |signature_index, all_signatures_zip| match session
        .execute(CoreCommand::ImposePdf(ImposePdfArgs {
            volume_id: 1,
            signature_index,
            all_signatures_zip,
        }))
        .unwrap()
    {
        CoreOutput::ImposedPdf(imposed) => imposed.structured_warnings,
        CoreOutput::ImposedSignaturesZip {
            structured_warnings,
            ..
        } => structured_warnings,
        _ => unreachable!(),
    };
    let command_whole = impose(None, false);
    let command_one = impose(Some(1), false);
    let command_zip = impose(None, true);
    [
        ("settings", settings),
        ("whole sheets", whole),
        ("one signature", one),
        ("command whole sheets", command_whole),
        ("command one signature", command_one),
        ("command zip", command_zip),
    ]
    .into_iter()
    .map(|(name, warnings)| (name, printer_warnings(&warnings)))
    .collect()
}

#[test]
fn offsets_alone_never_mark_the_printer_checked_and_only_an_explicit_patch_does() {
    let mut session = pdf_book();
    assert!(!checked(&session), "a new book starts unchecked");

    patch(
        &mut session,
        ImpositionPatch {
            print_offset_x_mm: Some(1.0),
            print_offset_y_mm: Some(-0.5),
            back_offset_x_mm: Some(0.25),
            back_offset_y_mm: Some(0.75),
            ..Default::default()
        },
    );
    assert!(!checked(&session), "offsets alone");

    patch(
        &mut session,
        ImpositionPatch {
            printer_checked: Some(true),
            ..Default::default()
        },
    );
    assert!(checked(&session));

    patch(
        &mut session,
        ImpositionPatch {
            print_offset_x_mm: Some(0.0),
            ..Default::default()
        },
    );
    assert!(checked(&session), "a later offset leaves the check alone");

    // The Impose Options reset sends every default, the unchecked printer included.
    patch(
        &mut session,
        ImpositionPatch {
            print_offset_x_mm: Some(0.0),
            print_offset_y_mm: Some(0.0),
            back_offset_x_mm: Some(0.0),
            back_offset_y_mm: Some(0.0),
            printer_checked: Some(false),
            ..Default::default()
        },
    );
    assert!(!checked(&session), "reset");
}

/// Rewrites every volume's imposition in an archive's `project.json`, the way an older release
/// or another tool would have written it.
fn with_imposition(archive: &[u8], edit: impl Fn(&mut serde_json::Map<String, Value>)) -> Vec<u8> {
    let mut src = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "project.json" {
            let mut manifest: Value = serde_json::from_slice(&bytes).unwrap();
            for volume in manifest["volumes"].as_array_mut().unwrap() {
                edit(volume["imposition"].as_object_mut().unwrap());
            }
            bytes = serde_json::to_vec(&manifest).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn an_archive_keeps_its_saved_printer_check_and_an_older_one_counts_any_offset() {
    let work = MarkdownImporter.import(b"# One\n\nText.").unwrap();
    let mut session = common::make_session(work, false).unwrap();
    let saved = session.export_project_archive().unwrap();
    let load = |session: &mut QuireSession, edit: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        session
            .load_project_archive(&with_imposition(&saved, edit))
            .unwrap();
        checked(session)
    };
    const OFFSETS: [&str; 4] = [
        "print_offset_x_mm",
        "print_offset_y_mm",
        "back_offset_x_mm",
        "back_offset_y_mm",
    ];
    // Saved before the printer check: any offset counted as a checked printer.
    assert!(
        !load(&mut session, &|imp| {
            imp.remove("printer_checked");
        }),
        "older, all zero"
    );
    for field in OFFSETS {
        let loaded = load(&mut session, &|imp| {
            imp.remove("printer_checked");
            imp.insert(field.into(), json!(-0.5));
        });
        assert!(loaded, "older, {field}");
    }
    // Saved with the printer check: what the core wrote, it reads back.
    for field in OFFSETS {
        let loaded = load(&mut session, &|imp| {
            imp.insert("printer_checked".into(), json!(false));
            imp.insert(field.into(), json!(-0.5));
        });
        assert!(!loaded, "saved unchecked, {field}");
    }
    assert!(
        load(&mut session, &|imp| {
            imp.insert("printer_checked".into(), json!(true));
        }),
        "saved checked, all zero"
    );
}

#[test]
fn undo_and_redo_bring_the_printer_check_and_its_warning_back() {
    let mut session = pdf_book();
    let warned = |session: &mut QuireSession| {
        printer_warnings(&session.get_volume_settings(1).unwrap().structured_warnings)
    };
    assert_eq!(warned(&mut session), 1);
    patch(
        &mut session,
        ImpositionPatch {
            printer_checked: Some(true),
            ..Default::default()
        },
    );
    assert_eq!(warned(&mut session), 0);
    session.undo().unwrap();
    assert!(!checked(&session));
    assert_eq!(warned(&mut session), 1, "undo");
    session.redo().unwrap();
    assert!(checked(&session));
    assert_eq!(warned(&mut session), 0, "redo");
}

#[test]
fn every_sheet_delivery_warns_once_while_the_printer_is_unchecked() {
    let mut session = pdf_book();
    for duplex_mode in DUPLEX_MODES {
        patch(
            &mut session,
            ImpositionPatch {
                duplex_mode: Some(duplex_mode),
                printer_checked: Some(false),
                ..Default::default()
            },
        );
        for (delivery, count) in delivery_counts(&mut session) {
            assert_eq!(count, 1, "{duplex_mode:?} {delivery} unchecked");
        }
        patch(
            &mut session,
            ImpositionPatch {
                printer_checked: Some(true),
                ..Default::default()
            },
        );
        for (delivery, count) in delivery_counts(&mut session) {
            assert_eq!(count, 0, "{duplex_mode:?} {delivery} checked");
        }
    }
}

#[test]
fn the_test_print_and_the_calibration_sheet_never_ask_for_a_printer_check() {
    let mut session = pdf_book();
    for duplex_mode in DUPLEX_MODES {
        patch(
            &mut session,
            ImpositionPatch {
                duplex_mode: Some(duplex_mode),
                ..Default::default()
            },
        );
        assert!(!checked(&session));
        for imposed_sheet in [true, false] {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    node_id: None,
                    page: 5,
                    imposed_sheet,
                }))
                .unwrap()
            else {
                unreachable!()
            };
            assert_eq!(
                printer_warnings(&structured_warnings),
                0,
                "{duplex_mode:?} test print imposed={imposed_sheet}"
            );
        }
        // The calibration sheet returns bare bytes, with no field for a warning. The MCP reply that
        // wraps them is checked in quire-cli `print_warnings_follow_the_exported_pages_...`.
        assert!(matches!(
            session
                .execute(CoreCommand::GenerateCalibrationSheet(
                    GenerateCalibrationSheetArgs { volume_id: Some(1) }
                ))
                .unwrap(),
            CoreOutput::CalibrationSheetPdf { .. }
        ));
    }
}

/// An agent that only wants the reading PDF can tell from the message that it does not apply.
#[test]
fn the_printer_warning_says_it_is_for_printed_sheets_only() {
    let session = pdf_book();
    let warnings = session.get_volume_settings(1).unwrap().structured_warnings;
    let message = &warnings
        .iter()
        .find(|w| printer_warnings(std::slice::from_ref(w)) == 1)
        .expect("printer warning")
        .message;
    assert!(message.starts_with("Printed sheets only: "), "{message}");
}
