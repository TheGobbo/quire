use std::io::{Cursor, Read};

use lopdf::{Dictionary, Document, Object};
use quire_core::command::{CoreCommand, CoreOutput, ImposePdfArgs};
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::QUIRE_VERSION;
use quire_core::session::{ImpositionPatch, QuireSession};

use super::{
    CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec, ScalingMode,
    decode_page_ops, generate_calibration_sheet_pdf, impose_pdf_with_options, synthetic_pdf,
};
use crate::common;

/// The document information dictionary, whether the trailer holds it or points to it.
fn info(pdf: &[u8]) -> Dictionary {
    let doc = Document::load_mem(pdf).expect("load PDF");
    let info = doc.trailer.get(b"Info").expect("trailer /Info");
    doc.dereference(info)
        .expect("resolve /Info")
        .1
        .as_dict()
        .expect("/Info is a dictionary")
        .clone()
}

fn text(info: &Dictionary, key: &[u8]) -> Option<String> {
    let value = info.get(key).ok()?.as_str().ok()?;
    Some(String::from_utf8_lossy(value).into_owned())
}

/// A source PDF whose document information sits in the trailer itself or in an
/// object, with keywords of its own that a print file replaces.
fn source_with_info(indirect: bool) -> Vec<u8> {
    let mut doc = Document::load_mem(&synthetic_pdf(16, 148.0, 210.0)).unwrap();
    let mut info = Dictionary::new();
    for (key, value) in [
        ("Title", "The Pamphlet"),
        ("Author", "A. Writer"),
        ("Creator", "Some Editor"),
        ("Producer", "Some Library"),
        ("Keywords", "pamphlet, poetry"),
    ] {
        info.set(key, Object::string_literal(value));
    }
    let info = if indirect {
        Object::Reference(doc.add_object(info))
    } else {
        Object::Dictionary(info)
    };
    doc.trailer.set("Info", info);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn assert_source_information_kept(info: &Dictionary, ctx: &str) {
    for (key, value) in [
        (b"Title".as_slice(), "The Pamphlet"),
        (b"Author", "A. Writer"),
        (b"Creator", "Some Editor"),
        (b"Producer", "Some Library"),
    ] {
        assert_eq!(text(info, key).as_deref(), Some(value), "{ctx}");
    }
}

/// The whole sheets PDF, one signature and every member of the signatures ZIP
/// name the settings they were printed with, beside the source's own title and author.
#[test]
fn every_imposed_pdf_records_its_print_settings_and_keeps_the_source_information() {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("pamphlet.pdf"), source_with_info(true))
        .expect("import pdf");
    let settings = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheet_width_mm: Some(297.0),
                sheet_height_mm: Some(210.0),
                format: Some(ImpositionFormat::Folio),
                sheets_per_signature: Some(2),
                duplex_mode: Some(DuplexMode::ManualDuplex),
                flip_edge: Some(FlipEdge::ShortEdge),
                creep_mode: Some(CreepMode::Manual),
                creep_mm: Some(0.4),
                print_offset_x_mm: Some(1.25),
                print_offset_y_mm: Some(-0.5),
                back_offset_x_mm: Some(-0.0),
                back_offset_y_mm: Some(2.0),
                sheet_margin_mm: Some(4.0),
                scaling_mode: Some(ScalingMode::Original),
                ..Default::default()
            },
        )
        .expect("set_imposition");
    let expected = format!(
        "Quire {QUIRE_VERSION}; Folio; 297x210 mm; manual duplex; short-edge flip; \
         middle +1.25/-0.50 mm; back +0.00/+2.00 mm; creep manual 0.40 mm; caliper {:.3} mm; \
         margin 4.00 mm; scaling original",
        settings.paper_caliper_mm
    );

    let mut files = vec![
        ("whole sheets", session.impose_volume(1).unwrap().pdf_bytes),
        (
            "one signature",
            session
                .impose_volume_signature(1, Some(2))
                .unwrap()
                .pdf_bytes,
        ),
    ];
    let CoreOutput::ImposedSignaturesZip {
        zip_bytes,
        signature_count,
        ..
    } = session
        .execute(CoreCommand::ImposePdf(ImposePdfArgs {
            volume_id: 1,
            signature_index: None,
            all_signatures_zip: true,
        }))
        .unwrap()
    else {
        panic!("missing ZIP");
    };
    assert_eq!(signature_count, 2);
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    for i in 0..archive.len() {
        let mut member = Vec::new();
        archive
            .by_index(i)
            .unwrap()
            .read_to_end(&mut member)
            .unwrap();
        files.push(("ZIP member", member));
    }
    assert_eq!(files.len(), 4);
    for (ctx, pdf) in files {
        let info = info(&pdf);
        assert_eq!(
            text(&info, b"Keywords").as_deref(),
            Some(&*expected),
            "{ctx}"
        );
        assert_source_information_kept(&info, ctx);
    }

    // A test print's spec is rewritten for one sample sheet: one duplex
    // sheet with its own creep. Its file says it is a test print.
    let sample = session.export_test_print_pdf(1, None, 1, true).unwrap();
    let keywords = text(&info(&sample), b"Keywords").unwrap();
    assert!(
        keywords.starts_with(&format!(
            "Quire {QUIRE_VERSION}; Test print; Folio; 297x210 mm; duplex; short-edge flip; \
             middle +1.25/-0.50 mm; back +0.00/+2.00 mm; creep manual "
        )),
        "{keywords}"
    );
    assert!(
        keywords.ends_with("; margin 4.00 mm; scaling original"),
        "{keywords}"
    );
}

/// The trailer may carry the information dictionary itself, or none at all.
/// Automatic creep with nothing to creep records 0, and a negative zero reads +0.00.
#[test]
fn imposed_pdfs_record_settings_with_direct_or_missing_source_information() {
    let spec = ImpositionSpec {
        sheet_width_mm: 8.5 * 25.4,
        sheet_height_mm: 11.0 * 25.4,
        format: ImpositionFormat::Quarto,
        sheets_per_signature: 1,
        duplex_mode: DuplexMode::BacksOnly,
        flip_edge: FlipEdge::LongEdge,
        creep_mode: CreepMode::Auto,
        print_offset_x_mm: -0.0,
        print_offset_y_mm: -0.0,
        back_offset_x_mm: -0.0,
        back_offset_y_mm: -1.5,
        sheet_margin_mm: 2.5,
        scaling_mode: ScalingMode::Fit,
        ..Default::default()
    };
    let imposed = |source: &[u8]| {
        impose_pdf_with_options(source, &spec, 0.1, None)
            .unwrap()
            .pdf_bytes
    };
    let direct = info(&imposed(&source_with_info(false)));
    assert_source_information_kept(&direct, "direct /Info");
    let missing = info(&imposed(&synthetic_pdf(8, 100.0, 140.0)));
    for keywords in [&direct, &missing].map(|info| text(info, b"Keywords")) {
        let keywords = keywords.expect("/Keywords");
        assert!(keywords.starts_with(&format!(
            "Quire {QUIRE_VERSION}; Quarto; 215.9x279.4 mm; backs only; long-edge flip; \
             middle +0.00/+0.00 mm; back +0.00/-1.50 mm; creep auto "
        )));
        assert!(
            keywords.ends_with(" mm; caliper 0.100 mm; margin 2.50 mm; scaling fit"),
            "{keywords}"
        );
        assert!(
            keywords.is_ascii() && !keywords.contains("-0.00"),
            "{keywords}"
        );
    }
}

/// A typeset book keeps the document information Typst wrote.
#[test]
fn a_typeset_book_keeps_its_document_information_beside_the_print_settings() {
    let manuscript = b"# One\n\nA short chapter of plain prose.";
    let Some(mut session) =
        common::make_session(MarkdownImporter.import(manuscript).unwrap(), true)
    else {
        return;
    };
    let info = info(&session.impose_volume(1).unwrap().pdf_bytes);
    assert!(text(&info, b"Title").is_some_and(|title| !title.is_empty()));
    let quire = format!("Quire {QUIRE_VERSION}");
    assert_eq!(text(&info, b"Creator").as_deref(), Some(&*quire));
    assert!(text(&info, b"Keywords").is_some_and(|k| k.starts_with(&format!("{quire}; Folio; "))));
}

/// A calibration sheet names its own settings in its metadata and prints every
/// offset it was made with, so a sheet from a series says which one it is.
#[test]
fn the_calibration_sheet_records_and_prints_the_offsets_it_was_made_with() {
    let spec = ImpositionSpec {
        sheet_width_mm: 210.0,
        sheet_height_mm: 297.0,
        flip_edge: FlipEdge::LongEdge,
        print_offset_x_mm: 1.25,
        print_offset_y_mm: -0.5,
        back_offset_x_mm: -0.0,
        back_offset_y_mm: 2.25,
        ..Default::default()
    };
    let pdf = generate_calibration_sheet_pdf(&spec).unwrap();
    assert_eq!(
        text(&info(&pdf), b"Keywords").as_deref(),
        Some(&*format!(
            "Quire {QUIRE_VERSION}; Calibration sheet; 210x297 mm; long-edge flip; \
             middle +1.25/-0.50 mm; back +0.00/+2.25 mm"
        ))
    );
    let doc = Document::load_mem(&pdf).unwrap();
    let front = decode_page_ops(&doc, 1);
    let back = decode_page_ops(&doc, 2);
    for words in [
        "Made with Paper middle X +1.25, Y -0.50; Back X +0.00, Y +2.25 mm.",
        "Refold a reprint for Paper middle. Light: Back only.",
        "never Fit to page",
        "the first that prints is your printer's margin.",
        "(Measure the frame: ",
    ] {
        assert!(front.contains(words), "front: {words}");
    }
    assert!(back.contains("ADD it to your current Back X and Y."));
}
