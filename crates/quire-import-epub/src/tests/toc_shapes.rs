//! Chapter boundaries from the table of contents, checked on small synthetic EPUBs of each TOC
//! shape real books use, plus a seeded generator over random TOC trees.

use quire_core::diagnostics::{ImportSplitRule, WarningDetail};
use quire_core::importer::StructurePolicy;
use quire_core::importer::outline::split_heading_title_and_footnotes;
use quire_core::model::{Block, Inline, LiteraryNode, NodeKind, Work};
use quire_core::testkit::{SeededRng, run_seeded};

use super::*;

/// One TOC entry: nesting depth (1 is a root), label, link (`None` makes a nav `<span>` group
/// label), and the `epub:type` on its link or label.
#[derive(Clone)]
struct Entry {
    depth: usize,
    label: String,
    href: Option<String>,
    ty: Option<&'static str>,
}

fn e(depth: usize, label: &str, href: &str) -> Entry {
    Entry {
        depth,
        label: label.to_string(),
        href: Some(href.to_string()),
        ty: None,
    }
}

fn typed(depth: usize, label: &str, href: &str, ty: &'static str) -> Entry {
    Entry {
        ty: Some(ty),
        ..e(depth, label, href)
    }
}

fn group(depth: usize, label: &str, ty: Option<&'static str>) -> Entry {
    Entry {
        depth,
        label: label.to_string(),
        href: None,
        ty,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TocDoc {
    Ncx,
    Nav,
    /// A nav document that is also the first spine item, with this extra body content.
    NavInSpine(&'static str),
}

struct Book {
    /// `(path, <body> element)` in spine order.
    files: Vec<(String, String)>,
    toc: Vec<Entry>,
    doc: TocDoc,
    non_linear: Vec<&'static str>,
    /// Other archive members, such as images, by path under `OEBPS/`.
    assets: Vec<(&'static str, &'static [u8])>,
}

impl Book {
    fn new(files: &[(&str, &str)], toc: Vec<Entry>, doc: TocDoc) -> Self {
        Self {
            files: files
                .iter()
                .map(|(p, b)| (p.to_string(), b.to_string()))
                .collect(),
            toc,
            doc,
            non_linear: Vec::new(),
            assets: Vec::new(),
        }
    }
}

fn body(inner: &str) -> String {
    format!("<body>{inner}</body>")
}

fn page(path: &str, body: &str) -> String {
    format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>{path}</title></head>{body}</html>"#
    )
}

/// Nests `items` by depth: `open` starts an item, `close` ends it, `list` wraps a child list.
fn nest(toc: &[Entry], item: impl Fn(&Entry) -> String, close: &str, list: (&str, &str)) -> String {
    let mut out = String::from(list.0);
    let mut depth = 1;
    for (i, entry) in toc.iter().enumerate() {
        assert!(
            entry.depth >= 1 && entry.depth <= depth + 1,
            "TOC depth skips a level"
        );
        if i > 0 && entry.depth > depth {
            out.push_str(list.0);
            depth += 1;
        } else if i > 0 {
            out.push_str(close);
            while depth > entry.depth {
                out.push_str(list.1);
                out.push_str(close);
                depth -= 1;
            }
        }
        out.push_str(&item(entry));
    }
    if !toc.is_empty() {
        out.push_str(close);
    }
    while depth > 1 {
        out.push_str(list.1);
        out.push_str(close);
        depth -= 1;
    }
    out.push_str(list.1);
    out
}

fn ncx(toc: &[Entry]) -> String {
    let points = nest(
        toc,
        |e| {
            format!(
                r#"<navPoint><navLabel><text>{}</text></navLabel><content src="{}"/>"#,
                e.label,
                e.href.as_deref().expect("NCX entries link somewhere")
            )
        },
        "</navPoint>",
        ("", ""),
    );
    format!(r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>{points}</navMap></ncx>"#)
}

fn nav_body(toc: &[Entry], extra: &str, first_file: &str) -> String {
    let list = nest(
        toc,
        |e| {
            let ty =
                e.ty.map(|t| format!(r#" epub:type="{t}""#))
                    .unwrap_or_default();
            match &e.href {
                Some(href) => format!(r#"<li><a href="{href}"{ty}>{}</a>"#, e.label),
                None => format!("<li><span{ty}>{}</span>", e.label),
            }
        },
        "</li>",
        ("<ol>", "</ol>"),
    );
    format!(
        r#"<body><nav epub:type="toc"><h1>Contents</h1>{list}</nav><nav epub:type="landmarks"><ol><li><a epub:type="bodymatter" href="{first_file}">Start</a></li></ol></nav>{extra}</body>"#
    )
}

fn build_book(book: &Book) -> Vec<u8> {
    let mut manifest = String::new();
    let mut spine = String::new();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let first_file = book.files.first().map_or("", |(p, _)| p.as_str());
    match book.doc {
        TocDoc::Ncx => {
            manifest.push_str(
                r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#,
            );
            entries.push(("OEBPS/toc.ncx".into(), ncx(&book.toc).into_bytes()));
        }
        TocDoc::Nav | TocDoc::NavInSpine(_) => {
            manifest.push_str(
                r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
            );
            let extra = match book.doc {
                TocDoc::NavInSpine(extra) => extra,
                _ => "",
            };
            if matches!(book.doc, TocDoc::NavInSpine(_)) {
                spine.push_str(r#"<itemref idref="nav"/>"#);
            }
            let nav = page("nav.xhtml", &nav_body(&book.toc, extra, first_file));
            entries.push(("OEBPS/nav.xhtml".into(), nav.into_bytes()));
        }
    }
    for (i, (path, body)) in book.files.iter().enumerate() {
        manifest.push_str(&format!(
            r#"<item id="f{i}" href="{path}" media-type="application/xhtml+xml"/>"#
        ));
        let linear = if book.non_linear.contains(&path.as_str()) {
            r#" linear="no""#
        } else {
            ""
        };
        spine.push_str(&format!(r#"<itemref idref="f{i}"{linear}/>"#));
        entries.push((format!("OEBPS/{path}"), page(path, body).into_bytes()));
    }
    let toc_attr = if book.doc == TocDoc::Ncx {
        r#" toc="ncx""#
    } else {
        ""
    };
    let opf = format!(
        r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Shapes</dc:title><dc:language>en</dc:language></metadata><manifest>{manifest}</manifest><spine{toc_attr}>{spine}</spine></package>"#
    );
    entries.insert(0, ("OEBPS/content.opf".into(), opf.into_bytes()));
    for (path, bytes) in &book.assets {
        entries.push((format!("OEBPS/{path}"), bytes.to_vec()));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    build_epub(&refs)
}

fn import(book: &Book, policy: StructurePolicy) -> Work {
    EpubImporter
        .import_with_policy(&build_book(book), policy)
        .expect("synthetic EPUB imports")
}

fn inline_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        i.plain_text(&mut out);
    }
    out
}

/// The words `inlines` show, a note's words included, without the brackets plain text puts
/// around a note.
fn inline_words(inlines: &[Inline], out: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
                inline_words(children, out)
            }
            other => {
                let mut text = String::new();
                other.plain_text(&mut text);
                out.extend(text.split_whitespace().map(str::to_string));
            }
        }
    }
}

fn block_words(block: &Block, out: &mut Vec<String>) {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => inline_words(content, out),
        Block::List { items, .. } => items.iter().for_each(|i| inline_words(i, out)),
        Block::Table { headers, rows } => {
            for cell in headers.iter().chain(rows.iter().flatten()) {
                inline_words(cell, out);
            }
        }
        Block::Image { caption, .. } => out.extend(
            caption
                .iter()
                .flat_map(|c| c.split_whitespace().map(str::to_string)),
        ),
        Block::SceneBreak => {}
        Block::BlockQuote(inner) => inner.iter().for_each(|b| block_words(b, out)),
    }
}

/// Every word the imported book shows: node titles and block text, sorted.
fn work_words(work: &Work) -> Vec<String> {
    fn walk(nodes: &[LiteraryNode], out: &mut Vec<String>) {
        for n in nodes {
            out.extend(n.title.split_whitespace().map(str::to_string));
            n.blocks.iter().for_each(|b| block_words(b, out));
            walk(&n.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&work.tree, &mut out);
    out.sort();
    out
}

/// Every word of visible text in the book's content files, sorted. A note reference's label
/// (`NOTE_LABEL`) is no word: the note it opens shows instead.
fn source_words(book: &Book) -> Vec<String> {
    let mut out = Vec::new();
    let mut strip = |html: &str| {
        let mut text = String::new();
        let mut in_tag = false;
        for c in html.chars() {
            match c {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    text.push(' ');
                }
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        out.extend(
            text.split_whitespace()
                .filter(|w| *w != NOTE_LABEL)
                .map(str::to_string),
        );
    };
    for (_, body) in &book.files {
        strip(body);
    }
    if let TocDoc::NavInSpine(extra) = book.doc {
        strip(extra);
    }
    out.sort();
    out
}

fn assert_no_text_lost(book: &Book, work: &Work) {
    assert_eq!(work_words(work), source_words(book), "{:#?}", outline(work));
}

/// The tree as `Kind "Title" blocks`, indented two spaces per level.
fn outline(work: &Work) -> Vec<String> {
    fn walk(nodes: &[LiteraryNode], depth: usize, out: &mut Vec<String>) {
        for n in nodes {
            out.push(format!(
                "{}{:?} {:?} {}",
                "  ".repeat(depth),
                n.kind,
                n.title,
                n.blocks.len()
            ));
            walk(&n.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(&work.tree, 0, &mut out);
    out
}

fn headings(work: &Work) -> Vec<String> {
    fn walk(nodes: &[LiteraryNode], out: &mut Vec<String>) {
        for n in nodes {
            for b in &n.blocks {
                if let Block::Heading { content, .. } = b {
                    out.push(split_heading_title_and_footnotes(content).0);
                }
            }
            walk(&n.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&work.tree, &mut out);
    out
}

fn toc_counts(work: &Work) -> quire_core::importer::TocResolution {
    work.structure_decision
        .as_ref()
        .expect("EPUB imports record a structure decision")
        .toc
        .unwrap_or_default()
}

fn decision(work: &Work) -> &quire_core::importer::StructureDecision {
    work.structure_decision
        .as_deref()
        .expect("EPUB imports record a structure decision")
}

/// A Pandoc `--toc` book: each part is one file with a bare entry, its chapters are fragments
/// of the same file.
fn pandoc_parts(doc: TocDoc, epigraph: bool) -> Book {
    let quote = if epigraph {
        "<blockquote><p>Fifteen men on the chest.</p></blockquote>"
    } else {
        ""
    };
    let p1 = format!(
        r#"<h1>Part One</h1>{quote}<section id="c1"><h2>Ch One</h2><p>Alpha text.</p></section><section id="c2"><h2>Ch Two</h2><p>Beta text.</p></section>"#
    );
    let p2 = r#"<h1>Part Two</h1><section id="c3"><h2>Ch Three</h2><p>Gamma text.</p><h3>Aside</h3><p>Delta text.</p></section>"#;
    Book::new(
        &[("p1.xhtml", &body(&p1)), ("p2.xhtml", &body(p2))],
        vec![
            e(1, "Part One", "p1.xhtml"),
            e(2, "Ch One", "p1.xhtml#c1"),
            e(2, "Ch Two", "p1.xhtml#c2"),
            e(1, "Part Two", "p2.xhtml"),
            e(2, "Ch Three", "p2.xhtml#c3"),
        ],
        doc,
    )
}

#[test]
fn pandoc_part_files_become_parts_holding_their_fragment_chapters() {
    for doc in [TocDoc::Ncx, TocDoc::Nav] {
        for epigraph in [false, true] {
            let book = pandoc_parts(doc, epigraph);
            let work = import(&book, StructurePolicy::Auto);
            let part_one_blocks = usize::from(epigraph);
            assert_eq!(
                outline(&work),
                vec![
                    format!(r#"Part "Part One" {part_one_blocks}"#),
                    r#"  Chapter "Ch One" 1"#.to_string(),
                    r#"  Chapter "Ch Two" 1"#.to_string(),
                    r#"Part "Part Two" 0"#.to_string(),
                    r#"  Chapter "Ch Three" 3"#.to_string(),
                ],
                "epigraph: {epigraph}"
            );
            assert_no_text_lost(&book, &work);
            let d = decision(&work);
            assert_eq!((d.part_level, d.chapter_level), (Some(1), Some(2)));
            assert_eq!(
                d.split_rule,
                quire_core::diagnostics::ImportSplitRule::EpubTocPartsAndChapters
            );
        }
    }
}

/// An O'Reilly book: chapters at depth 1 point at fragments, subsections at depth 2 and 3 point
/// into the same file.
fn oreilly(declared: bool, intro: bool) -> Book {
    let ty = if declared {
        r#" epub:type="chapter""#
    } else {
        ""
    };
    let intro = if intro { "<p>Intro prose.</p>" } else { "" };
    let ch = |n: &str| {
        format!(
            r#"<section{ty}><div id="{n}"><h1>Chapter {n}</h1></div>{intro}<section id="{n}-a"><h2>Section {n}a</h2><p>Body {n}a.</p><section id="{n}-b"><h3>Deep {n}b</h3><p>Body {n}b.</p></section></section></section>"#
        )
    };
    Book::new(
        &[("ch1.html", &body(&ch("1"))), ("ch2.html", &body(&ch("2")))],
        vec![
            e(1, "Chapter 1", "ch1.html#1"),
            e(2, "Section 1a", "ch1.html#1-a"),
            e(3, "Deep 1b", "ch1.html#1-b"),
            e(1, "Chapter 2", "ch2.html#2"),
            e(2, "Section 2a", "ch2.html#2-a"),
            e(3, "Deep 2b", "ch2.html#2-b"),
        ],
        TocDoc::Ncx,
    )
}

#[test]
fn toc_children_in_the_chapter_file_stay_in_text_headings() {
    for (declared, intro) in [(true, true), (true, false), (false, true)] {
        let book = oreilly(declared, intro);
        let work = import(&book, StructurePolicy::Auto);
        let n = 4 + usize::from(intro);
        assert_eq!(
            outline(&work),
            vec![
                format!(r#"Chapter "Chapter 1" {n}"#),
                format!(r#"Chapter "Chapter 2" {n}"#),
            ],
            "declared: {declared}, intro: {intro}"
        );
        assert_eq!(
            headings(&work),
            ["Section 1a", "Deep 1b", "Section 2a", "Deep 2b"]
        );
        assert_eq!(toc_counts(&work).in_text_entries, 4);
        assert_no_text_lost(&book, &work);
    }
}

#[test]
fn a_chapter_whose_first_child_is_in_another_file_keeps_both_as_chapters() {
    let book = Book::new(
        &[
            ("a.xhtml", &body("<h1>Alpha</h1><p>Alpha prose.</p>")),
            ("b.xhtml", &body("<h1>Beta</h1><p>Beta prose.</p>")),
        ],
        vec![e(1, "Alpha", "a.xhtml"), e(2, "Beta", "b.xhtml")],
        TocDoc::Nav,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [r#"Chapter "Alpha" 1"#, r#"Chapter "Beta" 1"#]
    );
    assert_no_text_lost(&book, &work);
}

#[test]
fn bare_entries_one_file_per_chapter_split_at_every_file() {
    let book = Book::new(
        &[
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
            ("c3.xhtml", &body("<h1>Three</h1><p>Third.</p>")),
        ],
        vec![
            e(1, "One", "c1.xhtml"),
            e(1, "Two", "c2.xhtml"),
            e(1, "Three", "c3.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [
            r#"Chapter "One" 1"#,
            r#"Chapter "Two" 1"#,
            r#"Chapter "Three" 1"#
        ]
    );
    assert_eq!(
        decision(&work).split_rule,
        quire_core::diagnostics::ImportSplitRule::EpubTocChapters
    );
    assert_no_text_lost(&book, &work);
}

#[test]
fn part_files_whose_chapters_live_in_other_files_hold_those_chapters() {
    let book = Book::new(
        &[
            ("pt1.xhtml", &body("<h1>Book One</h1>")),
            ("c1.xhtml", &body("<h1>Arrival</h1><p>First.</p>")),
            ("c2.xhtml", &body("<h1>Departure</h1><p>Second.</p>")),
            ("pt2.xhtml", &body("<h1>Book Two</h1>")),
            ("c3.xhtml", &body("<h1>Return</h1><p>Third.</p>")),
        ],
        vec![
            e(1, "Book One", "pt1.xhtml"),
            e(2, "Arrival", "c1.xhtml"),
            e(2, "Departure", "c2.xhtml"),
            e(1, "Book Two", "pt2.xhtml"),
            e(2, "Return", "c3.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [
            r#"Part "Book One" 0"#,
            r#"  Chapter "Arrival" 1"#,
            r#"  Chapter "Departure" 1"#,
            r#"Part "Book Two" 0"#,
            r#"  Chapter "Return" 1"#,
        ]
    );
    assert_no_text_lost(&book, &work);
}

#[test]
fn a_single_file_anthology_splits_at_each_root_fragment() {
    let html = r#"<section id="a"><h1>First Tale</h1><p>One.</p></section><section id="b"><h1>Second Tale</h1><p>Two.</p></section><section id="c"><h1>Third Tale</h1><p>Three.</p></section>"#;
    let book = Book::new(
        &[("book.xhtml", &body(html))],
        vec![
            e(1, "First Tale", "book.xhtml#a"),
            e(1, "Second Tale", "book.xhtml#b"),
            e(1, "Third Tale", "book.xhtml#c"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [
            r#"Chapter "First Tale" 1"#,
            r#"Chapter "Second Tale" 1"#,
            r#"Chapter "Third Tale" 1"#
        ]
    );
    assert_no_text_lost(&book, &work);
}

#[test]
fn a_lone_root_wrapper_keeps_its_own_node_and_its_children_become_chapters() {
    let book = Book::new(
        &[
            ("title.xhtml", &body("<h1>The Book</h1>")),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        vec![
            e(1, "The Book", "title.xhtml"),
            e(2, "One", "c1.xhtml"),
            e(2, "Two", "c2.xhtml"),
        ],
        TocDoc::Nav,
    );
    let work = import(&book, StructurePolicy::Auto);
    let shape: Vec<String> = outline(&work);
    assert_eq!(shape[1..], [r#"Chapter "One" 1"#, r#"Chapter "Two" 1"#]);
    assert!(shape[0].ends_with(r#""The Book" 0"#), "{shape:?}");
    assert_eq!(work.tree.len(), 3, "a wrapper holds no children");
    assert_no_text_lost(&book, &work);
}

#[test]
fn reading_system_navigation_in_the_spine_adds_no_text_besides_its_own_content() {
    let files = [("c1.xhtml", body("<h1>One</h1><p>First.</p>"))];
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (*p, b.as_str())).collect();
    for extra in ["", "<p>Printed in Lisbon.</p>"] {
        let book = Book::new(
            &files,
            vec![e(1, "One", "c1.xhtml")],
            TocDoc::NavInSpine(extra),
        );
        let work = import(&book, StructurePolicy::Auto);
        let shape = outline(&work);
        if extra.is_empty() {
            assert_eq!(shape, [r#"Chapter "One" 1"#]);
        } else {
            // The leftover content keeps its blocks under a title of the importer's choosing.
            assert_eq!(shape.len(), 2, "{shape:?}");
            assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
            assert_eq!(block_texts(&work.tree[0].blocks), ["Printed in Lisbon."]);
            assert_eq!(&shape[1], r#"Chapter "One" 1"#);
        }
        assert_eq!(toc_counts(&work).nav_lists_skipped, 2);
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(quire_core::diagnostics::WarningDetail::EpubNavigationListsSkipped)
        )));
    }
}

#[test]
fn non_linear_spine_items_are_kept_and_counted() {
    let mut book = Book::new(
        &[
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("plate.xhtml", &body("<h1>Plate</h1><p>Caption text.</p>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        vec![e(1, "One", "c1.xhtml"), e(1, "Two", "c2.xhtml")],
        TocDoc::Ncx,
    );
    book.non_linear.push("plate.xhtml");
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(work.tree.len(), 3, "{:?}", outline(&work));
    assert_eq!(
        block_texts(&work.tree[1].blocks),
        ["Plate", "Caption text."]
    );
    assert_eq!(toc_counts(&work).non_linear_items, 1);
}

#[test]
fn explicit_policies_apply_their_fixed_tier_mapping() {
    let book = pandoc_parts(TocDoc::Nav, false);
    let parts = import(&book, StructurePolicy::H1PartsH2Chapters);
    let auto = import(&book, StructurePolicy::Auto);
    assert_eq!(outline(&parts), outline(&auto));

    let h1 = import(&book, StructurePolicy::H1Chapters);
    assert_eq!(
        outline(&h1),
        [r#"Chapter "Part One" 4"#, r#"Chapter "Part Two" 4"#]
    );
    assert_eq!(headings(&h1), ["Ch One", "Ch Two", "Ch Three", "Aside"]);
    assert_eq!(decision(&h1).policy, StructurePolicy::H1Chapters);

    let h2 = import(&book, StructurePolicy::H2Chapters);
    let shape = outline(&h2);
    assert_eq!(shape.len(), 5, "{shape:?}");
    assert!(shape.iter().all(|l| !l.starts_with("  ")), "{shape:?}");
    assert_eq!(&shape[1], r#"Chapter "Ch One" 1"#);
    assert_eq!(decision(&h2).chapter_level, Some(2));
    for work in [&parts, &h1, &h2] {
        assert_no_text_lost(&book, work);
    }

    let single = import(&book, StructurePolicy::SingleChapter);
    assert_eq!(outline(&single), outline(&auto));
    assert_eq!(decision(&single).policy, StructurePolicy::Auto);
    assert_eq!(
        policy_warnings(&single),
        [WarningDetail::EpubStructurePolicyIgnored]
    );
    for work in [&parts, &h1, &h2] {
        assert!(policy_warnings(work).is_empty());
    }
}

fn policy_warnings(work: &Work) -> Vec<WarningDetail> {
    work.structured_import_warnings
        .iter()
        .filter_map(|w| w.detail.clone())
        .filter(|d| {
            matches!(
                d,
                WarningDetail::EpubStructurePolicyIgnored
                    | WarningDetail::EpubStructurePolicyWithoutToc
            )
        })
        .collect()
}

/// Every explicit policy needs a contents list. Without one the book imports as under `Auto`,
/// the decision records `Auto` and the spine files, and one warning says the chosen rule was
/// not applied because there is no contents list, the single-chapter policy included.
#[test]
fn a_tier_policy_without_a_contents_list_records_auto_and_says_so() {
    let book = Book::new(
        &[
            ("a.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("b.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        Vec::new(),
        TocDoc::Ncx,
    );
    let auto = import(&book, StructurePolicy::Auto);
    assert!(policy_warnings(&auto).is_empty());
    for policy in [
        StructurePolicy::H1PartsH2Chapters,
        StructurePolicy::H1Chapters,
        StructurePolicy::H2Chapters,
        StructurePolicy::SingleChapter,
    ] {
        let work = import(&book, policy);
        assert_eq!(outline(&work), outline(&auto), "{policy:?}");
        assert_eq!(decision(&work).policy, StructurePolicy::Auto, "{policy:?}");
        assert_eq!(
            decision(&work).split_rule,
            quire_core::diagnostics::ImportSplitRule::EpubSpineFiles,
            "{policy:?}"
        );
        assert_eq!(
            policy_warnings(&work),
            [WarningDetail::EpubStructurePolicyWithoutToc],
            "{policy:?}"
        );
    }
}

#[test]
fn an_explicit_policy_overrides_nav_declared_containers() {
    let book = Book::new(
        &[
            ("pt1.xhtml", &body("<h1>Book One</h1>")),
            ("c1.xhtml", &body("<h1>Arrival</h1><p>First.</p>")),
        ],
        vec![
            typed(1, "Book One", "pt1.xhtml", "part"),
            e(2, "Arrival", "c1.xhtml"),
        ],
        TocDoc::Nav,
    );
    let auto = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&auto),
        [r#"Part "Book One" 0"#, r#"  Chapter "Arrival" 1"#]
    );
    let h1 = import(&book, StructurePolicy::H1Chapters);
    assert!(
        h1.tree.iter().all(|n| n.children.is_empty()),
        "{:?}",
        outline(&h1)
    );
    assert_eq!(h1.tree.len(), 2);
    assert_no_text_lost(&book, &h1);
}

/// Two parent entries in one file; `own` says which parents carry prose before their first
/// child.
fn sibling_parents(own: [bool; 3], share_anchor_first: bool) -> Book {
    let mut html = String::new();
    let mut toc = Vec::new();
    for (i, has) in own.iter().enumerate() {
        let n = i + 1;
        let prose = if *has {
            format!("<p>Own {n}.</p>")
        } else {
            String::new()
        };
        if share_anchor_first && i == 0 {
            html.push_str(&format!(
                r#"<section id="p{n}"><h1>Top {n}</h1>{prose}<h2>Kid {n}</h2><p>Kid prose {n}.</p></section>"#
            ));
            toc.push(e(1, &format!("Top {n}"), &format!("book.xhtml#p{n}")));
            toc.push(e(2, &format!("Kid {n}"), &format!("book.xhtml#p{n}")));
        } else {
            html.push_str(&format!(
                r#"<section id="p{n}"><h1>Top {n}</h1>{prose}<section id="k{n}"><h2>Kid {n}</h2><p>Kid prose {n}.</p></section></section>"#
            ));
            toc.push(e(1, &format!("Top {n}"), &format!("book.xhtml#p{n}")));
            toc.push(e(2, &format!("Kid {n}"), &format!("book.xhtml#k{n}")));
        }
    }
    Book::new(&[("book.xhtml", &body(&html))], toc, TocDoc::Ncx)
}

#[test]
fn one_parent_with_own_text_makes_its_whole_sibling_set_chapters() {
    for (own, share) in [
        ([false, true, false], false),
        ([true, true, false], false),
        ([false, true, true], true),
    ] {
        let book = sibling_parents(own, share);
        let work = import(&book, StructurePolicy::Auto);
        let shape = outline(&work);
        assert_eq!(shape.len(), 3, "{own:?} {shape:?}");
        assert!(shape.iter().all(|l| l.starts_with("Chapter ")), "{shape:?}");
        assert_no_text_lost(&book, &work);
    }
    let parts = import(&sibling_parents([false; 3], false), StructurePolicy::Auto);
    assert_eq!(parts.tree.len(), 3);
    assert!(parts.tree.iter().all(|n| n.kind == NodeKind::Part));
}

#[test]
fn an_alias_passes_its_children_to_the_entry_that_owns_the_place() {
    let book = Book::new(
        &[
            (
                "intro.xhtml",
                &body(r#"<h1 id="top">Intro</h1><p>Welcome.</p>"#),
            ),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        vec![
            e(1, "Intro", "intro.xhtml"),
            e(1, "List Chapters", "intro.xhtml"),
            e(2, "Intro again", "intro.xhtml#top"),
            e(2, "One", "c1.xhtml"),
            e(2, "Two", "c2.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [
            r#"Chapter "Intro" 1"#,
            r#"Chapter "One" 1"#,
            r#"Chapter "Two" 1"#
        ]
    );
    assert_eq!(toc_counts(&work).alias_entries, 2);
    assert_no_text_lost(&book, &work);
}

#[test]
fn two_entries_at_one_place_make_one_node_titled_by_the_first_in_any_flat_toc() {
    // Two entries link one file: the whole file, an id that opens it, or a later heading's id.
    // They share a place when both link the whole file, both name one id, or one links the
    // whole file and the other an id that opens it. A shared place is one node titled by the
    // entry that comes first, and the other entry is an alias whose label shows nowhere; a
    // later id is a node of its own.
    let whole = "mid.xhtml";
    let opening = "mid.xhtml#top";
    let later = "mid.xhtml#later";
    let pairs = [
        (whole, opening),
        (opening, whole),
        (whole, whole),
        (opening, opening),
        (whole, later),
        (opening, later),
    ];
    for doc in [TocDoc::Ncx, TocDoc::Nav] {
        for (first, second) in pairs {
            for wrapped in [false, true] {
                let open = if wrapped {
                    r#"<section id="top"><h1>Middle</h1>"#
                } else {
                    r#"<section><h1 id="top">Middle</h1>"#
                };
                let mid = body(&format!(
                    r#"{open}<p>Lead.</p><h2 id="later">Later</h2><p>More.</p></section>"#
                ));
                let shared = second != later;
                let book = Book::new(
                    &[
                        ("a.xhtml", &body("<h1>Alpha</h1><p>Opening pages.</p>")),
                        ("mid.xhtml", &mid),
                        ("z.xhtml", &body("<h1>Omega</h1><p>Closing pages.</p>")),
                    ],
                    vec![
                        e(1, "Alpha", "a.xhtml"),
                        e(1, "Middle", first),
                        e(1, if shared { "Unused" } else { "Later" }, second),
                        e(1, "Omega", "z.xhtml"),
                    ],
                    doc,
                );
                let work = import(&book, StructurePolicy::Auto);
                let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
                let case = format!("{first} then {second}, wrapped {wrapped}: {titles:?}");
                if shared {
                    assert_eq!(titles, ["Alpha", "Middle", "Omega"], "{case}");
                    assert_eq!(toc_counts(&work).alias_entries, 1, "{case}");
                } else {
                    assert_eq!(titles, ["Alpha", "Middle", "Later", "Omega"], "{case}");
                    assert_eq!(toc_counts(&work).alias_entries, 0, "{case}");
                }
                assert_no_text_lost(&book, &work);
            }
        }
    }
}

#[test]
fn dangling_fragments_are_removed_and_their_files_keep_one_node_each() {
    for missing_all in [true, false] {
        let second = if missing_all { "#gone2" } else { "#here" };
        let book = Book::new(
            &[
                ("a.xhtml", &body("<h1>Alpha</h1><p>First.</p>")),
                ("b.xhtml", &body(r#"<h1 id="here">Beta</h1><p>Second.</p>"#)),
            ],
            vec![
                e(1, "Alpha", "a.xhtml#gone1"),
                e(1, "Beta", &format!("b.xhtml{second}")),
            ],
            TocDoc::Nav,
        );
        let work = import(&book, StructurePolicy::Auto);
        assert_eq!(work.tree.len(), 2, "{:?}", outline(&work));
        assert_eq!(
            toc_counts(&work).dangling_entries,
            if missing_all { 2 } else { 1 }
        );
        assert_no_text_lost(&book, &work);
    }
}

#[test]
fn a_child_that_precedes_its_parent_is_read_as_its_sibling() {
    // Same file: the child's anchor comes before the parent's.
    let same = Book::new(
        &[(
            "book.xhtml",
            &body(
                r#"<section id="k"><h1>Early</h1><p>Early prose.</p></section><section id="p"><h1>Late</h1><p>Late prose.</p></section>"#,
            ),
        )],
        vec![e(1, "Late", "book.xhtml#p"), e(2, "Early", "book.xhtml#k")],
        TocDoc::Ncx,
    );
    // Earlier file.
    let earlier = Book::new(
        &[
            ("a.xhtml", &body("<h1>Early</h1><p>Early prose.</p>")),
            ("b.xhtml", &body("<h1>Late</h1><p>Late prose.</p>")),
        ],
        vec![e(1, "Late", "b.xhtml"), e(2, "Early", "a.xhtml")],
        TocDoc::Ncx,
    );
    for book in [same, earlier] {
        let work = import(&book, StructurePolicy::Auto);
        assert_eq!(
            outline(&work),
            [r#"Chapter "Early" 1"#, r#"Chapter "Late" 1"#]
        );
        assert_no_text_lost(&book, &work);
    }
}

#[test]
fn nav_group_labels_group_their_children_without_text_of_their_own() {
    let files = [
        ("c1.xhtml", body("<h1>One</h1><p>First.</p>")),
        ("c2.xhtml", body("<h1>Two</h1><p>Second.</p>")),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (*p, b.as_str())).collect();
    let untyped = Book::new(
        &files,
        vec![
            group(1, "Stories", None),
            e(2, "One", "c1.xhtml"),
            e(2, "Two", "c2.xhtml"),
        ],
        TocDoc::Nav,
    );
    let work = import(&untyped, StructurePolicy::Auto);
    assert_eq!(outline(&work), [r#"Chapter "One" 1"#, r#"Chapter "Two" 1"#]);
    let typed_part = Book::new(
        &files,
        vec![
            group(1, "Stories", Some("part")),
            e(2, "One", "c1.xhtml"),
            e(2, "Two", "c2.xhtml"),
        ],
        TocDoc::Nav,
    );
    let work = import(&typed_part, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [
            r#"Part "Stories" 0"#,
            r#"  Chapter "One" 1"#,
            r#"  Chapter "Two" 1"#
        ]
    );
}

#[test]
fn a_file_that_only_continues_a_chapter_joins_that_chapter() {
    let book = Book::new(
        &[
            ("a.xhtml", &body("<h1>Alpha</h1><p>Alpha prose.</p>")),
            (
                "b.xhtml",
                &body(r#"<p>Alpha goes on.</p><h2 id="sub">Later Part</h2><p>More.</p>"#),
            ),
            ("c.xhtml", &body("<h1>Gamma</h1><p>Gamma prose.</p>")),
        ],
        vec![
            e(1, "Alpha", "a.xhtml"),
            e(2, "Later Part", "b.xhtml#sub"),
            e(1, "Gamma", "c.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        outline(&work),
        [r#"Chapter "Alpha" 4"#, r#"Chapter "Gamma" 1"#]
    );
    assert_eq!(headings(&work), ["Later Part"]);
    assert_eq!(toc_counts(&work).in_text_entries, 1);
    assert_no_text_lost(&book, &work);
}

#[test]
fn a_part_heading_with_only_a_figure_gives_no_chapter_evidence() {
    for image in ["fig.png", "missing.png"] {
        let part = |n: &str| {
            format!(
                r#"<h1>Part {n}</h1><figure><img src="{image}" alt=""/><figcaption>Plate {n}</figcaption></figure><section id="c{n}"><h2>Ch {n}</h2><p>Text {n}.</p></section>"#
            )
        };
        let mut book = Book::new(
            &[
                ("p1.xhtml", &body(&part("1"))),
                ("p2.xhtml", &body(&part("2"))),
            ],
            vec![
                e(1, "Part 1", "p1.xhtml"),
                e(2, "Ch 1", "p1.xhtml#c1"),
                e(1, "Part 2", "p2.xhtml"),
                e(2, "Ch 2", "p2.xhtml#c2"),
            ],
            TocDoc::Ncx,
        );
        book.assets.push(("fig.png", MINIMAL_PNG_BYTES));
        let work = import(&book, StructurePolicy::Auto);
        let shape = outline(&work);
        assert_eq!(shape.len(), 4, "{image}: {shape:?}");
        assert!(shape[0].starts_with(r#"Part "Part 1""#), "{shape:?}");
        assert_eq!(shape[1], r#"  Chapter "Ch 1" 1"#);
    }
}

#[test]
fn a_three_level_toc_reads_as_a_wrapper_over_parts_over_chapters() {
    let book = Book::new(
        &[
            ("title.xhtml", &body("<h1>Collected</h1>")),
            ("pt1.xhtml", &body("<h1>Book One</h1>")),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("pt2.xhtml", &body("<h1>Book Two</h1>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        vec![
            e(1, "Collected", "title.xhtml"),
            e(2, "Book One", "pt1.xhtml"),
            e(3, "One", "c1.xhtml"),
            e(2, "Book Two", "pt2.xhtml"),
            e(3, "Two", "c2.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    let shape = outline(&work);
    assert!(shape[0].ends_with(r#""Collected" 0"#), "{shape:?}");
    assert_eq!(
        shape[1..],
        [
            r#"Part "Book One" 0"#,
            r#"  Chapter "One" 1"#,
            r#"Part "Book Two" 0"#,
            r#"  Chapter "Two" 1"#
        ]
    );
    let d = decision(&work);
    assert_eq!((d.part_level, d.chapter_level), (Some(2), Some(3)));
    assert_no_text_lost(&book, &work);
}

#[test]
fn a_front_matter_root_without_prose_beside_parts_is_read_as_one_of_them() {
    let book = Book::new(
        &[
            ("front.xhtml", &body("<h1>Front</h1>")),
            ("ded.xhtml", &body("<h1>Dedication</h1><p>For Ada.</p>")),
            ("pt1.xhtml", &body("<h1>Book One</h1>")),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
        ],
        vec![
            e(1, "Front", "front.xhtml"),
            e(2, "Dedication", "ded.xhtml"),
            e(1, "Book One", "pt1.xhtml"),
            e(2, "One", "c1.xhtml"),
        ],
        TocDoc::Nav,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(work.tree.len(), 2, "{:?}", outline(&work));
    assert!(work.tree.iter().all(|n| n.children.len() == 1));
    assert_no_text_lost(&book, &work);
}

/// The anchors of in-text entries sit inside a paragraph, a list item, a table cell, and a
/// notes container.
#[test]
fn removing_an_in_text_entry_from_the_toc_leaves_the_work_unchanged() {
    let html = r#"<section epub:type="chapter" id="ch"><h1>Chapter</h1><p>Before <span id="in-p">inside</span> after.</p><ol><li id="in-li">Item one</li><li>Item two</li></ol><table><tr><td id="in-td">Cell</td><td>Next</td></tr></table><section epub:type="footnotes" id="notes"><aside epub:type="footnote" id="n1"><p>A note.</p></aside></section><h2 id="sub">Sub</h2><p>Tail.</p></section>"#;
    // A second chapter keeps the first from being the book's one body chapter, which the
    // lone-chapter check would read as a wrapper.
    let file = [
        ("ch.xhtml", body(html)),
        ("end.xhtml", body("<h1>End</h1><p>Fin.</p>")),
    ];
    let files: Vec<(&str, &str)> = file.iter().map(|(p, b)| (*p, b.as_str())).collect();
    let full = vec![
        e(1, "Chapter", "ch.xhtml#ch"),
        e(2, "In paragraph", "ch.xhtml#in-p"),
        e(2, "In list", "ch.xhtml#in-li"),
        e(2, "In table", "ch.xhtml#in-td"),
        e(2, "Notes", "ch.xhtml#notes"),
        e(2, "Sub", "ch.xhtml#sub"),
        e(1, "End", "end.xhtml"),
    ];
    let tree_json = |toc: Vec<Entry>| {
        let work = import(&Book::new(&files, toc, TocDoc::Ncx), StructurePolicy::Auto);
        serde_json::to_value(&work.tree).unwrap()
    };
    let with_all = tree_json(full.clone());
    for drop in 1..full.len() - 1 {
        let mut toc = full.clone();
        toc.remove(drop);
        assert_eq!(tree_json(toc), with_all, "without {}", full[drop].label);
    }
}

/// The intro snippet decides between parts and chapters through the direct-text predicate;
/// whether the lowered intro holds a prose block must say the same.
#[test]
fn the_direct_text_predicate_agrees_with_the_lowered_blocks() {
    const INTROS: &[&str] = &[
        "",
        "<p>Plain prose.</p>",
        "<blockquote><p>An epigraph.</p></blockquote>",
        "<hr/>",
        "<p>* * *</p>",
        "<div>Loose div text.</div>",
        "<ul><li>A list item.</li></ul>",
        "<table><tr><td>Cell</td></tr></table>",
        "<h2>Only a subtitle</h2>",
        r#"<p><img src="missing.png" alt="plate"/></p>"#,
        "<pre>  preformatted\n    lines</pre>",
        "<ul><li><pre>a list item's preformatted line</pre></li></ul>",
        "<table><tr><td><pre>a cell's preformatted line</pre></td></tr></table>",
    ];
    for intro in INTROS {
        let part = |n: &str| {
            format!(
                r#"<h1>Top {n}</h1>{intro}<section id="c{n}"><h2>Kid {n}</h2><p>Kid prose.</p></section>"#
            )
        };
        let book = Book::new(
            &[
                ("a.xhtml", &body(&part("1"))),
                ("b.xhtml", &body(&part("2"))),
            ],
            vec![
                e(1, "Top 1", "a.xhtml"),
                e(2, "Kid 1", "a.xhtml#c1"),
                e(1, "Top 2", "b.xhtml"),
                e(2, "Kid 2", "b.xhtml#c2"),
            ],
            TocDoc::Ncx,
        );
        let flat = import(&book, StructurePolicy::H1Chapters);
        let first = &flat.tree[0].blocks;
        let kid = first
            .iter()
            .position(
                |b| matches!(b, Block::Heading { content, .. } if inline_text(content) == "Kid 1"),
            )
            .expect("the child stays an in-text heading");
        let lowered_prose = first[..kid].iter().any(|b| {
            !matches!(
                b,
                Block::Heading { .. }
                    | Block::Image { .. }
                    | Block::BlockQuote(_)
                    | Block::Preformatted { .. }
                    | Block::SceneBreak
            )
        });
        let auto = import(&book, StructurePolicy::Auto);
        let made_parts = auto.tree.iter().any(|n| n.kind == NodeKind::Part);
        assert_eq!(
            made_parts,
            !lowered_prose,
            "intro {intro:?}: {:?}",
            outline(&auto)
        );
    }
}

#[test]
fn a_demoted_heading_splits_back_and_a_part_child_merges() {
    let book = oreilly(true, true);
    let mut work = import(&book, StructurePolicy::Auto);
    let first = work.tree[0].id;
    let index = work.tree[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Heading { .. }))
        .expect("an in-text heading");
    let point = quire_core::structure::SplitPoint::title(first, index);
    quire_core::structure::split_literary_at(&mut work, &[point])
        .expect("the in-text TOC heading splits back into a chapter");
    assert_eq!(work.tree.len(), 3);
    assert_eq!(work.tree[1].title, "Section 1a");

    let mut parts = import(&pandoc_parts(TocDoc::Nav, false), StructurePolicy::Auto);
    let second = parts.tree[0].children[1].id;
    quire_core::structure::merge_literary_with_previous(&mut parts, second)
        .expect("a part's chapter merges into the one before it");
    assert_eq!(parts.tree[0].children.len(), 1);
}

/// One book file whose contents entry holds every chapter as a fragment child, opening with a
/// title page; `cover_entry` also lists the cover in the contents.
fn one_entry_over_its_chapters(cover_entry: bool, doc: TocDoc) -> Book {
    let mut toc = Vec::new();
    if cover_entry {
        toc.push(e(1, "Cover", "cover.xhtml"));
    }
    toc.push(e(1, "The Book", "book.xhtml"));
    for (n, title) in ["One", "Two", "Three"].iter().enumerate() {
        toc.push(e(2, title, &format!("book.xhtml#c{n}")));
    }
    let chapters: String = ["One", "Two", "Three"]
        .iter()
        .enumerate()
        .map(|(n, title)| {
            format!(r#"<section id="c{n}"><h2>{title}</h2><p>Body of {title}.</p></section>"#)
        })
        .collect();
    Book::new(
        &[
            ("cover.xhtml", &body("<h1>Cover</h1><p>Art.</p>")),
            (
                "book.xhtml",
                &body(&format!(
                    "<h1>The Book</h1><p>A title page by its author.</p>{chapters}"
                )),
            ),
        ],
        toc,
        doc,
    )
}

/// A contents list that hangs every chapter under one entry whose file opens with a title page
/// gives one body chapter that keeps its own entries in-text; that entry is read as a wrapper
/// instead, holding the title page, and its entries become the chapters.
#[test]
fn a_lone_chapter_over_its_own_entries_becomes_a_wrapper_over_chapters() {
    for cover_entry in [false, true] {
        for doc in [TocDoc::Ncx, TocDoc::Nav] {
            let book = one_entry_over_its_chapters(cover_entry, doc);
            let work = import(&book, StructurePolicy::Auto);
            let shape = outline(&work);
            let ctx = format!("cover entry {cover_entry}: {shape:#?}");
            let titles = node_titles(&work);
            for chapter in ["The Book", "One", "Two", "Three"] {
                assert!(titles.iter().any(|t| t == chapter), "{chapter}; {ctx}");
            }
            assert!(headings(&work).iter().all(|h| h != "One"), "{ctx}");
            let d = decision(&work);
            assert_eq!(d.chapter_level, Some(2), "{ctx}");
            assert!(toc_counts(&work).lone_chapter_unwrapped, "{ctx}");
            assert_eq!(toc_counts(&work).in_text_entries, 0, "{ctx}");
            assert_no_text_lost(&book, &work);
        }
    }
}

/// One chapter with prose and an in-text entry beside chapters that have no entries of their
/// own is not the lone-chapter shape: its entry stays in-text.
#[test]
fn one_chapter_with_an_in_text_entry_among_others_keeps_it_in_text() {
    let book = Book::new(
        &[
            (
                "zed.xhtml",
                &body(
                    r#"<h1>Zed</h1><p>Zed body.</p><h2 id="sub">Nested Sub</h2><p>Sub body.</p>"#,
                ),
            ),
            (
                "book.xhtml",
                &body(
                    r#"<h1>Alpha</h1><p>Alpha body.</p><section id="beta"><h1>Beta</h1><p>Beta body.</p></section>"#,
                ),
            ),
        ],
        vec![
            e(1, "Zed", "zed.xhtml"),
            e(2, "Nested Sub", "zed.xhtml#sub"),
            e(1, "Alpha", "book.xhtml"),
            e(1, "Beta", "book.xhtml#beta"),
        ],
        TocDoc::Nav,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(node_titles(&work), ["Zed", "Alpha", "Beta"]);
    assert!(headings(&work).iter().any(|h| h == "Nested Sub"));
    assert_eq!(toc_counts(&work).in_text_entries, 1);
    assert!(!toc_counts(&work).lone_chapter_unwrapped);
}

/// A random book whose reading order follows the TOC: every entry is a heading carrying its
/// label, opening a new file or continuing the current one, with optional prose after it. Some
/// headings carry a note, defined at the end of the heading's file.
fn random_book(rng: &mut SeededRng) -> Book {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut toc = Vec::new();
    let count = 2 + rng.range(9);
    let mut depth = 1usize;
    for i in 0..count {
        depth = match i {
            0 => 1,
            _ => 1 + rng.range((depth + 1).min(4)),
        };
        let label = format!("E{i}");
        let id = format!("e{i}");
        let level = depth.min(6);
        let (noteref, note) = if rng.bool_pct(30) {
            (
                format!(r##"<a epub:type="noteref" href="#n{i}">{NOTE_LABEL}</a>"##),
                format!(r#"<aside epub:type="footnote" id="n{i}"><p>note{i} text.</p></aside>"#),
            )
        } else {
            (String::new(), String::new())
        };
        let heading = format!(r#"<h{level} id="{id}">{label}{noteref}</h{level}>"#);
        let prose = if rng.bool_pct(55) {
            format!("<p>prose{i} words{i}.</p>")
        } else {
            String::new()
        };
        let new_file = files.is_empty() || rng.bool_pct(45);
        if new_file {
            let path = format!("f{}.xhtml", files.len());
            let lead = if i > 0 && rng.bool_pct(15) {
                format!("<p>lead{i} text.</p>")
            } else {
                String::new()
            };
            let href = if lead.is_empty() && rng.bool_pct(60) {
                path.clone()
            } else {
                format!("{path}#{id}")
            };
            files.push((path, format!("{lead}{heading}{prose}")));
            notes.push(note);
            toc.push(e(depth, &label, &href));
        } else {
            let (path, html) = files.last_mut().unwrap();
            html.push_str(&format!("{heading}{prose}"));
            notes.last_mut().unwrap().push_str(&note);
            toc.push(e(depth, &label, &format!("{path}#{id}")));
        }
    }
    let files: Vec<(String, String)> = files
        .into_iter()
        .zip(notes)
        .map(|((p, html), notes)| (p, body(&format!("{html}{notes}"))))
        .collect();
    Book {
        files,
        toc,
        doc: if rng.bool_pct(50) {
            TocDoc::Ncx
        } else {
            TocDoc::Nav
        },
        non_linear: Vec::new(),
        assets: Vec::new(),
    }
}

fn node_titles(work: &Work) -> Vec<String> {
    fn walk(nodes: &[LiteraryNode], out: &mut Vec<String>) {
        for n in nodes {
            out.push(n.title.clone());
            walk(&n.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&work.tree, &mut out);
    out
}

#[test]
fn random_toc_trees_keep_every_word_and_split_only_at_toc_entries() {
    run_seeded("epub_toc_shapes", 64, |seed, rng| {
        let book = random_book(rng);
        let work = import(&book, StructurePolicy::Auto);
        let shape = outline(&work);
        let ctx = format!("seed {seed:#x}: {:?}\n{shape:#?}", book.files);

        assert_eq!(work_words(&work), source_words(&book), "{ctx}");
        assert_each_container_opens_once(&work);

        let labels: Vec<&str> = book.toc.iter().map(|e| e.label.as_str()).collect();
        let titles = node_titles(&work);
        for title in &titles {
            assert!(
                labels.contains(&title.as_str()),
                "node {title:?} is no TOC entry; {ctx}"
            );
        }
        let in_text = headings(&work);
        for label in &labels {
            let shown = titles.iter().any(|t| t == label) || in_text.iter().any(|h| h == label);
            assert!(
                shown,
                "entry {label} is neither a node nor an in-text heading; {ctx}"
            );
        }

        // Nested entries always give the book more than one body node.
        if book.toc.iter().any(|e| e.depth > 1) {
            fn body_nodes(nodes: &[LiteraryNode]) -> usize {
                nodes
                    .iter()
                    .filter(|n| !matches!(n.kind, NodeKind::FrontMatter | NodeKind::BackMatter))
                    .map(|n| 1 + body_nodes(&n.children))
                    .sum()
            }
            assert!(
                body_nodes(&work.tree) > 1,
                "a nested TOC imports as one body chapter; {ctx}"
            );
        }

        let again = import(&book, StructurePolicy::Auto);
        assert_eq!(
            serde_json::to_value(&again.tree).unwrap(),
            serde_json::to_value(&work.tree).unwrap(),
            "{ctx}"
        );

        let d = decision(&work);
        let explicit = match (d.part_level, d.chapter_level) {
            (Some(1), Some(2)) => Some(StructurePolicy::H1PartsH2Chapters),
            (None, Some(1)) => Some(StructurePolicy::H1Chapters),
            (None, Some(2)) => Some(StructurePolicy::H2Chapters),
            // Below a chain of lone wrappers no explicit policy maps the tiers.
            (Some(p), Some(c)) => {
                assert!(p >= 2 && c == p + 1, "{ctx}");
                None
            }
            (None, Some(c)) => {
                assert!(c >= 3, "{ctx}");
                None
            }
            (_, None) => panic!("a TOC book records its chapter level; {ctx}"),
        };
        if let Some(policy) = explicit {
            let same = import(&book, policy);
            assert_eq!(outline(&same), shape, "Auto differs from {policy:?}; {ctx}");
        }
    });
}

/// The label of every generated note reference.
const NOTE_LABEL: &str = "*";

/// A random single-file book with no usable contents list (no entries, or one entry for the
/// whole file), so the importer splits it at its own headings. It holds headings of levels 1 to
/// 3 before, between and after the splits, some carrying a note; paragraphs, some carrying a
/// note; end tags with nothing to close; and note definitions, some followed later by another
/// element with the same id. Note words start with `note`, so a title that took a note's text
/// shows.
fn random_lone_chapter_book(rng: &mut SeededRng) -> Book {
    let mut html = String::new();
    let mut pending_notes: Vec<usize> = Vec::new();
    let mut defined: Vec<usize> = Vec::new();
    let mut notes = 0usize;
    let mut noteref = |rng: &mut SeededRng, pending: &mut Vec<usize>| {
        if rng.bool_pct(35) {
            pending.push(notes);
            notes += 1;
            format!(
                r##"<a epub:type="noteref" href="#n{}">{NOTE_LABEL}</a>"##,
                notes - 1
            )
        } else {
            String::new()
        }
    };
    let count = 1 + rng.range(10);
    for i in 0..count {
        match rng.range(11) {
            0..=3 => {
                let level = 1 + rng.range(3);
                let note = noteref(rng, &mut pending_notes);
                html.push_str(&format!("<h{level}>head{i} w{i}{note}</h{level}>"));
            }
            4..=7 => {
                let note = noteref(rng, &mut pending_notes);
                html.push_str(&format!("<p>para{i} w{i}{note} more{i}.</p>"));
            }
            8 => html.push_str(rng.choose(&["</div>", "</p></span>", "</section></em>"])),
            // A cover or plate, which may open the book before its first heading.
            9 => html.push_str(r#"<p><img src="fig.png" alt=""/></p>"#),
            _ => {
                html.push_str(r#"<section epub:type="footnotes">"#);
                for note in pending_notes.drain(..) {
                    html.push_str(&format!(
                        r#"<aside epub:type="footnote" id="n{note}"><p>note{note} words.</p></aside>"#
                    ));
                    defined.push(note);
                }
                if !defined.is_empty() && rng.bool_pct(50) {
                    let note = *rng.choose(&defined);
                    html.push_str(&format!(
                        r#"<aside epub:type="footnote" id="n{note}"><p>again{note} {i}.</p></aside>"#
                    ));
                }
                html.push_str("</section>");
            }
        }
    }
    for note in pending_notes {
        html.push_str(&format!(
            r#"<aside epub:type="footnote" id="n{note}"><p>note{note} words.</p></aside>"#
        ));
    }
    // A book with no text at all is rejected as empty, which is not what this suite tests.
    if !html.contains("head") && !html.contains("para") {
        html.push_str("<p>only words.</p>");
    }
    let toc = if rng.bool_pct(50) {
        Vec::new()
    } else {
        vec![e(1, "Whole", "book.xhtml")]
    };
    Book {
        files: vec![("book.xhtml".to_string(), body(&html))],
        toc,
        doc: if rng.bool_pct(50) {
            TocDoc::Ncx
        } else {
            TocDoc::Nav
        },
        non_linear: Vec::new(),
        assets: vec![("fig.png", MINIMAL_PNG_BYTES)],
    }
}

/// The `<h{level}>` headings of generated `html` as (title without its note, whether a paragraph
/// follows right after it).
fn level_headings(html: &str, level: usize) -> Vec<(String, bool)> {
    let (open, close) = (format!("<h{level}>"), format!("</h{level}>"));
    html.match_indices(&open)
        .map(|(at, _)| {
            let rest = &html[at + open.len()..];
            let title = rest[..rest.find('<').unwrap()].to_string();
            let after = &rest[rest.find(&close).unwrap() + close.len()..];
            (title, after.starts_with("<p>para"))
        })
        .collect()
}

#[test]
fn a_lone_chapter_split_at_its_headings_keeps_every_word_once() {
    run_seeded("epub_lone_chapter_headings", 512, |seed, rng| {
        let book = random_lone_chapter_book(rng);
        let work = import(&book, StructurePolicy::Auto);
        let ctx = format!("seed {seed:#x}: {:?}\n{:#?}", book.files, outline(&work));

        // The text before the first split is titled by the book's title or the contents entry,
        // which are labels, not words of the file.
        let mut shown = work_words(&work);
        shown.retain(|w| w != "Shapes" && w != "Whole");
        assert_eq!(shown, source_words(&book), "{ctx}");

        let titles = node_titles(&work);
        for title in &titles {
            assert!(
                !title.contains("note"),
                "title {title:?} holds note text; {ctx}"
            );
        }

        // The flat level is 2 with two `<h2>`, else 1 with two `<h1>`. When two headings of that
        // level are each followed by a paragraph, the book splits; once it splits, every heading
        // of that level titles its own node, so no two of them share one.
        let html = &book.files[0].1;
        let (h2, h1) = (level_headings(html, 2), level_headings(html, 1));
        let flat = if h2.len() >= 2 { &h2 } else { &h1 };
        let split = work.tree.len() > 1;
        if flat.len() >= 2 && flat.iter().filter(|(_, text)| *text).count() >= 2 {
            assert!(
                split,
                "two headings with text did not split the book; {ctx}"
            );
        }
        if split && flat.len() >= 2 {
            for (title, _) in flat {
                assert!(
                    titles.contains(title),
                    "heading {title:?} does not title its own node; {ctx}"
                );
            }
        }

        let d = decision(&work);
        if d.split_rule == ImportSplitRule::HtmlHeadings {
            let html = &book.files[0].1;
            let source_counts: Vec<usize> = (1..=6)
                .map(|level| html.matches(&format!("<h{level}>")).count())
                .collect();
            assert_eq!(d.heading_counts.to_vec(), source_counts, "{ctx}");
        }
        let (parts, chapters) = (d.part_count, d.chapter_count);
        let leaves = |kind: NodeKind| {
            fn walk(nodes: &[LiteraryNode], kind: NodeKind) -> usize {
                nodes
                    .iter()
                    .map(|n| usize::from(n.kind == kind) + walk(&n.children, kind))
                    .sum()
            }
            walk(&work.tree, kind)
        };
        assert_eq!(
            (parts, chapters),
            (leaves(NodeKind::Part), leaves(NodeKind::Chapter)),
            "{ctx}"
        );
    });
}

/// Container nodes in tree order, as `Kind "Title"`. Every TOC container opens once, so no
/// title repeats unless the TOC repeats it.
fn containers(work: &Work) -> Vec<String> {
    fn walk(nodes: &[LiteraryNode], out: &mut Vec<String>) {
        for n in nodes {
            if !n.children.is_empty() {
                out.push(format!("{:?} {:?}", n.kind, n.title));
            }
            walk(&n.children, out);
        }
    }
    let mut out = Vec::new();
    walk(&work.tree, &mut out);
    out
}

fn assert_each_container_opens_once(work: &Work) {
    let list = containers(work);
    let mut seen = std::collections::HashSet::new();
    for c in &list {
        assert!(seen.insert(c), "{c} opens twice: {:#?}", outline(work));
    }
}

/// A file that holds only in-text entries stays inside the container of the node before it,
/// even when that node is back matter it cannot merge into.
#[test]
fn a_file_with_only_in_text_entries_stays_in_the_open_container() {
    let book = Book::new(
        &[
            ("p1.xhtml", &body("<h1>Part One</h1>")),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("notes.xhtml", &body("<h1>Notes</h1><p>Note one.</p>")),
            (
                "more.xhtml",
                &body(r#"<p>Notes go on.</p><h3 id="late">Late Notes</h3><p>Note two.</p>"#),
            ),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
            ("p2.xhtml", &body("<h1>Part Two</h1>")),
            ("c3.xhtml", &body("<h1>Three</h1><p>Third.</p>")),
        ],
        vec![
            e(1, "Part One", "p1.xhtml"),
            e(2, "One", "c1.xhtml"),
            e(2, "Notes", "notes.xhtml"),
            e(3, "Late Notes", "more.xhtml#late"),
            e(2, "Two", "c2.xhtml"),
            e(1, "Part Two", "p2.xhtml"),
            e(2, "Three", "c3.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert_eq!(
        containers(&work),
        [r#"Part "Part One""#, r#"Part "Part Two""#],
        "{:#?}",
        outline(&work)
    );
    assert_each_container_opens_once(&work);
}

/// The navigation document of a one-file book is also its body: the chapters its TOC points
/// to are chapters, not front matter.
#[test]
fn a_navigation_document_that_holds_the_chapters_keeps_them_as_chapters() {
    let html = page(
        "book.xhtml",
        r#"<body><nav epub:type="toc"><ol><li><a href="book.xhtml#ch1">One</a></li><li><a href="book.xhtml#ch2">Two</a></li></ol></nav><section id="ch1"><h1>One</h1><p>First.</p></section><section id="ch2"><h1>Two</h1><p>Second.</p></section></body>"#,
    );
    let opf = r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>One File</dc:title><dc:language>en</dc:language></metadata><manifest><item id="book" href="book.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="book"/></spine></package>"#;
    let bytes = build_epub(&[
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/book.xhtml", html.as_bytes()),
    ]);
    let work = EpubImporter
        .import_with_policy(&bytes, StructurePolicy::Auto)
        .expect("one-file EPUB imports");
    assert_eq!(outline(&work), [r#"Chapter "One" 1"#, r#"Chapter "Two" 1"#]);
}

/// Text that opens a spine file before the TOC entry pointing into it continues the node the
/// TOC entry before it started when that node is a chapter or matter of running prose: a
/// Prologue (front matter), an Epilogue, an Afterword, or About the Author. There it never
/// becomes the opening of the next chapter. (Lead blocks that are all quotations, images, or
/// headings stay the next chapter's epigraph.) Other matter (a Contents page, a cover, a
/// Copyright page, a Glossary, an Index) never takes the text: it opens the next chapter, which
/// prints, so the text neither hides in excluded matter nor lifts short matter into print. No
/// text is lost either way. A node the importer made without a TOC entry keeps the lead text out.
#[test]
fn lead_text_continues_a_chapter_or_prose_matter_and_never_hides_in_other_matter() {
    let titles = [
        ("Prologue", NodeKind::FrontMatter, true),
        ("Prologue: The Storm", NodeKind::FrontMatter, true),
        ("Epilogue", NodeKind::BackMatter, true),
        ("Afterword", NodeKind::BackMatter, true),
        ("About the Author", NodeKind::BackMatter, true),
        ("The Storm", NodeKind::Chapter, true),
        ("Contents", NodeKind::FrontMatter, false),
        ("Cover", NodeKind::FrontMatter, false),
        ("Copyright", NodeKind::FrontMatter, false),
        ("Glossary", NodeKind::BackMatter, false),
        ("Index", NodeKind::BackMatter, false),
    ];
    let leads = [
        "<p>Tail of the opening.</p>",
        "<p>Tail one.</p><p>Tail two.</p>",
        "<p>Tail.</p><blockquote><p>Quoted tail.</p></blockquote>",
        "<div><p>Wrapped tail.</p></div>",
    ];
    let is_lead_word = |w: &String| ["Tail", "Quoted", "Wrapped"].contains(&w.as_str());
    let node_words = |node: &LiteraryNode| {
        let mut words = Vec::new();
        node.blocks.iter().for_each(|b| block_words(b, &mut words));
        words
    };
    for (title, kind, receives) in titles {
        for lead in leads {
            for fragment_entry in [false, true] {
                for doc in [TocDoc::Ncx, TocDoc::Nav] {
                    let first_href = if fragment_entry {
                        "m.xhtml#m"
                    } else {
                        "m.xhtml"
                    };
                    let book = Book::new(
                        &[
                            (
                                "m.xhtml",
                                &body(&format!(r#"<h1 id="m">{title}</h1><p>Opening words.</p>"#)),
                            ),
                            (
                                "c.xhtml",
                                &body(&format!(
                                    r#"{lead}<h1 id="c1">Chapter One</h1><p>Body one.</p>"#
                                )),
                            ),
                        ],
                        vec![e(1, title, first_href), e(1, "Chapter One", "c.xhtml#c1")],
                        doc,
                    );
                    let work = import(&book, StructurePolicy::Auto);
                    let ctx = format!("{title} / {lead} / fragment {fragment_entry}");
                    assert_eq!(work.tree.len(), 2, "{ctx}: {:#?}", outline(&work));
                    let (matter, chapter) = (&work.tree[0], &work.tree[1]);
                    assert_eq!((matter.title.as_str(), matter.kind), (title, kind), "{ctx}");
                    assert_eq!(chapter.title, "Chapter One", "{ctx}");
                    assert!(
                        node_words(matter).iter().any(|w| w.starts_with("Opening")),
                        "{ctx}: {:#?}",
                        outline(&work)
                    );
                    let (receiver, other) = if receives {
                        (matter, chapter)
                    } else {
                        (chapter, matter)
                    };
                    assert!(
                        node_words(receiver).iter().any(is_lead_word)
                            && !node_words(other).iter().any(is_lead_word),
                        "{ctx}: {:#?}",
                        outline(&work)
                    );
                    assert!(
                        work.default_book_node_ids().contains(&receiver.id),
                        "{ctx}: the lead text does not print {:#?}",
                        outline(&work)
                    );
                    if receives {
                        assert_no_text_lost(&book, &work);
                    } else {
                        // The next chapter also keeps its heading as its first block after the
                        // lead text, so only check that every source word is still there.
                        let mut shown = work_words(&work);
                        for word in source_words(&book) {
                            let Some(at) = shown.iter().position(|w| *w == word) else {
                                panic!("{ctx}: {word:?} is lost {:#?}", outline(&work));
                            };
                            shown.remove(at);
                        }
                    }
                }
            }
        }
    }

    // A title page no TOC entry points to is the importer's node, not a TOC entry's.
    let book = Book::new(
        &[
            ("titlepage.xhtml", &body("<p>Title Words</p>")),
            (
                "c.xhtml",
                &body(r#"<p>Lead text.</p><h1 id="c1">Chapter One</h1><p>Body one.</p>"#),
            ),
        ],
        vec![e(1, "Chapter One", "c.xhtml#c1")],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    let first = &work.tree[0];
    assert_eq!(first.kind, NodeKind::FrontMatter, "{:#?}", outline(&work));
    assert!(
        !node_words(first).contains(&"Lead".to_string()),
        "{:#?}",
        outline(&work)
    );
}

/// One chapter between a Prologue and an Epilogue is a chapter of the story, not a wrapper of
/// the whole book: its own TOC children stay in-text headings, as they do between two other
/// chapters. Matter that is not part of the story (a preface, an index) leaves the chapter
/// alone in the book, and then it still reads as a wrapper whose children are the chapters.
#[test]
fn a_lone_chapter_between_story_matter_keeps_its_sections_in_text() {
    let chapter = r#"<h1>Chapter One</h1><p>Lead.</p><h2 id="s1">Section A</h2><p>A text.</p><h2 id="s2">Section B</h2><p>B text.</p>"#;
    let story = [
        ("Prologue", "Epilogue"),
        ("Prologue: Ashes", "Epilogue"),
        ("Prologue", "Afterword"),
    ];
    for (before, after) in story {
        for doc in [TocDoc::Ncx, TocDoc::Nav] {
            let book = Book::new(
                &[
                    (
                        "p.xhtml",
                        &body(&format!("<h1>{before}</h1><p>Opening.</p>")),
                    ),
                    ("c.xhtml", &body(chapter)),
                    (
                        "e.xhtml",
                        &body(&format!("<h1>{after}</h1><p>Closing.</p>")),
                    ),
                ],
                vec![
                    e(1, before, "p.xhtml"),
                    e(1, "Chapter One", "c.xhtml"),
                    e(2, "Section A", "c.xhtml#s1"),
                    e(2, "Section B", "c.xhtml#s2"),
                    e(1, after, "e.xhtml"),
                ],
                doc,
            );
            let work = import(&book, StructurePolicy::Auto);
            let titles: Vec<&str> = work.tree.iter().map(|n| n.title.as_str()).collect();
            assert_eq!(
                titles,
                [before, "Chapter One", after],
                "{:#?}",
                outline(&work)
            );
            assert_eq!(work.tree[1].kind, NodeKind::Chapter);
            assert!(
                !toc_counts(&work).lone_chapter_unwrapped,
                "{before} / {after}"
            );
            assert_no_text_lost(&book, &work);
        }
    }

    let book = Book::new(
        &[
            ("preface.xhtml", &body("<h1>Preface</h1><p>Why.</p>")),
            ("c.xhtml", &body(chapter)),
            ("index.xhtml", &body("<h1>Index</h1><p>Terms.</p>")),
        ],
        vec![
            e(1, "Preface", "preface.xhtml"),
            e(1, "Chapter One", "c.xhtml"),
            e(2, "Section A", "c.xhtml#s1"),
            e(2, "Section B", "c.xhtml#s2"),
            e(1, "Index", "index.xhtml"),
        ],
        TocDoc::Nav,
    );
    let work = import(&book, StructurePolicy::Auto);
    assert!(
        toc_counts(&work).lone_chapter_unwrapped,
        "{:#?}",
        outline(&work)
    );
    assert_no_text_lost(&book, &work);
}

#[test]
fn boilerplate_toc_child_splits_out_pgheader_footer_stays_footer_and_front_root_stays_frontmatter()
{
    // 1. A TOC child boilerplate entry ("Transcriber's Note") inside a chapter file splits into
    //    its own auto-excludable BackMatter node, while ordinary child headings stay in-text.
    let ch1_html = concat!(
        r#"<h1>Chapter 1</h1><p>Main story text.</p>"#,
        r#"<h2 id="sub">Ordinary Subheading</h2><p>More story.</p>"#,
        r#"<h2 id="tn">Transcriber's Note</h2><p>Corrected minor typos.</p>"#,
        r#"<section id="pg-footer" class="pg-boilerplate pgheader"><p>*** END OF THE PROJECT GUTENBERG EBOOK ***</p></section>"#,
    );
    let book = Book::new(
        &[
            ("ch1.xhtml", &body(ch1_html)),
            (
                "ch2.xhtml",
                &body("<h1>Chapter 2</h1><p>Second chapter.</p>"),
            ),
        ],
        vec![
            e(1, "Chapter 1", "ch1.xhtml"),
            e(2, "Ordinary Subheading", "ch1.xhtml#sub"),
            e(2, "Transcriber's Note", "ch1.xhtml#tn"),
            e(1, "Chapter 2", "ch2.xhtml"),
        ],
        TocDoc::Ncx,
    );
    let work = import(&book, StructurePolicy::Auto);
    let tn = work
        .tree
        .iter()
        .find(|n| n.title == "Transcriber's Note")
        .expect("Transcriber's Note child must split into its own node");
    assert_eq!(tn.kind, NodeKind::BackMatter);
    assert!(
        quire_core::model::is_auto_excluded_boilerplate(tn),
        "split Transcriber's Note must be auto-excludable boilerplate"
    );
    assert!(
        !work.tree.iter().any(|n| n.title == "Ordinary Subheading"),
        "ordinary child heading in chapter file must stay in-text"
    );

    // 2. A `#pg-footer` section carrying class `pgheader` must become Project Gutenberg Footer
    //    (BackMatter), never Project Gutenberg Header.
    let pg_footer = work
        .tree
        .iter()
        .find(|n| n.title == "Project Gutenberg Footer")
        .expect("pg-footer with class pgheader must classify as Project Gutenberg Footer");
    assert_eq!(pg_footer.kind, NodeKind::BackMatter);
    assert!(
        !work
            .tree
            .iter()
            .any(|n| n.title == "Project Gutenberg Header"),
        "pg-footer must never be misclassified as Project Gutenberg Header"
    );

    // 3. A front-matter TOC root with no prose beside Parts becomes a FrontMatter container, not
    //    a Part, and does not inflate part_count.
    let front_book = Book::new(
        &[
            ("front.xhtml", &body("<h1>Front</h1>")),
            ("preface.xhtml", &body("<h1>Preface</h1><p>For Ada.</p>")),
            ("pt1.xhtml", &body("<h1>Book One</h1>")),
            ("c1.xhtml", &body("<h1>One</h1><p>First.</p>")),
            ("pt2.xhtml", &body("<h1>Book Two</h1>")),
            ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
        ],
        vec![
            e(1, "Front", "front.xhtml"),
            e(2, "Preface", "preface.xhtml"),
            e(1, "Book One", "pt1.xhtml"),
            e(2, "One", "c1.xhtml"),
            e(1, "Book Two", "pt2.xhtml"),
            e(2, "Two", "c2.xhtml"),
        ],
        TocDoc::Nav,
    );
    let front_work = import(&front_book, StructurePolicy::Auto);
    assert_eq!(front_work.tree.len(), 3, "{:?}", outline(&front_work));
    assert_eq!(front_work.tree[0].kind, NodeKind::FrontMatter);
    assert_eq!(front_work.tree[0].title, "Front");
    assert_eq!(front_work.tree[1].kind, NodeKind::Part);
    assert_eq!(front_work.tree[2].kind, NodeKind::Part);
    let d = decision(&front_work);
    assert_eq!(d.part_count, 2);
    assert_eq!(d.chapter_count, 2);
}

/// A chapter's first paragraph is its text unless it repeats the chapter's contents title word
/// for word. A first line that matches the title only once case or punctuation is folded (a
/// poem titled by its first line) stays, with no warning. An exact repeat, spaces aside, is
/// removed so the title prints once, and the import reports it by the chapter's title.
#[test]
fn a_first_paragraph_is_removed_only_when_it_repeats_the_title_exactly_and_is_reported() {
    const LINES: &[&str] = &[
        "Because I could not stop for Death",
        "I heard a Fly buzz when I died",
        "Hope is the thing with feathers",
        "The Soul selects her own Society",
    ];
    fn fold_variant(line: &str, rng: &mut SeededRng) -> String {
        match rng.range(4) {
            0 => format!("{line},"),
            1 => format!("{line} -"),
            2 => line.to_uppercase(),
            _ => format!("{}!", line.to_lowercase()),
        }
    }
    let removed = |work: &Work| -> Vec<String> {
        work.structured_import_warnings
            .iter()
            .filter_map(|w| match &w.detail {
                Some(WarningDetail::ImportTitleParagraphRemoved { title }) => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    run_seeded("epub_title_paragraph_repeat", 64, |seed, rng| {
        let title = *rng.choose(LINES);
        let exact = rng.bool_pct(50);
        let first = if exact {
            format!("  {}\n ", title.replace(' ', "  "))
        } else {
            fold_variant(title, rng)
        };
        let book = Book::new(
            &[
                (
                    "c1.xhtml",
                    &body(&format!("<p>{first}</p><p>He kindly stopped for me.</p>")),
                ),
                ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
            ],
            vec![e(1, title, "c1.xhtml"), e(1, "Two", "c2.xhtml")],
            TocDoc::Ncx,
        );
        let work = import(&book, StructurePolicy::Auto);
        let ctx = format!("seed {seed:#x}: {first:?}\n{:#?}", outline(&work));
        let chapter = work
            .tree
            .iter()
            .find(|n| n.title == title)
            .unwrap_or_else(|| panic!("{ctx}"));
        let opening: Vec<String> = chapter.blocks.iter().map(Block::plain_text).collect();
        if exact {
            assert_eq!(opening, ["He kindly stopped for me."], "{ctx}");
            assert_eq!(removed(&work), [title], "{ctx}");
        } else {
            assert_eq!(
                opening,
                [first.as_str(), "He kindly stopped for me."],
                "{ctx}"
            );
            assert!(removed(&work).is_empty(), "{ctx}");
        }
    });
}

/// The chapter title is plain text, so a heading that repeats it with a reading over its words
/// stays, also after an ornament.
#[test]
fn a_heading_that_repeats_the_title_keeps_its_reading() {
    let heading = Block::heading(
        1,
        vec![Inline::Ruby {
            base: "東京".into(),
            annotation: "とうきょう".into(),
        }],
    );
    let prose = Block::paragraph(vec![Inline::Text("Body".into())]);
    for (ornament, expected) in [
        ("", vec![heading.clone(), prose.clone()]),
        ("<p>❦</p>", vec![Block::SceneBreak, heading, prose]),
    ] {
        let opening = format!("{ornament}<h1><ruby>東京<rt>とうきょう</rt></ruby></h1><p>Body</p>");
        let book = Book::new(
            &[
                ("c1.xhtml", &body(&opening)),
                ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
            ],
            vec![e(1, "東京", "c1.xhtml"), e(1, "Two", "c2.xhtml")],
            TocDoc::Nav,
        );
        let work = import(&book, StructurePolicy::Auto);
        assert_eq!(work.tree[0].title, "東京");
        assert_eq!(work.tree[0].blocks, expected, "{opening}");
    }
}

/// A line of ornaments, with a reading or as a scene break, stays on either side of the heading
/// that repeats the title, and only the heading goes. A title set on two lines goes whole.
#[test]
fn ornaments_stay_beside_the_heading_that_repeats_the_title() {
    let prose = Block::paragraph(vec![Inline::Text("Body".into())]);
    let mut cases = vec![(
        "Chapter 1: The Arrival",
        "<h1>Chapter 1</h1><h2>The Arrival</h2>".to_string(),
        vec![prose.clone()],
    )];
    for glyphs in ["· · ·", "❦", "* * *", "⁂"] {
        let pause = Block::paragraph(vec![Inline::Ruby {
            base: glyphs.into(),
            annotation: "pause".into(),
        }]);
        for (ornaments, block) in [
            (format!("<p><ruby>{glyphs}<rt>pause</rt></ruby></p>"), pause),
            (format!("<p>{glyphs}</p>"), Block::SceneBreak),
        ] {
            for opening in [
                format!("<h1>First</h1>{ornaments}"),
                format!("{ornaments}<h1>First</h1>"),
            ] {
                cases.push(("First", opening, vec![block.clone(), prose.clone()]));
            }
        }
    }
    for (title, opening, expected) in cases {
        let book = Book::new(
            &[
                ("c1.xhtml", &body(&format!("{opening}<p>Body</p>"))),
                ("c2.xhtml", &body("<h1>Two</h1><p>Second.</p>")),
            ],
            vec![e(1, title, "c1.xhtml"), e(1, "Two", "c2.xhtml")],
            TocDoc::Nav,
        );
        let work = import(&book, StructurePolicy::Auto);
        assert_eq!(work.tree[0].title, title);
        assert_eq!(work.tree[0].blocks, expected, "{opening}");
        assert!(
            !work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportTitleParagraphRemoved { .. })
            )),
            "{opening}"
        );
    }
}
