use super::{
    Document, Object, QuireSession, Stream, SyntheticPage, SyntheticPdfOpts, build_synthetic_pdf,
    dictionary,
};
use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs};
use quire_core::diagnostics::WarningDetail;

fn annotated_pdf(indirect: bool, rotation: i64) -> Vec<u8> {
    let mut pdf = Document::load_mem(&build_synthetic_pdf(&SyntheticPdfOpts {
        pages: ["OMITTED", "KEPT"]
            .map(|text| SyntheticPage {
                media_box: [0., 0., 400., 400.],
                crop_box: None,
                rotate: Some(rotation),
                label: text.to_owned(),
            })
            .to_vec(),
        title: None,
        title_utf16be: false,
        author: None,
        rtl_viewer: false,
        indirect_contents_array: indirect,
    }))
    .unwrap();
    let pages = pdf.get_pages();
    let page = pages[&2];
    // An existing XObject must survive even when its name is the first one the
    // annotation flattener would normally use.
    let resources = pdf
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_reference()
        .unwrap();
    let prior = pdf.add_object(Stream::new(dictionary!{
        "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()],
    }, b"% prior\n".to_vec()));
    let names = pdf.add_object(dictionary! { "QAnn0" => prior });
    pdf.get_dictionary_mut(resources)
        .unwrap()
        .set("XObject", names);

    let stamp = pdf.add_object(Stream::new(dictionary!{
        "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 14400.into(), 14400.into()],
        "Matrix" => vec![75000.into(), 0.into(), 0.into(), 75000.into(), 0.into(), 0.into()],
    }, b"0 g 0 0 14400 14400 re f\n".to_vec()));
    let zero = pdf.add_object(Stream::new(
        dictionary! {
            "BBox" => vec![0.into(), 0.into(), 0.into(), 40.into()],
        },
        vec![],
    ));
    let normal = pdf.add_object(dictionary! { "Yes" => stamp });
    let rect = vec![0.into(), 0.into(), 400.into(), 400.into()];
    let mut annotations = vec![];
    for (flags, state, appearance) in [
        (4, "Yes", normal),
        (4, "Off", normal),
        (6, "Yes", normal),
        (0, "Yes", normal),
        (4, "Yes", zero),
    ] {
        annotations.push(Object::Reference(pdf.add_object(dictionary!{
            "Subtype" => "Widget", "F" => flags, "Rect" => rect.clone(),
            "AS" => Object::Name(state.as_bytes().to_vec()), "AP" => dictionary!{ "N" => appearance },
        })));
    }
    for subtype in ["FreeText", "Link"] {
        annotations.push(Object::Reference(pdf.add_object(dictionary!{
            "Subtype" => Object::Name(subtype.as_bytes().to_vec()), "F" => 4, "Rect" => rect.clone(),
            "Dest" => vec![Object::Reference(pages[&1]),Object::Name(b"Fit".to_vec())],
        })));
    }
    let array = pdf.add_object(Object::Array(annotations));
    pdf.get_dictionary_mut(page).unwrap().set("Annots", array);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn reading_and_imposed_samples_draw_the_same_printable_states_and_report_unusable_ones() {
    for (indirect, rotation) in [(false, 0), (true, 90), (false, 180), (true, 270)] {
        let mut session = QuireSession::new();
        session
            .import_pdf(Some("form.pdf"), annotated_pdf(indirect, rotation))
            .unwrap();
        for imposed_sheet in [false, true] {
            let CoreOutput::TestPrintPdf {
                pdf_bytes,
                structured_warnings,
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    node_id: None,
                    page: 2,
                    imposed_sheet,
                }))
                .unwrap()
            else {
                panic!("missing sample")
            };
            let omissions: Vec<_> = structured_warnings
                .iter()
                .filter_map(|w| match w.detail {
                    Some(WarningDetail::SourcePdfUnflattenedAnnotations { page, count }) => {
                        Some((page, count))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(omissions, [(2, 2)]);
            let pdf = Document::load_mem(&pdf_bytes).unwrap();
            let mut painted = 0;
            for stream in pdf.objects.values().filter_map(|o| o.as_stream().ok()) {
                let raw = stream
                    .decompressed_content()
                    .unwrap_or_else(|_| stream.content.clone());
                let text = String::from_utf8_lossy(&raw);
                if !imposed_sheet {
                    assert!(!text.contains("OMITTED"));
                }
                for line in text.lines().filter(|l| l.contains(" cm /QAnn")) {
                    painted += 1;
                    let sx: f64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
                    assert!((sx * 14400. * 75000. - 400.).abs() < 1e-6);
                }
            }
            assert_eq!(painted, 1);
            if !imposed_sheet {
                assert_eq!(pdf.get_pages().len(), 1);
                let id = pdf.get_pages()[&1];
                let page = pdf.get_dictionary(id).unwrap();
                assert!(!page.has(b"Annots"));
                assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), rotation);
                let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
                let forms = resources.get(b"XObject").unwrap().as_dict().unwrap();
                assert!(forms.has(b"QAnn0") && forms.has(b"QAnn1"));
                let content = String::from_utf8(pdf.get_page_content(id)).unwrap();
                assert!(content.contains("KEPT") && content.contains("/QAnn1 Do"));
            }
        }
    }
}
