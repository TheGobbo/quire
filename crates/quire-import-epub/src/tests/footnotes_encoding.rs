use super::*;
use base64::Engine as _;
use quire_core::model::Inline;

#[test]
fn epub_importer_handles_encodings_percent_hrefs_hidden_text_data_uris_drm_and_lightbox_upgrade() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let make_png = |w: u32, h: u32| -> Vec<u8> {
        let img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> =
            image::ImageBuffer::from_pixel(w, h, image::Rgb([120, 80, 40]));
        let mut cur = Cursor::new(Vec::new());
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        cur.into_inner()
    };
    let thumb_png = make_png(100, 100);
    let full_png = make_png(400, 400);
    let data_uri_b64 = base64::engine::general_purpose::STANDARD.encode(make_png(16, 16));

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();

        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();

        zw.start_file("META-INF/encryption.xml", opts).unwrap();
        zw.write_all(
                br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            )
            .unwrap();

        // Percent-encoded manifest href ("My%20Chapter.xhtml") + UTF-16 + Latin-1 + lightbox wrapper.
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Robustness</dc:title></metadata><manifest><item id="c1" href="My%20Chapter.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="utf16.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="latin1.xhtml" media-type="application/xhtml+xml"/><item id="lb" href="plate.wrap-0.html.xhtml" media-type="application/xhtml+xml"/><item id="th" href="thumb.png" media-type="image/png"/><item id="full" href="full.png" media-type="image/png"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/><itemref idref="lb"/></spine></package>"#,
            )
            .unwrap();

        // Chapter 1: hidden display:none text, button fallback, data: URI image, missing + remote images,
        // linked thumbnail -> lightbox wrapper, and #pg-footer boilerplate.
        let ch1_html = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title></head><body><p style="display: none">SECRET-HIDDEN</p><p hidden="hidden">ATTR-HIDDEN</p><button>CLICK-ME</button><p>Visible prose.</p><p><a href="plate.wrap-0.html.xhtml"><img src="thumb.png" alt="Plate"/></a></p><p><img src="data:image/png;base64,{data_uri_b64}" alt="InlineData"/></p><p><img src="missing.png" alt="Gone"/><img src="https://example.invalid/pic.png" alt="Remote"/></p><section id="pg-footer" class="pg-boilerplate pgfooter"><p>*** END OF THE PROJECT GUTENBERG EBOOK ***</p></section></body></html>"#
        );
        zw.start_file("OEBPS/My Chapter.xhtml", opts).unwrap();
        zw.write_all(ch1_html.as_bytes()).unwrap();

        // Chapter 2: UTF-16 LE with BOM.
        let u16_src = r#"<?xml version="1.0" encoding="utf-16"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>UTF16 Chapter</title></head><body><p>Decoded cleanly from UTF-16.</p></body></html>"#;
        let mut u16_bytes = vec![0xFFu8, 0xFEu8];
        for unit in u16_src.encode_utf16() {
            u16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        zw.start_file("OEBPS/utf16.xhtml", opts).unwrap();
        zw.write_all(&u16_bytes).unwrap();

        // Chapter 3: Latin-1 bytes in a file declared UTF-8 ("Café naïve").
        let mut l1_bytes = b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Latin1</title></head><body><p>Caf".to_vec();
        l1_bytes.push(0xE9); // é in Latin-1
        l1_bytes.extend_from_slice(b" na");
        l1_bytes.push(0xEF); // ï in Latin-1
        l1_bytes.extend_from_slice(b"ve</p></body></html>");
        zw.start_file("OEBPS/latin1.xhtml", opts).unwrap();
        zw.write_all(&l1_bytes).unwrap();

        // Lightbox wrapper holding the full-size 400x400 plate.
        zw.start_file("OEBPS/plate.wrap-0.html.xhtml", opts)
            .unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Wrapper</title></head><body><img class="x-ebookmaker-wrapper" src="full.png" alt="Full Plate"/><p><a title="back" href="My%20Chapter.xhtml">back</a></p></body></html>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/thumb.png", opts).unwrap();
        zw.write_all(&thumb_png).unwrap();
        zw.start_file("OEBPS/full.png", opts).unwrap();
        zw.write_all(&full_png).unwrap();

        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("robustness epub import");

    // Chapter 1: hidden & button text dropped; linked thumbnail upgraded to full.png; data: URI decoded; #pg-footer split off.
    let ch1 = work
        .tree
        .iter()
        .find(|n| n.title == "Chapter One")
        .expect("percent-decoded Chapter One imported");
    let ch1_text: String = ch1
        .blocks
        .iter()
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(ch1_text.contains("Visible prose."));
    assert!(!ch1_text.contains("SECRET-HIDDEN"));
    assert!(!ch1_text.contains("ATTR-HIDDEN"));
    assert!(!ch1_text.contains("CLICK-ME"));
    assert!(!ch1_text.contains("END OF THE PROJECT GUTENBERG"));
    assert!(
        ch1.blocks
            .iter()
            .any(|b| matches!(b, Block::Image { asset_id, .. } if asset_id.0 == "OEBPS/full.png")),
        "inline linked thumbnail must upgrade to full-size plate OEBPS/full.png"
    );
    assert!(
            ch1.blocks
                .iter()
                .any(|b| matches!(b, Block::Image { asset_id, .. } if asset_id.0.starts_with("embedded/data-image-"))),
            "data: URI PNG must decode into embedded asset"
        );

    // #pg-footer isolated into its own BackMatter node.
    assert!(
        work.tree
            .iter()
            .any(|n| n.title == "Project Gutenberg Footer" && n.kind == NodeKind::BackMatter)
    );

    // Chapter 2: UTF-16 decoded cleanly without NUL bytes.
    let ch2 = work
        .tree
        .iter()
        .find(|n| n.title == "UTF16 Chapter")
        .expect("UTF-16 chapter imported");
    assert!(
        ch2.blocks
            .iter()
            .any(|b| b.plain_text().contains("Decoded cleanly from UTF-16."))
    );

    // Chapter 3: Latin-1 decoded to real accents (Café naïve) with warning.
    let ch3 = work
        .tree
        .iter()
        .find(|n| n.title == "Latin1")
        .expect("Latin-1 chapter imported");
    assert!(
        ch3.blocks
            .iter()
            .any(|b| b.plain_text().contains("Café naïve"))
    );

    // All expected import warnings surfaced (DRM, Latin-1 fallback, missing image, remote image).
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("encryption.xml"))
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("Windows-1252/Latin-1"))
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("missing image"))
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("remote image"))
    );
}

#[test]
fn epub_importer_detects_rtl_misdeclared_lang_vertical_css_and_parses_ruby() {
    use quire_core::model::Project;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let build_epub = |opf_lang: &str,
                      spine_attr: &str,
                      css: Option<&str>,
                      html_tag: &str,
                      body_html: &str|
     -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();

        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();

        let css_manifest = if css.is_some() {
            r#"<item id="s1" href="style.css" media-type="text/css"/>"#
        } else {
            ""
        };
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Test</dc:title><dc:language>{opf_lang}</dc:language></metadata><manifest>{css_manifest}<item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine{spine_attr}><itemref idref="c1"/></spine></package>"#
        );
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(opf.as_bytes()).unwrap();

        if let Some(css_text) = css {
            zw.start_file("OEBPS/style.css", opts).unwrap();
            zw.write_all(css_text.as_bytes()).unwrap();
        }

        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" {html_tag}><head><title>Ch 1</title></head><body>{body_html}</body></html>"#
        );
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(xhtml.as_bytes()).unwrap();
        zw.finish().unwrap();
        buf.into_inner()
    };

    // 1. Misdeclared OPF `en` with Hebrew RTL XHTML (like Wikisource Hebrew EPUBs).
    let he_bytes = build_epub(
        "en",
        "",
        None,
        r#"xml:lang="he" lang="he" dir="rtl""#,
        "<p>שלום עולם</p>",
    );
    let he_work = EpubImporter.import(&he_bytes).expect("import Hebrew EPUB");
    assert_eq!(he_work.detected_language.as_deref(), Some("he"));
    assert_eq!(he_work.effective_language(), Some("he"));
    assert_eq!(
        he_work.source_writing_mode,
        Some(SourceWritingMode::HorizontalRtl)
    );
    assert!(
        he_work
            .import_warnings
            .iter()
            .any(|w| w.contains("OPF metadata declares language 'en'") && w.contains("'he'")),
        "expected language mismatch warning, got {:?}",
        he_work.import_warnings
    );
    let he_proj = Project::from_work(he_work);
    assert_eq!(he_proj.volumes[0].layout.text_direction, TextDirection::Rtl);
    assert_eq!(he_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        he_proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    // 2. Japanese EPUB with OPF `page-progression-direction="rtl"`, CSS `writing-mode: vertical-rl`,
    //    both `<rb>/<rp>/<rt>` & shorthand HTML5 `<ruby>`, AND Gutenberg `<span class="ruby"><span class="xhtml_rb">`.
    let ja_bytes = build_epub(
        "ja",
        r#" page-progression-direction="rtl""#,
        Some("/* comment */ html { -epub-writing-mode: vertical-rl; }"),
        r#"xml:lang="ja""#,
        r#"<p><ruby><rb>吾輩</rb><rp>（</rp><rt>わがはい</rt><rp>）</rp></ruby>は<ruby>猫<rt>ねこ</rt></ruby>と<span class="ruby"><span class="xhtml_rb">佐伯</span><span class="rp">（</span><span class="rt">さへぎ</span><span class="rp">）</span></span>である。</p>"#,
    );
    let ja_work = EpubImporter
        .import(&ja_bytes)
        .expect("import Japanese EPUB");
    assert_eq!(ja_work.source_page_direction, Some(PageDirection::Rtl));
    assert_eq!(
        ja_work.source_writing_mode,
        Some(SourceWritingMode::VerticalRl)
    );
    assert!(
        ja_work
            .import_warnings
            .iter()
            .any(|w| w.contains("vertical-rl") && w.contains("right-bound pages")),
        "expected explicit vertical-rl + rtl notice, got {:?}",
        ja_work.import_warnings
    );
    let ja_structured = quire_core::diagnostics::classify_warnings(&ja_work.import_warnings);
    assert!(
        ja_structured.iter().any(|w| {
            w.code == quire_core::diagnostics::WarningCode::VerticalWritingFallback
                && w.detail
                    == Some(
                        quire_core::diagnostics::WarningDetail::VerticalWritingFallback {
                            right_bound: true,
                        },
                    )
        }),
        "real vertical-rl EPUB warning must classify as VerticalWritingFallback, got {:?}",
        ja_structured
    );
    // E1c-02: OPF page-progression-direction="rtl" MUST be honored even with vertical-rl CSS!
    let ja_proj = Project::from_work(ja_work.clone());
    assert_eq!(ja_proj.volumes[0].layout.text_direction, TextDirection::Ltr);
    assert_eq!(ja_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        ja_proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    let Block::Paragraph {
        content: ref inlines,
        ..
    } = ja_work.tree[0].blocks[0]
    else {
        panic!("expected paragraph block");
    };
    assert!(
        inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
        )),
        "expected parsed Ruby(吾輩, わがはい), got {inlines:?}"
    );
    assert!(
        inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "猫" && annotation == "ねこ"
        )),
        "expected parsed shorthand Ruby(猫, ねこ), got {inlines:?}"
    );
    assert!(
        inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "佐伯" && annotation == "さへぎ"
        )),
        "expected parsed Gutenberg span-ruby Ruby(佐伯, さへぎ), got {inlines:?}"
    );
    let plain = ja_work.tree[0].blocks[0].plain_text();
    assert_eq!(
        plain, "吾輩は猫と佐伯である。",
        "fallback <rp>/<span class=rp> parens and span-ruby rt readings must not inline-flatten"
    );

    // 3. Polish OPF (`pl`) with Gutenberg boilerplate XHTML (`xml:lang="en"`) must keep `pl`!
    let pl_bytes = build_epub(
        "pl",
        "",
        None,
        r#"xml:lang="en" lang="en""#,
        "<p>Zażółć gęślą jaźń.</p>",
    );
    let pl_work = EpubImporter.import(&pl_bytes).expect("import Polish EPUB");
    assert_eq!(pl_work.detected_language, None);
    assert_eq!(pl_work.effective_language(), Some("pl"));
    assert!(pl_work.import_warnings.is_empty());

    // 4. A2a-1-03 & A2a-1-04: `<meta name="primary-writing-mode" content="vertical-rl"/>`
    //    detected cleanly, and unrecognized `page-progression-direction` surfaces a warning.
    let mut pwm_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut pwm_buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>PWM</dc:title><dc:language>ja</dc:language><meta name="primary-writing-mode" content="vertical-rl"/></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="sideways"><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p>本文</p></body></html>"#.as_bytes()).unwrap();
        zw.finish().unwrap();
    }
    let pwm_work = EpubImporter.import(&pwm_buf.into_inner()).unwrap();
    assert_eq!(
        pwm_work.source_writing_mode,
        Some(SourceWritingMode::VerticalRl)
    );
    assert!(
        pwm_work
            .import_warnings
            .iter()
            .any(|w| w.contains("vertical-rl"))
    );
    assert!(
        pwm_work
            .import_warnings
            .iter()
            .any(|w| w.contains("unrecognized page-progression-direction='sideways'"))
    );

    // 5. A1a-1-01: Spineless 0-chapter EPUB is rejected cleanly rather than creating an empty project.
    let mut empty_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut empty_buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Empty</dc:title></metadata><manifest/><spine/></package>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let err = EpubImporter
        .import(&empty_buf.into_inner())
        .expect_err("spineless 0-chapter EPUB must fail import");
    assert!(err.to_string().contains("no readable XHTML chapters"));
}

#[test]
fn non_ascii_image_src_and_html5_void_tags_in_skipped_blocks_do_not_panic_or_swallow() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Edge Cases</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="img1" href="表紙.svg" media-type="image/svg+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#
                    .as_bytes(),
            )
            .unwrap();
        zw.start_file("OEBPS/表紙.svg", opts).unwrap();
        zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#)
            .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
                "<!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>Chapter 1</title></head><body>\
                 <section id=\"pg-header\"><hr><p>PG header line<br>second line</p></section>\
                 <div style=\"display:none\"><p>Hidden<br><img src=\"表紙.svg\"></p></div>\
                 <img style=\"display:none\" src=\"表紙.svg\">\
                 <h1>Chapter 1</h1>\
                 <p>Opening paragraph with footnote<a epub:type=\"noteref\" href=\"#fn1\">1</a>.</p>\
                 <p><img src=\"表紙.svg\" alt=\"Cover\"></p>\
                 <aside epub:type=\"footnote\" id=\"fn1\"><p>Note line 1<br>Note line 2</p></aside>\
                 <p>Closing paragraph must survive all void tags.</p>\
                 </body></html>"
                    .as_bytes(),
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let work = EpubImporter.import(&buf.into_inner()).unwrap();
    let all_text: String = work
        .tree
        .iter()
        .flat_map(|n| n.blocks.iter())
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("Opening paragraph with footnote"),
        "missing opening paragraph: {all_text}"
    );
    assert!(
        all_text.contains("Note line 1"),
        "footnote with unclosed <br> should parse cleanly: {all_text}"
    );
    assert!(
        all_text.contains("Closing paragraph must survive all void tags."),
        "content after void tags in skipped/footnote/pg-header blocks was swallowed: {all_text}"
    );
    assert!(
        !all_text.contains("Hidden"),
        "hidden div must stay skipped: {all_text}"
    );
    assert!(
        work.assets.items.keys().any(|k| k.0.contains("表紙.svg")),
        "non-ASCII image asset should be imported cleanly"
    );
}

#[test]
fn footnote_marker_that_repeats_the_noteref_label_is_stripped_once() {
    let cases = [
        ("1", "<p>1. Actual note text</p>"),
        ("1", "<p>[1] Actual note text</p>"),
        ("1", "<p>(1) Actual note text</p>"),
        ("1", "<p>1) Actual note text</p>"),
        ("1", "<p>1: Actual note text</p>"),
        ("1", "<p>1\u{00A0}Actual note text</p>"),
        ("1", "<p>1 — Actual note text</p>"),
        ("1", "<p>1 – Actual note text</p>"),
        ("[1]", "<p>1. Actual note text</p>"),
        ("1.", "<p>[1] Actual note text</p>"),
        ("*", "<p>* Actual note text</p>"),
        ("*", "<p>*Actual note text</p>"),
        ("a", "<p>a. Actual note text</p>"),
        ("a", "<p><sup>a</sup> Actual note text</p>"),
        ("1", "<p><sup>1</sup>Actual note text</p>"),
        ("1", "<p><b>1.</b> Actual note text</p>"),
        ("1", "<p>1<br/>Actual note text</p>"),
    ];
    for (label, note_html) in cases {
        assert_eq!(
            imported_note_text(label, note_html),
            "Actual note text",
            "label {label:?} with note {note_html:?}"
        );
    }

    // Only the first marker goes. The same token later in the note is content.
    assert_eq!(
        imported_note_text("1", "<p>1. 1 is the first of them.</p>"),
        "1 is the first of them."
    );
}

#[test]
fn footnote_text_that_does_not_repeat_the_noteref_label_is_untouched() {
    let cases = [
        (
            "1",
            "<p>1984 was the year it began.</p>",
            "1984 was the year it began.",
        ),
        ("1", "<p>2nd edition, revised.</p>", "2nd edition, revised."),
        ("2", "<p>2nd edition, revised.</p>", "2nd edition, revised."),
        ("1", "<p>10 years later.</p>", "10 years later."),
        ("1", "<p>1.5 million copies.</p>", "1.5 million copies."),
        ("1", "<p>1:30 was the hour.</p>", "1:30 was the hour."),
        (
            "1",
            "<p>1, 2 and 3 are plates.</p>",
            "1, 2 and 3 are plates.",
        ),
        ("1", "<p>1<sup>st</sup> edition.</p>", "1st edition."),
        (
            "1",
            "<p><sup>1</sup>/<sub>2</sub> cup of paste.</p>",
            "1/2 cup of paste.",
        ),
        ("1", "<p>[2] Another note.</p>", "[2] Another note."),
        ("1", "<p>[1984] was the year.</p>", "[1984] was the year."),
        ("*", "<p>** Second mark.</p>", "** Second mark."),
        ("a", "<p>a small detail.</p>", "a small detail."),
        ("A", "<p>A brief history.</p>", "A brief history."),
        // A note that is only the marker keeps it. An empty note would lose the reference.
        ("1", "<p>1</p>", "1"),
        ("1", "<p>1.</p>", "1."),
        // Bare leading numerals in prose, ranges, fractions, and book citations stay intact (R2-19).
        (
            "1",
            "<p>1 – 3 pages later the text resumes.</p>",
            "1 – 3 pages later the text resumes.",
        ),
        (
            "1",
            "<p>1 - 3 pages later the text resumes.</p>",
            "1 - 3 pages later the text resumes.",
        ),
        ("1", "<p>1 1/2 cups of flour.</p>", "1 1/2 cups of flour."),
        ("1", "<p>1 2 3 go.</p>", "1 2 3 go."),
        (
            "1",
            "<p>1 Corinthians 13:4 says love.</p>",
            "1 Corinthians 13:4 says love.",
        ),
        ("1", "<p>1–2 Samuel is cited.</p>", "1–2 Samuel is cited."),
        ("1", "<p>1 mile north.</p>", "1 mile north."),
    ];
    for (label, note_html, expected) in cases {
        assert_eq!(
            imported_note_text(label, note_html),
            expected,
            "label {label:?} with note {note_html:?}"
        );
    }
}

#[test]
fn footnote_backlink_marker_is_stripped_without_eating_the_note_body() {
    let cases = [
        (
            r##"<p><a href="#ref1">1</a> Actual note text</p>"##,
            "Actual note text",
        ),
        (
            r##"<p><a href="#ref1">1</a>. Actual note text</p>"##,
            "Actual note text",
        ),
        (
            r##"<p><a href="#ref1">[1]</a> Actual note text</p>"##,
            "Actual note text",
        ),
        (
            r##"<p><sup><a href="#ref1">1</a></sup>Actual note text</p>"##,
            "Actual note text",
        ),
        (
            r##"<p><a href="#ref1">1</a> 1984 was the year.</p>"##,
            "1984 was the year.",
        ),
        // A backlink with another label is not the marker of this reference.
        (
            r##"<p><a href="#ref1">2</a> Other note text</p>"##,
            "2 Other note text",
        ),
        (
            r##"<p><a href="#ref1">1984</a> was the year.</p>"##,
            "1984 was the year.",
        ),
    ];
    for (note_html, expected) in cases {
        assert_eq!(
            imported_note_text("1", note_html),
            expected,
            "note {note_html:?}"
        );
    }
}

#[test]
fn cdata_text_survives_in_xhtml_body_and_footnotes() {
    let blocks = import_chapter_blocks(
        r##"<p><![CDATA[Fish & chips <b>stay literal</b>]]></p><p>Mixed <![CDATA[text & more]]> here.</p><script><![CDATA[var hidden = 1;]]></script><style><![CDATA[p { color: red; }]]></style>"##,
    );
    assert_eq!(
        block_texts(&blocks),
        [
            "Fish & chips <b>stay literal</b>",
            "Mixed text & more here."
        ],
        "CDATA is literal text, and CDATA of a skipped element stays out"
    );

    assert_eq!(
        imported_note_text("1", "<p><![CDATA[Kept & whole]]></p>"),
        "Kept & whole"
    );
    assert_eq!(
        imported_note_text("1", "<p><![CDATA[1. Marker in CDATA]]></p>"),
        "Marker in CDATA"
    );
}

#[test]
fn epub_import_sanitizes_crlf_injected_manifest_and_data_uri_mimes() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // Valid 1x1 PNG magic + minimal payload, plus non-image opaque bytes.
    let png_bytes: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let opaque_bytes: &[u8] = b"opaque-non-image-payload";
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let opaque_b64 = base64::engine::general_purpose::STANDARD.encode(opaque_bytes);

    let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>CRLF MIME</dc:title></metadata>
  <manifest>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="i1" href="images/good.png" media-type="image/png&#13;&#10;X-Injected: yes&#13;&#10;Set-Cookie: pwn=1"/>
    <item id="i2" href="images/opaque.png" media-type="image/png&#13;&#10;X-Injected: yes&#13;&#10;Set-Cookie: pwn=1"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;

    let ch1 = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
        <p><img src="images/good.png" alt="Good"/></p>
        <p><img src="images/opaque.png" alt="Opaque"/></p>
        <p><img src="data:image/png&#13;&#10;X-Injected: yes;base64,{png_b64}" alt="DataPng"/></p>
        <p><img src="data:image/png&#13;&#10;X-Injected: yes;base64,{opaque_b64}" alt="DataBin"/></p>
        </body></html>"#
    );

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        let files: &[(&str, &[u8])] = &[
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ("OEBPS/images/good.png", png_bytes),
            ("OEBPS/images/opaque.png", opaque_bytes),
        ];
        for (name, content) in files {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let epub = buf.into_inner();

    let work = EpubImporter.import(&epub).expect("import succeeds");
    assert_eq!(work.assets.len(), 4);
    for asset in work.assets.items.values() {
        assert!(
            !asset.mime.contains('\r') && !asset.mime.contains('\n'),
            "stored MIME must not contain CR/LF: {:?}",
            asset.mime
        );
    }

    assert_eq!(
        work.assets
            .get(&quire_core::model::AssetId("OEBPS/images/good.png".into()))
            .unwrap()
            .mime,
        "image/png"
    );
    assert_eq!(
        work.assets
            .get(&quire_core::model::AssetId(
                "OEBPS/images/opaque.png".into()
            ))
            .unwrap()
            .mime,
        "application/octet-stream"
    );
    assert_eq!(
        work.assets
            .get(&quire_core::model::AssetId(
                "embedded/data-image-0001.png".into()
            ))
            .unwrap()
            .mime,
        "image/png"
    );
    assert_eq!(
        work.assets
            .get(&quire_core::model::AssetId(
                "embedded/data-image-0002.bin".into()
            ))
            .unwrap()
            .mime,
        "application/octet-stream"
    );
}

#[test]
fn svg_metadata_inside_a_footnote_is_not_note_text() {
    let note = imported_note_text(
        "1",
        r#"<p>Seal <svg xmlns="http://www.w3.org/2000/svg"><title>Hidden title</title><desc>Hidden <tspan>desc</tspan></desc><metadata>Hidden meta</metadata><text>drawn</text></svg> of the press.</p>"#,
    );
    assert!(!note.contains("Hidden"), "{note:?}");
    assert!(note.contains("Seal"), "{note:?}");
    assert!(note.contains("drawn"), "{note:?}");
    assert!(note.contains("of the press."), "{note:?}");
}

#[test]
fn noteref_anchor_direction_ends_with_the_anchor() {
    // The reference is replaced by its note, and its end tag is consumed with it. Its `dir`
    // must still end there: the paragraph after it resolves `end` in the container's direction.
    let blocks = import_chapter_blocks(
        r##"<div dir="ltr">Bare text<a dir="rtl" epub:type="noteref" href="#fn1">1</a> goes on. <p style="text-align:end">Signed</p></div><aside id="fn1" epub:type="footnote"><p>Note</p></aside>"##,
    );
    let signed = blocks
        .iter()
        .find(|b| b.plain_text() == "Signed")
        .unwrap_or_else(|| panic!("missing paragraph in {blocks:?}"));
    assert_eq!(signed.align(), Some(TextAlign::Right));
}

#[test]
fn footnote_leading_quantity_numeral_before_lowercase_word_is_preserved() {
    // P5-16: "1 mile north..." must not lose its leading "1".
    assert_eq!(
        imported_note_text("1", "<p>1 mile north of the village.</p>"),
        "1 mile north of the village."
    );
    assert_eq!(
        imported_note_text("1", "<p>1 <em>mile</em> north.</p>"),
        "1 mile north."
    );
    // Delimited markers before lowercase words still strip cleanly.
    assert_eq!(
        imported_note_text("1", "<p>1. mile north.</p>"),
        "mile north."
    );
    assert_eq!(
        imported_note_text("1", "<p>1 — mile north.</p>"),
        "mile north."
    );
    assert_eq!(
        imported_note_text("1", "<p>1\u{00A0}mile north.</p>"),
        "mile north."
    );
}

#[test]
fn cross_file_standard_ebooks_endnotes_resolve_without_duplicate_backmatter() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // P5-05: Standard Ebooks pattern where chapter noterefs point to `endnotes.xhtml#note-N`.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("mimetype", opts).unwrap();
        zw.write_all(b"application/epub+zip").unwrap();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>SE Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c0" href="c0.xhtml" media-type="application/xhtml+xml"/><item id="end" href="endnotes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c0"/><itemref idref="end"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c0.xhtml">Chapter 1</a></li><li><a href="endnotes.xhtml">Endnotes</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c0.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch</title></head><body><h1>Ch</h1><p>Text<a href="endnotes.xhtml#note-1" id="noteref-1" epub:type="noteref">1</a> more<a href="endnotes.xhtml#note-2" id="noteref-2" epub:type="noteref">2</a> missing<a href="endnotes.xhtml#note-99" epub:type="noteref">3</a>.</p></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/endnotes.xhtml", opts).unwrap();
        zw.write_all(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>Endnotes</title></head><body epub:type=\"backmatter\"><section id=\"endnotes\" epub:type=\"endnotes\"><h2>Endnotes</h2><ol><li id=\"note-1\" epub:type=\"endnote\"><p>1 mile north. <a href=\"c0.xhtml#noteref-1\" epub:type=\"backlink\">\u{21A9}</a></p></li><li id=\"note-2\" epub:type=\"endnote\"><p>Second note. <a href=\"c0.xhtml#noteref-2\" epub:type=\"backlink\">\u{21A9}</a></p></li></ol></section></body></html>".as_bytes(),
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import cross-file endnotes epub");
    assert_eq!(
        work.tree.len(),
        1,
        "consumed endnotes-only file must not appear as duplicate back matter: {:?}",
        work.tree
    );
    let Block::Paragraph { ref content, .. } = work.tree[0].blocks[1] else {
        panic!("expected paragraph, got {:?}", work.tree[0].blocks);
    };
    let footnotes: Vec<String> = content
        .iter()
        .filter_map(|inl| match inl {
            Inline::Footnote(inner) => {
                let mut s = String::new();
                for child in inner {
                    child.plain_text(&mut s);
                }
                Some(s)
            }
            _ => None,
        })
        .collect();
    assert_eq!(footnotes, vec!["1 mile north.", "Second note."]);
    assert!(
        !footnotes.iter().any(|f| f.contains('\u{21A9}')),
        "backlink glyphs must be stripped: {footnotes:?}"
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("unresolved cross-file note reference") && w.contains("note-99")),
        "unresolved cross-file noteref must emit warning: {:?}",
        work.import_warnings
    );
}

#[test]
fn consumed_cross_file_endnotes_keep_part_divider_in_same_file_and_drop_endnotes_shell() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Part Endnotes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="p2" href="part2.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="ch3.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="p2"/><itemref idref="c3"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Chapter One</a></li><li><a href="part2.xhtml#p2">Part Two</a><ol><li><a href="part2.xhtml#c2">Chapter Two</a></li><li><a href="ch3.xhtml">Chapter Three</a></li></ol></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter One</title></head><body><section epub:type="chapter"><h2>Chapter One</h2><p>Body one<a href="part2.xhtml#n1" epub:type="noteref">1</a> continues.</p></section></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/part2.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Part Two</title></head><body><section id="p2" epub:type="part"><h1>Part Two</h1></section><section id="c2" epub:type="chapter"><h2>Chapter Two</h2><p>Body two.</p></section><section id="notes" epub:type="endnotes"><h2>Endnotes</h2><ol><li id="n1" epub:type="endnote"><p>The endnote text.</p></li></ol></section></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/ch3.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter Three</title></head><body><section epub:type="chapter"><h2>Chapter Three</h2><p>Body three.</p></section></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import part + endnotes epub");
    let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(
        titles,
        vec!["Chapter One", "Part Two", "Chapter Two", "Chapter Three"],
        "Part Two divider must be preserved and consumed Endnotes shell dropped: {:?}",
        work.tree
    );
    assert!(
        !work.tree[2]
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("Endnotes")),
        "orphan Endnotes heading must not merge into Chapter Two: {:?}",
        work.tree[2].blocks
    );
}

#[test]
fn plain_non_noteref_prose_links_to_notes_preserve_anchor_text_while_markers_resolve() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Plain Links</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="notes" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="notes"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">C1</a></li><li><a href="notes.xhtml">Notes</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C1</title></head><body><h2>C1</h2><p>See <a href="notes.xhtml#n1">the discussion in the appendix of notes</a> for details.</p><p>Also <a href="#a1">read the aside below</a> now.</p><p>Legacy marker<a href="notes.xhtml#n2">[2]</a> still resolves.</p><aside id="a1" epub:type="footnote"><p>Aside body.</p></aside></body></html>"##,
        )
        .unwrap();
        zw.start_file("OEBPS/notes.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Notes</title></head><body><section epub:type="endnotes"><h2>Notes</h2><ol><li id="n1" epub:type="endnote"><p>Endnote one body.</p></li><li id="n2" epub:type="endnote"><p>2. Endnote two body.</p></li></ol></section></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import plain prose link epub");
    let texts: Vec<String> = work.tree[0].blocks.iter().map(Block::plain_text).collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("See the discussion in the appendix of notes for details.")),
        "cross-file prose link text must stay intact: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("Also read the aside below now.")),
        "same-file prose link text must stay intact: {texts:?}"
    );
    // Legacy `[2]` plain marker still resolves to an inline footnote cleanly.
    let has_fn2 = work.tree[0].blocks.iter().any(|b| match b {
        Block::Paragraph { content, .. } => content.iter().any(|inl| match inl {
            Inline::Footnote(inner) => {
                let mut s = String::new();
                for c in inner {
                    c.plain_text(&mut s);
                }
                s.contains("Endnote two body.")
            }
            _ => false,
        }),
        _ => false,
    });
    assert!(
        has_fn2,
        "legacy [2] plain marker should resolve to footnote"
    );
}

#[test]
fn pandoc_trailing_and_mid_chapter_footnotes_containers_keep_single_chapter() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Pandoc Footnotes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Chapter One</a></li><li><a href="ch2.xhtml">Chapter Two</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        // (1) Pandoc trailing `<section epub:type="footnotes"><hr/><ol>...</ol></section>`.
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter One</title></head><body><h1>Chapter One</h1><p>Opening prose<a href="#fn1" epub:type="noteref">1</a> ends here.</p><section id="footnotes" class="footnotes" epub:type="footnotes"><hr/><ol><li id="fn1" epub:type="footnote"><p>Pandoc footnote text.</p></li></ol></section></body></html>"##,
        )
        .unwrap();
        // (2) Mid-chapter footnotes container: prose after it stays in Chapter Two.
        zw.start_file("OEBPS/ch2.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter Two</title></head><body><h1>Chapter Two</h1><p>First half<a href="#fn2" epub:type="noteref">1</a>.</p><section epub:type="footnotes"><hr/><ol><li id="fn2" epub:type="footnote"><p>Mid-chapter note.</p></li></ol></section><p>Second half continues cleanly.</p></body></html>"##,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import pandoc footnotes epub");
    let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(
        titles,
        vec!["Chapter One", "Chapter Two"],
        "footnotes containers must never spawn spurious extra chapters: {:?}",
        work.tree
    );
    assert!(
        !work.tree[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::SceneBreak)),
        "pandoc <hr/> inside consumed footnotes section must not leak into Chapter One: {:?}",
        work.tree[0].blocks
    );
    let ch2_texts: Vec<String> = work.tree[1].blocks.iter().map(Block::plain_text).collect();
    assert!(
        ch2_texts.iter().any(|t| t.contains("First half")),
        "Chapter Two missing first half: {ch2_texts:?}"
    );
    assert!(
        ch2_texts
            .iter()
            .any(|t| t.contains("Second half continues cleanly.")),
        "prose after mid-chapter footnotes container must remain in Chapter Two: {ch2_texts:?}"
    );
}

#[test]
fn same_file_heading_with_noteref_preserves_part_divider_section() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Part Footnote</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="p1" href="part1.xhtml" media-type="application/xhtml+xml"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="p1"/><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="part1.xhtml">Part One</a><ol><li><a href="ch1.xhtml">Chapter One</a></li></ol></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/part1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Part One</title></head><body><h1>Part One<a epub:type="noteref" href="#n1">*</a></h1><aside epub:type="footnote" id="n1"><p>Translator note on Part One.</p></aside></body></html>"##,
        )
        .unwrap();
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter One</title></head><body><h2>Chapter One</h2><p>Chapter body.</p></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import part with same-file footnote");
    let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
    assert!(
        titles.contains(&"Part One"),
        "Part One section with same-file footnote on heading must never be dropped: {:?}",
        work.tree
    );
    let part = work.tree.iter().find(|n| n.title == "Part One").unwrap();
    let has_note = part.blocks.iter().any(|b| match b {
        Block::Heading { content, .. } => content.iter().any(|inl| match inl {
            Inline::Footnote(inner) => {
                let mut s = String::new();
                for c in inner {
                    c.plain_text(&mut s);
                }
                s.contains("Translator note on Part One.")
            }
            _ => false,
        }),
        _ => false,
    });
    assert!(
        has_note,
        "Part One heading must retain inlined same-file footnote: {:?}",
        part.blocks
    );
}
