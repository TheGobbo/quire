use std::io::Write;

use flate2::{Compression, write::ZlibEncoder};
use quire_core::diagnostics::WarningDetail;
use quire_core::impose::{ImpositionSpec, impose_loaded_pdf_with_options, load_pdf_for_imposition};

use super::{
    Dictionary, Document, Object, Stream, SyntheticPdfOpts, a5_pages, build_synthetic_pdf,
    dictionary, inspect_pdf,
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

fn save(doc: &mut Document) -> lopdf::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Ok(bytes)
}

fn forms(doc: &Document) -> impl Iterator<Item = &Stream> {
    doc.objects.values().filter_map(|obj| {
        let stream = obj.as_stream().ok()?;
        (stream.dict.get(b"Subtype").ok()?.as_name().ok()? == b"Form").then_some(stream)
    })
}

fn hex(data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for b in data {
        write!(&mut bytes, "{b:02x}").unwrap();
    }
    bytes.push(b'>');
    bytes
}

fn deflate_row(data: &[u8]) -> Vec<u8> {
    // One TIFF predictor row. Both Predictor and Columns must reach the decoder.
    let mut row = vec![data[0]];
    row.extend(data.windows(2).map(|w| w[1].wrapping_sub(w[0])));
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&row).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn stream_boundaries_and_indirection_preserve_order_operands_and_graphics_state()
-> lopdf::Result<()> {
    let mut doc = document()?;
    let ascii = doc.add_object(Object::from("ASCIIHexDecode"));
    let flate = doc.add_object(Object::from("FlateDecode"));
    let predictor = doc.add_object(2);
    let null = doc.add_object(Object::Null);
    let first = doc.add_object(Stream::new(Dictionary::new(), b"q 1 0 0".to_vec()));
    let last = doc.add_object(Stream::new(
        dictionary! { "Filter" => null },
        b"ET Q".to_vec(),
    ));
    for (i, page) in doc.get_pages() {
        let body = format!("rg BT /F1 12 Tf 36 72 Td (Page {i}) Tj").into_bytes();
        let columns = doc.add_object(body.len() as i64);
        let params = doc.add_object(dictionary! {"Predictor" => predictor, "Columns" => columns });
        let stream = match i {
            1 => Stream::new(dictionary! { "Filter" => Object::Array(vec![]) }, body),
            2 => Stream::new(dictionary! { "Filter" => ascii }, hex(&body)),
            3 => Stream::new(
                dictionary! { "Filter" => vec![Object::Reference(ascii)] },
                hex(&body),
            ),
            4 => {
                let names = doc.add_object(vec![Object::from("ASCIIHexDecode")]);
                Stream::new(dictionary! { "Filter" => names }, hex(&body))
            }
            5 => Stream::new(
                dictionary! { "Filter" => "FlateDecode", "DecodeParms" => params },
                deflate_row(&body),
            ),
            6 => {
                let names = doc.add_object(vec![Object::Reference(ascii), flate.into()]);
                let values = doc.add_object(vec![Object::Reference(null), params.into()]);
                Stream::new(
                    dictionary! { "Filter" => names, "DecodeParms" => values },
                    hex(&deflate_row(&body)),
                )
            }
            7 => {
                let encoded = hex(&body);
                let values =
                    dictionary! {"Predictor" => predictor, "Columns" => encoded.len() as i64 };
                Stream::new(
                    dictionary! {
                        "Filter" => vec![Object::Reference(flate), "ASCIIHexDecode".into()],
                        "DecodeParms" => vec![Object::Dictionary(values), Object::Null],
                    },
                    deflate_row(&encoded),
                )
            }
            _ => Stream::new(dictionary! { "Filter" => Object::Null }, body),
        };
        let middle = doc.add_object(stream);
        let mut contents = Object::Array(vec![first.into(), middle.into(), last.into()]);
        if i % 2 == 0 {
            contents = doc.add_object(contents).into();
        }
        doc.get_dictionary_mut(page)?.set("Contents", contents);
    }
    let source = save(&mut doc)?;
    assert!(inspect_pdf(&source, None).unwrap().repaired_bytes.is_none());
    let loaded = load_pdf_for_imposition(&source).unwrap();
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for (signature, pages) in [(None, 1..=8), (Some(1), 1..=4), (Some(2), 5..=8)] {
        let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
        assert!(!imposed.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::SourcePdfUndecodableStreams { .. })
        )));
        let out = Document::load_mem(&imposed.pdf_bytes)?;
        let mut printed = Vec::new();
        for form in forms(&out) {
            let bytes = form.get_plain_content()?;
            let text = String::from_utf8_lossy(&bytes);
            printed.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        printed.sort();
        let expected: Vec<_> = pages
            .map(|i| format!("q 1 0 0 rg BT /F1 12 Tf 36 72 Td (Page {i}) Tj ET Q"))
            .collect();
        assert_eq!(printed, expected);
    }
    Ok(())
}

#[test]
fn malformed_filters_never_turn_encoded_bytes_into_operators() -> lopdf::Result<()> {
    let mut doc = document()?;
    let page = doc.get_pages()[&6];
    let cycle = doc.new_object_id();
    doc.set_object(cycle, Object::Reference(cycle));
    let filters = [
        Object::Integer(123),
        Object::Reference(cycle),
        Object::Array(vec![Object::Null]),
        Object::Array(vec![cycle.into()]),
        Object::from("Unsupported"),
        Object::Array(vec![
            Object::from("ASCIIHexDecode");
            Stream::MAX_FILTERS + 1
        ]),
    ];
    let mut contents = Vec::new();
    for value in filters {
        let bad = Stream::new(dictionary! {"Filter" => value}, b"BAD".to_vec());
        contents.push(Object::Reference(doc.add_object(bad)));
    }
    for value in [
        Object::Reference(cycle),
        Object::Array(vec![cycle.into()]),
        Object::Dictionary(dictionary! { "Predictor" => cycle }),
    ] {
        let bad = Stream::new(
            dictionary! {"Filter" => "FlateDecode", "DecodeParms" => value},
            deflate_row(b"BAD"),
        );
        contents.push(Object::Reference(doc.add_object(bad)));
    }
    let count = contents.len();
    contents.push(doc.get_dictionary(page)?.get(b"Contents")?.clone());
    doc.get_dictionary_mut(page)?.set("Contents", contents);
    let loaded = load_pdf_for_imposition(&save(&mut doc)?).unwrap();
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for signature in [None, Some(1), Some(2)] {
        let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
        let warnings: Vec<_> = imposed
            .structured_warnings
            .iter()
            .filter_map(|w| match w.detail {
                Some(WarningDetail::SourcePdfUndecodableStreams { page, count }) => {
                    Some((page, count))
                }
                _ => None,
            })
            .collect();
        let selected = signature != Some(1);
        assert_eq!(warnings, if selected { vec![(6, count)] } else { vec![] });
        let out = Document::load_mem(&imposed.pdf_bytes)?;
        let mut found = false;
        for form in forms(&out) {
            let bytes = form.get_plain_content()?;
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("BAD"));
            found |= text.contains("(Page 6)");
        }
        assert_eq!(found, selected);
    }
    Ok(())
}

#[test]
fn one_stream_pages_keep_compression_and_indirect_parameters() -> lopdf::Result<()> {
    let mut doc = document()?;
    let filter = doc.add_object(Object::from("FlateDecode"));
    let body = b"BT /F1 12 Tf 36 72 Td (Printed once) Tj ET";
    let params = doc.add_object(dictionary! {"Predictor" => 2, "Columns" => body.len() as i64 });
    let encoded = deflate_row(body);
    let stream = doc.add_object(Stream::new(
        dictionary! { "Filter" => filter, "DecodeParms" => params },
        encoded.clone(),
    ));
    let pages = doc.get_pages();
    doc.get_dictionary_mut(pages[&5])?.set("Contents", stream);
    doc.get_dictionary_mut(pages[&6])?
        .set("Contents", vec![Object::Reference(stream)]);
    let loaded = load_pdf_for_imposition(&save(&mut doc)?).unwrap();
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for signature in [None, Some(2)] {
        let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
        let out = Document::load_mem(&imposed.pdf_bytes)?;
        let mut kept = 0;
        for form in forms(&out).filter(|s| s.content == encoded) {
            assert_eq!(
                form.dict.get_deref(b"Filter", &out)?.as_name()?,
                b"FlateDecode"
            );
            let params = form.dict.get_deref(b"DecodeParms", &out)?.as_dict()?;
            assert_eq!(params.get(b"Predictor")?.as_i64()?, 2);
            assert_eq!(params.get(b"Columns")?.as_i64()?, body.len() as i64);
            kept += 1;
        }
        assert_eq!(kept, 2);
    }
    Ok(())
}

#[test]
fn a_flate_member_never_leaves_an_open_token_in_the_next_stream() -> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let flate = doc.add_object(Object::from("FlateDecode"));
    let mut expected = Vec::new();
    for i in 1..=8 {
        let text = format!("BT /F1 12 Tf 36 96 Td (Recovered {i}) Tj ET");
        let mut data = text.as_bytes().to_vec();
        if i % 2 == 0 {
            data = hex(&data);
        }
        let mut encoding = dictionary! { "Filter" => flate };
        if i % 3 == 0 {
            encoding.set(
                "DecodeParms",
                dictionary! { "Predictor" => 2, "Columns" => data.len() as i64 },
            );
            data = deflate_row(&data);
        } else {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(&data)?;
            data = encoder.finish()?;
        }
        *data.last_mut().unwrap() ^= 1;
        let mut filters = vec![Object::Reference(flate)];
        if i % 2 == 0 {
            filters.push(Object::from("ASCIIHexDecode"));
        }
        if i > 4 {
            data = hex(&data);
            filters.insert(0, "ASCIIHexDecode".into());
        }
        if filters.len() > 1 {
            if let Some(params) = encoding.remove(b"DecodeParms") {
                let mut values = vec![Object::Null; filters.len()];
                values[usize::from(i > 4)] = params;
                encoding.set("DecodeParms", values);
            }
            encoding.set("Filter", filters);
        }
        let damaged = doc.add_object(Stream::new(encoding, data));
        let neighbor = doc.get_dictionary(pages[&i])?.get(b"Contents")?.clone();
        let mut members = vec![damaged.into(), neighbor];
        if i % 4 == 0 {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::none());
            enc.write_all(b"BT (an incomplete string) Tj ET")?;
            let mut cut = enc.finish()?;
            cut.truncate(cut.len() - 13);
            let invalid = doc.add_object(Stream::new(dictionary! { "Filter" => flate }, cut));
            members.insert(1, invalid.into());
        }
        doc.get_dictionary_mut(pages[&i])?.set("Contents", members);
        expected.push(format!("{text} BT /F1 12 Tf 36 72 Td (Page {i}) Tj ET"));
    }
    let loaded = load_pdf_for_imposition(&save(&mut doc)?).unwrap();
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for (signature, pages) in [(None, 0..8), (Some(1), 0..4), (Some(2), 4..8)] {
        let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
        let out = Document::load_mem(&imposed.pdf_bytes)?;
        let mut printed = Vec::new();
        for form in forms(&out) {
            let bytes = form.get_plain_content()?;
            printed.push(
                String::from_utf8_lossy(&bytes)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        printed.sort();
        assert_eq!(printed, expected[pages.clone()]);
        let mut warnings = imposed
            .structured_warnings
            .iter()
            .filter(|w| w.code == quire_core::diagnostics::WarningCode::SourcePdfDamaged);
        for page in pages.map(|index| index + 1) {
            if page % 4 == 0 {
                let skipped = warnings.next().unwrap();
                assert_eq!(skipped.page, Some(page));
                assert_eq!(
                    skipped.detail,
                    Some(WarningDetail::SourcePdfUndecodableStreams { page, count: 1 })
                );
            }
            let recovered = warnings.next().unwrap();
            assert_eq!(recovered.page, Some(page));
            assert!(!recovered.is_informational());
            assert_eq!(
                recovered.detail,
                Some(WarningDetail::SourcePdfRecoveredStreams { page, count: 1 })
            );
        }
        assert!(warnings.next().is_none());
    }
    Ok(())
}

#[test]
fn single_stream_checks_keep_bytes_and_follow_selected_source_pages() -> lopdf::Result<()> {
    let mut doc = document()?;
    let pages = doc.get_pages();
    let name = doc.add_object(Object::from("FlateDecode"));
    let alias = doc.add_object(vec![Object::Reference(name)]);
    let null = doc.add_object(Object::Null);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(b"BT /F1 12 Tf 36 72 Td (Check this page) Tj ET")?;
    let data = encoder.finish()?;
    let mut bad_checksum = data.clone();
    *bad_checksum.last_mut().unwrap() ^= 0xff;
    let truncated = data[..data.len() - 2].to_vec();
    let repeated = doc.add_object(Stream::new(
        dictionary! { "Filter" => alias },
        bad_checksum.clone(),
    ));
    for (page, filter, bytes) in [
        (1, Object::Array(vec![]), vec![]),
        (2, Object::Reference(null), vec![]),
        (3, Object::Reference(name), data),
        (4, Object::from("CCITTFaxDecode"), vec![]),
        (6, Object::Array(vec![name.into(), 42.into()]), vec![]),
        (7, Object::from("ExtensionDecode"), vec![]),
        (8, Object::Reference(name), truncated.clone()),
    ] {
        let stream = doc.add_object(Stream::new(dictionary! { "Filter" => filter }, bytes));
        doc.get_dictionary_mut(pages[&page])?
            .set("Contents", stream);
    }
    let array = doc.add_object(vec![Object::Reference(repeated)]);
    doc.get_dictionary_mut(pages[&5])?.set("Contents", array);
    let bytes = save(&mut doc)?;
    assert!(inspect_pdf(&bytes, None).unwrap().warnings.is_empty());
    let spec = ImpositionSpec {
        sheets_per_signature: 1,
        ..Default::default()
    };
    for order in [[Some(1), Some(2), None], [None, Some(2), Some(1)]] {
        let loaded = load_pdf_for_imposition(&bytes).unwrap();
        for signature in order {
            let imposed = impose_loaded_pdf_with_options(&loaded, &spec, 0.1, signature).unwrap();
            let mut affected = Vec::new();
            for warning in &imposed.structured_warnings {
                match warning.detail {
                    Some(WarningDetail::SourcePdfDamaged {
                        page: Some(page), ..
                    }) => {
                        assert_eq!(warning.page, Some(page));
                        affected.push((page, true));
                    }
                    Some(WarningDetail::SourcePdfUnknownFilter { page }) => {
                        assert_eq!(warning.page, Some(page));
                        assert!(!warning.is_informational());
                        assert!(!warning.message.contains("ExtensionDecode"));
                        affected.push((page, false));
                    }
                    _ => {}
                }
            }
            if signature == Some(1) {
                assert!(affected.is_empty());
            } else {
                assert_eq!(affected, [(5, true), (6, true), (7, false), (8, true)]);
                let printed = Document::load_mem(&imposed.pdf_bytes)?;
                for original in [&bad_checksum, &truncated] {
                    assert_eq!(
                        forms(&printed).filter(|s| &s.content == original).count(),
                        1
                    );
                }
            }
        }
    }
    Ok(())
}
