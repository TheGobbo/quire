use super::*;
use crate::opf::{
    MAX_CONTAINER_TITLE_BYTES, MAX_EPUB_MANIFEST_ITEMS, MAX_EPUB_SPINE_ITEMS, parse_epub3_nav,
    parse_ncx,
};
use crate::toc_structure::{Anchor, Place, Role, TocInput, TocNode, resolve as resolve_toc};
use quire_core::importer::{budget, zip_io};
use quire_core::model::NodeKind;
use quire_core::policy::{MAX_CONTAINER_DEPTH, MAX_TOC_CONTAINERS, MAX_TOC_GROUP_LABELS};

#[test]
fn epub_importer_rejects_excessive_blocks_immediately() {
    let body = "<p>a</p>".repeat(550_000);
    let epub = build_single_chapter_epub(&body, true);
    let err = EpubImporter
        .import(&epub)
        .expect_err("550,000 paragraphs must exceed block budget");
    assert!(
        matches!(err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("500000")),
        "expected ContentLimit block limit error (never masked as DRM), got: {err}"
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
        matches!(err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
        "expected ContentLimit word limit error, got: {err}"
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
        matches!(err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
        "expected ContentLimit inline limit error, got: {err}"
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
        matches!(fn_err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
        "expected ContentLimit inline limit error from footnote pre-scan, got: {fn_err}"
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
        matches!(amp_err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
        "expected ContentLimit word limit error for footnote amplification, got: {amp_err}"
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
        matches!(spine_err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
        "expected ContentLimit node limit error for spine, got: {spine_err}"
    );

    // 2. Single-file heading-split node explosion (> 20,000 h2 chapters in one XHTML file).
    let split_body = "<h2>Ch</h2><p>Body.</p>".repeat(20_005);
    let split_epub = build_single_chapter_epub(&split_body, false);
    let split_err = EpubImporter
        .import(&split_epub)
        .expect_err("20,005 h2 heading splits must exceed node budget");
    assert!(
        matches!(split_err, ImportError::ContentLimit(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
        "expected ContentLimit node limit error for heading split, got: {split_err}"
    );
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

    // 5. Sibling `<li>` implicit close resets ancestor stack + stray `<li>` inside div.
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

    // 7. Subject-class caching keeps 12,000 normal `<p class="x">` across 120 complex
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
        warnings_besides_summary(&work_cached).is_empty(),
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
            .filter(|w| w.contains("complex CSS selector matching reached safety budget"))
            .count(),
        1,
        "expected exactly one complex CSS budget warning across multi-file spine, got {:?}",
        work_budget.import_warnings
    );
    let budget_details: Vec<_> = work_budget
        .structured_import_warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(quire_core::diagnostics::WarningDetail::EpubComplexCssBudgetReached { path }) => {
                Some(path)
            }
            _ => None,
        })
        .collect();
    assert_eq!(budget_details.len(), 1, "{:?}", work_budget.import_warnings);
    assert!(
        budget_details[0].ends_with(".xhtml"),
        "the typed warning names the chapter: {budget_details:?}"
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

    // 8. DirStack overflow past MAX_NESTING_DEPTH (256) preserves RTL context after unwinding.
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

    // 3. Repeated TOC fragment anchor cloning a capped 16 KiB NCX label trips MAX_EPUB_TEXT_BYTES.
    let big_label = "T".repeat(100_000);
    let ncx = format!(
        r#"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><navMap><navPoint id="n1" playOrder="1"><navLabel><text>{big_label}</text></navLabel><content src="ch1.xhtml#x"/></navPoint></navMap></ncx>"#
    );
    // The label is charged at every split, in the body and inside an endnotes container alike.
    for in_endnotes in [false, true] {
        let anchor = if in_endnotes {
            r#"<a id="x"/>"#
        } else {
            r#"<p id="x">a</p>"#
        };
        let frag_body = anchor.repeat(3_200);
        let frag_body = if in_endnotes {
            format!(r#"<section epub:type="endnotes">{frag_body}</section>"#)
        } else {
            frag_body
        };
        let frag_ch1 = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Frag</title></head><body>{frag_body}</body></html>"#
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
            "expected text byte budget error (in endnotes: {in_endnotes}), got: {frag_err}"
        );
    }

    // 4. Complex alignment rules from a manifest `.css` stylesheet combine cleanly with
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

    // 1. Shared manifest ComplexCssRuleCache across 2,200 spine itemrefs × 500 complex rules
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
            !work
                .import_warnings
                .iter()
                .any(|w| w.contains("complex CSS selector matching reached safety budget")),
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

    // 2. `<a epub:type="noteref">` inside `<figure><figcaption>` keeps FigureState depth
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

    // 3. `<html class="centered">` is visible to `<head><style>` complex selectors once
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
            warnings_besides_summary(&work).is_empty(),
            "non-complex <style> blocks must not re-tokenise <html class> or trip budget: {:?}",
            work.import_warnings
        );
        assert_eq!(
            work.chapter_nodes()[0].blocks[0].align(),
            Some(TextAlign::Center)
        );
    }

    // 4. Import warning log bounds per-item warnings to MAX_IMPORT_WARNINGS (+ omission note)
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
        // The structure summary is a book-level summary, outside the per-item cap.
        assert_eq!(
            warnings_besides_summary(&work).len(),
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

    // 5. A corrupted (bad-CRC) 2 MiB image referenced 200 times (400 MiB > 256 MiB total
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

    // 6. Spine/manifest caps (including duplicate ids), long-path
    //    caps, NCX TOC byte budget, end-to-end spine-work budget, bounded XML parse errors, and
    //    O(log N) tag.class lookup.
    {
        let mut warnings = budget::ImportWarningLog::new();
        let mut big_spine = String::new();
        for _ in 0..(MAX_EPUB_SPINE_ITEMS + 1) {
            big_spine.push_str(r#"<itemref idref="c1"/>"#);
        }
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>BigSpine</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{big_spine}</spine></package>"#
        );
        let err = parse_opf(
            &opf,
            "OEBPS",
            &mut budget::ImportContentBudget::new(),
            &mut warnings,
        )
        .err()
        .expect("oversized spine must be rejected");
        assert!(err.to_string().contains("spine itemrefs"), "{err}");

        // Repeated id="x" must still count toward MAX_EPUB_MANIFEST_ITEMS.
        let dup_items = r#"<item id="x" href="a.png" media-type="image/png"/>"#
            .repeat(MAX_EPUB_MANIFEST_ITEMS + 1);
        let dup_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>{dup_items}</manifest><spine/></package>"#
        );
        let dup_err = parse_opf(
            &dup_opf,
            "OEBPS",
            &mut budget::ImportContentBudget::new(),
            &mut warnings,
        )
        .err()
        .expect("duplicate-id manifest flood must be rejected");
        assert!(dup_err.to_string().contains("manifest items"), "{dup_err}");

        // Manifest item resolving past MAX_EPUB_PATH_BYTES is rejected.
        let long_href = format!("{}.xhtml", "d".repeat(budget::MAX_IMPORT_PATH_BYTES + 10));
        let long_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="c1" href="{long_href}" media-type="application/xhtml+xml"/></manifest><spine/></package>"#
        );
        let path_err = parse_opf(
            &long_opf,
            "OEBPS",
            &mut budget::ImportContentBudget::new(),
            &mut warnings,
        )
        .err()
        .expect("oversized manifest path must be rejected");
        assert!(path_err.to_string().contains("archive path"), "{path_err}");

        // OPF metadata caps truncate huge title and cap authors at 256.
        let huge_title = "T".repeat(32 * 1024);
        let creators = "<dc:creator>Author</dc:creator>".repeat(300);
        let meta_opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>{huge_title}</dc:title>{creators}</metadata><manifest/><spine/></package>"#
        );
        let meta_parsed = parse_opf(
            &meta_opf,
            "OEBPS",
            &mut budget::ImportContentBudget::new(),
            &mut warnings,
        )
        .unwrap();
        assert!(meta_parsed.metadata.title.len() <= 16 * 1024);
        assert_eq!(meta_parsed.metadata.authors.len(), 256);

        // NCX TOC byte budget.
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

        // End-to-end spine path work budget via EpubImporter::import (10,000 × 1,800 B = 18 MiB > 16 MiB).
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

        // Malformed XML with a 100 KB mismatched tag name produces a bounded parse error (<= 600 B).
        let huge_tag = "x".repeat(100_000);
        let bad_opf = format!("<package><{huge_tag}></mismatch></package>");
        let parse_err = parse_opf(
            &bad_opf,
            "OEBPS",
            &mut budget::ImportContentBudget::new(),
            &mut warnings,
        )
        .err()
        .expect("mismatched XML tag must error");
        assert!(
            parse_err.to_string().len() <= 600,
            "XML parse error must stay bounded, got {} bytes",
            parse_err.to_string().len()
        );

        // BTreeMap-backed tag.class lookup handles thousands of distinct tags on one class.
        let mut rules = css::CssRules::default();
        let mut alloc = css::OriginAllocator::new();
        for i in 0..4_000 {
            rules.insert_tag_class(
                format!("t{i}"),
                "c".into(),
                css::CssAlignValue::Center,
                (false, 1, i),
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

    // 1. Complex-CSS metering: 10 distinct complex `<style>` blocks on a 300 KB `<html class>`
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
                .filter(|w| w.contains("complex CSS selector matching reached safety budget"))
                .count(),
            1,
            "expected complex-CSS budget warning from metered <html class> refreshes: {:?}",
            work.import_warnings
        );
    }

    // 2. Late `<head><style>` inside `<body>` is ignored cleanly (zero complex-CSS work, no
    //    style leakage), while repeated `<head><style>` at depth 200 without `<body>` still trips
    //    the complex-CSS budget instead of rehashing the entire ancestor stack per style.
    {
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">H1LateStyle</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let open_divs = "<div>".repeat(200);
        let close_divs = "</div>".repeat(200);
        let late_styles = "<head><style>.a p { text-align: center; }</style></head>".repeat(1_500);
        let ch_in_body = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title><style>.init p {{ text-align: center; }}</style></head><body>{open_divs}{late_styles}<p>Body</p>{close_divs}</body></html>"#
        );
        let work_body = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch_in_body.as_bytes()),
            ]))
            .expect("late <head> inside <body> is ignored cleanly");
        assert!(
            warnings_besides_summary(&work_body).is_empty(),
            "late <head> inside <body> must not run style rehashes: {:?}",
            work_body.import_warnings
        );

        let ch_bodyless = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title><style>.init p {{ text-align: center; }}</style></head>{open_divs}{late_styles}<p>Body</p>{close_divs}</html>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch_bodyless.as_bytes()),
            ]))
            .expect("bodyless late-style import degrades cleanly");
        assert_eq!(
            work.import_warnings
                .iter()
                .filter(|w| w.contains("complex CSS selector matching reached safety budget"))
                .count(),
            1,
            "repeated bodyless late <head><style> at depth 200 must trip complex-CSS budget: {:?}",
            work.import_warnings
        );
    }

    // 3. Missing `<img>` and local `<a href>` under a 1,800 B directory charge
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

    // 4. Empty-path `<content src="#"/>` at archive root still charges MAX_EPUB_TOC_BYTES.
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

    // 5. Repeated valid `<img>` blocks with a 1,800 B asset path charge MAX_EPUB_PATH_WORK /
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

    // 6. 20,000 elements each carrying 64 complex-CSS-referenced ancestor classes trip the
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
            .expect("metered push_ctx import succeeds");
        assert_eq!(
            work.import_warnings
                .iter()
                .filter(|w| w.contains("complex CSS selector matching reached safety budget"))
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

#[test]
fn xml_element_budget_ncx_whitespace_collapse_and_bounded_stack_mismatches() {
    // 1. XML element-count budget rejects empty-tag `<span/>` floods that emit zero blocks/words.
    {
        let mut content_budget = budget::ImportContentBudget::new();
        for _ in 0..budget::MAX_IMPORT_XML_ELEMENTS {
            content_budget.add_xml_element().unwrap();
        }
        let err = content_budget
            .add_xml_element()
            .expect_err("element past MAX_IMPORT_XML_ELEMENTS must fail");
        assert!(err.to_string().contains("XML elements"), "{err}");

        // End to end, the limit is the documented one. The footnote scan and the section parser
        // both read every element of a chapter, and the element is charged once: a chapter with
        // more than half the limit imports, and one past the limit is rejected. Half of the
        // flood is empty tags and half is start tags, so both kinds have to be charged.
        let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">TagBomb</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
        let import_flood = |elements: usize| {
            let spans = "<s/><i></i>".repeat(elements / 2);
            let ch1 = format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>{spans}<p>Hi</p></body></html>"#
            );
            EpubImporter.import(&build_epub(&[
                ("OEBPS/content.opf", opf),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
        };
        let work = import_flood(budget::MAX_IMPORT_XML_ELEMENTS / 2 + 100)
            .expect("a chapter under the element limit imports");
        assert_eq!(work.tree[0].blocks[0].plain_text(), "Hi");
        let err = import_flood(budget::MAX_IMPORT_XML_ELEMENTS + 100)
            .expect_err("empty-tag flood must trip MAX_IMPORT_XML_ELEMENTS");
        assert!(err.to_string().contains("XML elements"), "{err}");

        // The OPF, NCX, and Nav parsers charge their own elements, start tags and empty tags
        // alike. With one element left in the budget, a second element is one too many.
        let nearly_spent = || {
            let mut content_budget = budget::ImportContentBudget::new();
            for _ in 0..budget::MAX_IMPORT_XML_ELEMENTS - 1 {
                content_budget.add_xml_element().unwrap();
            }
            content_budget
        };
        let package_open = r#"<package version="3.0" xmlns="http://www.idpf.org/2007/opf">"#;
        for opf_xml in [
            format!("{package_open}<manifest></manifest></package>"),
            format!("{package_open}<manifest/></package>"),
        ] {
            let mut warnings = budget::ImportWarningLog::new();
            let err = parse_opf(&opf_xml, "OEBPS", &mut nearly_spent(), &mut warnings)
                .err()
                .unwrap_or_else(|| panic!("OPF must charge its elements: {opf_xml}"));
            assert!(err.to_string().contains("XML elements"), "{err}");
        }
        for ncx_xml in ["<ncx><navMap></navMap></ncx>", "<ncx><navMap/></ncx>"] {
            let err = parse_ncx(ncx_xml, "OEBPS", &mut nearly_spent())
                .err()
                .unwrap_or_else(|| panic!("NCX must charge its elements: {ncx_xml}"));
            assert!(err.to_string().contains("XML elements"), "{err}");
        }
        for nav_xml in ["<html><body></body></html>", "<html><body/></html>"] {
            let err = parse_epub3_nav(nav_xml, "OEBPS", &mut nearly_spent())
                .err()
                .unwrap_or_else(|| panic!("Nav must charge its elements: {nav_xml}"));
            assert!(err.to_string().contains("XML elements"), "{err}");
        }
        // `container.xml` and `encryption.xml` charge their elements too.
        let drm_epub = build_single_chapter_epub("<p>Hi</p>", true);
        let mut archive = zip::ZipArchive::new(Cursor::new(drm_epub.as_slice())).unwrap();
        let mut warnings = budget::ImportWarningLog::new();
        let zip_index = zip_io::ZipIndex::build(&archive, &mut warnings).unwrap();
        let mut zip_budget = zip_io::ZipBudget::new();
        let err = opf::parse_container_opf_path(
            &mut archive,
            &zip_index,
            &mut zip_budget,
            &mut nearly_spent(),
            &mut warnings,
        )
        .expect_err("container.xml must charge its elements");
        assert!(err.to_string().contains("XML elements"), "{err}");
        let err = opf::check_drm_encryption(
            &mut archive,
            &zip_index,
            &mut zip_budget,
            &mut nearly_spent(),
            &mut warnings,
        )
        .expect_err("encryption.xml must charge its elements");
        assert!(err.to_string().contains("XML elements"), "{err}");
    }

    // 2. NCX repeated whitespace in `<text>` never truncates the real title and alternating
    //    whitespace `<text>` / `<content>` runs stay strictly linear.
    {
        let leading_ws = "   \n\t ".repeat(10_000);
        let repeated_ws = "   \t\n ".repeat(5_000);
        let mut ncx = format!(
            r#"<ncx><navMap><navPoint><navLabel><text>{leading_ws}Chapter{repeated_ws}One</text></navLabel><content src="c1.xhtml"/>"#
        );
        for i in 0..500 {
            ncx.push_str(&format!(
                r#"<navLabel><text>   </text></navLabel><content src="c{i}.xhtml"/>"#
            ));
        }
        ncx.push_str("</navPoint></navMap></ncx>");
        let mut content_budget = budget::ImportContentBudget::new();
        let toc = parse_ncx(&ncx, "OEBPS", &mut content_budget).unwrap();
        assert_eq!(toc.len(), 501);
        assert_eq!(toc[0].label, "Chapter One");
        assert_eq!(toc[500].label, "Chapter One");
    }

    // 3. End tags that name no open element leave the alignment and direction stacks intact.
    //    quick-xml pairs each `</section>` with the `<span>` before it, so the document parses
    //    while every close misses the tag index. The 4,000 `<span>` frames this leaves open
    //    overflow the stacks, whose size cap `xhtml::align::tests` asserts directly.
    {
        let open_divs = "<div>".repeat(200);
        let close_divs = "</div>".repeat(200);
        let mismatched = "<span></section>".repeat(4_000);
        let body = format!(
            r#"<div dir="rtl" style="text-align: center">{open_divs}{mismatched}<p style="text-align: end">Inside</p>{close_divs}</div><p style="text-align: end">Outside</p>"#
        );
        let blocks = import_chapter_blocks(&body);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0].align(),
            Some(TextAlign::Left),
            "RTL end inside nested divs -> Left"
        );
        assert_eq!(
            blocks[1].align(),
            Some(TextAlign::Right),
            "LTR end outside -> Right"
        );
    }

    // 4. Past the 256-frame cap, a closed `<p>` releases exactly one overflow slot. Releasing
    //    two would close the outer `dir="rtl"` container 45 `</div>` tags early.
    {
        let open_divs = "<div>".repeat(300);
        let paragraphs = "<p>Deep</p>".repeat(50);
        let close_divs = "</div>".repeat(299);
        let body = format!(
            r#"<div dir="rtl">{open_divs}{paragraphs}{close_divs}<p style="text-align: end">Still inside</p></div></div><p style="text-align: end">Outside</p>"#
        );
        let blocks = import_chapter_blocks(&body);
        let by_text = |needle: &str| {
            blocks
                .iter()
                .find(|b| b.plain_text() == needle)
                .unwrap_or_else(|| panic!("missing {needle:?}"))
        };
        assert_eq!(by_text("Still inside").align(), Some(TextAlign::Left));
        assert_eq!(by_text("Outside").align(), Some(TextAlign::Right));
    }
}

#[test]
fn epub3_nav_group_labels_and_toc_containers_stay_within_their_caps() {
    let mut nav = String::from(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol>"#,
    );
    let long_title = format!("{}Z", "é".repeat(300));
    let groups = MAX_TOC_GROUP_LABELS + 200;
    for i in 0..groups {
        nav.push_str(&format!(
            "<li><span epub:type=\"part\">P{i} {long_title}</span><ol><li><a href=\"c{i}.xhtml\">C{i}</a></li></ol></li>"
        ));
    }
    nav.push_str("</ol></nav></body></html>");

    let mut content_budget = budget::ImportContentBudget::new();
    let toc = parse_epub3_nav(&nav, "OEBPS", &mut content_budget).expect("capped nav must parse");
    let labels: Vec<_> = toc.entries.iter().filter(|e| e.link.is_none()).collect();
    assert_eq!(labels.len(), MAX_TOC_GROUP_LABELS);
    assert_eq!(toc.labels_over_limit, groups - MAX_TOC_GROUP_LABELS);
    assert!(
        labels
            .iter()
            .all(|e| e.label.len() <= MAX_CONTAINER_TITLE_BYTES)
    );
    assert_eq!(toc.entries.len(), MAX_TOC_GROUP_LABELS + groups);
    // Each link hangs under its group label until the labels run out.
    assert_eq!(toc.entries[1].parent, Some(0));
    assert_eq!(toc.entries.last().map(|e| e.parent), Some(None));

    // The structure rules open at most `MAX_TOC_CONTAINERS` containers, however many groups.
    let nodes: Vec<TocNode> = toc
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| TocNode {
            parent: e.parent,
            anchor: if e.link.is_some() {
                Anchor::At {
                    file: i,
                    place: Place::Offset {
                        offset: 0,
                        prose_before: 0,
                    },
                }
            } else {
                Anchor::Label
            },
            nav_kind: e.nav_kind,
            target_kind: None,
            matter: false,
            boilerplate: false,
            inferred_front_matter: false,
        })
        .collect();
    let structure = resolve_toc(
        &TocInput {
            nodes: &nodes,
            file_prose: &HashMap::new(),
        },
        quire_core::importer::StructurePolicy::Auto,
    );
    assert_eq!(
        structure.containers.len(),
        MAX_TOC_CONTAINERS.min(MAX_TOC_GROUP_LABELS)
    );
    assert!(
        structure
            .roles
            .iter()
            .all(|r| !matches!(r, Role::InText | Role::Dangling | Role::Alias))
    );
    assert_eq!(
        structure.entries_over_limit,
        MAX_TOC_GROUP_LABELS.saturating_sub(MAX_TOC_CONTAINERS)
    );

    // Containers nested past `MAX_CONTAINER_DEPTH` become plain nodes, each one counted.
    let extra = 3;
    let mut nested: Vec<TocNode> = (0..MAX_CONTAINER_DEPTH + extra)
        .map(|i| TocNode {
            parent: i.checked_sub(1),
            anchor: Anchor::Label,
            nav_kind: Some(NodeKind::Part),
            target_kind: None,
            matter: false,
            boilerplate: false,
            inferred_front_matter: false,
        })
        .collect();
    nested.push(TocNode {
        parent: Some(nested.len() - 1),
        anchor: Anchor::At {
            file: 0,
            place: Place::Offset {
                offset: 0,
                prose_before: 0,
            },
        },
        nav_kind: None,
        target_kind: None,
        matter: false,
        boilerplate: false,
        inferred_front_matter: false,
    });
    let deep = resolve_toc(
        &TocInput {
            nodes: &nested,
            file_prose: &HashMap::new(),
        },
        quire_core::importer::StructurePolicy::Auto,
    );
    assert_eq!(deep.containers.len(), MAX_CONTAINER_DEPTH);
    assert_eq!(deep.entries_over_limit, extra);
}

#[test]
fn seeded_xhtml_nesting_never_panics_and_preserves_outer_direction() {
    use quire_core::testkit::run_seeded;

    const MALFORMED_FRAGMENTS: &[&str] = &[
        "<div>",
        "</div>",
        "<span>",
        "</span>",
        "<p>Alpha</p>",
        "<p><em>Beta</em> <strong>Gamma</strong></p>",
        "<blockquote><p>Quote</p></blockquote>",
        "<br/>",
        "</section>",
        "<div dir=\"rtl\"><p>Rtl</p></div>",
        "<section>",
    ];
    const CONTAINERS: &[&str] = &["div", "section", "blockquote"];

    run_seeded("epub_xhtml_nesting", 16, |_seed, rng| {
        // 1. Arbitrary malformed fragments must either parse cleanly or return Err, never panic.
        let mut malformed = String::new();
        for _ in 0..(8 + rng.range(24)) {
            malformed.push_str(rng.choose(MALFORMED_FRAGMENTS));
        }
        let epub = build_single_chapter_epub(&malformed, false);
        let _ = EpubImporter.import(&epub);

        // 2. Balanced randomized nesting inside an RTL container must preserve outer LTR alignment.
        let mut balanced = String::from("<div dir=\"rtl\">");
        let mut stack: Vec<&str> = Vec::new();
        for _ in 0..(8 + rng.range(20)) {
            if stack.len() < 8 && rng.bool_pct(45) {
                let tag = *rng.choose(CONTAINERS);
                balanced.push_str(&format!("<{tag}>"));
                stack.push(tag);
            } else if !stack.is_empty() && rng.bool_pct(45) {
                let tag = stack.pop().unwrap();
                balanced.push_str(&format!("</{tag}>"));
            } else {
                balanced.push_str("<p><em>Prose</em> item.</p>");
            }
        }
        while let Some(tag) = stack.pop() {
            balanced.push_str(&format!("</{tag}>"));
        }
        balanced.push_str("</div><p style=\"text-align: end\">TailMarker</p>");
        let blocks = import_chapter_blocks(&balanced);
        let tail = blocks
            .iter()
            .find(|b| b.plain_text() == "TailMarker")
            .unwrap_or_else(|| panic!("parser lost trailing content for body={balanced:?}"));
        assert_eq!(
            tail.align(),
            Some(TextAlign::Right),
            "outer LTR text-align:end drifted after balanced RTL nesting"
        );
    });
}

/// A chapter document with `head` inside its `<head>` and `body` inside its `<body>`.
fn hostile_doc(head: &str, body: &str) -> String {
    format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title>{head}</head><body>{body}</body></html>"#
    )
}

/// An EPUB of one chapter, `xhtml`, whose NCX points one entry at each fragment in `toc`.
fn hostile_epub(xhtml: &str, toc: &[&str]) -> Vec<u8> {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Hostile</dc:title><dc:language>en</dc:language></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="c1"/></spine></package>"#;
    let nav_points: String = std::iter::once("ch1.xhtml".to_string())
        .chain(toc.iter().map(|id| format!("ch1.xhtml#{id}")))
        .map(|src| {
            format!(
                r#"<navPoint><navLabel><text>Entry</text></navLabel><content src="{src}"/></navPoint>"#
            )
        })
        .collect();
    let ncx = format!("<ncx><navMap>{nav_points}</navMap></ncx>");
    build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/toc.ncx", ncx.as_bytes()),
        ("OEBPS/ch1.xhtml", xhtml.as_bytes()),
    ])
}

/// Every piece of work an import does on one chapter is bounded by a constant times something
/// the import budget charges, so import time grows linearly with each shape that hostile input
/// can repeat: building the tree, reopening formatting, indexing notes, and lowering.
#[test]
fn import_time_grows_linearly_with_every_hostile_shape() {
    use std::time::{Duration, Instant};

    const NOTE_REF: &str = r##"<p id="r">x<a epub:type="noteref" href="#n">1</a></p>"##;
    /// A name, the TOC fragments that split the chapter, and the chapter at size `n`.
    type Shape = (&'static str, &'static [&'static str], fn(usize) -> String);
    let shapes: &[Shape] = &[
        ("deep stray row groups", &[], |n| {
            hostile_doc("", &format!("<p>x</p>{}", "<tbody>".repeat(n)))
        }),
        ("open spans, then rules", &[], |n| {
            hostile_doc(
                "",
                &format!("<p>x</p>{}{}", "<span>".repeat(n), "<hr/>".repeat(n)),
            )
        }),
        ("open spans, then unmatched end tags", &[], |n| {
            hostile_doc(
                "",
                &format!("<p>x{}{}</p>", "<span>".repeat(n), "</q>".repeat(n)),
            )
        }),
        (
            "end tags past every open element and after the document",
            &[],
            |n| {
                let stray = "</div></p></span>".repeat(n);
                format!(
                    "{}{stray}<p>y</p>{stray}",
                    hostile_doc("", &format!("<p>x</p>{stray}"))
                )
            },
        ),
        ("a head, then html start tags", &[], |n| {
            format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head>{}<p>x</p>"#,
                "<html>".repeat(n)
            )
        }),
        ("character references, plain and styled", &[], |n| {
            let refs = "&lt;a&amp;".repeat(n);
            hostile_doc("", &format!("<p>{refs}</p><p><em>{refs}</em></p>"))
        }),
        ("character references on one preformatted line", &[], |n| {
            hostile_doc("", &format!("<pre>{}</pre>", "&lt;a&amp;".repeat(n)))
        }),
        ("character references on one pre-wrap line", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r#"<p style="white-space:pre-wrap">{}</p>"#,
                    "&lt;a&amp;".repeat(n)
                ),
            )
        }),
        ("styled runs on one preserved line", &[], |n| {
            let runs = "<b>a</b><span>&lt;</span>\t".repeat(n);
            hostile_doc(
                "",
                &format!(r#"<pre>{runs}</pre><p style="white-space:pre-wrap">{runs}</p>"#),
            )
        }),
        ("every formatting name reopened in many blocks", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r#"<p><b><i><em><strong><sup><sub><a href="ch2.xhtml">a</p>{}"#,
                    "<p>b</p>".repeat(n)
                ),
            )
        }),
        (
            "a long style on formatting reopened in many blocks",
            &[],
            |n| {
                hostile_doc(
                    "",
                    &format!(
                        r#"<p><em style="{}">a</p>{}"#,
                        "x:y;".repeat(n),
                        "<p>b</p>".repeat(n)
                    ),
                )
            },
        ),
        ("a long href on a link reopened in many blocks", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r#"<p><a href="{}.xhtml">a</p>{}"#,
                    "a".repeat(40 * n),
                    "<p>b</p>".repeat(n)
                ),
            )
        }),
        ("a resolving link reopened in many blocks", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r#"<p><a href="{}ch1.xhtml">a</p>{}"#,
                    "./".repeat(n),
                    "<p>b</p>".repeat(n)
                ),
            )
        }),
        (
            "a long class under complex rules, reopened in many blocks",
            &[],
            |n| {
                hostile_doc(
                    "<style>.a .b { text-align: center }</style>",
                    &format!(
                        r#"<div class="a"><p><em class="{}b">a</p>{}</div>"#,
                        "c ".repeat(4 * n),
                        "<p>b</p>".repeat(n)
                    ),
                )
            },
        ),
        (
            "a long class under complex font rules, reopened in a note and in the text",
            &[],
            |n| {
                hostile_doc(
                    "<style>.a .b { font-style: italic } .b { font-weight: bold }</style>",
                    &format!(
                        r#"{NOTE_REF}<div class="a"><p><em class="{0}b">a</p>{1}</div><aside epub:type="footnote" id="n"><p><em class="{0}b">a</p>{1}</aside>"#,
                        "c ".repeat(4 * n),
                        "<p>b</p>".repeat(n)
                    ),
                )
            },
        ),
        // Each block leads back to the last reference and answers none of them, so each is looked
        // up against all.
        ("blocks that share the id every reference names", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r##"{}<p>Text<sup><a id="last" href="#n">1</a></sup>.</p>{}"##,
                    r##"<p>Text<sup><a href="#n">1</a></sup>.</p>"##.repeat(8 * n),
                    r##"<p id="n"><a href="#last">2</a> Another marker.</p>"##.repeat(8 * n)
                ),
            )
        }),
        ("blocks under a notes heading that share one id", &[], |n| {
            let references: String = (0..8 * n)
                .map(|i| format!(r##"<p>Text<sup><a href="#n">{i}</a></sup>.</p>"##))
                .collect();
            hostile_doc(
                "",
                &format!(
                    "{references}<h2>Notes</h2>{}",
                    r##"<p id="n">x. Another marker.</p>"##.repeat(8 * n)
                ),
            )
        }),
        (
            "links back into other files between the words of a note",
            &[],
            |n| {
                hostile_doc(
                    "",
                    &format!(
                    r##"{NOTE_REF}<aside epub:type="footnote" id="n">Note.{}</aside>"##,
                    r##" [<a epub:type="backlink" href="#r">^</a>] <a href="ch2.xhtml#r">↩</a>"##
                        .repeat(n)
                ),
                )
            },
        ),
        ("whitespace a note gathers across many blocks", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r#"{NOTE_REF}<aside epub:type="footnote" id="n">{}Note.</aside>"#,
                    "&#160;&#x3000;<p></p><em> </em>".repeat(n)
                ),
            )
        }),
        ("links before a note's text", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r##"{NOTE_REF}<aside epub:type="footnote" id="n">{}{}Note.</aside>"##,
                    "<em> </em>".repeat(n),
                    r##"<a epub:type="backlink" href="#r">^</a><a href="#r"> </a>"##.repeat(n)
                ),
            )
        }),
        (
            "removed links in a note that is cited many times",
            &[],
            |n| {
                hostile_doc(
                    "",
                    &format!(
                        r##"{}<aside epub:type="footnote" id="n">Note.{}</aside>"##,
                        r##"<p id="r">x<a epub:type="noteref" href="#n">1</a></p>"##.repeat(n),
                        r##" <a epub:type="backlink" href="#r">^</a>"##.repeat(n)
                    ),
                )
            },
        ),
        (
            "empty anchors between empty sections with an id",
            &[],
            |n| {
                hostile_doc(
                    "",
                    &format!(
                        r#"<p>x</p>{}"#,
                        r#"<a id="a"></a><section id="s"></section>"#.repeat(48 * n)
                    ),
                )
            },
        ),
        ("links back to a paragraph full of pictures", &[], |n| {
            hostile_doc(
                "",
                &format!(
                    r##"<p id="p">{}</p>{}"##,
                    r##"x<input/><sup><a href="#n">1</a></sup>"##.repeat(4 * n),
                    r##"<p id="n"><a href="#p">2</a> Another marker.</p>"##.repeat(4 * n)
                ),
            )
        }),
        ("groups of notes in one container", &[], |n| {
            let groups: String = (0..n)
                .map(|i| {
                    format!(
                        r##"<h2>A</h2><h3>B</h3><p id="r{i}">x<a epub:type="noteref" href="#n{i}">1</a></p><h3>C</h3><aside epub:type="footnote" id="n{i}">Note.</aside>"##
                    )
                })
                .collect();
            hostile_doc(
                "",
                &format!(r#"<h1>Notes</h1><section epub:type="endnotes">{groups}</section>"#),
            )
        }),
        ("comments between the names of a stylesheet", &[], |n| {
            let css = format!(".a/**/b{} {{ font: x/**/y; }}", "/**/.c".repeat(8 * n));
            hostile_doc(&format!("<style>{css}</style>"), "<p>x</p>")
        }),
        ("font values of nothing but separators", &[], |n| {
            let value = "/,".repeat(8 * n);
            hostile_doc(
                &format!(
                    "<style>{}</style>",
                    format!(".a {{ font: {value}; font-style: {value} }}").repeat(8)
                ),
                &format!(
                    r#"<p class="a" style="font: 1em {}">x</p>"#,
                    "a,".repeat(8 * n)
                ),
            )
        }),
        (
            "a TOC anchor repeated in an endnotes container",
            &["e"],
            |n| {
                hostile_doc(
                    "",
                    &format!(
                        r#"<p>x</p><section epub:type="endnotes">{}</section>"#,
                        r#"<a id="e"/><p>Note.</p>"#.repeat(n)
                    ),
                )
            },
        ),
    ];
    const N: usize = 350;
    let best_time = |toc: &[&str], xhtml: String| {
        let epub = hostile_epub(&xhtml, toc);
        (0..3)
            .map(|_| {
                let started = Instant::now();
                EpubImporter
                    .import(&epub)
                    .unwrap_or_else(|err| panic!("import failed: {err:?}"));
                started.elapsed()
            })
            .min()
            .unwrap()
    };
    for &(name, toc, chapter) in shapes {
        let small = best_time(toc, chapter(N));
        let large = best_time(toc, chapter(8 * N));
        // Linear work takes about eight times as long, quadratic work about sixty-four.
        assert!(
            large < small * 24 + Duration::from_millis(15),
            "{name}: 8x the input took {large:?} against {small:?}"
        );
    }
}

/// Preserved whitespace expands to one stored character per column a tab reaches: an ordinary
/// space in a `<pre>`, a two-byte no-break space in prose under `pre-wrap`. A source under the text
/// limit can so store many times its size. Every expanded byte is charged before it is stored: a
/// block whose expansion passes the limit fails with the content limit, at a line's start
/// (indentation) and inside a line alike, and a small block still imports.
#[test]
fn preformatted_whitespace_expansion_is_charged_before_it_is_stored() {
    let tabs = "\t".repeat(budget::MAX_IMPORT_TEXT_BYTES / 8 + 1);
    for (open, close) in [
        ("<pre>", "</pre>"),
        (r#"<p style="white-space: pre-wrap">"#, "</p>"),
    ] {
        for (lead, tail) in [("", "x"), ("x", "y")] {
            let html = format!("{open}{lead}{tabs}{tail}{close}");
            let err = EpubImporter
                .import(&build_single_chapter_epub(&html, false))
                .expect_err("the expansion passes the text limit");
            assert!(
                matches!(err, ImportError::ContentLimit(_)),
                "{open} {err:?}"
            );
        }
    }
    let text = |html: &str| -> String {
        import_chapter_blocks(html)
            .iter()
            .map(Block::plain_text)
            .collect()
    };
    let code = text("<pre>\tx\ty</pre>");
    assert_eq!(code, format!("{}x{}y", " ".repeat(8), " ".repeat(7)));
    let prose = text("<p style=\"white-space: pre-wrap\">\tx\ty</p>");
    assert_eq!(prose.matches('\u{a0}').count(), 8 + 6, "{prose:?}");
}

/// Finding the entry a TOC item hangs under costs the same however deep the TOC nests: reading
/// an NCX whose many `content` elements sit under a deep chain of `navPoint`s without one, and
/// resolving entries that come before every entry of the deep chain they nest in, which makes
/// each hang beside the whole chain. Time grows linearly with both depth and breadth.
#[test]
fn toc_parent_lookup_time_grows_linearly_with_nesting_depth() {
    use std::time::{Duration, Instant};

    fn deep_empty_ncx(n: usize) {
        let ncx = format!(
            "<ncx><navMap>{}{}{}</navMap></ncx>",
            "<navPoint>".repeat(n),
            r#"<content src="ch1.xhtml"/>"#.repeat(n),
            "</navPoint>".repeat(n)
        );
        let entries = parse_ncx(&ncx, "OEBPS", &mut budget::ImportContentBudget::new())
            .expect("a deep NCX parses");
        assert_eq!(entries.len(), n);
        assert!(entries.iter().all(|e| e.parent.is_none()));
    }

    fn children_before_a_deep_chain(n: usize) {
        let at = |file: usize, offset: u32| Anchor::At {
            file,
            place: Place::Offset {
                offset,
                prose_before: 0,
            },
        };
        let node = |parent: Option<usize>, anchor: Anchor| TocNode {
            parent,
            anchor,
            nav_kind: None,
            target_kind: None,
            matter: false,
            boilerplate: false,
            inferred_front_matter: false,
        };
        let mut nodes: Vec<TocNode> = (0..n)
            .map(|i| node(i.checked_sub(1), at(1, i as u32)))
            .collect();
        nodes.extend((0..n).map(|i| node(Some(n - 1), at(0, i as u32))));
        let structure = resolve_toc(
            &TocInput {
                nodes: &nodes,
                file_prose: &HashMap::new(),
            },
            quire_core::importer::StructurePolicy::Auto,
        );
        // Each child comes before the whole chain, so it hangs beside the chain's root.
        assert_eq!(structure.depth_counts[0], n + 1);
    }

    /// A named input shape, built and imported at the given size.
    type Shape = (&'static str, fn(usize));
    let shapes: &[Shape] = &[
        (
            "contents under a deep chain of empty navPoints",
            deep_empty_ncx,
        ),
        (
            "children that come before a deep chain",
            children_before_a_deep_chain,
        ),
    ];
    const N: usize = 1_400;
    let best_time = |shape: fn(usize), n: usize| {
        (0..3)
            .map(|_| {
                let started = Instant::now();
                shape(n);
                started.elapsed()
            })
            .min()
            .unwrap()
    };
    for &(name, shape) in shapes {
        let small = best_time(shape, N);
        let large = best_time(shape, 8 * N);
        // Linear work takes about eight times as long, quadratic work about sixty-four.
        assert!(
            large < small * 24 + Duration::from_millis(15),
            "{name}: 8x the input took {large:?} against {small:?}"
        );
    }
}

fn xml_elements(budget: &budget::ImportContentBudget) -> usize {
    let debug = format!("{budget:?}");
    let rest = &debug[debug.find("xml_elements: ").expect("a counted field") + 14..];
    rest[..rest.find(',').unwrap()].parse().unwrap()
}

/// However many notes a file outside the reading order prints, and however far apart the links that
/// name them are, the file is read, built, and charged once.
#[test]
fn a_file_outside_the_reading_order_is_charged_once_for_all_its_notes() {
    use quire_core::importer::{ImportContext, StructurePolicy};

    const NOTES: usize = 300;
    let page = |body: String| {
        format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head><body>{body}</body></html>"#
        )
    };
    // Each note names the one after it, in its own file or in the other. The same books with links
    // that lead nowhere print the first note only.
    let notes = |file: usize, crosses: bool, is_chain: bool| -> String {
        (0..NOTES)
            .filter(|i| !crosses || i % 2 == file)
            .map(|i| {
                let target = match crosses {
                    true => format!("n{}.xhtml", 1 - file),
                    false => format!("n{file}.xhtml"),
                };
                let id = if is_chain { i + 1 } else { NOTES + 9 };
                format!(
                    r##"<aside epub:type="footnote" id="n{i:03}"><pre>{i}</pre><a epub:type="noteref" href="{target}#n{id:03}">*</a></aside>"##
                )
            })
            .collect()
    };
    let opf = r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Chain</dc:title><dc:language>en</dc:language></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="n0" href="n0.xhtml" media-type="application/xhtml+xml"/><item id="n1" href="n1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;
    for crosses in [false, true] {
        let [chain, alone] = [true, false].map(|is_chain| {
            let chapter = page(
                r##"<p>Text<a epub:type="noteref" href="n0.xhtml#n000">1</a><a epub:type="noteref" href="n1.xhtml#x">2</a>.</p>"##.into(),
            );
            let files = [0, 1].map(|file| page(notes(file, crosses, is_chain)));
            let epub = build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/a.xhtml", chapter.as_bytes()),
                ("OEBPS/n0.xhtml", files[0].as_bytes()),
                ("OEBPS/n1.xhtml", files[1].as_bytes()),
            ]);
            let mut content_budget = budget::ImportContentBudget::new();
            let mut zip_budget = zip_io::ZipBudget::new();
            let work = EpubImporter
                .import_with_context(
                    &epub,
                    &mut ImportContext {
                        filename: None,
                        structure_policy: StructurePolicy::Auto,
                        content_budget: &mut content_budget,
                        zip_budget: &mut zip_budget,
                        warnings: &mut budget::ImportWarningLog::new(),
                    },
                )
                .expect("the book imports");
            let mut archive = zip::ZipArchive::new(Cursor::new(&epub)).unwrap();
            let read: usize = (0..archive.len())
                .map(|i| archive.by_index(i).unwrap().size() as usize)
                .sum();
            let charged = zip_io::ZipBudget::new().remaining_total - zip_budget.remaining_total;
            assert_eq!(charged, read, "crosses={crosses} chain={is_chain}");
            let printed: Vec<String> = work.tree[1..]
                .iter()
                .flat_map(|node| &node.blocks)
                .filter(|b| matches!(b, Block::Preformatted { .. }))
                .map(Block::plain_text)
                .collect();
            (xml_elements(&content_budget), printed)
        });
        assert_eq!(chain.0, alone.0, "crosses={crosses}");
        assert_eq!(alone.1, ["0"]);
        let mut numbers: Vec<usize> = chain.1.iter().map(|text| text.parse().unwrap()).collect();
        numbers.sort_unstable();
        assert_eq!(numbers, (0..NOTES).collect::<Vec<_>>(), "crosses={crosses}");
    }
}

/// Every archive entry an import reads is charged to the archive budget once, and every XML
/// element once, whether a document was built before its spine turn (for the TOC structure or
/// for a note reference into it) and whether the cache of such documents could keep it. The
/// filler makes the note document larger than the whole cache.
#[test]
fn every_document_is_charged_once_whatever_the_early_build_cache_kept() {
    use quire_core::importer::{ImportContext, StructurePolicy};

    fn book(nested: bool, note_ref: bool, filler: &str) -> Vec<(String, Vec<u8>)> {
        let link = if note_ref {
            r#"<a epub:type="noteref" href="notes.xhtml#n1">1</a>"#
        } else {
            r#"<a epub:type="noteref" href="first.xhtml#xx">1</a>"#
        };
        let page = |body: String| {
            format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head><body>{body}</body></html>"#
            )
        };
        let first = page(format!("<h1>First</h1><p>Text{link}.</p>"));
        let notes = page(format!(
            r#"<section id="s1"><h1>One</h1><p>{filler}</p></section><section id="s2"><h1>Two</h1><aside epub:type="footnote" id="n1"><p>Note.</p></aside></section>"#
        ));
        let point = |label: &str, src: &str, close: bool| {
            let end = if close { "</navPoint>" } else { "" };
            format!(
                r#"<navPoint><navLabel><text>{label}</text></navLabel><content src="{src}"/>{end}"#
            )
        };
        // Nesting moves a closing tag, so both shapes have the same bytes and elements.
        let ncx = format!(
            "<ncx><navMap>{}{}{}{}{}</navMap></ncx>",
            point("First", "first.xhtml", true),
            point("Notes", "notes.xhtml", !nested),
            point("One", "notes.xhtml#s1", true),
            point("Two", "notes.xhtml#s2", true),
            if nested { "</navPoint>" } else { "" },
        );
        let opf = r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Charged</dc:title><dc:language>en</dc:language></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="a" href="first.xhtml" media-type="application/xhtml+xml"/><item id="b" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine toc="ncx"><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        vec![
            ("OEBPS/content.opf".into(), opf.as_bytes().to_vec()),
            ("OEBPS/toc.ncx".into(), ncx.into_bytes()),
            ("OEBPS/first.xhtml".into(), first.into_bytes()),
            ("OEBPS/notes.xhtml".into(), notes.into_bytes()),
        ]
    }

    let large = "w".repeat(quire_core::policy::MAX_CACHED_NOTE_DOM_BYTES + 1024);
    let mut elements = None;
    for filler in ["w", large.as_str()] {
        for nested in [false, true] {
            for note_ref in [false, true] {
                let entries = book(nested, note_ref, filler);
                let refs: Vec<(&str, &[u8])> = entries
                    .iter()
                    .map(|(p, b)| (p.as_str(), b.as_slice()))
                    .collect();
                let epub = build_epub(&refs);
                let mut content_budget = budget::ImportContentBudget::new();
                let mut zip_budget = zip_io::ZipBudget::new();
                let mut warnings = budget::ImportWarningLog::new();
                let work = EpubImporter
                    .import_with_context(
                        &epub,
                        &mut ImportContext {
                            filename: None,
                            structure_policy: StructurePolicy::Auto,
                            content_budget: &mut content_budget,
                            zip_budget: &mut zip_budget,
                            warnings: &mut warnings,
                        },
                    )
                    .expect("the book imports");
                let ctx = format!(
                    "large={} nested={nested} note_ref={note_ref}",
                    filler.len() > 1
                );
                assert!(work.tree.len() >= 2, "{ctx}");
                let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&epub)).unwrap();
                let read: usize = (0..archive.len())
                    .map(|i| archive.by_index(i).unwrap().size() as usize)
                    .sum();
                let charged = zip_io::ZipBudget::new().remaining_total - zip_budget.remaining_total;
                assert_eq!(charged, read, "archive bytes, {ctx}");
                let counted = xml_elements(&content_budget);
                assert_eq!(
                    *elements.get_or_insert(counted),
                    counted,
                    "XML elements, {ctx}"
                );
            }
        }
    }
}

#[test]
fn parallel_epub_import_preserves_bare_image_tags_and_inline_data_uris_across_thresholds() {
    use base64::Engine as _;
    use std::io::Write;

    // Minimal valid 1x1 red PNG (68 bytes).
    let png: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let data_b64 = base64::engine::general_purpose::STANDARD.encode(&png);

    // Exercise below (15), at (16), and past (129) the parallel spine threshold and 128-chapter chunk.
    for chapter_count in [15usize, 16, 129] {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            let mut manifest =
                String::from(r#"<item id="plate" href="plate.png" media-type="image/png"/>"#);
            let mut spine = String::new();
            for i in 0..chapter_count {
                manifest.push_str(&format!(
                    r#"<item id="c{i}" href="ch{i}.xhtml" media-type="application/xhtml+xml"/>"#
                ));
                spine.push_str(&format!(r#"<itemref idref="c{i}"/>"#));
            }
            let opf = format!(
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf"><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">ParallelMedia{chapter_count}</dc:title></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
            );
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(opf.as_bytes()).unwrap();
            zw.start_file("OEBPS/plate.png", opts).unwrap();
            zw.write_all(&png).unwrap();

            for i in 0..chapter_count {
                // Exercise bare `<image>` and inline data-URI `<img>` in SEPARATE chapters so
                // `Tag::Img` cannot mask a missing `Tag::Image` guard in `PARALLEL_HAS_MEDIA`.
                let body = if i == chapter_count - 2 {
                    format!(r#"<h1>Chapter {i}</h1><p>Text.</p><image href="plate.png"/>"#)
                } else if i == chapter_count - 1 {
                    format!(
                        r#"<h1>Chapter {i}</h1><p>Text.</p><img src="data:image/png;base64,{data_b64}" alt="inline"/>"#
                    )
                } else {
                    format!(r#"<h1>Chapter {i}</h1><p>Body paragraph {i}.</p>"#)
                };
                let xhtml = format!(
                    r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch {i}</title></head><body>{body}</body></html>"#
                );
                zw.start_file(format!("OEBPS/ch{i}.xhtml"), opts).unwrap();
                zw.write_all(xhtml.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        let work = EpubImporter
            .import(&buf.into_inner())
            .expect("import succeeds across parallel threshold");
        assert_eq!(work.tree.len(), chapter_count);
        for (idx, label) in [
            (chapter_count - 2, "bare <image>"),
            (chapter_count - 1, "inline data-URI <img>"),
        ] {
            let node = &work.tree[idx];
            let image_ids: Vec<&AssetId> = node
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Image { asset_id, .. } => Some(asset_id),
                    _ => None,
                })
                .collect();
            assert_eq!(
                image_ids.len(),
                1,
                "{label} chapter must retain its image at chapter_count={chapter_count}"
            );
            assert!(
                work.assets.get(image_ids[0]).is_some(),
                "{label} asset {:?} must exist in work.assets at chapter_count={chapter_count}",
                image_ids[0]
            );
        }
    }
}
