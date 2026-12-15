use quire_core::archive::import_project_archive;
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs, ImposePdfArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::impose::{
    DuplexMode, ImpositionSpec, impose_loaded_pdf_with_options, load_pdf_for_imposition,
};
use quire_core::typeset::MemoryProfile;

use super::{
    Dictionary, Document, ImpositionPatch, Object, QuireSession, Stream, SyntheticPdfOpts,
    a5_pages, build_synthetic_pdf, dictionary, inspect_pdf,
};

fn document() -> lopdf::Result<Document> {
    Document::load_mem(&build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(8),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    }))
}

fn save(mut doc: Document) -> lopdf::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}

fn damaged(warnings: &[StructuredWarning]) -> Vec<usize> {
    let mut pages = vec![];
    for warning in warnings
        .iter()
        .filter(|w| w.code == WarningCode::SourcePdfDamaged)
    {
        let Some(WarningDetail::SourcePdfDamaged {
            page: Some(page),
            missing_pages: None,
        }) = warning.detail
        else {
            panic!("expected one warning per affected page, got {warning:?}");
        };
        assert_eq!(warning.page, Some(page));
        assert!(!warning.is_informational());
        pages.push(page);
    }
    pages.sort_unstable();
    pages
}

#[test]
fn absent_or_null_contents_and_empty_arrays_are_clean_but_each_invalid_member_is_reported()
-> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let null = doc.add_object(Object::Null);
    let empty = doc.add_object(Object::Array(vec![]));
    doc.get_dictionary_mut(pages[&1])?.remove(b"Contents");
    for (page, root) in [
        (2, Object::Null),
        (3, null.into()),
        (4, Object::Array(vec![])),
        (5, empty.into()),
    ] {
        doc.get_dictionary_mut(pages[&page])?.set("Contents", root);
    }
    let clean = save(doc.clone())?;
    let inspected = inspect_pdf(&clean, None).unwrap();
    assert!(inspected.warnings.is_empty());
    assert!(inspected.repaired_bytes.is_none());

    let cycle = doc.new_object_id();
    doc.objects.insert(cycle, Object::Reference(cycle));
    let dict = doc.add_object(dictionary! {"Value" => 1});
    let first = doc.get_dictionary(pages[&6])?.get(b"Contents")?.clone();
    let last = doc.add_object(Stream::new(
        Dictionary::new(),
        b"1 0 0 rg 10 20 30 40 re f\n".to_vec(),
    ));
    for invalid in [
        Object::Reference((99999, 0)),
        cycle.into(),
        Object::Null,
        null.into(),
        Object::Integer(3),
        dict.into(),
        Object::Dictionary(Dictionary::new()),
        Object::Array(vec![first.clone()]),
    ] {
        for indirect in [false, true] {
            let mut source = doc.clone();
            let array = Object::Array(vec![
                first.clone(),
                invalid.clone(),
                last.into(),
                first.clone(),
            ]);
            let root = if indirect {
                source.add_object(array).into()
            } else {
                array
            };
            source.get_dictionary_mut(pages[&6])?.set("Contents", root);
            let bytes = save(source)?;
            let inspected = inspect_pdf(&bytes, None).unwrap();
            assert_eq!(damaged(&inspected.warnings), [6], "{invalid:?}");
            assert!(!inspected.warnings[0].message.contains("blank"));
            let repaired = inspected.repaired_bytes.unwrap();
            assert!(inspect_pdf(&repaired, None).unwrap().warnings.is_empty());
            for input in [&bytes, &repaired] {
                let loaded = load_pdf_for_imposition(input).unwrap();
                let out =
                    impose_loaded_pdf_with_options(&loaded, &ImpositionSpec::default(), 0.1, None)
                        .unwrap();
                assert_eq!(
                    damaged(&out.structured_warnings),
                    if *input == bytes { vec![6] } else { vec![] }
                );
                let out = Document::load_mem(&out.pdf_bytes)?;
                assert!(
                    out.objects
                        .values()
                        .filter_map(|o| o.as_stream().ok())
                        .any(|s| {
                            let text = String::from_utf8_lossy(&s.get_plain_content().unwrap())
                                .into_owned();
                            let mut parts = text.split("(Page 6)");
                            parts.next();
                            parts
                                .next()
                                .is_some_and(|body| body.contains("10 20 30 40 re f"))
                                && parts.next().is_some()
                        })
                );
            }
        }
    }
    Ok(())
}

#[test]
fn shared_arrays_keep_other_uses_intact_and_warn_on_every_affected_page() -> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let content = doc.get_dictionary(pages[&2])?.get(b"Contents")?.clone();
    let shared = doc.add_object(Object::Array(vec![content, Object::Null, 17.into()]));
    doc.catalog_mut()?.set("OtherUse", shared);
    for p in [2, 3, 7] {
        doc.get_dictionary_mut(pages[&p])?.set("Contents", shared);
    }
    let inspected = inspect_pdf(&save(doc)?, None).unwrap();
    assert_eq!(damaged(&inspected.warnings), [2, 3, 7]);
    let out = Document::load_mem(&inspected.repaired_bytes.unwrap())?;
    assert_eq!(
        out.catalog()?
            .get_deref(b"OtherUse", &out)?
            .as_array()?
            .len(),
        3
    );
    let pages = out.get_pages();
    let repaired = out
        .get_dictionary(pages[&2])?
        .get(b"Contents")?
        .as_reference()?;
    for p in [2, 3, 7] {
        let dict = out.get_dictionary(pages[&p])?;
        assert_eq!(dict.get(b"Contents")?.as_reference()?, repaired);
        assert_eq!(dict.get_deref(b"Contents", &out)?.as_array()?.len(), 1);
    }
    Ok(())
}

#[test]
fn repaired_page_warnings_follow_the_rendered_source_pages_across_saves_and_print_passes()
-> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let cycle = doc.new_object_id();
    doc.objects.insert(cycle, Object::Reference(cycle));
    for (p, invalid) in [
        (2, Object::Integer(11)),
        (5, cycle.into()),
        (6, Object::Reference((777, 0))),
    ] {
        doc.get_dictionary_mut(pages[&p])?.set("Contents", invalid);
    }
    let source = save(doc)?;
    let mut session = QuireSession::new();
    let report = session.import_pdf(None, source.clone()).unwrap();
    assert_eq!(damaged(&report.structured_import_warnings), [2, 5, 6]);
    for profile in [MemoryProfile::Balanced, MemoryProfile::LowMemory] {
        let archive = session.export_project_archive().unwrap();
        let stored = import_project_archive(&archive).unwrap();
        assert!(stored.source_pdf_bytes() == Some(source.as_slice()));
        session = QuireSession::new();
        session.set_memory_profile(profile);
        let report = session.load_project_archive(&archive).unwrap();
        assert_eq!(damaged(&report.structured_import_warnings), [2, 5, 6]);
        let working = session.compiled_pdf(1).unwrap();
        assert!(inspect_pdf(working, None).unwrap().warnings.is_empty());
        for (range, mode, first, second, all) in [
            (
                "1-8",
                DuplexMode::Duplex,
                vec![2],
                vec![5, 6],
                vec![2, 5, 6],
            ),
            ("1-4,1-4", DuplexMode::FrontsOnly, vec![], vec![], vec![]),
            (
                "5,2,3,4,5-8",
                DuplexMode::FrontsOnly,
                vec![5],
                vec![5],
                vec![5],
            ),
            (
                "5,2,3,4,5-8",
                DuplexMode::BacksOnly,
                vec![2],
                vec![6],
                vec![2, 6],
            ),
            (
                "8,4,3,1,6,6,2,2",
                DuplexMode::Duplex,
                vec![],
                vec![2, 6],
                vec![2, 6],
            ),
        ] {
            session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        sheets_per_signature: Some(1),
                        page_range: Some(Some(range.into())),
                        duplex_mode: Some(mode),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(
                damaged(&session.compile_and_inspect(1).unwrap().structured_warnings),
                [2, 5, 6]
            );
            for (sig, expected) in [(None, &all), (Some(1), &first), (Some(2), &second)] {
                let imposed = session.impose_volume_signature(1, sig).unwrap();
                assert_eq!(
                    &damaged(&imposed.structured_warnings),
                    expected,
                    "{range} {mode:?} {sig:?}"
                );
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
                panic!("no ZIP")
            };
            assert_eq!(damaged(&structured_warnings), all);
        }
        for (page, imposed_sheet, expected) in [
            (2, false, vec![2]),
            (4, false, vec![]),
            (4, true, vec![2]),
            (7, false, vec![]),
            (7, true, vec![5, 6]),
        ] {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    node_id: None,
                    page,
                    imposed_sheet,
                }))
                .unwrap()
            else {
                panic!("no sample")
            };
            assert_eq!(damaged(&structured_warnings), expected);
        }
    }
    Ok(())
}

#[test]
fn a_repair_belongs_only_to_the_active_pdf_and_never_consumes_archive_space() -> lopdf::Result<()> {
    let intact = save(document()?)?;
    let mut session = QuireSession::new();
    session.import_pdf(None, intact.clone()).unwrap();
    let clean_archive = session.export_project_archive().unwrap();
    let headroom = session.project_archive_headroom_bytes().unwrap();
    for extra in [2048, 8192] {
        let mut padded = intact.clone();
        padded.resize(intact.len() + extra, b' ');
        let report = session.import_pdf(None, padded.clone()).unwrap();
        assert_eq!(report.asset_bytes, padded.len());
        assert_eq!(
            session.project_archive_headroom_bytes().unwrap(),
            headroom - extra as i64
        );
        let reading = session.compiled_pdf(1).unwrap();
        assert!(reading != padded);
        assert!(inspect_pdf(reading, None).unwrap().warnings.is_empty());
        let ptr = reading.as_ptr();
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    sheets_per_signature: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
        session.undo().unwrap();
        session.redo().unwrap();
        assert!(session.import_pdf(None, vec![]).is_err());
        assert!(session.load_project_archive(b"invalid").is_err());
        assert_eq!(session.compiled_pdf(1).unwrap().as_ptr(), ptr);
        let saved = session.export_project_archive_with_report().unwrap();
        let stored = import_project_archive(&saved.bytes).unwrap();
        assert!(stored.source_pdf_bytes() == Some(padded.as_slice()));

        session.load_project_archive(&clean_archive).unwrap();
        let original = session.project().unwrap().source_pdf_bytes().unwrap();
        assert!(original == intact);
        assert!(std::ptr::eq(session.compiled_pdf(1).unwrap(), original));
        assert_eq!(session.project_archive_headroom_bytes().unwrap(), headroom);
        assert!(session.compiled_pdf(2).is_none());
        session.load_project_archive(&saved.bytes).unwrap();
        session.import_pdf(None, intact.clone()).unwrap();
        assert!(session.compiled_pdf(1) == Some(intact.as_slice()));
    }
    Ok(())
}

#[test]
fn trim_samples_resolve_reference_chains_without_rewriting_an_intact_source() -> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let stream = doc.get_dictionary(pages[&3])?.get(b"Contents")?.clone();
    let alias = doc.add_object(stream);
    let array = doc.add_object(Object::Array(vec![alias.into(), alias.into()]));
    let indirect = doc.add_object(Object::Reference(array));
    for (page, root) in [
        (1, Object::Reference(alias)),
        (2, Object::Array(vec![alias.into()])),
        (3, array.into()),
        (4, indirect.into()),
    ] {
        doc.get_dictionary_mut(pages[&page])?.set("Contents", root);
    }
    let source = save(doc)?;
    let mut session = QuireSession::new();
    let report = session.import_pdf(None, source.clone()).unwrap();
    assert!(report.structured_import_warnings.is_empty());
    assert_eq!(session.compiled_pdf(1), Some(source.as_slice()));
    for page in 1..=4 {
        let trim = session.export_test_print_pdf(1, None, page, false).unwrap();
        let out = Document::load_mem(&trim)?;
        let ids = out.get_page_contents(out.get_pages()[&1]);
        assert_eq!(ids.len(), if page <= 2 { 1 } else { 2 });
        for id in ids {
            assert!(out.objects[&id].as_stream().is_ok(), "page {page}");
        }
    }
    Ok(())
}

#[test]
fn a_repeated_signature_batch_counts_omitted_source_warnings_once_after_the_report_limit()
-> lopdf::Result<()> {
    use quire_core::importer::budget::MAX_IMPORT_WARNINGS;
    let count = MAX_IMPORT_WARNINGS + 4;
    let mut doc = Document::load_mem(&build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(count),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    }))?;
    for id in doc.get_pages().into_values() {
        doc.get_dictionary_mut(id)?.set("Contents", 123);
    }
    let mut session = QuireSession::new();
    session.import_pdf(None, save(doc)?).unwrap();
    for _ in 0..2 {
        let archive = session.export_project_archive().unwrap();
        let report = session.load_project_archive(&archive).unwrap();
        assert_eq!(
            damaged(&report.structured_import_warnings),
            (1..=count).collect::<Vec<_>>()
        );
    }
    session
        .set_imposition(
            1,
            ImpositionPatch {
                sheets_per_signature: Some(5),
                page_range: Some(Some(format!("1-{count},1-{count}"))),
                ..Default::default()
            },
        )
        .unwrap();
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
        panic!("no ZIP")
    };
    assert_eq!(damaged(&structured_warnings).len(), MAX_IMPORT_WARNINGS);
    let omitted: Vec<_> = structured_warnings
        .iter()
        .filter_map(|w| match w.detail {
            Some(WarningDetail::EpubWarningsOmitted { count }) => Some(count),
            _ => None,
        })
        .collect();
    assert_eq!(omitted, [count - MAX_IMPORT_WARNINGS]);
    Ok(())
}
