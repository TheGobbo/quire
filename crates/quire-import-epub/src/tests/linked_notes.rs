//! Notes of books without EPUB 3 note markup: which blocks become footnotes, by their class,
//! their place, or the links between them and their reference, and which links never do.

use super::*;

/// Imports a book of the given spine files, each `(name, body)`, and returns every section as a
/// `# title` line followed by the `styled_text` of its blocks. Notes print as `{text}`.
fn read_book(files: &[(&str, &str)]) -> Vec<String> {
    let mut manifest = String::new();
    let mut spine = String::new();
    for (i, (name, _)) in files.iter().enumerate() {
        manifest +=
            &format!(r#"<item id="f{i}" href="{name}" media-type="application/xhtml+xml"/>"#);
        spine += &format!(r#"<itemref idref="f{i}"/>"#);
    }
    let opf = format!(
        r#"<?xml version="1.0"?><package version="2.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Linked</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="book.css" media-type="text/css"/>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    let docs: Vec<(String, String)> = files
        .iter()
        .map(|(name, body)| {
            let doc = format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head/><body>{body}</body></html>"#
            );
            (format!("OEBPS/{name}"), doc)
        })
        .collect();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("OEBPS/content.opf", opf.as_bytes()),
        (
            "OEBPS/book.css",
            b".it { font-style: italic } .b { font-weight: bold }",
        ),
    ];
    entries.extend(docs.iter().map(|(p, d)| (p.as_str(), d.as_bytes())));
    let work = EpubImporter
        .import(&build_epub(&entries))
        .expect("linked book");
    let about_notes = |w: &&str| w.contains("note");
    assert_eq!(
        warnings_besides_summary(&work)
            .into_iter()
            .find(about_notes),
        None
    );
    let mut out = Vec::new();
    for node in &work.tree {
        out.push(format!("# {}", node.title));
        for block in &node.blocks {
            match block {
                Block::Paragraph { content, .. } => out.push(styled_text(content)),
                Block::Heading { content, .. } => out.push(format!("## {}", styled_text(content))),
                Block::List { items, .. } => {
                    out.extend(items.iter().map(|i| format!("- {}", styled_text(i))));
                }
                Block::SceneBreak => out.push("***".to_string()),
                other => out.push(other.plain_text()),
            }
        }
    }
    out
}

/// The lines of a one-file book after its section title.
fn read_chapter(body: &str) -> Vec<String> {
    read_book(&[("ch1.xhtml", body)]).split_off(1)
}

#[test]
fn a_block_becomes_the_note_of_its_reference() {
    for (what, body, expected) in [
        (
            "EPUB 3 markup",
            r##"<p>Text<a epub:type="noteref" href="#n1">1</a>.</p><aside epub:type="footnote" id="n1"><p>Note.</p></aside>"##,
            "Text{Note.}.",
        ),
        (
            "EPUB 3 markup with the id inside",
            r##"<p>Text<a epub:type="noteref" href="#n1">1</a>.</p><aside epub:type="footnote"><p id="n1">Note.</p></aside>"##,
            "Text{Note.}.",
        ),
        (
            "class on the paragraph",
            r##"<p>Text<sup><a href="#fn1">1</a></sup>.</p><p class="footnote" id="fn1">1. A <span class="it">styled</span> <span class="b">note</span>.</p>"##,
            "Text{A _styled_ *note*.}.",
        ),
        (
            "class with a number, a separator, and a spaced marker",
            r##"<p>Text <a href="#fn1">1</a> goes on.</p><p class="Endnote-Text1" id="fn1">Note.</p>"##,
            "Text {Note.} goes on.",
        ),
        (
            "class on a wrapper with the id on the anchor (Project Gutenberg)",
            r##"<p>Text<a id="FNanchor_1"></a><a href="#Footnote_1" class="fnanchor">[1]</a> more.</p><div class="footnote"><p><a id="Footnote_1"></a><a href="#FNanchor_1"><span class="label">[1]</span></a> Note.</p><p>Second paragraph.</p></div>"##,
            "Text{Note.|Second paragraph.} more.",
        ),
        (
            "class on the paragraph and an id on its wrapper (Word)",
            r##"<p>Text<a href="#_ftn1" name="_ftnref1"><sup>[1]</sup></a>.</p><div id="ftn1"><p class="MsoFootnoteText"><a href="#_ftnref1" name="_ftn1"><sup>[1]</sup></a> Note.</p></div>"##,
            "Text{Note.}.",
        ),
        (
            "paragraph in a notes container",
            r##"<p>Text<sup><a href="#n1">1</a></sup>.</p><div class="notes"><h3>Notes</h3><p id="n1">1. Note.</p></div>"##,
            "Text{Note.}.",
        ),
        (
            "leading link back",
            r##"<p>Text<a id="ref1" href="#fn1">1</a> more.</p><p id="fn1"><a href="#ref1">1</a> Note.</p>"##,
            "Text{Note.} more.",
        ),
        (
            "leading link back on the anchor that holds the id",
            r##"<p>Text<a id="ref1" href="#fn1">[1]</a> more.</p><p><a id="fn1" href="#ref1">[1]</a> Note.</p>"##,
            "Text{Note.} more.",
        ),
        (
            "empty anchor before the paragraph",
            r##"<p>Text<a id="ref1" href="#fn1">*</a> more.</p><a id="fn1"/><p><a href="#ref1">*</a> Note.</p>"##,
            "Text{Note.} more.",
        ),
        (
            "empty anchor at the end of the paragraph before",
            r##"<p>Text<sup id="ref1"><a href="#fn1">1</a></sup> more.<a id="fn1"></a></p><p><a href="#ref1">1</a> Note.</p>"##,
            "Text{Note.} more.",
        ),
        (
            "trailing return sign",
            r##"<p>Text<sup><a id="ref1" href="#fn1">1</a></sup>.</p><p><a id="fn1"></a>Note with <span class="it">style</span>. [<a href="#ref1">↩&#xFE0E;</a>]</p>"##,
            "Text{Note with _style_.}.",
        ),
        (
            "leading return sign and a trailing return word",
            r##"<p>Text<sup><a id="ref1" href="#fn1">1</a></sup>.</p><p id="fn1"><a href="#ref1">↑</a> 1. Note. <a href="#ref1">(Back to text)</a></p>"##,
            "Text{Note.}.",
        ),
        (
            "link back to the paragraph of the reference",
            r##"<p id="p5">Text<sup><a href="#fn1">1</a></sup>.</p><p id="fn1"><a href="#p5">1</a>. Note.</p>"##,
            "Text{Note.}.",
        ),
        (
            "bare number after a space, named by the link back",
            r##"<p>Some text <a id="ref1" href="#fn1">1</a> goes on.</p><p id="fn1"><a href="#ref1">1</a> Note.</p>"##,
            "Some text {Note.} goes on.",
        ),
        (
            "return link to the file alone",
            r##"<p>Text<sup><a epub:type="noteref" href="#n1">1</a></sup>.</p><p class="footnote" id="n1">Note. <a href="ch1.xhtml">↩</a></p>"##,
            "Text{Note.}.",
        ),
        (
            "place under a Notes heading, without a link back",
            r##"<p>Text<sup><a href="#n1">1</a></sup>.</p><h3>Notes</h3><p id="n1"><sup>1</sup>Note.</p>"##,
            "Text{Note.}.",
        ),
        (
            "place under a heading in another language written as a paragraph",
            r##"<p>Texto<sup><a href="#n1">1</a></sup>.</p><p class="b">NOTAS DE RODAPÉ</p><p id="n1">1. Nota.</p>"##,
            "Texto{Nota.}.",
        ),
        (
            "list item",
            r##"<p>Text<sup><a id="ref1" href="#fn1">1</a></sup>.</p><ol><li id="fn1"><p>Note.</p><p>More. <a href="#ref1">↩</a></p></li></ol>"##,
            "Text{Note.|More.}.",
        ),
    ] {
        assert_eq!(read_chapter(body), [expected], "{what}");
    }
}

/// The file names of real conversions say nothing about notes, so the links between the files
/// are the evidence, and a notes file whose notes all moved into the text is not printed.
#[test]
fn notes_in_a_file_with_any_name_move_into_the_text() {
    for (what, chapter, notes_file, notes) in [
        (
            "Calibre",
            r##"<p>Text<a id="filepos123"></a><a href="index_split_035.html#filepos999"><sup>1</sup></a> more.</p>"##,
            "index_split_035.html",
            r##"<p class="calibre7">NOTES</p><p class="calibre2" id="filepos999"><a href="index_split_004.html#filepos123">1</a>. Note.</p>"##,
        ),
        (
            "back matter with chapter headings",
            r##"<p>Text<a id="r1" href="backmatter.xhtml#e1">[1]</a> more.</p>"##,
            "backmatter.xhtml",
            r##"<h1>Endnotes</h1><h2>Chapter One</h2><p id="e1"><a href="index_split_004.html#r1">[1]</a> Note.</p>"##,
        ),
        (
            "no link back under a Notes heading",
            r##"<p>Text<sup><a href="part0045.html#n1">1</a></sup> more.</p>"##,
            "part0045.html",
            r##"<h1>Notes</h1><p id="n1">1. Note.</p>"##,
        ),
        (
            "note class",
            r##"<p>Text <a href="ch99.xhtml#n1">1</a> more.</p>"##,
            "ch99.xhtml",
            r##"<p class="endnote" id="n1">1. Note.</p>"##,
        ),
        (
            "explicit reference",
            r##"<p>Text<a class="noteref" href="appendix.xhtml#n1">one</a> more.</p>"##,
            "appendix.xhtml",
            r##"<div id="n1"><p>Note. <a href="index_split_004.html">↩</a> <a href="index_split_004.html#top">↩</a></p></div>"##,
        ),
    ] {
        let book = read_book(&[("index_split_004.html", chapter), (notes_file, notes)]);
        assert_eq!(book.len(), 2, "{what}: {book:?}");
        assert!(
            ["Text{Note.} more.", "Text {Note.} more."].contains(&book[1].as_str()),
            "{what}: {book:?}"
        );
    }
}

/// A file keeps what no reference took, and a second reference gets a copy of the note.
#[test]
fn a_notes_file_keeps_what_no_reference_took() {
    let book = read_book(&[
        (
            "a.xhtml",
            r##"<p>First<a id="r1" href="end.xhtml#e1">1</a>.</p>"##,
        ),
        (
            "b.xhtml",
            r##"<p>Second<sup><a href="end.xhtml#e1">1</a></sup>.</p>"##,
        ),
        (
            "end.xhtml",
            r##"<h1>Appendix</h1><p>Prose.</p><p id="e1"><a href="a.xhtml#r1">1</a> Note one.</p><p id="e2"><a href="a.xhtml#r2">2</a> Note two.</p>"##,
        ),
    ]);
    assert_eq!(
        book,
        [
            "# ",
            "First{Note one.}.",
            "# ",
            "Second{Note one.}.",
            "# ",
            "## Appendix",
            "Prose.",
            "2 Note two.",
        ]
    );
}

/// Asserts that no part of the book became a note.
fn assert_no_notes(what: &str, files: &[(&str, &str)]) {
    let book = read_book(files);
    assert!(
        !book.iter().any(|line| line.contains('{')),
        "{what}: {book:?}"
    );
}

#[test]
fn cross_references_and_contents_links_never_become_notes() {
    let chapter = r##"<h1 id="top">1</h1><p id="sec1">The beginning.</p><p>Prose.</p>"##;
    let long = format!("<p>{}</p>", "word ".repeat(40));
    for (what, link) in [
        (
            "prose link",
            r##"<p>We <a href="ch02.xhtml#sec1">see Chapter 2</a> now.</p>"##,
        ),
        (
            "raised prose link",
            r##"<p>See<sup><a href="ch02.xhtml#sec1">1</a></sup>.</p>"##,
        ),
        (
            "link to a heading",
            r##"<p>See<sup><a href="ch02.xhtml#top">1</a></sup>.</p>"##,
        ),
        (
            "contents number",
            r##"<p><a href="ch02.xhtml#sec1">1</a></p>"##,
        ),
        (
            "explicit reference without a note",
            r##"<p>See chapter<a class="link" href="ch02.xhtml#sec1">[1]</a>.</p>"##,
        ),
        (
            "missing target",
            r##"<p>See<sup><a href="ch02.xhtml#none">1</a></sup>.</p>"##,
        ),
    ] {
        assert_no_notes(what, &[("ch01.xhtml", link), ("ch02.xhtml", chapter)]);
    }

    // Contents pages and their chapters link each other the way notes do.
    for (what, contents, target) in [
        (
            "chapter number line",
            r##"<p>Chapter <a id="t1" href="ch02.xhtml#c1">1</a></p>"##,
            r##"<p id="c1"><a href="ch01.xhtml#t1">1</a> The Beginning</p>"##,
        ),
        (
            "row of chapter numbers",
            r##"<p id="sos">The Song of Solomon <a href="ch02.xhtml#c1">1</a> <a href="ch02.xhtml#c2">2</a></p>"##,
            r##"<p id="c1"><a href="ch01.xhtml#sos">1</a> The song of songs.</p>"##,
        ),
        (
            "heading with a link back",
            r##"<p>The Beginning<a id="t1" href="ch02.xhtml#c1">1</a></p>"##,
            r##"<h2 id="c1"><a href="ch01.xhtml#t1">1</a> The Beginning</h2>"##,
        ),
        (
            "heading in a linked wrapper",
            r##"<p>The Beginning<a id="t1" href="ch02.xhtml#c1">1</a></p>"##,
            r##"<div id="c1"><h2><a href="ch01.xhtml#t1">1</a></h2><p>The beginning.</p></div>"##,
        ),
        (
            "marker that differs from the link back",
            r##"<p>Verse<sup><a id="t1" href="ch02.xhtml#c1">3</a></sup></p>"##,
            r##"<p id="c1"><a href="ch01.xhtml#t1">1</a> The Beginning</p>"##,
        ),
        (
            "link back to a third file",
            r##"<p>Verse<sup><a id="t1" href="ch02.xhtml#c1">1</a></sup></p>"##,
            r##"<p id="c1"><a href="ch03.xhtml#t1">1</a> The Beginning</p>"##,
        ),
        (
            "chapter wrapper with a return link",
            r##"<p>The Beginning<a id="t1" href="ch02.xhtml#c1">1</a></p>"##,
            r##"<div id="c1"><p>First paragraph.</p><p>Second paragraph.</p><p><a href="ch01.xhtml#t1">Back</a></p></div>"##,
        ),
        (
            "image beside the text",
            r##"<p>Plate<sup><a id="t1" href="ch02.xhtml#c1">1</a></sup></p>"##,
            r##"<p id="c1"><a href="ch01.xhtml#t1">1</a> <img src="x.png" alt=""/> A plate.</p>"##,
        ),
    ] {
        assert_no_notes(what, &[("ch01.xhtml", contents), ("ch02.xhtml", target)]);
    }

    let unclosed = r##"<p>Text<sup><a id="r1" href="#fn1">1</a></sup>.</p><p id="fn1"><a href="#r1">1</a> The rest of the book."##;
    assert_no_notes("paragraph without its end tag", &[("ch1.xhtml", unclosed)]);
    let huge = format!(
        r##"<p>Text<sup><a id="r1" href="#fn1">1</a></sup>.</p><p id="fn1"><a href="#r1">1</a> {}</p>"##,
        "word ".repeat(4_000)
    );
    assert_no_notes("chapter-long paragraph", &[("ch1.xhtml", &huge)]);
    let before = format!(
        r##"<p id="fn1"><a href="#r1">1</a> An earlier paragraph.</p>{long}<p>Text<sup><a id="r1" href="#fn1">1</a></sup>.</p>"##
    );
    assert_no_notes("block before its reference", &[("ch1.xhtml", &before)]);
    assert_no_notes(
        "return link in prose",
        &[(
            "ch1.xhtml",
            r##"<p id="top">Text<sup><a href="#s1">1</a></sup>.</p><p>Between.</p><p id="s1">A section. <a href="#other">Back</a></p><p id="other">Other.</p>"##,
        )],
    );
}

/// The marker a note starts with says which reference it answers.
#[test]
fn a_reference_with_another_marker_does_not_take_the_note() {
    assert_eq!(
        read_chapter(
            r##"<p>Violet, <a href="#n3">312</a>; text<sup><a href="#n3">3</a></sup>.</p><p class="endnote" id="n3">3. Note.</p>"##
        ),
        ["Violet, 312; text{Note.}."]
    );
}

/// A note in the text run of its own reference, or a chain of links that point at each other,
/// settles without losing any text.
#[test]
fn links_that_cite_each_other_lose_no_text() {
    let lines = read_chapter(
        r##"<p id="a">Alpha<sup><a href="#b">1</a></sup></p><p id="b"><a href="#a">1</a> Beta<sup><a href="#c">2</a></sup></p><p id="c"><a href="#b">2</a> Gamma</p>"##,
    );
    let text = lines.join(" ");
    for word in ["Alpha", "Beta", "Gamma"] {
        assert_eq!(text.matches(word).count(), 1, "{lines:?}");
    }
}

/// Every id, link, and block of a document is read once, so a file of nothing but linked notes
/// and anchors takes time in step with its size.
#[test]
fn many_linked_notes_each_find_their_reference() {
    const NOTES: usize = 3_000;
    let mut text = String::new();
    let mut notes = String::new();
    for i in 1..=NOTES {
        text += &format!(r##"<p>Text<sup><a id="r{i}" href="end.xhtml#n{i}">{i}</a></sup>.</p>"##);
        notes += &format!(
            r##"<a id="x{i}"></a><p id="n{i}"><a href="a.xhtml#r{i}">{i}</a> Note {i}.</p>"##
        );
    }
    let book = read_book(&[("a.xhtml", &text), ("end.xhtml", &notes)]);
    assert_eq!(book.len(), NOTES + 1);
    for (i, line) in book[1..].iter().enumerate() {
        assert_eq!(*line, format!("Text{{Note {}.}}.", i + 1));
    }
}
