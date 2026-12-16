use super::{Dictionary, Document, MM_TO_PT, Object, ObjectId, Stream, dictionary, inspect_pdf};
use quire_core::impose::{
    ImpositionSpec, extract_pdf_pages, impose_loaded_pdf_with_options, load_pdf_for_imposition,
};

fn save(mut doc: Document) -> lopdf::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}

fn inherited_document(depth: usize) -> lopdf::Result<(Document, ObjectId, ObjectId)> {
    let mut doc = Document::with_version("1.7");
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let null = doc.add_object(Object::Null);
    let root = doc.add_object(dictionary! {
        "Type" => "Pages", "Count" => 8, "Resources" => Dictionary::new(), "Rotate" => 0,
    });
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    let mut parent = root;
    let mut owner = root;
    for level in 0..depth {
        let id = doc.add_object(dictionary! {
            "Type" => "Pages", "Count" => 8, "Parent" => parent,
        });
        doc.get_dictionary_mut(parent)?
            .set("Kids", vec![Object::Reference(id)]);
        if level == 0 {
            owner = id;
            let pages = doc.get_dictionary_mut(id)?;
            pages.set(
                "Resources",
                dictionary! { "Font" => dictionary! { "F" => font } },
            );
            pages.set("MediaBox", vec![0.into(), 0.into(), 240.into(), 360.into()]);
            pages.set(
                "CropBox",
                vec![10.into(), 20.into(), 220.into(), 320.into()],
            );
            pages.set("Rotate", 90);
            // These two keys apply only when supplied by a leaf page.
            pages.set("UserUnit", 2);
            pages.set("TrimBox", vec![20.into(), 40.into(), 70.into(), 90.into()]);
        } else {
            let pages = doc.get_dictionary_mut(id)?;
            for key in ["MediaBox", "CropBox", "Rotate", "Resources"] {
                pages.set(
                    key,
                    if level % 2 == 1 {
                        Object::Null
                    } else {
                        null.into()
                    },
                );
            }
        }
        parent = id;
    }
    let mut kids = Vec::new();
    for index in 0..8 {
        let contents = doc.add_object(Stream::new(
            Dictionary::new(),
            format!("BT /F 12 Tf 36 72 Td (Page {index}) Tj ET\n").into_bytes(),
        ));
        let mut page = dictionary! { "Type" => "Page", "Parent" => parent, "Contents" => contents };
        for key in ["MediaBox", "CropBox", "Rotate", "Resources"] {
            match index % 4 {
                1 => page.set(key, Object::Null),
                2 => page.set(key, null),
                3 => page.set(key, Object::Reference((50_000, 0))),
                _ => {}
            }
        }
        kids.push(Object::Reference(doc.add_object(page)));
    }
    doc.get_dictionary_mut(parent)?.set("Kids", kids);
    Ok((doc, owner, null))
}

fn shared_font(doc: &Document, dict: &Dictionary) -> lopdf::Result<ObjectId> {
    let id = dict.get(b"Resources")?.as_reference()?;
    let fonts = doc.get_dictionary(id)?.get(b"Font")?.as_dict()?;
    let font = fonts.get_deref(b"F", doc)?.as_dict()?;
    assert_eq!(font.get(b"BaseFont")?.as_name()?, b"Helvetica");
    Ok(id)
}

#[test]
fn absent_and_null_keys_keep_the_nearest_page_attributes_on_every_print_path() -> lopdf::Result<()>
{
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for depth in [1, 3, 71, 255] {
        let (doc, ..) = inherited_document(depth)?;
        let bytes = save(doc)?;
        let info = inspect_pdf(&bytes, None).unwrap().info;
        assert!(!info.mixed_page_sizes);
        assert!((info.page_width_mm * MM_TO_PT - 300.).abs() < 1e-8);
        assert!((info.page_height_mm * MM_TO_PT - 210.).abs() < 1e-8);

        let sample = Document::load_mem(&extract_pdf_pages(&bytes, &[8, 1, 2, 7]).unwrap())?;
        let mut resources = Vec::new();
        for page in sample.get_pages().into_values() {
            let dict = sample.get_dictionary(page)?;
            assert_eq!(dict.get(b"Rotate")?.as_i64()?, 90);
            assert_eq!(dict.get(b"MediaBox")?.as_array()?[2].as_i64()?, 240);
            assert_eq!(dict.get(b"CropBox")?.as_array()?[1].as_i64()?, 20);
            assert!(!dict.has(b"TrimBox") && !dict.has(b"UserUnit"));
            resources.push(shared_font(&sample, dict)?);
        }
        assert_eq!(resources, vec![resources[0]; 4]);

        let loaded = load_pdf_for_imposition(&bytes).unwrap();
        for signature in [None, Some(2)] {
            let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
            let out = Document::load_mem(&imposed.pdf_bytes)?;
            let mut resources = Vec::new();
            for stream in out.objects.values().filter_map(|obj| obj.as_stream().ok()) {
                if stream.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form") {
                    continue;
                }
                assert_eq!(stream.dict.get(b"BBox")?.as_array()?[1].as_i64()?, 20);
                assert_eq!(stream.dict.get(b"Matrix")?.as_array()?[1].as_i64()?, -1);
                resources.push(shared_font(&out, &stream.dict)?);
            }
            let expected = if signature.is_some() { 4 } else { 8 };
            assert_eq!(resources, vec![resources[0]; expected]);
        }
    }
    Ok(())
}

#[test]
fn real_leaf_values_override_ancestors_and_invalid_values_do_not_inherit() -> lopdf::Result<()> {
    let (mut doc, _, _) = inherited_document(3)?;
    let page = doc.get_pages()[&1];
    let empty = doc.add_object(Dictionary::new());
    let rotation = doc.add_object(0);
    let leaf = doc.get_dictionary_mut(page)?;
    leaf.set("Resources", empty);
    leaf.set("Rotate", rotation);
    leaf.set("CropBox", vec![0.into(), 0.into(), 70.into(), 100.into()]);
    let bytes = save(doc.clone())?;
    let sample = Document::load_mem(&extract_pdf_pages(&bytes, &[1]).unwrap())?;
    let leaf = sample.get_dictionary(sample.get_pages()[&1])?;
    assert!(leaf.get_deref(b"Resources", &sample)?.as_dict()?.is_empty());
    assert_eq!(leaf.get_deref(b"Rotate", &sample)?.as_i64()?, 0);
    assert_eq!(leaf.get(b"CropBox")?.as_array()?[2].as_i64()?, 70);

    let cycle = doc.new_object_id();
    doc.set_object(cycle, Object::Reference(cycle));
    for bad in [Object::Integer(42), Object::Reference(cycle)] {
        doc.get_dictionary_mut(page)?.set("MediaBox", bad);
        assert!(inspect_pdf(&save(doc.clone())?, None).is_err());
    }
    Ok(())
}

#[test]
fn overdeep_inheritance_fails_instead_of_printing_a_missing_resource_as_blank() -> lopdf::Result<()>
{
    let (mut doc, owner, _) = inherited_document(270)?;
    let parent = doc.get_dictionary(owner)?.clone();
    for page in doc.get_pages().into_values() {
        for key in [b"MediaBox".as_slice(), b"CropBox", b"Rotate"] {
            doc.get_dictionary_mut(page)?
                .set(key, parent.get(key)?.clone());
        }
    }
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    let print = |source: &[u8], signature| {
        let loaded = load_pdf_for_imposition(source).unwrap();
        impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature)
    };
    let bytes = save(doc.clone())?;
    for signature in [None, Some(2)] {
        assert!(print(&bytes, signature).is_err());
    }
    assert!(extract_pdf_pages(&bytes, &[2]).is_err());
    for page in doc.get_pages().into_values() {
        doc.get_dictionary_mut(page)?
            .set("Resources", parent.get(b"Resources")?.clone());
    }
    let bytes = save(doc)?;
    for signature in [None, Some(2)] {
        print(&bytes, signature).unwrap();
    }
    extract_pdf_pages(&bytes, &[2]).unwrap();
    Ok(())
}

#[test]
fn printable_stamps_keep_page_fonts_and_only_known_null_layers_print_unconditionally()
-> lopdf::Result<()> {
    use quire_core::diagnostics::WarningDetail;
    use quire_core::impose::impose_folio_pdf;

    let (mut doc, _, null) = inherited_document(3)?;
    let page = doc.get_pages()[&2];
    let mut stamps = Vec::new();
    for (i, layer) in [
        Object::Null,
        null.into(),
        Object::Reference((50_000, 0)),
        Object::Integer(42),
    ]
    .into_iter()
    .enumerate()
    {
        let appearance = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "Resources" => if i % 2 == 0 { Object::Null } else { null.into() },
                "Matrix" => if i % 2 == 0 { Object::Reference(null) } else { Object::Null },
                "BBox" => vec![0.into(), 0.into(), 100.into(), 30.into()],
            },
            format!("BT /F 12 Tf 5 10 Td (Stamp{i}) Tj ET\n").into_bytes(),
        ));
        let y = 100 + i as i64 * 30;
        let stamp = dictionary! {
            "Type" => "Annot", "Subtype" => "Stamp", "F" => 4, "OC" => layer,
            "Rect" => vec![20.into(), y.into(), 120.into(), (y + 30).into()],
            "AP" => dictionary! { "N" => appearance },
        };
        stamps.push(Object::Reference(doc.add_object(stamp)));
    }
    doc.get_dictionary_mut(page)?.set("Annots", stamps);
    let last = doc.get_pages()[&8];
    doc.get_dictionary_mut(last)?
        .set("Contents", Object::Reference((50_001, 0)));
    let bytes = save(doc)?;
    let inspected = inspect_pdf(&bytes, None).unwrap();
    assert!(inspected.repaired_bytes.is_none());
    assert!(!inspected.warnings.is_empty());
    let imposed = impose_folio_pdf(&bytes, &ImpositionSpec::default()).unwrap();
    assert!(imposed.structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::SourcePdfUnflattenedAnnotations { page: 2, count: 2 })
    )));
    let sample = Document::load_mem(&extract_pdf_pages(&bytes, &[2, 1]).unwrap())?;
    let pages = sample.get_pages();
    let stamped = sample
        .get_dictionary(pages[&1])?
        .get_deref(b"Resources", &sample)?
        .as_dict()?;
    assert!(stamped.has(b"Font"));
    assert_eq!(stamped.get(b"XObject")?.as_dict()?.len(), 2);
    let sibling = sample
        .get_dictionary(pages[&2])?
        .get_deref(b"Resources", &sample)?
        .as_dict()?;
    assert!(sibling.has(b"Font") && !sibling.has(b"XObject"));
    for output in [sample, Document::load_mem(&imposed.pdf_bytes)?] {
        let mut printed = Vec::new();
        for stream in output
            .objects
            .values()
            .filter_map(|obj| obj.as_stream().ok())
        {
            let raw = stream.get_plain_content()?;
            let text = String::from_utf8_lossy(&raw);
            if let Some((_, label)) = text.split_once("(Stamp") {
                shared_font(&output, &stream.dict)?;
                printed.push(label.chars().next().unwrap());
            }
        }
        printed.sort_unstable();
        assert_eq!(printed, ['0', '1']);
    }
    Ok(())
}
