use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::Project;
use quire_core::session::{ImpositionPatch, QuireSession};

use super::synthetic_pdf;
use crate::common;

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

#[test]
fn an_archive_with_any_offset_loads_with_the_printer_checked() {
    let work = MarkdownImporter.import(b"# One\n\nText.").unwrap();
    let mut session = common::make_session(work, false).unwrap();
    let base = session.project().unwrap().clone();
    let reload = |session: &mut QuireSession, edit: &dyn Fn(&mut Project)| {
        let mut project = base.clone();
        edit(&mut project);
        let archive = quire_core::archive::export_project_archive(&project).unwrap();
        session.load_project_archive(&archive).unwrap();
        checked(session)
    };
    assert!(!reload(&mut session, &|_| {}), "all zero");
    for field in 0..4 {
        let loaded = reload(&mut session, &|project| {
            let imp = &mut project.volumes[0].imposition;
            *[
                &mut imp.print_offset_x_mm,
                &mut imp.print_offset_y_mm,
                &mut imp.back_offset_x_mm,
                &mut imp.back_offset_y_mm,
            ][field] = -0.5;
        });
        assert!(loaded, "offset {field}");
    }
    assert!(
        reload(&mut session, &|project| project.volumes[0]
            .imposition
            .printer_checked = true),
        "a checked printer with no offsets stays checked"
    );
}
