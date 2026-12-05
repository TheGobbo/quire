use super::*;
use crate::opf::parse_ncx;
use crate::zip_io::resolve_path;
use base64::Engine as _;
use quire_core::importer::postprocess::is_text_scene_break;
use quire_core::model::Inline;

#[test]
fn resolves_parent_relative_paths_like_lotm_cover() {
    assert_eq!(
        resolve_path("OEBPS", "../OEBPS/cover-image.jpg"),
        "OEBPS/cover-image.jpg"
    );
    assert_eq!(resolve_path("", "OEBPS/page-0.html"), "OEBPS/page-0.html");
}

#[test]
fn entity_spaces_preserved_in_opf_and_ncx_titles() {
    let opf = r#"<package><metadata>
            <dc:title>Bookbinders &amp; Librarians</dc:title>
        </metadata></package>"#;
    let mut warnings = budget::ImportWarningLog::new();
    let parsed = parse_opf(opf, "OEBPS", &mut warnings).unwrap();
    assert_eq!(parsed.metadata.title, "Bookbinders & Librarians");

    let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text>Chapter 27: Siblings&#39; Dinner</text></navLabel><content src="ch27.xhtml"/></navPoint>
            <navPoint><navLabel><text>1 + 1 &gt; 2</text></navLabel><content src="ch28.xhtml"/></navPoint>
            <navPoint><navLabel><text>The Mysterious &#34;Philosopher&#34;</text></navLabel><content src="ch29.xhtml"/></navPoint>
        </navMap></ncx>"#;
    let mut budget = budget::ImportContentBudget::new();
    let toc = parse_ncx(ncx, "OEBPS", &mut budget).unwrap();
    assert_eq!(toc[0].label, "Chapter 27: Siblings' Dinner");
    assert_eq!(toc[1].label, "1 + 1 > 2");
    assert_eq!(toc[2].label, "The Mysterious \"Philosopher\"");
}

#[test]
fn scene_breaks_and_heading_dedup_recognized() {
    assert!(is_text_scene_break("* * *"));
    assert!(is_text_scene_break("~~~"));
    assert!(is_text_scene_break("⁂"));
    assert!(is_text_scene_break("*"));
    assert!(is_text_scene_break("❦"));
    assert!(!is_text_scene_break("Hello * world"));

    let blocks = vec![
        Block::paragraph(vec![Inline::Text("Chapter 224: Title".into())]),
        Block::paragraph(vec![Inline::Text("Story begins.".into())]),
    ];
    let deduped = strip_duplicate_leading_heading(blocks, "Chapter 224: Title");
    assert_eq!(deduped.len(), 1);
}

#[test]
fn epub_importer_parses_tables_lists_footnotes_wrappers_and_continuations() {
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Craft &amp; Lore</dc:title><dc:creator>Binder</dc:creator></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="cov" href="wrap0000.xhtml" media-type="application/xhtml+xml"/><item id="front" href="front.xhtml" media-type="application/xhtml+xml"/><item id="p1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="p2" href="ch2.xhtml" media-type="application/xhtml+xml"/><item id="pl" href="plate.xhtml" media-type="application/xhtml+xml"/><item id="lb" href="plate1.wrap-0.html.xhtml" media-type="application/xhtml+xml"/><item id="img1" href="img.svg" media-type="image/svg+xml"/></manifest><spine toc="ncx"><itemref idref="cov"/><itemref idref="front"/><itemref idref="p1"/><itemref idref="p2"/><itemref idref="pl"/><itemref idref="lb"/></spine></package>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/toc.ncx", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><ncx><navMap><navPoint><navLabel><text>Chapter 1: Binder&#39;s Craft</text></navLabel><content src="ch1.xhtml"/></navPoint><navPoint><navLabel><text>Chapter 2: Continuation Split</text></navLabel><content src="ch2.xhtml#sec2"/></navPoint></navMap></ncx>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/wrap0000.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>"Cover"</title></head><body class="x-ebookmaker-coverpage"><img src="img.svg" alt="Cover Art"/></body></html>"#,
            )
            .unwrap();

        // Gutenberg header block must be split from the Half Title that follows it.
        zw.start_file("OEBPS/front.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Front</title></head><body><header class="pg-boilerplate pgheader" id="pg-header"><p>The Project Gutenberg eBook of Craft</p></header><p>THE ARTISTIC CRAFTS SERIES</p></body></html>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
                r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ignored</title></head><body><p>Chapter 1: Binder's Craft</p><p>Opening <em><strong>bold-italic</strong></em> with H<sub>2</sub>O and note<a epub:type="noteref" href="#fn1">1</a>.</p><ol><li>First fold</li><li>Second stitch</li></ol><ul><li>Linen thread</li></ul><p>⁂</p><table><tr><th>Item</th><th>Qty</th></tr><tr><td>Thread</td><td>2</td></tr></table><aside id="fn1" epub:type="footnote"><p>See <em>Workshop Manual</em>.</p></aside><aside id="fn2" epub:type="footnote"><p>Unreferenced addendum kept safely.</p></aside></body></html>"##
                    .as_bytes(),
            )
            .unwrap();

        // Continuation chunk before `#sec2` must append to Chapter 1 rather than create a duplicate chapter.
        zw.start_file("OEBPS/ch2.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head><body><p>Trailing paragraph of chapter one.</p><h2 id="sec2">Chapter 2: Continuation Split</h2><p>Fresh second chapter body.</p></body></html>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/plate.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>THE FULL PROJECT GUTENBERG LICENSE</title></head><body><img src="img.svg" alt="Frontispiece Plate"/></body></html>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/plate1.wrap-0.html.xhtml", opts)
            .unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>THE FULL PROJECT GUTENBERG LICENSE</title></head><body><img class="x-ebookmaker-wrapper" src="img.svg" alt=""/><p><a title="back" href="ch1.xhtml">back</a></p></body></html>"#,
            )
            .unwrap();

        zw.start_file("OEBPS/img.svg", opts).unwrap();
        zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
            .unwrap();

        zw.finish().unwrap();
    }

    let work = EpubImporter
        .import(&buf.into_inner())
        .expect("synthetic epub import");
    assert_eq!(work.metadata.title, "Craft & Lore");

    // Cover wrapper keeps "Cover" title and FrontMatter kind.
    let cover = &work.tree[0];
    assert_eq!(cover.title, "Cover");
    assert_eq!(cover.kind, NodeKind::FrontMatter);

    // PG boilerplate header split into its own node, leaving Half Title preserved separately.
    assert!(
        work.tree
            .iter()
            .any(|n| n.title.contains("Project Gutenberg")),
        "expected isolated PG header node"
    );
    let half_title = work
        .tree
        .iter()
        .find(|n| n.title == "Half Title")
        .expect("Half Title following pg-header must be preserved");
    assert!(
        half_title
            .blocks
            .iter()
            .any(|b| b.plain_text().contains("ARTISTIC CRAFTS"))
    );

    let ch1 = work
        .tree
        .iter()
        .find(|n| n.title == "Chapter 1: Binder's Craft")
        .expect("Chapter 1 present");
    // Verify bold-italic, subscript, EPUB3 inline footnote, ordered/unordered lists,
    // asterism scene break, table, unreferenced footnote fallback, AND appended continuation paragraph!
    let first_para = match &ch1.blocks[0] {
        Block::Paragraph {
            content: inlines, ..
        } => inlines,
        other => panic!("expected first block to be Paragraph, got {other:?}"),
    };
    assert!(
        first_para.iter().any(|i| matches!(
            i,
            Inline::Strong(inner) if matches!(inner.as_slice(), [Inline::Emphasis(_)])
        )),
        "expected nested Strong(Emphasis) bold-italic, got {first_para:?}"
    );
    assert!(
        first_para
            .iter()
            .any(|i| matches!(i, Inline::Subscript(s) if s == "2")),
        "expected Subscript('2'), got {first_para:?}"
    );
    assert!(
        first_para.iter().any(|i| matches!(i, Inline::Footnote(_))),
        "expected EPUB3 Inline::Footnote from noteref+aside, got {first_para:?}"
    );
    assert!(
        ch1.blocks
            .iter()
            .any(|b| matches!(b, Block::List { ordered: true, items } if items.len() == 2))
    );
    assert!(
        ch1.blocks
            .iter()
            .any(|b| matches!(b, Block::List { ordered: false, items } if items.len() == 1))
    );
    assert!(ch1.blocks.iter().any(|b| matches!(b, Block::SceneBreak)));
    assert!(ch1.blocks.iter().any(
        |b| matches!(b, Block::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)
    ));
    assert!(
        ch1.blocks
            .iter()
            .any(|b| b.plain_text().contains("Unreferenced addendum kept safely")),
        "unreferenced footnote aside must not be dropped"
    );
    assert!(
        ch1.blocks
            .iter()
            .any(|b| b.plain_text().contains("Trailing paragraph of chapter one")),
        "continuation chunk before #sec2 must append onto Chapter 1"
    );

    let ch2_count = work
        .tree
        .iter()
        .filter(|n| n.title == "Chapter 2: Continuation Split")
        .count();
    assert_eq!(ch2_count, 1, "Chapter 2 must appear exactly once");

    // Image-only plate keeps alt title; click-to-zoom lightbox strips "back" & gets Image Wrapper title.
    let plate = work
        .tree
        .iter()
        .find(|n| n.title == "Frontispiece Plate")
        .expect("illustrated plate preserved");
    assert!(!plate.title.contains("GUTENBERG"));

    let lightbox = work
        .tree
        .iter()
        .find(|n| n.title.starts_with("Image Wrapper:"))
        .expect("lightbox wrapper titled cleanly");
    assert_eq!(lightbox.kind, NodeKind::BackMatter);
    assert!(
        !lightbox
            .blocks
            .iter()
            .any(|b| b.plain_text().trim().eq_ignore_ascii_case("back")),
        "trivial 'back' link must be stripped from lightbox wrapper"
    );
}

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
fn duplicate_heading_variants_half_title_cleanup_and_single_file_h2_splitting() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // 1. Punctuation-normalized and 2-part split leading headings are cleanly deduplicated.
    let blocks_punct = vec![
        Block::heading(1, vec![Inline::Text("CHAPTER 1. THE BEGINNING".into())]),
        Block::heading(2, vec![Inline::Text("Chapter 1 — The Beginning".into())]),
        Block::paragraph(vec![Inline::Text("Actual opening paragraph.".into())]),
    ];
    let deduped_punct = strip_duplicate_leading_heading(blocks_punct, "Chapter 1: The Beginning");
    assert_eq!(deduped_punct.len(), 1);
    assert_eq!(deduped_punct[0].plain_text(), "Actual opening paragraph.");

    let blocks_two_part = vec![
        Block::heading(1, vec![Inline::Text("Chapter I.".into())]),
        Block::heading(2, vec![Inline::Text("Down the Rabbit-Hole".into())]),
        Block::paragraph(vec![Inline::Text(
            "Alice was beginning to get tired.".into(),
        )]),
    ];
    let deduped_two_part =
        strip_duplicate_leading_heading(blocks_two_part, "Chapter I: Down the Rabbit-Hole");
    assert_eq!(deduped_two_part.len(), 1);
    assert_eq!(
        deduped_two_part[0].plain_text(),
        "Alice was beginning to get tired."
    );

    // 2. Single-file EPUB without TOC fragments splits cleanly on `<h2>` headings,
    //    and `#pg-header`-only files never create an empty phantom "Half Title" node.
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Single-File Codex</dc:title></metadata><manifest><item id="pg" href="pg_only.xhtml" media-type="application/xhtml+xml"/><item id="book" href="book.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="pg"/><itemref idref="book"/></spine></package>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/pg_only.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>PG</title></head><body><section id="pg-header"><p>The Project Gutenberg eBook</p></section></body></html>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/book.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Single-File Codex</title></head><body><h1>Single-File Codex</h1><p>By Anon</p><h2>Chapter I: Arrival</h2><p>First chapter prose here.</p><h2>Chapter II: Departure</h2><p>Second chapter prose here.</p><h2>Appendix</h2><p>Back matter notes.</p></body></html>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let work = EpubImporter.import(&buf.into_inner()).unwrap();
    assert!(
        !work.tree.iter().any(|n| n.title == "Half Title"),
        "pg-header-only file must not emit an empty phantom Half Title node: {:?}",
        work.tree.iter().map(|n| &n.title).collect::<Vec<_>>()
    );
    let chapters: Vec<&LiteraryNode> = work
        .tree
        .iter()
        .filter(|n| n.kind == NodeKind::Chapter)
        .collect();
    assert_eq!(
        chapters.len(),
        2,
        "expected 2 split chapters from single-file h2s"
    );
    assert_eq!(chapters[0].title, "Chapter I: Arrival");
    assert_eq!(
        chapters[0].blocks[0].plain_text(),
        "First chapter prose here."
    );
    assert_eq!(chapters[1].title, "Chapter II: Departure");
    assert_eq!(
        chapters[1].blocks[0].plain_text(),
        "Second chapter prose here."
    );
    let appendix = work
        .tree
        .iter()
        .find(|n| n.title == "Appendix")
        .expect("Appendix section present");
    assert_eq!(appendix.kind, NodeKind::BackMatter);

    // 3. Normal multi-chapter EPUB containing `<h2>` subheadings must NOT falsely split.
    let mut multi_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut multi_buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Multi</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 1</title></head><body><h1>Chapter 1</h1><h2>Part A</h2><p>Alpha.</p><h2>Part B</h2><p>Beta.</p></body></html>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/c2.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head><body><h1>Chapter 2</h1><p>Gamma.</p></body></html>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let multi_work = EpubImporter.import(&multi_buf.into_inner()).unwrap();
    assert_eq!(
        multi_work.tree.len(),
        2,
        "multi-chapter EPUB must keep internal h2 subheadings inside their chapter"
    );

    // 4. Real chapter heading immediately following `#pg-header` takes its real heading, not "Half Title".
    let mut pg_ch_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut pg_ch_buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>PG Chap</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();
        zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body><section id="pg-header"><p>The Project Gutenberg eBook</p></section><h1>Chapter I: The Storm</h1><p>Lightning split the sky.</p></body></html>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let pg_ch_work = EpubImporter.import(&pg_ch_buf.into_inner()).unwrap();
    assert!(
        pg_ch_work
            .tree
            .iter()
            .any(|n| n.title == "Chapter I: The Storm"),
        "chapter following pg-header should use its heading rather than 'Half Title'"
    );
    assert!(
        !pg_ch_work.tree.iter().any(|n| n.title == "Half Title"),
        "should not mislabel a real chapter as Half Title"
    );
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

fn build_single_chapter_epub(body_html: &str, with_drm_xml: bool) -> Vec<u8> {
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    let mut buf = Cursor::new(Vec::new());
    let mut zw = zip::ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zw.start_file("META-INF/container.xml", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();

    if with_drm_xml {
        zw.start_file("META-INF/encryption.xml", opts).unwrap();
        zw.write_all(
                br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            )
            .unwrap();
    }

    zw.start_file("OEBPS/content.opf", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Budget Test</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();

    zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
    zw.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch 1</title></head><body>"#,
        )
        .unwrap();
    zw.write_all(body_html.as_bytes()).unwrap();
    zw.write_all(b"</body></html>").unwrap();
    zw.finish().unwrap();
    buf.into_inner()
}

#[test]
fn epub_importer_rejects_excessive_blocks_immediately() {
    let body = "<p>a</p>".repeat(550_000);
    let epub = build_single_chapter_epub(&body, true);
    let err = EpubImporter
        .import(&epub)
        .expect_err("550,000 paragraphs must exceed block budget");
    assert!(
        matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("500000")),
        "expected InvalidStructure block limit error (never masked as DRM), got: {err}"
    );
}

#[test]
fn epub_importer_rejects_excessive_words_immediately() {
    let para = format!("<p>{}</p>", "w ".repeat(5_500));
    let body = para.repeat(1_000);
    let epub = build_single_chapter_epub(&body, false);
    let err = EpubImporter
        .import(&epub)
        .expect_err("5.5M words must exceed word budget");
    assert!(
        matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
        "expected InvalidStructure word limit error, got: {err}"
    );
}

#[test]
fn epub_importer_rejects_excessive_inlines_in_body_and_footnotes() {
    let body = format!("<p>{}</p>", "<em>a</em>".repeat(1_050_000));
    let epub = build_single_chapter_epub(&body, false);
    let err = EpubImporter
        .import(&epub)
        .expect_err("2.1M inline elements in body must exceed inline budget");
    assert!(
        matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
        "expected InvalidStructure inline limit error, got: {err}"
    );

    let fn_body = format!(
        r##"<p>Ref<a epub:type="noteref" href="#fn1">1</a></p><aside id="fn1" epub:type="footnote"><p>{}</p></aside>"##,
        "<em>a</em>".repeat(1_050_000)
    );
    let fn_epub = build_single_chapter_epub(&fn_body, false);
    let fn_err = EpubImporter
        .import(&fn_epub)
        .expect_err("2.1M inline elements in footnote def must exceed inline budget");
    assert!(
        matches!(fn_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
        "expected InvalidStructure inline limit error from footnote pre-scan, got: {fn_err}"
    );

    // Footnote amplification: a single 600-word footnote referenced 10,000 times (~6M words)
    // must be rejected incrementally rather than bypassing the word budget via cloning.
    let amp_body = format!(
        r##"<p>{}</p><aside id="fn1" epub:type="footnote"><p>{}</p></aside>"##,
        r##"<a epub:type="noteref" href="#fn1">1</a>"##.repeat(10_000),
        "w ".repeat(600)
    );
    let amp_epub = build_single_chapter_epub(&amp_body, false);
    let amp_err = EpubImporter
        .import(&amp_epub)
        .expect_err("repeated footnote references exceeding word budget must be rejected");
    assert!(
        matches!(amp_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
        "expected InvalidStructure word limit error for footnote amplification, got: {amp_err}"
    );
}

#[test]
fn epub_importer_rejects_excessive_nodes_from_spine_or_heading_splits() {
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    // 1. Spine-driven node explosion (> 20,000 spine entries).
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
        let spine_refs = r#"<itemref idref="c1"/>"#.repeat(20_005);
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Many Spine Nodes</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{spine_refs}</spine></package>"#
        );
        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(opf.as_bytes()).unwrap();
        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Hi.</p></body></html>"#,
            )
            .unwrap();
        zw.finish().unwrap();
    }
    let spine_err = EpubImporter
        .import(&buf.into_inner())
        .expect_err("20,005 spine nodes must exceed node budget");
    assert!(
        matches!(spine_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
        "expected InvalidStructure node limit error for spine, got: {spine_err}"
    );

    // 2. Single-file heading-split node explosion (> 20,000 h2 chapters in one XHTML file).
    let split_body = "<h2>Ch</h2><p>Body.</p>".repeat(20_005);
    let split_epub = build_single_chapter_epub(&split_body, false);
    let split_err = EpubImporter
        .import(&split_epub)
        .expect_err("20,005 h2 heading splits must exceed node budget");
    assert!(
        matches!(split_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
        "expected InvalidStructure node limit error for heading split, got: {split_err}"
    );
}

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
fn import_chapter_blocks(body_html: &str) -> Vec<Block> {
    let epub = build_single_chapter_epub(body_html, false);
    let work = EpubImporter.import(&epub).expect("single chapter import");
    work.tree.into_iter().flat_map(|n| n.blocks).collect()
}

fn block_texts(blocks: &[Block]) -> Vec<String> {
    blocks.iter().map(Block::plain_text).collect()
}

/// Imports a chapter where a reference with `label` points at a footnote that holds
/// `note_html`, and returns the text of the note as the body received it.
fn imported_note_text(label: &str, note_html: &str) -> String {
    let body = format!(
        r##"<p>Body text<a id="ref1" epub:type="noteref" href="#fn1">{label}</a>.</p><aside id="fn1" epub:type="footnote">{note_html}</aside>"##
    );
    let blocks = import_chapter_blocks(&body);
    let note = blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { content, .. } => content.iter().find_map(|i| match i {
                Inline::Footnote(note) => Some(note),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no footnote imported for {note_html:?}"));
    let mut text = String::new();
    for inline in note {
        inline.plain_text(&mut text);
    }
    text
}

#[test]
fn unclosed_p_ends_where_a_block_container_starts() {
    let blocks = import_chapter_blocks("<p>unclosed<div>text</div>");
    assert_eq!(block_texts(&blocks), ["unclosed", "text"]);

    // The paragraph keeps its own alignment and does not pass it to the container text.
    let blocks = import_chapter_blocks(r#"<p style="text-align: right">unclosed<div>text</div>"#);
    assert_eq!(block_texts(&blocks), ["unclosed", "text"]);
    assert_eq!(blocks[0].align(), Some(TextAlign::Right));
    assert_eq!(blocks[1].align(), None);

    // Text after the container is a paragraph of its own, in source order.
    let blocks = import_chapter_blocks("<p>before<div>inside</div>after</p><p>next</p>");
    assert_eq!(block_texts(&blocks), ["before", "inside", "after", "next"]);
}

#[test]
fn nested_block_containers_keep_their_paragraphs() {
    let blocks = import_chapter_blocks(
        "<div><p>first</p><p>second</p></div><div><section><p>third</p></section>bare</div>",
    );
    assert_eq!(block_texts(&blocks), ["first", "second", "third", "bare"]);

    // A list item is one inline run, so a container inside it does not split the item.
    let blocks = import_chapter_blocks("<ul><li><p>one <div>two</div></p></li><li>three</li></ul>");
    assert_eq!(blocks.len(), 1);
    assert!(
        matches!(&blocks[0], Block::List { ordered: false, items } if items.len() == 2),
        "expected one list with two items, got {blocks:?}"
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
        ("1", "<p>1 Actual note text</p>"),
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
fn cdata_metadata_survives_in_opf_and_ncx() {
    let opf = r#"<package><metadata>
            <dc:title><![CDATA[Bookbinders & Librarians]]></dc:title>
            <dc:creator><![CDATA[A. Binder]]></dc:creator>
            <dc:creator>Second <![CDATA[<Author>]]></dc:creator>
            <dc:language><![CDATA[en]]></dc:language>
            <dc:identifier><![CDATA[urn:isbn:0000000000]]></dc:identifier>
        </metadata></package>"#;
    let mut warnings = budget::ImportWarningLog::new();
    let parsed = parse_opf(opf, "OEBPS", &mut warnings).unwrap();
    assert_eq!(parsed.metadata.title, "Bookbinders & Librarians");
    assert_eq!(parsed.metadata.authors, ["A. Binder", "Second <Author>"]);
    assert_eq!(parsed.metadata.language.as_deref(), Some("en"));
    assert_eq!(
        parsed.metadata.identifier.as_deref(),
        Some("urn:isbn:0000000000")
    );

    let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text><![CDATA[Paste & Glue]]></text></navLabel><content src="ch1.xhtml"/></navPoint>
        </navMap></ncx>"#;
    let mut budget = budget::ImportContentBudget::new();
    let toc = parse_ncx(ncx, "OEBPS", &mut budget).unwrap();
    assert_eq!(toc[0].label, "Paste & Glue");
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

#[test]
fn inline_images_and_hr_stay_contained_in_paragraphs_blockquotes_tables_and_lists() {
    let png_bytes: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let png = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let img = format!(r#"<img src="data:image/png;base64,{png}" alt="dot"/>"#);
    let body = format!(
        r#"
        <p>The rune {img} means journey, and the rune {img} means home.</p>
        <h2>{img} Subheading</h2>
        <blockquote><p>Quote lead</p>{img}<hr/><p>Quote tail</p></blockquote>
        <table><tr><td>Cell A</td><td>{img}</td></tr></table>
        <ul><li>One</li><li>Two {img} more</li><li>Three<hr/>Four</li></ul>
    "#
    );
    let blocks = import_chapter_blocks(&body);

    // 1. Mid-sentence inline `<img>` inside explicit `<p>` keeps one intact paragraph and emits
    //    the images right after it instead of hoisting ahead or shattering the sentence.
    assert!(
        matches!(&blocks[0], Block::Paragraph { .. } if blocks[0].plain_text() == "The rune means journey, and the rune means home."),
        "expected intact paragraph first, got {:?}",
        blocks[0]
    );
    assert!(matches!(&blocks[1], Block::Image { .. }), "{blocks:?}");
    assert!(matches!(&blocks[2], Block::Image { .. }), "{blocks:?}");

    // 2. `<h2><img> Subheading</h2>` keeps the heading as Block::Heading after the leading image.
    assert!(matches!(&blocks[3], Block::Image { .. }), "{blocks:?}");
    assert!(
        matches!(&blocks[4], Block::Heading { level: 2, .. } if blocks[4].plain_text() == "Subheading"),
        "expected Heading after leading image, got {:?}",
        blocks[4]
    );

    // 3. `<blockquote>` keeps both its `<img>` and `<hr/>` inside `Block::BlockQuote`.
    let Block::BlockQuote(qblocks) = &blocks[5] else {
        panic!("expected BlockQuote at index 5, got {:?}", blocks[5]);
    };
    assert_eq!(qblocks.len(), 4, "blockquote children: {qblocks:?}");
    assert_eq!(qblocks[0].plain_text(), "Quote lead");
    assert!(matches!(qblocks[1], Block::Image { .. }));
    assert!(matches!(qblocks[2], Block::SceneBreak));
    assert_eq!(qblocks[3].plain_text(), "Quote tail");

    // 4. `<table>` emits the table before its nested image (never hoisted above the table).
    assert!(
        matches!(&blocks[6], Block::Table { .. }),
        "expected Table at index 6, got {:?}",
        blocks[6]
    );
    assert!(matches!(&blocks[7], Block::Image { .. }), "{blocks:?}");

    // 5. `<ul>` stays one intact 3-item list with `<hr/>` inside `<li>` preserved as a break,
    //    and nested image emitted right after the list rather than hoisted before "One".
    let Block::List { ordered, items } = &blocks[8] else {
        panic!("expected List at index 8, got {:?}", blocks[8]);
    };
    assert!(!ordered);
    assert_eq!(items.len(), 3, "list must stay intact: {items:?}");
    assert!(matches!(&blocks[9], Block::Image { .. }), "{blocks:?}");

    // 6. N2: `<img>` inside `<h2>` keeps ONE intact Heading followed by the image so NCX title
    //    deduplication and single-file chapter splitting never break.
    let single_heading = import_chapter_blocks(&format!(
        "<h2>Chapter 1<br/>{img}<br/>The Boy Who Lived</h2>"
    ));
    assert_eq!(single_heading.len(), 2, "{single_heading:?}");
    assert!(matches!(
        &single_heading[0],
        Block::Heading { level: 2, .. }
            if single_heading[0].plain_text().contains("Chapter 1")
                && single_heading[0].plain_text().contains("The Boy Who Lived")
    ));
    assert!(matches!(&single_heading[1], Block::Image { .. }));

    // 7. N3: Unresolvable/missing `<img/>` inside `<p>` must never split the paragraph.
    let missing_img = import_chapter_blocks(r#"<p>Alpha <img src="missing.png"/> gamma</p>"#);
    assert_eq!(missing_img.len(), 1, "{missing_img:?}");
    assert_eq!(missing_img[0].plain_text(), "Alpha gamma");

    // 8. M1: Bare text inside `<div>` around an inline `<img>` also stays one intact paragraph.
    let div_mixed = import_chapter_blocks(&format!(
        r#"<div class="para">The symbol {img} denotes a rune.</div>"#
    ));
    assert_eq!(div_mixed.len(), 2, "{div_mixed:?}");
    assert_eq!(div_mixed[0].plain_text(), "The symbol denotes a rune.");
    assert!(matches!(&div_mixed[1], Block::Image { .. }));

    // 8b. Lightbox wrapper `<p><a href="ch1.xhtml">Back</a> <img></p>` strips "Back" link.
    let lightbox = import_chapter_blocks(&format!(r#"<p><a href="ch1.xhtml">Back</a> {img}</p>"#));
    assert_eq!(lightbox.len(), 1, "{lightbox:?}");
    assert!(matches!(&lightbox[0], Block::Image { .. }));

    // 9. M3: `<figure><blockquote><img/></blockquote><figcaption>` attaches caption to the nested image.
    let fig_quote = import_chapter_blocks(&format!(
        "<figure><blockquote>{img}</blockquote><figcaption>Quoted figure caption</figcaption></figure>"
    ));
    assert_eq!(fig_quote.len(), 1, "{fig_quote:?}");
    let Block::BlockQuote(fq_children) = &fig_quote[0] else {
        panic!("expected BlockQuote, got {:?}", fig_quote[0]);
    };
    assert!(
        matches!(&fq_children[0], Block::Image { caption: Some(c), .. } if c == "Quoted figure caption"),
        "expected figcaption attached to image inside blockquote, got {fq_children:?}"
    );

    // 10. N1: Pretty-printed, `<br/>`-only, and zero-width-space spacer cells keep Image BEFORE Table/List.
    let pretty_table = import_chapter_blocks(&format!(
        "<table>\n  <tr>\n    <td><br/>\u{200B}</td>\n    <td>\n      {img}\n    </td>\n  </tr>\n  <tr><td>Fig. 1. Layout table caption.</td></tr>\n</table>"
    ));
    assert_eq!(pretty_table.len(), 2, "{pretty_table:?}");
    assert!(matches!(&pretty_table[0], Block::Image { .. }));
    assert!(matches!(&pretty_table[1], Block::Table { .. }));

    let pretty_list = import_chapter_blocks(&format!(
        "<ul>\n  <li>\n    {img}\n  </li>\n  <li>List caption</li>\n</ul>"
    ));
    assert_eq!(pretty_list.len(), 2, "{pretty_list:?}");
    assert!(matches!(&pretty_list[0], Block::Image { .. }));
    assert!(matches!(&pretty_list[1], Block::List { .. }));

    // 11. M-c: Sibling images inside multi-cell layout tables and multi-item lists stay grouped
    //     together before the table/list rather than splitting into [A, Table, B].
    let img_a = format!(r#"<img src="data:image/png;base64,{png}" alt="A"/>"#);
    let img_b = format!(r#"<img src="data:image/png;base64,{png}" alt="B"/>"#);
    let sibling_table = import_chapter_blocks(&format!(
        "<table><tr><td>{img_a}Fig. 43.</td><td>{img_b}Fig. 44.</td></tr></table>"
    ));
    assert_eq!(sibling_table.len(), 3, "{sibling_table:?}");
    assert!(matches!(&sibling_table[0], Block::Image { alt, .. } if alt == "A"));
    assert!(matches!(&sibling_table[1], Block::Image { alt, .. } if alt == "B"));
    assert!(matches!(&sibling_table[2], Block::Table { .. }));

    let sibling_list =
        import_chapter_blocks(&format!("<ul><li>{img_a}One</li><li>{img_b}Two</li></ul>"));
    assert_eq!(sibling_list.len(), 3, "{sibling_list:?}");
    assert!(matches!(&sibling_list[0], Block::Image { alt, .. } if alt == "A"));
    assert!(matches!(&sibling_list[1], Block::Image { alt, .. } if alt == "B"));
    assert!(matches!(&sibling_list[2], Block::List { .. }));

    // 12. Heading "Back" followed by an image is NOT a lightbox wrapper and preserves the heading.
    let heading_back = import_chapter_blocks(&format!("<h2>Back</h2>{img}"));
    assert_eq!(heading_back.len(), 2, "{heading_back:?}");
    assert!(
        matches!(&heading_back[0], Block::Heading { level: 2, .. } if heading_back[0].plain_text() == "Back")
    );
    assert!(matches!(&heading_back[1], Block::Image { .. }));

    // 13. Unclosed blockquote at EOF flushes its blocks via `finish()`.
    let eof_quote = import_chapter_blocks("<blockquote><p>Unclosed epigraph");
    assert_eq!(eof_quote.len(), 1, "{eof_quote:?}");
    assert!(matches!(&eof_quote[0], Block::BlockQuote(bs) if bs.len() == 1));
}

#[test]
fn css_descendant_matcher_resists_combinatorial_backtracking_and_noteref_stack_leak() {
    use std::io::Write;

    let make_epub = |css: &str, body: &str| -> Vec<u8> {
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch 1</title><style>{css}</style></head><body>{body}</body></html>"#
        );
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Perf</dc:title><dc:language>en</dc:language></metadata>
  <manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
            for (name, content) in [
                (
                    "META-INF/container.xml",
                    br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                        .as_slice(),
                ),
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ] {
                zw.start_file(name, opts).unwrap();
                zw.write_all(content).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    // 1. Adversarial backtracking shape reaching `find_rightmost_run` matches accurately.
    let mut deep_a_hit = String::from(r#"<div class="b">"#);
    for _ in 0..80 {
        deep_a_hit.push_str(r#"<div class="a">"#);
    }
    deep_a_hit.push_str(r#"<p class="a">Leaf</p>"#);
    for _ in 0..81 {
        deep_a_hit.push_str("</div>");
    }
    let epub_bt = make_epub(
        ".b .a .a .a .a .a .a .a { text-align: center; }",
        &deep_a_hit,
    );
    let work_bt = EpubImporter.import(&epub_bt).expect("import succeeds");
    assert_eq!(
        work_bt.chapter_nodes()[0].blocks[0].align(),
        Some(TextAlign::Center)
    );

    // 2. Massive compound selector and wide element class list (4,000 classes) parses cleanly.
    let many_classes = (0..4_000)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let huge_sel = format!("{} p {{ text-align: center; }}", ".c3999".repeat(4_000));
    let mut body_wide = format!(r#"<div class="{many_classes}">"#);
    for i in 0..200 {
        body_wide.push_str(&format!("<p>Para {i}</p>"));
    }
    body_wide.push_str("</div>");
    let epub_wide = make_epub(&huge_sel, &body_wide);
    let work_wide = EpubImporter.import(&epub_wide).expect("import succeeds");
    assert_eq!(work_wide.chapter_nodes()[0].blocks.len(), 200);

    // 3. 1,024 distinct `.xN p` rules + div with all 1,024 classes + 4,000 `<p>` hits the ancestor
    //    cache so siblings reuse the matched rule without exhausting the complex-rule work budget.
    let mut rules_1k = String::new();
    let mut div_1k = String::new();
    for i in 0..1_024 {
        rules_1k.push_str(&format!(".x{i} p {{ text-align: right; }}\n"));
        if i > 0 {
            div_1k.push(' ');
        }
        div_1k.push_str(&format!("x{i}"));
    }
    let mut body_1k = format!(r#"<div class="{div_1k}">"#);
    for i in 0..4_000 {
        body_1k.push_str(&format!("<p>Item {i}</p>"));
    }
    body_1k.push_str("</div>");
    let epub_1k = make_epub(&rules_1k, &body_1k);
    let work_1k = EpubImporter.import(&epub_1k).expect("import succeeds");
    assert_eq!(work_1k.chapter_nodes()[0].blocks.len(), 4_000);

    // 4. Implicitly-closed `<p>` sitting under `<i>` (`<p><i><div>` x 5,000) stays bounded.
    let mut body_implicit = String::with_capacity(5_000 * 14);
    for _ in 0..5_000 {
        body_implicit.push_str("<p><i><div>");
    }
    body_implicit.push_str("<p>Tail</p>");
    let epub_implicit = make_epub(".poem p { text-align: center; }", &body_implicit);
    let work_implicit = EpubImporter
        .import(&epub_implicit)
        .expect("import succeeds");
    assert!(!work_implicit.chapter_nodes()[0].blocks.is_empty());

    // 5. F3 shapes: sibling `<li>` implicit close resets ancestor stack + stray `<li>` inside div.
    let epub_li = make_epub(
        ".a p { text-align: center; }",
        r#"<ul><li class="a">First<li><p>Second</p></li></ul>"#,
    );
    let work_li = EpubImporter.import(&epub_li).expect("import succeeds");
    assert_eq!(work_li.chapter_nodes()[0].blocks.len(), 1);

    // 6. Mixed `Child` + `Descendant` combinator (`.x > .a .c`), direct-child `body > .poem > p`
    //    after stray body `<title>`, and direct-child noteref `<a>` inside `.poem` verify zero
    //    ancestor-stack leaks (reverting either fix breaks `body > .poem > p`).
    let epub_mixed = make_epub(
        ".x > .a .c { text-align: right; } body > .poem > p { text-align: center; }",
        r##"<title>Stray body title</title>
           <div class="x"><div class="a"><div class="a"><p class="c">Nested match</p></div></div></div>
           <div class="poem"><a epub:type="noteref" href="#fn1">1</a><p>Line 2</p></div>
           <aside id="fn1" epub:type="footnote"><p>1. Note body</p></aside>"##,
    );
    let work_mixed = EpubImporter.import(&epub_mixed).expect("import succeeds");
    let blocks = &work_mixed.chapter_nodes()[0].blocks;
    assert_eq!(
        blocks
            .iter()
            .find(|b| b.plain_text().contains("Nested match"))
            .unwrap()
            .align(),
        Some(TextAlign::Right)
    );
    assert_eq!(
        blocks
            .iter()
            .find(|b| b.plain_text().contains("Line 2"))
            .unwrap()
            .align(),
        Some(TextAlign::Center),
        "noteref <a> and stray body <title> must not leak on ancestor stack"
    );

    // 7. N1/N2/M-1: Subject-class caching keeps 12,000 normal `<p class="x">` across 120 complex
    //    `p.x` rules (1.44M uncached checks > 1M budget) aligned without tripping the budget, while
    //    unique-wrapper cache-thrashing across a multi-file spine trips the import-wide budget,
    //    emits at most one warning per import, and keeps simple `.class` rules active in every file.
    let mut rules_cached = String::new();
    for i in 0..120 {
        rules_cached.push_str(&format!(".a{i} p.x {{ text-align: center; }}\n"));
    }
    let mut body_cached = String::from(r#"<div class="a0">"#);
    for i in 0..12_000 {
        body_cached.push_str(&format!(r#"<p class="x">Verse {i}</p>"#));
    }
    body_cached.push_str("</div>");
    let epub_cached = make_epub(&rules_cached, &body_cached);
    let work_cached = EpubImporter.import(&epub_cached).expect("import succeeds");
    assert!(
        work_cached.import_warnings.is_empty(),
        "cached subject-class siblings must not exhaust budget: {:?}",
        work_cached.import_warnings
    );
    assert_eq!(
        work_cached.chapter_nodes()[0]
            .blocks
            .last()
            .unwrap()
            .align(),
        Some(TextAlign::Center),
        "all 12,000 cached <p class=\"x\"> must stay aligned"
    );

    let mut rules_budget = String::from(".simple { text-align: right; }\n");
    for i in 0..256 {
        rules_budget.push_str(&format!(
            ".a{i} .b{i} .c{i} .d{i} .e{i} .f{i} p.s {{ text-align: center; }}\n"
        ));
    }
    let mut body_budget_1 = String::from(r#"<div class="a0 b0 c0 d0 e0 f0">"#);
    for i in 0..2_500 {
        body_budget_1.push_str(&format!(r#"<w{i}><p class="s">Row {i}</p></w{i}>"#));
    }
    body_budget_1.push_str(r#"<p class="simple">Simple fallback 1</p></div>"#);
    let body_budget_2 = r#"<div class="a0 b0 c0 d0 e0 f0"><w9999><p class="s">Later file row</p></w9999><p class="simple">Simple fallback 2</p></div>"#;
    let mut budget_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut budget_buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>MultiBudget</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="s" href="style.css" media-type="text/css"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#;
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>{body_budget_1}</body></html>"#
        );
        let ch2 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 2</title></head><body>{body_budget_2}</body></html>"#
        );
        for (name, content) in [
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                    .as_slice(),
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/style.css", rules_budget.as_bytes()),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ("OEBPS/ch2.xhtml", ch2.as_bytes()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let work_budget = EpubImporter
        .import(&budget_buf.into_inner())
        .expect("import succeeds");
    assert_eq!(
        work_budget
            .import_warnings
            .iter()
            .filter(|w| w.contains("complex CSS alignment selector matching reached safety budget"))
            .count(),
        1,
        "expected exactly one complex CSS budget warning across multi-file spine, got {:?}",
        work_budget.import_warnings
    );
    for (idx, label) in [(0, "Simple fallback 1"), (1, "Simple fallback 2")] {
        let fallback_blk = work_budget.chapter_nodes()[idx]
            .blocks
            .iter()
            .find(|b| b.plain_text() == label)
            .expect("simple fallback block present");
        assert_eq!(
            fallback_blk.align(),
            Some(TextAlign::Right),
            "simple .class rules must remain active in file {idx} after complex-rule budget exhaustion"
        );
    }

    // 8. DirStack overflow past MAX_ANCESTOR_DEPTH (256) preserves RTL context after unwinding.
    let mut body_dir = String::new();
    for _ in 0..280 {
        body_dir.push_str(r#"<div dir="rtl">"#);
    }
    body_dir.push_str(r#"<p class="end">Deep RTL</p>"#);
    for _ in 0..180 {
        body_dir.push_str("</div>");
    }
    body_dir.push_str(r#"<p class="end">Still RTL at depth 100</p>"#);
    for _ in 0..100 {
        body_dir.push_str("</div>");
    }
    body_dir.push_str(r#"<p class="end">Back to LTR</p>"#);
    let epub_dir = make_epub(".end { text-align: end; }", &body_dir);
    let work_dir = EpubImporter.import(&epub_dir).expect("import succeeds");
    let dir_blocks = &work_dir.chapter_nodes()[0].blocks;
    assert_eq!(dir_blocks[0].align(), Some(TextAlign::Left));
    assert_eq!(dir_blocks[1].align(), Some(TextAlign::Left));
    assert_eq!(dir_blocks[2].align(), Some(TextAlign::Right));
}

#[test]
fn epub_importer_rejects_footnote_byte_amplification_and_classifies_coverpg() {
    use std::io::Write;

    // 1. Repeated references to one 100 KB footnote trip MAX_EPUB_TEXT_BYTES cleanly instead of
    //    amplifying a tiny EPUB into hundreds of megabytes of cloned inlines.
    let note_text = "x".repeat(100_000);
    let mut body = String::from("<p>");
    for i in 0..600 {
        body.push_str(&format!(r##"<a epub:type="noteref" href="#fn1">{i}</a> "##));
    }
    body.push_str("</p>");
    body.push_str(&format!(
        r#"<aside id="fn1" epub:type="footnote"><p>{note_text}</p></aside>"#
    ));
    let ch1 = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Bomb</title></head><body>{body}</body></html>"#
    );
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Bomb</dc:title><dc:language>en</dc:language></metadata>
  <manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
        for (name, content) in [
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                    .as_slice(),
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let err = EpubImporter
        .import(&buf.into_inner())
        .expect_err("footnote amplification bomb must be rejected by text byte budget");
    assert!(
        err.to_string().contains("MiB of text"),
        "expected text byte budget error, got: {err}"
    );

    // 2. `coverpg.xhtml` classifies as FrontMatter Cover rather than body chapter.
    let mut cov_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cov_buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>CoverPg</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="cov" href="coverpg.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="cov"/><itemref idref="c1"/></spine>
</package>"#;
        let cov_html = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body><p>Cover Art</p></body></html>"#;
        let ch_html = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><h1>Chapter 1</h1><p>Story body.</p></body></html>"#;
        for (name, content) in [
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                    .as_slice(),
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/coverpg.xhtml", cov_html.as_bytes()),
            ("OEBPS/ch1.xhtml", ch_html.as_bytes()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let work_cov = EpubImporter
        .import(&cov_buf.into_inner())
        .expect("coverpg import succeeds");
    assert_eq!(work_cov.tree[0].title, "Cover");
    assert_eq!(work_cov.tree[0].kind, NodeKind::FrontMatter);

    // 3. N4: Repeated TOC fragment anchor cloning a capped 16 KiB NCX label trips MAX_EPUB_TEXT_BYTES.
    let big_label = "T".repeat(100_000);
    let ncx = format!(
        r#"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap><navPoint id="n1" playOrder="1"><navLabel><text>{big_label}</text></navLabel><content src="ch1.xhtml#x"/></navPoint></navMap></ncx>"#
    );
    let mut frag_body = String::new();
    for _ in 0..3_200 {
        frag_body.push_str(r#"<p id="x">a</p>"#);
    }
    let frag_ch1 = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Frag</title></head><body>{frag_body}</body></html>"#
    );
    let mut frag_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut frag_buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="2.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>FragBomb</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/></spine>
</package>"#;
        for (name, content) in [
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                    .as_slice(),
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/toc.ncx", ncx.as_bytes()),
            ("OEBPS/ch1.xhtml", frag_ch1.as_bytes()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let frag_err = EpubImporter
        .import(&frag_buf.into_inner())
        .expect_err("TOC fragment label amplification bomb must trip text byte budget");
    assert!(
        frag_err.to_string().contains("MiB of text"),
        "expected text byte budget error, got: {frag_err}"
    );

    // 4. L-14: Complex alignment rules from a manifest `.css` stylesheet combine cleanly with
    //    a per-chapter `<style>` overlay without cloning manifest rules, and local `<style>`
    //    source order continues after manifest order on equal-specificity ties.
    let mut css_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut css_buf);
        let opts = zip::write::SimpleFileOptions::default();
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>ManifestCSS</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="s" href="style.css" media-type="text/css"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
        let css = ".poem > p { text-align: center; } .tie > p { text-align: center; } .sig p.right { text-align: right; }";
        let ch1 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title><style>.poem > p.local { text-align: right; } .tie > p { text-align: right; }</style></head><body><div class="poem"><p>Manifest match</p><p class="local">Local overlay wins</p></div><div class="tie"><p>Equal specificity tie</p></div><div class="sig"><p class="right">Manifest subject match</p></div></body></html>"#;
        for (name, content) in [
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                    .as_slice(),
            ),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/style.css", css.as_bytes()),
            ("OEBPS/ch1.xhtml", ch1.as_bytes()),
        ] {
            zw.start_file(name, opts).unwrap();
            zw.write_all(content).unwrap();
        }
        zw.finish().unwrap();
    }
    let work_css = EpubImporter
        .import(&css_buf.into_inner())
        .expect("manifest CSS import succeeds");
    let blocks = &work_css.chapter_nodes()[0].blocks;
    assert_eq!(blocks[0].align(), Some(TextAlign::Center));
    assert_eq!(blocks[1].align(), Some(TextAlign::Right));
    assert_eq!(
        blocks[2].align(),
        Some(TextAlign::Right),
        "equal-specificity local <style> rule must beat manifest .css rule"
    );
    assert_eq!(blocks[3].align(), Some(TextAlign::Right));
}

#[test]
fn epub_importer_hardens_shared_css_cache_budgets_warnings_and_figure_noteref() {
    use std::io::Write;

    let build_epub = |files: &[(&str, &[u8])]| -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            for (path, data) in files {
                zw.start_file(*path, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    // 1. R4: Shared manifest ComplexCssRuleCache across 2,200 spine itemrefs × 500 complex rules
    //    (1.1M uncached evaluations > 1M budget) completes with zero warnings and keeps alignment.
    //    Reverting to a per-file cache trips the 1M complex-CSS budget and fails this test.
    {
        let mut css = String::new();
        for i in 0..500 {
            css.push_str(&format!(".a{i} p.s {{ text-align: center; }}\n"));
        }
        let manifest = r#"<item id="css" href="style.css" media-type="text/css"/><item id="c0" href="ch0.xhtml" media-type="application/xhtml+xml"/>"#;
        let spine = r#"<itemref idref="c0"/>"#.repeat(2_200);
        let ch0 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><div class="a0"><p class="s">Line</p></div></body></html>"#;
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>SharedCache</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/style.css", css.as_bytes()),
                ("OEBPS/ch0.xhtml", ch0),
            ]))
            .expect("2200-itemref shared CSS cache import succeeds");
        assert!(
            !work.import_warnings.iter().any(
                |w| w.contains("complex CSS alignment selector matching reached safety budget")
            ),
            "shared manifest cache must prevent complex-CSS budget exhaustion across spine refs: {:?}",
            work.import_warnings
        );
        assert_eq!(
            work.chapter_nodes()
                .last()
                .unwrap()
                .blocks
                .last()
                .unwrap()
                .align(),
            Some(TextAlign::Center)
        );
    }

    // 2. P7: `<a epub:type="noteref">` inside `<figure><figcaption>` keeps FigureState depth
    //    balanced so subsequent paragraphs and figures do not get swallowed into the first caption.
    {
        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ];
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>FigNoteref</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="i1" href="img1.png" media-type="image/png"/><item id="i2" href="img2.png" media-type="image/png"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let ch1 = br##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch 1</title></head><body><figure><img src="img1.png" alt="One"/><figcaption>Caption one<a epub:type="noteref" href="#fn1">1</a>.</figcaption></figure><p>Body paragraph after figure.</p><figure><img src="img2.png" alt="Two"/><figcaption>Caption two.</figcaption></figure><aside id="fn1" epub:type="footnote"><p>1. Note text</p></aside></body></html>"##;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1),
                ("OEBPS/img1.png", png_bytes),
                ("OEBPS/img2.png", png_bytes),
            ]))
            .expect("figure noteref import succeeds");
        let blocks = &work.chapter_nodes()[0].blocks;
        assert_eq!(blocks.len(), 3, "expected img1, body p, img2: {blocks:?}");
        assert!(
            matches!(&blocks[0], Block::Image { caption: Some(c), .. } if c.contains("Caption one"))
        );
        assert_eq!(blocks[1].plain_text(), "Body paragraph after figure.");
        assert!(matches!(&blocks[2], Block::Image { caption: Some(c), .. } if c == "Caption two."));
    }

    // 3. P8 + C2: `<html class="centered">` is visible to `<head><style>` complex selectors once
    //    `</style>` closes, while repeated non-complex `<style>` blocks do NOT re-tokenise a huge
    //    `<html class>` (200 × 100 KB = 20 MB >> 1M budget if re-tokenised on every `<style>`).
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>HtmlClass</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let big_cls = format!("centered {}", "z ".repeat(50_000));
        let empty_styles = "<style>x</style>".repeat(200);
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" class="{big_cls}"><head><title>Ch 1</title><style>html.centered p {{ text-align: center; }}</style>{empty_styles}</head><body><p>Matched via html class</p></body></html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .expect("html class + local style import succeeds");
        assert!(
            work.import_warnings.is_empty(),
            "non-complex <style> blocks must not re-tokenise <html class> or trip budget: {:?}",
            work.import_warnings
        );
        assert_eq!(
            work.chapter_nodes()[0].blocks[0].align(),
            Some(TextAlign::Center)
        );
    }

    // 4. P1: Import warning log bounds per-item warnings to MAX_IMPORT_WARNINGS (+ omission note)
    //    and truncates huge missing paths.
    {
        let mut manifest =
            String::from(r#"<item id="ok" href="ok.xhtml" media-type="application/xhtml+xml"/>"#);
        let mut spine = String::from(r#"<itemref idref="ok"/>"#);
        let long_prefix = "dir/".repeat(200);
        for i in 0..320 {
            manifest.push_str(&format!(
                r#"<item id="m{i}" href="{long_prefix}missing_{i}.xhtml" media-type="application/xhtml+xml"/>"#
            ));
            spine.push_str(&format!(r#"<itemref idref="m{i}"/>"#));
        }
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>WarnCap</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
        );
        let ok = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ok</title></head><body><p>Kept</p></body></html>"#;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/ok.xhtml", ok),
            ]))
            .expect("missing-spine warning cap import succeeds");
        assert_eq!(
            work.import_warnings.len(),
            budget::MAX_IMPORT_WARNINGS + 1,
            "expected MAX_IMPORT_WARNINGS + 1 omission notice, got {}",
            work.import_warnings.len()
        );
        assert!(
            work.import_warnings
                .last()
                .unwrap()
                .contains("additional import warning(s) omitted")
        );
        assert!(
            work.import_warnings.iter().all(|w| w.len() <= 512),
            "every warning must stay within 512 bytes"
        );
    }

    // 5. P2: A corrupted (bad-CRC) 2 MiB image referenced 200 times (400 MiB > 256 MiB total
    //    decompression budget if uncached) is attempted once via `failed_assets` and emits a
    //    single warning. Removing `failed_assets` exceeds ZipBudget and fails this test.
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>BadCrc</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="bad" href="bad.png" media-type="image/png"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let mut body = String::new();
        for _ in 0..200 {
            body.push_str(r#"<img src="bad.png" alt="x"/>"#);
        }
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p>Intro</p>{body}</body></html>"#
        );
        let payload = vec![b'A'; 2 * 1024 * 1024];
        let mut bad_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut bad_buf);
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("META-INF/container.xml", stored).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            for (path, data) in [
                ("OEBPS/content.opf", opf.as_slice()),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
                ("OEBPS/bad.png", payload.as_slice()),
            ] {
                zw.start_file(path, stored).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        let mut zip_bytes = bad_buf.into_inner();
        // Flip one byte inside the stored `OEBPS/bad.png` payload so CRC32 verification fails.
        let marker = b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let pos = zip_bytes
            .windows(marker.len())
            .position(|w| w == marker)
            .expect("stored payload present in zip");
        zip_bytes[pos] ^= 0xFF;

        let work = EpubImporter
            .import(&zip_bytes)
            .expect("bad-CRC image degrades cleanly with single warning");
        let bad_warnings: Vec<_> = work
            .import_warnings
            .iter()
            .filter(|w| w.contains("bad.png"))
            .collect();
        assert_eq!(
            bad_warnings.len(),
            1,
            "corrupted image must only be decoded/warned once: {bad_warnings:?}"
        );
    }

    // 6. B1 + P4 + P5 + P6 + B5 + C1: Spine/manifest caps (including duplicate ids), long-path
    //    caps, NCX TOC byte budget, end-to-end spine-work budget, bounded XML parse errors, and
    //    O(log N) tag.class lookup.
    {
        let mut warnings = budget::ImportWarningLog::new();
        let mut big_spine = String::new();
        for _ in 0..(budget::MAX_EPUB_SPINE_ITEMS + 1) {
            big_spine.push_str(r#"<itemref idref="c1"/>"#);
        }
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>BigSpine</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{big_spine}</spine></package>"#
        );
        let err = parse_opf(&opf, "OEBPS", &mut warnings)
            .err()
            .expect("oversized spine must be rejected");
        assert!(err.to_string().contains("spine itemrefs"), "{err}");

        // B1: Repeated id="x" must still count toward MAX_EPUB_MANIFEST_ITEMS.
        let dup_items = r#"<item id="x" href="a.png" media-type="image/png"/>"#
            .repeat(budget::MAX_EPUB_MANIFEST_ITEMS + 1);
        let dup_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>{dup_items}</manifest><spine/></package>"#
        );
        let dup_err = parse_opf(&dup_opf, "OEBPS", &mut warnings)
            .err()
            .expect("duplicate-id manifest flood must be rejected");
        assert!(dup_err.to_string().contains("manifest items"), "{dup_err}");

        // B1: Manifest item resolving past MAX_EPUB_PATH_BYTES is rejected.
        let long_href = format!("{}.xhtml", "d".repeat(budget::MAX_EPUB_PATH_BYTES + 10));
        let long_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="c1" href="{long_href}" media-type="application/xhtml+xml"/></manifest><spine/></package>"#
        );
        let path_err = parse_opf(&long_opf, "OEBPS", &mut warnings)
            .err()
            .expect("oversized manifest path must be rejected");
        assert!(path_err.to_string().contains("archive path"), "{path_err}");

        // P5: OPF metadata caps truncate huge title and cap authors at 256.
        let huge_title = "T".repeat(32 * 1024);
        let creators = "<dc:creator>Author</dc:creator>".repeat(300);
        let meta_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>{huge_title}</dc:title>{creators}</metadata><manifest/><spine/></package>"#
        );
        let meta_parsed = parse_opf(&meta_opf, "OEBPS", &mut warnings).unwrap();
        assert!(meta_parsed.metadata.title.len() <= 16 * 1024);
        assert_eq!(meta_parsed.metadata.authors.len(), 256);

        // P5: NCX TOC byte budget.
        let long_label = "L".repeat(16 * 1024);
        let mut ncx = String::from(r#"<ncx><navMap>"#);
        for i in 0..1_100 {
            ncx.push_str(&format!(
                r#"<navPoint><navLabel><text>{long_label}</text></navLabel><content src="c{i}.xhtml"/></navPoint>"#
            ));
        }
        ncx.push_str("</navMap></ncx>");
        let mut content_budget = budget::ImportContentBudget::new();
        let ncx_err = parse_ncx(&ncx, "OEBPS", &mut content_budget)
            .expect_err("oversized NCX TOC byte footprint must be rejected");
        assert!(
            ncx_err.to_string().contains("exceeds import content limit")
                && ncx_err.to_string().contains("table of contents"),
            "{ncx_err}"
        );

        // P6: End-to-end spine path work budget via EpubImporter::import (10,000 × 1,800 B = 18 MiB > 16 MiB).
        let long_rel = format!("{}/c.xhtml", "d".repeat(1_800));
        let spine_10k = r#"<itemref idref="c1"/>"#.repeat(10_000);
        let sw_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>SpineWork</dc:title></metadata><manifest><item id="c1" href="{long_rel}" media-type="application/xhtml+xml"/></manifest><spine>{spine_10k}</spine></package>"#
        );
        let sw_err = EpubImporter
            .import(&build_epub(&[("OEBPS/content.opf", sw_opf.as_bytes())]))
            .expect_err("spine path work past 16 MiB must be rejected end-to-end");
        assert!(
            sw_err.to_string().contains("exceeds import content limit")
                && sw_err.to_string().contains("spine path work"),
            "{sw_err}"
        );

        // B5: Malformed XML with a 100 KB mismatched tag name produces a bounded parse error (<= 600 B).
        let huge_tag = "x".repeat(100_000);
        let bad_opf = format!("<package><{huge_tag}></mismatch></package>");
        let parse_err = parse_opf(&bad_opf, "OEBPS", &mut warnings)
            .err()
            .expect("mismatched XML tag must error");
        assert!(
            parse_err.to_string().len() <= 600,
            "XML parse error must stay bounded, got {} bytes",
            parse_err.to_string().len()
        );

        // C1: BTreeMap-backed tag.class lookup handles thousands of distinct tags on one class.
        let mut rules = opf::CssAlignRules::default();
        let mut alloc = opf::OriginAllocator::new();
        for i in 0..4_000 {
            rules.insert_tag_class(
                format!("t{i}"),
                "c".into(),
                opf::CssAlignValue::Center,
                false,
                None,
                &mut alloc,
            );
        }
        assert!(rules.lookup_tag_class("t3999", "c").is_some());
        assert!(rules.lookup_tag_class("div", "c").is_none());
    }
}

#[test]
fn epub_importer_meters_late_styles_html_class_path_work_and_empty_toc_hrefs() {
    use std::io::Write;

    let build_epub = |files: &[(&str, &[u8])]| -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            for (path, data) in files {
                zw.start_file(*path, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    };

    // 1. M3 (pins C2 metering): 10 distinct complex `<style>` blocks on a 300 KB `<html class>`
    //    must trip the 1M complex-CSS budget (10 × 300 KB = 3M > 1M) and emit the single warning.
    //    Removing `meter_complex_css` in `close_head_style` leaves 0 warnings and fails this test.
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">C2Meter</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let big_cls = format!("c0 {}", "z ".repeat(150_000));
        let mut styles = String::new();
        for i in 0..10 {
            styles.push_str(&format!(
                "<style>html.c0 .r{i} p {{ text-align: center; }}</style>"
            ));
        }
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" class="{big_cls}"><head><title>Ch</title>{styles}</head><body><p>Body</p></body></html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .expect("C2 metered import succeeds");
        assert_eq!(
            work.import_warnings
                .iter()
                .filter(
                    |w| w.contains("complex CSS alignment selector matching reached safety budget")
                )
                .count(),
            1,
            "expected complex-CSS budget warning from metered <html class> refreshes: {:?}",
            work.import_warnings
        );
    }

    // 2. H1: Repeated late `<head><style>` re-declaring a complex selector at depth 200 trips the
    //    complex-CSS budget instead of rehashing the entire ancestor stack per style.
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">H1LateStyle</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let open_divs = "<div>".repeat(200);
        let close_divs = "</div>".repeat(200);
        let late_styles = "<head><style>.a p { text-align: center; }</style></head>".repeat(1_500);
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title><style>.init p {{ text-align: center; }}</style></head><body>{open_divs}{late_styles}<p>Body</p>{close_divs}</body></html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .expect("late-style H1 import degrades cleanly");
        assert_eq!(
            work.import_warnings
                .iter()
                .filter(
                    |w| w.contains("complex CSS alignment selector matching reached safety budget")
                )
                .count(),
            1,
            "repeated late <head><style> at depth 200 must trip complex-CSS budget: {:?}",
            work.import_warnings
        );
    }

    // 3. H2 + H3 + H4: Missing `<img>` and local `<a href>` under a 1,800 B directory charge
    //    MAX_EPUB_PATH_WORK (32 MiB) and abort cleanly instead of spinning across millions of tags.
    {
        let dir = "a/".repeat(900);
        let rel = format!("{dir}ch1.xhtml");
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">PathWork</dc:title></metadata><manifest><item id="c1" href="{rel}" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#
        );
        let imgs = r#"<img src="x.png"/>"#.repeat(20_000);
        let ch_img = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Hi</p>{imgs}</body></html>"#
        );
        let img_err = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                (&format!("OEBPS/{rel}"), ch_img.as_bytes()),
            ]))
            .expect_err("20k missing <img> under 1800B dir must hit path-work budget");
        assert!(
            img_err.to_string().contains("exceeds import content limit")
                && img_err.to_string().contains("internal path resolution"),
            "{img_err}"
        );

        let anchors = r#"<a href="x.xhtml">k</a>"#.repeat(20_000);
        let ch_a = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>{anchors}</p></body></html>"#
        );
        let a_err = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                (&format!("OEBPS/{rel}"), ch_a.as_bytes()),
            ]))
            .expect_err("20k local <a> under 1800B dir must hit path-work budget");
        assert!(
            a_err.to_string().contains("exceeds import content limit")
                && a_err.to_string().contains("internal path resolution"),
            "{a_err}"
        );
    }

    // 4. H5: Empty-path `<content src="#"/>` at archive root still charges MAX_EPUB_TOC_BYTES.
    {
        let label = "L".repeat(16 * 1024);
        let contents = r##"<content src="#"/>"##.repeat(1_100);
        let ncx = format!(
            r#"<ncx><navMap><navPoint><navLabel><text>{label}</text></navLabel>{contents}</navPoint></navMap></ncx>"#
        );
        let mut content_budget = budget::ImportContentBudget::new();
        let err = parse_ncx(&ncx, "", &mut content_budget)
            .expect_err("empty-path <content src=\"#\"/> flood must hit TOC budget");
        assert!(
            err.to_string().contains("exceeds import content limit")
                && err.to_string().contains("table of contents"),
            "{err}"
        );
    }

    // 5. M1: Repeated valid `<img>` blocks with a 1,800 B asset path charge MAX_EPUB_PATH_WORK /
    //    MAX_EPUB_TEXT_BYTES cleanly instead of retaining gigabytes of cloned AssetId strings.
    {
        let png_bytes: &[u8] = &[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ];
        let dir = "d".repeat(1_800);
        let ch_rel = format!("{dir}/ch1.xhtml");
        let img_rel = format!("{dir}/i.png");
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">ImgMem</dc:title></metadata><manifest><item id="c1" href="{ch_rel}" media-type="application/xhtml+xml"/><item id="i1" href="{img_rel}" media-type="image/png"/></manifest><spine><itemref idref="c1"/></spine></package>"#
        );
        let imgs = r#"<img src="i.png"/>"#.repeat(20_000);
        let ch = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Hi</p>{imgs}</body></html>"#
        );
        let err = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                (&format!("OEBPS/{ch_rel}"), ch.as_bytes()),
                (&format!("OEBPS/{img_rel}"), png_bytes),
            ]))
            .expect_err("20k image blocks with 1800B asset path must hit import budget");
        assert!(
            err.to_string().contains("exceeds import content limit"),
            "{err}"
        );
    }

    // 6. M2: 20,000 elements each carrying 64 complex-CSS-referenced ancestor classes trip the
    //    1M complex-CSS budget (20k × 64 = 1.28M > 1M) cleanly with one warning.
    {
        let mut css = String::new();
        let mut cls_list = String::new();
        for i in 0..64 {
            css.push_str(&format!(".k{i} p {{ text-align: center; }}\n"));
            if i > 0 {
                cls_list.push(' ');
            }
            cls_list.push_str(&format!("k{i}"));
        }
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">M2Push</dc:title></metadata><manifest><item id="s" href="s.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let divs = format!(r#"<div class="{cls_list}"></div>"#).repeat(20_000);
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>{divs}<p>End</p></body></html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/s.css", css.as_bytes()),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .expect("M2 metered push_ctx import succeeds");
        assert_eq!(
            work.import_warnings
                .iter()
                .filter(
                    |w| w.contains("complex CSS alignment selector matching reached safety budget")
                )
                .count(),
            1,
            "64-class ancestor push flood must trip complex-CSS budget: {:?}",
            work.import_warnings
        );
    }

    // 7. Duplicate-attribute start tag (4,000 unique + 4,000 duplicate attrs) stays linear via
    //    `attributes().with_checks(false)`, preserves first-attribute wins, and keeps hidden
    //    detection working.
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">DupAttrs</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let mut attrs = String::from(r#"align="center" align="right""#);
        for i in 0..4_000 {
            attrs.push_str(&format!(r#" a{i}="1""#));
        }
        for i in 0..4_000 {
            attrs.push_str(&format!(r#" a{i}="2""#));
        }
        let ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><div {attrs}><p>Kept</p></div><p hidden="hidden" a0="1" a0="2">Dropped</p></body></html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .expect("duplicate-attribute start tag import succeeds linearly");
        let blocks = &work.chapter_nodes()[0].blocks;
        assert_eq!(blocks.len(), 1, "hidden paragraph must still be skipped");
        assert_eq!(blocks[0].plain_text(), "Kept");
        assert_eq!(
            blocks[0].align(),
            Some(TextAlign::Center),
            "first align attribute must win on duplicate attributes"
        );
    }
}
