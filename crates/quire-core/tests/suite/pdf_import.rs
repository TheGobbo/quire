use lopdf::encryption::{EncryptionState, EncryptionVersion, Permissions};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};
use quire_core::archive::import_project_archive;
use quire_core::edit::{ReplaceOptions, SampleWindow};
use quire_core::error::SessionError;
use quire_core::impose::{ImposeError, ImpositionFormat, impose_folio_pdf, inspect_pdf};
use quire_core::model::{
    AssetId, ImageSpecPatch, MM_TO_PT, NodeId, NodeKind, PageDirection, SourceKind,
};
use quire_core::session::{ImpositionPatch, QuireSession, TypographyPatch};
use quire_core::structure::PhysicalSplitSpec;
use quire_core::typeset::PreviewFormat;

/// Builds a real multi-page vector PDF in memory using `lopdf` with optional `/CropBox`,
/// `/Rotate`, `/Info` metadata (ASCII or UTF-16BE), `/ViewerPreferences /Direction`, and
/// indirect `/Contents` arrays.
struct SyntheticPdfOpts<'a> {
    pages: Vec<SyntheticPage>,
    title: Option<&'a str>,
    title_utf16be: bool,
    author: Option<&'a str>,
    rtl_viewer: bool,
    indirect_contents_array: bool,
}

#[derive(Clone)]
struct SyntheticPage {
    media_box: [f64; 4],
    crop_box: Option<[f64; 4]>,
    rotate: Option<i64>,
    label: String,
}

fn build_synthetic_pdf(opts: &SyntheticPdfOpts<'_>) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");

    let mut font_dict = Dictionary::new();
    font_dict.set("Type", Object::Name(b"Font".to_vec()));
    font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    let font_id = doc.add_object(Object::Dictionary(font_dict));

    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));
    let resources_id = doc.add_object(Object::Dictionary(resources));

    let pages_root_id = doc.new_object_id();
    let mut page_ids = Vec::with_capacity(opts.pages.len());

    for page in &opts.pages {
        let content_ops = format!(
            "BT /F1 12 Tf 36 72 Td ({}) Tj ET\n",
            page.label.replace(['(', ')', '\\'], "")
        );
        let contents_obj = if opts.indirect_contents_array {
            let s1 = doc.add_object(Object::Stream(Stream::new(
                Dictionary::new(),
                b"q\n".to_vec(),
            )));
            let s2 = doc.add_object(Object::Stream(Stream::new(
                Dictionary::new(),
                content_ops.into_bytes(),
            )));
            let s3 = doc.add_object(Object::Stream(Stream::new(
                Dictionary::new(),
                b"Q\n".to_vec(),
            )));
            let arr_id = doc.add_object(Object::Array(vec![
                Object::Reference(s1),
                Object::Reference(s2),
                Object::Reference(s3),
            ]));
            Object::Reference(arr_id)
        } else {
            let mut st = Stream::new(Dictionary::new(), content_ops.into_bytes());
            let _ = st.compress();
            Object::Reference(doc.add_object(Object::Stream(st)))
        };

        let mut page_dict = Dictionary::new();
        page_dict.set("Type", Object::Name(b"Page".to_vec()));
        page_dict.set("Parent", Object::Reference(pages_root_id));
        page_dict.set(
            "MediaBox",
            Object::Array(
                page.media_box
                    .into_iter()
                    .map(|v| Object::Real(v as f32))
                    .collect(),
            ),
        );
        if let Some(cb) = page.crop_box {
            page_dict.set(
                "CropBox",
                Object::Array(cb.into_iter().map(|v| Object::Real(v as f32)).collect()),
            );
        }
        if let Some(rot) = page.rotate {
            page_dict.set("Rotate", Object::Integer(rot));
        }
        page_dict.set("Resources", Object::Reference(resources_id));
        page_dict.set("Contents", contents_obj);
        page_ids.push(doc.add_object(Object::Dictionary(page_dict)));
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(page_ids.into_iter().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(opts.pages.len() as i64));
    doc.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    if opts.rtl_viewer {
        let mut vp = Dictionary::new();
        vp.set("Direction", Object::Name(b"R2L".to_vec()));
        catalog.set("ViewerPreferences", Object::Dictionary(vp));
    }
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    if opts.title.is_some() || opts.author.is_some() {
        let mut info = Dictionary::new();
        if let Some(t) = opts.title {
            let bytes = if opts.title_utf16be {
                let mut v = vec![0xFE, 0xFF];
                for unit in t.encode_utf16() {
                    v.extend_from_slice(&unit.to_be_bytes());
                }
                v
            } else {
                t.as_bytes().to_vec()
            };
            info.set("Title", Object::String(bytes, StringFormat::Literal));
        }
        if let Some(a) = opts.author {
            info.set(
                "Author",
                Object::String(a.as_bytes().to_vec(), StringFormat::Literal),
            );
        }
        let info_id = doc.add_object(Object::Dictionary(info));
        doc.trailer.set("Info", Object::Reference(info_id));
    }

    let mut out = Vec::new();
    doc.save_to(&mut out).expect("save synthetic pdf");
    out
}

fn a5_pages(count: usize) -> Vec<SyntheticPage> {
    let w = 148.0 * MM_TO_PT;
    let h = 210.0 * MM_TO_PT;
    (1..=count)
        .map(|i| SyntheticPage {
            media_box: [0.0, 0.0, w, h],
            crop_box: None,
            rotate: None,
            label: format!("Page {i}"),
        })
        .collect()
}

#[test]
fn print_samples_replace_source_job_settings_but_keep_reading_direction() -> lopdf::Result<()> {
    let raw = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(12),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: true,
    });
    for (indirect, direction) in [(false, "L2R"), (true, "R2L")] {
        let mut source = Document::load_mem(&raw)?;
        let mut prefs = Object::Dictionary(dictionary! {
            "Direction" => direction,
            "PrintScaling" => "AppDefault",
            "NumCopies" => 4,
            "PrintPageRange" => vec![3.into(), 8.into()],
            "Duplex" => "DuplexFlipLongEdge",
            "PickTrayByPDFSize" => true,
        });
        if indirect {
            prefs = Object::Reference(source.add_object(prefs));
        }
        source.catalog_mut()?.set("ViewerPreferences", prefs);
        let mut bytes = vec![];
        source.save_to(&mut bytes)?;
        let mut session = QuireSession::new();
        session
            .import_pdf(Some("press.pdf"), bytes.clone())
            .unwrap();
        for page in [1, 7, 12] {
            let proof = session.export_test_print_pdf(1, None, page, false).unwrap();
            let out = Document::load_mem(&proof)?;
            let print = out.catalog()?.get(b"ViewerPreferences")?.as_dict()?;
            for key in [
                b"NumCopies".as_slice(),
                b"PrintPageRange",
                b"PickTrayByPDFSize",
            ] {
                assert!(!print.has(key));
            }
            assert_eq!(print.get(b"PrintScaling")?.as_name()?, b"None");
            assert_eq!(print.get(b"Duplex")?.as_name()?, b"Simplex");
            assert_eq!(print.get(b"Direction")?.as_name()?, direction.as_bytes());
            assert_eq!(out.get_pages().len(), 1);
        }
        assert_eq!(session.compiled_pdf(1), Some(bytes.as_slice()));
    }
    Ok(())
}

#[test]
fn import_pdf_imposes_roundtrips_archive_and_supports_undo_redo() {
    let pdf_bytes = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(16),
        title: Some("A Binder's Monograph"),
        title_utf16be: true,
        author: Some("Jane Doe"),
        rtl_viewer: false,
        indirect_contents_array: true,
    });

    let mut session = QuireSession::new();
    let report = session
        .import_pdf(Some("monograph_v2.pdf"), pdf_bytes.clone())
        .expect("import valid PDF");

    assert_eq!(report.source_kind, SourceKind::Pdf);
    assert_eq!(report.title, "A Binder's Monograph");
    assert_eq!(report.authors, vec!["Jane Doe".to_string()]);
    assert_eq!(report.asset_bytes, pdf_bytes.len());
    let info = report.pdf_source.expect("pdf_source present");
    assert_eq!(info.page_count, 16);
    assert!((info.page_width_mm - 148.0).abs() < 0.2);
    assert!((info.page_height_mm - 210.0).abs() < 0.2);
    assert!(!info.mixed_page_sizes);
    assert_eq!(report.volumes.len(), 1);
    assert_eq!(report.volumes[0].estimated_pages, 16);
    assert_eq!(report.volumes[0].estimated_signature_plan.total_sheets, 4);

    // compile_and_inspect returns exact diagnostics instantly without Typst.
    let diag = session.compile_and_inspect(1).expect("compile pdf diag");
    assert_eq!(diag.total_pages, 16);
    assert_eq!(diag.signature_plan.sheets_per_sig, vec![4]);
    assert!(diag.chapters.is_empty());
    // A new book's only finding is the printer it has not checked yet.
    assert_eq!(
        diag.structured_warnings
            .iter()
            .map(|w| w.code)
            .collect::<Vec<_>>(),
        [quire_core::diagnostics::WarningCode::PrinterNotChecked],
        "{:?}",
        diag.warnings
    );

    // Zero-duplication check: compiled_pdf returns the original source PDF bytes verbatim.
    assert_eq!(session.compiled_pdf(1), Some(pdf_bytes.as_slice()));

    // Impose Folio (4 sheets -> 8 output sides) at true 1:1.
    let imposed = session.impose_volume(1).expect("impose folio");
    assert_eq!(imposed.output_pdf_pages, 8);
    assert!((imposed.scale_factor - 1.0).abs() < 0.001);
    assert!(imposed.pdf_bytes.starts_with(b"%PDF-"));

    // Change imposition to Quarto + RTL, verify undo/redo and non-invalidation of source PDF.
    session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(ImpositionFormat::Quarto),
                page_direction: Some(PageDirection::Rtl),
                ..Default::default()
            },
        )
        .expect("set quarto rtl");
    assert_eq!(
        session.compiled_pdf(1),
        Some(pdf_bytes.as_slice()),
        "toggling page_direction on PDF must never invalidate source PDF"
    );
    let q_imposed = session.impose_volume(1).expect("impose quarto rtl");
    assert_eq!(q_imposed.plan.pages_per_sheet, 8);
    assert_eq!(q_imposed.plan.total_sheets, 2);
    assert_eq!(q_imposed.output_pdf_pages, 4);

    // Undo restores Folio + LTR, redo reapplies Quarto + RTL.
    session.undo().expect("undo");
    let after_undo = session.get_volume_settings(1).unwrap();
    assert_eq!(after_undo.imposition.format, ImpositionFormat::Folio);
    assert_eq!(after_undo.imposition.page_direction, PageDirection::Ltr);

    session.redo().expect("redo");
    let after_redo = session.get_volume_settings(1).unwrap();
    assert_eq!(after_redo.imposition.format, ImpositionFormat::Quarto);
    assert_eq!(after_redo.imposition.page_direction, PageDirection::Rtl);

    // `.quire` archive export + reload preserves PDF bytes and imposition settings losslessly.
    let archive_bytes = session.export_project_archive().expect("export pdf quire");
    let parsed_project = import_project_archive(&archive_bytes).expect("parse pdf archive");
    assert_eq!(parsed_project.source_kind(), SourceKind::Pdf);
    assert_eq!(
        parsed_project.source_pdf_bytes(),
        Some(pdf_bytes.as_slice())
    );

    let mut reopened = QuireSession::new();
    let reopened_report = reopened
        .load_project_archive(&archive_bytes)
        .expect("reload pdf archive");
    assert_eq!(reopened_report.source_kind, SourceKind::Pdf);
    assert_eq!(reopened_report.pdf_source.unwrap().page_count, 16);
    let reopened_settings = reopened.get_volume_settings(1).unwrap();
    assert_eq!(
        reopened_settings.imposition.format,
        ImpositionFormat::Quarto
    );
    assert_eq!(
        reopened_settings.imposition.page_direction,
        PageDirection::Rtl
    );
    let reopened_imposed = reopened.impose_volume(1).expect("impose reopened pdf");
    assert_eq!(reopened_imposed.output_pdf_pages, 4);
}

#[test]
fn pdf_import_guards_reject_all_epub_only_operations() {
    let pdf_bytes = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(4),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: true,
        indirect_contents_array: false,
    });

    let mut session = QuireSession::new();
    let report = session
        .import_pdf(Some("/books/manga_vol_1.pdf"), pdf_bytes)
        .expect("import rtl pdf");
    assert_eq!(report.title, "manga vol 1");
    assert_eq!(report.source_page_direction, Some(PageDirection::Rtl));
    assert_eq!(
        session
            .get_volume_settings(1)
            .unwrap()
            .imposition
            .page_direction,
        PageDirection::Rtl
    );

    assert!(matches!(
        session.set_typography(1, TypographyPatch::default()),
        Err(SessionError::UnsupportedForPdf("set_typography"))
    ));
    assert!(matches!(
        session.read_chapter(NodeId(1), 0, 10),
        Err(SessionError::UnsupportedForPdf("read_chapter"))
    ));
    assert!(matches!(
        session.edit_block(NodeId(1), 0, "x".into()),
        Err(SessionError::UnsupportedForPdf("edit_block"))
    ));
    assert!(matches!(
        session.delete_blocks(NodeId(1), &[0]),
        Err(SessionError::UnsupportedForPdf("delete_blocks"))
    ));
    assert!(matches!(
        session.replace_text(None, "a", "b", true, true, false),
        Err(SessionError::UnsupportedForPdf("replace_text"))
    ));
    // Nothing reads the pattern of a book without text, so its fault is not the one to report.
    let pattern = ReplaceOptions {
        case_sensitive: true,
        include_titles: true,
        whole_word: false,
        regex: true,
        samples: SampleWindow::default(),
        caption_placements: false,
        own_only: false,
        skip: None,
        only: None,
    };
    for find in ["(a)", "("] {
        assert!(matches!(
            session.replace_text_with(None, find, "$1", &pattern, true),
            Err(SessionError::UnsupportedForPdf("replace_text"))
        ));
        assert!(matches!(
            session.search_text(None, find, &pattern, None),
            Err(SessionError::UnsupportedForPdf("search_text"))
        ));
    }
    assert!(matches!(
        session.apply_smart_typography(None, true),
        Err(SessionError::UnsupportedForPdf("apply_smart_typography"))
    ));
    assert!(matches!(
        session.group_literary(NodeKind::Part, "Part 1".into(), &[NodeId(1)]),
        Err(SessionError::UnsupportedForPdf("group_literary"))
    ));
    assert!(matches!(
        session.ungroup_literary(NodeId(1)),
        Err(SessionError::UnsupportedForPdf("ungroup_literary"))
    ));
    assert!(matches!(
        session.update_node(NodeId(1), Some("X".into()), None, None),
        Err(SessionError::UnsupportedForPdf("update_node"))
    ));
    assert!(matches!(
        session.set_physical_splits(vec![PhysicalSplitSpec {
            title: "Vol 1".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        }]),
        Err(SessionError::UnsupportedForPdf("set_physical_splits"))
    ));
    assert!(matches!(
        session.auto_split_volumes(None, 200, None, None, false),
        Err(SessionError::UnsupportedForPdf("auto_split_volumes"))
    ));
    assert!(matches!(
        session.configure_image(AssetId("img".into()), ImageSpecPatch::default()),
        Err(SessionError::UnsupportedForPdf("configure_image"))
    ));
    assert!(matches!(
        session.replace_book_asset(&AssetId("img".into()), "image/png", vec![1, 2, 3]),
        Err(SessionError::UnsupportedForPdf("replace_book_asset"))
    ));
    assert!(matches!(
        session.export_book_assets_zip(),
        Err(SessionError::UnsupportedForPdf("export_book_assets_zip"))
    ));
    assert!(matches!(
        session.nudge_trailing_pages(1, 0.5, 0.01, true),
        Err(SessionError::UnsupportedForPdf("nudge_trailing_pages"))
    ));
    assert!(matches!(
        session.preview_chapter(1, None, 2, PreviewFormat::Svg),
        Err(SessionError::UnsupportedForPdf("preview_chapter"))
    ));
    // inspect_images is read-only and cleanly returns empty Vec for PDFs.
    assert!(session.inspect_images(1).unwrap().is_empty());
}

#[test]
fn pdf_imposition_handles_cropbox_non_zero_origin_and_rotation() {
    // MediaBox is larger with bleed/offset origin [20, 30, 620, 500], CropBox defines a landscape
    // 210x148 mm box rotated 90° CW -> effective upright A5 portrait (148x210 mm)!
    let cw = 210.0 * MM_TO_PT;
    let ch = 148.0 * MM_TO_PT;
    let crop = [20.0, 30.0, 20.0 + cw, 30.0 + ch];
    let media = [0.0, 0.0, 40.0 + cw, 60.0 + ch];
    let pdf_bytes = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: vec![
            SyntheticPage {
                media_box: media,
                crop_box: Some(crop),
                rotate: Some(90),
                label: "Rot90".into(),
            },
            SyntheticPage {
                media_box: [10.0, 15.0, 10.0 + 148.0 * MM_TO_PT, 15.0 + 210.0 * MM_TO_PT],
                crop_box: None,
                rotate: Some(180),
                label: "Rot180".into(),
            },
            SyntheticPage {
                media_box: media,
                crop_box: Some(crop),
                rotate: Some(270),
                label: "Rot270".into(),
            },
            SyntheticPage {
                media_box: [0.0, 0.0, 148.0 * MM_TO_PT, 210.0 * MM_TO_PT],
                crop_box: None,
                rotate: Some(0),
                label: "Upright".into(),
            },
        ],
        title: Some("Rotated CropBox Test"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });

    let inspected = inspect_pdf(&pdf_bytes, None).expect("inspect rotated cropbox pdf");
    assert_eq!(inspected.info.page_count, 4);
    assert!((inspected.info.page_width_mm - 148.0).abs() < 0.2);
    assert!((inspected.info.page_height_mm - 210.0).abs() < 0.2);
    assert!(
        !inspected.info.mixed_page_sizes,
        "all four pages resolve to A5 portrait after CropBox + Rotate"
    );

    let imposed = impose_folio_pdf(&pdf_bytes, &Default::default()).expect("impose rotated pdf");
    assert_eq!(imposed.output_pdf_pages, 2);
    assert!((imposed.scale_factor - 1.0).abs() < 0.001);

    // Inspect generated Form XObjects to verify /Matrix is present for rotated/offset pages.
    let out_doc = Document::load_mem(&imposed.pdf_bytes).expect("parse imposed pdf");
    let form_matrices: usize = out_doc
        .objects
        .values()
        .filter_map(|obj| match obj {
            Object::Stream(st)
                if st.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form") =>
            {
                st.dict.get(b"Matrix").ok()
            }
            _ => None,
        })
        .count();
    assert_eq!(
        form_matrices, 3,
        "3 non-identity pages (90°, 180°+offset, 270°) should emit explicit Form XObject /Matrix"
    );
}

#[test]
fn pdf_import_rejects_corrupt_non_pdf_and_password_protected_pdfs() {
    // Non-PDF bytes
    assert!(matches!(
        inspect_pdf(b"not a pdf at all", Some("fake.pdf")),
        Err(ImposeError::NotAPdf)
    ));

    // Corrupt PDF header without xref/trailer
    assert!(inspect_pdf(b"%PDF-1.7\ngarbage bytes", Some("broken.pdf")).is_err());

    // Password-protected PDF (user password != "") must fail with EncryptedDocument.
    let plain = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(4),
        title: Some("Locked Book"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let mut locked_doc = Document::load_mem(&plain).unwrap();
    locked_doc.trailer.set(
        "ID",
        Object::Array(vec![
            Object::String(b"0123456789abcdef".to_vec(), StringFormat::Hexadecimal),
            Object::String(b"0123456789abcdef".to_vec(), StringFormat::Hexadecimal),
        ]),
    );
    let enc_state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &locked_doc,
        owner_password: "owner",
        user_password: "secret-user-pass",
        key_length: 128,
        permissions: Permissions::PRINTABLE,
    })
    .expect("build encryption state");
    locked_doc.encrypt(&enc_state).expect("encrypt doc");
    let mut locked_bytes = Vec::new();
    locked_doc.save_to(&mut locked_bytes).unwrap();

    assert!(matches!(
        inspect_pdf(&locked_bytes, Some("locked.pdf")),
        Err(ImposeError::EncryptedDocument)
    ));
    let mut session = QuireSession::new();
    assert!(matches!(
        session.import_pdf(Some("locked.pdf"), locked_bytes),
        Err(SessionError::PdfImport(ImposeError::EncryptedDocument))
    ));

    // Owner-only encrypted PDF (empty user password) should unlock and impose transparently!
    let mut owner_only_doc = Document::load_mem(&plain).unwrap();
    owner_only_doc.trailer.set(
        "ID",
        Object::Array(vec![
            Object::String(b"fedcba9876543210".to_vec(), StringFormat::Hexadecimal),
            Object::String(b"fedcba9876543210".to_vec(), StringFormat::Hexadecimal),
        ]),
    );
    let owner_state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &owner_only_doc,
        owner_password: "owner-only",
        user_password: "",
        key_length: 128,
        permissions: Permissions::PRINTABLE,
    })
    .expect("build owner-only encryption state");
    owner_only_doc
        .encrypt(&owner_state)
        .expect("encrypt owner-only doc");
    let mut owner_only_bytes = Vec::new();
    owner_only_doc.save_to(&mut owner_only_bytes).unwrap();

    let report = session
        .import_pdf(Some("restricted.pdf"), owner_only_bytes)
        .expect("owner-only PDF with empty user password should unlock cleanly");
    assert_eq!(report.source_kind, SourceKind::Pdf);
    assert_eq!(report.pdf_source.unwrap().page_count, 4);
    assert_eq!(session.impose_volume(1).unwrap().output_pdf_pages, 2);
}

#[test]
fn pdf_import_qa_regressions_cover_utf8_dangling_refs_trimbox_annots_pdfdoc_deep_tree_and_userunit()
{
    // ZIP archive containing %PDF- in its first 1 KB must never sniff as PDF.
    let mut fake_epub_with_pdf = b"PK\x03\x04\x14\x00\x00\x00".to_vec();
    fake_epub_with_pdf.extend_from_slice(b"OEBPS/attachment.pdf%PDF-1.7\n");
    assert!(!quire_core::impose::is_pdf_bytes(&fake_epub_with_pdf));

    // Non-ASCII extensionless filename without /Title must not panic.
    let no_title_pdf = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(4),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    for (fname, expected) in [
        ("日本語", "日本語"),
        ("книга1", "книга1"),
        ("x.bin", "x"),
        ("Dr. Jekyll.pdf", "Dr. Jekyll"),
        ("Report v1.2", "Report v1.2"),
        ("Notes.final", "Notes.final"),
    ] {
        let inspected = inspect_pdf(&no_title_pdf, Some(fname)).expect("inspect non-ASCII name");
        assert_eq!(inspected.title, expected);
    }

    // Dangling reference to u32::MAX must be nullified before allocation (never panic on object ID overflow).
    let mut u32max_doc = Document::load_mem(&no_title_pdf).unwrap();
    let u32_pages: Vec<ObjectId> = u32max_doc.get_pages().into_values().collect();
    if let Ok(p1) = u32max_doc.get_dictionary_mut(u32_pages[0]) {
        p1.set("Resources", Object::Reference((u32::MAX, 0)));
    }
    let mut u32max_bytes = Vec::new();
    u32max_doc.save_to(&mut u32max_bytes).unwrap();
    let mut s_u32 = QuireSession::new();
    s_u32
        .import_pdf(Some("u32max.pdf"), u32max_bytes)
        .expect("import pdf with u32::MAX dangling ref");
    let imposed_u32 = s_u32
        .impose_volume(1)
        .expect("impose pdf with u32::MAX dangling ref must not overflow");
    let parsed_u32 = Document::load_mem(&imposed_u32.pdf_bytes).unwrap();
    assert!(
        parsed_u32.max_id < 10_000,
        "renumbered PDF must have compact object IDs, got {}",
        parsed_u32.max_id
    );

    // Dangling /Contents reference must render blank (never collide with Page 1 form) + warn.
    let mut dangling_doc = Document::load_mem(&no_title_pdf).unwrap();
    let pages: Vec<ObjectId> = dangling_doc.get_pages().into_values().collect();
    let max_obj_num = dangling_doc
        .objects
        .keys()
        .map(|&(n, _)| n)
        .max()
        .unwrap_or(1);
    let dangling_ref = (max_obj_num + 10, 0);
    if let Ok(p3) = dangling_doc.get_dictionary_mut(pages[2]) {
        p3.set("Contents", Object::Reference(dangling_ref));
    }
    let mut dangling_bytes = Vec::new();
    dangling_doc.save_to(&mut dangling_bytes).unwrap();
    let inspected_dangling = inspect_pdf(&dangling_bytes, Some("dangling.pdf")).unwrap();
    assert!(
        inspected_dangling
            .warnings
            .iter()
            .any(|w| w.message.contains("missing content objects"))
    );
    let mut s = QuireSession::new();
    s.import_pdf(Some("dangling.pdf"), dangling_bytes).unwrap();
    let imposed_dangling = s.impose_volume(1).unwrap();
    assert!(
        imposed_dangling
            .warnings
            .iter()
            .any(|w| w.contains("missing content object"))
    );
    let out_doc = Document::load_mem(&imposed_dangling.pdf_bytes).unwrap();
    // Verify the form created for Page 3 has an empty content stream (not Page 1's "Page 1" text!).
    let mut empty_forms = 0usize;
    for obj in out_doc.objects.values() {
        if let Object::Stream(st) = obj
            && st.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
        {
            let raw = st
                .decompressed_content()
                .unwrap_or_else(|_| st.content.clone());
            if raw.is_empty() {
                empty_forms += 1;
            }
        }
    }
    assert_eq!(empty_forms, 1, "dangling page 3 must produce an empty form");

    // /TrimBox inside larger bleed /MediaBox reports TrimBox dimensions and imposes at 1:1.
    let bleed_pdf = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: vec![
            SyntheticPage {
                media_box: [0.0, 0.0, 436.54, 612.28], // 154x216 mm (A5 + 3mm bleed)
                crop_box: None,
                rotate: None,
                label: "Bleed".into(),
            };
            4
        ],
        title: Some("Bleed TrimBox Test"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let mut trim_doc = Document::load_mem(&bleed_pdf).unwrap();
    let trim_pages: Vec<ObjectId> = trim_doc.get_pages().into_values().collect();
    for pid in trim_pages {
        if let Ok(d) = trim_doc.get_dictionary_mut(pid) {
            d.set(
                "TrimBox",
                Object::Array(vec![
                    Object::Real(8.5),
                    Object::Real(8.5),
                    Object::Real(428.03),
                    Object::Real(603.78),
                ]),
            );
        }
    }
    let mut trim_bytes = Vec::new();
    trim_doc.save_to(&mut trim_bytes).unwrap();
    let trim_info = inspect_pdf(&trim_bytes, Some("bleed.pdf")).unwrap();
    assert!((trim_info.info.page_width_mm - 148.0).abs() <= 0.2);
    assert!((trim_info.info.page_height_mm - 210.0).abs() <= 0.2);
    let mut s_trim = QuireSession::new();
    s_trim.import_pdf(Some("bleed.pdf"), trim_bytes).unwrap();
    let res_trim = s_trim.impose_volume(1).unwrap();
    assert!(
        (res_trim.scale_factor - 1.0).abs() < 0.001,
        "A5 TrimBox inside bleed MediaBox must impose at 100%, got {}",
        res_trim.scale_factor
    );

    // Printable /Annots with /AP /N flattened + /OpenAction & /AcroForm stripped.
    let mut annot_doc = Document::load_mem(&no_title_pdf).unwrap();
    let annot_pages: Vec<ObjectId> = annot_doc.get_pages().into_values().collect();
    let ap_stream = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => vec![0.into(), 0.into(), 100.into(), 40.into()],
        },
        b"q 1 0 1 rg 0 0 100 40 re f Q\n".to_vec(),
    );
    let ap_id = annot_doc.add_object(Object::Stream(ap_stream));
    let stamp_annot = dictionary! {
        "Type" => "Annot",
        "Subtype" => "Stamp",
        "Rect" => vec![50.into(), 50.into(), 150.into(), 90.into()],
        "F" => 4,
        "AP" => dictionary! { "N" => Object::Reference(ap_id) },
    };
    let no_ap_annot = dictionary! {
        "Type" => "Annot",
        "Subtype" => "FreeText",
        "Rect" => vec![50.into(), 120.into(), 150.into(), 150.into()],
        "F" => 4,
    };
    let stamp_id = annot_doc.add_object(Object::Dictionary(stamp_annot));
    let no_ap_id = annot_doc.add_object(Object::Dictionary(no_ap_annot));
    if let Ok(p1) = annot_doc.get_dictionary_mut(annot_pages[0]) {
        p1.set(
            "Annots",
            Object::Array(vec![
                Object::Reference(stamp_id),
                Object::Reference(no_ap_id),
            ]),
        );
    }
    let cat_id = annot_doc
        .trailer
        .get(b"Root")
        .unwrap()
        .as_reference()
        .unwrap();
    if let Ok(cat) = annot_doc.get_dictionary_mut(cat_id) {
        cat.set(
            "OpenAction",
            Object::Array(vec![
                Object::Reference(annot_pages[0]),
                Object::Name(b"Fit".to_vec()),
            ]),
        );
        cat.set(
            "AcroForm",
            Object::Dictionary(dictionary! { "Fields" => Object::Array(vec![]) }),
        );
    }
    let mut annot_bytes = Vec::new();
    annot_doc.save_to(&mut annot_bytes).unwrap();
    let mut s_ann = QuireSession::new();
    s_ann.import_pdf(Some("annot.pdf"), annot_bytes).unwrap();
    let res_ann = s_ann.impose_volume(1).unwrap();
    assert!(
        res_ann.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(
                quire_core::diagnostics::WarningDetail::SourcePdfUnflattenedAnnotations {
                    page: 1,
                    count: 1
                }
            )
        )),
        "missing /AP printable annot should warn"
    );
    let ann_out = Document::load_mem(&res_ann.pdf_bytes).unwrap();
    let out_cat_id = ann_out
        .trailer
        .get(b"Root")
        .unwrap()
        .as_reference()
        .unwrap();
    let out_cat = ann_out.get_dictionary(out_cat_id).unwrap();
    assert!(out_cat.get(b"OpenAction").is_err());
    assert!(out_cat.get(b"AcroForm").is_err());
    // Ensure the magenta stamp appearance survived into the imposed PDF objects.
    let has_stamp_ops = ann_out.objects.values().any(|obj| {
        if let Object::Stream(st) = obj {
            let raw = st
                .decompressed_content()
                .unwrap_or_else(|_| st.content.clone());
            raw.windows(16).any(|w| w == b"1 0 1 rg 0 0 100")
        } else {
            false
        }
    });
    assert!(
        has_stamp_ops,
        "flattened stamp /AP /N must be present in imposed PDF"
    );

    // PDFDocEncoding decoding in /Info Title & Author.
    let mut pdfdoc_doc = Document::load_mem(&no_title_pdf).unwrap();
    let info_id = pdfdoc_doc.add_object(Object::Dictionary(dictionary! {
        "Title" => Object::String(
            b"Caf\xE9 \x84 \x8DQuoted\x8E \xA05 Brand\x92".to_vec(),
            StringFormat::Literal,
        ),
        "Author" => Object::String(
            b"\x95. M\xFCller".to_vec(),
            StringFormat::Literal,
        ),
    }));
    pdfdoc_doc.trailer.set("Info", Object::Reference(info_id));
    let mut pdfdoc_bytes = Vec::new();
    pdfdoc_doc.save_to(&mut pdfdoc_bytes).unwrap();
    let pdfdoc_inspected = inspect_pdf(&pdfdoc_bytes, Some("meta.pdf")).unwrap();
    assert_eq!(pdfdoc_inspected.title, "Café — “Quoted” €5 Brand™");
    assert_eq!(pdfdoc_inspected.authors, vec!["Ł. Müller"]);

    // Deep 20-level page tree + /UserUnit 2.0.
    let mut deep_doc = Document::with_version("1.5");
    let root_pages_id = deep_doc.new_object_id();
    let mut parent_id = root_pages_id;
    let mut chain_ids = vec![root_pages_id];
    for _ in 0..20 {
        let next_id = deep_doc.new_object_id();
        chain_ids.push(next_id);
    }
    let leaf_page_id = deep_doc.new_object_id();
    let content_id = deep_doc.add_object(Object::Stream(Stream::new(
        dictionary! {},
        b"q Q\n".to_vec(),
    )));
    for i in 0..chain_ids.len() {
        let id = chain_ids[i];
        let child = if i + 1 < chain_ids.len() {
            chain_ids[i + 1]
        } else {
            leaf_page_id
        };
        let mut d = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(child)],
            "Count" => 1,
        };
        if i == 0 {
            d.set(
                "MediaBox",
                vec![
                    0.into(),
                    0.into(),
                    Object::Real(209.76),
                    Object::Real(297.64),
                ],
            );
        } else {
            d.set("Parent", Object::Reference(parent_id));
        }
        deep_doc.objects.insert(id, Object::Dictionary(d));
        parent_id = id;
    }
    deep_doc.objects.insert(
        leaf_page_id,
        Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Parent" => Object::Reference(parent_id),
            "UserUnit" => Object::Real(2.0),
            "Contents" => Object::Reference(content_id),
        }),
    );
    let deep_cat = deep_doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Catalog",
        "Pages" => Object::Reference(root_pages_id),
    }));
    deep_doc.trailer.set("Root", Object::Reference(deep_cat));
    let mut deep_bytes = Vec::new();
    deep_doc.save_to(&mut deep_bytes).unwrap();
    let deep_info = inspect_pdf(&deep_bytes, Some("deep.pdf")).unwrap();
    assert_eq!(deep_info.info.page_count, 1);
    assert!((deep_info.info.page_width_mm - 148.0).abs() <= 0.2);
    assert!((deep_info.info.page_height_mm - 210.0).abs() <= 0.2);

    // Mixed page sizes (A5 on page 1, A4 on page 3) warn in BOTH compile & get_volume_settings.
    let mixed_pdf = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: vec![
            SyntheticPage {
                media_box: [0.0, 0.0, 419.53, 595.28],
                crop_box: None,
                rotate: None,
                label: "P1".into(),
            },
            SyntheticPage {
                media_box: [0.0, 0.0, 419.53, 595.28],
                crop_box: None,
                rotate: None,
                label: "P2".into(),
            },
            SyntheticPage {
                media_box: [0.0, 0.0, 595.28, 841.89], // A4 oversize on page 3
                crop_box: None,
                rotate: None,
                label: "P3-A4".into(),
            },
            SyntheticPage {
                media_box: [0.0, 0.0, 419.53, 595.28],
                crop_box: None,
                rotate: None,
                label: "P4".into(),
            },
        ],
        title: Some("Mixed Sizes"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let mut s_mix = QuireSession::new();
    s_mix.import_pdf(Some("mixed.pdf"), mixed_pdf).unwrap();
    let mix_settings = s_mix.get_volume_settings(1).unwrap();
    assert!(
        mix_settings
            .warnings
            .iter()
            .any(|w| w.contains("PDF page size") && w.contains("exceeds")),
        "get_volume_settings should warn on max page size oversize: {:?}",
        mix_settings.warnings
    );
    let mix_diag = s_mix.compile_and_inspect(1).unwrap();
    assert!(
        mix_diag
            .warnings
            .iter()
            .any(|w| w.contains("PDF page size") && w.contains("exceeds"))
    );

    // Tampered .quire archive with corrupt source.pdf is rejected at load time.
    let mut bad_archive = Vec::new();
    {
        let mut cur = std::io::Cursor::new(&mut bad_archive);
        let mut zw = zip::ZipWriter::new(&mut cur);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("project.json", opts).unwrap();
        let valid_archive = s_mix.export_project_archive().unwrap();
        let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&valid_archive)).unwrap();
        let mut manifest = Vec::new();
        std::io::Read::read_to_end(&mut zr.by_name("project.json").unwrap(), &mut manifest)
            .unwrap();
        std::io::Write::write_all(&mut zw, &manifest).unwrap();
        zw.start_file("source.pdf", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"not a valid pdf").unwrap();
        zw.finish().unwrap();
    }
    let mut s_tamper = QuireSession::new();
    let tamper_err = s_tamper
        .load_project_archive(&bad_archive)
        .expect_err("corrupt embedded source.pdf in .quire archive must fail");
    assert!(
        matches!(
            tamper_err,
            SessionError::Archive(quire_core::archive::ArchiveError::InvalidPdf(_))
        ),
        "expected Archive(InvalidPdf) for corrupt embedded source.pdf, got: {tamper_err:?}"
    );
}

/// A PDF source is its own compiled book, so a signature edit reports the exact replanned
/// signatures straight away; the Signatures Map and Status Bar read them before any impose.
#[test]
fn set_imposition_on_a_pdf_reports_the_plan_of_the_source_pages() {
    use quire_core::impose::plan_signatures_for_document;

    let pdf_bytes = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(300),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("giant.pdf"), pdf_bytes)
        .expect("import valid PDF");

    let updated = session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(ImpositionFormat::Folio),
                sheets_per_signature: Some(4),
                uniform_signatures: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let plan = updated
        .compiled_signature_plan
        .clone()
        .expect("a PDF project always reports its plan");
    assert_eq!(plan.logical_pages, 300);
    assert_eq!(plan, plan_signatures_for_document(300, &updated.imposition));
    assert!(
        plan.sheets_per_sig.iter().all(|&n| n == 4),
        "uniform signatures are all four sheets: {:?}",
        plan.sheets_per_sig
    );
    assert!(updated.compiled_spine_mm.is_some_and(|mm| mm > 0.0));
}

/// A landscape PDF on A4 Folio is shrunk until its pages are turned a quarter; the turn is
/// measured everywhere the source page is measured, composes with the page's own `/Rotate`,
/// and survives a `.quire` round trip.
#[test]
fn source_rotation_prints_landscape_pdf_pages_one_to_one_and_round_trips() {
    use quire_core::impose::SourceRotation;

    let landscape = |label: &str, rotate: Option<i64>, w_mm: f64, h_mm: f64| SyntheticPage {
        media_box: [0.0, 0.0, w_mm * MM_TO_PT, h_mm * MM_TO_PT],
        crop_box: None,
        rotate,
        label: label.into(),
    };
    // Two plain landscape pages plus two portrait pages a viewer shows landscape (/Rotate 90).
    let pdf_bytes = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: vec![
            landscape("One", None, 210.0, 148.0),
            landscape("Two", Some(90), 148.0, 210.0),
            landscape("Three", None, 210.0, 148.0),
            landscape("Four", Some(90), 148.0, 210.0),
        ],
        title: Some("Calendar"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("calendar.pdf"), pdf_bytes)
        .expect("import landscape PDF");

    let oversize = |w: &String| w.contains("PDF page size");
    let before = session.get_volume_settings(1).unwrap();
    assert!(
        before.warnings.iter().any(oversize),
        "{:?}",
        before.warnings
    );
    assert!(
        before
            .compiled_warnings
            .as_ref()
            .is_some_and(|ws| ws.iter().any(oversize))
    );
    let shrunk = session.impose_volume(1).expect("impose unturned");
    assert!((shrunk.scale_factor - 148.5 / 210.0).abs() < 0.001);

    let turned = session
        .set_imposition(
            1,
            ImpositionPatch {
                source_rotation: Some(SourceRotation::Cw90),
                ..Default::default()
            },
        )
        .expect("set cw90");
    assert_eq!(turned.imposition.source_rotation, SourceRotation::Cw90);
    assert!(
        !turned.warnings.iter().any(oversize),
        "{:?}",
        turned.warnings
    );
    assert!(
        turned
            .compiled_warnings
            .as_ref()
            .is_some_and(|ws| !ws.iter().any(oversize))
    );
    assert!(
        !session
            .compile_and_inspect(1)
            .unwrap()
            .warnings
            .iter()
            .any(oversize)
    );
    let imposed = session.impose_volume(1).expect("impose cw90");
    assert!(
        (imposed.scale_factor - 1.0).abs() < 0.001,
        "pages with and without /Rotate both print 1:1 once turned (got {})",
        imposed.scale_factor
    );
    assert!(!imposed.warnings.iter().any(|w| w.contains("scaled down")));
    // Test prints and per-signature exports use the same turned geometry.
    let test_sheet = session
        .export_test_print_pdf(1, None, 1, true)
        .expect("test print");
    assert!(test_sheet.starts_with(b"%PDF-"));

    // Undo returns to unturned pages; redo reapplies the turn.
    session.undo().expect("undo");
    assert_eq!(
        session
            .get_volume_settings(1)
            .unwrap()
            .imposition
            .source_rotation,
        SourceRotation::None
    );
    session.redo().expect("redo");

    let archive = session.export_project_archive().expect("export");
    let mut reopened = QuireSession::new();
    reopened.load_project_archive(&archive).expect("reload");
    assert_eq!(
        reopened
            .get_volume_settings(1)
            .unwrap()
            .imposition
            .source_rotation,
        SourceRotation::Cw90
    );
    let reopened_imposed = reopened.impose_volume(1).expect("impose reopened");
    assert!((reopened_imposed.scale_factor - 1.0).abs() < 0.001);
}

#[test]
fn damaged_or_truncated_pdf_repairs_reading_pdf_while_keeping_intact_pdfs_verbatim() {
    let intact = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(4),
        title: Some("Truncated Monograph"),
        title_utf16be: false,
        author: Some("Binder"),
        rtl_viewer: false,
        indirect_contents_array: false,
    });

    // 1. Intact PDF keeps its original bytes bit-for-bit untouched.
    let inspected_intact = inspect_pdf(&intact, Some("intact.pdf")).expect("inspect intact");
    assert!(inspected_intact.repaired_bytes.is_none());
    assert!(inspected_intact.warnings.is_empty());
    let mut intact_session = QuireSession::new();
    intact_session
        .import_pdf(Some("intact.pdf"), intact.clone())
        .expect("import intact");
    assert_eq!(intact_session.compiled_pdf(1), Some(intact.as_slice()));

    // 2. Truncate the PDF before `xref` so `startxref` and `%%EOF` are missing.
    let xref_pos = intact
        .windows(4)
        .rposition(|w| w == b"xref")
        .expect("synthetic pdf has xref");
    let truncated = intact[..xref_pos].to_vec();
    assert!(!truncated.windows(5).any(|w| w == b"%%EOF"));

    let mut session = QuireSession::new();
    let report = session
        .import_pdf(Some("truncated.pdf"), truncated.clone())
        .expect("truncated PDF imports with recovery");
    assert!(
        report.import_warnings.iter().any(|w| w.contains(
            "source PDF appears damaged or truncated: missing startxref and %%EOF markers"
        )),
        "expected damaged/truncated warning with startxref and %%EOF, got {:?}",
        report.import_warnings
    );

    // 2b. A save retains the damaged original. Reopening rebuilds a readable copy and
    // preserves the source warning for both inspection and imposition.
    let saved_repaired_archive = session.export_project_archive().expect("export repaired");
    let stored = import_project_archive(&saved_repaired_archive).unwrap();
    assert!(stored.source_pdf_bytes() == Some(truncated.as_slice()));
    let mut reopened_repaired = QuireSession::new();
    let reopened_report = reopened_repaired
        .load_project_archive(&saved_repaired_archive)
        .expect("reopen repaired archive");
    assert!(
        reopened_report
            .import_warnings
            .iter()
            .any(|w| w.contains("source PDF appears damaged or truncated")),
        "reopening a saved damaged-source .quire archive must preserve its warning, got {:?}",
        reopened_report.import_warnings
    );
    let damage_notice = |warnings: &[quire_core::diagnostics::StructuredWarning]| {
        warnings
            .iter()
            .find(|w| w.code == quire_core::diagnostics::WarningCode::SourcePdfDamaged)
            .map(|w| w.detail.clone())
    };
    let saved_notice = damage_notice(&report.structured_import_warnings);
    assert!(matches!(
        saved_notice,
        Some(Some(
            quire_core::diagnostics::WarningDetail::SourcePdfDamaged { .. }
        ))
    ));
    assert_eq!(
        damage_notice(&reopened_report.structured_import_warnings),
        saved_notice,
        "the reopened damage notice keeps its typed detail"
    );
    let reopened_imposed = reopened_repaired
        .impose_volume(1)
        .expect("impose reopened repaired archive");
    assert!(
        reopened_imposed
            .warnings
            .iter()
            .any(|w| w.contains("source PDF appears damaged or truncated")),
        "imposition on reopened damaged-source .quire archive must forward its warning, got {:?}",
        reopened_imposed.warnings
    );
    assert!(
        inspect_pdf(reopened_repaired.compiled_pdf(1).unwrap(), None)
            .unwrap()
            .repaired_bytes
            .is_none()
    );

    let diag = session
        .compile_and_inspect(1)
        .expect("compile_book on truncated PDF");
    assert_eq!(diag.total_pages, 4);
    let reading_pdf = session
        .compiled_pdf(1)
        .expect("reading PDF bytes available");
    assert_ne!(reading_pdf, truncated.as_slice());
    let tail = &reading_pdf[reading_pdf.len().saturating_sub(2048)..];
    assert!(tail.windows(5).any(|w| w == b"%%EOF"));
    assert!(tail.windows(9).any(|w| w == b"startxref"));

    // Re-inspecting the repaired Reading PDF yields zero damaged warnings and no further repair.
    let reinspected = inspect_pdf(reading_pdf, Some("repaired.pdf")).expect("reinspect repaired");
    assert!(
        reinspected.warnings.is_empty(),
        "repaired Reading PDF should inspect cleanly, got {:?}",
        reinspected.warnings
    );
    assert!(reinspected.repaired_bytes.is_none());
    assert_eq!(reinspected.info.page_count, 4);
    let parsed = Document::load_mem(reading_pdf).expect("strict load_mem on repaired PDF");
    assert_eq!(parsed.get_pages().len(), 4);

    // Poppler's `pdfinfo` fails on the truncated source bytes, but must read the repaired PDF.
    if let Some(info) = crate::common::poppler("pdfinfo", &["-"], reading_pdf) {
        assert!(
            info.lines()
                .any(|l| l.starts_with("Pages:") && l.ends_with(" 4")),
            "expected pdfinfo to report 4 pages, got:\n{info}"
        );
    }

    // 3. Dangling `/Contents` reference (single ref + array ref) is stripped from Reading PDF.
    let mut dangling_doc = Document::load_mem(&intact).unwrap();
    let pages: Vec<ObjectId> = dangling_doc.get_pages().into_values().collect();
    let missing_id = (dangling_doc.max_id + 50, 0);
    if let Ok(p2) = dangling_doc.get_dictionary_mut(pages[1]) {
        p2.set("Contents", Object::Reference(missing_id));
    }
    if let Ok(p3) = dangling_doc.get_dictionary_mut(pages[2]) {
        let valid_c = p3.get(b"Contents").unwrap().clone();
        p3.set(
            "Contents",
            Object::Array(vec![valid_c, Object::Reference((missing_id.0 + 1, 0))]),
        );
    }
    let mut dangling_bytes = Vec::new();
    dangling_doc.save_to(&mut dangling_bytes).unwrap();
    let mut dangling_session = QuireSession::new();
    let d_report = dangling_session
        .import_pdf(Some("dangling.pdf"), dangling_bytes)
        .expect("import dangling PDF");
    assert!(
        d_report
            .import_warnings
            .iter()
            .any(|w| w.contains("source PDF appears damaged or truncated"))
    );
    let repaired_dangling = dangling_session
        .compiled_pdf(1)
        .expect("repaired dangling reading PDF");
    let reinspected_d =
        inspect_pdf(repaired_dangling, Some("repaired.pdf")).expect("reinspect repaired dangling");
    assert!(reinspected_d.warnings.is_empty());
    assert!(reinspected_d.repaired_bytes.is_none());

    // Saving & reopening the dangling-content project keeps its blank-page warning.
    let dangling_archive = dangling_session.export_project_archive().unwrap();
    let mut dangling_reopened = QuireSession::new();
    let d_reopened_report = dangling_reopened
        .load_project_archive(&dangling_archive)
        .expect("reopen dangling archive");
    assert!(
        d_reopened_report
            .import_warnings
            .iter()
            .any(|w| w.contains("missing content objects") && w.contains("render blank")),
        "blank-page damage warning must survive .quire Save & Reopen, got {:?}",
        d_reopened_report.import_warnings
    );

    // 3b. Missing only `startxref` (while `%%EOF` is present) reports the exact missing marker.
    let startxref_pos = intact
        .windows(9)
        .rposition(|w| w == b"startxref")
        .expect("synthetic pdf has startxref");
    let mut no_startxref = intact[..startxref_pos].to_vec();
    no_startxref.extend_from_slice(b"\n%%EOF\n");
    let inspected_no_sx =
        inspect_pdf(&no_startxref, Some("no-startxref.pdf")).expect("inspect missing startxref");
    assert!(
        inspected_no_sx
            .warnings
            .iter()
            .any(|w| w.message.contains("missing startxref marker")),
        "expected specific missing startxref marker warning, got {:?}",
        inspected_no_sx.warnings
    );
    assert!(inspected_no_sx.repaired_bytes.is_some());

    // 4. Reloading a `.quire` archive carrying damaged source.pdf repairs it on load.
    let valid_archive = intact_session.export_project_archive().unwrap();
    let mut archive_with_truncated = Vec::new();
    {
        let mut cur = std::io::Cursor::new(&mut archive_with_truncated);
        let mut zw = zip::ZipWriter::new(&mut cur);
        let opts = zip::write::SimpleFileOptions::default();
        let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&valid_archive)).unwrap();
        let mut manifest = Vec::new();
        std::io::Read::read_to_end(&mut zr.by_name("project.json").unwrap(), &mut manifest)
            .unwrap();
        zw.start_file("project.json", opts).unwrap();
        std::io::Write::write_all(&mut zw, &manifest).unwrap();
        zw.start_file("source.pdf", opts).unwrap();
        std::io::Write::write_all(&mut zw, &truncated).unwrap();
        zw.finish().unwrap();
    }
    let mut reloaded = QuireSession::new();
    let reload_report = reloaded
        .load_project_archive(&archive_with_truncated)
        .expect("reload archive with truncated source.pdf");
    assert!(
        reload_report
            .import_warnings
            .iter()
            .any(|w| w.contains("source PDF appears damaged or truncated"))
    );
    let reloaded_reading = reloaded.compiled_pdf(1).expect("reloaded reading pdf");
    assert!(
        reloaded_reading[reloaded_reading.len().saturating_sub(2048)..]
            .windows(5)
            .any(|w| w == b"%%EOF")
    );
    assert!(
        inspect_pdf(reloaded_reading, None)
            .unwrap()
            .repaired_bytes
            .is_none()
    );
}

/// Archives written before typed warnings stored PDF warnings as plain text. Reopening one keeps
/// its damaged-source notice exactly once, whether or not re-inspection regenerates it.
#[test]
fn text_only_pdf_warnings_from_older_archives_survive_reopen_once() {
    let intact = build_synthetic_pdf(&SyntheticPdfOpts {
        pages: a5_pages(4),
        title: Some("Old Archive"),
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: false,
    });
    let xref_pos = intact
        .windows(4)
        .rposition(|w| w == b"xref")
        .expect("synthetic pdf has xref");
    let truncated = intact[..xref_pos].to_vec();
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("old.pdf"), truncated.clone())
        .expect("truncated PDF imports with recovery");
    let archive = session.export_project_archive().expect("export archive");

    let rewrite = |source_pdf: &[u8]| {
        let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&archive)).unwrap();
        let mut manifest = Vec::new();
        std::io::Read::read_to_end(&mut zr.by_name("project.json").unwrap(), &mut manifest)
            .unwrap();
        let mut manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        let work = manifest["work"].as_object_mut().unwrap();
        assert!(work.remove("structured_import_warnings").is_some());
        assert!(work["import_warnings"].is_array());
        let mut out = Vec::new();
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("project.json", opts).unwrap();
        std::io::Write::write_all(&mut zw, &serde_json::to_vec(&manifest).unwrap()).unwrap();
        zw.start_file("source.pdf", opts).unwrap();
        std::io::Write::write_all(&mut zw, source_pdf).unwrap();
        zw.finish().unwrap();
        out
    };

    // Some older archives contain only a repaired copy. Others still have the original.
    // Neither may lose its surviving bytes or duplicate the notice on reinspection.
    let repaired = session.compiled_pdf(1).unwrap();
    assert!(repaired != truncated);
    for source_pdf in [repaired, truncated.as_slice()] {
        let mut reopened = QuireSession::new();
        let report = reopened
            .load_project_archive(&rewrite(source_pdf))
            .expect("reopen text-only archive");
        let saved = reopened.export_project_archive().unwrap();
        let stored = import_project_archive(&saved).unwrap();
        assert!(stored.source_pdf_bytes() == Some(source_pdf));
        let notices = report
            .import_warnings
            .iter()
            .filter(|w| w.contains("source PDF appears damaged or truncated"))
            .count();
        assert_eq!(
            notices, 1,
            "damage notice must survive exactly once, got {:?}",
            report.import_warnings
        );
    }
}

mod annotations;
mod damage;
mod inheritance;
mod streams;
