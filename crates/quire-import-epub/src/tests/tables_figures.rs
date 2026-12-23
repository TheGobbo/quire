use super::*;
use base64::Engine as _;
use quire_core::model::Inline;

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
            .any(|b| matches!(b, Block::List { ordered: true, items, .. } if items.len() == 2))
    );
    assert!(
        ch1.blocks
            .iter()
            .any(|b| matches!(b, Block::List { ordered: false, items, .. } if items.len() == 1))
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
fn figure_ends_an_unclosed_paragraph_and_keeps_its_own_direction() {
    // The implicit close must release the paragraph's frames before the figure opens.
    // Releasing them at the inner div would also drop the figure's RTL direction.
    let blocks = import_chapter_blocks(
        r#"<blockquote dir="ltr"><p>unclosed<figure dir="rtl"><div style="text-align:end">in figure</div></figure></blockquote>"#,
    );
    let Block::BlockQuote(children) = &blocks[0] else {
        panic!("expected a blockquote, got {blocks:?}");
    };
    assert_eq!(block_texts(children), ["unclosed", "in figure"]);
    assert_eq!(children[1].align(), Some(TextAlign::Left));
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
        matches!(&blocks[0], Block::List { ordered: false, items, .. } if items.len() == 2),
        "expected one list with two items, got {blocks:?}"
    );
}

#[test]
fn images_inside_sentences_are_counted_in_one_notice_per_book() {
    use quire_core::diagnostics::WarningDetail;

    let moved = |work: &Work| -> Vec<usize> {
        work.structured_import_warnings
            .iter()
            .filter_map(|w| match w.detail {
                Some(WarningDetail::ImportInlineImagesMoved { count }) => Some(count),
                _ => None,
            })
            .collect()
    };
    let img = r#"<img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" alt="rune"/>"#;
    let import = |chapters: [&str; 2]| {
        let opf = r#"<?xml version="1.0"?><package version="2.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Runes</dc:title><dc:language>en</dc:language></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="b" href="b.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let docs = chapters.map(|body| {
            format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head/><body>{body}</body></html>"#
            )
        });
        EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/a.xhtml", docs[0].as_bytes()),
                ("OEBPS/b.xhtml", docs[1].as_bytes()),
            ]))
            .expect("two chapters")
    };

    // Two in one paragraph, one each in a heading, a list item, and a table cell.
    let work = import([
        &format!("<h1>One</h1><p>The rune {img} means journey, and {img} means home.</p>"),
        &format!(
            "<h1>Two</h1><h2>The {img} rune</h2><ul><li>Take {img} along</li></ul><table><tr><td>Read {img} here</td></tr></table>"
        ),
    ]);
    assert_eq!(moved(&work), [5]);

    // An image on a line of its own interrupts no sentence in any kind of text: after a break with
    // styled space behind it, in a block of its own, or styled as one.
    let shapes = [
        format!("A<br/>{img}<br/>B"),
        format!("A<br/><em> </em><b>\n</b>{img}<br/>B"),
        format!(r#"A<span style="display: block">{img}</span>B"#),
        // At the end of its line, with the next line after it.
        format!(r#"<span style="display: block">A{img}</span>B"#),
        format!("A{img}<br/>B"),
        format!(
            "A{}B",
            img.replace("<img ", r#"<img style="display: block" "#)
        ),
    ];
    for shape in &shapes {
        for (open, close) in [
            ("<p>", "</p>"),
            ("<h2>", "</h2>"),
            ("<ul><li>", "</li></ul>"),
            ("<table><tr><td>", "</td></tr></table>"),
            ("<table><tr><th>", "</th></tr></table>"),
        ] {
            let work = import([&format!("<h1>One</h1>{open}{shape}{close}"), "<h1>Two</h1>"]);
            assert_eq!(moved(&work), [] as [usize; 0], "{open}{shape}");
            let blocks = &work.tree[0].blocks;
            let images = blocks
                .iter()
                .filter(|b| matches!(b, Block::Image { .. }))
                .count();
            assert_eq!(images, 1, "{open}{shape}");
        }
    }
    let boxed = format!("<ul><li><p>A</p><p>{img}</p><p>B</p></li></ul>");
    let work = import([&format!("<h1>One</h1>{boxed}"), "<h1>Two</h1>"]);
    assert_eq!(moved(&work), [] as [usize; 0]);
    // Text on both sides of it on one line is a sentence, also after an earlier line.
    let work = import([
        &format!(
            "<h1>One</h1><ul><li>A {img}<br/>B {img} C</li></ul><h2>A {img}<br/>B {img} C</h2>"
        ),
        "<h1>Two</h1>",
    ]);
    assert_eq!(moved(&work), [2]);
    // A block around the whole sentence does not put the image on a line of its own.
    for (open, close) in [("<ul><li>", "</li></ul>"), ("<h2>", "</h2>")] {
        let sentence = format!(r#"{open}<span style="display: block">A{img}B</span>{close}"#);
        let work = import([&format!("<h1>One</h1>{sentence}"), "<h1>Two</h1>"]);
        assert_eq!(moved(&work), [1], "{open}");
    }

    // An image before the text, after it, or on a line of its own keeps its place.
    let work = import([
        &format!("<h1>One</h1><p>{img}Text after.</p><p>Text before. {img}</p>"),
        &format!(
            "<h1>Two</h1><p>First line<br/>{img}<br/>second line</p><p>{img}</p><ul><li>{img} item</li><li>item {img}</li></ul><table><tr><td>{img}</td><td>Cell</td></tr></table>"
        ),
    ]);
    assert_eq!(moved(&work), [] as [usize; 0]);

    let html = format!("<html><body><h1>One</h1><p>The rune {img} is old.</p></body></html>");
    let work = crate::HtmlImporter
        .import(html.as_bytes())
        .expect("HTML file");
    assert_eq!(moved(&work), [1]);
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

    // 2. `<h2><img> Subheading</h2>` keeps source order: the image, then one Block::Heading.
    assert!(matches!(&blocks[3], Block::Image { .. }), "{blocks:?}");
    assert!(
        matches!(&blocks[4], Block::Heading { level: 2, .. } if blocks[4].plain_text() == "Subheading"),
        "expected Heading after its leading image, got {:?}",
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
    let Block::List { ordered, items, .. } = &blocks[8] else {
        panic!("expected List at index 8, got {:?}", blocks[8]);
    };
    assert!(!ordered);
    assert_eq!(items.len(), 3, "list must stay intact: {items:?}");
    assert!(matches!(&blocks[9], Block::Image { .. }), "{blocks:?}");

    // 6. `<img>` inside `<h2>` keeps ONE intact Heading followed by the image so NCX title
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

    // 7. Unresolvable/missing `<img/>` inside `<p>` must never split the paragraph.
    let missing_img = import_chapter_blocks(r#"<p>Alpha <img src="missing.png"/> gamma</p>"#);
    assert_eq!(missing_img.len(), 1, "{missing_img:?}");
    assert_eq!(missing_img[0].plain_text(), "Alpha gamma");

    // 8. Bare text inside `<div>` around an inline `<img>` also stays one intact paragraph.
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

    // 9. `<figure><blockquote><img/></blockquote><figcaption>` attaches caption to the nested image.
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

    // 10. Pretty-printed, `<br/>`-only, and zero-width-space spacer cells keep Image BEFORE Table/List.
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

    // 11. Sibling images inside multi-cell layout tables and multi-item lists stay grouped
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
fn text_between_table_rows_stays_out_of_the_cells_and_keeps_the_table_whole() {
    // Text after a row is a paragraph below the table. Later rows stay rows.
    let after_row = import_chapter_blocks(
        "<table><tr><td>A</td><td>B</td></tr>note<tr><td>C</td><td>D</td></tr></table>",
    );
    assert_eq!(after_row.len(), 2, "{after_row:?}");
    assert_eq!(table_cells(&after_row[0]), [["A", "B"], ["C", "D"]]);
    assert_eq!(after_row[1].plain_text(), "note");

    // Text ahead of the first row is a paragraph above the table.
    let before_rows = import_chapter_blocks("<table>Loose title<tr><td>a</td></tr></table>");
    assert_eq!(before_rows.len(), 2, "{before_rows:?}");
    assert_eq!(before_rows[0].plain_text(), "Loose title");
    assert_eq!(table_cells(&before_rows[1]), [["a"]]);

    // A block inside a row that has no cell yet is stray markup, not the end of the table.
    let in_row = import_chapter_blocks(
        "<table><tr><td>A</td></tr><tr><p>stray</p><td>B</td></tr><tr><td>C</td></tr></table>",
    );
    assert_eq!(in_row.len(), 2, "{in_row:?}");
    assert_eq!(table_cells(&in_row[0]), [["A"], ["B"], ["C"]]);
    assert_eq!(in_row[1].plain_text(), "stray");

    // One run of stray text is one paragraph, entities and inline markup included.
    let one_run = import_chapter_blocks(
        "<table><tr><td>A</td></tr>one &amp; <i>two</i> three<tr><td>B</td></tr></table>",
    );
    assert_eq!(one_run.len(), 2, "{one_run:?}");
    assert_eq!(table_cells(&one_run[0]), [["A"], ["B"]]);
    assert_eq!(one_run[1].plain_text(), "one & two three");

    // A block container between rows is no reason to end the table once it has closed, or
    // once a row has started inside it: the rows after the text still belong to the table.
    for body in [
        "<table><tr><td>A</td></tr><div></div>note<tr><td>B</td></tr><tr><td>C</td></tr></table>",
        "<table><tr><td>A</td></tr><div><tr><td>B</td></tr>note</div><tr><td>C</td></tr></table>",
    ] {
        let blocks = import_chapter_blocks(body);
        assert_eq!(blocks.len(), 2, "{body}: {blocks:?}");
        assert_eq!(table_cells(&blocks[0]), [["A"], ["B"], ["C"]], "{body}");
        assert_eq!(blocks[1].plain_text(), "note", "{body}");
    }

    // Format characters that draw nothing are not text: the table is the only block.
    let invisible = "&#8206;&#8207;&#1564;&#8288;&#173;&#8234;&#8235;&#8236;&#8237;&#8238;&#8294;&#8295;&#8296;&#8297;";
    for body in [
        format!("<table><tr><td>A</td></tr>{invisible}<tr><td>B</td></tr></table>"),
        format!("<table><tr>{invisible}<td>A</td></tr><tr><td>B</td></tr></table>"),
        format!("<table>{invisible}<tr><td>A</td></tr><tr><td>B</td></tr></table>"),
    ] {
        let blocks = import_chapter_blocks(&body);
        assert_eq!(blocks.len(), 1, "{body}: {blocks:?}");
        assert_eq!(table_cells(&blocks[0]), [["A"], ["B"]], "{body}");
    }
}

#[test]
fn unclosed_table_ends_at_a_block_or_at_text_in_a_later_container() {
    // Text in a block container opened after the last row ends the table.
    let text_ends = import_chapter_blocks(
        "<div><table><tr><td>x</td></tr></div><div>more prose</div><p>tail</p>",
    );
    assert_eq!(text_ends.len(), 3, "{text_ends:?}");
    assert_eq!(table_cells(&text_ends[0]), [["x"]]);
    assert_eq!(block_texts(&text_ends[1..]), ["more prose", "tail"]);

    // A block element after a closed row ends the table and keeps its own kind.
    let block_ends = import_chapter_blocks("<table><tr><td>x</td></tr><h2>Next</h2><p>Body</p>");
    assert_eq!(block_ends.len(), 3, "{block_ends:?}");
    assert_eq!(table_cells(&block_ends[0]), [["x"]]);
    assert!(matches!(&block_ends[1], Block::Heading { level: 2, .. }));
    assert_eq!(block_ends[2].plain_text(), "Body");

    // So does a block element after the cells of a row that was never closed.
    let open_row = import_chapter_blocks("<table><tr><td>x</td><h2>Next</h2><p>Body</p>");
    assert_eq!(open_row.len(), 3, "{open_row:?}");
    assert_eq!(table_cells(&open_row[0]), [["x"]]);
    assert!(matches!(&open_row[1], Block::Heading { level: 2, .. }));

    // A row left open ends where the next row starts and keeps its cells.
    let open_tr = import_chapter_blocks("<table><tr><td>a</td><tr><td>b</td></tr></table>");
    assert_eq!(open_tr.len(), 1, "{open_tr:?}");
    assert_eq!(table_cells(&open_tr[0]), [["a"], ["b"]]);

    // Preformatted text and a definition list start prose after the table too.
    for (block, texts) in [
        ("<pre>code line</pre>", vec!["code line", "tail"]),
        (
            "<dl><dt>term</dt><dd>meaning</dd></dl>",
            vec!["term", "meaning", "tail"],
        ),
    ] {
        let blocks =
            import_chapter_blocks(&format!("<table><tr><td>x</td></tr>{block}<p>tail</p>"));
        assert_eq!(table_cells(&blocks[0]), [["x"]], "{blocks:?}");
        assert_eq!(block_texts(&blocks[1..]), texts);
    }
}

#[test]
fn note_between_the_cells_of_an_unclosed_table_goes_out_before_it() {
    // The note opens a paragraph in the flow around the table. When the end of the document
    // or of an element around the table ends it, that paragraph closes first, before the table
    // and the stray text kept beside it.
    let note = r##"<aside epub:type="footnote" id="n"><p>N</p></aside>"##;
    let cited = r##"<table><tr><td>a</td></tr><a epub:type="noteref" href="#n">1</a> stray "##;
    for (body, texts) in [
        (format!("{note}{cited}"), vec![" [N]", "a", "stray"]),
        (
            format!("{note}<div>{cited}</div><p>more</p>"),
            vec![" [N]", "a", "stray", "more"],
        ),
        // A block that breaks the table ends it before the paragraph.
        (
            format!("{note}{cited}<p>next</p>"),
            vec!["a", "stray", " [N]", "next"],
        ),
    ] {
        let blocks = import_chapter_blocks(&body);
        assert_eq!(block_texts(&blocks), texts, "{body}");
    }
}

#[test]
fn fragment_anchor_in_a_table_moves_the_whole_table_to_its_section() {
    let sections = |body: &str| {
        let work = import_fragment_book(&[("Part One", "f0"), ("Part Two", "f1")], body);
        assert_eq!(work.tree.len(), 2, "{:?}", work.tree);
        assert_eq!(work.tree[1].title, "Part Two");
        (work.tree[0].blocks.clone(), work.tree[1].blocks.clone())
    };

    // An anchor on a cell.
    let (one, two) = sections(
        r#"<p id="f0">Intro</p><table><tr><td>a</td><td id="f1">b</td></tr><tr><td>c</td></tr></table><p>After</p>"#,
    );
    assert_eq!(block_texts(&one), ["Intro"]);
    assert_eq!(two.len(), 2, "{two:?}");
    assert_eq!(table_cells(&two[0]), [vec!["a", "b"], vec!["c"]]);
    assert_eq!(two[1].plain_text(), "After");

    // An anchor on the caption.
    let (one, two) = sections(
        r#"<p id="f0">Intro</p><table><caption id="f1">Weights</caption><tr><td>x</td></tr></table>"#,
    );
    assert_eq!(block_texts(&one), ["Intro"]);
    assert_eq!(two.len(), 2, "{two:?}");
    assert_eq!(two[0].plain_text(), "Weights");
    assert_eq!(table_cells(&two[1]), [["x"]]);

    // An unclosed table belongs to the section it started in: an anchor on a later block
    // container, or on a later heading, ends the table before the section splits.
    for tail in [
        r#"<div id="f1"><p>Second part</p></div>"#,
        r#"<h2 id="f1">Second heading</h2><p>Second part</p>"#,
    ] {
        let (one, two) = sections(&format!(
            r#"<p id="f0">Intro</p><table><tr><td>x</td></tr>{tail}"#
        ));
        assert_eq!(one.len(), 2, "{tail}: {one:?}");
        assert_eq!(table_cells(&one[1]), [["x"]], "{tail}");
        assert_eq!(two.last().unwrap().plain_text(), "Second part", "{tail}");
        assert!(
            !two.iter().any(|b| matches!(b, Block::Table { .. })),
            "{tail}: {two:?}"
        );
    }
}

#[test]
fn stray_ends_after_a_plate_preserve_the_plate_and_following_prose() {
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    for stray in ["</h1>", "</span>", "</h3></strong>"] {
        let blocks = import_chapter_blocks(&format!(
            r#"<img src="data:image/png;base64,{png}" alt="Plate"/>{stray}<p>After</p>"#
        ));
        assert!(
            matches!(&blocks[..], [Block::Image { alt, .. }, tail] if alt == "Plate" && tail.plain_text() == "After"),
            "{stray}: {blocks:?}"
        );
    }
}

#[test]
fn heading_images_keep_source_order_and_follow_their_heading_across_splits() {
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let img = |alt: &str| format!(r#"<img src="data:image/png;base64,{png}" alt="{alt}"/>"#);
    let is_image = |b: &Block, want: &str| matches!(b, Block::Image { alt, .. } if alt == want);

    // The ornament of a subheading comes ahead of it, as in the source.
    let sub = import_chapter_blocks(&format!(
        "<p>Lead</p><h3>{}Sub Title</h3><p>Body</p>",
        img("orn")
    ));
    assert_eq!(sub.len(), 4, "{sub:?}");
    assert!(is_image(&sub[1], "orn"), "{sub:?}");
    assert!(matches!(&sub[2], Block::Heading { level: 3, .. }));
    assert_eq!(sub[3].plain_text(), "Body");

    // An image after the heading text comes after the heading.
    let trailing = import_chapter_blocks(&format!("<h3>Sub Title{}</h3>", img("after")));
    assert_eq!(trailing.len(), 2, "{trailing:?}");
    assert!(matches!(&trailing[0], Block::Heading { level: 3, .. }));
    assert!(is_image(&trailing[1], "after"));

    // Inside a quote the image stays in the quote, ahead of its heading.
    let quoted = import_chapter_blocks(&format!(
        "<blockquote><h3>{}Quoted Title</h3><p>Quoted.</p></blockquote>",
        img("q")
    ));
    assert_eq!(quoted.len(), 1, "{quoted:?}");
    let Block::BlockQuote(children) = &quoted[0] else {
        panic!("expected a quote, got {quoted:?}");
    };
    assert!(is_image(&children[0], "q"), "{children:?}");
    assert!(matches!(&children[1], Block::Heading { level: 3, .. }));

    // A fragment anchor inside the heading takes the heading and its leading image to the
    // new section. The image that ends the section before it stays there.
    let work = import_fragment_book(
        &[("Part One", "f0"), ("Part Two", "f1")],
        &format!(
            r#"<h2 id="f0">Head One</h2><p>First.</p>{}<h2>{}<a id="f1"/>Head Two</h2><p>Second.</p>"#,
            img("tail"),
            img("orn")
        ),
    );
    assert_eq!(work.tree.len(), 2, "{:?}", work.tree);
    assert!(is_image(work.tree[0].blocks.last().unwrap(), "tail"));
    let two = &work.tree[1].blocks;
    assert_eq!(two.len(), 3, "{two:?}");
    assert!(is_image(&two[0], "orn"), "{two:?}");
    assert!(
        matches!(&two[1], Block::Heading { level: 2, .. } if two[1].plain_text() == "Head Two"),
        "{two:?}"
    );
    assert_eq!(two[2].plain_text(), "Second.");

    // Single-file heading split: every image inside a heading moves into that heading's
    // chapter. An image that only precedes a heading ends the chapter before it, and so does
    // the image of a heading with no text, which is not part of the heading after it.
    let split = EpubImporter
        .import(&build_single_chapter_epub(
            &format!(
                "<h2>Chapter 1</h2><p>First.</p>{}<h2>Chapter 2</h2><p>Second.</p>{}<h2>{}</h2><h2>{}{}Chapter 3</h2><p>Third.</p>",
                img("tail1"),
                img("tail2"),
                img("solo"),
                img("orn3a"),
                img("orn3b")
            ),
            false,
        ))
        .unwrap();
    assert_eq!(split.tree.len(), 3, "{:?}", split.tree);
    assert!(is_image(split.tree[0].blocks.last().unwrap(), "tail1"));
    let two = &split.tree[1].blocks;
    assert_eq!(two.len(), 3, "{two:?}");
    assert_eq!(two[0].plain_text(), "Second.");
    assert!(is_image(&two[1], "tail2"));
    assert!(is_image(&two[2], "solo"));
    let three = &split.tree[2].blocks;
    assert_eq!(three.len(), 3, "{three:?}");
    assert!(is_image(&three[0], "orn3a"));
    assert!(is_image(&three[1], "orn3b"));
    assert_eq!(three[2].plain_text(), "Third.");

    // The image that opens a heading is not body text of the heading before it: a heading
    // followed only by the next heading's ornament still has no body, so nothing is split.
    let outline = EpubImporter
        .import(&build_single_chapter_epub(
            &format!(
                "<h2>Contents</h2><h2>{}Only Chapter</h2><p>Body.</p>",
                img("orn")
            ),
            false,
        ))
        .unwrap();
    assert_eq!(outline.tree.len(), 1, "{:?}", outline.tree);
}

#[test]
fn tables_handle_unclosed_eof_captions_empty_cells_interleaved_images_and_svg_metadata() {
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let img_a = format!(r#"<img src="data:image/png;base64,{png}" alt="A"/>"#);
    let img_b = format!(r#"<img src="data:image/png;base64,{png}" alt="B"/>"#);

    // 1. Unclosed `<table>` at EOF still flushes its rows instead of dropping them.
    let eof_tbl =
        import_chapter_blocks("<table><tr><th>Key</th><th>Val</th></tr><tr><td>A</td><td>1</td>");
    assert_eq!(eof_tbl.len(), 1, "{eof_tbl:?}");
    let Block::Table { headers, rows } = &eof_tbl[0] else {
        panic!("expected Table at EOF, got {eof_tbl:?}");
    };
    assert_eq!(headers.len(), 2);
    assert_eq!(rows.len(), 1);

    // 2. Unclosed `<table>` followed by prose/headings auto-closes instead of dropping the rest of the file.
    let unclosed_mid = import_chapter_blocks(
        "<table><tr><td>Cell 1</td></tr><p>Prose after unclosed table.</p><h2>Subheading</h2><p>More prose.</p>",
    );
    assert_eq!(unclosed_mid.len(), 4, "{unclosed_mid:?}");
    assert!(matches!(&unclosed_mid[0], Block::Table { .. }));
    assert_eq!(unclosed_mid[1].plain_text(), "Prose after unclosed table.");
    assert!(matches!(&unclosed_mid[2], Block::Heading { level: 2, .. }));
    assert_eq!(unclosed_mid[3].plain_text(), "More prose.");

    // 3. Table `<caption>` and self-closed `<td/>` / `<th/>` cells preserve order and column count.
    let cap_tbl = import_chapter_blocks(
        r#"<table><caption style="text-align: center">Table 1. Weights</caption><tr><th>Name</th><th/><th>Oz</th></tr><tr><td>Linen</td><td/><td>4</td></tr></table>"#,
    );
    assert_eq!(cap_tbl.len(), 2, "{cap_tbl:?}");
    assert_eq!(cap_tbl[0].plain_text(), "Table 1. Weights");
    assert_eq!(cap_tbl[0].align(), Some(TextAlign::Center));
    let Block::Table { headers, rows } = &cap_tbl[1] else {
        panic!("expected Table after caption, got {cap_tbl:?}");
    };
    assert_eq!(
        headers.len(),
        3,
        "self-closed <th/> must preserve column slot: {headers:?}"
    );
    assert!(headers[1].is_empty());
    assert_eq!(
        rows[0].len(),
        3,
        "self-closed <td/> must preserve column slot: {rows:?}"
    );
    assert!(rows[0][1].is_empty());

    // 4. Interleaved images inside tables and lists respect document order instead of hoisting
    //    trailing images ahead of preceding prose rows/items.
    let interleaved_tbl = import_chapter_blocks(&format!(
        "<table><tr><td>{img_a}Fig. 1</td></tr><tr><td>Middle text</td></tr><tr><td>{img_b}Fig. 2</td></tr></table>"
    ));
    assert_eq!(interleaved_tbl.len(), 3, "{interleaved_tbl:?}");
    assert!(matches!(&interleaved_tbl[0], Block::Image { alt, .. } if alt == "A"));
    assert!(matches!(&interleaved_tbl[1], Block::Table { .. }));
    assert!(matches!(&interleaved_tbl[2], Block::Image { alt, .. } if alt == "B"));

    let cell_sandwiched = import_chapter_blocks(&format!(
        "<table><tr><td>{img_a} Caption {img_b}</td></tr></table>"
    ));
    assert_eq!(cell_sandwiched.len(), 3, "{cell_sandwiched:?}");
    assert!(matches!(&cell_sandwiched[0], Block::Image { alt, .. } if alt == "A"));
    assert!(matches!(&cell_sandwiched[1], Block::Table { .. }));
    assert!(matches!(&cell_sandwiched[2], Block::Image { alt, .. } if alt == "B"));

    let interleaved_list = import_chapter_blocks(&format!(
        "<ul><li>{img_a}</li><li>One</li><li>Two</li><li>{img_b}</li></ul>"
    ));
    assert_eq!(interleaved_list.len(), 3, "{interleaved_list:?}");
    assert!(matches!(&interleaved_list[0], Block::Image { alt, .. } if alt == "A"));
    assert!(matches!(&interleaved_list[1], Block::List { items, .. } if items.len() == 2));
    assert!(matches!(&interleaved_list[2], Block::Image { alt, .. } if alt == "B"));

    let hr_then_list_img =
        import_chapter_blocks(&format!("<ul><hr/><li>One</li><li>Two {img_b}</li></ul>"));
    assert_eq!(hr_then_list_img.len(), 3, "{hr_then_list_img:?}");
    assert!(matches!(&hr_then_list_img[0], Block::SceneBreak));
    assert!(matches!(&hr_then_list_img[1], Block::List { items, .. } if items.len() == 2));
    assert!(matches!(&hr_then_list_img[2], Block::Image { alt, .. } if alt == "B"));

    // 5. `<svg>` `<title>`, `<desc>`, and `<metadata>` text is not body prose, while `<svg><image>` imports.
    let svg_blocks = import_chapter_blocks(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><title>Cover SVG Title</title><desc>Decorative engraving description</desc><metadata><creator>Engraver credit</creator></metadata><image width="10" height="10" xlink:href="data:image/png;base64,{png}"/></svg><p>After SVG.</p>"#
    ));
    assert_eq!(
        svg_blocks.len(),
        2,
        "SVG title/desc/metadata must not become prose: {svg_blocks:?}"
    );
    assert!(matches!(&svg_blocks[0], Block::Image { .. }));
    assert_eq!(svg_blocks[1].plain_text(), "After SVG.");
}

#[test]
fn closed_vs_unclosed_tables_stray_blocks_cell_paragraphs_and_bidi_marks() {
    // Closed tables keep all rows intact when stray non-cell blocks appear inside them,
    // emitting stray text as distinct paragraphs beside the table.
    let empty_p = import_chapter_blocks(
        "<table><tr><td>A</td></tr><p/><tr><td>B</td></tr><tr><td>C</td></tr></table>",
    );
    assert_eq!(empty_p.len(), 1, "{empty_p:?}");
    assert_eq!(
        table_cells(&empty_p[0]),
        vec![vec!["A"], vec!["B"], vec!["C"]]
    );

    let lead_p = import_chapter_blocks(
        "<table><p>Table 1. Title para</p><tr><td>x</td></tr><tr><td>y</td></tr></table>",
    );
    assert_eq!(lead_p.len(), 2, "{lead_p:?}");
    assert_eq!(lead_p[0].plain_text(), "Table 1. Title para");
    assert_eq!(table_cells(&lead_p[1]), vec![vec!["x"], vec!["y"]]);

    let mid_h3 = import_chapter_blocks(
        "<table><tr><td>A</td></tr><h3>Section in table</h3><tr><td>B</td><td>B2</td></tr><tr><td>C</td></tr></table>",
    );
    assert_eq!(mid_h3.len(), 2, "{mid_h3:?}");
    assert_eq!(
        table_cells(&mid_h3[0]),
        vec![vec!["A"], vec!["B", "B2"], vec!["C"]]
    );
    assert_eq!(mid_h3[1].plain_text(), "Section in table");

    let mid_div = import_chapter_blocks(
        "<table><tr><td>x</td></tr><div>note in div</div><tr><td>y</td></tr></table>",
    );
    assert_eq!(mid_div.len(), 2, "{mid_div:?}");
    assert_eq!(table_cells(&mid_div[0]), vec![vec!["x"], vec!["y"]]);
    assert_eq!(mid_div[1].plain_text(), "note in div");

    // Stray paragraphs stay separate, `<br/>` inserts a space in stray text, and unclosed
    // tables with a trailing empty `<tr>` or unclosed `<td>`/`<caption>` still close on headings.
    let two_stray = import_chapter_blocks("<table><tr><p>one</p><p>two</p><td>B</td></tr></table>");
    assert_eq!(two_stray.len(), 3, "{two_stray:?}");
    assert_eq!(two_stray[0].plain_text(), "one");
    assert_eq!(two_stray[1].plain_text(), "two");
    assert_eq!(table_cells(&two_stray[2]), vec![vec!["B"]]);

    let stray_br = import_chapter_blocks(
        "<table><tr><td>A</td></tr>line one<br/>line two<tr><td>B</td></tr></table>",
    );
    assert_eq!(stray_br.len(), 2, "{stray_br:?}");
    assert_eq!(table_cells(&stray_br[0]), vec![vec!["A"], vec!["B"]]);
    assert_eq!(stray_br[1].plain_text(), "line one line two");

    let unclosed_empty_tr_work = EpubImporter
        .import(&build_single_chapter_epub(
            "<table><tr><td>a</td></tr><tr><div><h2>Chapter Two</h2><p>Para one.</p><h2>Chapter Three</h2><p>Para two.</p></div>",
            false,
        ))
        .expect("unclosed table with trailing empty tr");
    assert_eq!(
        unclosed_empty_tr_work.tree.len(),
        3,
        "headings after unclosed table split into chapters: {:?}",
        unclosed_empty_tr_work.tree
    );
    assert_eq!(
        table_cells(&unclosed_empty_tr_work.tree[0].blocks[0]),
        vec![vec!["a"]]
    );
    assert_eq!(unclosed_empty_tr_work.tree[1].title, "Chapter Two");
    assert_eq!(
        block_texts(&unclosed_empty_tr_work.tree[1].blocks),
        vec!["Para one."]
    );
    assert_eq!(unclosed_empty_tr_work.tree[2].title, "Chapter Three");
    assert_eq!(
        block_texts(&unclosed_empty_tr_work.tree[2].blocks),
        vec!["Para two."]
    );

    let unclosed_td =
        import_chapter_blocks("<table><tr><td>last cell<p>Prose</p><h2>Chapter 2</h2><p>rest</p>");
    assert_eq!(unclosed_td.len(), 3, "{unclosed_td:?}");
    assert_eq!(table_cells(&unclosed_td[0]), vec![vec!["last cell Prose"]]);
    assert!(matches!(&unclosed_td[1], Block::Heading { level: 2, .. }));
    assert_eq!(unclosed_td[1].plain_text(), "Chapter 2");
    assert_eq!(unclosed_td[2].plain_text(), "rest");

    let unclosed_cap = import_chapter_blocks("<table><caption>Cap<h2>Chapter 2</h2><p>rest</p>");
    assert_eq!(unclosed_cap.len(), 3, "{unclosed_cap:?}");
    assert_eq!(unclosed_cap[0].plain_text(), "Cap");
    assert!(matches!(&unclosed_cap[1], Block::Heading { level: 2, .. }));
    assert_eq!(unclosed_cap[2].plain_text(), "rest");

    // Multiple `<p>` inside `<td>` or `<li>` join with a space instead of gluing words.
    let cell_paras = import_chapter_blocks(
        "<table><tr><td><p>First para.</p><p>Second para.</p></td></tr></table>",
    );
    assert_eq!(
        table_cells(&cell_paras[0]),
        vec![vec!["First para. Second para."]]
    );
    let list_paras =
        import_chapter_blocks("<ul><li><p>First para.</p><p>Second para.</p></li></ul>");
    assert_eq!(list_paras.len(), 1, "{list_paras:?}");
    assert_eq!(list_paras[0].plain_text(), "• First para. Second para.");

    // Bidi-only text and break-only spacer paragraphs/headings produce no blocks.
    let bidi_blocks =
        import_chapter_blocks("<p>a</p>&#8207;<p><br/></p><h1><br/></h1><p>b</p><h3>&#8207;</h3>");
    assert_eq!(block_texts(&bidi_blocks), vec!["a", "b"]);

    // `<caption>` inside `<td>` stays inside the cell instead of tearing the row.
    let inner_cap = import_chapter_blocks(
        "<table><tr><td><caption>inner cap</caption>a</td><td>b</td></tr></table>",
    );
    assert_eq!(inner_cap.len(), 1, "{inner_cap:?}");
    assert_eq!(table_cells(&inner_cap[0]), vec![vec!["inner cap a", "b"]]);

    // Styled trailing whitespace before a block boundary inside a cell adds no doubled space.
    let styled_cell = import_chapter_blocks("<table><tr><td><em>x </em><p>y</p></td></tr></table>");
    assert_eq!(table_cells(&styled_cell[0]), vec![vec!["x y"]]);
}

#[test]
fn epub_ordered_list_preserves_start_type_css_style_and_li_value() {
    use quire_core::model::OrderedListStyle;

    let blocks = import_chapter_blocks(concat!(
        r#"<ol start="3"><li>Step three</li><li>Step four</li></ol>"#,
        r#"<ol type="a"><li>Option alpha</li><li>Option beta</li></ol>"#,
        r#"<ol style="list-style-type: upper-roman"><li>First Roman</li></ol>"#,
        r#"<ol><li value="7">Seventh</li><li>Eighth</li></ol>"#,
    ));
    assert_eq!(blocks.len(), 4, "{blocks:?}");
    assert!(matches!(
        blocks[0],
        Block::List {
            ordered: true,
            start: Some(3),
            list_style: None,
            ..
        }
    ));
    assert!(matches!(
        blocks[1],
        Block::List {
            ordered: true,
            start: None,
            list_style: Some(OrderedListStyle::LowerAlpha),
            ..
        }
    ));
    assert!(matches!(
        blocks[2],
        Block::List {
            ordered: true,
            start: None,
            list_style: Some(OrderedListStyle::UpperRoman),
            ..
        }
    ));
    assert!(matches!(
        blocks[3],
        Block::List {
            ordered: true,
            start: Some(7),
            list_style: None,
            ..
        }
    ));
}

#[test]
fn bidi_only_and_break_only_cells_and_list_items_hold_no_text() {
    let blocks = import_chapter_blocks(
        "<table><tr><td>A</td><td>&#x200F;</td></tr><tr><td><br/></td><td>&#x200F;</td></tr></table>\
         <ul><li>one</li><li>&#x200F;</li><li><br/></li><li>two</li></ul>",
    );
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    // A phantom cell next to a real one keeps its column empty. A row of phantom cells goes.
    assert_eq!(table_cells(&blocks[0]), [["A", ""]]);
    let Block::List { items, .. } = &blocks[1] else {
        panic!("expected a list, got {:?}", blocks[1]);
    };
    let item_texts: Vec<String> = items
        .iter()
        .map(|item| {
            let mut text = String::new();
            item.iter().for_each(|inline| inline.plain_text(&mut text));
            text
        })
        .collect();
    assert_eq!(item_texts, ["one", "two"]);
}

#[test]
fn unclosed_table_ends_with_its_container_or_at_the_next_table() {
    // `</blockquote>` ends the table opened inside it, so later prose leaves the quote.
    let quote = import_chapter_blocks(
        r#"<blockquote><table dir="rtl"><tr><td>x</td></tr></blockquote><p style="text-align:end">after</p>"#,
    );
    assert_eq!(quote.len(), 2, "{quote:?}");
    let Block::BlockQuote(quoted) = &quote[0] else {
        panic!("expected a quote, got {:?}", quote[0]);
    };
    assert_eq!(quoted.len(), 1, "{quoted:?}");
    assert_eq!(table_cells(&quoted[0]), [["x"]]);
    // The table's `dir` ends with it: `end` in the left-to-right body is the right edge.
    assert_eq!(quote[1].plain_text(), "after");
    assert_eq!(quote[1].align(), Some(TextAlign::Right));

    // A second `<table>` ends the first one and stays a table.
    let tables = import_chapter_blocks(
        "<table><tr><td>x</td></tr><table><tr><td>y</td></tr></table><p>after</p>",
    );
    assert_eq!(tables.len(), 3, "{tables:?}");
    assert_eq!(table_cells(&tables[0]), [["x"]]);
    assert_eq!(table_cells(&tables[1]), [["y"]]);
    assert_eq!(tables[2].plain_text(), "after");
}

/// Every block, list, definition-list, and table boundary inside a cell, caption, or list item
/// separates the words on either side, so minified markup never glues them; pretty-printed
/// markup, whose whitespace already separated them, reads exactly the same.
#[test]
fn block_boundaries_in_cells_captions_and_items_separate_words() {
    // Two words, each in its own block, as one minified fragment.
    let shapes = [
        "<ul><li>w1</li><li>w2</li></ul>",
        "<ol><li>w1</li><li>w2</li></ol>",
        "<dl><dt>w1</dt><dd>w2</dd></dl>",
        "<table><tr><td>w1</td><td>w2</td></tr></table>",
        "<table><tr><td>w1</td></tr><tr><td>w2</td></tr></table>",
        "<table><caption>w1</caption><tr><td>w2</td></tr></table>",
        "<p>w1</p><p>w2</p>",
        "<div>w1</div><div>w2</div>",
        "<h3>w1</h3>w2",
        "w1<hr/>w2",
        "w1<pre>w2</pre>",
        "<blockquote>w1</blockquote>w2",
        "<section>w1</section><section>w2</section>",
        "<figure><figcaption>w1</figcaption></figure>w2",
        "<address>w1</address><aside>w2</aside>",
        "<em>w1</em><div><strong>w2</strong></div>",
    ];
    // Containers whose text is one run, and how to read that run back.
    type ReadRun = fn(&[Block]) -> String;
    let containers: [(&str, ReadRun); 3] = [
        ("<table><tr><td>{}</td></tr></table>", |b| {
            table_cells(&b[0]).concat().concat()
        }),
        (
            "<table><caption>{}</caption><tr><td>cell</td></tr></table>",
            |b| b[0].plain_text(),
        ),
        // A nested list or a block that ends the list splits the item into blocks or items
        // of its own, which is a separation too.
        ("<ul><li>{}</li></ul>", |blocks| {
            let mut parts = Vec::new();
            for block in blocks {
                match block {
                    Block::List { items, .. } => {
                        for item in items {
                            let mut text = String::new();
                            for inline in item {
                                inline.plain_text(&mut text);
                            }
                            parts.push(text);
                        }
                    }
                    other => parts.push(other.plain_text()),
                }
            }
            parts.join(" ")
        }),
    ];
    // Indents every tag but the inline ones, inside which whitespace is content.
    let pretty = |minified: &str| {
        let mut out = String::new();
        for (i, part) in minified.split('<').enumerate() {
            let inline = ["em>", "/em>", "strong>", "/strong>"]
                .iter()
                .any(|t| part.starts_with(t));
            if i > 0 {
                out.push_str(if inline { "<" } else { "\n  <" });
            }
            match part.split_once('>') {
                Some((tag, rest)) if !inline => {
                    out.push_str(tag);
                    out.push_str(">\n  ");
                    out.push_str(rest);
                }
                _ => out.push_str(part),
            }
        }
        out
    };
    for shape in shapes {
        for (container, read) in containers {
            if container.contains("<li>") && shape.contains("<table") {
                // A table ends the list it sits in; that is a block boundary of the flow.
                continue;
            }
            let minified = container.replace("{}", shape);
            let blocks = import_chapter_blocks(&minified);
            let text = read(&blocks);
            let words: Vec<&str> = text.split_whitespace().collect();
            assert_eq!(
                words,
                ["w1", "w2"],
                "{minified} read {text:?} from {blocks:?}"
            );
            assert!(!text.contains("  "), "{minified} doubled a space: {text:?}");
            if !shape.contains("<pre>") {
                let pretty_blocks = import_chapter_blocks(&pretty(&minified));
                assert_eq!(read(&pretty_blocks), text, "{}", pretty(&minified));
            }
        }
    }
}

#[test]
fn nested_figure_captions_belong_only_to_their_images() {
    fn take_captions(blocks: &mut [Block], captions: &mut Vec<Option<String>>) {
        for block in blocks {
            match block {
                Block::Image { caption, .. } => captions.push(caption.take()),
                Block::BlockQuote(children) => take_captions(children, captions),
                _ => {}
            }
        }
    }

    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let img = format!(r#"<img src="data:image/png;base64,{png}" alt="bird"/>"#);
    let cap = "<figcaption>  Blue <em>bird</em><br/>on a branch  </figcaption>";
    for (before, after) in [
        (
            "<blockquote><p>Lead</p>",
            "<p style='text-align:right'>Tail</p></blockquote>",
        ),
        ("<ol start='4'><li>Lead ", " Tail</li><li>Next</li></ol>"),
        ("<ul><li>", "</li><li>Next</li></ul>"),
        ("<blockquote><ul><li>Lead ", " Tail</li></ul></blockquote>"),
    ] {
        for source in [img.clone(), format!("<p><a href='#'>{img}</a></p>")] {
            for inner in [format!("{cap}\n{source}"), format!("{source}\n{cap}")] {
                let body = format!(
                    "{before}<figure>\n{inner}\n</figure><figure>{img}<figcaption>Second</figcaption></figure>{after}"
                );
                let mut actual = import_chapter_blocks(&body);
                let mut captions = Vec::new();
                take_captions(&mut actual, &mut captions);
                assert_eq!(
                    captions,
                    [Some("Blue bird\non a branch".into()), Some("Second".into())],
                    "{body}"
                );
                let expected = import_chapter_blocks(
                    &body
                        .replace(cap, "")
                        .replace("<figcaption>Second</figcaption>", ""),
                );
                assert_eq!(actual, expected, "{body}");
            }
        }
    }
}

#[test]
fn ambiguous_or_unclosed_nested_figures_keep_their_words_in_order() {
    let png = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG_BYTES);
    let img = format!(r#"<img src="data:image/png;base64,{png}" alt="bird"/>"#);
    for (before, after) in [
        ("<blockquote><p>Lead</p>", "<p>Tail</p></blockquote>"),
        ("<ol><li>Lead ", " Tail</li></ol>"),
    ] {
        for inner in [
            format!("{img}{img}<figcaption>Both birds</figcaption>"),
            format!("{img}<figcaption>Unclosed"),
            format!("{img}<figcaption>  </figcaption>"),
            format!("{img}<p>Other prose</p>"),
            format!("{img}<figcaption>First</figcaption><figcaption>Second</figcaption>"),
            format!("{img}<p>Context</p><figcaption>Not the whole item</figcaption>"),
            "<img src='missing.png'/><figcaption>Missing bird</figcaption>".into(),
        ] {
            let body = format!("{before}<figure>{inner}</figure>{after}");
            let ordinary = body
                .replace("<figure>", "<div>")
                .replace("</figure>", "</div>");
            assert_eq!(
                import_chapter_blocks(&body),
                import_chapter_blocks(&ordinary),
                "{body}"
            );
        }
    }
}

#[test]
fn h6_figure_captions_figcaption_breaks_block_spans_and_paragraph_image_order() {
    let png_bytes: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let png = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let img = format!(r#"<img src="data:image/png;base64,{png}" alt="diagram"/>"#);

    // 1. O'Reilly-style `<h6>` figure captions (inside `<figure>`, `<div class="informalfigure">`,
    //    `<h6 class="figure-title">`, and bare `Figure N` `<h6>` right after an image) attach as
    //    figure captions with zero sticky `Block::Heading { level: 6 }`, while ordinary `<h6>` stays
    //    a heading.
    let fig_body = format!(
        r#"
        <figure>{img}<h6>Figure 1-1. Services overview</h6></figure>
        <div class="informalfigure">{img}<h6>Fig. 2. Queue layout</h6></div>
        <p>{img}</p><h6 class="figure-title">Standalone pipeline</h6>
        <p>{img}</p><h6>Figure 3-1. Bare caption</h6>
        <h6>Ordinary subheading</h6>
        "#
    );
    let fig_blocks = import_chapter_blocks(&fig_body);
    let captions: Vec<Option<&str>> = fig_blocks
        .iter()
        .filter_map(|b| match b {
            Block::Image { caption, .. } => Some(caption.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        captions,
        vec![
            Some("Figure 1-1. Services overview"),
            Some("Fig. 2. Queue layout"),
            Some("Standalone pipeline"),
            Some("Figure 3-1. Bare caption"),
        ]
    );
    let h6_titles: Vec<String> = fig_blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level: 6, .. } => Some(b.plain_text()),
            _ => None,
        })
        .collect();
    assert_eq!(h6_titles, vec!["Ordinary subheading"]);

    // 2. `<figcaption>` preserves `<br/>` and CSS `white-space: pre-line` line breaks.
    let cap_body = format!(
        r#"
        <figure>{img}<figcaption>Line one<br/>Line two</figcaption></figure>
        <figure>{img}<figcaption style="white-space: pre-line">Alpha
Beta</figcaption></figure>
        "#
    );
    let cap_blocks = import_chapter_blocks(&cap_body);
    let cap_texts: Vec<Option<&str>> = cap_blocks
        .iter()
        .filter_map(|b| match b {
            Block::Image { caption, .. } => Some(caption.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        cap_texts,
        vec![Some("Line one\nLine two"), Some("Alpha\nBeta")]
    );

    // 3. CSS `display: block` on `<span>` (inline style or stylesheet rule) separates words around
    //    it cleanly, while floated dropcap spans (`float: left; display: block`) do not split words.
    let css = ".blk { display: block; } .drop { float: left; display: block; }";
    let span_html = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Spans</title><link rel="stylesheet" href="s.css"/></head><body>
        <p>The <span style="display: block">reefs</span>and shores</p>
        <p>coral<span class="blk">reefs</span>and</p>
        <p><span style="float: left; display: block">T</span>he reef</p>
        <p><span class="drop">A</span>nother dropcap</p>
    </body></html>"#;
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Spans</dc:title></metadata><manifest><item id="s" href="s.css" media-type="text/css"/><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let span_work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/s.css", css.as_bytes()),
            ("OEBPS/c.xhtml", span_html.as_bytes()),
        ]))
        .expect("import display-block spans");
    assert_eq!(
        block_texts(&span_work.tree[0].blocks),
        vec![
            "The reefs and shores",
            "coral reefs and",
            "The reef",
            "Another dropcap",
        ]
    );

    // 4. Paragraphs holding images before text, after `<br/>`, or with `display: block` preserve
    //    document order instead of deferring the image after the text that follows it.
    let order_body = format!(
        r#"
        <p>{img}After leading image</p>
        <p>{img}<br/>After break image</p>
        <p>Before break<br/>{img}<br/>After middle image</p>
        <p>Before block<span style="display: block">{img}</span>After block image</p>
        "#
    );
    let order_blocks = import_chapter_blocks(&order_body);
    let kinds: Vec<String> = order_blocks
        .iter()
        .map(|b| match b {
            Block::Image { .. } => "IMG".to_string(),
            Block::Paragraph { .. } => format!("P:{}", b.plain_text()),
            other => format!("OTHER:{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "IMG",
            "P:After leading image",
            "IMG",
            "P:After break image",
            "P:Before break",
            "IMG",
            "P:After middle image",
            "P:Before block",
            "IMG",
            "P:After block image",
        ]
    );
}

#[test]
fn shelf_cover_honors_epub_declarations_without_inventing_printed_art() {
    use quire_core::archive::{export_project_archive, shelf_cover_png};
    use quire_core::model::Project;
    use quire_core::session::QuireSession;

    let mut png = Cursor::new(Vec::new());
    image::RgbImage::new(30, 60)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let bytes = png.into_inner();
    for (meta, props, src, cover) in [
        (
            r#"<meta name="cover" content="jacket"/>"#,
            "",
            "plate.png",
            true,
        ),
        ("", r#"properties="cover-image""#, "plate.png", true),
        ("", r#"properties="cover-image""#, "jacket.png", true),
        ("", "", "plate.png", false),
        (
            r#"<meta name="cover" content="absent"/>"#,
            "",
            "plate.png",
            false,
        ),
    ] {
        let opf = format!(
            r#"<package><metadata><title>Cover</title>{meta}</metadata>
          <manifest><item id="chapter" href="ch.xhtml" media-type="application/xhtml+xml"/>
            <item id="jacket" href="jacket.png" media-type="image/png" {props}/>
            <item id="plate" href="plate.png" media-type="image/png"/></manifest>
          <spine><itemref idref="chapter"/></spine></package>"#
        );
        let html =
            format!(r#"<html><body><h1>One</h1><p>Read me.</p><img src="{src}"/></body></html>"#);
        let epub = build_epub(&[
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/ch.xhtml", html.as_bytes()),
            ("OEBPS/jacket.png", &bytes),
            ("OEBPS/plate.png", &bytes),
        ]);
        let work = EpubImporter.import(&epub).unwrap();
        assert_eq!(
            work.assets.cover,
            cover.then(|| AssetId("OEBPS/jacket.png".into()))
        );
        let archive = export_project_archive(&Project::from_work(work)).unwrap();
        let thumb = shelf_cover_png(Cursor::new(&archive));
        assert_eq!(thumb.is_some(), cover);
        let mut session = QuireSession::new();
        session.load_project_archive(&archive).unwrap();
        // Only the image in the chapter belongs in the print inspector.
        assert_eq!(session.inspect_images(1).unwrap().len(), 1);
        assert_eq!(
            shelf_cover_png(Cursor::new(session.export_project_archive().unwrap())),
            thumb
        );
    }
}

#[test]
fn legacy_shelf_cover_requires_one_unambiguous_decodable_cover_name() {
    use quire_core::archive::{export_project_archive, shelf_cover_png};
    use quire_core::model::Project;

    let mut png = Cursor::new(Vec::new());
    image::RgbImage::new(60, 120)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let bytes = png.into_inner();
    let mut work = EpubImporter
        .import(&build_single_chapter_epub("<p>Text.</p>", false))
        .unwrap();
    let read_legacy = |work: &Work| {
        let mut old = serde_json::to_value(work).unwrap();
        old["assets"].as_object_mut().unwrap().remove("cover");
        let mut reopened: Work = serde_json::from_value(old).unwrap();
        reopened.assets.items.clone_from(&work.assets.items);
        let archive = export_project_archive(&Project::from_work(reopened)).unwrap();
        shelf_cover_png(Cursor::new(archive))
    };
    work.assets
        .insert("art/illustration.png", "image/png", bytes.clone());
    assert!(read_legacy(&work).is_none());
    work.assets.insert(
        "art/Cover-Image.png",
        "image/png",
        MINIMAL_PNG_BYTES.to_vec(),
    );
    assert!(read_legacy(&work).is_none());
    work.assets
        .insert("art/Cover-Image.png", "image/png", bytes.clone());
    let thumb = image::load_from_memory(&read_legacy(&work).unwrap()).unwrap();
    assert_eq!(thumb.width() * 2, thumb.height());

    // A current source can explicitly have no cover while retaining that same image file.
    let current = export_project_archive(&Project::from_work(work.clone())).unwrap();
    assert!(shelf_cover_png(Cursor::new(current)).is_none());
    work.assets.insert("cover.png", "image/png", bytes);
    assert!(read_legacy(&work).is_none());
}
