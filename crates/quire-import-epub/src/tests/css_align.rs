use super::*;

#[test]
fn epub_importer_preserves_semantic_alignment_and_suppresses_dominant_body_boilerplate() {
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Aligned Book</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="styles.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/styles.css", opts).unwrap();
        zw.write_all(
            br#"
                body { text-align: left; }
                p { text-align: left; }
                .calibre1 { text-align: left; }
                .centered { text-align: center; }
                p.attr { text-align: right; }
                .just { text-align: justify; }
                .verse { text-align: left; }
                @media print { .centered { text-align: right; } }
                "#,
        )
        .unwrap();

        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title><style>.head-end { text-align: end; }</style></head><body>
                <h2 class="centered">Part One</h2>
                <center>To my dear reader</center>
                <blockquote>
                  <p><i>All happy families are alike.</i></p>
                  <p class="attr">-- Tolstoy</p>
                </blockquote>
                <p class="calibre1">Body paragraph one.</p>
                <p class="calibre1">Body paragraph two.</p>
                <p class="calibre1">Body paragraph three.</p>
                <p class="calibre1">Body paragraph four.</p>
                <p class="calibre1">Body paragraph five.</p>
                <p class="calibre1">Body paragraph six.</p>
                <p class="calibre1">Body paragraph seven.</p>
                <p class="calibre1">Body paragraph eight.</p>
                <p class="calibre1">Body paragraph nine.</p>
                <p class="calibre1">Body paragraph ten.</p>
                <p class="verse">Flush left verse line.</p>
                <p style="text-align: left">Explicit flush left.</p>
                <p class="just">Justified maps to inherit.</p>
                <p class="head-end">Dateline at end edge.</p>
                </body></html>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter.import(&buf.into_inner()).expect("import ok");
    let ch = &work.tree[0];
    let by_text = |needle: &str| {
        ch.blocks
            .iter()
            .find(|b| b.plain_text().contains(needle))
            .unwrap_or_else(|| panic!("missing block containing {needle:?}"))
    };

    assert_eq!(by_text("Part One").align(), Some(TextAlign::Center));
    assert_eq!(
        by_text("To my dear reader").align(),
        Some(TextAlign::Center)
    );

    // Blockquote preserves nested right-aligned attribution while leaving epigraph inherit.
    let Block::BlockQuote(qblocks) = by_text("All happy families") else {
        panic!("expected blockquote");
    };
    assert_eq!(qblocks.len(), 2);
    assert_eq!(qblocks[0].align(), None);
    assert_eq!(qblocks[1].align(), Some(TextAlign::Right));

    // Dominant .calibre1 (>50% of paragraphs, start-edge Left) is suppressed to None.
    assert_eq!(by_text("Body paragraph one.").align(), None);
    assert_eq!(by_text("Body paragraph ten.").align(), None);

    // Minority .verse class, explicit inline style, and CSS end/justify behave accurately.
    assert_eq!(
        by_text("Flush left verse line.").align(),
        Some(TextAlign::Left)
    );
    assert_eq!(
        by_text("Explicit flush left.").align(),
        Some(TextAlign::Left)
    );
    assert_eq!(by_text("Justified maps to inherit.").align(), None);
    assert_eq!(
        by_text("Dateline at end edge.").align(),
        Some(TextAlign::Right)
    );
}

#[test]
fn epub_importer_resolves_rtl_end_alignment_and_suppresses_rtl_body_boilerplate() {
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>RTL Aligned</dc:title><dc:language>ar</dc:language></metadata><manifest><item id="css" href="styles.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="rtl"><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/styles.css", opts).unwrap();
        zw.write_all(
            br#"
                .rtlbody { text-align: right; }
                .sig { text-align: end; }
                "#,
        )
        .unwrap();

        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
                r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" xml:lang="ar"><head><title>الفصل</title></head><body>
                <p class="rtlbody">فقرة أولى.</p>
                <p class="rtlbody">فقرة ثانية.</p>
                <p class="rtlbody">فقرة ثالثة.</p>
                <p class="rtlbody">فقرة رابعة.</p>
                <p class="sig">التوقيع</p>
                </body></html>"#
                    .as_bytes(),
            )
            .unwrap();
        zw.finish().unwrap();
    }

    let work = EpubImporter.import(&buf.into_inner()).expect("import ok");
    let ch = &work.tree[0];
    assert_eq!(ch.blocks[0].align(), None);
    assert_eq!(ch.blocks[3].align(), None);
    // In RTL, text-align: end resolves to Left (opposite edge).
    assert_eq!(ch.blocks[4].align(), Some(TextAlign::Left));
}

#[test]
fn epub_importer_handles_css_quoted_braces_inherit_important_unclosed_p_entities_and_rtl_edges() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let build_zip = |files: &[(&str, &str)]| -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                    br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
                )
                .unwrap();
            for &(name, content) in files {
                zw.start_file(name, opts).unwrap();
                zw.write_all(content.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    // Case 1: CSS quoted "{", uppercase !IMPORTANT, text-align: inherit, unclosed <p>, bare <center>&ldquo;...
    let bytes1 = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>CSS Edge</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/s.css",
            r#".q::before { content: "{"; }
.after-brace { text-align: center; }
.imp { text-align: right!IMPORTANT; }"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p class="after-brace">After brace</p>
                <p class="imp">Important right</p>
                <div style="text-align: center"><p style="text-align: inherit">Inherited center</p></div>
                <p style="text-align: right">Unclosed aligned
                <p>Next closed para</p>
                <h2>Next heading</h2>
                <center>&ldquo;Quoted center&rdquo;</center>
                </body></html>"#,
        ),
    ]);
    let w1 = EpubImporter.import(&bytes1).expect("import 1 ok");
    let b1 = &w1.tree[0].blocks;
    assert_eq!(b1[0].align(), Some(TextAlign::Center));
    assert_eq!(b1[1].align(), Some(TextAlign::Right));
    assert_eq!(b1[2].align(), Some(TextAlign::Center));
    assert_eq!(b1[3].align(), Some(TextAlign::Right));
    assert_eq!(b1[4].align(), None, "unclosed <p> must not leak alignment");
    assert_eq!(
        b1[5].align(),
        None,
        "unclosed <p> must not leak into heading"
    );
    assert_eq!(b1[6].align(), Some(TextAlign::Center));
    assert_eq!(b1[6].plain_text(), "“Quoted center”");

    // Case 2: Minority dir="rtl" appendix inside a 4-chapter English EPUB keeps book LTR.
    let bytes2 = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Mixed</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="c3.xhtml" media-type="application/xhtml+xml"/><item id="c4" href="c4.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/><itemref idref="c4"/></spine></package>"#,
        ),
        ("OEBPS/s.css", ".body { text-align: left; }"),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p class="body">One.</p><p class="body">Two.</p></body></html>"#,
        ),
        (
            "OEBPS/c2.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 2</title></head><body><p class="body">Three.</p><p class="body">Four.</p></body></html>"#,
        ),
        (
            "OEBPS/c3.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 3</title></head><body><p class="body">Five.</p></body></html>"#,
        ),
        (
            "OEBPS/c4.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="ar"><head><title>Appendix</title></head><body><p>ملحق.</p></body></html>"#,
        ),
    ]);
    let w2 = EpubImporter.import(&bytes2).expect("import 2 ok");
    assert_ne!(
        w2.source_writing_mode,
        Some(SourceWritingMode::HorizontalRtl)
    );
    assert_eq!(
        w2.tree[0].blocks[0].align(),
        None,
        "dominant left class suppressed in LTR book"
    );

    // Case 3: RTL declared ONLY via <html lang="ar"> (no OPF language, no dir="rtl").
    let bytes3 = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Arabic HTML Lang Only</dc:title></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/s.css",
            ".rtlbody { text-align: right; } .rtlend { text-align: end; }",
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" lang="ar"><head><title>الفصل</title></head><body>
                <p class="rtlbody">أولى.</p>
                <p class="rtlbody">ثانية.</p>
                <p class="rtlbody">ثالثة.</p>
                <p class="rtlbody">رابعة.</p>
                <p class="rtlend">النهاية.</p>
                </body></html>"#,
        ),
    ]);
    let w3 = EpubImporter.import(&bytes3).expect("import 3 ok");
    assert_eq!(
        w3.source_writing_mode,
        Some(SourceWritingMode::HorizontalRtl)
    );
    assert_eq!(
        w3.tree[0].blocks[0].align(),
        None,
        "dominant right class suppressed in lang=ar book"
    );
    assert_eq!(
        w3.tree[0].blocks[4].align(),
        Some(TextAlign::Left),
        "end resolves to Left in lang=ar book"
    );
}

#[test]
fn epub_importer_suppresses_inline_and_html_align_boilerplate_and_honors_tiebreak_dir_important_case()
 {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let build_zip = |files: &[(&str, &str)]| -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                    br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
                )
                .unwrap();
            for &(name, content) in files {
                zw.start_file(name, opts).unwrap();
                zw.write_all(content.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    // Case 1: Dominant inline `style="text-align:left"` and HTML `align="left"` boilerplate are
    // suppressed (>50%, >=4 paragraphs), while minority overrides, `!important`, and case-sensitive classes hold.
    let bytes_inline = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Inline Boilerplate</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/s.css",
            r#".imp { text-align: center !important; }
.imp { text-align: right; }
.Upper { text-align: center; }"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p style="text-align:left">Boilerplate 1</p>
                <p style="text-align:left">Boilerplate 2</p>
                <p style="text-align:left">Boilerplate 3</p>
                <p style="text-align:left">Boilerplate 4</p>
                <p style="text-align:left">Boilerplate 5</p>
                <p style="text-align:left">Boilerplate 6</p>
                <p style="text-align:right">Explicit right</p>
                <p class="imp">Important wins</p>
                <p style="text-align: center !important; text-align: right">Inline important wins</p>
                <p class="Upper">Matches Upper</p>
                <p class="upper">Does not match Upper</p>
                </body></html>"#,
        ),
    ]);
    let w_inline = EpubImporter
        .import(&bytes_inline)
        .expect("import inline ok");
    let b_in = &w_inline.tree[0].blocks;
    assert_eq!(b_in[0].align(), None, "dominant inline left suppressed");
    assert_eq!(b_in[5].align(), None, "dominant inline left suppressed");
    assert_eq!(b_in[6].align(), Some(TextAlign::Right));
    assert_eq!(b_in[7].align(), Some(TextAlign::Center));
    assert_eq!(b_in[8].align(), Some(TextAlign::Center));
    assert_eq!(b_in[9].align(), Some(TextAlign::Center));
    assert_eq!(
        b_in[10].align(),
        None,
        "CSS class selectors must stay case-sensitive"
    );

    let bytes_attr = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Attr Boilerplate</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p align="left">Attr 1</p>
                <p align="left">Attr 2</p>
                <p align="left">Attr 3</p>
                <p align="left">Attr 4</p>
                <p align="center">Attr center</p>
                </body></html>"#,
        ),
    ]);
    let w_attr = EpubImporter.import(&bytes_attr).expect("import attr ok");
    assert_eq!(w_attr.tree[0].blocks[0].align(), None);
    assert_eq!(w_attr.tree[0].blocks[3].align(), None);
    assert_eq!(w_attr.tree[0].blocks[4].align(), Some(TextAlign::Center));

    // Case 2: 50/50 bilingual tie (1 EN + 1 HE) stays LTR and keeps OPF `en`.
    let bytes_tie = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Bilingual Tie</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" lang="en"><head><title>English</title></head><body><p>Hello world.</p></body></html>"#,
        ),
        (
            "OEBPS/c2.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="he"><head><title>Hebrew</title></head><body><p>שלום עולם.</p></body></html>"#,
        ),
    ]);
    let w_tie = EpubImporter.import(&bytes_tie).expect("import tie ok");
    assert_ne!(
        w_tie.source_writing_mode,
        Some(SourceWritingMode::HorizontalRtl),
        "50/50 EN/HE tie must stay LTR"
    );
    assert_eq!(w_tie.effective_language(), Some("en"));

    // Case 3: Element-level `dir="ltr"` inside an RTL book resolves `text-align: end` to Right.
    let bytes_dir = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Element Dir</dc:title><dc:language>he</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="rtl"><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="he"><head><title>פרק</title></head><body>
                <p style="text-align:end">סוף עברי</p>
                <p dir="ltr" style="text-align:end">LTR end</p>
                </body></html>"#,
        ),
    ]);
    let w_dir = EpubImporter.import(&bytes_dir).expect("import dir ok");
    assert_eq!(w_dir.tree[0].blocks[0].align(), Some(TextAlign::Left));
    assert_eq!(w_dir.tree[0].blocks[1].align(), Some(TextAlign::Right));

    // Case 4: CSS cascade edges: sheet `!important` beats normal inline style, class beats HTML
    // `align` attribute, `! important` with whitespace is recognized, and unclosed `<p dir="rtl">`
    // does not corrupt `text-align: end` on the following paragraph.
    let bytes_cascade = build_zip(&[
        (
            "OEBPS/content.opf",
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Cascade Edges</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        ),
        (
            "OEBPS/s.css",
            r#".imp { text-align: center ! important; }
.cls { text-align: center; }"#,
        ),
        (
            "OEBPS/c1.xhtml",
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p class="imp" style="text-align: right">Sheet important beats inline</p>
                <p class="imp" style="text-align: right ! important">Inline important beats sheet</p>
                <p class="cls" align="right">Class beats align attr</p>
                <p dir="rtl">Unclosed RTL paragraph
                <p style="text-align: end">Following LTR end paragraph</p>
                </body></html>"#,
        ),
    ]);
    let w_cas = EpubImporter
        .import(&bytes_cascade)
        .expect("import cascade ok");
    let b_cas = &w_cas.tree[0].blocks;
    assert_eq!(b_cas[0].align(), Some(TextAlign::Center));
    assert_eq!(b_cas[1].align(), Some(TextAlign::Right));
    assert_eq!(b_cas[2].align(), Some(TextAlign::Center));
    assert_eq!(b_cas[4].align(), Some(TextAlign::Right));
}

/// Imports `body_html` as the only chapter of a book and returns the blocks of that chapter.

#[test]
fn css_descendant_child_and_multiclass_alignment_selectors_respect_specificity_and_boilerplate() {
    let css = r#"
        div p { text-align: left; }
        .book p { text-align: left; }
        .poem p { text-align: center; }
        .left { text-align: left; }
        div.epigraph > p { text-align: right; }
        .poem .stanza p { text-align: center; }
        p.a.b { text-align: right; }
        .poem p.override { text-align: right; }
        .imp p { text-align: center !important; }
    "#;
    let body = r#"<div class="book">
        <p>Body 1</p><p>Body 2</p><p>Body 3</p><p>Body 4</p><p>Body 5</p><p>Body 6</p>
        <div class="poem">
            <p>Poem line</p>
            <p class="left">Poem beats .left by specificity</p>
            <p class="override">Poem override</p>
            <div class="stanza"><p>Nested stanza</p></div>
        </div>
        <div class="epigraph">
            <p>Direct child epigraph</p>
            <div><p>Grandchild does not match child combinator</p></div>
        </div>
        <p class="a b">Multi-class right</p>
        <p class="a">Single class stays body</p>
        <div class="imp"><p style="text-align: left">Sheet important wins</p></div>
    </div>"#;
    let ch1 = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title><style>{css}</style></head><body>{body}</body></html>"#
    );
    let mut buf = Cursor::new(Vec::new());
    {
        use std::io::Write;
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Descendant CSS</dc:title><dc:language>en</dc:language></metadata>
  <manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
        let files: &[(&str, &[u8])] = &[
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
        ];
        for (name, content) in files {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("import succeeds");
    let ch = work.chapter_nodes()[0];
    let align_of = |needle: &str| {
        ch.blocks
            .iter()
            .find(|b| b.plain_text().contains(needle))
            .unwrap_or_else(|| panic!("missing block containing {needle:?}"))
            .align()
    };

    // Dominant `.book p { text-align: left }` (>50% of paragraphs) is stripped as body boilerplate.
    assert_eq!(align_of("Body 1"), None);
    // `.poem p` matches descendants and outranks `.left` ((1,1) > (1,0)).
    assert_eq!(align_of("Poem line"), Some(TextAlign::Center));
    assert_eq!(align_of("Poem beats .left"), Some(TextAlign::Center));
    // `.poem p.override` ((2,1)) outranks `.poem p` ((1,1)).
    assert_eq!(align_of("Poem override"), Some(TextAlign::Right));
    assert_eq!(align_of("Nested stanza"), Some(TextAlign::Center));
    // Child combinator `div.epigraph > p` matches direct child only, not grandchild.
    assert_eq!(align_of("Direct child epigraph"), Some(TextAlign::Right));
    assert_eq!(align_of("Grandchild does not match"), None);
    // Multi-class `p.a.b` requires both classes.
    assert_eq!(align_of("Multi-class right"), Some(TextAlign::Right));
    assert_eq!(align_of("Single class stays body"), None);
    // `!important` on descendant selector beats non-important inline style.
    assert_eq!(align_of("Sheet important wins"), Some(TextAlign::Center));
}

fn align_of(blocks: &[Block], text: &str) -> Option<TextAlign> {
    blocks
        .iter()
        .find(|b| b.plain_text() == text)
        .unwrap_or_else(|| panic!("missing block {text:?} in {blocks:?}"))
        .align()
}

#[test]
fn style_media_escaped_selectors_and_direction_precedence_resolve_like_a_reader() {
    // 1. `<style media>`: only an unconditional `all` or `screen` sheet applies. `print` and
    //    conditional queries are skipped.
    let media = import_styled_chapter(
        "",
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Media</title>
        <style media="print">.m-print { text-align: right; }</style>
        <style media="screen">.m-screen { text-align: right; }</style>
        <style media="ALL">.m-all { text-align: center; }</style>
        <style media="screen and (min-width: 600px)">.m-wide { text-align: center; }</style>
        <style media="print, screen">.m-list { text-align: center; }</style>
        </head><body>
        <p class="m-print">Print only</p>
        <p class="m-screen">Screen</p>
        <p class="m-all">All</p>
        <p class="m-wide">Wide screens</p>
        <p class="m-list">Print or screen</p>
        </body></html>"#,
    );
    let blocks = &media.tree[0].blocks;
    assert_eq!(align_of(blocks, "Print only"), None);
    assert_eq!(align_of(blocks, "Screen"), Some(TextAlign::Right));
    assert_eq!(align_of(blocks, "All"), Some(TextAlign::Center));
    assert_eq!(align_of(blocks, "Wide screens"), None);
    assert_eq!(align_of(blocks, "Print or screen"), Some(TextAlign::Center));

    // 2. Escaped selector syntax names the class the reader would match: `\.`, a hex escape with
    //    its terminating space, an escaped comma inside a selector list, and an escaped `:`.
    let escaped = import_styled_chapter(
        r".a\.b { text-align: center; }
          .\31 st { text-align: right; }
          p.x\,y, .z { text-align: center; }
          .q\:r > p { text-align: right; }
          .broken\",
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Escapes</title></head><body>
        <p class="a.b">Dotted class</p>
        <p class="a">Plain a</p>
        <p class="1st">Digit class</p>
        <p class="x,y">Comma class</p>
        <p class="z">After the comma</p>
        <div class="q:r"><p>Colon parent</p></div>
        </body></html>"#,
    );
    let blocks = &escaped.tree[0].blocks;
    assert_eq!(align_of(blocks, "Dotted class"), Some(TextAlign::Center));
    assert_eq!(align_of(blocks, "Plain a"), None, "`.a\\.b` is not `.a.b`");
    assert_eq!(align_of(blocks, "Digit class"), Some(TextAlign::Right));
    assert_eq!(align_of(blocks, "Comma class"), Some(TextAlign::Center));
    assert_eq!(align_of(blocks, "After the comma"), Some(TextAlign::Center));
    assert_eq!(align_of(blocks, "Colon parent"), Some(TextAlign::Right));

    // 3. Inline `direction` outranks the `dir` attribute on the same element, and descendants
    //    inherit the winner.
    let dirs = import_chapter_blocks(
        r#"<p dir="rtl" style="direction: ltr; text-align: end">Style wins</p>
        <div dir="ltr" style="direction: rtl"><p style="text-align: end">Inherits style</p></div>
        <p dir="rtl" style="text-align: end">Attribute alone</p>
        <p style="direction: rtl; direction: ltr !important; direction: rtl; text-align: end">Important wins</p>"#,
    );
    assert_eq!(align_of(&dirs, "Style wins"), Some(TextAlign::Right));
    assert_eq!(align_of(&dirs, "Inherits style"), Some(TextAlign::Left));
    assert_eq!(align_of(&dirs, "Attribute alone"), Some(TextAlign::Left));
    assert_eq!(align_of(&dirs, "Important wins"), Some(TextAlign::Right));

    // 4. An unclosed `<p dir="rtl">` ends with its container: the direction does not leak and
    //    the text after the container is a paragraph of its own.
    let unclosed = import_chapter_blocks(
        r#"<div><p dir="rtl" style="text-align: end">Rtl end</div>Bare tail<p style="text-align: end">Ltr end</p>"#,
    );
    assert_eq!(
        block_texts(&unclosed),
        vec!["Rtl end", "Bare tail", "Ltr end"]
    );
    assert_eq!(unclosed[0].align(), Some(TextAlign::Left));
    assert_eq!(unclosed[1].align(), None);
    assert_eq!(unclosed[2].align(), Some(TextAlign::Right));

    // 5. A late `<head>` inside `<body>` is ignored: its `<title>` and `<style>` are neither
    //    prose nor rules, and an unclosed one cannot swallow the rest of the chapter.
    let late_head = import_chapter_blocks(
        r#"<p>Before</p><head><title>Late Title</title><style>.late { text-align: center; }</style></head><p class="late">After</p>"#,
    );
    assert_eq!(block_texts(&late_head), vec!["Before", "After"]);
    assert_eq!(late_head[1].align(), None);
    let unclosed_head = import_chapter_blocks("<p>Before</p><head><p>After unclosed head</p>");
    assert_eq!(
        block_texts(&unclosed_head),
        vec!["Before", "After unclosed head"]
    );
}

/// An element hides only when `none` is the `display` that wins in its `style`, as a reader drops a
/// declaration that is not valid and keeps the one before it.
#[test]
fn an_inline_display_hides_an_element_only_when_none_wins() {
    for (style, is_hidden) in [
        ("display:none", true),
        ("DISPLAY : NONE ;", true),
        ("display:/**/none", true),
        ("display:none/* until the next edition */", true),
        ("display:none !important", true),
        ("display:none ! important", true),
        ("display:none!/**/IMPORTANT", true),
        ("display:block; display:none", true),
        ("display:none!important; display:block", true),
        ("display:none; display:nonsense", true),
        ("display:none; display:block!bogus", true),
        ("display:none; display:block bogus", true),
        ("display:none; display:flow-root table", true),
        ("display:none; display:", true),
        ("display:none; visibility:visible", true),
        ("display:/**/none; display:block", false),
        ("display:none; display:block!important", false),
        ("display:none; display:inline", false),
        ("display:none; display:table-cell", false),
        ("display:none; display:block flow-root", false),
        ("display:none; display:inline flow list-item", false),
        ("display:none; display:inherit", false),
        ("display:none; display:revert", false),
        ("display:none; display:var(--shown)", false),
        ("display:none; display:VAR( --shown, block )", false),
        ("display:none; display:block var(--shown)", false),
        ("display:none; display:myvar(bogus)", true),
        ("display:none; display:-var(bogus)", true),
        ("display:none; display:\"var(--shown)\"", true),
        ("display:none; display:évar(bogus)", true),
        ("display:block!important; display:none", false),
        ("display:none!bogus", false),
        ("display:none!important bogus", false),
        ("display:none!", false),
        ("display:none bogus", false),
        ("display:no/**/ne", false),
        ("display:\"none\"", false),
        ("content:'display:none'", false),
        ("", false),
    ] {
        let style = style.replace('"', "&quot;");
        let blocks = import_chapter_blocks(&format!(
            r#"<p>Before.</p><p style="{style}">Visible</p><p>After.</p>"#
        ));
        let expected = if is_hidden {
            vec!["Before.", "After."]
        } else {
            vec!["Before.", "Visible", "After."]
        };
        assert_eq!(block_texts(&blocks), expected, "{style}");
    }
}

/// The words of a `display` value say how the element stands in the text around it: a block parts
/// the words beside it, an inline box does not, and a box without an outer kind is what its inner
/// one makes it. Any other value changes nothing.
#[test]
fn the_words_of_a_display_value_part_the_text_or_not() {
    for (value, is_block) in [
        ("block", true),
        ("list-item", true),
        ("block flow", true),
        ("block flow-root", true),
        ("flow-root block", true),
        ("block flex", true),
        ("block ruby", true),
        ("block flow list-item", true),
        ("list-item flow", true),
        ("flow-root list-item", true),
        ("inline", false),
        ("inline flow", false),
        ("inline flow-root", false),
        ("inline grid", false),
        ("table inline", false),
        ("inline list-item", false),
        ("inline flow list-item", false),
        ("run-in", false),
        ("run-in flow", false),
        ("ruby", false),
        ("block block", false),
        ("block inline", false),
        ("flex list-item", false),
        ("block bogus", false),
    ] {
        let expected = if is_block {
            "one two three"
        } else {
            "onetwothree"
        };
        let css = format!(".box {{ display: {value}; }}");
        for (css, attr) in [
            ("", format!(r#"style="display: {value}""#)),
            (css.as_str(), r#"class="box""#.to_string()),
        ] {
            let html = format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Box</title></head><body><p>one<span {attr}>two</span>three</p></body></html>"#
            );
            let work = import_styled_chapter(css, &html);
            assert_eq!(
                block_texts(&work.tree[0].blocks),
                [expected],
                "{attr} {css}"
            );
        }
    }
}

/// `white-space` names how spaces collapse and how lines wrap in one word or in two, in any order.
/// Both spellings of a value read alike, and one with a word too many leaves the value before it.
#[test]
fn both_spellings_of_white_space_read_alike() {
    let read = |value: &str| {
        import_chapter_blocks(&format!(
            "<p style=\"white-space: {value}\">one  two\nthree</p>"
        ))
    };
    let (normal, pre, pre_wrap, pre_line) = (
        read("normal"),
        read("pre"),
        read("pre-wrap"),
        read("pre-line"),
    );
    for (i, a) in [&normal, &pre, &pre_wrap, &pre_line]
        .into_iter()
        .enumerate()
    {
        for b in [&normal, &pre, &pre_wrap, &pre_line]
            .into_iter()
            .skip(i + 1)
        {
            assert_ne!(a, b);
        }
    }
    for (values, expected) in [
        (
            &[
                "nowrap",
                "wrap",
                "collapse",
                "collapse wrap",
                "nowrap collapse",
                "collapse balance",
                "pretty",
            ][..],
            &normal,
        ),
        (&["preserve nowrap", "nowrap preserve"], &pre),
        (
            &[
                "preserve",
                "preserve wrap",
                "wrap preserve",
                "PRESERVE STABLE",
                "break-spaces",
                "break-spaces nowrap",
                "preserve/**/wrap",
            ],
            &pre_wrap,
        ),
        (
            &[
                "preserve-breaks",
                "preserve-breaks nowrap",
                "wrap preserve-breaks",
            ],
            &pre_line,
        ),
    ] {
        for value in values {
            assert_eq!(&read(value), expected, "{value}");
            let important = format!("{value} !important; white-space: normal");
            assert_eq!(&read(&important), expected, "{important}");
        }
    }
    // Spaces stay, and a newline is one of them.
    for value in ["preserve-spaces", "nowrap preserve-spaces"] {
        assert_eq!(
            block_texts(&read(value)),
            ["one\u{a0} two three"],
            "{value}"
        );
    }
    for wrong in [
        "bogus",
        "normal wrap",
        "pre nowrap",
        "pre-wrap preserve",
        "wrap nowrap",
        "preserve collapse",
        "preserve wrap bogus",
        "preserve inherit",
        "preserve wrap!bogus",
        "",
    ] {
        assert_eq!(
            read(&format!("pre-line; white-space: {wrong}")),
            pre_line,
            "{wrong}"
        );
    }
}

/// A declaration with a priority other than `!important`, or with words after its value, sets
/// nothing, whatever its property.
#[test]
fn a_declaration_that_is_not_valid_leaves_the_one_before_it() {
    use quire_core::model::OrderedListStyle;

    for wrong in ["center!bogus", "center bogus", "center!important bogus"] {
        let blocks = import_chapter_blocks(&format!(
            r#"<p>One.</p><p style="text-align:right; text-align:{wrong}">Aligned.</p><p>Two.</p>"#
        ));
        assert_eq!(
            align_of(&blocks, "Aligned."),
            Some(TextAlign::Right),
            "{wrong}"
        );
    }
    for (style, expected) in [
        ("list-style-type:lower-roman", OrderedListStyle::LowerRoman),
        (
            "list-style-type:decimal; list-style-type:lower-roman",
            OrderedListStyle::LowerRoman,
        ),
        (
            "list-style-type:upper-alpha!important; list-style-type:lower-roman",
            OrderedListStyle::UpperAlpha,
        ),
        (
            "list-style-type:upper-alpha; list-style-type:lower-roman!bogus",
            OrderedListStyle::UpperAlpha,
        ),
    ] {
        let blocks = import_chapter_blocks(&format!(r#"<ol style="{style}"><li>One</li></ol>"#));
        let items = vec![vec![Inline::Text("One".into())]];
        assert_eq!(
            blocks,
            [Block::ordered_list(items, None, Some(expected))],
            "{style}"
        );
    }
}

#[test]
fn css_alignment_rule_caps_warn_once_per_book_with_a_typed_detail() {
    use quire_core::diagnostics::WarningDetail;

    let over_cap = |prefix: &str| {
        (0..css::MAX_COMPLEX_CSS_RULES + 8)
            .map(|i| format!(".{prefix}{i} p {{ text-align: center; }}\n"))
            .collect::<String>()
    };
    let chapter = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Caps</title><style>{}</style></head><body><p>Body</p></body></html>"#,
        over_cap("local")
    );
    let work = import_styled_chapter(&over_cap("sheet"), &chapter);
    let details: Vec<WarningDetail> = work
        .structured_import_warnings
        .into_iter()
        .filter_map(|w| w.detail)
        .filter(|d| !matches!(d, WarningDetail::ImportStructureSummary { .. }))
        .collect();
    assert_eq!(
        details,
        vec![WarningDetail::EpubCssRuleLimitReached {
            path: "OEBPS/styles.css".into()
        }],
        "single book-level summary warning when manifest and local styles both hit the cap: {:?}",
        work.import_warnings
    );

    // A chapter `<style>` alone hitting the cap names that chapter once.
    let local_only = import_styled_chapter("", &chapter);
    let local_details: Vec<WarningDetail> = local_only
        .structured_import_warnings
        .into_iter()
        .filter_map(|w| w.detail)
        .filter(|d| !matches!(d, WarningDetail::ImportStructureSummary { .. }))
        .collect();
    assert_eq!(
        local_details,
        vec![WarningDetail::EpubCssRuleLimitReached {
            path: "OEBPS/ch1.xhtml".into()
        }],
        "{:?}",
        local_only.import_warnings
    );

    // One over-cap stylesheet followed by 300 single-rule sheets emits exactly one summary
    // warning instead of 301 per-sheet warnings bypassing MAX_IMPORT_WARNINGS.
    let mut manifest = String::from(
        r#"<item id="a0" href="a000.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#,
    );
    let mut owned_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(302);
    owned_entries.push(("OEBPS/a000.css".into(), over_cap("a").into_bytes()));
    for i in 1..=300 {
        manifest.push_str(&format!(
            r#"<item id="s{i}" href="s{i:03}.css" media-type="text/css"/>"#
        ));
        owned_entries.push((
            format!("OEBPS/s{i:03}.css"),
            format!(".extra{i} p {{ text-align: left; }}").into_bytes(),
        ));
    }
    let opf = format!(
        r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Sheets</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine><itemref idref="c1"/></spine></package>"#
    );
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("OEBPS/content.opf", opf.as_bytes()),
        (
            "OEBPS/ch1.xhtml",
            br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Sheets</title></head><body><p>Body</p></body></html>"#,
        ),
    ];
    for (p, b) in &owned_entries {
        entries.push((p.as_str(), b.as_slice()));
    }
    let sheets = EpubImporter
        .import(&build_epub(&entries))
        .expect("multi-sheet import");
    let capped: Vec<WarningDetail> = sheets
        .structured_import_warnings
        .into_iter()
        .filter_map(|w| w.detail)
        .filter(|d| !matches!(d, WarningDetail::ImportStructureSummary { .. }))
        .collect();
    assert_eq!(
        capped,
        vec![WarningDetail::EpubCssRuleLimitReached {
            path: "OEBPS/a000.css".into()
        }],
        "{:?}",
        sheets.import_warnings
    );

    // A stylesheet exactly at the cap applies every rule and stays silent.
    let at_cap: String = (0..css::MAX_COMPLEX_CSS_RULES)
        .map(|i| format!(".c{i} p {{ text-align: center; }}\n"))
        .collect();
    let quiet = import_styled_chapter(
        &at_cap,
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Caps</title></head><body><div class="c0"><p>First</p></div><div class="c1023"><p>Last</p></div></body></html>"#,
    );
    assert!(
        warnings_besides_summary(&quiet).is_empty(),
        "{:?}",
        quiet.import_warnings
    );
    assert_eq!(
        align_of(&quiet.tree[0].blocks, "First"),
        Some(TextAlign::Center)
    );
    assert_eq!(
        align_of(&quiet.tree[0].blocks, "Last"),
        Some(TextAlign::Center)
    );
}

#[test]
fn unclosed_caption_and_bodyless_unclosed_head_do_not_leak_or_swallow() {
    // An unclosed `<caption>` closed implicitly by `<tr>` pops its alignment and direction
    // frames so following paragraphs outside the table stay unaligned.
    let cap_blocks = import_chapter_blocks(
        r#"<table><caption style="text-align:center">Cap<tr><td>a</td></tr></table><p>after</p><p>after2</p>"#,
    );
    assert_eq!(cap_blocks.len(), 4, "{cap_blocks:?}");
    assert_eq!(cap_blocks[0].plain_text(), "Cap");
    assert_eq!(cap_blocks[0].align(), Some(TextAlign::Center));
    assert!(matches!(&cap_blocks[1], Block::Table { .. }));
    assert_eq!(cap_blocks[2].plain_text(), "after");
    assert_eq!(cap_blocks[2].align(), None);
    assert_eq!(cap_blocks[3].plain_text(), "after2");
    assert_eq!(cap_blocks[3].align(), None);

    // An unclosed `<head>` with no `<body>` tag still recovers body blocks and empty
    // body-content elements (`<hr/>`).
    let no_body = import_document_blocks("<html><head><title>T</title><p>para</p></html>");
    assert_eq!(block_texts(&no_body), vec!["para"]);
    let no_body_hr =
        import_document_blocks("<html><head><title>T</title><hr/><p>after hr</p></html>");
    assert_eq!(no_body_hr.len(), 2, "{no_body_hr:?}");
    assert!(matches!(&no_body_hr[0], Block::SceneBreak));
    assert_eq!(no_body_hr[1].plain_text(), "after hr");

    // `<script>` and `<noscript>` inside `<head>` do not trigger implicit head close when
    // they contain body-like markup such as `<p>` or `<img/>`.
    use base64::Engine as _;
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let script_head = import_styled_chapter(
        "",
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><script>document.write("<p>hello</p>");</script><title>Real Title</title><style>.c{text-align:center}</style></head><body><p class="c">one</p></body></html>"#,
    );
    assert_eq!(script_head.tree.len(), 1);
    assert_eq!(script_head.tree[0].title, "Real Title");
    assert_eq!(block_texts(&script_head.tree[0].blocks), vec!["one"]);
    assert_eq!(
        align_of(&script_head.tree[0].blocks, "one"),
        Some(TextAlign::Center)
    );
    let noscript_head = import_document_blocks(&format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><noscript><img src="data:image/png;base64,{png}" alt="px"/></noscript><title>Real Title</title></head><body><p>one</p></body></html>"#
    ));
    assert_eq!(block_texts(&noscript_head), vec!["one"]);
}

#[test]
fn opener_blockquote_keeps_start_edge_stripping_after_duplicate_heading_removal() {
    // The duplicate `<h1>` sits after the epigraph, so removing it must drop the heading's own
    // alignment origin and leave the epigraph paired with its `.body` origin.
    let body: String = (1..=6)
        .map(|i| format!(r#"<p class="body">Body paragraph {i}.</p>"#))
        .collect();
    let chapter = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title></head><body>
        <blockquote><p class="body">Epigraph line.</p></blockquote>
        <h1>Chapter One</h1>{body}</body></html>"#
    );
    let work = import_styled_chapter(".body { text-align: left; }", &chapter);
    let blocks = &work.tree[0].blocks;
    assert_eq!(work.tree[0].title, "Chapter One");
    assert!(
        !blocks.iter().any(|b| matches!(b, Block::Heading { .. })),
        "duplicate heading removed: {blocks:?}"
    );
    let Block::BlockQuote(epigraph) = &blocks[0] else {
        panic!("expected opener blockquote, got {blocks:?}");
    };
    assert_eq!(
        epigraph[0].align(),
        None,
        "dominant `.body` stripped in the epigraph"
    );
    assert_eq!(align_of(blocks, "Body paragraph 1."), None);
    assert_eq!(align_of(blocks, "Body paragraph 6."), None);
}

/// No import says it flattened a `<pre>`: each one keeps its lines, as a preformatted block or
/// as line breaks of the run it joins.
fn assert_no_flattened_summary(work: &Work, ctx: &str) {
    use quire_core::diagnostics::WarningDetail;
    assert!(
        !work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportPreformattedBlocksFlattened { .. })
        )),
        "{ctx}"
    );
}

/// The lines of every preformatted block, at the top level or in a blockquote, in order.
fn preformatted_lines(blocks: &[Block]) -> Vec<Vec<String>> {
    blocks
        .iter()
        .flat_map(|b| match b {
            Block::BlockQuote(inner) => preformatted_lines(inner),
            Block::Preformatted { content, .. } => vec![quire_core::model::plain_lines(content)],
            _ => Vec::new(),
        })
        .collect()
}

/// The lines a `<pre>` holding `text` shows: newlines normalized, tabs expanded to the tab stops,
/// trailing whitespace and whitespace-only lines emptied, blank lines at either edge dropped.
fn expected_pre_lines(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| {
            quire_core::model::expand_tabs(l)
                .trim_end_matches(' ')
                .to_string()
        })
        .collect();
    let Some(first) = lines.iter().position(|l| !l.is_empty()) else {
        return Vec::new();
    };
    let last = lines.iter().rposition(|l| !l.is_empty()).unwrap();
    lines[first..=last].to_vec()
}

/// The lines of a run of inlines: its plain text split at each line break.
fn run_lines(inlines: &[Inline]) -> Vec<String> {
    let mut lines = vec![String::new()];
    for inline in inlines {
        match inline {
            Inline::LineBreak => lines.push(String::new()),
            other => other.plain_text(lines.last_mut().unwrap()),
        }
    }
    lines
}

/// Text under a preserving `white-space`, from any source that sets it, keeps every line it
/// holds. In prose a blank line (empty or whitespace-only) ends a paragraph and a newline breaks
/// the line; a cell or list item keeps each line as a line; a `<pre>` in the flow becomes exactly
/// one preformatted block whose lines are the source lines, blank ones included. Newlines at the
/// edges of an element add nothing; no word is lost or glued to a neighbour. Where the mode keeps
/// spaces, every line keeps its indentation, the first line too: as no-break spaces in prose, as
/// ordinary spaces in preformatted text.
#[test]
fn preserved_white_space_keeps_every_line_from_every_source() {
    const CSS: &str = ".keep { white-space: pre-line; } p.wrap { white-space: break-spaces; } \
        section { white-space: pre-wrap; } .loose { white-space: normal; }";
    let shapes: [&[&[&str]]; 3] = [
        &[&["A."], &["B."], &["C."]],
        &[&["one", "two"], &["three"]],
        &[&["solo line"]],
    ];
    // How a prose source wraps the text, and whether its mode keeps spaces.
    let prose_sources: [(&str, bool); 6] = [
        (r#"<p style="white-space: pre-wrap">{}</p>"#, true),
        (r#"<p class="keep">{}</p>"#, false),
        (r#"<p class="wrap">{}</p>"#, true),
        (r#"<section>{}</section>"#, true),
        (
            r#"<div style="white-space: pre-line"><span>{}</span></div>"#,
            false,
        ),
        (r#"<div class="keep"><p><em>{}</em></p></div>"#, false),
    ];
    // A `<pre>` in the flow, and whether it sits in a blockquote.
    let pre_sources: [(&str, bool); 2] = [
        ("<pre>{}</pre>", false),
        ("<blockquote><pre>{}</pre></blockquote>", true),
    ];
    let run_sources: [(&str, bool); 9] = [
        ("<ul><li><pre>{}</pre></li></ul>", true),
        (
            "<table><tr><td>lead<pre>{}</pre>tail</td></tr></table>",
            true,
        ),
        ("<table><tr><td><pre>{}</pre></td></tr></table>", true),
        (
            r#"<ul><li style="white-space: pre-line">{}</li></ul>"#,
            false,
        ),
        (
            r#"<ul><li style="white-space: pre-wrap">{}</li></ul>"#,
            true,
        ),
        (
            r#"<table><tr><td style="white-space: pre-wrap">{}</td></tr></table>"#,
            true,
        ),
        (
            r#"<table><tr><td style="white-space: pre-line">{}</td></tr></table>"#,
            false,
        ),
        (
            r#"<table><caption style="white-space: pre-wrap">{}</caption><tr><td>x</td></tr></table>"#,
            true,
        ),
        (
            r#"<table><caption style="white-space: pre-line">{}</caption><tr><td>x</td></tr></table>"#,
            false,
        ),
    ];
    // The lines of the first cell, list item, or caption of a run source.
    let run_of = |source: &str, blocks: &[Block]| -> Vec<Inline> {
        match blocks {
            [Block::Table { rows, .. }] => rows[0][0].clone(),
            [Block::Paragraph { content, .. }, Block::Table { .. }]
                if source.contains("<caption") =>
            {
                content.clone()
            }
            [Block::List { items, .. }] => items[0].clone(),
            other => panic!("{source}: {other:?}"),
        }
    };
    let chapter = |inner: String| {
        format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>W</title></head><body><h1>W</h1>{inner}</body></html>"#
        )
    };
    // The one preformatted block a pre source gives, checked for where it lands.
    let pre_block_lines = |source: &str, quoted: bool, work: &Work| -> Vec<String> {
        let blocks: Vec<Block> = work.tree.iter().flat_map(|n| n.blocks.clone()).collect();
        match (quoted, blocks.as_slice()) {
            (false, [Block::Preformatted { .. }]) => {}
            (true, [Block::BlockQuote(inner)])
                if matches!(inner.as_slice(), [Block::Preformatted { .. }]) => {}
            _ => panic!("{source}: expected one preformatted block, got {blocks:?}"),
        }
        assert_no_flattened_summary(work, source);
        preformatted_lines(&blocks).remove(0)
    };
    let blank_lines = ["\n\n", "\n \t\n", "\n\n\n"];
    let edges = ["", "\n", "\n\n"];
    for shape in shapes {
        let expected_paras: Vec<Vec<String>> = shape
            .iter()
            .map(|p| p.iter().map(|l| l.to_string()).collect())
            .collect();
        let all_lines: Vec<String> = expected_paras.iter().flatten().cloned().collect();
        for blank in blank_lines {
            for edge in edges {
                let body = shape
                    .iter()
                    .map(|p| p.join("\n"))
                    .collect::<Vec<_>>()
                    .join(blank);
                let text = format!("{edge}{body}{edge}");
                for (source, _) in prose_sources {
                    let work = import_styled_chapter(CSS, &chapter(source.replace("{}", &text)));
                    let paras: Vec<Vec<String>> = work
                        .tree
                        .iter()
                        .flat_map(|n| &n.blocks)
                        .map(|b| match b {
                            Block::Paragraph { content, .. } => run_lines(content),
                            other => panic!("{source}: {other:?}"),
                        })
                        .collect();
                    assert_eq!(paras, expected_paras, "{source} with {text:?}");
                }
                for (source, quoted) in pre_sources {
                    let work = import_styled_chapter(CSS, &chapter(source.replace("{}", &text)));
                    assert_eq!(
                        pre_block_lines(source, quoted, &work),
                        expected_pre_lines(&text),
                        "{source} with {text:?}"
                    );
                }
                for (source, _) in run_sources {
                    let work = import_styled_chapter(CSS, &chapter(source.replace("{}", &text)));
                    assert_no_flattened_summary(&work, source);
                    let blocks: Vec<Block> = work.tree.into_iter().flat_map(|n| n.blocks).collect();
                    let run = run_of(source, &blocks);
                    let mut expected = all_lines.clone();
                    if source.contains("lead") {
                        expected.insert(0, "lead".into());
                        expected.push("tail".into());
                    }
                    assert_eq!(run_lines(&run), expected, "{source} with {text:?}");
                }
            }
        }
    }

    // Indentation opens the first line of every paragraph, as it opens the lines after it.
    let indented = "  first\n    second\n\n  third";
    let indent = |keeps: bool, n: usize, word: &str| {
        let pad = if keeps {
            "\u{a0}".repeat(n)
        } else {
            String::new()
        };
        format!("{pad}{word}")
    };
    for (source, keeps) in prose_sources {
        let work = import_styled_chapter(CSS, &chapter(source.replace("{}", indented)));
        let lines: Vec<Vec<String>> = work
            .tree
            .iter()
            .flat_map(|n| &n.blocks)
            .map(|b| match b {
                Block::Paragraph { content, .. } => run_lines(content),
                other => panic!("{source}: {other:?}"),
            })
            .collect();
        assert_eq!(
            lines,
            [
                vec![indent(keeps, 2, "first"), indent(keeps, 4, "second")],
                vec![indent(keeps, 2, "third")],
            ],
            "{source}"
        );
    }
    for (source, quoted) in pre_sources {
        let work = import_styled_chapter(CSS, &chapter(source.replace("{}", indented)));
        assert_eq!(
            pre_block_lines(source, quoted, &work),
            ["  first", "    second", "", "  third"],
            "{source}"
        );
    }
    for (source, keeps) in run_sources {
        let work = import_styled_chapter(CSS, &chapter(source.replace("{}", indented)));
        assert_no_flattened_summary(&work, source);
        let blocks: Vec<Block> = work.tree.iter().flat_map(|n| n.blocks.clone()).collect();
        let mut expected = vec![
            indent(keeps, 2, "first"),
            indent(keeps, 4, "second"),
            indent(keeps, 2, "third"),
        ];
        if source.contains("lead") {
            expected.insert(0, "lead".into());
            expected.push("tail".into());
        }
        assert_eq!(run_lines(&run_of(source, &blocks)), expected, "{source}");
    }

    // Adjacent `<pre>` blocks stay apart.
    let work = import_styled_chapter(
        CSS,
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>W</title></head><body><pre>one
two</pre><pre>A2
B2</pre></body></html>"#,
    );
    let blocks: Vec<Block> = work.tree.iter().flat_map(|n| n.blocks.clone()).collect();
    assert_eq!(
        preformatted_lines(&blocks),
        vec![vec!["one", "two"], vec!["A2", "B2"]],
        "{blocks:?}"
    );
    assert_eq!(blocks.len(), 2, "{blocks:?}");

    // A collapsing rule inside a preserving element collapses again; `pre` keeps indentation
    // as spaces, while `pre-line` drops it.
    let work = import_styled_chapter(
        CSS,
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>W</title></head><body><section><p class="loose">x
y

z</p></section><pre>def f():
    return 1</pre><p class="keep">a
    b</p></body></html>"#,
    );
    let blocks: Vec<Block> = work.tree.iter().flat_map(|n| n.blocks.clone()).collect();
    let lines: Vec<Vec<String>> = blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph { content, .. } | Block::Preformatted { content, .. } => {
                run_lines(content)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            vec!["x y z".to_string()],
            vec!["def f():".into(), "    return 1".into()],
            vec!["a".into(), "b".into()],
        ]
    );
    assert!(
        matches!(blocks[1], Block::Preformatted { .. }),
        "{blocks:?}"
    );
}

/// Every `<pre>` in the flow becomes exactly one preformatted block, in source order, whose lines
/// are the source lines after the HTML newline and tab rules: indentation and inner space runs
/// kept as ordinary spaces, blank lines kept, long identifiers whole. Emphasis inside stays, and a
/// `language-x` class names the language. Adjacent `<pre>` blocks stay separate.
#[test]
fn every_flow_pre_becomes_one_preformatted_block_with_its_source_lines() {
    use quire_core::testkit::run_seeded;
    let fragments = [
        "public class Customer implements Serializable {",
        "private final String id;",
        "throws RemoteException, CustomerNotFoundException",
        "def run(self):",
        "return  a  <  b && c > d",
        "result = someVeryLongIdentifierNameThatKeepsGoingWithoutAnyBreakOpportunityAtAll()",
        "x\t= 1",
        "# comment",
        "}",
    ];
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    run_seeded("epub_flow_pre_lines", 120, |_seed, rng| {
        let pre_count = 1 + rng.range(3);
        let mut body = String::from("<p>Before.</p>");
        let mut expected: Vec<(Vec<String>, Option<String>, bool)> = Vec::new();
        for _ in 0..pre_count {
            let line_count = 1 + rng.range(8);
            let mut raw = Vec::new();
            let mut markup = Vec::new();
            let mut emphasized = false;
            for _ in 0..line_count {
                match rng.range(6) {
                    0 => {
                        raw.push(String::new());
                        markup.push(String::new());
                    }
                    1 => {
                        raw.push("  \t ".into());
                        markup.push("  \t ".into());
                    }
                    _ => {
                        let indent = if rng.bool_pct(30) {
                            "\t".repeat(1 + rng.range(2))
                        } else {
                            " ".repeat(rng.range(9))
                        };
                        let frag = fragments[rng.range(fragments.len())];
                        // A tab after an element reaches the stop of its column on the whole
                        // line, not one counted from the element's end.
                        let tail = if rng.bool_pct(40) { "\t// note" } else { "" };
                        let line = format!("{indent}{frag}{tail}");
                        if rng.bool_pct(20) && !frag.contains('\t') {
                            emphasized = true;
                            markup.push(format!("{indent}<em>{}</em>{tail}", escape(frag)));
                        } else {
                            markup.push(escape(&line));
                        }
                        raw.push(line);
                    }
                }
            }
            let newline = if rng.bool_pct(25) { "\r\n" } else { "\n" };
            let lead = if rng.bool_pct(50) { "\n" } else { "" };
            let trail = ["", "\n", "\n\n"][rng.range(3)];
            let text = format!("{lead}{}{trail}", markup.join(newline));
            let lines = expected_pre_lines(&raw.join("\n"));
            let language = rng.bool_pct(40).then(|| "java".to_string());
            let open = match (&language, rng.bool_pct(50)) {
                (Some(_), true) => r#"<pre class="code language-java">"#.to_string(),
                (Some(_), false) => r#"<pre><code class="language-java">"#.to_string(),
                (None, _) => "<pre>".to_string(),
            };
            let close = if open.ends_with("<code class=\"language-java\">") {
                "</code></pre>"
            } else {
                "</pre>"
            };
            body.push_str(&format!("{open}{text}{close}"));
            if !lines.is_empty() {
                expected.push((lines, language, emphasized));
            }
        }
        body.push_str("<p>After.</p>");
        let source = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>W</title></head><body><h1>W</h1>{body}</body></html>"#
        );
        let work = import_styled_chapter("", &source);
        assert_no_flattened_summary(&work, &source);
        let blocks: Vec<Block> = work.tree.iter().flat_map(|n| n.blocks.clone()).collect();
        let pres: Vec<(Vec<String>, Option<String>, bool)> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Preformatted { content, language } => Some((
                    quire_core::model::plain_lines(content),
                    language.clone(),
                    content.iter().any(|i| matches!(i, Inline::Emphasis(_))),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(pres, expected, "{source}");
        for block in &blocks {
            if let Block::Preformatted { content, .. } = block {
                assert!(
                    !matches!(content.first(), Some(Inline::LineBreak)),
                    "{source}"
                );
                assert!(
                    !matches!(content.last(), Some(Inline::LineBreak)),
                    "{source}"
                );
                let text = block.plain_text();
                assert!(!text.contains('\u{a0}') && !text.contains('\t'), "{source}");
            }
        }
        assert_eq!(
            block_texts(&blocks)
                .iter()
                .filter(|t| t.as_str() == "Before." || t.as_str() == "After.")
                .count(),
            2,
            "{source}"
        );
    });
}

#[test]
fn css_white_space_pre_on_non_pre_blocks_emits_preformatted_and_matches_markdown_trailing_spaces() {
    use quire_core::importer::{Importer, MarkdownImporter};

    let css = ".code { white-space: pre; } .wrap { white-space: pre-wrap; }";
    let html = concat!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Code</title></head><body>"#,
        "<div style=\"white-space: pre\">let x = 1;  \n  let y = 2;\t</div>",
        "<p class=\"code\">alpha  \n  beta </p>",
        "<p class=\"wrap\">prose line 1\nprose line 2</p>",
        "<pre>  indent  \n\ttabbed   \nplain</pre>",
        "</body></html>"
    );
    let work = import_styled_chapter(css, html);
    let blocks = &work.tree[0].blocks;
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    match &blocks[0] {
        Block::Preformatted { content, .. } => {
            assert_eq!(
                quire_core::model::plain_lines(content),
                vec!["let x = 1;  ", "  let y = 2;    "]
            );
        }
        other => panic!("div with white-space: pre must emit Block::Preformatted, got {other:?}"),
    }
    match &blocks[1] {
        Block::Preformatted { content, .. } => {
            assert_eq!(
                quire_core::model::plain_lines(content),
                vec!["alpha  ", "  beta "]
            );
        }
        other => panic!("p with white-space: pre must emit Block::Preformatted, got {other:?}"),
    }
    assert!(
        matches!(&blocks[2], Block::Paragraph { .. }),
        "white-space: pre-wrap stays Block::Paragraph, got {:?}",
        blocks[2]
    );

    // Cross-importer parity: EPUB `<pre>` and Markdown fenced code keep identical leading/trailing
    // spaces and tab expansion.
    let epub_lines = match &blocks[3] {
        Block::Preformatted { content, .. } => quire_core::model::plain_lines(content),
        other => panic!("expected Preformatted for <pre>, got {other:?}"),
    };
    let md = "# Code\n\n```\n  indent  \n\ttabbed   \nplain\n```\n";
    let md_work = MarkdownImporter
        .import(md.as_bytes())
        .expect("import markdown code parity");
    let md_lines = match &md_work.tree[0].blocks[0] {
        Block::Preformatted { content, .. } => quire_core::model::plain_lines(content),
        other => panic!("expected Preformatted from markdown, got {other:?}"),
    };
    assert_eq!(epub_lines, md_lines);
}
