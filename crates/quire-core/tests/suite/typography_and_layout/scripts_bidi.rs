use std::collections::BTreeMap;

use quire_core::model::{
    AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DropCapStyle, ImageSpec, Inline,
    LiteraryNode, MM_TO_PT, NodeId, NodeKind, PageDirection, PageNumberPosition, Project,
    SourceWritingMode, TextDirection, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, TypographyPatch};
use quire_core::typeset::{compile_document_with_library, new_library};

use crate::common;

#[test]
fn rtl_books_report_each_direction_conflict_once_from_structure_through_print() {
    use quire_core::diagnostics::WarningDetail;

    let work = Work {
        metadata: WorkMetadata {
            title: "Directions".into(),
            language: Some("ar".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "واحد".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("كتاب".into())])],
            children: vec![],
        }],
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    for text in [TextDirection::Ltr, TextDirection::Rtl] {
        for page in [PageDirection::Ltr, PageDirection::Rtl] {
            session
                .set_typography(
                    1,
                    TypographyPatch {
                        text_direction: Some(text),
                        page_direction: Some(page),
                        ..Default::default()
                    },
                )
                .unwrap();
            let text_rtl = text == TextDirection::Rtl;
            let page_rtl = page == PageDirection::Rtl;
            let expected =
                (!text_rtl || !page_rtl).then_some(WarningDetail::BookRtlDirectionMismatch {
                    lang: "ar".into(),
                    volume_id: 1,
                    text_rtl: Some(text_rtl),
                    page_rtl: Some(page_rtl),
                });
            for warnings in [
                session.get_volume_settings(1).unwrap().structured_warnings,
                session.inspect_structure(0, 0).unwrap().structured_warnings,
                session.compile_and_inspect(1).unwrap().structured_warnings,
            ] {
                let directions = warnings
                    .iter()
                    .filter_map(|w| w.detail.as_ref())
                    .filter(|d| {
                        matches!(
                            d,
                            WarningDetail::BookRtlDirectionMismatch { .. }
                                | WarningDetail::BookRtlTextDirectionMismatch { .. }
                                | WarningDetail::TextPageDirectionMismatch { .. }
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(directions, expected.iter().collect::<Vec<_>>());
            }
        }
    }
}

#[test]
fn volume_settings_report_text_against_the_binding_before_any_compile() {
    use quire_core::diagnostics::WarningDetail;

    for (lang, text, page, expected) in [
        ("en", TextDirection::Rtl, PageDirection::Ltr, Some(true)),
        ("en", TextDirection::Ltr, PageDirection::Rtl, Some(false)),
        ("en", TextDirection::Rtl, PageDirection::Rtl, None),
        // A Japanese book is bound on the right with horizontal text as a matter of course.
        ("ja", TextDirection::Ltr, PageDirection::Rtl, None),
    ] {
        let work = Work {
            metadata: WorkMetadata {
                title: "Directions".into(),
                language: Some(lang.into()),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Text".into())])],
                children: vec![],
            }],
            ..Default::default()
        };
        // No compile runs, so the session needs no font.
        let mut session = common::make_session(work, false).expect("session");
        session
            .set_typography(
                1,
                TypographyPatch {
                    text_direction: Some(text),
                    page_direction: Some(page),
                    ..Default::default()
                },
            )
            .unwrap();
        let view = session.get_volume_settings(1).unwrap();
        assert!(
            view.compiled_structured_warnings.is_none(),
            "{lang}: nothing compiled yet"
        );
        let found = view
            .structured_warnings
            .iter()
            .filter_map(|w| match w.detail {
                Some(WarningDetail::TextPageDirectionMismatch { rtl_text }) => Some(rtl_text),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            expected.into_iter().collect::<Vec<_>>(),
            "{lang} {text:?} {page:?}"
        );
        assert_eq!(
            view.warnings.len(),
            view.structured_warnings.len(),
            "{lang}: every structured warning has its message"
        );
    }
}

#[test]
fn rtl_arabic_mirrored_folios_sync_warnings_and_japanese_ruby_layout() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    for extra in [
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
        "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(extra) {
            fonts.add_font_bytes(bytes);
        }
    }
    let library = new_library();

    // 1. Arabic RTL work auto-initializes both layout & imposition to right-bound RTL,
    //    mirrors spine/outer margins and TopOuter folios, and keeps page_direction synced.
    let ar_para = Block::paragraph(vec![Inline::Text(
        "كان يا ما كان في قديم الزمان حكاية طويلة عن الكتب والمكتبات (ISBN 978-1-2345) وتجليد الملازم الورقية بدقة وعناية فائقة. "
            .repeat(6),
    )]);
    let ar_work = Work {
        metadata: WorkMetadata {
            title: "ألف ليلة وليلة".into(),
            authors: vec!["مؤلف تراثي".into()],
            language: Some("ar".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الليلة الأولى".into(),
            blocks: (0..10).map(|_| ar_para.clone()).collect(),
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        source_format: None,
        source_page_direction: None,
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: None,
        replaced_asset_ids: Default::default(),
        replaced_asset_source_hashes: Default::default(),
        structure_decision: None,
    };

    let ar_proj = Project::from_work(ar_work.clone());
    assert_eq!(ar_proj.volumes[0].layout.text_direction, TextDirection::Rtl);
    assert_eq!(ar_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        ar_proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    let mut ar_book = ar_proj.volumes[0].clone();
    ar_book.layout.include_title_page = false;
    ar_book.layout.page_number_position = PageNumberPosition::TopOuter;
    ar_book.layout.running_headers = true;
    ar_book.layout.margin_inner_mm = 22.0;
    ar_book.layout.margin_outer_mm = 10.0;

    let (ar_doc, ar_diag, _) = compile_document_with_library(
        &ar_work,
        &ar_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ar_book.imposition,
    )
    .expect("compile Arabic RTL book");
    assert!(
        ar_diag.total_pages >= 3,
        "expected >=3 Arabic pages, got {}",
        ar_diag.total_pages
    );
    let trim_w_pt = ar_book.layout.trim_width_mm * MM_TO_PT;
    // Page 2 (even, index 1): right-bound even page has outer edge on RIGHT, so TopOuter folio "2" sits on RIGHT!
    let p2_header = common::extract_frame_lines(
        &ar_doc.pages()[1].frame,
        0.0,
        ar_book.layout.margin_top_mm * MM_TO_PT,
    );
    let p2_text: String = p2_header
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        p2_text.contains('2'),
        "expected folio 2 in header: {p2_header:?}"
    );
    let mut p2_spans = Vec::new();
    for line in &p2_header {
        if line.text.contains('2') {
            p2_spans.push((line.min_x_pt, line.max_x_pt));
        }
    }
    assert!(
        p2_spans.iter().any(|(_, max_x)| *max_x > trim_w_pt * 0.75),
        "RTL even page TopOuter folio must sit near physical RIGHT edge; got {p2_header:?}"
    );
    // Page 3 (odd, index 2): right-bound odd page has outer edge on LEFT and inner spine on RIGHT!
    let p3_body = common::extract_frame_lines(
        &ar_doc.pages()[2].frame,
        ar_book.layout.margin_top_mm * MM_TO_PT - 2.0,
        (ar_book.layout.trim_height_mm - ar_book.layout.margin_bottom_mm) * MM_TO_PT + 2.0,
    );
    assert!(!p3_body.is_empty());
    let expected_right_edge = trim_w_pt - ar_book.layout.margin_inner_mm * MM_TO_PT;
    let max_body_x = p3_body.iter().map(|l| l.max_x_pt).fold(0.0f64, f64::max);
    assert!(
        (max_body_x - expected_right_edge).abs() <= 4.0,
        "RTL odd page spine gutter (22mm) must sit on physical RIGHT (expected ~{expected_right_edge:.1}pt, got {max_body_x:.1}pt)"
    );
    let p3_header = common::extract_frame_lines(
        &ar_doc.pages()[2].frame,
        0.0,
        ar_book.layout.margin_top_mm * MM_TO_PT,
    );
    assert!(
        p3_header
            .iter()
            .any(|l| l.text.contains('3') && l.min_x_pt < trim_w_pt * 0.25),
        "RTL odd page TopOuter folio '3' must sit near physical LEFT edge; got {p3_header:?}"
    );

    // Switching page_direction via set_typography syncs imposition AND warns on RTL text + LTR binding;
    // switching back via set_imposition syncs layout.page_direction!
    let mut session = common::make_session(ar_work, true).expect("session");
    let after_typo = session
        .set_typography(
            1,
            TypographyPatch {
                page_direction: Some(PageDirection::Ltr),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after_typo.layout.page_direction, PageDirection::Ltr);
    assert_eq!(after_typo.imposition.page_direction, PageDirection::Ltr);
    let mismatch_diag = session.compile_and_inspect(1).unwrap();
    assert!(
        mismatch_diag
            .warnings
            .iter()
            .any(|w| w.contains("text_direction is 'rtl' while page_direction is 'ltr'")),
        "expected RTL/LTR mismatch warning, got {:?}",
        mismatch_diag.warnings
    );
    let after_imp = session
        .set_imposition(
            1,
            ImpositionPatch {
                page_direction: Some(PageDirection::Rtl),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after_imp.layout.page_direction, PageDirection::Rtl);
    assert_eq!(after_imp.imposition.page_direction, PageDirection::Rtl);

    // 2. Japanese Inline::Ruby renders furigana cleanly above base text with zero fallback parens.
    let ruby_inline = Inline::Ruby {
        base: "吾輩".into(),
        annotation: "わがはい".into(),
    };
    let mut plain = String::new();
    ruby_inline.plain_text(&mut plain);
    assert_eq!(plain, "吾輩");

    let ja_work = Work {
        metadata: WorkMetadata {
            title: "吾輩は猫である".into(),
            authors: vec!["夏目漱石".into()],
            language: Some("ja".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "一".into(),
            blocks: vec![Block::paragraph(vec![
                ruby_inline,
                Inline::Text("は猫である。名前はまだ無い。".into()),
            ])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut ja_book = Project::from_work(ja_work.clone()).volumes[0].clone();
    ja_book.layout.include_title_page = false;
    let (ja_doc, _, _) = compile_document_with_library(
        &ja_work,
        &ja_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ja_book.imposition,
    )
    .expect("compile Japanese ruby document");
    let ja_lines = common::extract_frame_lines(&ja_doc.pages()[0].frame, 0.0, 700.0);
    let rt_line = ja_lines.iter().find(|l| l.text.contains("わがはい"));
    let base_line = ja_lines.iter().find(|l| l.text.contains("吾輩"));
    if let (Some(rt), Some(base)) = (rt_line, base_line) {
        assert!(
            rt.y_pt < base.y_pt,
            "furigana must sit physically above base text (rt_y={:.2}, base_y={:.2})",
            rt.y_pt,
            base.y_pt
        );
    } else {
        panic!("expected both ruby annotation and base kanji on frame: {ja_lines:?}");
    }
}

#[test]
fn stress_run_regressions_recto_parity_warnings_arabic_dropcap_hebrew_and_delta_undo() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    for extra in [
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(extra) {
            fonts.add_font_bytes(bytes);
        }
    }
    let library = new_library();

    // 1. Ornamental heading + tight trim + tall opening image MUST keep Chapter 2
    //    on an ODD recto page (never stranding #v(14mm) on a blank odd page and pushing heading to even verso!).
    let tall_png = common::make_png(600, 900);
    let mut assets = AssetStore::default();
    assets.insert("OEBPS/tall.png", "image/png", tall_png);
    let recto_work = Work {
        metadata: WorkMetadata {
            title: "Recto Parity Test".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening chapter prose on page 3.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2: Tall Opening Plate".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: AssetId("OEBPS/tall.png".into()),
                        alt: "Tall figure".into(),
                        caption: None,
                    },
                    Block::paragraph(vec![Inline::Text(
                        "Body prose following the tall opening illustration.".into(),
                    )]),
                ],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };
    let mut recto_book = Project::from_work(recto_work.clone()).volumes[0].clone();
    recto_book.layout.trim_width_mm = 125.0;
    recto_book.layout.trim_height_mm = 176.0;
    recto_book.layout.margin_top_mm = 15.0;
    recto_book.layout.margin_bottom_mm = 15.0;
    recto_book.layout.font_size_pt = 12.0;
    recto_book.layout.leading_pt = 16.0;
    recto_book.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
    recto_book.layout.chapter_start = ChapterStart::Recto;

    let (_, recto_diag, _) = compile_document_with_library(
        &recto_work,
        &recto_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &recto_book.imposition,
    )
    .expect("compile tall-image recto test");
    let ch2 = recto_diag
        .chapters
        .iter()
        .find(|c| c.node_id == NodeId(2))
        .expect("chapter 2 range");
    assert_eq!(
        ch2.start_page % 2,
        1,
        "Chapter 2 with tall opening image MUST start on an ODD recto page, got page {}",
        ch2.start_page
    );
    assert!(
        recto_diag.blank_verso_pages.iter().all(|&p| p % 2 == 0),
        "blank_verso_pages must never contain an odd recto page: {:?}",
        recto_diag.blank_verso_pages
    );

    // 2. Missing-glyph scan covers title, author,
    //    TOC title, and image caption_override, while ignoring unused scene_break_glyph.
    let mut glyph_assets = AssetStore::default();
    glyph_assets.insert("OEBPS/pic.png", "image/png", common::make_png(200, 200));
    let glyph_work = Work {
        metadata: WorkMetadata {
            title: "བོད Title".into(),    // Tibetan (uncovered in Liberation Serif)
            authors: vec!["ខ្មែរ".into()], // Khmer
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Plain ASCII body text.".into())]),
                Block::Image {
                    asset_id: AssetId("OEBPS/pic.png".into()),
                    alt: "Pic".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets: glyph_assets,
        ..Default::default()
    };
    let mut glyph_book = Project::from_work(glyph_work.clone()).volumes[0].clone();
    glyph_book.toc.enabled = true;
    glyph_book.toc.title = "ᏣᎳᎩ".into(); // Cherokee in TOC title
    let mut glyph_ov = BTreeMap::new();
    glyph_ov.insert(
        AssetId("OEBPS/pic.png".into()),
        ImageSpec {
            caption_override: Some("Caption 🦊".into()),
            ..Default::default()
        },
    );
    let (_, glyph_diag, _) = compile_document_with_library(
        &glyph_work,
        &glyph_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &glyph_ov,
        &glyph_book.imposition,
    )
    .expect("compile glyph-scan work");
    let miss_warn = glyph_diag
        .warnings
        .iter()
        .find(|w| w.contains("no glyph in loaded fonts"))
        .expect("must warn on uncovered title/author/toc/caption_override glyphs");
    assert!(
        miss_warn.contains("U+0F56"),
        "expected Tibetan title glyph in {miss_warn}"
    );

    // Unused scene_break_glyph with Tibetan characters must NOT warn when no SceneBreak block exists!
    let clean_work = Work {
        metadata: WorkMetadata {
            title: "Clean Book".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Plain text only.".into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut sb_book = Project::from_work(clean_work.clone()).volumes[0].clone();
    sb_book.layout.scene_break_glyph = "བོད".into();
    let (_, sb_diag, _) = compile_document_with_library(
        &clean_work,
        &sb_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &sb_book.imposition,
    )
    .unwrap();
    assert!(
        !sb_diag
            .warnings
            .iter()
            .any(|w| w.contains("no glyph in loaded fonts")),
        "unused scene_break_glyph must not emit false glyph warning: {:?}",
        sb_diag.warnings
    );

    // 3. Arabic drop cap is skipped with warning; RTL on Latin warns; indent_em=0 has 0 false widows.
    let ar_work = Work {
        metadata: WorkMetadata {
            title: "عربي".into(),
            language: Some("ar".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الأول".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "كان يا ما كان في قديم الزمان حكاية طويلة جدا عن الكتب.".into(),
            )])],
            children: Vec::new(),
        }],
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        ..Default::default()
    };
    let mut ar_book = Project::from_work(ar_work.clone()).volumes[0].clone();
    ar_book.layout.drop_cap = DropCapStyle::Typographic {
        font_family: None,
        lines: 3,
        gap_mm: 2.0,
    };
    let (_, ar_diag, _) = compile_document_with_library(
        &ar_work,
        &ar_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ar_book.imposition,
    )
    .unwrap();
    assert!(
        ar_diag
            .warnings
            .iter()
            .any(|w| w.contains("drop_cap skipped") && w.contains("cursive-joining")),
        "expected Arabic drop_cap skip warning, got {:?}",
        ar_diag.warnings
    );

    // RTL on Latin body text warns explicitly.
    let latin_work = Work {
        metadata: WorkMetadata {
            title: "Latin Book".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "This is an English paragraph with well over fifty Latin letters to test script mismatch detection."
                    .into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut rtl_latin_book = Project::from_work(latin_work.clone()).volumes[0].clone();
    rtl_latin_book.layout.text_direction = TextDirection::Rtl;
    rtl_latin_book.layout.page_direction = PageDirection::Rtl;
    let (_, rtl_latin_diag, _) = compile_document_with_library(
        &latin_work,
        &rtl_latin_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &rtl_latin_book.imposition,
    )
    .unwrap();
    assert!(
        rtl_latin_diag
            .warnings
            .iter()
            .any(|w| w.contains("predominantly left-to-right script")),
        "expected RTL-on-Latin script mismatch warning, got {:?}",
        rtl_latin_diag.warnings
    );

    // 4. Raw Hebrew acronym `צה"ל` does NOT get curled into `”` by Typst smartquotes.
    let he_work = Work {
        metadata: WorkMetadata {
            title: "עברית".into(),
            language: Some("he".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "פרק".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "צה\"ל ור' יוסף".into(),
            )])],
            children: Vec::new(),
        }],
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        ..Default::default()
    };
    let mut he_book = Project::from_work(he_work.clone()).volumes[0].clone();
    he_book.layout.include_title_page = false;
    let (he_doc, _, _) = compile_document_with_library(
        &he_work,
        &he_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &he_book.imposition,
    )
    .unwrap();
    let he_text: String = common::extract_frame_lines(&he_doc.pages()[0].frame, 0.0, 700.0)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !he_text.contains('\u{201D}') && !he_text.contains('\u{2019}'),
        "Hebrew acronym/geresh must not become curly quotes in Typst output: {he_text:?}"
    );

    // 5. CJK/Thai word counts, chapter_count vs node_count, dynamic CJK hint,
    //    and delta undo/redo across meta + single-node edits.
    let cjk_work = Work {
        metadata: WorkMetadata {
            title: "紅樓夢".into(),
            language: Some("zh".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "序".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "滿紙荒唐言一把辛酸淚都云作者痴誰解其中味此開卷第一回也作者自云因曾歷過一番夢幻之後故將真事隱去".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "第一回".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "甄士隱夢幻識通靈賈雨村風塵懷閨秀".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    assert!(
        cjk_work.total_words() >= 15,
        "CJK word count must estimate ~2 chars/word, got {}",
        cjk_work.total_words()
    );
    let mut sess = common::make_session(cjk_work, true).unwrap();
    let st_ltr = sess.inspect_structure(0, 10).unwrap();
    assert_eq!(st_ltr.chapter_count, 1);
    assert_eq!(st_ltr.volumes[0].chapter_count, 1);
    assert_eq!(st_ltr.volumes[0].node_count, 2);
    assert!(
        st_ltr
            .warnings
            .iter()
            .any(|w| w.contains("defaulting to horizontal left-bound")),
        "expected CJK LTR hint when left-bound: {:?}",
        st_ltr.warnings
    );

    // Switching to page_direction: rtl clears the CJK LTR hint AND tests delta undo/redo!
    sess.set_typography(
        1,
        TypographyPatch {
            page_direction: Some(PageDirection::Rtl),
            ..Default::default()
        },
    )
    .unwrap();
    let st_rtl = sess.inspect_structure(0, 10).unwrap();
    assert!(
        !st_rtl
            .warnings
            .iter()
            .any(|w| w.contains("defaulting to horizontal left-bound")),
        "CJK LTR hint must vanish once switched to rtl: {:?}",
        st_rtl.warnings
    );
    let vol_view = sess.get_volume_settings(1).unwrap();
    assert_eq!(vol_view.chapter_count, 1);
    assert_eq!(vol_view.node_count, 2);

    // Edit chapter 2 text, undo both text + typography, then redo both!
    let edit_res = sess
        .edit_block(NodeId(2), 0, "甄士隱夢幻識通靈。".into())
        .unwrap();
    assert!(edit_res.changed);
    assert_eq!(sess.undo_depth(), 2);
    // No-op edit_block must NOT push undo or clear redo!
    sess.undo().unwrap();
    assert_eq!(sess.redo_depth(), 1);
    let noop = sess
        .edit_block(NodeId(2), 0, "甄士隱夢幻識通靈賈雨村風塵懷閨秀".into())
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(sess.redo_depth(), 1, "no-op edit must preserve redo stack");
    sess.redo().unwrap();
    assert_eq!(
        sess.read_chapter(NodeId(2), 0, 10).unwrap().blocks[0].text,
        "甄士隱夢幻識通靈。"
    );
    sess.undo().unwrap();
    sess.undo().unwrap();
    assert_eq!(
        sess.get_volume_settings(1).unwrap().layout.page_direction,
        PageDirection::Ltr
    );

    // 6. indent_em = 0.0 emits 0 false widows, same_page shared page is
    //    not flagged in short_trailing_pages, paired caption + height-budget clamping apply,
    //    and legacy LTR archive of RTL book warns in inspect_structure.
    let long_para = Block::paragraph(vec![Inline::Text(
        "The bookbinder folded crisp rag paper carefully along the grain, pressing each signature flat with a bone folder before sewing on linen tapes. "
            .repeat(6),
    )]);
    let flow_work = Work {
        metadata: WorkMetadata {
            title: "Flow & Captions".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![long_para.clone(), long_para],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let mut flow_book = Project::from_work(flow_work.clone()).volumes[0].clone();
    flow_book.layout.include_title_page = false;
    flow_book.layout.indent_em = 0.0;
    flow_book.layout.chapter_start = ChapterStart::SamePage;
    let (_, flow_diag, _) = compile_document_with_library(
        &flow_work,
        &flow_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &flow_book.imposition,
    )
    .unwrap();
    assert!(
        flow_diag.widows_and_orphans.is_empty(),
        "indent_em = 0.0 must not emit false widows: {:?}",
        flow_diag.widows_and_orphans
    );
    assert!(
        !flow_diag
            .short_trailing_pages
            .iter()
            .any(|s| s.node_id == NodeId(1)),
        "chapter 1 sharing its end page with chapter 2 under same_page must not be flagged short: {:?}",
        flow_diag.short_trailing_pages
    );

    // Tall portrait image paired with a following "Fig. 1." caption
    // uses the captioned height budget and reports clamping when width_percent is height-limited.
    let mut tall_cap_assets = AssetStore::default();
    tall_cap_assets.insert(
        "OEBPS/tall_fig.png",
        "image/png",
        common::make_png(400, 1200),
    );
    let tall_cap_work = Work {
        metadata: WorkMetadata {
            title: "Illustrated".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: AssetId("OEBPS/tall_fig.png".into()),
                    alt: "Tall figure".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("Fig. 1. Tall portrait diagram.".into())]),
            ],
            children: Vec::new(),
        }],
        assets: tall_cap_assets,
        ..Default::default()
    };
    let mut tall_cap_sess = common::make_session(tall_cap_work, true).unwrap();
    tall_cap_sess
        .configure_image(
            AssetId("OEBPS/tall_fig.png".into()),
            quire_core::model::ImageSpecPatch {
                width_percent: Some(100.0),
                cap_to_natural_size: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    let img_diags = tall_cap_sess.inspect_images(1).unwrap();
    assert!(
        img_diags[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("clamped") && n.contains("page height budget")),
        "expected height-budget clamp note on tall 100%-width image with paired caption: {:?}",
        img_diags[0]
    );
    assert!(
        img_diags[0].effective_dpi.is_some_and(|dpi| dpi > 220.0),
        "paired Fig. 1. caption must tighten height budget so effective DPI matches compile_book (~234 DPI, not ~206 uncaptioned): {:?}",
        img_diags[0]
    );

    // Legacy pre-RTL archive of an Arabic book loaded with ltr/ltr warns in inspect_structure.
    let mut legacy_ar_proj = Project::from_work(ar_work);
    legacy_ar_proj.volumes[0].layout.text_direction = TextDirection::Ltr;
    legacy_ar_proj.volumes[0].layout.page_direction = PageDirection::Ltr;
    legacy_ar_proj.volumes[0].imposition.page_direction = PageDirection::Ltr;
    let legacy_bytes = quire_core::archive::export_project_archive(&legacy_ar_proj).unwrap();
    let mut legacy_sess = quire_core::session::QuireSession::new();
    let legacy_report = legacy_sess.load_project_archive(&legacy_bytes).unwrap();
    assert!(
        legacy_report
            .warnings
            .iter()
            .any(|w| w.contains("is right-to-left") && w.contains("older archive")),
        "expected legacy RTL archive warning in inspect_structure, got {:?}",
        legacy_report.warnings
    );

    // LTR book opening a paragraph with an RTL Hebrew word skips drop_cap instead of splitting
    // the word onto the wrong visual edge; RTL book with Hebrew keeps drop_cap, while RTL book
    // opening with Latin skips drop_cap.
    let mixed_work = Work {
        metadata: WorkMetadata {
            title: "Mixed Script".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Hebrew Opener".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "שלום means peace and opens this English chapter with enough words for drop cap."
                        .into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Latin Opener".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Once upon a time in a faraway land there lived a patient bookbinder.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let mut ltr_book = Project::from_work(mixed_work.clone()).volumes[0].clone();
    ltr_book.layout.text_direction = TextDirection::Ltr;
    ltr_book.layout.drop_cap = DropCapStyle::Typographic {
        font_family: None,
        lines: 3,
        gap_mm: 2.0,
    };
    let empty_assets = std::collections::HashMap::new();
    let ltr_hebrew_src = quire_core::typeset::generate_typst_source(
        &mixed_work,
        &ltr_book,
        &[&mixed_work.tree[0]],
        &empty_assets,
        &BTreeMap::new(),
    );
    assert!(
        !ltr_hebrew_src.contains("#quire-dropcap("),
        "LTR book opening with Hebrew word must skip drop_cap:\n{ltr_hebrew_src}"
    );
    let mut rtl_book = ltr_book.clone();
    rtl_book.layout.text_direction = TextDirection::Rtl;
    let rtl_hebrew_src = quire_core::typeset::generate_typst_source(
        &mixed_work,
        &rtl_book,
        &[&mixed_work.tree[0]],
        &empty_assets,
        &BTreeMap::new(),
    );
    assert!(
        rtl_hebrew_src.contains("#quire-dropcap("),
        "RTL book opening with Hebrew word should keep drop_cap:\n{rtl_hebrew_src}"
    );
    let rtl_latin_src = quire_core::typeset::generate_typst_source(
        &mixed_work,
        &rtl_book,
        &[&mixed_work.tree[1]],
        &empty_assets,
        &BTreeMap::new(),
    );
    assert!(
        !rtl_latin_src.contains("#quire-dropcap("),
        "RTL book opening with Latin word must skip drop_cap:\n{rtl_latin_src}"
    );

    // Pin live RTL-body-in-LTR and LTR-body-in-RTL structured warning direction flags so
    // `WarningDetail::BodyScriptDirectionMismatch { rtl_text, .. }` can never invert silently.
    use quire_core::diagnostics::WarningDetail;
    use quire_core::session::TypographyPatch;

    let hebrew_work = Work {
        metadata: WorkMetadata {
            title: "Hebrew Body".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "פרק א".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "שלום עולם זהו טקסט עברי ארוך למדי לצורך בדיקת כיוון הטקסט והפריסה בספר. "
                    .repeat(4),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut s_rtl_in_ltr = common::make_session(hebrew_work, true).unwrap();
    let diag_rtl_in_ltr = s_rtl_in_ltr.compile_and_inspect(1).unwrap();
    assert!(
        diag_rtl_in_ltr.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::BodyScriptDirectionMismatch { rtl_text: true, .. })
        )),
        "RTL body in LTR layout must emit BodyScriptDirectionMismatch(rtl_text: true): {:?}",
        diag_rtl_in_ltr.structured_warnings
    );

    let latin_work = Work {
        metadata: WorkMetadata {
            title: "Latin Body".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "This is a predominantly left-to-right Latin body paragraph for direction verification. "
                    .repeat(4),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut s_ltr_in_rtl = common::make_session(latin_work, true).unwrap();
    s_ltr_in_rtl
        .set_typography(
            1,
            TypographyPatch {
                text_direction: Some(TextDirection::Rtl),
                page_direction: Some(PageDirection::Rtl),
                ..Default::default()
            },
        )
        .unwrap();
    let diag_ltr_in_rtl = s_ltr_in_rtl.compile_and_inspect(1).unwrap();
    assert!(
        diag_ltr_in_rtl.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::BodyScriptDirectionMismatch {
                rtl_text: false,
                ..
            })
        )),
        "LTR body in RTL layout must emit BodyScriptDirectionMismatch(rtl_text: false): {:?}",
        diag_ltr_in_rtl.structured_warnings
    );
}

#[test]
fn body_font_covering_none_of_the_book_emits_structured_warning() {
    use quire_core::diagnostics::WarningDetail;

    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    // Load an Arabic fallback font if present so MissingGlyphs stays empty while Liberation Serif
    // itself covers zero Arabic characters.
    if let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf") {
        fonts.add_font_bytes(bytes);
    }
    let library = new_library();
    let ar_work = Work {
        metadata: WorkMetadata {
            title: "قصة عربية".into(),
            authors: vec!["الكاتب".into()],
            language: Some("ar".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الفصل الأول".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "كان يا ما كان في قديم الزمان مدينة جميلة تطل على البحر.".into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut book = Project::from_work(ar_work.clone()).volumes[0].clone();
    book.layout.font_family = "Liberation Serif".into();
    book.layout.text_direction = TextDirection::Rtl;
    book.layout.page_direction = PageDirection::Rtl;
    let (_, diag, _) = compile_document_with_library(
        &ar_work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile Arabic book with Latin body font");
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::BodyFontNoCoverage { font_family })
                if font_family == "Liberation Serif"
        )),
        "expected BodyFontNoCoverage warning: {:?}",
        diag.structured_warnings
    );
}

#[test]
fn japanese_ruby_keeps_uniform_line_spacing_across_paragraphs() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    // Ensure a CJK font is loaded when available on the host so Japanese prose wraps naturally.
    for path in [
        "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.add_font_bytes(bytes);
            break;
        }
    }
    let library = new_library();
    let ja_work = Work {
        metadata: WorkMetadata {
            title: "ルビ行間検証".into(),
            authors: vec!["著者".into()],
            language: Some("ja".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "一".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Text(
                    "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。"
                        .into(),
                ),
                Inline::Ruby {
                    base: "書生".into(),
                    annotation: "しょせい".into(),
                },
                Inline::Text(
                    "という人間中で一番獰悪な種族であったそうだ。この書生というのは時々我々を捕えて煮て食うという話である。しかしその当時は何という考もなかったから別段恐しいとも思わなかった。"
                        .into(),
                ),
            ])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut ja_book = Project::from_work(ja_work.clone()).volumes[0].clone();
    ja_book.layout.include_title_page = false;
    ja_book.layout.trim_width_mm = 115.0;
    ja_book.layout.margin_inner_mm = 15.0;
    ja_book.layout.margin_outer_mm = 15.0;
    ja_book.layout.font_size_pt = 10.5;
    ja_book.layout.leading_pt = 16.0;
    let (doc, _, _) = compile_document_with_library(
        &ja_work,
        &ja_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ja_book.imposition,
    )
    .expect("compile multi-line Japanese ruby document");
    let lines = common::extract_frame_lines(&doc.pages()[0].frame, 60.0, 500.0);
    let rt = lines
        .iter()
        .find(|l| l.text.contains("しょせい"))
        .expect("ruby annotation present");
    let base_line = lines
        .iter()
        .find(|l| l.text.contains("書生") && !l.text.contains("しょせい"))
        .expect("ruby base line present");
    assert!(
        rt.y_pt < base_line.y_pt,
        "furigana must sit above its base (rt_y={:.2}, base_y={:.2})",
        rt.y_pt,
        base_line.y_pt
    );

    // Filter out the furigana line itself and the chapter heading to compare body baselines.
    let mut body_ys: Vec<f64> = lines
        .iter()
        .filter(|l| {
            !l.text.contains("しょせい") && l.text.trim() != "一" && l.text.chars().count() >= 5
        })
        .map(|l| l.y_pt)
        .collect();
    body_ys.sort_by(|a, b| a.total_cmp(b));
    body_ys.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    assert!(
        body_ys.len() >= 4,
        "expected at least 4 body lines around ruby, got {lines:#?}"
    );
    for pair in body_ys.windows(2) {
        let pitch = pair[1] - pair[0];
        assert!(
            (pitch - ja_book.layout.leading_pt).abs() < 0.35,
            "ruby inflated line pitch: got {pitch:.2}pt vs expected {:.2}pt across baselines {body_ys:?}",
            ja_book.layout.leading_pt
        );
    }
}
