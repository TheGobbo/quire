use lopdf::encryption::{EncryptionState, EncryptionVersion, Permissions};
use lopdf::{Dictionary, Document, Object, Stream, StringFormat};
use quire_core::archive::import_project_archive;
use quire_core::error::SessionError;
use quire_core::impose::{ImposeError, ImpositionFormat, impose_folio_pdf, inspect_pdf};
use quire_core::model::{AssetId, ImageSpecPatch, NodeId, NodeKind, PageDirection, SourceKind};
use quire_core::session::{ImpositionPatch, QuireSession, TypographyPatch};
use quire_core::structure::PhysicalSplitSpec;
use quire_core::typeset::PreviewFormat;

const MM_TO_PT: f64 = 72.0 / 25.4;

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
    assert!(diag.warnings.is_empty());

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
    assert_eq!(parsed_project.source_kind, SourceKind::Pdf);
    assert_eq!(
        parsed_project.source_pdf.as_deref(),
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
        session.delete_block(NodeId(1), 0),
        Err(SessionError::UnsupportedForPdf("delete_block"))
    ));
    assert!(matches!(
        session.delete_blocks(NodeId(1), &[0]),
        Err(SessionError::UnsupportedForPdf("delete_blocks"))
    ));
    assert!(matches!(
        session.replace_text(None, "a", "b", true, true, false),
        Err(SessionError::UnsupportedForPdf("replace_text"))
    ));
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
        session.update_node(NodeId(1), Some("X".into()), None),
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
        Err(SessionError::Impose(ImposeError::EncryptedDocument))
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
