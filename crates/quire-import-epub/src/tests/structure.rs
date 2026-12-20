use super::*;
use crate::opf::parse_ncx;
use quire_core::importer::budget;
use quire_core::importer::postprocess::{duplicate_leading_heading_range, is_text_scene_break};
use quire_core::importer::zip_io::resolve_path;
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
    let mut opf_budget = budget::ImportContentBudget::new();
    let parsed = parse_opf(opf, "OEBPS", &mut opf_budget, &mut warnings).unwrap();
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
    assert_eq!(
        duplicate_leading_heading_range(&blocks, "Chapter 224: Title"),
        Some(0..1)
    );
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
    assert_eq!(
        duplicate_leading_heading_range(&blocks_punct, "Chapter 1: The Beginning"),
        Some(0..2)
    );

    let blocks_two_part = vec![
        Block::heading(1, vec![Inline::Text("Chapter I.".into())]),
        Block::heading(2, vec![Inline::Text("Down the Rabbit-Hole".into())]),
        Block::paragraph(vec![Inline::Text(
            "Alice was beginning to get tired.".into(),
        )]),
    ];
    assert_eq!(
        duplicate_leading_heading_range(&blocks_two_part, "Chapter I: Down the Rabbit-Hole"),
        Some(0..2)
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
fn cdata_metadata_survives_in_opf_and_ncx() {
    let opf = r#"<package><metadata>
            <dc:title><![CDATA[Bookbinders & Librarians]]></dc:title>
            <dc:creator><![CDATA[A. Binder]]></dc:creator>
            <dc:creator>Second <![CDATA[<Author>]]></dc:creator>
            <dc:language><![CDATA[en]]></dc:language>
            <dc:identifier><![CDATA[urn:isbn:0000000000]]></dc:identifier>
        </metadata></package>"#;
    let mut warnings = budget::ImportWarningLog::new();
    let mut opf_budget = budget::ImportContentBudget::new();
    let parsed = parse_opf(opf, "OEBPS", &mut opf_budget, &mut warnings).unwrap();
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
fn percent_encoded_hash_query_remote_spine_nfd_lightbox_and_pg_header_edges() {
    use base64::Engine as _;

    // 1. `%23` and `%3F` in manifest/TOC/image hrefs survive intact instead of truncating at `#`/`?`.
    {
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Encoded Paths</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="ch%231%3Fv=2.xhtml" media-type="application/xhtml+xml"/>
    <item id="img1" href="fig%231%3Fraw.png" media-type="image/png"/>
    <item id="remote1" href="https://example.test/remote.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="remote1"/>
    <itemref idref="c1"/>
  </spine>
</package>"#;
        let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text>Chapter #1</text></navLabel><content src="ch%231%3Fv=2.xhtml#sec1"/></navPoint>
        </navMap></ncx>"#;
        let ch1 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>
            <h2><a id="sec1"></a>Chapter #1</h2>
            <p>Opening prose.</p>
            <img src="fig%231%3Fraw.png?cache=1" alt="sharp"/>
        </body></html>"#;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/toc.ncx", ncx.as_bytes()),
                ("OEBPS/ch#1?v=2.xhtml", ch1.as_bytes()),
                ("OEBPS/fig#1?raw.png", MINIMAL_PNG_BYTES),
            ]))
            .expect("encoded #/? filenames and remote spine item should import cleanly");
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("remote1") && w.contains("https://example.test/remote.xhtml")),
            "expected remote spine warning: {:?}",
            work.import_warnings
        );
        let chapters = work.chapter_nodes();
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].title, "Chapter #1");
        assert!(
            chapters[0]
                .blocks
                .iter()
                .any(|b| matches!(b, Block::Image { asset_id, .. } if asset_id.0 == "OEBPS/fig#1?raw.png")),
            "expected image with literal #/? path: {:?}",
            chapters[0].blocks
        );
    }

    // 2. Fragment anchor inside heading (`<h2><a id="s2"/>Subtitle</h2>`) stays a Block::Heading.
    {
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Anchor Heading</dc:title></metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="book.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="c1"/></spine>
</package>"#;
        let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text>Part I</text></navLabel><content src="book.xhtml#p1"/></navPoint>
            <navPoint><navLabel><text>Part II</text></navLabel><content src="book.xhtml#p2"/></navPoint>
            <navPoint><navLabel><text>Part III</text></navLabel><content src="book.xhtml#p3"/></navPoint>
        </navMap></ncx>"#;
        let book = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body>
            <h2><a id="p1"/>Distinct Heading One</h2><p>First body.</p>
            <h2><span id="p2">Distinct Heading Two</span></h2><p>Second body.</p>
            <p dir="rtl" style="text-align: end"><a id="p3"/>Opener after anchor</p><p style="text-align: end">Third body.</p>
        </body></html>"#;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/toc.ncx", ncx.as_bytes()),
                ("OEBPS/book.xhtml", book.as_bytes()),
            ]))
            .unwrap();
        let chapters = work.chapter_nodes();
        assert_eq!(chapters.len(), 3);
        // The `<p>` the anchor sits in keeps its alignment and direction past the split, and
        // releases both when it ends.
        assert_eq!(
            block_texts(&chapters[2].blocks),
            vec!["Opener after anchor", "Third body."]
        );
        assert_eq!(chapters[2].blocks[0].align(), Some(TextAlign::Left));
        assert_eq!(chapters[2].blocks[1].align(), Some(TextAlign::Right));
        assert!(
            matches!(&chapters[0].blocks[0], Block::Heading { level: 2, .. } if chapters[0].blocks[0].plain_text() == "Distinct Heading One"),
            "anchor inside h2 must stay Heading: {:?}",
            chapters[0].blocks
        );
        assert!(
            matches!(&chapters[1].blocks[0], Block::Heading { level: 2, .. } if chapters[1].blocks[0].plain_text() == "Distinct Heading Two"),
            "span anchor inside h2 must stay Heading: {:?}",
            chapters[1].blocks
        );
    }

    // 3. Single-file split keeps leading heading images in their own chapter while leaving
    //    end-of-chapter illustrations in the previous chapter.
    {
        let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
        let body = format!(
            r#"<h2><img src="data:image/png;base64,{png}" alt="orn1"/> Chapter 1</h2>
            <p>First chapter text.</p>
            <img src="data:image/png;base64,{png}" alt="tail1"/>
            <h2><img src="data:image/png;base64,{png}" alt="orn2"/> Chapter 2</h2>
            <p>Second chapter text.</p>"#
        );
        let work = EpubImporter
            .import(&build_single_chapter_epub(&body, false))
            .unwrap();
        assert_eq!(
            work.tree.len(),
            2,
            "no stray preamble node: {:?}",
            work.tree
        );
        assert_eq!(work.tree[0].title, "Chapter 1");
        assert!(matches!(&work.tree[0].blocks[0], Block::Image { alt, .. } if alt == "orn1"));
        assert_eq!(work.tree[0].blocks[1].plain_text(), "First chapter text.");
        assert!(matches!(&work.tree[0].blocks[2], Block::Image { alt, .. } if alt == "tail1"));
        assert_eq!(work.tree[1].title, "Chapter 2");
        assert!(matches!(&work.tree[1].blocks[0], Block::Image { alt, .. } if alt == "orn2"));
        assert_eq!(work.tree[1].blocks[1].plain_text(), "Second chapter text.");
    }

    // 4. NFD-only lightbox wrapper upgrades NFC-linked thumbnail cleanly.
    {
        let mut small_png = Vec::new();
        image::RgbaImage::new(2, 2)
            .write_to(&mut Cursor::new(&mut small_png), image::ImageFormat::Png)
            .unwrap();
        let mut large_png = Vec::new();
        image::RgbaImage::new(8, 8)
            .write_to(&mut Cursor::new(&mut large_png), image::ImageFormat::Png)
            .unwrap();
        // ZIP entry uses NFD `cafe\u{0301}.wrap-1.xhtml`, while `<a href>` uses NFC `caf%C3%A9.wrap-1.xhtml`.
        let nfd_wrap = "OEBPS/cafe\u{0301}.wrap-1.xhtml";
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>NFD Lightbox</dc:title></metadata>
  <manifest>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="w1" href="caf%C3%A9.wrap-1.xhtml" media-type="application/xhtml+xml"/>
    <item id="t1" href="thumb.png" media-type="image/png"/>
    <item id="f1" href="full.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="c1"/><itemref idref="w1"/></spine>
</package>"#;
        let ch1 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
            <p><a href="caf%C3%A9.wrap-1.xhtml"><img src="thumb.png" alt="Cafe"/></a></p>
            <p>Body prose.</p>
        </body></html>"#;
        let wrap = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Wrap</title></head><body>
            <img class="x-ebookmaker-wrapper" src="full.png" alt="Cafe"/>
        </body></html>"#;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
                (nfd_wrap, wrap.as_bytes()),
                ("OEBPS/thumb.png", &small_png),
                ("OEBPS/full.png", &large_png),
            ]))
            .unwrap();
        let ch_blocks = &work.chapter_nodes()[0].blocks;
        assert!(
            matches!(&ch_blocks[0], Block::Image { asset_id, .. } if asset_id.0 == "OEBPS/full.png"),
            "NFD lightbox link must upgrade thumbnail to full.png, got: {ch_blocks:?}"
        );
    }

    // 5. Unclosed child inside `#pg-header` does not swallow the rest of the chapter.
    {
        let body = r#"<section id="pg-header"><p>The Project Gutenberg eBook of Example<div class="info">Release 1</div></section>
            <h1>Chapter 1</h1><p>Real opening sentence of the novel.</p>"#;
        let work = EpubImporter
            .import(&build_single_chapter_epub(body, false))
            .unwrap();
        assert_eq!(
            work.tree.len(),
            2,
            "expected PG header + chapter: {:?}",
            work.tree
        );
        assert_eq!(work.tree[0].title, "Project Gutenberg Header");
        assert_eq!(work.tree[1].title, "Chapter 1");
        assert_eq!(
            work.tree[1].blocks[0].plain_text(),
            "Real opening sentence of the novel."
        );
    }

    // 6. Body class cover detection is token-anchored (`discovery` is NOT a cover, `book-cover` IS).
    {
        let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Cover Tokens</dc:title></metadata>
  <manifest>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="p0.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c2"/><itemref idref="c1"/></spine>
</package>"#;
        let p0 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Front</title></head><body class="book-cover"><p>Cover art</p></body></html>"#;
        let ch1 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Voyage</title></head><body class="discovery" epub:type="recovery"><p>Real chapter prose.</p></body></html>"#;
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/p0.xhtml", p0.as_bytes()),
                ("OEBPS/ch1.xhtml", ch1.as_bytes()),
            ]))
            .unwrap();
        assert_eq!(work.tree[0].title, "Cover");
        assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
        assert_eq!(work.tree[1].title, "Voyage");
        assert_eq!(work.tree[1].kind, NodeKind::Chapter);
    }
}

#[test]
fn unclosed_and_misplaced_head_and_body_tags_do_not_swallow_or_join_prose() {
    // An unclosed `<head>` ends where `<body>` starts: its style applies and the body imports.
    let unclosed_head = import_document_blocks(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><style>.c { text-align: center; }</style><body><p class="c">Centered</p><p>Plain</p></body></html>"#,
    );
    assert_eq!(block_texts(&unclosed_head), ["Centered", "Plain"]);
    assert_eq!(unclosed_head[0].align(), Some(TextAlign::Center));

    // So does an unclosed `<head>` whose `<style>` and `<title>` were never closed either.
    let unclosed_style = import_document_blocks(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><style>.c { text-align: center; }<body><p class="c">Centered</p></body></html>"#,
    );
    assert_eq!(block_texts(&unclosed_style), ["Centered"]);
    assert_eq!(unclosed_style[0].align(), Some(TextAlign::Center));

    // A `<head>` that opens inside `<body>` is ignored together with its `<style>`. The prose
    // after it is kept.
    let late_head = import_document_blocks(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body><p>Before</p><head><style>.c { text-align: center; }</style></head><p class="c">After</p></body></html>"#,
    );
    assert_eq!(block_texts(&late_head), ["Before", "After"]);
    assert_eq!(late_head[1].align(), None);

    // `</body>` ends the open paragraph and the open list, so text after it starts its own block.
    let after_body = import_chapter_blocks("<p>unclosed</body>tail");
    assert_eq!(block_texts(&after_body), ["unclosed", "tail"]);
    let list_after_body = import_chapter_blocks("<ul><li>one</body>tail");
    assert_eq!(list_after_body.len(), 2, "{list_after_body:?}");
    assert!(matches!(&list_after_body[0], Block::List { items, .. } if items.len() == 1));
    assert_eq!(list_after_body[1].plain_text(), "tail");
    // It ends an open table too, so the table stays in its section when an anchor follows.
    let table_then_anchor = import_fragment_book(
        &[("Part One", "f0"), ("Part Two", "f1")],
        r#"<p id="f0">Intro</p><table><tr><td>x</td></tr></body><a id="f1"/>Late text"#,
    );
    assert_eq!(
        table_then_anchor.tree.len(),
        2,
        "{:?}",
        table_then_anchor.tree
    );
    assert!(matches!(
        table_then_anchor.tree[0].blocks.last(),
        Some(Block::Table { .. })
    ));
    assert_eq!(
        block_texts(&table_then_anchor.tree[1].blocks),
        ["Late text"]
    );
}

#[test]
fn fragment_anchor_inside_an_unclosed_paragraph_releases_its_frames_once() {
    // The anchor splits the section inside the second `<p>`, which is never closed. The `<div>`
    // that follows ends it, and its `dir` and alignment frames go with it: they must neither
    // outlive the paragraph nor take the frames of the `<div dir="rtl">` container with them.
    let work = import_fragment_book(
        &[("Part One", "f0"), ("Part Two", "f1")],
        r#"<div dir="rtl" class="chapter"><p id="f0" style="text-align:end">pre</p><p style="text-align:end">x<a id="f1"/>y<div>inner</div><p style="text-align:end">after inner</p></div><p style="text-align:end">outside</p>"#,
    );
    assert_eq!(work.tree.len(), 2, "{:?}", work.tree);
    let align = |text: &str| {
        work.tree
            .iter()
            .flat_map(|n| &n.blocks)
            .find(|b| b.plain_text() == text)
            .unwrap_or_else(|| panic!("missing {text:?} in {:?}", work.tree))
            .align()
    };
    // `end` inside the RTL container is the left edge, before and after the split. Left is the
    // start edge of this book and most paragraphs carry it, so it imports as no alignment. A
    // paragraph that lost the container's direction would keep `Right` instead.
    for text in ["pre", "x", "y", "after inner"] {
        assert_eq!(align(text), None, "{text}");
    }
    // Past the container `end` is the right edge again.
    assert_eq!(align("outside"), Some(TextAlign::Right));

    // A `<p>` with its own direction, split by an anchor and left unclosed, hands nothing on
    // to the paragraph that ends it.
    let own_dir = import_fragment_book(
        &[("Part One", "f0"), ("Part Two", "f1")],
        r#"<p id="f0">lead</p><p dir="rtl" style="text-align:end">x<a id="f1"/>y<p style="text-align:end">next</p>"#,
    );
    let next = own_dir
        .tree
        .iter()
        .flat_map(|n| &n.blocks)
        .find(|b| b.plain_text() == "next")
        .expect("next paragraph");
    assert_eq!(next.align(), Some(TextAlign::Right));
}

#[test]
fn emitted_import_warnings_carry_their_typed_details() {
    use quire_core::diagnostics::{StructuredWarning, WarningDetail};

    let details = |warnings: &[StructuredWarning]| -> Vec<WarningDetail> {
        warnings
            .iter()
            .filter_map(|w| w.detail.clone())
            .filter(|d| !matches!(d, WarningDetail::ImportStructureSummary { .. }))
            .collect()
    };
    let chapter = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Body</p></body></html>"#;

    // A remote spine item. The idref and the URL are the EPUB's own text: here the idref
    // repeats the wording that separates the two in the warning.
    let tricky_idref = "x' references external resource 'y";
    let opf = format!(
        r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Remote</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="remote1" href="https://example.test/a.xhtml" media-type="application/xhtml+xml"/><item id="{tricky_idref}" href="HTTPS://example.test/b.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="remote1"/><itemref idref="{tricky_idref}"/></spine></package>"#
    );
    let remote = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", chapter),
        ]))
        .expect("remote spine items are skipped");
    assert_eq!(
        details(&remote.structured_import_warnings),
        vec![
            WarningDetail::EpubRemoteSpineItemOmitted {
                idref: "remote1".into(),
                url: "https://example.test/a.xhtml".into(),
            },
            WarningDetail::EpubRemoteSpineItemOmitted {
                idref: tricky_idref.into(),
                url: "HTTPS://example.test/b.xhtml".into(),
            },
        ],
        "{:?}",
        remote.import_warnings
    );

    // More per-item warnings than the log keeps: the omission notice carries the count.
    let extra = 7;
    let mut manifest =
        String::from(r#"<item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#);
    let mut spine = String::from(r#"<itemref idref="c1"/>"#);
    for i in 0..budget::MAX_IMPORT_WARNINGS + extra {
        manifest.push_str(&format!(
            r#"<item id="r{i}" href="https://example.test/{i}.xhtml" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="r{i}"/>"#));
    }
    let opf = format!(
        r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Many</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    let many = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch1.xhtml", chapter),
        ]))
        .expect("warning flood imports");
    let many_details = details(&many.structured_import_warnings);
    assert_eq!(many_details.len(), budget::MAX_IMPORT_WARNINGS + 1);
    assert_eq!(
        many_details.last(),
        Some(&WarningDetail::EpubWarningsOmitted { count: extra })
    );
}

#[test]
fn unclosed_table_anchor_split_duplicate_lead_image_and_list_item_anchor() {
    // A TOC anchor right after an unclosed table's rows keeps the table in Chapter One.
    let unclosed_anchor = import_fragment_book(
        &[("One", "s1"), ("Two", "c2")],
        r#"<h2 id="s1">One</h2><p>intro</p><table><tr><td>A</td></tr><a id="c2"/><h2>Two</h2><p>prose</p>"#,
    );
    assert_eq!(unclosed_anchor.tree.len(), 2, "{:?}", unclosed_anchor.tree);
    assert_eq!(unclosed_anchor.tree[0].title, "One");
    assert!(
        unclosed_anchor.tree[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Table { .. })),
        "unclosed table stays in section One: {:?}",
        unclosed_anchor.tree[0].blocks
    );
    assert_eq!(unclosed_anchor.tree[1].title, "Two");
    assert_eq!(block_texts(&unclosed_anchor.tree[1].blocks), vec!["prose"]);

    // A lead image inside a heading stripped as a duplicate book title stays in the preamble
    // instead of keeping `HeadingLeadImage` and being adopted by the next heading during splitting.
    use base64::Engine as _;
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Book</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    let body = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body><h2><img src="data:image/png;base64,{png}" alt="orn"/>Book</h2><h2>One</h2><p>a</p><h2>Two</h2><p>b</p></body></html>"#
    );
    let dup_lead = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/ch1.xhtml", body.as_bytes()),
        ]))
        .expect("duplicate heading lead image import");
    let one = dup_lead
        .tree
        .iter()
        .find(|n| n.title == "One")
        .expect("chapter One");
    assert!(
        !one.blocks.iter().any(|b| matches!(b, Block::Image { .. })),
        "ornament from stripped book-title heading must stay out of chapter One: {:?}",
        dup_lead.tree
    );
    assert!(
        dup_lead.tree[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Image { alt, .. } if alt == "orn")),
        "ornament remains in the frontmatter preamble: {:?}",
        dup_lead.tree
    );

    // A TOC fragment id on an `<li>` keeps the remaining items in a list.
    let list_anchor = import_fragment_book(
        &[("First", "c1"), ("Second", "c2")],
        r#"<ul><li id="c1">a</li><li id="c2">b</li><li>c</li></ul>"#,
    );
    assert_eq!(list_anchor.tree.len(), 2, "{:?}", list_anchor.tree);
    assert!(
        matches!(&list_anchor.tree[0].blocks[..], [Block::List { items, .. }] if items.len() == 1),
        "{:?}",
        list_anchor.tree[0].blocks
    );
    assert!(
        matches!(&list_anchor.tree[1].blocks[..], [Block::List { items, .. }] if items.len() == 2),
        "remaining items stay inside a list after <li id> split: {:?}",
        list_anchor.tree[1].blocks
    );

    // Single-file heading split strips a duplicate title paragraph even after a heading lead image.
    let dup_after_lead = EpubImporter
        .import(&build_single_chapter_epub(
            &format!(
                r#"<h2><img src="data:image/png;base64,{png}" alt="orn"/>Chapter One</h2><p>Chapter One</p><p>Body one.</p><h2>Chapter Two</h2><p>Chapter Two</p><p>Body two.</p>"#
            ),
            false,
        ))
        .expect("lead image duplicate title split");
    assert_eq!(dup_after_lead.tree.len(), 2, "{:?}", dup_after_lead.tree);
    assert_eq!(dup_after_lead.tree[0].title, "Chapter One");
    assert_eq!(dup_after_lead.tree[0].blocks.len(), 2);
    assert!(matches!(
        &dup_after_lead.tree[0].blocks[0],
        Block::Image { alt, .. } if alt == "orn"
    ));
    assert_eq!(dup_after_lead.tree[0].blocks[1].plain_text(), "Body one.");
    assert_eq!(dup_after_lead.tree[1].title, "Chapter Two");
    assert_eq!(
        block_texts(&dup_after_lead.tree[1].blocks),
        vec!["Body two."]
    );

    // Repeated remote spine itemref emits only remote-omitted warnings, not duplicate-imported.
    let repeated_remote_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Remote Dup</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="ext" href="https://example.test/ext.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="ext"/><itemref idref="ext"/></spine></package>"#;
    let repeated_remote = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", repeated_remote_opf),
            (
                "OEBPS/ch1.xhtml",
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Body</p></body></html>"#,
            ),
        ]))
        .expect("repeated remote spine imports");
    assert!(
        !repeated_remote
            .import_warnings
            .iter()
            .any(|w| w.contains("duplicate chapter content imported")),
        "skipped remote itemref must not claim duplicate chapter content imported: {:?}",
        repeated_remote.import_warnings
    );
}

#[test]
fn epub_definition_list_separates_dt_and_dd_blocks_and_tolerates_trailing_bytes() {
    use quire_core::importer::{ImporterRegistry, SniffedSource};

    // EPUB `<dl><dt>/<dd>` elements must separate terms and definitions cleanly instead
    // of merging them into a single run-on paragraph.
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Glossary Book</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#;
    let xhtml = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Glossary</title></head><body><h1>Glossary</h1><dl><dt>Quire</dt><dd>A folded gathering of printed sheets.</dd><dt>Creep</dt><dd>Outward shift of inner leaves in a thick signature.</dd></dl></body></html>"#;
    let epub_bytes = build_epub(&[("OEBPS/content.opf", opf), ("OEBPS/ch1.xhtml", xhtml)]);

    let work = EpubImporter
        .import(&epub_bytes)
        .expect("EPUB with <dl><dt>/<dd> must import");
    assert_eq!(work.tree.len(), 1);
    assert_eq!(
        block_texts(&work.tree[0].blocks),
        vec![
            "Quire",
            "A folded gathering of printed sheets.",
            "Creep",
            "Outward shift of inner leaves in a thick signature.",
        ]
    );

    // Valid EPUB with +1 NUL, +CRLF, and +512 NUL trailing bytes must pass BOTH
    // `ImporterRegistry::sniff` AND full `EpubImporter` import cleanly.
    let registry = ImporterRegistry::new()
        .with_importer(EpubImporter)
        .with_builtin_text_importers();
    for suffix in [vec![0u8; 1], b"\r\n".to_vec(), vec![0u8; 512]] {
        let mut padded = epub_bytes.clone();
        padded.extend_from_slice(&suffix);
        let imp = match registry.sniff(Some("padded.epub"), &padded) {
            Ok(SniffedSource::Literary(imp)) => imp,
            Ok(SniffedSource::Pdf) => panic!("padded EPUB must not sniff as PDF"),
            Err(rej) => panic!(
                "padded EPUB (+{} bytes) failed sniff: {}",
                suffix.len(),
                rej.user_message
            ),
        };
        assert_eq!(imp.format_id(), "epub");
        let imported = imp
            .import(&padded)
            .expect("padded EPUB must import through EpubImporter");
        assert_eq!(imported.metadata.title, "Glossary Book");
    }
}

#[test]
fn untitled_sections_get_numbers_sibling_fragments_split_and_consumed_endnotes_drop() {
    use quire_core::model::NodeKind;

    // A Pandoc EPUB with `<title>ch001.xhtml</title>` and an empty `<h1></h1>` leaves chapter
    // titles empty (`""`) per DA-12 and emits a typed untitled-headings warning instead of
    // storing synthesized English `"Chapter N"` titles or internal filenames.
    let untitled_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Untitled</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch001.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch002.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let c1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>ch001.xhtml</title></head><body><h1></h1><p>Emma Woodhouse.</p></body></html>"#;
    let c2 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>ch002.xhtml</title></head><body><h1></h1><p>Mr Knightley.</p></body></html>"#;
    let untitled_epub = build_epub(&[
        ("OEBPS/content.opf", untitled_opf),
        ("OEBPS/ch001.xhtml", c1),
        ("OEBPS/ch002.xhtml", c2),
    ]);
    let untitled_work = EpubImporter
        .import(&untitled_epub)
        .expect("import untitled epub");
    let untitled_titles: Vec<&str> = untitled_work
        .tree
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(untitled_titles, vec!["", ""]);
    assert_eq!(
        untitled_work
            .structure_decision
            .as_ref()
            .unwrap()
            .untitled_chapters,
        2
    );
    assert!(
        untitled_work
            .import_warnings
            .iter()
            .any(|w| w.contains("empty heading")),
        "{:?}",
        untitled_work.import_warnings
    );

    // Sibling TOC entries split their file at their fragments; an entry nested under a chapter
    // in the chapter's own file stays an in-text heading.
    let frag_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Fragments</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="z" href="zed.xhtml" media-type="application/xhtml+xml"/><item id="b" href="book.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="z"/><itemref idref="b"/></spine></package>"#;
    let frag_nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="zed.xhtml">Zed</a><ol><li><a href="zed.xhtml#sub">Nested Sub</a></li></ol></li><li><a href="book.xhtml">Alpha</a></li><li><a href="book.xhtml#beta">Beta</a></li><li><a href="book.xhtml#gamma">Gamma</a></li></ol></nav></body></html>"#;
    let zed = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Zed</title></head><body><h1>Zed</h1><p>Zed body.</p><h2 id="sub">Nested Sub</h2><p>Sub body.</p></body></html>"#;
    let book = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body><h1>Alpha</h1><p>Alpha body.</p><section id="beta"><h1>Beta</h1><p>Beta body.</p></section><section id="gamma"><h1>Gamma</h1><p>Gamma body.</p></section></body></html>"#;
    let frag_epub = build_epub(&[
        ("OEBPS/content.opf", frag_opf),
        ("OEBPS/nav.xhtml", frag_nav),
        ("OEBPS/zed.xhtml", zed),
        ("OEBPS/book.xhtml", book),
    ]);
    let frag_work = EpubImporter
        .import(&frag_epub)
        .expect("import sibling fragments epub");
    let frag_titles: Vec<&str> = frag_work.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(frag_titles, vec!["Zed", "Alpha", "Beta", "Gamma"]);

    // A partly consumed endnotes file split by the TOC drops its empty wrapper and the fully
    // consumed chunk ("Notes One"), and keeps the unconsumed "Notes Two" as BackMatter.
    let partial_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Partial Endnotes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="n" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="n"/></spine></package>"#;
    let partial_nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="c1.xhtml">Ch1</a></li><li><a href="notes.xhtml">Endnotes</a></li><li><a href="notes.xhtml#n1">Notes One</a></li><li><a href="notes.xhtml#n2">Notes Two</a></li></ol></nav></body></html>"#;
    let p_c1 = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch1</title></head><body><h1>Ch1</h1><p>Alpha<a epub:type="noteref" href="notes.xhtml#e1">1</a> beta<a epub:type="noteref" href="notes.xhtml#e2">2</a>.</p></body></html>"#;
    let p_notes = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Endnotes</title></head><body><section epub:type="endnotes"><h1>Endnotes</h1><section id="n1"><h2>Notes One</h2><aside epub:type="endnote" id="e1"><p>Endnote1 text.</p></aside><aside epub:type="endnote" id="e2"><p>Endnote2 text.</p></aside></section><section id="n2"><h2>Notes Two</h2><aside epub:type="endnote" id="e3"><p>Endnote3 text.</p></aside></section></section></body></html>"#;
    let partial_epub = build_epub(&[
        ("OEBPS/content.opf", partial_opf),
        ("OEBPS/nav.xhtml", partial_nav),
        ("OEBPS/c1.xhtml", p_c1),
        ("OEBPS/notes.xhtml", p_notes),
    ]);
    let partial_work = EpubImporter
        .import(&partial_epub)
        .expect("import partial endnotes");
    let summary: Vec<(NodeKind, &str)> = partial_work
        .tree
        .iter()
        .map(|n| (n.kind, n.title.as_str()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (NodeKind::Chapter, "Ch1"),
            (NodeKind::BackMatter, "Notes Two"),
        ]
    );
    assert_eq!(
        block_texts(&partial_work.tree[1].blocks),
        vec!["Endnote3 text."]
    );

    // Untitled EPUB frontmatter, backmatter, and Part sections preserve their structural
    // NodeKind and stay untitled (`""`) without fabricating `"Chapter N"` or raw file stems.
    let kinds_opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Kinds</dc:title><dc:language>en</dc:language></metadata><manifest><item id="fm" href="s01.xhtml" media-type="application/xhtml+xml"/><item id="pt" href="s02.xhtml" media-type="application/xhtml+xml"/><item id="ch" href="s03.xhtml" media-type="application/xhtml+xml"/><item id="bm" href="s04.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="fm"/><itemref idref="pt"/><itemref idref="ch"/><itemref idref="bm"/></spine></package>"#;
    let kinds_fm = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>s01.xhtml</title></head><body epub:type="frontmatter"><p>Dedication text.</p></body></html>"#;
    let kinds_pt = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>s02.xhtml</title></head><body epub:type="part"><h1></h1><p>Part intro.</p></body></html>"#;
    let kinds_ch = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>s03.xhtml</title></head><body><h1></h1><p>Chapter body.</p></body></html>"#;
    let kinds_bm = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>s04.xhtml</title></head><body epub:type="backmatter"><p>Printed in Linux.</p></body></html>"#;
    let kinds_epub = build_epub(&[
        ("OEBPS/content.opf", kinds_opf),
        ("OEBPS/s01.xhtml", kinds_fm),
        ("OEBPS/s02.xhtml", kinds_pt),
        ("OEBPS/s03.xhtml", kinds_ch),
        ("OEBPS/s04.xhtml", kinds_bm),
    ]);
    let kinds_work = EpubImporter
        .import(&kinds_epub)
        .expect("import untitled kinds epub");
    let kinds_summary: Vec<(NodeKind, &str)> = kinds_work
        .tree
        .iter()
        .map(|n| (n.kind, n.title.as_str()))
        .collect();
    assert_eq!(
        kinds_summary,
        vec![
            (NodeKind::FrontMatter, ""),
            (NodeKind::Part, ""),
            (NodeKind::Chapter, ""),
            (NodeKind::BackMatter, ""),
        ]
    );
    let kinds_decision = kinds_work.structure_decision.as_ref().unwrap();
    assert_eq!(kinds_decision.untitled_chapters, 1);
    assert_eq!(kinds_decision.untitled_parts, 1);
    assert_eq!(kinds_decision.chapter_count, 1);
}

#[test]
fn list_split_by_an_anchor_inside_an_item_keeps_the_remaining_items_in_a_list() {
    let work = import_fragment_book(
        &[("Part One", "a"), ("Part Two", "b")],
        r#"<p id="a">Intro</p><ul><li>i1</li><li><a id="b"/>i2</li><li>i3</li></ul><p>After</p>"#,
    );
    assert_eq!(work.tree.len(), 2, "{:?}", work.tree);
    let first = &work.tree[0].blocks;
    assert_eq!(block_texts(first), ["Intro", "\u{2022} i1"]);
    let second = &work.tree[1].blocks;
    assert_eq!(second.len(), 2, "{second:?}");
    assert!(
        matches!(&second[0], Block::List { items, .. } if items.len() == 2),
        "{second:?}"
    );
    assert_eq!(second[1].plain_text(), "After");
}

#[test]
fn inline_content_after_an_unclosed_head_starts_the_body() {
    let blocks = import_document_blocks(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>B</title><em>Inline</em> first <p>next</p></html>"#,
    );
    assert_eq!(block_texts(&blocks), ["Inline first", "next"]);
    let Block::Paragraph { content, .. } = &blocks[0] else {
        panic!("expected a paragraph, got {:?}", blocks[0]);
    };
    assert!(
        matches!(content.first(), Some(Inline::Emphasis(_))),
        "{content:?}"
    );
}

#[test]
fn unknown_element_in_the_head_stays_out_of_the_chapter() {
    for head_end in ["</head><body>", ""] {
        let blocks = import_document_blocks(&format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title><x-data>internal</x-data>{head_end}<p>Text</p></html>"#
        ));
        assert_eq!(block_texts(&blocks), ["Text"], "{head_end:?}");
    }
}

#[test]
fn formatting_a_block_boundary_closed_carries_into_the_next_block() {
    let blocks = import_chapter_blocks("<p><em>a</p><p>b</em> c</p>");
    let content = |i: usize| match &blocks[i] {
        Block::Paragraph { content, .. } => content.clone(),
        other => panic!("not a paragraph: {other:?}"),
    };
    assert_eq!(
        content(0),
        vec![Inline::Emphasis(vec![Inline::Text("a".into())])]
    );
    assert_eq!(
        content(1),
        vec![
            Inline::Emphasis(vec![Inline::Text("b".into())]),
            Inline::Text(" c".into())
        ]
    );
    // The end of a phrase never ends the block it sits in.
    let blocks = import_chapter_blocks("<span><div>a</span>b</div><p>c</p>");
    assert_eq!(block_texts(&blocks), ["ab", "c"]);
}

/// A spine item whose idref the manifest does not list is skipped with one typed warning, at
/// any position and whether linear or not, and the rest of the book imports in order. With no
/// readable item left, the import fails for lack of content.
#[test]
fn spine_items_missing_from_the_manifest_are_skipped_with_one_warning_each() {
    use quire_core::diagnostics::WarningDetail;

    let chapters = [("c1", "One"), ("c2", "Two"), ("c3", "Three")];
    let manifest: String = chapters
        .iter()
        .map(|(id, _)| {
            format!(r#"<item id="{id}" href="{id}.xhtml" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    // An itemref is an empty element or a start and end tag pair; quick-xml reads them as
    // different events.
    let import = |spine: &[&str], paired: bool| {
        let itemrefs: String = spine
            .iter()
            .map(|r| {
                if paired {
                    format!("<itemref {r}></itemref>")
                } else {
                    format!("<itemref {r}/>")
                }
            })
            .collect();
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Ghosts</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine>{itemrefs}</spine></package>"#
        );
        let docs: Vec<(String, String)> = chapters
            .iter()
            .map(|(id, title)| {
                (
                    format!("OEBPS/{id}.xhtml"),
                    format!(
                        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body><h1>{title}</h1><p>Text of {title}.</p></body></html>"#
                    ),
                )
            })
            .collect();
        let mut entries: Vec<(&str, &[u8])> = vec![("OEBPS/content.opf", opf.as_bytes())];
        entries.extend(docs.iter().map(|(p, d)| (p.as_str(), d.as_bytes())));
        EpubImporter.import(&build_epub(&entries))
    };
    let real = [r#"idref="c1""#, r#"idref="c2""#, r#"idref="c3""#];
    // A blank or missing idref names no manifest item either, and warns with an empty idref.
    let ghosts = [
        r#"idref="ghost-a""#,
        r#"idref="ghost-b" linear="no""#,
        r#"idref="""#,
        r#"linear="yes""#,
    ];
    let idref = |r: &str| match r.split_once(r#"idref=""#) {
        Some((_, rest)) => rest.split('"').next().unwrap_or_default().to_string(),
        None => String::new(),
    };
    for (ghost, paired) in ghosts.into_iter().flat_map(|g| [(g, false), (g, true)]) {
        for at in 0..=real.len() {
            for extra in [false, true] {
                let mut spine: Vec<&str> = real.to_vec();
                spine.insert(at, ghost);
                if extra {
                    spine.insert(0, r#"idref="ghost-c""#);
                }
                let work = import(&spine, paired)
                    .unwrap_or_else(|e| panic!("{spine:?} paired {paired}: {e}"));
                let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
                assert_eq!(titles, ["One", "Two", "Three"], "{spine:?}");
                let mut skipped: Vec<String> = work
                    .structured_import_warnings
                    .iter()
                    .filter_map(|w| match &w.detail {
                        Some(WarningDetail::EpubUnknownSpineIdref { idref }) => Some(idref.clone()),
                        _ => None,
                    })
                    .collect();
                skipped.sort();
                let mut expected: Vec<String> = spine
                    .iter()
                    .filter(|r| !real.contains(r))
                    .map(|r| idref(r))
                    .collect();
                expected.sort();
                assert_eq!(skipped, expected, "{spine:?}");
            }
        }
    }
    for paired in [false, true] {
        assert!(matches!(
            import(&ghosts, paired),
            Err(quire_core::importer::ImportError::NoContent(_))
        ));
    }
}

#[test]
fn untitled_linear_spine_files_after_toc_chapter_merge_while_non_linear_and_plates_stay_separate() {
    use quire_core::model::NodeKind;

    let opf = br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Drawing Craft</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1a" href="ch1_open.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1b" href="ch1_body1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1c" href="ch1_body2.xhtml" media-type="application/xhtml+xml"/>
    <item id="pl" href="plate.xhtml" media-type="application/xhtml+xml"/>
    <item id="nl" href="extra.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="img" href="plate.svg" media-type="image/svg+xml"/>
  </manifest>
  <spine>
    <itemref idref="c1a"/>
    <itemref idref="c1b"/>
    <itemref idref="c1c"/>
    <itemref idref="pl"/>
    <itemref idref="nl" linear="no"/>
    <itemref idref="c2"/>
  </spine>
</package>"#;
    let nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="ch1_open.xhtml">Chapter 1: Drawing</a></li><li><a href="ch2.xhtml">Chapter 2: Edges</a></li></ol></nav></body></html>"#;
    let c1a = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Drawing Craft</title></head><body><h1>Chapter 1: Drawing</h1><p>Opener paragraph.</p></body></html>"#;
    let c1b = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Drawing Craft</title></head><body><p>Body continuation one.</p></body></html>"#;
    let c1c = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>ch1_body2.xhtml</title></head><body><p>Body continuation two.</p></body></html>"#;
    let pl = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Plate</title></head><body><img src="plate.svg" alt="Frontispiece Plate"/></body></html>"#;
    let nl = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Non-linear</title></head><body><p>Standalone non-linear note.</p></body></html>"#;
    let c2 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head><body><h1>Chapter 2: Edges</h1><p>Second chapter prose.</p></body></html>"#;
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;

    let epub = build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/ch1_open.xhtml", c1a),
        ("OEBPS/ch1_body1.xhtml", c1b),
        ("OEBPS/ch1_body2.xhtml", c1c),
        ("OEBPS/plate.xhtml", pl),
        ("OEBPS/extra.xhtml", nl),
        ("OEBPS/ch2.xhtml", c2),
        ("OEBPS/plate.svg", svg),
    ]);
    let work = EpubImporter
        .import(&epub)
        .expect("import continuation epub");
    let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Chapter 1: Drawing",
            "Frontispiece Plate",
            "Non-linear",
            "Chapter 2: Edges",
        ],
        "untitled linear spine continuations must merge into Chapter 1 without inventing chapters"
    );
    let ch1_text = block_texts(&work.tree[0].blocks);
    assert_eq!(
        ch1_text,
        vec![
            "Opener paragraph.",
            "Body continuation one.",
            "Body continuation two.",
        ]
    );
    assert_eq!(work.tree[1].title, "Frontispiece Plate");
    assert_eq!(work.tree[3].kind, NodeKind::Chapter);
    assert_eq!(joined_spine_files(&work), 2);
}

fn joined_spine_files(work: &quire_core::model::Work) -> usize {
    work.structure_decision
        .as_ref()
        .and_then(|decision| decision.toc)
        .map_or(0, |toc| toc.joined_spine_files)
}

#[test]
fn a_one_entry_contents_over_many_spine_files_counts_the_files_it_joins() {
    let opf = br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>The Serial</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="p1" href="part1.xhtml" media-type="application/xhtml+xml"/>
    <item id="p2" href="part2.xhtml" media-type="application/xhtml+xml"/>
    <item id="p3" href="part3.xhtml" media-type="application/xhtml+xml"/>
    <item id="p4" href="part4.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="p1"/>
    <itemref idref="p2"/>
    <itemref idref="p3"/>
    <itemref idref="p4"/>
  </spine>
</package>"#;
    let nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="part1.xhtml">The Serial</a></li></ol></nav></body></html>"#;
    let file = |n: usize| {
        let heading = if n == 1 { "<h1>The Serial</h1>" } else { "" };
        format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>The Serial</title></head><body>{heading}<p>Chapter {n}</p><p>Installment {n} prose.</p></body></html>"#
        )
    };
    let files: Vec<String> = (1..=4).map(file).collect();
    let epub = build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/part1.xhtml", files[0].as_bytes()),
        ("OEBPS/part2.xhtml", files[1].as_bytes()),
        ("OEBPS/part3.xhtml", files[2].as_bytes()),
        ("OEBPS/part4.xhtml", files[3].as_bytes()),
    ]);
    let work = EpubImporter.import(&epub).expect("import one-entry epub");
    assert_eq!(
        work.tree.len(),
        1,
        "the files join into the one listed chapter"
    );
    assert_eq!(joined_spine_files(&work), 3);
}

#[test]
fn non_english_untitled_chapters_stay_empty_and_internal_stems_or_long_titles_are_rejected() {
    use quire_core::diagnostics::WarningDetail;

    let long_title = "Um Título Extremamente Longo de Catálogo Bibliográfico ".repeat(10);
    let opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Memórias de Impressão</dc:title><dc:language>pt-BR</dc:language></metadata>
  <manifest>
    <item id="a" href="Fourth_Wing_epub-6.xhtml" media-type="application/xhtml+xml"/>
    <item id="b" href="images/Map3.xhtml" media-type="application/xhtml+xml"/>
    <item id="c" href="pg_2.xhtml" media-type="application/xhtml+xml"/>
    <item id="d" href="long.xhtml" media-type="application/xhtml+xml"/>
    <item id="e" href="book_dup.xhtml" media-type="application/xhtml+xml"/>
    <item id="f" href="plate.xhtml" media-type="application/xhtml+xml"/>
    <item id="m" href="images/Map3.svg" media-type="image/svg+xml"/>
  </manifest>
  <spine>
    <itemref idref="a"/>
    <itemref idref="b"/>
    <itemref idref="c"/>
    <itemref idref="d"/>
    <itemref idref="e"/>
    <itemref idref="f"/>
  </spine>
</package>"#
        .as_bytes();
    let a = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Fourth_Wing_epub-6</title></head><body><p>Primeiro texto.</p></body></html>"#;
    let b = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>images</title></head><body><p>Segundo texto.</p></body></html>"#;
    let c = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>pg_2</title></head><body><p>Terceiro texto.</p></body></html>"#;
    let d = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{long_title}</title></head><body><p>Quarto texto.</p></body></html>"#
    );
    let e = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Memórias de Impressão</title></head><body><p>Quinto texto.</p></body></html>"#.as_bytes();
    let f = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Map3</title></head><body><img src="images/Map3.svg" alt="Map3"/></body></html>"#;
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;

    let epub = build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/Fourth_Wing_epub-6.xhtml", a),
        ("OEBPS/images/Map3.xhtml", b),
        ("OEBPS/pg_2.xhtml", c),
        ("OEBPS/long.xhtml", d.as_bytes()),
        ("OEBPS/book_dup.xhtml", e),
        ("OEBPS/plate.xhtml", f),
        ("OEBPS/images/Map3.svg", svg),
    ]);
    let work = EpubImporter
        .import(&epub)
        .expect("import pt-BR untitled epub");
    assert_eq!(work.tree.len(), 6);
    for node in &work.tree {
        assert_eq!(
            node.title, "",
            "internal stems, folder names, book titles, and English Chapter N must not be stored"
        );
    }
    let decision = work.structure_decision.as_ref().unwrap();
    assert_eq!(decision.untitled_chapters, 6);
    assert!(work.structured_import_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ImportUntitledHeadings {
            untitled_chapters: 6,
            untitled_parts: 0,
        })
    )));
}

#[test]
fn toc_heading_dedup_strips_chapter_prefix_variants_and_counts_only_chapters() {
    use quire_core::model::NodeKind;

    let opf = br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>Microservices</dc:title><dc:language>en</dc:language></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="pre" href="preface.xhtml" media-type="application/xhtml+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="c3" href="c3.xhtml" media-type="application/xhtml+xml"/>
    <item id="idx" href="index.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="pre"/>
    <itemref idref="c1"/>
    <itemref idref="c2"/>
    <itemref idref="c3"/>
    <itemref idref="idx"/>
  </spine>
</package>"#;
    let nav = br#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Nav</title></head><body><nav epub:type="toc"><ol><li><a href="preface.xhtml">Preface</a></li><li><a href="c1.xhtml">1. What Are Microservices?</a></li><li><a href="c2.xhtml">Chapter 2: Scaling</a></li><li><a href="c3.xhtml">3. Deployment</a></li><li><a href="index.xhtml">Index</a></li></ol></nav></body></html>"#;
    let pre = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Preface</title></head><body><h1>Preface</h1><p>Welcome.</p></body></html>"#;
    let c1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><h1>Chapter 1. What Are Microservices?</h1><p>Small autonomous services.</p></body></html>"#;
    let c2 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 2</title></head><body><h1>2. Scaling</h1><p>Horizontal growth.</p></body></html>"#;
    let c3 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 3</title></head><body><p>Chapter 3</p><h1>Deployment</h1><p>Ship safely.</p></body></html>"#;
    let idx = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Index</title></head><body><h1>Index</h1><p>A, B, C.</p></body></html>"#;

    let epub = build_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/preface.xhtml", pre),
        ("OEBPS/c1.xhtml", c1),
        ("OEBPS/c2.xhtml", c2),
        ("OEBPS/c3.xhtml", c3),
        ("OEBPS/index.xhtml", idx),
    ]);
    let work = EpubImporter.import(&epub).expect("import dedup epub");
    assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
    assert_eq!(
        block_texts(&work.tree[1].blocks),
        vec!["Small autonomous services."]
    );
    assert_eq!(
        block_texts(&work.tree[2].blocks),
        vec!["Horizontal growth."]
    );
    assert_eq!(block_texts(&work.tree[3].blocks), vec!["Ship safely."]);
    assert_eq!(work.tree[4].kind, NodeKind::BackMatter);

    let decision = work.structure_decision.as_ref().unwrap();
    assert_eq!(
        decision.chapter_count,
        work.chapter_nodes().len(),
        "StructureDecision.chapter_count must match NodeKind::Chapter leaves"
    );
    assert_eq!(decision.chapter_count, 3);
}

#[test]
fn nav_group_labels_lose_edge_whitespace_of_every_kind_and_keep_inner_typographic_spaces() {
    let nav = "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><body><nav epub:type=\"toc\"><ol>\
        <li><span epub:type=\"part\">&#160; Part\u{a0}I &#160;</span><ol><li><a href=\"c1.xhtml\">C1</a></li></ol></li>\
        </ol></nav></body></html>";
    let toc = crate::opf::parse_epub3_nav(nav, "OEBPS", &mut budget::ImportContentBudget::new())
        .expect("nav parses");
    assert_eq!(toc.entries[0].label, "Part\u{a0}I");
}
