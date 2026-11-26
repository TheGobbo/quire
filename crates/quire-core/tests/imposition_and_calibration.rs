use lopdf::{Dictionary, Document, Object, Stream};
use quire_core::impose::{
    BlankPlacement, FlipEdge, ImpositionSpec, build_folio_sides, build_folio_sides_with_direction,
    generate_calibration_sheet_pdf, impose_folio_pdf, plan_signatures, plan_signatures_for_spec,
};
use quire_core::model::PageDirection;

const MM_TO_PT: f64 = 72.0 / 25.4;

/// Builds a minimal synthetic multi-page PDF of given trim size (`w_mm x h_mm`).
fn synthetic_pdf(page_count: usize, w_mm: f64, h_mm: f64) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let w = (w_mm * MM_TO_PT) as f32;
    let h = (h_mm * MM_TO_PT) as f32;
    let mut kids = Vec::with_capacity(page_count);
    for idx in 0..page_count {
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

/// Physical folding invariant: stack `k` sheets of a signature (sheet 0 outermost, sheet `k-1` innermost),
/// fold in half so Front is outside and Back is inside, then read pages front-to-back.
/// The physical sequence MUST equal `0, 1, ..., logical_pages - 1` followed solely by blanks!
#[test]
fn folio_sheet_order_physical_folding_invariant_across_page_counts() {
    for &logical_pages in &[1usize, 4, 8, 9, 34, 39, 50] {
        for &target_sheets in &[1usize, 2, 4, 6] {
            for &balance in &[false, true] {
                let plan = plan_signatures(logical_pages, target_sheets, balance);
                let sides = build_folio_sides(&plan);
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
                        let front = sig_sides[s * 2];
                        let back = sig_sides[s * 2 + 1];
                        assert!(!front.is_back && back.is_back);
                        sig_reading.push(front.right_page);
                        sig_reading.push(back.left_page);
                    }
                    // Second half of signature (inner -> outer): Back-Right, Front-Left.
                    for s in (0..k).rev() {
                        let front = sig_sides[s * 2];
                        let back = sig_sides[s * 2 + 1];
                        sig_reading.push(back.right_page);
                        sig_reading.push(front.left_page);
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

    // With trim_marks disabled, 1:1 A5 on A4 produces zero warnings.
    let no_trim = ImpositionSpec {
        trim_marks: false,
        ..spec.clone()
    };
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
        back_ops.contains("(+5mm)")
            && back_ops.contains("(+10mm +X)")
            && back_ops.contains("(+10mm +Y)"),
        "graduated ±5/±10mm +X/+Y axes must live on BACK for zero mental mirroring"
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
        long_front.contains("LONG-EDGE") && long_front.contains("like a book page"),
        "LongEdge calibration sheet must instruct turning horizontally like a book page (since PDF back is pre-rotated 180 deg), got:\n{long_front}"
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
                let sides = build_folio_sides_with_direction(&plan, PageDirection::Rtl);
                assert_eq!(sides.len(), plan.total_sheets * 2);

                let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                let mut side_cursor = 0usize;
                for &k in &plan.sheets_per_sig {
                    let sig_sides = &sides[side_cursor..side_cursor + k * 2];
                    side_cursor += k * 2;
                    let mut sig_reading = Vec::with_capacity(k * 4);
                    // Right-bound first half (outer -> inner): Front-Left, Back-Right.
                    for s in 0..k {
                        let front = sig_sides[s * 2];
                        let back = sig_sides[s * 2 + 1];
                        assert!(!front.is_back && back.is_back);
                        sig_reading.push(front.left_page);
                        sig_reading.push(back.right_page);
                    }
                    // Right-bound second half (inner -> outer): Back-Left, Front-Right.
                    for s in (0..k).rev() {
                        let front = sig_sides[s * 2];
                        let back = sig_sides[s * 2 + 1];
                        sig_reading.push(back.left_page);
                        sig_reading.push(front.right_page);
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

                    let sides = build_folio_sides_with_direction(&plan, PageDirection::Ltr);
                    let mut assembled: Vec<Option<usize>> = Vec::with_capacity(plan.padded_pages);
                    let mut side_cursor = 0usize;
                    for &k in &plan.sheets_per_sig {
                        let sig_sides = &sides[side_cursor..side_cursor + k * 2];
                        side_cursor += k * 2;
                        for s in 0..k {
                            assembled.push(sig_sides[s * 2].right_page);
                            assembled.push(sig_sides[s * 2 + 1].left_page);
                        }
                        for s in (0..k).rev() {
                            assembled.push(sig_sides[s * 2 + 1].right_page);
                            assembled.push(sig_sides[s * 2].left_page);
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
