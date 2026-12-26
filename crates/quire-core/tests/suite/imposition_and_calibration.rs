use lopdf::{Dictionary, Document, Object, Stream};
use quire_core::impose::{
    BlankPlacement, CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionPreviewQuery,
    ImpositionSpec, PagePositioning, ScalingMode, SewingMarksMode, SewingMarksSpec, SheetSide,
    SourceRotation, build_sheet_sides, effective_creep_mm, generate_calibration_sheet_pdf,
    impose_folio_pdf, impose_pdf_with_options, parse_page_range, plan_signatures,
    plan_signatures_for_document, plan_signatures_for_spec, preview_imposition, sheet_size_slug,
};
use quire_core::model::{MM_TO_PT, PageDirection};

/// Builds a minimal synthetic multi-page PDF of given trim size (`w_mm x h_mm`).
fn synthetic_pdf(page_count: usize, w_mm: f64, h_mm: f64) -> Vec<u8> {
    synthetic_pdf_with_sizes(page_count, |_| (w_mm, h_mm))
}

fn synthetic_pdf_with_sizes(page_count: usize, size: impl Fn(usize) -> (f64, f64)) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = Vec::with_capacity(page_count);
    for idx in 0..page_count {
        let (w_mm, h_mm) = size(idx);
        let w = (w_mm * MM_TO_PT) as f32;
        let h = (h_mm * MM_TO_PT) as f32;
        let content = format!("q 0 0 0 rg 10 10 20 20 re f Q % page {}", idx + 1);
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            content.into_bytes(),
        )));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(w),
                Object::Real(h),
            ]),
        );
        page.set("Contents", Object::Reference(content_id));
        kids.push(Object::Reference(doc.add_object(Object::Dictionary(page))));
    }
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", Object::Integer(page_count as i64));
    pages.set("Kids", Object::Array(kids));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut cat = Dictionary::new();
    cat.set("Type", Object::Name(b"Catalog".to_vec()));
    cat.set("Pages", Object::Reference(pages_id));
    let cat_id = doc.add_object(Object::Dictionary(cat));
    doc.trailer.set("Root", Object::Reference(cat_id));
    let mut out = Vec::new();
    doc.save_to(&mut out).expect("save synthetic pdf");
    out
}

fn decode_page_ops(doc: &Document, page_num: u32) -> String {
    let page_id = *doc.get_pages().get(&page_num).expect("page exists");
    let bytes = doc.get_page_content(page_id);
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn sheet_size_slug_preserves_custom_dimensions_next_to_every_preset() {
    let slug = |sheet_width_mm, sheet_height_mm| {
        sheet_size_slug(&ImpositionSpec {
            sheet_width_mm,
            sheet_height_mm,
            ..Default::default()
        })
    };
    for &(name, long, short, _) in quire_core::impose::plan::SHEET_PRESETS {
        let id = name.to_ascii_lowercase();
        assert_eq!(slug(long, short), id);
        assert_eq!(slug(short, long), format!("{id}-portrait"));
        for (w, h) in [(long, short), (short, long)] {
            for (x, y) in [(w - 0.4, h), (w, h + 0.5), (w + 0.125, h - 0.125)] {
                assert_eq!(slug(x, y), format!("{x}x{y}mm"));
            }
        }
    }
}

/// Physical folding invariant: stack `k` sheets of a signature (sheet 0 outermost, sheet `k-1` innermost),
/// fold in half so Front is outside and Back is inside, then read pages front-to-back.
/// The physical sequence MUST equal `0, 1, ..., logical_pages - 1` followed solely by blanks!
#[test]
fn folio_sheet_order_physical_folding_invariant_across_page_counts() {
    for &logical_pages in &[1usize, 4, 8, 9, 34, 39, 50] {
        for &target_sheets in &[1usize, 2, 4, 6] {
            for &balance in &[false, true] {
                let plan = plan_signatures(logical_pages, target_sheets, balance);
                let sides = build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Ltr);
                assert_eq!(sides.len(), plan.total_sheets * 2);

                // Assemble every folded signature physically by walking Front/Back halves.
                let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                let mut side_cursor = 0usize;
                for &k in &plan.sheets_per_sig {
                    let sig_sides = &sides[side_cursor..side_cursor + k * 2];
                    side_cursor += k * 2;
                    let mut sig_reading = Vec::with_capacity(k * 4);
                    // First half of signature (outer -> inner): Front-Right, Back-Left.
                    for s in 0..k {
                        let front = &sig_sides[s * 2];
                        let back = &sig_sides[s * 2 + 1];
                        assert!(!front.is_back && back.is_back);
                        sig_reading.push(front.cells[1].page);
                        sig_reading.push(back.cells[0].page);
                    }
                    // Second half of signature (inner -> outer): Back-Right, Front-Left.
                    for s in (0..k).rev() {
                        let front = &sig_sides[s * 2];
                        let back = &sig_sides[s * 2 + 1];
                        sig_reading.push(back.cells[1].page);
                        sig_reading.push(front.cells[0].page);
                    }
                    assembled.extend(sig_reading);
                }

                assert_eq!(assembled.len(), plan.padded_pages);
                for (idx, slot) in assembled.iter().enumerate() {
                    if idx < logical_pages {
                        assert_eq!(
                            *slot,
                            Some(idx),
                            "mismatch at logical={logical_pages}, target={target_sheets}, balance={balance}, pos={idx}"
                        );
                    } else {
                        assert_eq!(*slot, None, "expected trailing blank at pos={idx}");
                    }
                }
            }
        }
    }
}

#[test]
fn mixed_signature_creep_consistency_scaling_warnings_and_marks() {
    // 39 pages with target 4 sheets balanced -> [4, 3, 3] signatures.
    // Creep step must use max_sheets_in_sig (4) so sheet 1 shifts identically in 4-sheet & 3-sheet sigs!
    let a5_pdf = synthetic_pdf(39, 148.0, 210.0);
    let spec = ImpositionSpec {
        sheets_per_signature: 4,
        balance_signatures: true,
        creep_mm: 1.5,
        flip_edge: FlipEdge::ShortEdge,
        fold_marks: true,
        trim_marks: true,
        collation_marks: true,
        printer_checked: true,
        ..Default::default()
    };
    let imposed = impose_folio_pdf(&a5_pdf, &spec).expect("impose A5 -> A4");
    assert_eq!(imposed.plan.sheets_per_sig, vec![4, 3, 3]);
    assert!((imposed.scale_factor - 1.0).abs() < 0.01);
    assert!(
        imposed
            .warnings
            .iter()
            .any(|w| w.contains("trim_marks is enabled")),
        "full-bleed A5 on A4 with trim_marks=true must warn that trim marks were omitted; got {:?}",
        imposed.warnings
    );

    // Disabling trim marks leaves only the shifted pages' loss at the fold.
    let mut no_trim = ImpositionSpec {
        trim_marks: false,
        ..spec.clone()
    };
    let shifted = impose_folio_pdf(&a5_pdf, &no_trim).unwrap();
    assert_eq!(shifted.structured_warnings.len(), 1);
    assert_eq!(
        shifted.structured_warnings[0].code,
        quire_core::diagnostics::WarningCode::CreepClipsPage
    );
    no_trim.creep_mm = 0.0;
    assert!(
        impose_folio_pdf(&a5_pdf, &no_trim)
            .unwrap()
            .warnings
            .is_empty()
    );

    let doc = Document::load_mem(&imposed.pdf_bytes).expect("parse imposed PDF");
    // Verify /ViewerPreferences sets /PrintScaling /None and /Duplex /DuplexFlipShortEdge.
    let catalog = doc.catalog().expect("catalog");
    let vp = catalog
        .get(b"ViewerPreferences")
        .expect("ViewerPreferences")
        .as_dict()
        .expect("VP dict");
    assert_eq!(vp.get(b"PrintScaling").unwrap().as_name().unwrap(), b"None");
    assert_eq!(
        vp.get(b"Duplex").unwrap().as_name().unwrap(),
        b"DuplexFlipShortEdge"
    );

    // Fold marks sit inside laser-printable margins (~5.5..10.5 mm = 15.59..29.76 pt from edges),
    // and each page half is clipped to its own side of the fold (`re W n`) so creep never crosses the spine.
    let front1 = decode_page_ops(&doc, 1);
    assert!(
        front1.contains("15.591") && front1.contains("29.764"),
        "expected laser-printable fold marks at 5.5..10.5 mm, got:\n{front1}"
    );
    assert!(
        front1.contains("re W n"),
        "imposed half pages must be clipped to their half-sheet: {front1}"
    );

    // Sheet 1 of sig 0 (page 3, front of sheet index 1 in 4-sheet sig) and
    // Sheet 1 of sig 1 (page 11, front of sheet index 1 in 3-sheet sig) must have IDENTICAL creep X shift!
    let sig0_sheet1 = decode_page_ops(&doc, 3);
    let sig1_sheet1 = decode_page_ops(&doc, 11);
    let extract_right_x = |ops: &str| -> f64 {
        let line = ops
            .lines()
            .find(|l| l.contains(" cm /PR Do Q"))
            .expect("right-half page placement cm transform");
        let toks: Vec<&str> = line.split_whitespace().collect();
        let cm_pos = toks.iter().position(|&t| t == "cm").expect("cm operator");
        toks[cm_pos - 2].parse::<f64>().expect("tx f64")
    };
    let x_sig0_s1 = extract_right_x(&sig0_sheet1);
    let x_sig1_s1 = extract_right_x(&sig1_sheet1);
    assert!(
        (x_sig0_s1 - x_sig1_s1).abs() < 1e-3,
        "mixed-size signature sheet 1 creep diverged: 4-sheet={x_sig0_s1:.4} pt vs 3-sheet={x_sig1_s1:.4} pt"
    );

    // High signature count (56 signatures): collation bars must scale down smoothly and NEVER overlap.
    let many_sig_pdf = synthetic_pdf(224, 148.0, 210.0);
    let many_spec = ImpositionSpec {
        sheets_per_signature: 1,
        balance_signatures: false,
        trim_marks: false,
        fold_marks: false,
        collation_marks: true,
        ..Default::default()
    };
    let many_imp = impose_folio_pdf(&many_sig_pdf, &many_spec).expect("impose 56 sigs");
    assert_eq!(many_imp.plan.sheets_per_sig.len(), 56);
    let many_doc = Document::load_mem(&many_imp.pdf_bytes).unwrap();
    let mut bar_ranges: Vec<(f64, f64)> = Vec::new();
    for sig_i in 0..56u32 {
        let front_ops = decode_page_ops(&many_doc, sig_i * 2 + 1);
        let rect_line = front_ops
            .lines()
            .find(|l| l.ends_with(" re f"))
            .expect("collation bar rect");
        let toks: Vec<&str> = rect_line.split_whitespace().collect();
        let y_bot: f64 = toks[1].parse().unwrap();
        let h: f64 = toks[3].parse().unwrap();
        bar_ranges.push((y_bot, y_bot + h));
    }
    for pair in bar_ranges.windows(2) {
        assert!(
            pair[1].1 < pair[0].0,
            "adjacent collation bars overlapped: prev={:?} next={:?}",
            pair[0],
            pair[1]
        );
    }

    // US Letter (215.9 x 279.4 mm) imposed onto A4 (297 x 210 mm) MUST scale down AND emit a warning!
    let letter_pdf = synthetic_pdf(8, 215.9, 279.4);
    let letter_imposed = impose_folio_pdf(&letter_pdf, &spec).expect("impose Letter -> A4");
    assert!(
        letter_imposed.scale_factor < 0.75,
        "expected Letter scaled to fit A4 half, got {}",
        letter_imposed.scale_factor
    );
    assert!(
        letter_imposed
            .warnings
            .iter()
            .any(|w| w.contains("scaled down to")),
        "non-1:1 imposition must emit an explicit scaling warning; got {:?}",
        letter_imposed.warnings
    );

    // Scaled 200x300 mm page fills 210 mm height flush (bot_y == 0): MUST omit trim marks with warning
    // rather than drawing degenerate zero-length strokes on y = 0!
    let tall_spec = ImpositionSpec {
        trim_marks: true,
        ..Default::default()
    };
    let tall_pdf = synthetic_pdf(4, 200.0, 300.0);
    let tall_imp = impose_folio_pdf(&tall_pdf, &tall_spec).expect("impose 200x300 -> A4");
    assert!(
        tall_imp.warnings.iter().any(|w| w.contains("trim_marks")),
        "scaled full-height sheet must omit trim marks and warn; got {:?}",
        tall_imp.warnings
    );
}

#[test]
fn the_default_landscape_sheet_flips_on_the_long_edge_and_turns_its_backs() {
    let spec = ImpositionSpec::default();
    assert!(spec.sheet_width_mm > spec.sheet_height_mm);
    assert_eq!(spec.flip_edge, FlipEdge::LongEdge);
    assert!(spec.back_needs_180_rotation());

    let imposed = impose_folio_pdf(&synthetic_pdf(8, 148.0, 210.0), &spec).unwrap();
    let doc = Document::load_mem(&imposed.pdf_bytes).unwrap();
    let duplex = doc
        .catalog()
        .unwrap()
        .get(b"ViewerPreferences")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Duplex")
        .unwrap()
        .as_name()
        .unwrap()
        .to_vec();
    assert_eq!(duplex, b"DuplexFlipLongEdge");
    for side in 1..=doc.get_pages().len() as u32 {
        let ops = decode_page_ops(&doc, side);
        assert_eq!(
            ops.starts_with("q\n-1 0 0 -1"),
            side % 2 == 0,
            "only the backs turn 180 degrees, side {side}: {ops}"
        );
    }
}

#[test]
fn calibration_requests_one_duplex_sheet_independently_of_the_book_pass() {
    for mode in [
        DuplexMode::Duplex,
        DuplexMode::ManualDuplex,
        DuplexMode::FrontsOnly,
        DuplexMode::BacksOnly,
    ] {
        for (flip_edge, expected) in [
            (FlipEdge::LongEdge, "DuplexFlipLongEdge"),
            (FlipEdge::ShortEdge, "DuplexFlipShortEdge"),
        ] {
            let spec = ImpositionSpec {
                duplex_mode: mode,
                flip_edge,
                ..Default::default()
            };
            let doc = Document::load_mem(&generate_calibration_sheet_pdf(&spec).unwrap()).unwrap();
            assert_eq!(doc.get_pages().len(), 2);
            let prefs = doc
                .catalog()
                .unwrap()
                .get(b"ViewerPreferences")
                .unwrap()
                .as_dict()
                .unwrap();
            assert_eq!(
                prefs.get(b"Duplex").unwrap().as_name().unwrap(),
                expected.as_bytes()
            );
            assert_eq!(
                prefs.get(b"PrintScaling").unwrap().as_name().unwrap(),
                b"None"
            );
        }
    }
}

/// Every label prints inside the registration frame except the edge gauges'
/// 5 and 10 on the front, which run in from the paper edge.
#[test]
fn calibration_labels_stay_inside_the_frame_and_clear_of_each_other() {
    for (w, h) in [
        (100., 100.),
        (100., 210.),
        (148., 105.),
        (210., 297.),
        (297., 210.),
        (279.4, 215.9),
    ] {
        let sheet = generate_calibration_sheet_pdf(&ImpositionSpec {
            sheet_width_mm: w,
            sheet_height_mm: h,
            ..Default::default()
        })
        .unwrap();
        let Some(bbox) = crate::common::pdftotext(&sheet, &["-bbox"]) else {
            return;
        };
        let xml = roxmltree::Document::parse(&bbox[bbox.find("<html").unwrap()..]).unwrap();
        let pages: Vec<_> = xml
            .descendants()
            .filter(|n| n.has_tag_name("page"))
            .collect();
        assert_eq!(pages.len(), 2);
        for page in pages {
            let words: Vec<_> = page
                .descendants()
                .filter(|n| n.has_tag_name("word"))
                .map(|word| {
                    let [l, t, r, b] = ["xMin", "yMin", "xMax", "yMax"]
                        .map(|key| word.attribute(key).unwrap().parse::<f64>().unwrap() / MM_TO_PT);
                    (l, t, r, b, word.text().unwrap())
                })
                .collect();
            assert!(!words.is_empty());
            let front = words.iter().any(|w| w.4 == "TOP-LEFT");
            let gauge_labels = words
                .iter()
                .filter(|&&(l, t, r, b, text)| {
                    let inside = l >= 15.0 && t >= 15.0 && r <= w - 15.0 && b <= h - 15.0;
                    assert!(
                        inside || (front && ["5", "10"].contains(&text)),
                        "{w} x {h} mm: word outside the registration frame: {text} at {l}, {t}"
                    );
                    !inside
                })
                .count();
            assert_eq!(gauge_labels, if front { 8 } else { 0 }, "{w} x {h} mm");
            for label in ["-3", "+3", "FOLD"] {
                let count = words.iter().filter(|w| w.4 == label).count();
                assert_eq!(count, if front { 2 } else { 0 }, "{w} x {h} mm: {label}");
            }
            // Both front (two fold rulers) and back (BACK X and BACK Y rulers) print two 0 labels.
            assert_eq!(
                words.iter().filter(|w| w.4 == "0").count(),
                2,
                "{w} x {h} mm: 0"
            );
            for (i, &(l, t, r, b, text)) in words.iter().enumerate() {
                for &(x, y, x2, y2, other) in &words[i + 1..] {
                    assert!(
                        r <= x || b <= y || x2 <= l || y2 <= t,
                        "{w} x {h} mm: {text} overlaps {other}"
                    );
                }
            }
        }
    }
}

#[test]
fn calibration_sheet_axes_flip_edges_and_corner_wedge() {
    // ShortEdge (+1.0 mm X, -0.5 mm Y)
    let short_spec = ImpositionSpec {
        flip_edge: FlipEdge::ShortEdge,
        back_offset_x_mm: 1.0,
        back_offset_y_mm: -0.5,
        ..Default::default()
    };
    let short_pdf = generate_calibration_sheet_pdf(&short_spec).expect("short-edge calibration");
    let short_doc = Document::load_mem(&short_pdf).expect("parse short calibration");
    assert_eq!(short_doc.get_pages().len(), 2);

    let front_ops = decode_page_ops(&short_doc, 1);
    let back_ops = decode_page_ops(&short_doc, 2);
    assert!(front_ops.contains("FRONT TOP-LEFT"));
    assert!(back_ops.contains("BACK: MUST OVERLAP FRONT WEDGE"));
    assert!(
        back_ops.contains("BACK X (mm)")
            && back_ops.contains("BACK Y (mm)")
            && back_ops.contains("(+2)")
            && back_ops.contains("(+10)")
            && back_ops.contains("(-10)"),
        "graduated ±10 mm BACK X and BACK Y scales must live on BACK for zero mental mirroring"
    );
    let dx = format!("{:.4}", 1.0 * MM_TO_PT);
    let dy = format!("{:.4}", -0.5 * MM_TO_PT);
    assert!(
        back_ops.contains(&format!("1 0 0 1 {dx} {dy} cm")),
        "expected ShortEdge BACK translation ({dx}, {dy}); got:\n{back_ops}"
    );

    // LongEdge (+1.0 mm X, -0.5 mm Y): upright BACK coordinate frame applies -1 0 0 -1 (W - dx) (H - dy)
    // so both ShortEdge and LongEdge share identical physical +X right / +Y up when holding BACK upright!
    let long_spec = ImpositionSpec {
        flip_edge: FlipEdge::LongEdge,
        back_offset_x_mm: 1.0,
        back_offset_y_mm: -0.5,
        ..Default::default()
    };
    let long_pdf = generate_calibration_sheet_pdf(&long_spec).expect("long-edge calibration");
    let long_doc = Document::load_mem(&long_pdf).expect("parse long calibration");
    let vp = long_doc
        .catalog()
        .unwrap()
        .get(b"ViewerPreferences")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(
        vp.get(b"Duplex").unwrap().as_name().unwrap(),
        b"DuplexFlipLongEdge"
    );
    let long_front = decode_page_ops(&long_doc, 1);
    assert!(
        long_front.contains("LONG-EDGE") && long_front.contains("Fold both ways"),
        "LongEdge calibration front must name its flip edge and the fold reading, got:\n{long_front}"
    );
    let long_back = decode_page_ops(&long_doc, 2);
    assert!(
        long_back.contains("residual") && long_back.contains("ADD it to your current"),
        "Calibration BACK must clarify residual reading is added to current back_offset, got:\n{long_back}"
    );
    let exp_tx = format!("{:.4}", 297.0 * MM_TO_PT - 1.0 * MM_TO_PT);
    let exp_ty = format!("{:.4}", 210.0 * MM_TO_PT - (-0.5 * MM_TO_PT));
    assert!(
        long_back.contains(&format!("-1 0 0 -1 {exp_tx} {exp_ty} cm")),
        "expected LongEdge upright BACK matrix ({exp_tx}, {exp_ty}); got:\n{long_back}"
    );

    // Small square sheet (100x100 mm) generates valid scaled calibration PDF without error.
    let small_spec = ImpositionSpec {
        sheet_width_mm: 100.0,
        sheet_height_mm: 100.0,
        ..Default::default()
    };
    let small_pdf = generate_calibration_sheet_pdf(&small_spec).expect("100x100 calibration");
    let small_doc = Document::load_mem(&small_pdf).unwrap();
    assert_eq!(small_doc.get_pages().len(), 2);
}

/// Right-bound (`rtl`) physical folding invariant: stack `k` sheets of a signature
/// (sheet 0 outermost, sheet `k-1` innermost), fold in half with the spine on the RIGHT,
/// then read pages from right-bound front cover to back cover.
/// The physical sequence MUST equal `0, 1, ..., logical_pages - 1` followed solely by blanks!
#[test]
fn rtl_folio_sheet_order_physical_folding_invariant_and_viewer_direction() {
    for &logical_pages in &[1usize, 4, 8, 9, 34, 39, 50] {
        for &target_sheets in &[1usize, 2, 4, 6] {
            for &balance in &[false, true] {
                let plan = plan_signatures(logical_pages, target_sheets, balance);
                let sides = build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Rtl);
                assert_eq!(sides.len(), plan.total_sheets * 2);

                let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                let mut side_cursor = 0usize;
                for &k in &plan.sheets_per_sig {
                    let sig_sides = &sides[side_cursor..side_cursor + k * 2];
                    side_cursor += k * 2;
                    let mut sig_reading = Vec::with_capacity(k * 4);
                    // Right-bound first half (outer -> inner): Front-Left, Back-Right.
                    for s in 0..k {
                        let front = &sig_sides[s * 2];
                        let back = &sig_sides[s * 2 + 1];
                        assert!(!front.is_back && back.is_back);
                        sig_reading.push(front.cells[0].page);
                        sig_reading.push(back.cells[1].page);
                    }
                    // Right-bound second half (inner -> outer): Back-Left, Front-Right.
                    for s in (0..k).rev() {
                        let front = &sig_sides[s * 2];
                        let back = &sig_sides[s * 2 + 1];
                        sig_reading.push(back.cells[0].page);
                        sig_reading.push(front.cells[1].page);
                    }
                    assembled.extend(sig_reading);
                }

                assert_eq!(assembled.len(), plan.padded_pages);
                for (idx, slot) in assembled.iter().enumerate() {
                    if idx < logical_pages {
                        assert_eq!(
                            *slot,
                            Some(idx),
                            "RTL mismatch at logical={logical_pages}, target={target_sheets}, balance={balance}, pos={idx}"
                        );
                    } else {
                        assert_eq!(*slot, None, "expected trailing blank at RTL pos={idx}");
                    }
                }
            }
        }
    }

    // Verify `/ViewerPreferences /Direction` emits `/R2L` for right-bound and `/L2R` for left-bound.
    let pdf = synthetic_pdf(8, 148.0, 210.0);
    let rtl_spec = ImpositionSpec {
        page_direction: PageDirection::Rtl,
        trim_marks: false,
        ..Default::default()
    };
    let rtl_imp = impose_folio_pdf(&pdf, &rtl_spec).expect("impose RTL PDF");
    let rtl_doc = Document::load_mem(&rtl_imp.pdf_bytes).expect("parse RTL imposed PDF");
    let rtl_vp = rtl_doc
        .catalog()
        .unwrap()
        .get(b"ViewerPreferences")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(rtl_vp.get(b"Direction").unwrap().as_name().unwrap(), b"R2L");

    let ltr_imp = impose_folio_pdf(&pdf, &ImpositionSpec::default()).expect("impose LTR PDF");
    let ltr_doc = Document::load_mem(&ltr_imp.pdf_bytes).expect("parse LTR imposed PDF");
    let ltr_vp = ltr_doc
        .catalog()
        .unwrap()
        .get(b"ViewerPreferences")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(ltr_vp.get(b"Direction").unwrap().as_name().unwrap(), b"L2R");
}

#[test]
fn blank_placement_and_flyleaves_preserve_physical_page_sequence() {
    let placements = [
        BlankPlacement::AllAtBack,
        BlankPlacement::MoreInBack,
        BlankPlacement::Split,
        BlankPlacement::MoreInFront,
        BlankPlacement::AllAtFront,
    ];
    for &logical_pages in &[5usize, 13, 14, 15, 29] {
        for &front_flyleaves in &[0usize, 1, 2] {
            for &back_flyleaves in &[0usize, 1] {
                for &blank_placement in &placements {
                    let spec = ImpositionSpec {
                        sheets_per_signature: 4,
                        balance_signatures: true,
                        blank_placement,
                        front_flyleaves,
                        back_flyleaves,
                        ..Default::default()
                    };
                    spec.validate().expect("valid spec");
                    let plan = plan_signatures_for_spec(logical_pages, &spec);
                    assert_eq!(
                        plan.front_flyleaf_pages
                            + plan.leading_blank_pages
                            + plan.logical_pages
                            + plan.trailing_blank_pages
                            + plan.back_flyleaf_pages,
                        plan.padded_pages
                    );
                    assert_eq!(
                        plan.leading_blank_pages + plan.trailing_blank_pages,
                        plan.blank_pages
                    );

                    let sides =
                        build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Ltr);
                    let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                    let mut side_cursor = 0usize;
                    for &k in &plan.sheets_per_sig {
                        let sig_sides = &sides[side_cursor..side_cursor + k * 2];
                        side_cursor += k * 2;
                        for s in 0..k {
                            assembled.push(sig_sides[s * 2].cells[1].page);
                            assembled.push(sig_sides[s * 2 + 1].cells[0].page);
                        }
                        for s in (0..k).rev() {
                            assembled.push(sig_sides[s * 2 + 1].cells[1].page);
                            assembled.push(sig_sides[s * 2].cells[0].page);
                        }
                    }

                    let start = plan.front_flyleaf_pages + plan.leading_blank_pages;
                    let end = start + logical_pages;
                    for (pos, slot) in assembled.iter().enumerate() {
                        if pos >= start && pos < end {
                            assert_eq!(*slot, Some(pos - start));
                        } else {
                            assert_eq!(*slot, None);
                        }
                    }
                }
            }
        }
    }
}

/// Every blank placement, format, signature shape, page count, and flyleaf count keeps leading
/// blanks in whole leaves, so page 1 starts on a recto, and accounts for every padded page.
#[test]
fn leading_blanks_fill_whole_leaves_so_page_one_is_always_a_recto() {
    let placements = [
        BlankPlacement::AllAtBack,
        BlankPlacement::MoreInBack,
        BlankPlacement::Split,
        BlankPlacement::MoreInFront,
        BlankPlacement::AllAtFront,
    ];
    let formats = [
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
    ];
    let shapes: [fn(ImpositionSpec) -> ImpositionSpec; 4] = [
        |s| s,
        |s| ImpositionSpec {
            balance_signatures: true,
            ..s
        },
        |s| ImpositionSpec {
            uniform_signatures: true,
            ..s
        },
        |s| ImpositionSpec {
            custom_signatures: Some(vec![2, 3]),
            ..s
        },
    ];
    for format in formats {
        let pps = format.pages_per_sheet();
        for (shape_idx, shape) in shapes.iter().enumerate() {
            for logical_pages in 1..=41usize {
                for front_flyleaves in 0..=8usize {
                    for back_flyleaves in [0usize, 1, 8] {
                        let mut leading_by_placement = Vec::with_capacity(placements.len());
                        for blank_placement in placements {
                            let spec = shape(ImpositionSpec {
                                format,
                                sheets_per_signature: 3,
                                blank_placement,
                                front_flyleaves,
                                back_flyleaves,
                                ..Default::default()
                            });
                            let plan = plan_signatures_for_spec(logical_pages, &spec);
                            let ctx = format!(
                                "{format:?} shape {shape_idx} {blank_placement:?} pages {logical_pages} flyleaves {front_flyleaves}+{back_flyleaves}: {plan:?}"
                            );
                            assert_eq!(plan.leading_blank_pages % 2, 0, "{ctx}");
                            assert_eq!(
                                (plan.front_flyleaf_pages + plan.leading_blank_pages) % 2,
                                0,
                                "page 1 must land on a recto: {ctx}"
                            );
                            assert_eq!(plan.pages_per_sheet, pps, "{ctx}");
                            assert_eq!(plan.front_flyleaf_pages, front_flyleaves * 2, "{ctx}");
                            assert_eq!(plan.back_flyleaf_pages, back_flyleaves * 2, "{ctx}");
                            assert_eq!(plan.padded_pages, plan.total_sheets * pps, "{ctx}");
                            assert_eq!(
                                plan.sheets_per_sig.iter().sum::<usize>(),
                                plan.total_sheets,
                                "{ctx}"
                            );
                            let placed =
                                plan.front_flyleaf_pages + logical_pages + plan.back_flyleaf_pages;
                            assert_eq!(plan.blank_pages, plan.padded_pages - placed, "{ctx}");
                            assert_eq!(
                                plan.leading_blank_pages + plan.trailing_blank_pages,
                                plan.blank_pages,
                                "{ctx}"
                            );
                            if shape_idx < 2 {
                                assert_eq!(
                                    plan.total_sheets,
                                    placed.div_ceil(pps),
                                    "plain and balanced signatures add no extra sheet: {ctx}"
                                );
                            }
                            let leaves = plan.blank_pages / 2;
                            match blank_placement {
                                BlankPlacement::AllAtBack => {
                                    assert_eq!(plan.leading_blank_pages, 0, "{ctx}");
                                }
                                BlankPlacement::AllAtFront => assert_eq!(
                                    plan.trailing_blank_pages,
                                    plan.blank_pages % 2,
                                    "every whole blank leaf goes to the front: {ctx}"
                                ),
                                BlankPlacement::MoreInBack => {
                                    assert_eq!(plan.leading_blank_pages, 2 * (leaves / 3), "{ctx}");
                                }
                                BlankPlacement::Split => {
                                    assert_eq!(plan.leading_blank_pages, 2 * (leaves / 2), "{ctx}");
                                }
                                BlankPlacement::MoreInFront => assert_eq!(
                                    plan.leading_blank_pages,
                                    2 * (2 * leaves).div_ceil(3),
                                    "{ctx}"
                                ),
                            }
                            leading_by_placement.push(plan.leading_blank_pages);
                        }
                        assert!(
                            leading_by_placement.is_sorted(),
                            "leading blanks grow from AllAtBack to AllAtFront: {leading_by_placement:?} for {format:?} shape {shape_idx} pages {logical_pages}"
                        );
                    }
                }
            }
        }
    }
}

/// 3D rigid-body frame of a single printed face on a sheet cell:
/// `u` = page right vector, `v` = page up vector, `n` = outward normal (`+1` faces front/+z, `-1` faces back/-z).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FaceFrame {
    page: Option<usize>,
    u: [i8; 3],
    v: [i8; 3],
    n: [i8; 3],
}

impl FaceFrame {
    fn rot_x_180(self) -> Self {
        Self {
            page: self.page,
            u: [self.u[0], -self.u[1], -self.u[2]],
            v: [self.v[0], -self.v[1], -self.v[2]],
            n: [self.n[0], -self.n[1], -self.n[2]],
        }
    }
    fn rot_y_180(self) -> Self {
        Self {
            page: self.page,
            u: [-self.u[0], self.u[1], -self.u[2]],
            v: [-self.v[0], self.v[1], -self.v[2]],
            n: [-self.n[0], self.n[1], -self.n[2]],
        }
    }
}

/// Extracts `(front_face, back_face)` in physical 3D sheet coordinates at physical grid position `(phys_col, row)`
/// (where `phys_col` on BACK is horizontally mirrored `cols - 1 - phys_col`).
fn physical_cell_faces(
    front: &SheetSide,
    back: &SheetSide,
    phys_col: usize,
    row: usize,
) -> (FaceFrame, FaceFrame) {
    let f_cell = front
        .cells
        .iter()
        .find(|c| c.col == phys_col && c.row == row)
        .expect("front cell");
    let b_col = front.cols - 1 - phys_col;
    let b_cell = back
        .cells
        .iter()
        .find(|c| c.col == b_col && c.row == row)
        .expect("back cell");

    let f_frame = if f_cell.rotate_180 {
        FaceFrame {
            page: f_cell.page,
            u: [-1, 0, 0],
            v: [0, -1, 0],
            n: [0, 0, 1],
        }
    } else {
        FaceFrame {
            page: f_cell.page,
            u: [1, 0, 0],
            v: [0, 1, 0],
            n: [0, 0, 1],
        }
    };
    let b_frame = if b_cell.rotate_180 {
        FaceFrame {
            page: b_cell.page,
            u: [1, 0, 0],
            v: [0, -1, 0],
            n: [0, 0, -1],
        }
    } else {
        FaceFrame {
            page: b_cell.page,
            u: [-1, 0, 0],
            v: [0, 1, 0],
            n: [0, 0, -1],
        }
    };
    (f_frame, b_frame)
}

/// Verifies a folded leaf `(f_a, f_b)` has one upright front-facing (`+z`) recto and one upright back-facing (`-z`) verso,
/// returning `(recto_page, verso_page)`.
fn read_upright_leaf(pair: (FaceFrame, FaceFrame)) -> (Option<usize>, Option<usize>) {
    let (a, b) = pair;
    let (recto, verso) = if a.n == [0, 0, 1] { (a, b) } else { (b, a) };
    assert_eq!(recto.u, [1, 0, 0], "recto u not upright right: {recto:?}");
    assert_eq!(recto.v, [0, 1, 0], "recto v not upright up: {recto:?}");
    assert_eq!(recto.n, [0, 0, 1], "recto n not +z: {recto:?}");
    assert_eq!(
        verso.u,
        [-1, 0, 0],
        "verso u not upright right when turned: {verso:?}"
    );
    assert_eq!(verso.v, [0, 1, 0], "verso v not upright up: {verso:?}");
    assert_eq!(verso.n, [0, 0, -1], "verso n not -z: {verso:?}");
    (recto.page, verso.page)
}

#[derive(Clone, Copy)]
enum FoldAxis {
    /// Mountain-fold top half behind bottom half along y = H/2 (R_x 180°).
    Horizontal,
    /// Mountain-fold outer vertical half behind inner vertical half along x = W/2 (R_y 180°):
    /// Left behind Right in LTR; Right behind Left in RTL.
    Vertical,
}

/// Literally folds a `rows × cols` sheet in 3D via a sequence of alternating right-angle mountain
/// folds, deriving stack order and face orientations directly from the 2D grid without any
/// hardcoded permutation table.
///
/// Asserts that:
/// - front and back faces of every physical cell share the same `leaf_depth`,
/// - every folded leaf's `leaf_depth` matches its derived stack depth `idx.min(n - 1 - idx)`,
/// - every recto/verso page stands upright after folding.
fn simulate_folded_sheet(
    front: &SheetSide,
    back: &SheetSide,
    dir: PageDirection,
    folds: &[FoldAxis],
) -> Vec<Option<usize>> {
    type FoldedLeaf = ((FaceFrame, FaceFrame), usize);
    let rows = front.rows;
    let cols = front.cols;
    // grid[r][c] is a front-to-back stack of (faces, leaf_depth).
    let mut grid: Vec<Vec<Vec<FoldedLeaf>>> = (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    let f_cell = front
                        .cells
                        .iter()
                        .find(|cell| cell.col == c && cell.row == r)
                        .expect("front cell");
                    let b_cell = back
                        .cells
                        .iter()
                        .find(|cell| cell.col == cols - 1 - c && cell.row == r)
                        .expect("back cell");
                    assert_eq!(
                        f_cell.leaf_depth, b_cell.leaf_depth,
                        "front/back leaf_depth mismatch at col={c}, row={r}"
                    );
                    vec![(physical_cell_faces(front, back, c, r), f_cell.leaf_depth)]
                })
                .collect()
        })
        .collect();

    for &axis in folds {
        let cur_rows = grid.len();
        let cur_cols = grid[0].len();
        match axis {
            FoldAxis::Horizontal => {
                assert_eq!(cur_rows % 2, 0);
                let half_r = cur_rows / 2;
                let mut next = vec![vec![Vec::new(); cur_cols]; half_r];
                for (r, next_row) in next.iter_mut().enumerate() {
                    let top_r = cur_rows - 1 - r;
                    for (c, next_cell) in next_row.iter_mut().enumerate() {
                        let mut stack = grid[r][c].clone();
                        for &((a, b), depth) in grid[top_r][c].iter().rev() {
                            stack.push(((a.rot_x_180(), b.rot_x_180()), depth));
                        }
                        *next_cell = stack;
                    }
                }
                grid = next;
            }
            FoldAxis::Vertical => {
                assert_eq!(cur_cols % 2, 0);
                let half_c = cur_cols / 2;
                let mut next = vec![vec![Vec::new(); half_c]; cur_rows];
                for (r, next_row) in next.iter_mut().enumerate() {
                    for (c_new, next_cell) in next_row.iter_mut().enumerate() {
                        let (front_c, back_c) = match dir {
                            PageDirection::Ltr => (half_c + c_new, half_c - 1 - c_new),
                            PageDirection::Rtl => (c_new, cur_cols - 1 - c_new),
                        };
                        let mut stack = grid[r][front_c].clone();
                        for &((a, b), depth) in grid[r][back_c].iter().rev() {
                            stack.push(((a.rot_y_180(), b.rot_y_180()), depth));
                        }
                        *next_cell = stack;
                    }
                }
                grid = next;
            }
        }
    }

    assert_eq!(grid.len(), 1);
    assert_eq!(grid[0].len(), 1);
    let leaves = &grid[0][0];
    let n_leaves = leaves.len();
    let mut pages = Vec::with_capacity(n_leaves * 2);
    for (idx, &(faces, depth)) in leaves.iter().enumerate() {
        let expected_depth = idx.min(n_leaves - 1 - idx);
        assert_eq!(
            depth, expected_depth,
            "folded leaf {idx}/{n_leaves} had leaf_depth={depth}, expected {expected_depth}"
        );
        let (r, v) = read_upright_leaf(faces);
        pages.push(r);
        pages.push(v);
    }
    pages
}

#[test]
fn folded_sheet_3d_physical_folding_invariants_all_formats_ltr_and_rtl() {
    for &format in &[
        ImpositionFormat::Folio,
        ImpositionFormat::Quarto,
        ImpositionFormat::Octavo,
        ImpositionFormat::Sextodecimo,
    ] {
        let pps = format.pages_per_sheet();
        let half = pps / 2;
        for &dir in &[PageDirection::Ltr, PageDirection::Rtl] {
            // The public planner joins the verified sequences for each signature.
            // Check the resulting stack and sheet addresses at every supported depth.
            let full = (1..=quire_core::model::MAX_SHEETS_PER_SIGNATURE).map(|k| (k * pps, k, 0));
            let padded = [1usize, 7, 8, 15, 16, 17, 29, 32, 41, 64, 73]
                .into_iter()
                .flat_map(|n| (1..=3).map(move |k| (n, k, 1)));
            for (logical_pages, target_sheets, flyleaves) in full.chain(padded) {
                let spec = ImpositionSpec {
                    format,
                    sheets_per_signature: target_sheets,
                    balance_signatures: true,
                    page_direction: dir,
                    front_flyleaves: flyleaves,
                    back_flyleaves: flyleaves,
                    blank_placement: BlankPlacement::Split,
                    ..Default::default()
                };
                let plan = plan_signatures_for_spec(logical_pages, &spec);
                if flyleaves == 0 {
                    assert_eq!(plan.sheets_per_sig, [target_sheets]);
                }
                assert_eq!(plan.pages_per_sheet, pps);
                let sides = build_sheet_sides(&plan, format, dir);
                assert_eq!(sides.len(), plan.total_sheets * 2);

                let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                let mut cursor = 0usize;
                for (sig_index, &k) in plan.sheets_per_sig.iter().enumerate() {
                    let sig_sides = &sides[cursor..cursor + k * 2];
                    cursor += k * 2;
                    let mut folded_sheets: Vec<Vec<Option<usize>>> = Vec::with_capacity(k);
                    for s in 0..k {
                        let front = &sig_sides[s * 2];
                        let back = &sig_sides[s * 2 + 1];
                        assert!(!front.is_back && back.is_back);
                        for side in [front, back] {
                            assert_eq!(
                                (side.sig_index, side.sheet_in_sig, side.sheets_in_sig),
                                (sig_index, s, k)
                            );
                        }
                        let folds: &[FoldAxis] = match format {
                            ImpositionFormat::Folio => &[FoldAxis::Vertical],
                            ImpositionFormat::Quarto => &[FoldAxis::Horizontal, FoldAxis::Vertical],
                            ImpositionFormat::Octavo => {
                                &[FoldAxis::Vertical, FoldAxis::Horizontal, FoldAxis::Vertical]
                            }
                            ImpositionFormat::Sextodecimo => &[
                                FoldAxis::Horizontal,
                                FoldAxis::Vertical,
                                FoldAxis::Horizontal,
                                FoldAxis::Vertical,
                            ],
                        };
                        let seq = simulate_folded_sheet(front, back, dir, folds);
                        assert_eq!(seq.len(), pps);
                        folded_sheets.push(seq);
                    }
                    // Nest sheets 0..k-1: first half outer->inner, second half inner->outer.
                    for seq in &folded_sheets {
                        assembled.extend_from_slice(&seq[..half]);
                    }
                    for seq in folded_sheets.iter().rev() {
                        assembled.extend_from_slice(&seq[half..]);
                    }
                }

                assert_eq!(assembled.len(), plan.padded_pages);
                let start = plan.front_flyleaf_pages + plan.leading_blank_pages;
                let end = start + logical_pages;
                for (pos, slot) in assembled.iter().enumerate() {
                    if pos >= start && pos < end {
                        assert_eq!(
                            *slot,
                            Some(pos - start),
                            "3D fold mismatch format={format:?} dir={dir:?} logical={logical_pages} k={target_sheets} pos={pos}"
                        );
                    } else {
                        assert_eq!(
                            *slot, None,
                            "expected blank/flyleaf at pos={pos} format={format:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn quarto_octavo_pdf_rendering_portrait_duplex_sewing_custom_sigs_and_per_sig_export() {
    // 1. Quarto A6 (105x148 mm) on Portrait A4 (210x297 mm) with LongEdge duplex (portrait book-turn -> upright back!),
    //    sewing marks with linen tapes, spine bounds marks, and fold marks.
    let a6_pdf = synthetic_pdf(24, 105.0, 148.0);
    let quarto_spec = ImpositionSpec {
        sheet_width_mm: 210.0,
        sheet_height_mm: 297.0,
        format: ImpositionFormat::Quarto,
        sheets_per_signature: 2,
        balance_signatures: false,
        flip_edge: FlipEdge::LongEdge,
        fold_marks: true,
        trim_marks: false,
        collation_marks: true,
        spine_bounds_marks: true,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::SignatureCenter,
            stations: 5,
            margin_mm: 12.0,
            tape_width_mm: 10.0,
            style: quire_core::impose::SewingMarkStyle::Crosshair,
        },
        printer_checked: true,
        ..Default::default()
    };
    let q_imp = impose_folio_pdf(&a6_pdf, &quarto_spec).expect("impose Quarto");
    assert_eq!(q_imp.plan.pages_per_sheet, 8);
    assert_eq!(q_imp.plan.sheets_per_sig, vec![2, 1]);
    assert_eq!(q_imp.output_pdf_pages, 6);
    assert!((q_imp.scale_factor - 1.0).abs() < 0.01);
    // The head lands at the horizontal fold, but the tail has only 0.5 mm of sheet.
    assert_eq!(q_imp.structured_warnings.len(), 1);
    assert_eq!(
        q_imp.structured_warnings[0].detail,
        Some(
            quire_core::diagnostics::WarningDetail::SpineBoundsSuppressed {
                head: false,
                tail: true,
            }
        )
    );
    assert!(
        !quarto_spec.back_needs_180_rotation(),
        "Portrait + LongEdge must NOT pre-rotate back 180°"
    );

    let q_doc = Document::load_mem(&q_imp.pdf_bytes).expect("parse Quarto PDF");
    let q_front1 = decode_page_ops(&q_doc, 1);
    let q_front2 = decode_page_ops(&q_doc, 3); // sheet 1 (innermost of 2-sheet sig 1): has SignatureCenter sewing marks!
    let q_back1 = decode_page_ops(&q_doc, 2);
    // A head-to-head pair uses a 180° turn, independent of number formatting.
    assert!(
        page_placements(&q_doc, 1)
            .iter()
            .any(|p| p.m[..4] == [-1., 0., 0., -1.]),
        "top row must rotate 180°: {q_front1}"
    );
    // Back side on Portrait + LongEdge must NOT have outer `-1 0 0 -1` page flip.
    assert!(
        !q_back1.starts_with("q\n-1 0 0 -1"),
        "Portrait LongEdge back should be upright: {q_back1}"
    );
    // Innermost sheet of Sig 1 (q_front2) draws 2 kettle holes + 3*2 tape holes = 8 sewing ticks (`0.35 w`).
    assert!(
        q_front2.contains("0.35 w"),
        "expected sewing marks on innermost Quarto sheet"
    );
    assert_eq!(
        q_front2.lines().filter(|l| l.contains(" re f")).count(),
        8,
        "5 stations with tape_width>0 must emit 2 kettle + 6 paired tape dots"
    );

    // Portrait + ShortEdge MUST pre-rotate back 180°.
    let portrait_short = ImpositionSpec {
        flip_edge: FlipEdge::ShortEdge,
        ..quarto_spec.clone()
    };
    assert!(portrait_short.back_needs_180_rotation());
    let ps_imp = impose_folio_pdf(&a6_pdf, &portrait_short).expect("portrait short-edge");
    let ps_doc = Document::load_mem(&ps_imp.pdf_bytes).unwrap();
    assert!(decode_page_ops(&ps_doc, 2).starts_with("q\n-1 0 0 -1"));

    // 2. Per-signature export: export ONLY Signature 2 (1 sheet = 2 sides) while keeping full plan metadata.
    let sig2 =
        impose_pdf_with_options(&a6_pdf, &quarto_spec, 0.105, Some(2)).expect("export sig 2");
    assert_eq!(sig2.output_pdf_pages, 2);
    assert_eq!(sig2.plan.sheets_per_sig, vec![2, 1]);
    assert!(impose_pdf_with_options(&a6_pdf, &quarto_spec, 0.105, Some(0)).is_err());
    assert!(impose_pdf_with_options(&a6_pdf, &quarto_spec, 0.105, Some(3)).is_err());

    // 3. Manual Duplex (reversed backs), FrontsOnly, BacksOnly + /ViewerPreferences /Duplex /Simplex.
    let manual_spec = ImpositionSpec {
        duplex_mode: DuplexMode::ManualDuplex,
        reverse_manual_backs: true,
        trim_marks: false,
        ..Default::default()
    };
    let a5_16 = synthetic_pdf(16, 148.0, 210.0);
    let m_imp = impose_folio_pdf(&a5_16, &manual_spec).expect("manual duplex");
    assert_eq!(m_imp.output_pdf_pages, 8);
    let m_doc = Document::load_mem(&m_imp.pdf_bytes).unwrap();
    let vp = m_doc
        .catalog()
        .unwrap()
        .get(b"ViewerPreferences")
        .unwrap()
        .as_dict()
        .unwrap();
    assert_eq!(vp.get(b"Duplex").unwrap().as_name().unwrap(), b"Simplex");

    let fronts_only = impose_folio_pdf(
        &a5_16,
        &ImpositionSpec {
            duplex_mode: DuplexMode::FrontsOnly,
            ..manual_spec.clone()
        },
    )
    .expect("fronts only");
    assert_eq!(fronts_only.output_pdf_pages, 4);

    let backs_only = impose_folio_pdf(
        &a5_16,
        &ImpositionSpec {
            duplex_mode: DuplexMode::BacksOnly,
            ..manual_spec
        },
    )
    .expect("backs only");
    assert_eq!(backs_only.output_pdf_pages, 4);

    // 4. Custom signatures (exact schedule + short schedule auto-extension warning) & page_range.
    let custom_spec = ImpositionSpec {
        custom_signatures: Some(vec![2, 1]),
        trim_marks: false,
        ..Default::default()
    };
    let c_imp = impose_folio_pdf(&a5_16, &custom_spec).expect("custom short sigs");
    // 16 pages = 4 folio sheets; [2, 1] sums to 3 -> auto-extended with [1] to [2, 1, 1] + warning!
    assert_eq!(c_imp.plan.sheets_per_sig, vec![2, 1, 1]);
    assert!(
        c_imp
            .warnings
            .iter()
            .any(|w| w.contains("custom_signatures sums to 3")),
        "expected custom_signatures extension warning, got {:?}",
        c_imp.warnings
    );

    assert_eq!(
        parse_page_range("1-4, 9-10", 16).unwrap(),
        vec![0, 1, 2, 3, 8, 9]
    );
    assert_eq!(parse_page_range("14-", 16).unwrap(), vec![13, 14, 15]);
    assert!(parse_page_range("0-4", 16).is_err());
    assert!(parse_page_range("8-4", 16).is_err());
    assert!(parse_page_range("1-17", 16).is_err());

    let range_spec = ImpositionSpec {
        page_range: Some("1-8".into()),
        sheets_per_signature: 2,
        trim_marks: false,
        ..Default::default()
    };
    let r_imp = impose_folio_pdf(&a5_16, &range_spec).expect("page range 1-8");
    assert_eq!(r_imp.plan.logical_pages, 8);
    assert_eq!(r_imp.plan.total_sheets, 2);
    assert_eq!(r_imp.output_pdf_pages, 4);

    // Document-level signature planning honors `page_range` identically to `impose_pdf`.
    let doc_plan = plan_signatures_for_document(16, &range_spec);
    assert_eq!(doc_plan, r_imp.plan);

    // Overlapping `page_range` emits an explicit duplicate-page warning.
    let overlap_imp = impose_folio_pdf(
        &a5_16,
        &ImpositionSpec {
            page_range: Some("1-4, 3-6".into()),
            trim_marks: false,
            ..Default::default()
        },
    )
    .expect("overlap page range");
    assert!(
        overlap_imp
            .warnings
            .iter()
            .any(|w| w.contains("duplicate page")),
        "expected duplicate page warning, got {:?}",
        overlap_imp.warnings
    );

    // Extra capacity can leave every face printed, even with two sheets to spare.
    for blank_placement in [
        BlankPlacement::AllAtFront,
        BlankPlacement::Split,
        BlankPlacement::AllAtBack,
    ] {
        let spec = ImpositionSpec {
            custom_signatures: Some(vec![4, 4, 4, 4]),
            blank_placement,
            ..Default::default()
        };
        let extra = impose_folio_pdf(&synthetic_pdf(56, 148., 210.), &spec).unwrap();
        assert_eq!(extra.plan.blank_pages, 8);
        let sides = build_sheet_sides(&extra.plan, spec.format, spec.page_direction);
        assert!(
            sides
                .iter()
                .all(|side| side.cells.iter().any(|cell| cell.page.is_some()))
        );
        assert!(extra.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(
                quire_core::diagnostics::WarningDetail::CustomSignaturesExtra {
                    requested_sheets: 16,
                    needed_sheets: 14,
                    extra_sheets: 2,
                    extra_blank_pages: 8,
                }
            )
        ) && w.message.contains("8 blank pages")
            && !w.message.contains("blank sheet")));
    }
    assert!(
        ImpositionSpec {
            custom_signatures: Some(vec![]),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert_eq!(sheet_size_slug(&quarto_spec), "a4-portrait");
    assert_eq!(sheet_size_slug(&ImpositionSpec::default()), "a4");

    // 5. Octavo + Fit scaling + sheet_margin_mm + Centered positioning (enlarges A7/small pages proportionally without warning).
    let tiny_pdf = synthetic_pdf(16, 60.0, 90.0);
    let oct_fit = ImpositionSpec {
        sheet_width_mm: 420.0,
        sheet_height_mm: 297.0,
        format: ImpositionFormat::Octavo,
        sheets_per_signature: 1,
        sheet_margin_mm: 5.0,
        scaling_mode: ScalingMode::Fit,
        page_positioning: PagePositioning::Centered,
        trim_marks: false,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::AllFolios,
            stations: 4,
            margin_mm: 10.0,
            tape_width_mm: 0.0,
            ..Default::default()
        },
        printer_checked: true,
        ..Default::default()
    };
    let o_imp = impose_folio_pdf(&tiny_pdf, &oct_fit).expect("impose Octavo Fit");
    assert_eq!(o_imp.plan.pages_per_sheet, 16);
    assert_eq!(o_imp.plan.total_sheets, 1);
    assert_eq!(o_imp.output_pdf_pages, 2);
    // Available cell: (420/4 - 5) = 100 mm × (297/2 - 5) = 143.5 mm -> scale = min(100/60, 143.5/90) = 1.5944
    assert!(
        o_imp.scale_factor > 1.5 && o_imp.scale_factor < 1.65,
        "Fit scaling must enlarge proportionally, got {}",
        o_imp.scale_factor
    );
    assert!(
        o_imp.warnings.is_empty(),
        "Fit mode must not emit Original-mode scale warnings: {:?}",
        o_imp.warnings
    );
}

#[test]
fn sewing_fit_is_shared_by_settings_preview_diagnostics_and_reprints() {
    use quire_core::diagnostics::{StructuredWarning, WarningCode};
    use quire_core::session::{ImpositionPatch, QuireSession, SewingMarksPatch};
    // Two near-boundary heights change the fit decision if rounded to tenths of
    // a millimetre. A mixed-size book keeps the same marks on its shorter sample.
    for (height, first_sheet_height, stations, outcomes) in [
        (210., 210., 9, &[(20., true), (25., false), (20., true)][..]),
        (91.66, 91.66, 4, &[(20., false)]),
        (112.245, 112.245, 5, &[(20., true)]),
        (25., 210., 5, &[(0., false)]),
        (210., 25., 5, &[(0., true)]),
    ] {
        let mut session = QuireSession::new();
        let source = synthetic_pdf_with_sizes(56, |i| {
            (148., if i < 4 { first_sheet_height } else { height })
        });
        let info = session
            .import_pdf(Some("folio.pdf"), source)
            .unwrap()
            .pdf_source
            .unwrap();
        let query = ImpositionPreviewQuery {
            logical_pages: Some(info.page_count),
            source_page_w_mm: Some(info.page_width_mm),
            source_page_h_mm: Some(info.page_height_mm),
            ..Default::default()
        };
        let warned = |warnings: &[StructuredWarning]| {
            warnings
                .iter()
                .filter(|w| w.code == WarningCode::SewingMarksSuppressed)
                .count()
        };
        for &(width, fits) in outcomes {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        custom_signatures: Some(Some(vec![4, 3, 3, 4])),
                        sewing_marks: Some(SewingMarksPatch {
                            mode: Some(SewingMarksMode::SpineOutside),
                            stations: Some(stations),
                            margin_mm: Some(15.),
                            tape_width_mm: Some(width),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )
                .unwrap();
            let preview = preview_imposition(&settings.imposition, &query).unwrap();
            let diagnostics = session.compile_and_inspect(1).unwrap();
            let imposed = session.impose_volume(1).unwrap();
            let reprint = session.impose_volume_signature(1, Some(2)).unwrap();
            for warnings in [
                &settings.structured_warnings,
                &preview.structured_warnings,
                &diagnostics.structured_warnings,
                &imposed.structured_warnings,
                &reprint.structured_warnings,
            ] {
                assert_eq!(warned(warnings), usize::from(!fits), "{warnings:?}");
            }
            assert_eq!(settings.imposition_summary.sewing_layout.is_some(), fits);
            let expected_holes = if !fits {
                0
            } else if width > 0. {
                stations * 2 - 2
            } else {
                stations
            };
            assert_eq!(preview.sheet.marks.sewing_dots.len(), expected_holes);
            let sample = session.export_test_print_pdf(1, None, 1, true).unwrap();
            for bytes in [&imposed.pdf_bytes, &reprint.pdf_bytes, &sample] {
                let doc = Document::load_mem(bytes).unwrap();
                let ops = decode_page_ops(&doc, 1);
                let holes: Vec<f64> = ops
                    .lines()
                    .filter(|l| l.contains(" cm 0.3 w "))
                    .map(|l| {
                        l.split_whitespace().nth(6).unwrap().parse::<f64>().unwrap() / MM_TO_PT
                    })
                    .collect();
                assert_eq!(holes.len(), expected_holes);
                for (y, dot) in holes.iter().zip(&preview.sheet.marks.sewing_dots) {
                    assert!((y - dot.y - dot.h * 0.5).abs() < 0.001);
                }
            }
        }
    }
}

#[test]
fn test_sheet_keeps_both_faces_without_changing_the_book_export_pass() {
    let mut session = quire_core::session::QuireSession::new();
    session
        .import_pdf(Some("sample.pdf"), synthetic_pdf(16, 148.0, 210.0))
        .unwrap();
    for mode in [
        DuplexMode::Duplex,
        DuplexMode::ManualDuplex,
        DuplexMode::FrontsOnly,
        DuplexMode::BacksOnly,
    ] {
        session
            .set_imposition(
                1,
                quire_core::session::ImpositionPatch {
                    duplex_mode: Some(mode),
                    ..Default::default()
                },
            )
            .unwrap();
        for page in [1, 2, 7, 16] {
            let sheet = session.export_test_print_pdf(1, None, page, true).unwrap();
            let doc = Document::load_mem(&sheet).unwrap();
            assert_eq!(doc.get_pages().len(), 2, "{mode:?}, page {page}");
        }
        assert_eq!(
            session
                .get_volume_settings(1)
                .unwrap()
                .imposition
                .duplex_mode,
            mode
        );
    }
}

#[test]
fn mark_appearance_styles_default_fold_off_test_print_and_signatures_zip() {
    use quire_core::impose::{MarkLineStyle, MarkTone, SewingMarkStyle, extract_pdf_pages};
    use std::io::Cursor;

    // Default fold_marks must now be false for cleaner home bookbinding output.
    let def = ImpositionSpec::default();
    assert!(!def.fold_marks, "fold_marks should default to false");
    assert_eq!(def.mark_tone, MarkTone::Black);
    assert_eq!(def.mark_line_style, MarkLineStyle::Solid);
    assert_eq!(def.sewing_marks.mode, SewingMarksMode::None);
    assert_eq!(def.sewing_marks.style, SewingMarkStyle::Ring);
    assert_eq!(def.sewing_marks.style, SewingMarkStyle::default());

    // LightGray + Dashed + MicroDot sewing marks emit exact gray stroke, dash pattern, and micro-dots.
    let a5_48 = synthetic_pdf(48, 148.0, 210.0);
    // New targets are solid outlines, even with dashed trim marks. The placement mode
    // decides which sheets get ink. Older projects can still request filled marks.
    for (style, rings, filled) in [
        (SewingMarkStyle::Ring, 5, 0),
        (SewingMarkStyle::Crosshair, 0, 5),
        (SewingMarkStyle::MicroDot, 0, 5),
        (SewingMarkStyle::Tick, 0, 0),
    ] {
        let spec = ImpositionSpec {
            mark_line_style: MarkLineStyle::Dashed,
            collation_marks: false,
            sewing_marks: SewingMarksSpec {
                mode: SewingMarksMode::SpineOutside,
                style,
                ..Default::default()
            },
            ..Default::default()
        };
        let out = impose_folio_pdf(&a5_48, &spec).unwrap();
        let pdf = Document::load_mem(&out.pdf_bytes).unwrap();
        let front = decode_page_ops(&pdf, 1);
        assert_eq!(front.matches(" c s Q").count(), rings, "{style:?}: {front}");
        assert_eq!(front.matches(" re f").count(), filled, "{style:?}");
        if rings > 0 {
            assert!(front.contains("[] 0 d"));
            assert!(!decode_page_ops(&pdf, 2).contains(" c s Q"));
        }
    }
    let styled_spec = ImpositionSpec {
        fold_marks: true,
        collation_marks: true,
        mark_tone: MarkTone::LightGray,
        mark_line_style: MarkLineStyle::Dashed,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::SpineOutside,
            stations: 4,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            style: SewingMarkStyle::MicroDot,
        },
        ..Default::default()
    };
    let styled_imp = impose_folio_pdf(&a5_48, &styled_spec).expect("styled impose");
    let styled_doc = Document::load_mem(&styled_imp.pdf_bytes).expect("parse styled PDF");
    let ops = decode_page_ops(&styled_doc, 1);
    assert!(
        ops.contains("0.62 0.62 0.62 RG") && ops.contains("[2.5 2] 0 d"),
        "expected LightGray stroke & Dashed line style in ops:\n{ops}"
    );

    // Tick-only sewing marks emit crisp horizontal ticks without center squares.
    let tick_spec = ImpositionSpec {
        fold_marks: false,
        collation_marks: false,
        mark_tone: MarkTone::DarkGray,
        mark_line_style: MarkLineStyle::Dotted,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::SpineOutside,
            stations: 3,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            style: SewingMarkStyle::Tick,
        },
        ..Default::default()
    };
    let tick_imp = impose_folio_pdf(&a5_48, &tick_spec).expect("tick impose");
    let tick_doc = Document::load_mem(&tick_imp.pdf_bytes).expect("parse tick PDF");
    let tick_ops = decode_page_ops(&tick_doc, 1);
    assert!(
        tick_ops.contains("0.35 0.35 0.35 RG")
            && tick_ops.contains("0.3 w")
            && !tick_ops.contains(" re f"),
        "Tick sewing marks must emit hairline ticks without filled squares:\n{tick_ops}"
    );

    // Single-page extraction produces a valid 1-page PDF.
    let single = extract_pdf_pages(&a5_48, &[5]).expect("extract page 5");
    let single_doc = Document::load_mem(&single).expect("parse single page PDF");
    assert_eq!(single_doc.get_pages().len(), 1);

    // QuireSession: export_all_signatures_zip & export_test_print_pdf on PDF project (48 pp = 3 sigs).
    let mut session = quire_core::session::QuireSession::new();
    session
        .import_pdf(Some("monograph.pdf"), a5_48)
        .expect("import PDF");
    let (zip_bytes, sig_count) = session
        .export_all_signatures_zip(1)
        .expect("export all signatures zip");
    assert_eq!(sig_count, 3);
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).expect("parse signatures zip");
    assert_eq!(archive.len(), 3);
    for i in 0..3 {
        let f = archive.by_index(i).unwrap();
        let entry_name = f.name().expect("valid zip entry name");
        assert!(
            entry_name.ends_with(".pdf"),
            "unexpected zip entry: {entry_name}"
        );
        assert!(f.size() > 100);
    }

    let test_single = session
        .export_test_print_pdf(1, None, 3, false)
        .expect("single page test print");
    assert_eq!(
        Document::load_mem(&test_single).unwrap().get_pages().len(),
        1
    );

    let test_sheet = session
        .export_test_print_pdf(1, None, 3, true)
        .expect("imposed 1-sheet test print");
    assert_eq!(
        Document::load_mem(&test_sheet).unwrap().get_pages().len(),
        2
    );

    // Out-of-range page, PDF node_id test print, and duplicate extraction pages are rejected.
    assert!(session.export_test_print_pdf(1, None, 0, false).is_err());
    assert!(session.export_test_print_pdf(1, None, 999, false).is_err());
    let pdf_node_err = session
        .export_test_print_pdf(1, Some(quire_core::model::NodeId(1)), 1, false)
        .expect_err("node_id test print must be rejected on PDF projects");
    assert!(
        matches!(
            pdf_node_err,
            quire_core::error::SessionError::UnsupportedForPdf(_)
        ),
        "expected UnsupportedForPdf, got {pdf_node_err:?}"
    );
    assert_eq!(
        pdf_node_err.code(),
        quire_core::error::ErrorCode::UnsupportedForPdf
    );
    assert!(extract_pdf_pages(&test_sheet, &[1, 1]).is_err());
}

#[test]
fn sewing_stations_on_a_fully_blank_sheet_side_line_up_with_filled_signatures() {
    // 100 pages in Uniform 4-sheet folio signatures: the last signature holds 4 content pages,
    // so the back of its innermost sheet (sig-local pages 7-10) carries no page at all.
    let pdf = synthetic_pdf(100, 127.0, 203.0);
    let spec = ImpositionSpec {
        sheet_width_mm: 297.0,
        sheet_height_mm: 210.0,
        sheet_margin_mm: 0.0,
        format: ImpositionFormat::Folio,
        sheets_per_signature: 4,
        uniform_signatures: true,
        balance_signatures: false,
        fold_marks: false,
        trim_marks: false,
        collation_marks: false,
        spine_bounds_marks: false,
        sewing_marks: SewingMarksSpec {
            mode: SewingMarksMode::SignatureCenter,
            stations: 2,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let imp = impose_folio_pdf(&pdf, &spec).expect("impose");
    assert_eq!(imp.plan.sheets_per_sig, vec![4; 7]);
    let doc = Document::load_mem(&imp.pdf_bytes).expect("parse");
    let stations = |page: u32| -> Vec<String> {
        decode_page_ops(&doc, page)
            .lines()
            // Each hollow station uses a local origin at its center.
            .filter(|line| line.starts_with("q 1 0 0 1 ") && line.contains(" cm 0.3 w "))
            .map(str::to_owned)
            .collect()
    };
    // Duplex sides interleave front/back: the innermost back of signature k is page 8k.
    let filled = stations(8);
    let blank = stations(56);
    assert_eq!(filled.len(), 2, "expected 2 kettle stations: {filled:?}");
    assert_eq!(
        blank, filled,
        "stations on the blank innermost back must sit where every other signature has them"
    );
}

/// One `q x y w h re W n a b c d e f cm /Name Do Q` page placement read back from a sheet side.
struct Placement {
    name: String,
    clip: [f64; 4],
    m: [f64; 6],
}

fn page_placements(doc: &Document, page_num: u32) -> Vec<Placement> {
    decode_page_ops(doc, page_num)
        .lines()
        .filter(|l| l.contains(" Do Q") && l.contains(" re W n "))
        .map(|l| {
            let tokens: Vec<&str> = l.split_whitespace().collect();
            let num = |i: usize| tokens[i].parse::<f64>().expect("number");
            // q x y w h re W n a b c d e f cm /Name Do Q
            Placement {
                name: tokens[15].trim_start_matches('/').to_string(),
                clip: [num(1), num(2), num(3), num(4)],
                m: [num(8), num(9), num(10), num(11), num(12), num(13)],
            }
        })
        .collect()
}

/// The side-level matrix of a sheet side: the bare `a b c d e f cm` line that `render.rs` writes
/// before any page placement (a back's offset or 180° turn). Identity when the side has none.
fn side_matrix(doc: &Document, page_num: u32) -> [f64; 6] {
    decode_page_ops(doc, page_num)
        .lines()
        .take_while(|l| !l.contains(" Do Q"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|t| t.len() == 7 && t[6] == "cm")
        .map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |t| {
            std::array::from_fn(|i| t[i].parse::<f64>().expect("number"))
        })
}

/// Bounding box `[x0, y0, x1, y1]` of a `w × h` form placed by matrix `m`.
fn placed_bbox(m: &[f64; 6], w: f64, h: f64) -> [f64; 4] {
    let pts = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)]
        .map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let xs = pts.map(|p| p.0);
    let ys = pts.map(|p| p.1);
    [
        xs.iter().copied().fold(f64::INFINITY, f64::min),
        ys.iter().copied().fold(f64::INFINITY, f64::min),
        xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// Asserts the placed page stays inside its cell, allowing `slack_pt` (creep pushes pages
/// across the spine fold on purpose; the clip trims that overhang).
fn assert_inside_clip(p: &Placement, w: f64, h: f64, slack_pt: f64) {
    let [x0, y0, x1, y1] = placed_bbox(&p.m, w, h);
    let [cx, cy, cw, ch] = p.clip;
    let e = 0.6 + slack_pt;
    assert!(
        x0 >= cx - e && y0 >= cy - e && x1 <= cx + cw + e && y1 <= cy + ch + e,
        "/{} lands at [{x0:.1} {y0:.1} {x1:.1} {y1:.1}] outside its cell [{cx:.1} {cy:.1} {:.1} {:.1}]",
        p.name,
        cx + cw,
        cy + ch
    );
}

/// `1` when the placement turns the page 90° clockwise on the sheet, `-1` counter-clockwise,
/// `2` for 180°, and `0` when it stays upright.
fn quarter_turn(m: &[f64; 6]) -> i8 {
    match (m[0].signum(), m[1].signum(), m[0].abs() > 1e-6) {
        (s, _, true) if s > 0.0 => 0,
        (_, _, true) => 2,
        (_, b, false) if b < 0.0 => 1,
        _ => -1,
    }
}

#[test]
fn source_rotation_turns_landscape_pdf_pages_to_print_one_to_one() {
    // A landscape 210×148 mm PDF on the default A4 Folio (148.5×210 mm portrait cells).
    let (src_w, src_h) = (210.0 * MM_TO_PT, 148.0 * MM_TO_PT);
    let pdf = synthetic_pdf(4, 210.0, 148.0);

    let upright = impose_folio_pdf(&pdf, &ImpositionSpec::default()).expect("impose none");
    assert!(
        (upright.scale_factor - 148.5 / 210.0).abs() < 0.001,
        "unturned landscape pages shrink to ~70.7% (got {})",
        upright.scale_factor
    );
    assert!(upright.warnings.iter().any(|w| w.contains("scaled down")));

    let turned_spec = ImpositionSpec {
        source_rotation: SourceRotation::Cw90,
        ..Default::default()
    };
    let turned = impose_folio_pdf(&pdf, &turned_spec).expect("impose cw90");
    assert!(
        (turned.scale_factor - 1.0).abs() < 0.001,
        "turned pages print 1:1 (got {})",
        turned.scale_factor
    );
    assert!(!turned.warnings.iter().any(|w| w.contains("scaled down")));
    let doc = Document::load_mem(&turned.pdf_bytes).expect("parse");
    for side in 1..=2 {
        for p in page_placements(&doc, side) {
            assert_eq!(quarter_turn(&p.m), 1, "cw90 turns /{} clockwise", p.name);
            assert_inside_clip(&p, src_w, src_h, 0.0);
        }
    }

    // 4 pages LTR Folio: front [4 | 1], back [2 | 3]; the A4 landscape short-edge back is upright.
    for (rotation, odd_turn) in [
        (SourceRotation::OddCwEvenCcw, 1),
        (SourceRotation::OddCcwEvenCw, -1),
    ] {
        let spec = ImpositionSpec {
            source_rotation: rotation,
            flip_edge: FlipEdge::ShortEdge,
            ..Default::default()
        };
        let imp = impose_folio_pdf(&pdf, &spec).expect("impose odd/even");
        assert!((imp.scale_factor - 1.0).abs() < 0.001);
        let doc = Document::load_mem(&imp.pdf_bytes).expect("parse");
        for (side, left_page, right_page) in [(1u32, 4usize, 1usize), (2, 2, 3)] {
            for p in page_placements(&doc, side) {
                let page = if p.name == "PL" {
                    left_page
                } else {
                    right_page
                };
                let expected = if page % 2 == 1 { odd_turn } else { -odd_turn };
                assert_eq!(
                    quarter_turn(&p.m),
                    expected,
                    "{rotation:?}: source page {page} on side {side} (/{})",
                    p.name
                );
                assert_inside_clip(&p, src_w, src_h, 0.0);
            }
        }
    }
}

#[test]
fn source_rotation_composes_with_head_to_head_rows_back_turns_creep_and_rtl() {
    // Portrait A6 pages on landscape Quarto cells (148.5×105 mm): a quarter turn prints 1:1.
    let (src_w, src_h) = (105.0 * MM_TO_PT, 148.0 * MM_TO_PT);
    let pdf = synthetic_pdf(16, 105.0, 148.0);
    for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
        for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
            for page_positioning in [PagePositioning::SpineAligned, PagePositioning::Centered] {
                let spec = ImpositionSpec {
                    format: ImpositionFormat::Quarto,
                    sheets_per_signature: 2,
                    source_rotation: SourceRotation::Ccw90,
                    creep_mm: 0.5,
                    back_offset_x_mm: 1.0,
                    page_direction,
                    flip_edge,
                    page_positioning,
                    ..Default::default()
                };
                let imp = impose_folio_pdf(&pdf, &spec).expect("impose quarto ccw90");
                assert!((imp.scale_factor - 1.0).abs() < 0.001);
                let doc = Document::load_mem(&imp.pdf_bytes).expect("parse");
                let sides = doc.get_pages().len() as u32;
                for side in 1..=sides {
                    let placements = page_placements(&doc, side);
                    assert_eq!(placements.len(), 4);
                    for p in &placements {
                        // The clip rectangle is drawn in the side's frame; a back turned 180°
                        // also turns its clip, so the page stays inside the same cell.
                        assert_inside_clip(p, src_w, src_h, 0.5 * MM_TO_PT);
                        let bottom_row = p.clip[1] < 1.0;
                        let expected = if bottom_row { -1 } else { 1 };
                        assert_eq!(
                            quarter_turn(&p.m),
                            expected,
                            "{page_direction:?} {flip_edge:?} {page_positioning:?}: head-to-head row turns the ccw page to cw"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn source_rotation_defaults_to_none_for_specs_saved_before_it_existed() {
    let mut json = serde_json::to_value(ImpositionSpec::default()).expect("serialize");
    assert_eq!(json["source_rotation"], "none");
    json.as_object_mut().unwrap().remove("source_rotation");
    let old: ImpositionSpec = serde_json::from_value(json).expect("old spec loads");
    assert_eq!(old.source_rotation, SourceRotation::None);
    for (raw, value) in [
        ("cw90", SourceRotation::Cw90),
        ("ccw90", SourceRotation::Ccw90),
        ("odd_cw_even_ccw", SourceRotation::OddCwEvenCcw),
        ("odd_ccw_even_cw", SourceRotation::OddCcwEvenCw),
    ] {
        assert_eq!(serde_json::to_value(value).unwrap(), raw);
    }
}

#[test]
fn preview_imposition_matches_imposed_pdf_cell_geometry_across_formats() {
    // Build a 64-page A6 portrait PDF (105×148 mm) that fits Folio, Quarto, Octavo, and Sextodecimo.
    let page_w_mm = 105.0;
    let page_h_mm = 148.0;
    let src_w_pt = page_w_mm * MM_TO_PT;
    let src_h_pt = page_h_mm * MM_TO_PT;
    let pdf = synthetic_pdf(64, page_w_mm, page_h_mm);

    for (format, sheet_w_mm, sheet_h_mm) in [
        (ImpositionFormat::Folio, 297.0, 210.0),
        (ImpositionFormat::Quarto, 297.0, 420.0),
        (ImpositionFormat::Octavo, 594.0, 420.0),
        (ImpositionFormat::Sextodecimo, 594.0, 840.0),
    ] {
        for page_direction in [PageDirection::Ltr, PageDirection::Rtl] {
            for page_positioning in [PagePositioning::SpineAligned, PagePositioning::Centered] {
                let spec = ImpositionSpec {
                    sheet_width_mm: sheet_w_mm,
                    sheet_height_mm: sheet_h_mm,
                    format,
                    sheets_per_signature: 2,
                    creep_mm: 1.4,
                    sheet_margin_mm: 6.0,
                    page_direction,
                    page_positioning,
                    ..Default::default()
                };
                let imposed = impose_folio_pdf(&pdf, &spec).expect("impose");
                let doc = Document::load_mem(&imposed.pdf_bytes).expect("parse imposed");

                // Check inner sheet (sheet_in_sig = 1, where per-leaf creep is active) on both front and back.
                for (is_back, pdf_page_1based) in [(false, 3u32), (true, 4u32)] {
                    let preview = preview_imposition(
                        &spec,
                        &ImpositionPreviewQuery {
                            is_back,
                            sheet_in_sig: Some(1),
                            sig_index: Some(0),
                            sheet_target: None,
                            logical_pages: Some(64),
                            source_page_w_mm: Some(page_w_mm),
                            source_page_h_mm: Some(page_h_mm),
                            upright_source: true,
                            caliper_mm: Some(0.105),
                            margin_inner_mm: None,
                            margin_outer_mm: None,
                            include_light_table: false,
                        },
                    )
                    .expect("preview");
                    let placements = page_placements(&doc, pdf_page_1based);
                    assert_eq!(
                        placements.len(),
                        preview.sheet.cells.len(),
                        "{format:?} {page_direction:?} {page_positioning:?} back={is_back}"
                    );
                    for (pl, cell) in placements.iter().zip(preview.sheet.cells.iter()) {
                        let [bx0, by0, bx1, by1] = placed_bbox(&pl.m, src_w_pt, src_h_pt);
                        // Intersect PDF bbox with cell clip, matching preview cell box.
                        let cx0 = bx0.max(pl.clip[0]) / MM_TO_PT;
                        let cy0 = by0.max(pl.clip[1]) / MM_TO_PT;
                        let cx1 = bx1.min(pl.clip[0] + pl.clip[2]) / MM_TO_PT;
                        let cy1 = by1.min(pl.clip[1] + pl.clip[3]) / MM_TO_PT;
                        assert!(
                            (cx0 - cell.x).abs() < 0.02
                                && (cy0 - cell.y).abs() < 0.02
                                && ((cx1 - cx0) - cell.w).abs() < 0.02
                                && ((cy1 - cy0) - cell.h).abs() < 0.02,
                            "PDF vs preview mismatch ({format:?} {page_direction:?} {page_positioning:?} back={is_back} col={} row={}): pdf=({cx0:.3},{cy0:.3},{:.3},{:.3}) preview=({:.3},{:.3},{:.3},{:.3})",
                            cell.col,
                            cell.row,
                            cx1 - cx0,
                            cy1 - cy0,
                            cell.x,
                            cell.y,
                            cell.w,
                            cell.h,
                        );
                    }
                }
            }
        }
    }
}

const ALL_FORMATS: [ImpositionFormat; 4] = [
    ImpositionFormat::Folio,
    ImpositionFormat::Quarto,
    ImpositionFormat::Octavo,
    ImpositionFormat::Sextodecimo,
];

#[test]
fn bifolium_creep_ladder_gives_every_cell_its_creep() {
    for format in ALL_FORMATS {
        let pps = format.pages_per_sheet();
        let layers = format.spine_fold_layers();
        for (sheets, custom) in [(1, None), (2, None), (4, None), (4, Some(vec![4, 2]))] {
            let spec = ImpositionSpec {
                sheet_width_mm: 420.0,
                sheet_height_mm: 297.0,
                format,
                sheets_per_signature: sheets,
                custom_signatures: custom.clone(),
                creep_mode: CreepMode::Manual,
                creep_mm: 0.9,
                ..Default::default()
            };
            let logical_pages = custom
                .as_ref()
                .map_or(2 * sheets, |c| c.iter().sum::<usize>())
                * pps;
            let query = |sig_index: usize, sheet_in_sig: usize, is_back: bool| {
                preview_imposition(
                    &spec,
                    &ImpositionPreviewQuery {
                        is_back,
                        sheet_in_sig: Some(sheet_in_sig),
                        sig_index: Some(sig_index),
                        logical_pages: Some(logical_pages),
                        ..Default::default()
                    },
                )
                .expect("preview")
            };
            let first = query(0, 0, false);
            let plan = &first.plan;
            let max_sheets = plan.sheets_per_sig.iter().copied().max().unwrap();
            let ladder = &first.bifolium_creep_mm;
            let ctx = format!("{format:?} sheets={sheets} custom={custom:?}");
            assert_eq!(ladder.len(), max_sheets * layers, "{ctx}");
            assert_eq!(ladder[0], 0.0, "{ctx}");
            // One bifolium has nothing to creep around, so effective_creep_mm is also 0.
            if ladder.len() == 1 {
                assert_eq!(first.summary.effective_creep_mm, 0.0, "{ctx}");
            }
            assert!(
                (ladder[ladder.len() - 1] - first.summary.effective_creep_mm).abs() < 1e-9,
                "{ctx}: ladder {ladder:?}"
            );
            for (sig_index, &k) in plan.sheets_per_sig.iter().enumerate() {
                for sheet_in_sig in 0..k {
                    for is_back in [false, true] {
                        let preview = query(sig_index, sheet_in_sig, is_back);
                        assert_eq!(&preview.bifolium_creep_mm, ladder, "{ctx}");
                        for cell in &preview.sheet.cells {
                            let want = ladder[cell.bifolium];
                            assert!(
                                (cell.creep_dx_mm.abs() - want).abs() < 1e-9,
                                "{ctx} sig={sig_index} sheet={sheet_in_sig} back={is_back} page {}: |{}| != ladder[{}] = {want}",
                                cell.label,
                                cell.creep_dx_mm,
                                cell.bifolium
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Rectangles `[x, y, w, h]` that match one to one within `eps`.
fn same_rect_set(a: &[[f64; 4]], b: &[[f64; 4]], eps: f64) -> bool {
    let mut left: Vec<[f64; 4]> = b.to_vec();
    a.len() == b.len()
        && a.iter().all(|r| {
            left.iter()
                .position(|o| r.iter().zip(o).all(|(p, q)| (p - q).abs() < eps))
                .map(|i| left.swap_remove(i))
                .is_some()
        })
}

#[test]
fn light_table_back_registers_with_the_front_at_zero_offset() {
    for format in ALL_FORMATS {
        for (sheet_w_mm, sheet_h_mm) in [(420.0, 297.0), (297.0, 420.0)] {
            for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
                for page_positioning in [PagePositioning::SpineAligned, PagePositioning::Centered] {
                    let spec = ImpositionSpec {
                        sheet_width_mm: sheet_w_mm,
                        sheet_height_mm: sheet_h_mm,
                        format,
                        sheets_per_signature: 2,
                        creep_mode: CreepMode::Manual,
                        creep_mm: 0.9,
                        sheet_margin_mm: 6.0,
                        flip_edge,
                        page_positioning,
                        ..Default::default()
                    };
                    let ctx = format!(
                        "{format:?} {sheet_w_mm}x{sheet_h_mm} {flip_edge:?} {page_positioning:?}"
                    );
                    for sheet_in_sig in [0, 1] {
                        let mut seen: Option<Vec<[f64; 4]>> = None;
                        for is_back in [false, true] {
                            let preview = preview_imposition(
                                &spec,
                                &ImpositionPreviewQuery {
                                    is_back,
                                    sheet_in_sig: Some(sheet_in_sig),
                                    logical_pages: Some(2 * format.pages_per_sheet()),
                                    include_light_table: true,
                                    ..Default::default()
                                },
                            )
                            .expect("preview");
                            let table = preview.light_table.expect("light table");
                            let front: Vec<[f64; 4]> = table
                                .front
                                .cells
                                .iter()
                                .map(|c| [c.x, c.y, c.w, c.h])
                                .collect();
                            let back: Vec<[f64; 4]> =
                                table.back.iter().map(|c| [c.x, c.y, c.w, c.h]).collect();
                            assert!(!table.front.rotate_180, "{ctx}: front face is upright");
                            assert!(
                                same_rect_set(&front, &back, 1e-6),
                                "{ctx} sheet={sheet_in_sig} back={is_back}:\nfront {front:?}\nback  {back:?}"
                            );
                            // The table shows the same sheet whichever side the query names.
                            if let Some(prev) = &seen {
                                assert!(same_rect_set(prev, &back, 1e-9), "{ctx}");
                            }
                            seen = Some(back);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn light_table_back_matches_the_exported_pdf() {
    let (page_w_mm, page_h_mm) = (90.0, 130.0);
    let (src_w_pt, src_h_pt) = (page_w_mm * MM_TO_PT, page_h_mm * MM_TO_PT);
    for format in [ImpositionFormat::Folio, ImpositionFormat::Quarto] {
        let pages = 2 * format.pages_per_sheet();
        let pdf = synthetic_pdf(pages, page_w_mm, page_h_mm);
        for (sheet_w_mm, sheet_h_mm) in [(420.0, 297.0), (297.0, 420.0)] {
            for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
                for (off_x, off_y, centre_x, centre_y) in [
                    (1.5, -1.0, 0.0, 0.0),
                    (-1.5, 1.0, 0.0, 0.0),
                    (1.5, -1.0, 1.25, -0.75),
                ] {
                    let spec = ImpositionSpec {
                        sheet_width_mm: sheet_w_mm,
                        sheet_height_mm: sheet_h_mm,
                        format,
                        sheets_per_signature: 2,
                        creep_mode: CreepMode::Manual,
                        creep_mm: 0.9,
                        sheet_margin_mm: 6.0,
                        flip_edge,
                        duplex_mode: DuplexMode::Duplex,
                        back_offset_x_mm: off_x,
                        back_offset_y_mm: off_y,
                        print_offset_x_mm: centre_x,
                        print_offset_y_mm: centre_y,
                        ..Default::default()
                    };
                    let ctx = format!(
                        "{format:?} {sheet_w_mm}x{sheet_h_mm} {flip_edge:?} offset ({off_x}, {off_y}) centre ({centre_x}, {centre_y})"
                    );
                    let preview = preview_imposition(
                        &spec,
                        &ImpositionPreviewQuery {
                            logical_pages: Some(pages),
                            source_page_w_mm: Some(page_w_mm),
                            source_page_h_mm: Some(page_h_mm),
                            upright_source: true,
                            include_light_table: true,
                            ..Default::default()
                        },
                    )
                    .expect("preview");
                    let table = preview.light_table.expect("light table");
                    let turned = preview.summary.back_needs_180;
                    assert_eq!((table.front.off_x, table.front.off_y), (centre_x, centre_y));
                    assert_eq!(
                        (table.back_off_x, table.back_off_y),
                        spec.side_offset_mm(true),
                        "{ctx}"
                    );

                    let doc = Document::load_mem(&impose_folio_pdf(&pdf, &spec).unwrap().pdf_bytes)
                        .expect("parse");
                    // Page 2 is the back of the outer sheet of signature 1 in duplex order.
                    let s = side_matrix(&doc, 2);
                    let placements = page_placements(&doc, 2);
                    assert_eq!(placements.len(), table.back.len(), "{ctx}");
                    let (sheet_w_pt, sheet_h_pt) = (sheet_w_mm * MM_TO_PT, sheet_h_mm * MM_TO_PT);
                    for (pl, cell) in placements.iter().zip(&table.back) {
                        let [bx0, by0, bx1, by1] = placed_bbox(&pl.m, src_w_pt, src_h_pt);
                        let (cx0, cy0) = (bx0.max(pl.clip[0]), by0.max(pl.clip[1]));
                        let (cx1, cy1) = (
                            bx1.min(pl.clip[0] + pl.clip[2]),
                            by1.min(pl.clip[1] + pl.clip[3]),
                        );
                        // Side matrix into PDF page space, then the printer's turn over its axis
                        // as seen from the front face.
                        let to_view = |x: f64, y: f64| {
                            let (px, py) = (s[0] * x + s[2] * y + s[4], s[1] * x + s[3] * y + s[5]);
                            if turned {
                                (px, sheet_h_pt - py)
                            } else {
                                (sheet_w_pt - px, py)
                            }
                        };
                        let (ax, ay) = to_view(cx0, cy0);
                        let (bx, by) = to_view(cx1, cy1);
                        let got = [
                            ax.min(bx) / MM_TO_PT,
                            ay.min(by) / MM_TO_PT,
                            (ax - bx).abs() / MM_TO_PT,
                            (ay - by).abs() / MM_TO_PT,
                        ];
                        let want = [
                            cell.x + table.back_off_x * table.shift_per_offset_x,
                            cell.y + table.back_off_y * table.shift_per_offset_y,
                            cell.w,
                            cell.h,
                        ];
                        assert!(
                            got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 0.02),
                            "{ctx} page {} (/{}):\npdf     {got:.3?}\npreview {want:.3?}",
                            cell.label,
                            pl.name
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn per_leaf_creep_shifts_nested_bifolia_proportionally_and_registers_back_to_back() {
    use quire_core::impose::suggested_creep_mm;

    // 1. `suggested_creep_mm` accounts for every nested bifolium inside multi-fold sheets.
    assert!((suggested_creep_mm(0.1, 1, ImpositionFormat::Folio) - 0.0).abs() < 1e-9);
    assert!((suggested_creep_mm(0.1, 4, ImpositionFormat::Folio) - 0.3).abs() < 1e-9);
    assert!((suggested_creep_mm(0.1, 1, ImpositionFormat::Quarto) - 0.1).abs() < 1e-9);
    assert!((suggested_creep_mm(0.1, 4, ImpositionFormat::Quarto) - 0.7).abs() < 1e-9);
    assert!((suggested_creep_mm(0.1, 1, ImpositionFormat::Octavo) - 0.3).abs() < 1e-9);
    assert!((suggested_creep_mm(0.1, 1, ImpositionFormat::Sextodecimo) - 0.7).abs() < 1e-9);

    // 2. Even on a 1-sheet Quarto/Octavo/Sextodecimo signature, inner folded leaves shift toward
    //    their spine proportional to `leaf_depth`, and front & back of every physical leaf shift
    //    equally in opposite X directions so both sides register back-to-back.
    let page_w_mm = 90.0;
    let page_h_mm = 130.0;
    let src_w_pt = page_w_mm * MM_TO_PT;
    let src_h_pt = page_h_mm * MM_TO_PT;
    let creep_mm = 2.1;

    for (format, sheet_w_mm, sheet_h_mm, pages) in [
        (ImpositionFormat::Quarto, 297.0, 420.0, 8usize),
        (ImpositionFormat::Octavo, 594.0, 420.0, 16usize),
        (ImpositionFormat::Sextodecimo, 594.0, 840.0, 32usize),
    ] {
        let pdf = synthetic_pdf(pages, page_w_mm, page_h_mm);
        let base_spec = ImpositionSpec {
            sheet_width_mm: sheet_w_mm,
            sheet_height_mm: sheet_h_mm,
            format,
            sheets_per_signature: 1,
            creep_mm: 0.0,
            page_positioning: PagePositioning::Centered,
            ..Default::default()
        };
        let creep_spec = ImpositionSpec {
            creep_mm,
            ..base_spec.clone()
        };
        let base_doc =
            Document::load_mem(&impose_folio_pdf(&pdf, &base_spec).unwrap().pdf_bytes).unwrap();
        let creep_doc =
            Document::load_mem(&impose_folio_pdf(&pdf, &creep_spec).unwrap().pdf_bytes).unwrap();

        let plan = plan_signatures_for_spec(pages, &creep_spec);
        let sides = build_sheet_sides(&plan, format, PageDirection::Ltr);
        let layers = format.spine_fold_layers();

        for (side_idx, side) in sides.iter().enumerate() {
            let base_pls = page_placements(&base_doc, (side_idx + 1) as u32);
            let creep_pls = page_placements(&creep_doc, (side_idx + 1) as u32);
            assert_eq!(base_pls.len(), side.cells.len());
            assert_eq!(creep_pls.len(), side.cells.len());

            for ((cell, bpl), cpl) in side.cells.iter().zip(base_pls.iter()).zip(creep_pls.iter()) {
                let b_box = placed_bbox(&bpl.m, src_w_pt, src_h_pt);
                let c_box = placed_bbox(&cpl.m, src_w_pt, src_h_pt);
                let dx_mm = (c_box[0] - b_box[0]) / MM_TO_PT;
                let expected_mag = creep_mm * cell.leaf_depth as f64 / (layers - 1) as f64;
                let expected_dx = if cell.col.is_multiple_of(2) {
                    expected_mag
                } else {
                    -expected_mag
                };
                assert!(
                    (dx_mm - expected_dx).abs() < 0.01,
                    "{format:?} side={side_idx} col={} row={} depth={}: expected dx={expected_dx:.3} mm, got {dx_mm:.3} mm",
                    cell.col,
                    cell.row,
                    cell.leaf_depth
                );
            }
        }
    }

    // 3. Multi-sheet Quarto (k=2 -> 4 nested bifolia): sheet 0 depths [0,1] and sheet 1 depths [0,1]
    //    step strictly as [0/3, 1/3, 2/3, 3/3] of `creep_mm`.
    let q16 = synthetic_pdf(16, page_w_mm, page_h_mm);
    let q_base = ImpositionSpec {
        sheet_width_mm: 297.0,
        sheet_height_mm: 420.0,
        format: ImpositionFormat::Quarto,
        sheets_per_signature: 2,
        creep_mm: 0.0,
        page_positioning: PagePositioning::Centered,
        ..Default::default()
    };
    let q_creep = ImpositionSpec {
        creep_mm: 3.0,
        ..q_base.clone()
    };
    let base_doc = Document::load_mem(&impose_folio_pdf(&q16, &q_base).unwrap().pdf_bytes).unwrap();
    let creep_doc =
        Document::load_mem(&impose_folio_pdf(&q16, &q_creep).unwrap().pdf_bytes).unwrap();
    let plan = plan_signatures_for_spec(16, &q_creep);
    let sides = build_sheet_sides(&plan, ImpositionFormat::Quarto, PageDirection::Ltr);
    let mut observed_mags: Vec<f64> = Vec::new();
    for (side_idx, side) in sides.iter().enumerate() {
        if side.is_back {
            continue;
        }
        let base_pls = page_placements(&base_doc, (side_idx + 1) as u32);
        let creep_pls = page_placements(&creep_doc, (side_idx + 1) as u32);
        for ((cell, bpl), cpl) in side.cells.iter().zip(base_pls.iter()).zip(creep_pls.iter()) {
            if cell.col == 1 {
                let dx = (placed_bbox(&bpl.m, src_w_pt, src_h_pt)[0]
                    - placed_bbox(&cpl.m, src_w_pt, src_h_pt)[0])
                    / MM_TO_PT;
                observed_mags.push(dx);
            }
        }
    }
    observed_mags.sort_by(|a, b| a.total_cmp(b));
    for (got, want) in observed_mags.iter().zip([0.0, 1.0, 2.0, 3.0]) {
        assert!(
            (got - want).abs() < 0.01,
            "expected {want} mm, got {got} mm"
        );
    }
}

#[test]
fn imposed_test_print_scales_creep_to_outer_sheet() {
    // Octavo 4 sheets/sig = 16 bifolia (15 intervals), 64 pp total.
    // With creep_mm = 2.25 mm -> 0.15 mm per bifolium.
    // The real outer sheet (sheet 0, depths 0..=3) spans 0.00..=0.45 mm.
    // A 1-sheet imposed test print must reproduce that 0.00..=0.45 mm creep
    // instead of collapsing all 2.25 mm into a single sheet!
    let page_w_mm = 80.0;
    let page_h_mm = 110.0;
    let src_w_pt = page_w_mm * MM_TO_PT;
    let src_h_pt = page_h_mm * MM_TO_PT;
    let pdf64 = synthetic_pdf(64, page_w_mm, page_h_mm);

    let mut session_zero = quire_core::session::QuireSession::new();
    session_zero
        .import_pdf(Some("octavo-zero.pdf"), pdf64.clone())
        .expect("import zero-creep pdf");
    let base_patch = quire_core::session::ImpositionPatch {
        sheet_width_mm: Some(420.0),
        sheet_height_mm: Some(297.0),
        format: Some(ImpositionFormat::Octavo),
        sheets_per_signature: Some(4),
        creep_mm: Some(0.0),
        page_positioning: Some(PagePositioning::Centered),
        ..Default::default()
    };
    session_zero
        .set_imposition(1, base_patch.clone())
        .expect("set zero creep");
    let test_zero_doc = Document::load_mem(
        &session_zero
            .export_test_print_pdf(1, None, 1, true)
            .expect("zero-creep test sheet"),
    )
    .unwrap();

    let mut session_creep = quire_core::session::QuireSession::new();
    session_creep
        .import_pdf(Some("octavo-creep.pdf"), pdf64)
        .expect("import creep pdf");
    let creep_patch = quire_core::session::ImpositionPatch {
        creep_mm: Some(2.25),
        ..base_patch.clone()
    };
    session_creep
        .set_imposition(1, creep_patch)
        .expect("set creep");
    let test_creep_doc = Document::load_mem(
        &session_creep
            .export_test_print_pdf(1, None, 1, true)
            .expect("creep test sheet"),
    )
    .unwrap();

    // Auto creep at a 0.15 mm caliper is the same 0.15 mm per bifolium, so its test sheet
    // must match the manual 2.25 mm one although the stored `creep_mm` stays 0.
    let mut session_auto = quire_core::session::QuireSession::new();
    session_auto
        .import_pdf(
            Some("octavo-auto.pdf"),
            synthetic_pdf(64, page_w_mm, page_h_mm),
        )
        .expect("import auto-creep pdf");
    let auto_view = session_auto
        .set_imposition(
            1,
            quire_core::session::ImpositionPatch {
                creep_mode: Some(CreepMode::Auto),
                paper_caliper_mm: Some(0.15),
                ..base_patch
            },
        )
        .expect("set auto creep");
    assert_eq!(auto_view.imposition.creep_mm, 0.0);
    assert!((auto_view.imposition_summary.effective_creep_mm - 2.25).abs() < 1e-9);
    assert!((auto_view.imposition_summary.creep_step_mm - 0.15).abs() < 1e-9);
    let test_auto_doc = Document::load_mem(
        &session_auto
            .export_test_print_pdf(1, None, 1, true)
            .expect("auto-creep test sheet"),
    )
    .unwrap();

    let zero_pls = page_placements(&test_zero_doc, 1);
    assert_eq!(zero_pls.len(), 8);
    for (name, doc) in [("manual", &test_creep_doc), ("auto", &test_auto_doc)] {
        let creep_pls = page_placements(doc, 1);
        assert_eq!(creep_pls.len(), 8);
        let mut mags: Vec<f64> = zero_pls
            .iter()
            .zip(creep_pls.iter())
            .map(|(z, c)| {
                (placed_bbox(&c.m, src_w_pt, src_h_pt)[0]
                    - placed_bbox(&z.m, src_w_pt, src_h_pt)[0])
                    .abs()
                    / MM_TO_PT
            })
            .collect();
        mags.sort_by(|a, b| a.total_cmp(b));
        // 4 leaf depths on the front side, each appearing twice (left & right of its spine fold):
        let expected = [0.0, 0.0, 0.15, 0.15, 0.30, 0.30, 0.45, 0.45];
        for (got, want) in mags.iter().zip(expected) {
            assert!(
                (got - want).abs() < 0.01,
                "{name} test-print creep shift mismatch: expected {want:.3} mm, got {got:.3} mm (all={mags:?})"
            );
        }
    }
}

/// Creep the paper physically needs for the page at 1-based `label` of a `sig_pages`-page
/// signature: leaves `l` and `leaves - 1 - l` are one bifolium, nested `min` of the two deep.
fn bifolium_depth(label: usize, sig_pages: usize) -> usize {
    let leaf = (label - 1) / 2;
    leaf.min(sig_pages / 2 - 1 - leaf)
}

#[test]
fn per_cell_creep_follows_bifolium_nesting_in_multi_sheet_octavo_and_sextodecimo() {
    let page_w_mm = 60.0;
    let page_h_mm = 90.0;
    let src_w_pt = page_w_mm * MM_TO_PT;
    let src_h_pt = page_h_mm * MM_TO_PT;
    let creep_mm = 3.1;

    for (format, sheet_w_mm, sheet_h_mm, sheets) in [
        (ImpositionFormat::Octavo, 594.0, 420.0, 2usize),
        (ImpositionFormat::Octavo, 594.0, 420.0, 3),
        (ImpositionFormat::Sextodecimo, 594.0, 840.0, 2),
    ] {
        let sig_pages = sheets * format.pages_per_sheet();
        let bifolia = sheets * format.spine_fold_layers();
        let step = creep_mm / (bifolia - 1) as f64;
        let pdf = synthetic_pdf(sig_pages, page_w_mm, page_h_mm);
        let spec = ImpositionSpec {
            sheet_width_mm: sheet_w_mm,
            sheet_height_mm: sheet_h_mm,
            format,
            sheets_per_signature: sheets,
            creep_mm,
            page_positioning: PagePositioning::Centered,
            ..Default::default()
        };
        let flat_spec = ImpositionSpec {
            creep_mm: 0.0,
            ..spec.clone()
        };
        let doc = Document::load_mem(&impose_folio_pdf(&pdf, &spec).unwrap().pdf_bytes).unwrap();
        let flat_doc =
            Document::load_mem(&impose_folio_pdf(&pdf, &flat_spec).unwrap().pdf_bytes).unwrap();

        let mut cells_per_depth = vec![0usize; bifolia];
        for sheet_in_sig in 0..sheets {
            for is_back in [false, true] {
                let preview = preview_imposition(
                    &spec,
                    &ImpositionPreviewQuery {
                        is_back,
                        sheet_in_sig: Some(sheet_in_sig),
                        logical_pages: Some(sig_pages),
                        source_page_w_mm: Some(page_w_mm),
                        source_page_h_mm: Some(page_h_mm),
                        upright_source: true,
                        ..Default::default()
                    },
                )
                .expect("preview");
                assert!((preview.summary.effective_creep_mm - creep_mm).abs() < 1e-9);
                assert!((preview.summary.creep_step_mm - step).abs() < 1e-9);

                let pdf_page = (sheet_in_sig * 2 + usize::from(is_back) + 1) as u32;
                let pls = page_placements(&doc, pdf_page);
                let flat_pls = page_placements(&flat_doc, pdf_page);
                assert_eq!(pls.len(), preview.sheet.cells.len());
                for ((cell, pl), flat) in preview.sheet.cells.iter().zip(&pls).zip(&flat_pls) {
                    let depth = bifolium_depth(cell.label, sig_pages);
                    cells_per_depth[depth] += 1;
                    // Even columns bind on their right edge, so creep moves them right.
                    let toward_spine = if cell.col.is_multiple_of(2) {
                        cell.creep_dx_mm
                    } else {
                        -cell.creep_dx_mm
                    };
                    assert!(
                        (toward_spine - step * depth as f64).abs() < 1e-9,
                        "{format:?} k={sheets} sheet={sheet_in_sig} back={is_back} page {}: creep {} mm toward the spine, expected {} mm",
                        cell.label,
                        toward_spine,
                        step * depth as f64
                    );
                    // The PDF moves the page by the same signed amount.
                    let dx_mm = (placed_bbox(&pl.m, src_w_pt, src_h_pt)[0]
                        - placed_bbox(&flat.m, src_w_pt, src_h_pt)[0])
                        / MM_TO_PT;
                    assert!(
                        (dx_mm - cell.creep_dx_mm).abs() < 0.001,
                        "{format:?} k={sheets} page {}: PDF shift {dx_mm:.4} mm vs cell creep {:.4} mm",
                        cell.label,
                        cell.creep_dx_mm
                    );
                    // `page_w` is the placed width before clipping: the PDF's own width.
                    let bbox = placed_bbox(&pl.m, src_w_pt, src_h_pt);
                    let placed_w_mm = (bbox[2] - bbox[0]) / MM_TO_PT;
                    assert!(
                        (placed_w_mm - cell.page_w).abs() < 0.001,
                        "{format:?} k={sheets} page {}: PDF width {placed_w_mm:.4} mm vs page_w {:.4} mm",
                        cell.label,
                        cell.page_w
                    );
                    assert!(
                        cell.w <= cell.page_w + 1e-9,
                        "{format:?} page {}: clipped width exceeds page_w",
                        cell.label
                    );
                    // Clipping to the cell hides at most the page's own creep.
                    let clipped = cell.x - cell.page_x;
                    assert!(
                        (-1e-9..=cell.creep_dx_mm.abs() + 1e-9).contains(&clipped),
                        "{format:?} k={sheets} page {}: x {:.4} vs unclipped {:.4}",
                        cell.label,
                        cell.x,
                        cell.page_x
                    );
                }
            }
        }
        // Every bifolium has two leaves with two faces each.
        assert_eq!(cells_per_depth, vec![4; bifolia], "{format:?} k={sheets}");
    }
}

#[test]
fn auto_creep_follows_caliper_format_and_sheets_per_signature() {
    let caliper = 0.12;
    let pdf = synthetic_pdf(128, 60.0, 90.0);

    for (format, sheets, bifolia) in [
        (ImpositionFormat::Folio, 1usize, 1usize),
        (ImpositionFormat::Folio, 4, 4),
        (ImpositionFormat::Quarto, 4, 8),
        (ImpositionFormat::Octavo, 2, 8),
        (ImpositionFormat::Octavo, 4, 16),
        (ImpositionFormat::Sextodecimo, 2, 16),
    ] {
        let total = caliper * (bifolia - 1) as f64;
        let auto = ImpositionSpec {
            sheet_width_mm: 594.0,
            sheet_height_mm: 840.0,
            format,
            sheets_per_signature: sheets,
            creep_mode: CreepMode::Auto,
            // A stale manual value must not leak into auto output.
            creep_mm: 9.0,
            ..Default::default()
        };
        let manual = ImpositionSpec {
            creep_mode: CreepMode::Manual,
            creep_mm: total,
            ..auto.clone()
        };
        assert!((effective_creep_mm(&auto, caliper, sheets) - total).abs() < 1e-9);

        let query = ImpositionPreviewQuery {
            sheet_in_sig: Some(sheets - 1),
            logical_pages: Some(128),
            source_page_w_mm: Some(60.0),
            source_page_h_mm: Some(90.0),
            upright_source: true,
            caliper_mm: Some(caliper),
            ..Default::default()
        };
        let auto_preview = preview_imposition(&auto, &query).expect("auto preview");
        let manual_preview = preview_imposition(&manual, &query).expect("manual preview");
        assert!((auto_preview.summary.effective_creep_mm - total).abs() < 1e-9);
        if bifolia > 1 {
            assert!((auto_preview.summary.creep_step_mm - caliper).abs() < 1e-9);
        }
        for (a, m) in auto_preview
            .sheet
            .cells
            .iter()
            .zip(&manual_preview.sheet.cells)
        {
            assert!((a.creep_dx_mm - m.creep_dx_mm).abs() < 1e-9 && (a.x - m.x).abs() < 1e-9);
        }

        let auto_doc = Document::load_mem(
            &impose_pdf_with_options(&pdf, &auto, caliper, None)
                .unwrap()
                .pdf_bytes,
        )
        .unwrap();
        let manual_doc =
            Document::load_mem(&impose_folio_pdf(&pdf, &manual).unwrap().pdf_bytes).unwrap();
        let last_front = (sheets * 2 - 1) as u32;
        for (a, m) in page_placements(&auto_doc, last_front)
            .iter()
            .zip(&page_placements(&manual_doc, last_front))
        {
            assert!(
                (a.m[4] - m.m[4]).abs() < 1e-3,
                "{format:?} k={sheets}: auto PDF x {} vs manual {}",
                a.m[4],
                m.m[4]
            );
        }
    }

    // The auto total never exceeds the manual `creep_mm` maximum.
    let thick = ImpositionSpec {
        format: ImpositionFormat::Sextodecimo,
        creep_mode: CreepMode::Auto,
        ..Default::default()
    };
    assert_eq!(effective_creep_mm(&thick, 0.4, 64), 15.0);
}

#[test]
fn auto_creep_recomputes_when_the_session_changes_format_sheets_or_caliper() {
    use quire_core::session::{ImpositionPatch, QuireSession};

    let mut session = QuireSession::new();
    session
        .import_pdf(Some("auto.pdf"), synthetic_pdf(128, 60.0, 90.0))
        .expect("import pdf");
    let mut effective = |patch: ImpositionPatch| {
        session
            .set_imposition(1, patch)
            .expect("set imposition")
            .imposition_summary
            .effective_creep_mm
    };

    let folio_4 = effective(ImpositionPatch {
        sheet_width_mm: Some(594.0),
        sheet_height_mm: Some(840.0),
        sheets_per_signature: Some(4),
        creep_mode: Some(CreepMode::Auto),
        paper_caliper_mm: Some(0.1),
        ..Default::default()
    });
    assert!((folio_4 - 0.3).abs() < 1e-9);
    let octavo_4 = effective(ImpositionPatch {
        format: Some(ImpositionFormat::Octavo),
        ..Default::default()
    });
    assert!((octavo_4 - 1.5).abs() < 1e-9);
    let octavo_2 = effective(ImpositionPatch {
        sheets_per_signature: Some(2),
        ..Default::default()
    });
    assert!((octavo_2 - 0.7).abs() < 1e-9);
    let octavo_2_thick = effective(ImpositionPatch {
        paper_caliper_mm: Some(0.2),
        ..Default::default()
    });
    assert!((octavo_2_thick - 1.4).abs() < 1e-9);
    let manual = effective(ImpositionPatch {
        creep_mode: Some(CreepMode::Manual),
        creep_mm: Some(0.5),
        ..Default::default()
    });
    assert!((manual - 0.5).abs() < 1e-9);
}

#[test]
fn creep_mode_defaults_to_manual_for_specs_saved_before_it_existed() {
    let mut json = serde_json::to_value(ImpositionSpec {
        creep_mm: 1.2,
        ..Default::default()
    })
    .expect("serialize");
    assert_eq!(json["creep_mode"], "manual");
    json.as_object_mut().unwrap().remove("creep_mode");
    let old: ImpositionSpec = serde_json::from_value(json).expect("old spec loads");
    assert_eq!(old.creep_mode, CreepMode::Manual);
    assert_eq!(effective_creep_mm(&old, 0.3, 8), 1.2);
    assert_eq!(serde_json::to_value(CreepMode::Auto).unwrap(), "auto");
}

#[test]
fn preview_reports_creep_excessive_against_the_inner_margin() {
    use quire_core::diagnostics::WarningCode;

    let spec = ImpositionSpec {
        format: ImpositionFormat::Octavo,
        sheet_width_mm: 594.0,
        sheet_height_mm: 420.0,
        sheets_per_signature: 4,
        creep_mode: CreepMode::Auto,
        printer_checked: true,
        ..Default::default()
    };
    let codes = |caliper_mm: f64, margin_inner_mm: Option<f64>| -> Vec<WarningCode> {
        preview_imposition(
            &spec,
            &ImpositionPreviewQuery {
                logical_pages: Some(64),
                caliper_mm: Some(caliper_mm),
                margin_inner_mm,
                ..Default::default()
            },
        )
        .expect("preview")
        .structured_warnings
        .iter()
        .map(|w| w.code)
        .collect()
    };
    // 16 bifolia: 0.4 mm caliper gives 6 mm of creep, 0.1 mm gives 1.5 mm.
    assert_eq!(codes(0.4, Some(7.0)), vec![WarningCode::CreepExcessive]);
    assert_eq!(codes(0.1, Some(7.0)), vec![]);
    assert_eq!(codes(0.4, None), vec![]);
    assert!(
        preview_imposition(
            &spec,
            &ImpositionPreviewQuery {
                margin_inner_mm: Some(f64::NAN),
                ..Default::default()
            },
        )
        .is_err()
    );
}

/// A thickness a book refuses to save still previews with its own geometry, and is named as
/// preview-only, whether the pages come from a book or from the query alone.
#[test]
fn a_preview_marks_exactly_the_paper_thickness_a_book_cannot_save() {
    use quire_core::command::{CoreCommand, CoreOutput, PreviewImpositionArgs};
    use quire_core::diagnostics::WarningDetail;
    use quire_core::model::bounds::BOUNDS;
    use quire_core::session::{ImpositionPatch, QuireSession};

    let (saved, trial) = (
        BOUNDS.imposition.paper_caliper_mm,
        BOUNDS.imposition.preview_caliper_mm,
    );
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("stock.pdf"), synthetic_pdf(32, 148.0, 210.0))
        .expect("import");
    let spec = ImpositionSpec {
        creep_mode: CreepMode::Auto,
        sheets_per_signature: 4,
        ..Default::default()
    };
    let calipers = [
        trial.min,
        saved.min - 0.001,
        saved.min,
        saved.default,
        saved.max,
        saved.max + 0.001,
        0.6,
        trial.max,
    ];
    for caliper in calipers {
        let refused = session
            .set_imposition(
                1,
                ImpositionPatch {
                    paper_caliper_mm: Some(caliper),
                    ..Default::default()
                },
            )
            .is_err();
        for source_volume_id in [None, Some(1)] {
            let args = PreviewImpositionArgs {
                spec: spec.clone(),
                query: ImpositionPreviewQuery {
                    logical_pages: Some(32),
                    caliper_mm: Some(caliper),
                    ..Default::default()
                },
                source_volume_id,
            };
            let CoreOutput::ImpositionPreview(preview) = session
                .execute(CoreCommand::PreviewImposition(Box::new(args)))
                .expect("preview")
            else {
                panic!("preview_imposition returned another output");
            };
            let marked: Vec<_> = preview
                .structured_warnings
                .iter()
                .filter_map(|w| match w.detail {
                    Some(WarningDetail::CaliperPreviewOnly {
                        caliper_mm,
                        min_mm,
                        max_mm,
                    }) => Some((caliper_mm, min_mm, max_mm)),
                    _ => None,
                })
                .collect();
            let expected: Vec<_> = refused
                .then_some((caliper, saved.min, saved.max))
                .into_iter()
                .collect();
            let case = format!("{caliper} mm, source {source_volume_id:?}");
            assert_eq!(marked, expected, "{case}");
            assert!(
                (preview.summary.effective_creep_mm - caliper * 3.0).abs() < 1e-9,
                "{case}: {}",
                preview.summary.effective_creep_mm
            );
        }
    }
}

#[test]
fn spine_tick_summary_flag_matches_the_ticks_the_outer_front_prints() {
    // A5 pages fill an A4 folio's height, so both trim edges sit on the sheet edge; on A3 they
    // leave room above and below for both ticks.
    for (sheet_w, sheet_h, suppressed) in [(297.0, 210.0, true), (420.0, 297.0, false)] {
        let spec = ImpositionSpec {
            sheet_width_mm: sheet_w,
            sheet_height_mm: sheet_h,
            spine_bounds_marks: true,
            ..Default::default()
        };
        let preview = preview_imposition(
            &spec,
            &ImpositionPreviewQuery {
                logical_pages: Some(16),
                source_page_w_mm: Some(148.0),
                source_page_h_mm: Some(210.0),
                upright_source: true,
                ..Default::default()
            },
        )
        .expect("preview");
        assert_eq!(
            preview.summary.spine_bounds_suppressed, suppressed,
            "{sheet_w}x{sheet_h}"
        );
        let ticks = preview.sheet.marks.spine_bounds.len();
        assert_eq!(ticks == 0, suppressed, "{sheet_w}x{sheet_h}: {ticks} ticks");
    }
}

#[test]
fn single_bifolium_manual_creep_reports_zero_effective_creep_and_no_warning() {
    let spec = ImpositionSpec {
        format: ImpositionFormat::Folio,
        sheets_per_signature: 1,
        creep_mode: CreepMode::Manual,
        creep_mm: 12.0,
        printer_checked: true,
        ..Default::default()
    };
    let preview = preview_imposition(
        &spec,
        &ImpositionPreviewQuery {
            logical_pages: Some(16),
            margin_inner_mm: Some(12.0),
            ..Default::default()
        },
    )
    .expect("preview");
    assert_eq!(preview.summary.effective_creep_mm, 0.0);
    assert_eq!(preview.summary.creep_step_mm, 0.0);
    assert_eq!(preview.bifolium_creep_mm, vec![0.0]);
    assert!(
        preview.structured_warnings.is_empty(),
        "single bifolium must not emit creep_excessive: {:?}",
        preview.structured_warnings
    );
}

#[test]
fn whole_leaf_leading_blanks_and_landscape_quarto_structured_core_diagnostics() {
    use quire_core::diagnostics::WarningCode;
    use quire_core::diagnostics::WarningDetail;

    // 1. AllAtFront on 9 logical pages (Folio, 3 sheets = 12 padded, 3 blanks) puts one whole
    //    blank leaf before page 1 and the leftover blank page at the back, so page 1 stays on a
    //    recto and no imposition diagnostic fires.
    let front_blank_spec = ImpositionSpec {
        format: ImpositionFormat::Folio,
        sheets_per_signature: 4,
        blank_placement: BlankPlacement::AllAtFront,
        printer_checked: true,
        ..Default::default()
    };
    let plan = plan_signatures_for_document(9, &front_blank_spec);
    assert_eq!(
        (plan.leading_blank_pages, plan.trailing_blank_pages),
        (2, 1)
    );
    let preview_front = preview_imposition(
        &front_blank_spec,
        &ImpositionPreviewQuery {
            logical_pages: Some(9),
            ..Default::default()
        },
    )
    .expect("preview front blanks");
    assert_eq!(preview_front.plan, plan);
    assert!(
        preview_front.structured_warnings.is_empty(),
        "{:?}",
        preview_front.structured_warnings
    );

    // 2. Quarto & Sextodecimo on a landscape A4 sheet with portrait pages emit SheetOrientationMismatch;
    //    portrait A4 sheet or Folio do not.
    for format in [ImpositionFormat::Quarto, ImpositionFormat::Sextodecimo] {
        let landscape_spec = ImpositionSpec {
            format,
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            ..Default::default()
        };
        let preview_mis = preview_imposition(
            &landscape_spec,
            &ImpositionPreviewQuery {
                logical_pages: Some(32),
                source_page_w_mm: Some(105.0),
                source_page_h_mm: Some(148.0),
                upright_source: true,
                ..Default::default()
            },
        )
        .expect("preview landscape quarto/16-up");
        assert!(
            preview_mis.structured_warnings.iter().any(|w| {
                w.code == WarningCode::SheetOrientationMismatch
                    && matches!(
                        w.detail,
                        Some(WarningDetail::SheetOrientationMismatch { format: f, .. }) if f == format
                    )
            }),
            "expected SheetOrientationMismatch for {format:?}: {:?}",
            preview_mis.structured_warnings
        );

        let portrait_spec = ImpositionSpec {
            sheet_width_mm: 210.0,
            sheet_height_mm: 297.0,
            ..landscape_spec.clone()
        };
        let preview_ok = preview_imposition(
            &portrait_spec,
            &ImpositionPreviewQuery {
                logical_pages: Some(32),
                source_page_w_mm: Some(105.0),
                source_page_h_mm: Some(148.0),
                upright_source: true,
                ..Default::default()
            },
        )
        .expect("preview portrait quarto/16-up");
        assert!(
            !preview_ok
                .structured_warnings
                .iter()
                .any(|w| w.code == WarningCode::SheetOrientationMismatch),
            "portrait sheet must not emit SheetOrientationMismatch: {:?}",
            preview_ok.structured_warnings
        );
    }

    // 3. Rendered PDF imposition of the same 9 pages + AllAtFront reports the same clean plan,
    //    and out-of-range signature_index maps to `ErrorCode::InvalidInput`.
    let pdf = synthetic_pdf(9, 148.0, 210.0);
    let imp = impose_folio_pdf(&pdf, &front_blank_spec).expect("impose front blanks");
    assert_eq!(imp.plan, plan);
    assert!(
        imp.structured_warnings.is_empty(),
        "{:?}",
        imp.structured_warnings
    );
    assert_eq!(
        imp.warnings,
        imp.structured_warnings
            .iter()
            .map(|w| w.message.clone())
            .collect::<Vec<_>>(),
        "string warnings must be the structured messages"
    );

    let mut session = quire_core::session::QuireSession::new();
    session.import_pdf(Some("sample.pdf"), pdf).unwrap();

    let zero_err = session
        .impose_volume_signature(1, Some(0))
        .err()
        .expect("signature_index=0 must fail");
    let zero_structured = zero_err.to_structured();
    assert_eq!(
        zero_structured.code,
        quire_core::error::ErrorCode::InvalidInput
    );
    assert_eq!(
        zero_structured.reason,
        Some(quire_core::error::ErrorReason::SignatureIndexMin)
    );

    let over_err = session
        .impose_volume_signature(1, Some(99))
        .err()
        .expect("signature_index=99 must fail");
    let over_structured = over_err.to_structured();
    assert_eq!(
        over_structured.code,
        quire_core::error::ErrorCode::InvalidInput
    );
    assert_eq!(
        over_structured.range,
        Some(quire_core::error::RangeViolation {
            field: "signature_index".into(),
            min: 1.0,
            max: 1.0,
            unit: None,
            got: 99.0,
        }),
        "upper-bound signature_index failure must populate structured range details: {over_structured:?}"
    );
}

mod binding;
mod fold_fit;
mod marks;
mod mixed_marks;
mod placement;
mod placement_warnings;
mod print_offset;
mod print_settings;
mod printer_check;
mod selected_geometry;
mod selection;
mod units;
