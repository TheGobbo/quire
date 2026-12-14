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
    let ja_structured = &ja_work.structured_import_warnings;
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
    assert!(warnings_besides_summary(&pl_work).is_empty());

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
    // The TOC nests both chapters under the part its target declares (`epub:type="part"`).
    let titles: Vec<(&str, Vec<&str>)> = work
        .tree
        .iter()
        .map(|n| {
            (
                n.title.as_str(),
                n.children.iter().map(|c| c.title.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        titles,
        vec![
            ("Chapter One", vec![]),
            ("Part Two", vec!["Chapter Two", "Chapter Three"])
        ],
        "Part Two divider must be preserved and consumed Endnotes shell dropped: {:?}",
        work.tree
    );
    let chapter_two = &work.tree[1].children[0];
    assert!(
        !chapter_two
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("Endnotes")),
        "orphan Endnotes heading must not merge into Chapter Two: {:?}",
        chapter_two.blocks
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

#[test]
fn r3_02_notes_container_flushes_before_toc_fragment_splits() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // (A) Malformed unclosed `<div epub:type="footnotes">` inside Chapter 1 must not swallow
    // TOC splits for Chapters 2..4.
    let mut buf_a = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf_a);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Unclosed Notes Container</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Ch1</a></li><li><a href="c1.xhtml#c2">Ch2</a></li><li><a href="c1.xhtml#c3">Ch3</a></li><li><a href="c1.xhtml#c4">Ch4</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head><body><section id="c1"><h1>Ch1</h1><p>T.</p><div epub:type="footnotes"><aside epub:type="footnote" id="n1"><p>N1 note from chapter one.</p></aside></section><section id="c2"><h1>Ch2</h1><p>Chapter two prose.</p></section><section id="c3"><h1>Ch3</h1><p>Chapter three prose.</p></section><section id="c4"><h1>Ch4</h1><p>Chapter four prose.</p></section></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let work_a = EpubImporter
        .import(&buf_a.into_inner())
        .expect("import malformed notes container epub");
    let titles_a: Vec<&str> = work_a.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles_a, vec!["Ch1", "Ch2", "Ch3", "Ch4"]);
    assert!(
        work_a.tree[0]
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("N1 note from chapter one.")),
        "unconsumed note from Ch1 must stay in Ch1: {:?}",
        work_a.tree[0].blocks
    );

    // (B) Well-formed `<section epub:type="backmatter endnotes" id="notes">` with nested TOC
    // sub-sections `#nc1` and `#nc2` must preserve every sub-section node.
    let mut buf_b = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf_b);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Nested Endnotes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="notes" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="notes"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Chapter 1</a></li><li><a href="notes.xhtml#notes">Notes</a><ol><li><a href="notes.xhtml#nc1">Notes to Chapter 1</a></li><li><a href="notes.xhtml#nc2">Notes to Chapter 2</a></li></ol></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter 1</title></head><body><h1>Chapter 1</h1><p>One<a href="notes.xhtml#e1">1</a>.</p></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/notes.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Notes</title></head><body><section epub:type="backmatter endnotes" id="notes"><h1>Notes</h1><section id="nc1"><h2>Notes to Chapter 1</h2><ol><li id="e1"><p>Endnote for one.</p></li></ol></section><section id="nc2"><h2>Notes to Chapter 2</h2><ol><li id="e2"><p>Endnote for two.</p></li></ol></section></section></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let work_b = EpubImporter
        .import(&buf_b.into_inner())
        .expect("import nested endnotes epub");
    fn collect_titles<'a>(nodes: &'a [quire_core::model::LiteraryNode], out: &mut Vec<&'a str>) {
        for n in nodes {
            out.push(&n.title);
            collect_titles(&n.children, out);
        }
    }
    let mut titles_b = Vec::new();
    collect_titles(&work_b.tree, &mut titles_b);
    // Plain `<li id>` inside `<section epub:type="backmatter endnotes">` resolves `#e1` into
    // Chapter 1 as an inline footnote, dropping the fully-consumed `Notes to Chapter 1` shell
    // while preserving the unconsumed `Notes to Chapter 2` TOC sub-section.
    assert!(
        work_b.tree[0].blocks.iter().any(|b| match b {
            quire_core::model::Block::Paragraph { content, .. } => content.iter().any(|i| {
                matches!(i, Inline::Footnote(inls) if inls.iter().any(|inner| matches!(inner, Inline::Text(t) if t.contains("Endnote for one."))))
            }),
            _ => false,
        }),
        "Chapter 1 must inline endnote #e1 from epub:type=endnotes <li id>: {:?}",
        work_b.tree[0].blocks
    );
    assert!(
        !titles_b.contains(&"Notes to Chapter 1") && titles_b.contains(&"Notes to Chapter 2"),
        "consumed sub-section must drop while unconsumed sub-section survives TOC splitting: {titles_b:?}"
    );
}

#[test]
fn r3_04_multiblock_minified_footnotes_emit_line_breaks() {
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
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Minified Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Ch</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch</title></head><body><h1>Ch</h1><p>Para<a epub:type="noteref" href="#n1">1</a>.</p><p>Q<a epub:type="noteref" href="#n2">2</a>.</p><section epub:type="endnotes"><ol><li epub:type="endnote" id="n1"><p>First para.</p><p>Second para.</p></li><li epub:type="endnote" id="n2"><p>Alpha</p><blockquote><p>quoted</p></blockquote><ul><li>x</li><li>y</li></ul></li></ol></section></body></html>"##,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import minified footnotes epub");
    let blocks = &work.tree[0].blocks;
    let fn_texts: Vec<String> = blocks
        .iter()
        .flat_map(|b| match b {
            Block::Paragraph { content, .. } => content.iter().filter_map(|i| match i {
                Inline::Footnote(inner) => {
                    assert!(
                        inner.iter().any(|c| matches!(c, Inline::LineBreak)),
                        "multi-block minified footnote must separate blocks with Inline::LineBreak: {inner:?}"
                    );
                    assert!(
                        !matches!(inner.first(), Some(Inline::LineBreak))
                            && !matches!(inner.last(), Some(Inline::LineBreak)),
                        "footnote must not have leading or trailing LineBreak: {inner:?}"
                    );
                    let mut s = String::new();
                    for c in inner {
                        c.plain_text(&mut s);
                    }
                    Some(s)
                }
                _ => None,
            }).collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(
        fn_texts,
        vec!["First para. Second para.", "Alpha quoted x y"]
    );
}

#[test]
fn r3_05_unreferenced_notes_and_sidebars_stay_in_place_in_document_order() {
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
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Sidebars</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Ch1</a></li><li><a href="c1.xhtml#c2">Ch2</a></li><li><a href="c1.xhtml#c3">Ch3</a></li><li><a href="c2.xhtml">Sidebars</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head><body><section id="c1"><h1>Ch1</h1><p>One, see <a href="#n1">[Note]</a>.</p><aside epub:type="footnote" id="n1"><p>Note that belongs to chapter one.</p></aside><p>One more.</p></section><section id="c2"><h1>Ch2</h1><p>Two.</p></section><section id="c3"><h1>Ch3</h1><p>Three.</p></section></body></html>"##,
        )
        .unwrap();
        let mut sidebars = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Sidebars</title></head><body><h1>Sidebars</h1>"#,
        );
        for i in 1..=12 {
            sidebars.push_str(&format!(
                r#"<aside epub:type="note" id="n{i}"><p>Sidebar {i}.</p></aside><p>Para after sidebar {i}.</p>"#
            ));
        }
        sidebars.push_str("</body></html>");
        zw.start_file("OEBPS/c2.xhtml", opts).unwrap();
        zw.write_all(sidebars.as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import unreferenced notes & sidebars");
    assert_eq!(work.tree.len(), 4);
    let ch1_texts: Vec<String> = work.tree[0].blocks.iter().map(Block::plain_text).collect();
    let ch3_texts: Vec<String> = work.tree[2].blocks.iter().map(Block::plain_text).collect();
    assert!(
        ch1_texts
            .iter()
            .any(|t| t == "Note that belongs to chapter one."),
        "unconsumed note must stay in Ch1: {ch1_texts:?}"
    );
    assert!(
        !ch3_texts
            .iter()
            .any(|t| t == "Note that belongs to chapter one."),
        "unconsumed note must not move to Ch3: {ch3_texts:?}"
    );
    let sb_texts: Vec<String> = work.tree[3]
        .blocks
        .iter()
        .map(Block::plain_text)
        .filter(|t| t.starts_with("Sidebar "))
        .collect();
    let expected_sb: Vec<String> = (1..=12).map(|i| format!("Sidebar {i}.")).collect();
    assert_eq!(
        sb_texts, expected_sb,
        "sidebars must preserve exact document order 1..12"
    );
}

#[test]
fn r3a_07_toc_anchor_inside_heading_in_notes_container_preserves_heading_block() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // Case 1a: `<h2><a id="notes"/>Notes</h2>` inside `<section epub:type="endnotes">` with TOC
    // title `"Notes"` must be parsed as `Block::Heading` (so leading-heading dedup strips it
    // cleanly rather than leaving a stray `Block::Paragraph("Notes")`).
    // Case 1b: `<h2><a id="notes2"/>Author Commentary</h2>` inside `<section epub:type="endnotes">`
    // with TOC title `"Commentary"` must remain a `Block::Heading { level: 2 }` in `blocks`.
    // Case 2: `<h2><a id="ch2"/>Chapter Two: The Return</h2>` after an unclosed
    // `<div epub:type="footnotes">` must likewise stay a `Block::Heading { level: 2 }`.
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
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Heading Split Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Chapter One</a></li><li><a href="c1.xhtml#notes">Notes</a></li><li><a href="c1.xhtml#notes2">Commentary</a></li><li><a href="c2.xhtml#c2a">Part A</a></li><li><a href="c2.xhtml#ch2">Chapter Two</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C1</title></head><body><section id="c1"><h1>Chapter One</h1><p>Opening prose.</p></section><section epub:type="endnotes"><h2><a id="notes"/>Notes</h2><p>General endnote body.</p></section><section epub:type="endnotes"><h2><a id="notes2"/>Author Commentary</h2><p>Detailed commentary.</p></section></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c2.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C2</title></head><body><section id="c2a"><h1>Part A</h1><p>Before notes.</p><div epub:type="footnotes"><aside epub:type="footnote" id="fn1"><p>Unconsumed note.</p></aside></section><h2><a id="ch2"/>Chapter Two: The Return</h2><p>Second chapter prose.</p></body></html>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import heading-split notes epub");
    let notes_node = work
        .tree
        .iter()
        .find(|n| n.title == "Notes")
        .expect("expected Notes node");
    assert!(
        !notes_node
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Paragraph { .. }) && b.plain_text() == "Notes"),
        "Notes heading inside <section epub:type=\"endnotes\"> must never be flattened to a paragraph: {:?}",
        notes_node.blocks
    );
    let commentary_node = work
        .tree
        .iter()
        .find(|n| n.title == "Commentary")
        .expect("expected Commentary node");
    assert!(
        commentary_node.blocks.iter().any(
            |b| matches!(b, Block::Heading { level: 2, .. } if b.plain_text() == "Author Commentary")
        ),
        "Author Commentary heading inside <section epub:type=\"endnotes\"> must stay Block::Heading: {:?}",
        commentary_node.blocks
    );
    let ch2_node = work
        .tree
        .iter()
        .find(|n| n.title == "Chapter Two")
        .expect("expected Chapter Two node");
    assert!(
        ch2_node.blocks.iter().any(
            |b| matches!(b, Block::Heading { level: 2, .. } if b.plain_text() == "Chapter Two: The Return")
        ),
        "Chapter Two heading after unclosed <div epub:type=\"footnotes\"> must stay Block::Heading: {:?}",
        ch2_node.blocks
    );
}

#[test]
fn r3a_09_prescan_matches_whitespace_padded_anchor_and_nested_refs_inside_unreferenced_note() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let pad = " ".repeat(72);
    let c1_xhtml = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch</title></head><body><h1>Ch</h1><p>Body with padded marker<a href="#fn1">{pad}1</a>.</p><aside epub:type="footnote" id="fn1"><p>Padded footnote text.</p></aside><aside epub:type="footnote" id="noteB"><p>Nested target note B.</p></aside><aside epub:type="note" id="noteA"><p>Unreferenced sidebar citing<a href="#noteB">[2]</a> in place.</p></aside></body></html>"##
    );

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
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Prescan Parity</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Ch</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(c1_xhtml.as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import prescan parity epub");
    let blocks = &work.tree[0].blocks;
    let plain_blocks: Vec<String> = blocks.iter().map(Block::plain_text).collect();

    // 1. Whitespace-padded plain marker `<a href="#fn1">   ...72 spaces...1</a>` must be
    // recognized by prescan AND body parser so `fn1` is inlined once and NOT duplicated in place.
    let fn1_block_occurrences = plain_blocks
        .iter()
        .filter(|t| t.contains("Padded footnote text."))
        .count();
    assert_eq!(
        fn1_block_occurrences, 1,
        "fn1 must appear only as inline footnote, never duplicated as standalone block: {plain_blocks:?}"
    );

    // 2. Unreferenced noteA citing noteB marks noteB as referenced during prescan so noteB is
    // inlined inside noteA and NOT duplicated as a standalone paragraph.
    let note_b_block_occurrences = plain_blocks
        .iter()
        .filter(|t| t.contains("Nested target note B."))
        .count();
    assert_eq!(
        note_b_block_occurrences, 1,
        "noteB cited by unreferenced noteA must not be duplicated: {plain_blocks:?}"
    );
    assert!(
        plain_blocks
            .iter()
            .any(|t| t.contains("Unreferenced sidebar citing")
                && t.contains("Nested target note B.")),
        "unreferenced noteA should carry noteB inline: {plain_blocks:?}"
    );
}

#[test]
fn r3b_01_anchor_wrapping_sup_marker_inlines_once_without_duplicating_note_body() {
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
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Anchor Wrapped Sup</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Ch</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>Ch</title></head><body><h1>Ch</h1><p>Letter ref<a href="#n1"><sup>a</sup></a> and circled ref<a href="#n2"><sup>①</sup></a>. Plain prose <a href="#n3">read note</a>.</p><aside epub:type="footnote" id="n1"><p>NOTE-A body.</p></aside><aside epub:type="footnote" id="n2"><p>NOTE-CIRCLED body.</p></aside><aside epub:type="footnote" id="n3"><p>NOTE-PROSE body.</p></aside><aside epub:type="note" id="n4"><p>Sidebar with nested<a href="#n5"><sup>b</sup></a>.</p></aside><aside epub:type="footnote" id="n5"><p>NOTE-NESTED body.</p></aside></body></html>"##
                .as_bytes(),
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import anchor-wrapping-sup epub");
    let plain_blocks: Vec<String> = work.tree[0].blocks.iter().map(Block::plain_text).collect();

    assert_eq!(
        plain_blocks
            .iter()
            .filter(|t| t.contains("NOTE-A body."))
            .count(),
        1,
        "<a href=\"#n1\"><sup>a</sup></a> must inline once without leaving a duplicate block: {plain_blocks:?}"
    );
    assert_eq!(
        plain_blocks
            .iter()
            .filter(|t| t.contains("NOTE-CIRCLED body."))
            .count(),
        1,
        "<a href=\"#n2\"><sup>①</sup></a> must inline once without leaving a duplicate block: {plain_blocks:?}"
    );
    assert_eq!(
        plain_blocks
            .iter()
            .filter(|t| t.contains("NOTE-NESTED body."))
            .count(),
        1,
        "nested <a href=\"#n5\"><sup>b</sup></a> inside unreferenced sidebar must inline once: {plain_blocks:?}"
    );
    // Control: non-superscript prose link `<a href="#n3">read note</a>` is NOT a marker, so n3
    // stays in place as a standalone block.
    assert!(
        plain_blocks.iter().any(|t| t == "NOTE-PROSE body."),
        "control unconsumed prose-linked note must remain in body: {plain_blocks:?}"
    );
}

#[test]
fn r3b_02_toc_fragment_heading_inside_endnotes_discards_when_empty_and_keeps_when_nonempty() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // (a) TOC fragment targeting `<h2 id="notes">Notes</h2>` inside `<section epub:type="endnotes">`
    // where ALL notes are consumed as footnotes -> empty "Notes" node must NOT be emitted.
    let mut buf_empty = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf_empty);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Empty Notes Split</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#ch1">Chapter 1</a></li><li><a href="c1.xhtml#notes">Notes</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>Ch 1</title></head><body><section id="ch1"><h1>Chapter 1</h1><p>Body text<a epub:type="noteref" href="#n1">1</a>.</p></section><section epub:type="endnotes"><h2 id="notes">Notes</h2><aside epub:type="endnote" id="n1"><p>Consumed note one.</p></aside></section></body></html>"##,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let work_empty = EpubImporter
        .import(&buf_empty.into_inner())
        .expect("import consumed endnotes split epub");
    assert_eq!(
        work_empty.tree.len(),
        1,
        "all-consumed endnotes container with heading TOC fragment must not emit empty Notes node: {:?}",
        work_empty.tree.iter().map(|n| &n.title).collect::<Vec<_>>()
    );
    assert_eq!(work_empty.tree[0].title, "Chapter 1");
    assert!(
        work_empty.tree[0]
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("Consumed note one.")),
        "consumed note must be inlined in Chapter 1"
    );

    // (b) TOC fragment targeting `<h2 id="notes">Notes</h2>` inside `<section epub:type="endnotes">`
    // where an unreferenced note remains -> heading + remaining content must be preserved cleanly.
    let mut buf_nonempty = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf_nonempty);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Partial Notes Split</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/nav.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#ch1">Chapter 1</a></li><li><a href="c1.xhtml#notes">Notes</a></li></ol></nav></body></html>"#,
        )
        .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
            br##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/ops"><head><title>Ch 1</title></head><body><section id="ch1"><h1>Chapter 1</h1><p>Body text<a epub:type="noteref" href="#n1">1</a>.</p></section><section epub:type="endnotes"><h2 id="notes">Author Notes</h2><aside epub:type="endnote" id="n1"><p>Consumed note one.</p></aside><aside epub:type="endnote" id="n2"><p>Unreferenced note two.</p></aside></section></body></html>"##,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let work_nonempty = EpubImporter
        .import(&buf_nonempty.into_inner())
        .expect("import partial endnotes split epub");
    assert_eq!(
        work_nonempty.tree.len(),
        2,
        "endnotes container with remaining unreferenced note must keep Notes node: {:?}",
        work_nonempty
            .tree
            .iter()
            .map(|n| &n.title)
            .collect::<Vec<_>>()
    );
    let notes_node = &work_nonempty.tree[1];
    assert_eq!(notes_node.title, "Notes");
    assert!(
        notes_node.blocks.iter().any(
            |b| matches!(b, Block::Heading { level: 2, .. } if b.plain_text() == "Author Notes")
        ),
        "Author Notes heading must remain Block::Heading: {:?}",
        notes_node.blocks
    );
    assert!(
        notes_node
            .blocks
            .iter()
            .any(|b| b.plain_text() == "Unreferenced note two."),
        "unreferenced note must remain in Notes node: {:?}",
        notes_node.blocks
    );
    assert!(
        !notes_node
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("Consumed note one.")),
        "consumed note must not appear in Notes node: {:?}",
        notes_node.blocks
    );
}

#[test]
fn r3c_01_and_r3c_02_multi_split_all_consumed_endnotes_discard_and_blockquote_stays_intact() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let build_epub = |files: &[(&str, &str)]| -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            for (path, body) in files {
                zw.start_file(*path, opts).unwrap();
                zw.write_all(body.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    let container_xml = r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let single_opf = r#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Multi Split Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;

    // Shape 1 (`R3C-01`): `<h1 id="notes">` followed by `<h2 id="nch1">`, both in TOC, all notes consumed.
    let epub_s1 = build_epub(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", single_opf),
        (
            "OEBPS/nav.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Ch1</a></li><li><a href="c1.xhtml#notes">Notes</a><ol><li><a href="c1.xhtml#nch1">Ch1 Notes</a></li></ol></li></ol></nav></body></html>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C1</title></head><body><section id="c1"><h1>Ch1</h1><p>Body<a epub:type="noteref" href="#n1">1</a>.</p></section><section epub:type="endnotes"><h1 id="notes">Notes</h1><h2 id="nch1">Ch1 Notes</h2><aside epub:type="endnote" id="n1"><p>Consumed endnote one.</p></aside></section></body></html>"##,
        ),
    ]);
    let work_s1 = EpubImporter.import(&epub_s1).expect("import shape 1");
    assert_eq!(
        work_s1
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Ch1"],
        "R3C-01 shape 1: multi-split all-consumed endnotes container must leave no empty Notes node"
    );

    // Shape 2 (`R3C-01`): `<section epub:type="endnotes" id="notes"><h1>Notes</h1><section id="nc1">...`
    let epub_s2 = build_epub(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", single_opf),
        (
            "OEBPS/nav.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Ch1</a></li><li><a href="c1.xhtml#notes">Notes</a><ol><li><a href="c1.xhtml#nc1">Notes 1</a></li></ol></li></ol></nav></body></html>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C1</title></head><body><section id="c1"><h1>Ch1</h1><p>Body<a epub:type="noteref" href="#n1">1</a>.</p></section><section epub:type="endnotes" id="notes"><h1>Notes</h1><section id="nc1"><h2>Notes 1</h2><aside epub:type="endnote" id="n1"><p>Consumed nested endnote.</p></aside></section></section></body></html>"##,
        ),
    ]);
    let work_s2 = EpubImporter.import(&epub_s2).expect("import shape 2");
    assert_eq!(
        work_s2
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Ch1"],
        "R3C-01 shape 2: nested section endnotes container must leave no empty Notes node"
    );

    // Shape 3 (`R3C-01`): Cross-file `notes.xhtml` with `#notes` > `#nc1`, `#nc2`, all typed endnotes consumed.
    let multi_opf = r#"<?xml version="1.0" encoding="UTF-8"?><package xmlns="http://www.idpf.org/opf" version="3.0" unique-identifier="u"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="u">id</dc:identifier><dc:title>Cross File Multi Split</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="notes" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="notes"/></spine></package>"#;
    let epub_s3 = build_epub(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", multi_opf),
        (
            "OEBPS/nav.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Chapter 1</a></li><li><a href="notes.xhtml#notes">Notes</a><ol><li><a href="notes.xhtml#nc1">Notes 1</a></li><li><a href="notes.xhtml#nc2">Notes 2</a></li></ol></li></ol></nav></body></html>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Chapter 1</title></head><body><h1>Chapter 1</h1><p>First<a epub:type="noteref" href="notes.xhtml#e1">1</a> and second<a epub:type="noteref" href="notes.xhtml#e2">2</a>.</p></body></html>"#,
        ),
        (
            "OEBPS/notes.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Notes</title></head><body><section epub:type="backmatter endnotes" id="notes"><h1>Notes</h1><section id="nc1"><h2>Notes 1</h2><aside epub:type="endnote" id="e1"><p>Endnote one.</p></aside></section><section id="nc2"><h2>Notes 2</h2><aside epub:type="endnote" id="e2"><p>Endnote two.</p></aside></section></section></body></html>"#,
        ),
    ]);
    let work_s3 = EpubImporter.import(&epub_s3).expect("import shape 3");
    assert_eq!(
        work_s3
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Chapter 1"],
        "R3C-01 shape 3: cross-file all-consumed multi-split endnotes must emit no Notes node"
    );

    // `R3C-02`: TOC anchor inside a `<blockquote>` inside an endnotes container must not tear the quote.
    let epub_bq = build_epub(&[
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", single_opf),
        (
            "OEBPS/nav.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml#c1">Ch1</a></li><li><a href="c1.xhtml#notes">Notes</a></li><li><a href="c1.xhtml#qmid">Quote Mid</a></li></ol></nav></body></html>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>C1</title></head><body><section id="c1"><h1>Ch1</h1><p>Opening prose.</p></section><section epub:type="endnotes" id="notes"><h2>Notes</h2><blockquote><p>First quote paragraph.</p><p id="qmid">Second quote paragraph.</p></blockquote></section></body></html>"#,
        ),
    ]);
    let work_bq = EpubImporter
        .import(&epub_bq)
        .expect("import blockquote in endnotes");
    let quote_blocks: Vec<&Vec<Block>> = work_bq
        .tree
        .iter()
        .flat_map(|n| n.blocks.iter())
        .filter_map(|b| match b {
            Block::BlockQuote(inner) => Some(inner),
            _ => None,
        })
        .collect();
    assert_eq!(
        quote_blocks.len(),
        1,
        "R3C-02: blockquote spanning a TOC anchor inside endnotes must stay one intact BlockQuote: {:?}",
        work_bq.tree
    );
    let quote_texts: Vec<String> = quote_blocks[0].iter().map(Block::plain_text).collect();
    assert_eq!(
        quote_texts,
        vec!["First quote paragraph.", "Second quote paragraph."],
        "R3C-02: both paragraphs must stay inside the intact BlockQuote"
    );
}

#[test]
fn wave5_r4_footnotes_block_separators_pandoc_backlink_html5_and_data_uri_budget() {
    use crate::HtmlImporter;
    use quire_core::importer::zip_io::decode_html_text_bytes;

    let single_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Notes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;

    // R4-14: minified footnotes using td, th, section, hr, aside, header emit LineBreak instead
    // of fusing words across block boundaries.
    let xhtml = concat!(
        r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch</title></head><body><h1>Ch</h1>"##,
        r##"<p>a<a epub:type="noteref" href="#f_td">1</a> b<a epub:type="noteref" href="#f_th">2</a> c<a epub:type="noteref" href="#f_sec">3</a> d<a epub:type="noteref" href="#f_hr">4</a> e<a epub:type="noteref" href="#f_aside">5</a> f<a epub:type="noteref" href="#f_hdr">6</a></p>"##,
        r##"<aside epub:type="footnote" id="f_td"><table><tr><td>Waa</td><td>Wbb</td></tr></table></aside>"##,
        r##"<aside epub:type="footnote" id="f_th"><table><tr><th>Waa</th><th>Wbb</th></tr></table></aside>"##,
        r##"<aside epub:type="footnote" id="f_sec"><section>Waa</section><section>Wbb</section></aside>"##,
        r##"<aside epub:type="footnote" id="f_hr">Waa<hr/>Wbb</aside>"##,
        r##"<aside epub:type="footnote" id="f_aside"><aside>Waa</aside><aside>Wbb</aside></aside>"##,
        r##"<aside epub:type="footnote" id="f_hdr"><header>Waa</header><footer>Wbb</footer></aside>"##,
        r##"</body></html>"##,
    );
    let epub_r14 = build_epub(&[
        ("OEBPS/content.opf", single_opf.as_slice()),
        ("OEBPS/ch.xhtml", xhtml.as_bytes()),
    ]);
    let work_r14 = EpubImporter.import(&epub_r14).expect("import r4-14 epub");
    let Block::Paragraph { ref content, .. } = work_r14.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    let notes: Vec<&Vec<Inline>> = content
        .iter()
        .filter_map(|inl| match inl {
            Inline::Footnote(inner) => Some(inner),
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 6);
    for (idx, note) in notes.iter().enumerate() {
        assert_eq!(
            *note,
            &vec![
                Inline::Text("Waa".into()),
                Inline::LineBreak,
                Inline::Text("Wbb".into()),
            ],
            "R4-14 note {idx} fused words instead of separating blocks"
        );
    }

    // R4-16: Pandoc EPUB `<a role="doc-backlink">1</a>. Text` strips the leftover `". "` while
    // preserving ellipsis `...` and leading numbers like `1847 was the year`.
    let pandoc_epub_xhtml = concat!(
        r##"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch</title></head><body><h1>Ch</h1>"##,
        r##"<p>Surgeon<a href="#fn1" epub:type="noteref" role="doc-noteref">1</a> in year<a href="#fn2" epub:type="noteref" role="doc-noteref">2</a> and pause<a href="#fn3" epub:type="noteref" role="doc-noteref">3</a>.</p>"##,
        r##"<section epub:type="footnotes"><ol>"##,
        r##"<li id="fn1" epub:type="footnote"><p><a href="#fnref1" role="doc-backlink">1</a>. Member of the Royal College.</p></li>"##,
        r##"<li id="fn2" epub:type="footnote"><p><a href="#fnref2" role="doc-backlink">2</a>. 1847 was the year.</p></li>"##,
        r##"<li id="fn3" epub:type="footnote"><p><a href="#fnref3" role="doc-backlink">3</a>... trailing ellipsis.</p></li>"##,
        r##"</ol></section></body></html>"##,
    );
    let epub_r16 = build_epub(&[
        ("OEBPS/content.opf", single_opf.as_slice()),
        ("OEBPS/ch.xhtml", pandoc_epub_xhtml.as_bytes()),
    ]);
    let work_r16 = EpubImporter.import(&epub_r16).expect("import r4-16 epub");
    let Block::Paragraph { ref content, .. } = work_r16.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    let note_texts: Vec<String> = content
        .iter()
        .filter_map(|inl| match inl {
            Inline::Footnote(inner) => {
                let mut s = String::new();
                for c in inner {
                    c.plain_text(&mut s);
                }
                Some(s)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        note_texts,
        vec![
            "Member of the Royal College.",
            "1847 was the year.",
            "... trailing ellipsis.",
        ]
    );

    // R4-17: Pandoc standalone HTML5 `<aside role="doc-endnotes"><hr/><ol><li id="fn1">...`
    // attaches footnotes to `<a class="footnote-ref">` and discards the empty endnotes shell.
    let pandoc_html5 = concat!(
        r##"<!DOCTYPE html><html lang="en"><head><title>Doc</title></head><body>"##,
        r##"<h1>Chapter One</h1><p>He trained<a href="#fn1" class="footnote-ref" id="fnref1" role="doc-noteref"><sup>1</sup></a> well.</p>"##,
        r##"<h1>Chapter Two</h1><p>Population<a href="#fn2" class="footnote-ref" id="fnref2" role="doc-noteref"><sup>2</sup></a> grew.</p>"##,
        r##"<aside id="footnotes" class="footnotes footnotes-end-of-document" role="doc-endnotes"><hr/><ol>"##,
        r##"<li id="fn1"><p>Member of the Royal College.<a href="#fnref1" class="footnote-back" role="doc-backlink">↩︎</a></p></li>"##,
        r##"<li id="fn2"><p>Approximately 52,000.<a href="#fnref2" class="footnote-back" role="doc-backlink">↩︎</a></p></li>"##,
        r##"</ol></aside></body></html>"##,
    );
    let html_work = HtmlImporter
        .import(pandoc_html5.as_bytes())
        .expect("import html5");
    assert_eq!(html_work.tree.len(), 2, "{:?}", html_work.tree);
    let mut attached = Vec::new();
    for node in &html_work.tree {
        for b in &node.blocks {
            if let Block::Paragraph { content, .. } = b {
                for inl in content {
                    if let Inline::Footnote(inner) = inl {
                        let mut s = String::new();
                        for c in inner {
                            c.plain_text(&mut s);
                        }
                        attached.push(s);
                    }
                }
            }
        }
    }
    assert_eq!(
        attached,
        vec!["Member of the Royal College.", "Approximately 52,000."]
    );

    // R4-18: standalone HTML > 48 MiB due to embedded base64 `data:image/` payloads passes the
    // HTML text budget, while > 48 MiB of non-data-image HTML text is still rejected.
    let big_b64 = "A".repeat(49 * 1024 * 1024);
    let big_data_uri_html = format!(
        r##"<!DOCTYPE html><html><body><h1>Ch</h1><p>Short.</p><img src="data:image/png;base64,{big_b64}"/></body></html>"##
    );
    assert!(
        decode_html_text_bytes(big_data_uri_html.as_bytes()).is_ok(),
        "R4-18: HTML > 48 MiB solely due to base64 data:image/ payload must pass text cap"
    );
    let big_prose_html = format!(
        "<!DOCTYPE html><html><body><p>{}</p></body></html>",
        "x".repeat(49 * 1024 * 1024)
    );
    assert!(
        decode_html_text_bytes(big_prose_html.as_bytes()).is_err(),
        "R4-18: HTML > 48 MiB of non-image text must still be rejected"
    );

    // F14: malformed HTML inside `<section class="footnotes">` (unclosed HTML5 `<p>` in standalone
    // HTML, plus stray `</span>` in EPUB XHTML) must not desync footnote container tracking so
    // notes inside stay captured and a subsequent `<ol><li id="later">` outside the footnotes
    // container is NOT misread as a footnote.
    let unclosed_p_html = r##"<!DOCTYPE html>
    <html><body>
      <h1>Ch</h1>
      <p>Lead text<a href="#fn1" class="footnote-ref"><sup>1</sup></a> and <a href="#later"><sup>2</sup></a>.</p>
      <section class="footnotes">
        <p>unclosed heading note
        <ol>
          <li id="fn1"><p>Captured note.<a href="#fnref1" class="footnote-back" role="doc-backlink">↩</a></p></li>
        </ol>
      </section>
      <ol><li id="later">Regular list item outside footnotes.</li></ol>
    </body></html>"##;
    let html_work = HtmlImporter
        .import(unclosed_p_html.as_bytes())
        .expect("import unclosed-p footnotes html");

    let stray_end_xhtml = br##"<?xml version="1.0" encoding="UTF-8"?>
    <html xmlns="http://www.w3.org/1999/xhtml"><body>
      <h1>Ch</h1>
      <p>Lead text<a href="#fn1" class="footnote-ref"><sup>1</sup></a> and <a href="#later"><sup>2</sup></a>.</p>
      <section class="footnotes">
        </span>
        <p>unclosed wrapper
        <ol>
          <li id="fn1"><p>Captured note.<a href="#fnref1" class="footnote-back" role="doc-backlink">&#x21A9;</a></p></li>
        </ol>
      </section>
      <ol><li id="later">Regular list item outside footnotes.</li></ol>
    </body></html>"##;
    let stray_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>F14</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    let epub_work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", stray_opf),
            ("OEBPS/c1.xhtml", stray_end_xhtml),
        ]))
        .expect("import stray-end footnotes epub");

    for (label, work) in [
        ("html unclosed-p", html_work),
        ("epub stray-end", epub_work),
    ] {
        let mut fn_texts = Vec::new();
        let mut saw_regular_list = false;
        for blk in &work.tree[0].blocks {
            match blk {
                Block::Paragraph { content, .. } => {
                    for inl in content {
                        if let Inline::Footnote(inner) = inl {
                            let mut s = String::new();
                            for c in inner {
                                c.plain_text(&mut s);
                            }
                            fn_texts.push(s);
                        }
                    }
                }
                Block::List { items, .. }
                    if items.iter().any(|it| {
                        it.iter().any(|i| {
                            matches!(i, Inline::Text(t) if t.contains("Regular list item outside footnotes."))
                        })
                    }) =>
                {
                    saw_regular_list = true;
                }
                _ => {}
            }
        }
        assert_eq!(fn_texts, vec!["Captured note."], "F14 ({label})");
        assert!(
            saw_regular_list,
            "F14 ({label}): list item after </section> must remain normal body content"
        );
    }
}

#[test]
fn notes_container_with_an_unclosed_child_ends_at_its_own_end_tag() {
    let blocks = import_chapter_blocks(
        r##"<p>Body<a epub:type="noteref" href="#n1">1</a>.</p><section epub:type="footnotes"><aside id="n1" epub:type="footnote"><p>Note text</aside><div>open child</div></section><p>After</p>"##,
    );
    // The note keeps only its own text. The open child after it stays in the chapter.
    assert_eq!(
        block_texts(&blocks),
        ["Body [Note text].", "open child", "After"]
    );
}

#[test]
fn note_reference_left_open_hides_only_its_label() {
    // `</p>` closes the reference: the label ends at the note nested in it, and the text after
    // the note stays prose in the same paragraph, which the note leaves whole.
    let closed_by_parent = import_chapter_blocks(
        r##"<p>Body<a epub:type="noteref" href="#n1">1<aside id="n1" epub:type="footnote">Note</aside> after</p>"##,
    );
    assert_eq!(block_texts(&closed_by_parent), ["Body [Note] after"]);

    // A reference still open at the end of the document holds the rest of it, all prose.
    let open_at_end = import_document_blocks(
        r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><aside id="n1" epub:type="footnote">Note</aside><p>Body<a epub:type="noteref" href="#n1">1 and the rest"##,
    );
    assert_eq!(block_texts(&open_at_end), ["Body [Note]1 and the rest"]);
}

#[test]
fn deepest_document_citing_a_note_file_imports_on_a_one_mebibyte_stack() {
    // The browser worker runs the importer on a 1 MiB WASM stack. Lowering recurses once per
    // nesting level, so the deepest document, citing a note file nested as deep, must fit.
    // With `<html>`, `<body>`, and the two elements inside, the reference and the note's
    // paragraph sit at `MAX_NESTING_DEPTH`.
    let depth = quire_core::policy::MAX_NESTING_DEPTH - 4;
    let nest = |inner: &str| {
        format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head><body>{}{inner}{}</body></html>"#,
            "<div>".repeat(depth),
            "</div>".repeat(depth)
        )
    };
    let chapter = nest(r#"<p>Deep<a epub:type="noteref" href="notes.xhtml#n1">1</a></p>"#);
    let notes = nest(r#"<aside epub:type="footnote" id="n1"><p>Far note</p></aside>"#);
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Deep</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="n" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="n"/></spine></package>"#;
    let epub = build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/ch1.xhtml", chapter.as_bytes()),
        ("OEBPS/notes.xhtml", notes.as_bytes()),
    ]);
    let work = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || EpubImporter.import(&epub))
        .unwrap()
        .join()
        .expect("import overflowed a 1 MiB stack")
        .unwrap();
    fn has_note(inlines: &[Inline]) -> bool {
        inlines.iter().any(|i| match i {
            Inline::Footnote(note) => {
                let mut text = String::new();
                note.iter().for_each(|n| n.plain_text(&mut text));
                text.contains("Far note")
            }
            Inline::Emphasis(c) | Inline::Strong(c) => has_note(c),
            _ => false,
        })
    }
    let cited = work.tree.iter().flat_map(|n| &n.blocks).any(|b| match b {
        Block::Paragraph { content, .. } => has_note(content),
        _ => false,
    });
    assert!(
        cited,
        "the deep reference must carry its note: {:?}",
        work.tree
    );
}

#[test]
fn a_ruby_the_note_never_closes_ends_with_the_note() {
    // `</p>` and `</aside>` close the ruby, so the note is indexed and the text after it is
    // body prose again.
    let body = r##"<p>Body<a epub:type="noteref" href="#n1">1</a>.</p><aside epub:type="footnote" id="n1"><p><ruby>漢<rt>kan</rt></p></aside><p>After.</p>"##;
    let blocks = import_chapter_blocks(body);
    let texts = block_texts(&blocks);
    assert_eq!(
        texts.last().map(String::as_str),
        Some("After."),
        "{blocks:?}"
    );
    let note = blocks.iter().find_map(|b| match b {
        Block::Paragraph { content, .. } => content.iter().find_map(|i| match i {
            Inline::Footnote(note) => Some(note.clone()),
            _ => None,
        }),
        _ => None,
    });
    assert_eq!(
        note,
        Some(vec![Inline::Ruby {
            base: "漢".into(),
            annotation: "kan".into()
        }])
    );
}

#[test]
fn content_that_never_reaches_the_flow_leaves_the_paragraph_around_it_whole() {
    // A note definition that a reference takes out of the flow, and a hidden block, sit inside
    // a paragraph that goes on after them with its own alignment.
    let blocks = import_chapter_blocks(
        r##"<p style="text-align:center">See the note<a epub:type="noteref" href="#n1">1</a> here <aside epub:type="footnote" id="n1"><p>Note.</p></aside> and the sentence goes on.</p>"##,
    );
    assert_eq!(
        block_texts(&blocks),
        ["See the note [Note.] here and the sentence goes on."]
    );
    assert!(
        matches!(
            &blocks[0],
            Block::Paragraph {
                align: Some(TextAlign::Center),
                ..
            }
        ),
        "{blocks:?}"
    );
    let blocks =
        import_chapter_blocks(r#"<p>Before <div style="display:none">p. 12</div> after.</p>"#);
    assert_eq!(block_texts(&blocks), ["Before after."]);

    // A block inside a note definition stays in the note, so the note keeps its tail.
    let note_with_quote = r##"<p>x<a epub:type="noteref" href="#f">1</a></p><p epub:type="footnote" id="f">A<blockquote>B</blockquote>C</p><p>end</p>"##;
    assert_eq!(
        block_texts(&import_chapter_blocks(note_with_quote)),
        ["x [A B C]", "end"]
    );

    // With no reference, the definition reads in place, and its blocks end the paragraphs
    // around them as any block does.
    let blocks = import_chapter_blocks(
        r##"<p style="text-align:center">See here <aside epub:type="footnote" id="n1"><p>Note.</p></aside> and on.</p>"##,
    );
    assert_eq!(block_texts(&blocks), ["See here", "Note.", "and on."]);
    let blocks = import_chapter_blocks(
        r##"<p>x</p><p epub:type="footnote" id="f">A<blockquote>B</blockquote>C</p>"##,
    );
    assert_eq!(block_texts(&blocks), ["x", "A", "B", "C"]);
}

#[test]
fn epub_type_endnote_li_nested_notes_reopened_attrs_and_recovery_warnings() {
    use quire_core::model::{Block, TextAlign};

    // 1. `<section epub:type="endnotes"><ol type="1"><li id>` and `<ol type="1" epub:type="endnotes">`
    //    turn plain `<li id>` entries into inline footnotes and drop the consumed container.
    let endnotes_body = concat!(
        r##"<p>Alpha<a epub:type="noteref" href="#en1">1</a> and beta<a epub:type="noteref" href="#en2">2</a>.</p>"##,
        r#"<section epub:type="endnotes"><ol type="1"><li id="en1"><p>First endnote.</p></li></ol></section>"#,
        r#"<ol type="1" epub:type="endnotes"><li id="en2"><p>Second endnote.</p></li></ol>"#,
    );
    let blocks = import_chapter_blocks(endnotes_body);
    assert_eq!(
        block_texts(&blocks),
        vec!["Alpha [First endnote.] and beta [Second endnote.]."],
        "plain <li id> inside epub:type=endnotes must inline and drop container: {blocks:?}"
    );

    // 2. Nested note definitions inside an outer consumed note do not leak into body prose.
    let nested_body = concat!(
        r##"<p>Lead<a epub:type="noteref" href="#fn1">1</a>.</p>"##,
        r#"<section epub:type="footnotes"><aside id="fn1" epub:type="footnote"><p>Outer note.</p><aside id="fn2" epub:type="footnote"><p>Inner note.</p></aside></aside></section>"#,
        r#"<p>Tail.</p>"#,
    );
    let nested_blocks = import_chapter_blocks(nested_body);
    assert_eq!(nested_blocks.len(), 2, "{nested_blocks:?}");
    assert!(nested_blocks[0].plain_text().contains("Outer note."));
    assert_eq!(nested_blocks[1].plain_text(), "Tail.");

    // 3. Reopened formatting copies inherit `dir`, complex-CSS ancestor classes, and archive link
    //    targets (lightbox thumbnail upgrade), and emit a recovery notice.
    let make_png = |w: u32, h: u32| -> Vec<u8> {
        let img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> =
            image::ImageBuffer::from_pixel(w, h, image::Rgb([100, 120, 140]));
        let mut cur = Cursor::new(Vec::new());
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        cur.into_inner()
    };
    let thumb_png = make_png(16, 16);
    let full_png = make_png(200, 200);
    let opf = br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Reopen</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="lb" href="plate.wrap-0.html.xhtml" media-type="application/xhtml+xml"/>
    <item id="th" href="thumb.png" media-type="image/png"/>
    <item id="full" href="full.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="lb"/></spine>
</package>"#;
    let c1 = concat!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">"#,
        r#"<head><title>Reopen</title><style>.box p { text-align: right; }</style></head><body>"#,
        r#"<div><em dir="rtl">a</div><div>x<p style="text-align: end">rtl-via-reopen</p></div>"#,
        r#"<div><em class="box">b</div><div>y<p>css-via-reopen</p></div>"#,
        r#"<p><a href="plate.wrap-0.html.xhtml">open</p><p><img src="thumb.png" alt="Thumb"/></p>"#,
        r#"<aside id="eof-note" epub:type="footnote"><p>Unclosed note at EOF"#
    );
    let lb = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Wrapper</title></head><body><img class="x-ebookmaker-wrapper" src="full.png" alt="Full"/><p><a href="c1.xhtml">back</a></p></body></html>"#;
    let work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/c1.xhtml", c1.as_bytes()),
            ("OEBPS/plate.wrap-0.html.xhtml", lb),
            ("OEBPS/thumb.png", &thumb_png),
            ("OEBPS/full.png", &full_png),
        ]))
        .expect("import reopened attrs epub");
    let ch_blocks = &work.tree[0].blocks;
    let rtl_para = ch_blocks
        .iter()
        .find(|b| b.plain_text() == "rtl-via-reopen")
        .expect("rtl-via-reopen paragraph");
    assert!(
        matches!(
            rtl_para,
            Block::Paragraph {
                align: Some(TextAlign::Left),
                ..
            }
        ),
        "reopened <em dir=rtl> must pass RTL dir to inner end-aligned paragraph (resolving end -> Left): {rtl_para:?}"
    );
    let css_para = ch_blocks
        .iter()
        .find(|b| b.plain_text() == "css-via-reopen")
        .expect("css-via-reopen paragraph");
    assert!(
        matches!(
            css_para,
            Block::Paragraph {
                align: Some(TextAlign::Right),
                ..
            }
        ),
        "reopened <em class=box> must match complex descendant CSS rules: {css_para:?}"
    );
    let upgraded_img = ch_blocks
        .iter()
        .find_map(|b| match b {
            Block::Image { asset_id, .. } => Some(asset_id.0.as_str()),
            _ => None,
        })
        .expect("image from reopened link");
    assert_eq!(
        upgraded_img, "OEBPS/full.png",
        "reopened <a> copy must retain its archive link target for lightbox upgrade"
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("reopened across")),
        "reopened formatting recovery must emit a warning: {:?}",
        work.import_warnings
    );
    assert!(
        work.import_warnings
            .iter()
            .any(|w| w.contains("unclosed note definition")),
        "unclosed EOF note definition must emit a warning: {:?}",
        work.import_warnings
    );
}
