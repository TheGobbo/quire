//! Notes of books without EPUB 3 note markup: which blocks become footnotes, by their class,
//! their place, or the links between them and their reference, and which links never do.

use quire_core::diagnostics::WarningDetail;

use super::*;

/// Imports a book of the given spine files, each `(name, body)`.
fn import_book(files: &[(&str, &str)]) -> Work {
    import_book_with(files, &[])
}

/// Imports a book of the spine files `files` and of `others`, which the reading order leaves out.
///
/// A file named `nav.xhtml` is the navigation document.
fn import_book_with(files: &[(&str, &str)], others: &[(&str, &str)]) -> Work {
    let mut manifest = String::new();
    let mut spine = String::new();
    for (i, (name, _)) in files.iter().chain(others).enumerate() {
        let properties = match *name {
            "nav.xhtml" => r#" properties="nav""#,
            _ => "",
        };
        manifest += &format!(
            r#"<item id="f{i}" href="{name}" media-type="application/xhtml+xml"{properties}/>"#
        );
        if i < files.len() {
            spine += &format!(r#"<itemref idref="f{i}"/>"#);
        }
    }
    let opf = format!(
        r#"<?xml version="1.0"?><package version="2.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Linked</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="book.css" media-type="text/css"/>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    let docs: Vec<(String, String)> = files
        .iter()
        .chain(others)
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
    entries.push(("OEBPS/fig.png", MINIMAL_PNG_BYTES));
    EpubImporter
        .import(&build_epub(&entries))
        .expect("linked book")
}

/// Imports a book as `import_book` does and returns its `book_lines`, when no warning says that a
/// note was lost. What the import decided about notes is only reported (`note_decisions`).
fn read_book(files: &[(&str, &str)]) -> Vec<String> {
    let work = import_book(files);
    let lost = work
        .structured_import_warnings
        .iter()
        .find(|w| w.message.contains("note") && !w.is_informational());
    assert_eq!(lost, None);
    book_lines(&work)
}

/// How many notes were inferred, notes headings or sections were left out, and notes stayed for
/// what they hold, as the import reports each once for the book.
fn note_decisions(work: &Work) -> (usize, usize, usize) {
    let mut decisions = (0, 0, 0);
    for detail in work
        .structured_import_warnings
        .iter()
        .filter_map(|w| w.detail.as_ref())
    {
        let (slot, count) = match detail {
            WarningDetail::ImportNotesInferred { count } => (&mut decisions.0, count),
            WarningDetail::ImportEmptiedNotesRemoved { count } => (&mut decisions.1, count),
            WarningDetail::ImportRichNotesKept { count } => (&mut decisions.2, count),
            _ => continue,
        };
        assert_eq!(std::mem::replace(slot, *count), 0, "one report: {detail:?}");
    }
    decisions
}

/// Every section as a `# title` line followed by the `styled_text` of its blocks. Notes print as
/// `{text}` and images as `[image]`.
fn book_lines(work: &Work) -> Vec<String> {
    let mut out = Vec::new();
    for node in &work.tree {
        out.push(format!("# {}", node.title));
        for block in &node.blocks {
            match block {
                Block::Paragraph { content, .. } | Block::Preformatted { content, .. } => {
                    out.push(styled_text(content));
                }
                Block::Heading { content, .. } => out.push(format!("## {}", styled_text(content))),
                Block::List { items, .. } => {
                    out.extend(items.iter().map(|i| format!("- {}", styled_text(i))));
                }
                Block::SceneBreak => out.push("***".to_string()),
                Block::Image { .. } => out.push("[image]".to_string()),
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
            "Text{Note. ↩}.",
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
            r##"<p>Text<a class="noteref" id="r1" href="appendix.xhtml#n1">one</a> more.</p>"##,
            "appendix.xhtml",
            r##"<div id="n1"><p>Note. <a href="index_split_004.html#r1">↩</a></p></div>"##,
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
    ] {
        assert_no_notes(what, &[("ch01.xhtml", contents), ("ch02.xhtml", target)]);
    }
    // With a picture beside the text, the target stays a line of its own whatever the links say.
    let work = import_book(&[
        (
            "ch01.xhtml",
            r##"<p>Plate<sup><a id="t1" href="ch02.xhtml#c1">1</a></sup></p>"##,
        ),
        (
            "ch02.xhtml",
            r##"<p id="c1"><a href="ch01.xhtml#t1">1</a> <img src="fig.png" alt=""/> A plate.</p>"##,
        ),
    ]);
    assert_eq!(
        book_lines(&work),
        ["# ", "Plate^1^", "# ", "1 A plate.", "[image]"]
    );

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

/// Only a note that no markup names is reported as inferred.
#[test]
fn the_import_reports_the_notes_it_inferred() {
    let body = |notes: &str| {
        let refs = r##"<p>One<a id="r1" epub:type="noteref" href="#n1">1</a>, two<a id="r2" epub:type="noteref" href="#n2">2</a>, again<a epub:type="noteref" href="#n2">2</a>.</p>"##;
        import_book(&[("ch1.xhtml", &format!("{refs}{notes}"))])
    };
    for (what, notes, inferred) in [
        (
            "note markup, with an id inside it too",
            r##"<aside epub:type="footnote" id="n1">One.</aside><aside epub:type="footnote"><p id="n2">Two.</p></aside>"##,
            0,
        ),
        (
            "a class and a link back",
            r##"<p class="footnote" id="n1">One.</p><p id="n2">Two. <a href="#r2">↩</a></p>"##,
            2,
        ),
        (
            "one of each",
            r##"<aside epub:type="footnote" id="n1">One.</aside><p class="footnote" id="n2">Two.</p>"##,
            1,
        ),
    ] {
        let work = body(notes);
        assert_eq!(
            book_lines(&work)[1..],
            ["One{One.}, two{Two.}, again{Two.}."],
            "{what}"
        );
        assert_eq!(note_decisions(&work), (inferred, 0, 0), "{what}");
    }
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

/// A link back makes its block a note only when it leads to the text around the reference. The top
/// of the file, a chapter, or the file alone is where any paragraph can lead back to.
#[test]
fn a_link_back_proves_a_note_only_when_it_leads_to_the_reference() {
    let prose =
        |back: &str| format!(r##"<p id="s">Ordinary prose. <a href="{back}">Back</a></p>"##);
    let reference = r##"See <a id="r" href="b.xhtml#s">[1]</a>"##;
    for (what, chapter, back) in [
        ("an id no element has", reference.to_string(), "a.xhtml#top"),
        ("the file alone", reference.to_string(), "a.xhtml"),
        (
            "a chapter around the reference",
            format!(r##"<section id="top"><p>{reference}</p></section>"##),
            "a.xhtml#top",
        ),
        (
            "a box of paragraphs around the reference",
            format!(r##"<div id="top"><p>{reference}</p><p>More.</p></div>"##),
            "a.xhtml#top",
        ),
        (
            "a picture above the reference",
            format!(r##"<figure id="top"><img src="fig.png" alt=""/></figure><p>{reference}</p>"##),
            "a.xhtml#top",
        ),
        (
            "a picture on the line above the reference",
            format!(r##"<p><img id="top" src="fig.png" alt=""/><br/>{reference}</p>"##),
            "a.xhtml#top",
        ),
        (
            "a picture between an anchor and the reference",
            format!(r##"<a id="top"/><img src="fig.png" alt=""/><p>{reference}</p>"##),
            "a.xhtml#top",
        ),
        (
            "a drawing above the reference",
            format!(
                r##"<div id="top"><svg viewBox="0 0 9 9"><path d="M0 0h9"/></svg></div><p>{reference}</p>"##
            ),
            "a.xhtml#top",
        ),
        (
            "a rule above the reference",
            format!(r##"<div id="top"><hr/></div><p>{reference}</p>"##),
            "a.xhtml#top",
        ),
        (
            "a table above the reference",
            format!(
                r##"<table id="top"><tr><td><img src="fig.png" alt=""/></td></tr></table><p>{reference}</p>"##
            ),
            "a.xhtml#top",
        ),
        (
            "the heading above the reference",
            format!(r##"<h1 id="top">One</h1><p>{reference}</p>"##),
            "a.xhtml#top",
        ),
        (
            "another paragraph",
            format!(r##"<p>{reference}</p><p id="top">More.</p>"##),
            "a.xhtml#top",
        ),
        (
            "an explicit reference changes nothing",
            r##"See <a id="r" class="noteref" href="b.xhtml#s">[1]</a>"##.to_string(),
            "a.xhtml#top",
        ),
    ] {
        let work = import_book(&[("a.xhtml", &chapter), ("b.xhtml", &prose(back))]);
        let lines = book_lines(&work);
        assert!(
            lines.contains(&"Ordinary prose. Back".to_string()),
            "{what}: {lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.starts_with("See [1]")),
            "{what}: {lines:?}"
        );
        assert_eq!(note_decisions(&work), (0, 0, 0), "{what}");

        // The same links inside one file prove as little.
        let back = back.strip_prefix("a.xhtml").unwrap();
        let back = if back.is_empty() { "ch1.xhtml" } else { back };
        let chapter = chapter.replace("b.xhtml", "");
        let lines = read_chapter(&format!("{chapter}<p>Between.</p>{}", prose(back)));
        assert!(
            lines.contains(&"Ordinary prose. Back".to_string()),
            "{what}, one file: {lines:?}"
        );
    }
    // Something to see in the sentence ends the text that an id beside it names.
    let video = r#"<video src="v.mp4"></video>"#;
    for object in [
        r#"<img src="fig.png" alt=""/>"#,
        r#"<svg viewBox="0 0 9 9"><image href="fig.png"/></svg>"#,
        r#"<svg viewBox="0 0 9 9"><path d="M0 0h9"/></svg>"#,
        r#"<a href="big.png"><img src="fig.png" alt=""/></a>"#,
        r#"<span><img src="fig.png" alt=""/></span>"#,
        "<canvas></canvas>",
        "<input/>",
        video,
    ] {
        for named in [
            format!(r##"Intro<a id="top"></a>{object}"##),
            format!(r##"<span id="top">Intro</span>{object}"##),
            format!(r##"<span id="top">Intro{object}</span>"##),
            format!(r##"Intro<span id="top">{object}</span>"##),
        ] {
            let chapter = format!(r##"<p>{named}See <a href="#s">[1]</a></p>"##);
            let lines = read_chapter(&(chapter.clone() + &prose("#top")));
            assert_eq!(lines.last().unwrap(), "Ordinary prose. Back", "{chapter}");
            let chapter = chapter.replace("#s", "b.xhtml#s");
            assert_no_notes(
                &chapter,
                &[("a.xhtml", &chapter), ("b.xhtml", &prose("a.xhtml#top"))],
            );
        }
        // The paragraph around it still holds the reference, and so does the text after it.
        for chapter in [
            format!(r##"<p id="top">Intro{object}See <a href="#s">[1]</a></p>"##),
            format!(r##"<p>Intro{object}<a id="top"></a>See <a href="#s">[1]</a></p>"##),
            format!(r##"<p>Intro{object}<span id="top">See <a href="#s">[1]</a></span></p>"##),
        ] {
            let text = read_chapter(&(chapter.clone() + &prose("#top"))).join(" ");
            assert!(text.contains("See {Ordinary prose.}"), "{chapter}: {text}");
            let chapter = chapter.replace("#s", "b.xhtml#s");
            let text = read_book(&[("a.xhtml", &chapter), ("b.xhtml", &prose("a.xhtml#top"))]);
            assert!(text.concat().contains("See {Ordinary prose.}"), "{chapter}");
        }
    }
    // It does not break up the paragraph that it stands in.
    assert_eq!(
        read_chapter(
            r##"<p>Intro<a id="top"></a><img src="fig.png"/>See <a href="#s">[1]</a></p><p id="s">Ordinary prose. <a href="#top">Back</a></p>"##
        ),
        ["IntroSee [1]", "[image]", "Ordinary prose. Back"]
    );
    for (what, chapter, back) in [
        ("the reference", reference.to_string(), "a.xhtml#r"),
        (
            "an anchor before the reference",
            r##"<a id="p"/><p>See <a href="b.xhtml#s">[1]</a></p>"##.to_string(),
            "a.xhtml#p",
        ),
        (
            "the paragraph of the reference",
            r##"<p id="p">See <a href="b.xhtml#s">[1]</a></p>"##.to_string(),
            "a.xhtml#p",
        ),
        (
            "the heading of the reference",
            r##"<h2 id="h">See <a href="b.xhtml#s">[1]</a></h2><p>Text.</p>"##.to_string(),
            "a.xhtml#h",
        ),
    ] {
        let work = import_book(&[("a.xhtml", &chapter), ("b.xhtml", &prose(back))]);
        let lines = book_lines(&work);
        assert!(
            lines.iter().any(|l| l.contains("See {Ordinary prose.}")),
            "{what}: {lines:?}"
        );
        assert_eq!(note_decisions(&work), (1, 0, 0), "{what}");
    }
}

/// When blocks share an id, one of them is its note for the index, for other files, and for what
/// leaves the text: the marked or styled one, else the first. So every text prints once.
#[test]
fn an_id_that_several_blocks_carry_names_one_note() {
    let declared = r##"<aside id="x" epub:type="footnote">Declared note.</aside>"##;
    let styled = r##"<p class="endnote" id="x">1. Declared note.</p>"##;
    let unproven =
        r##"<p id="x">A paragraph. <a href="c.xhtml#elsewhere">Back</a></p>"##.to_string();
    for reference in [
        r##"<p>Text<a epub:type="noteref" href="b.xhtml#x">1</a>.</p>"##,
        r##"<p>Text<sup><a href="b.xhtml#x">1</a></sup>.</p>"##,
    ] {
        for note in [declared, styled] {
            for body in [
                format!("{unproven}{note}<p>Prose.</p>"),
                format!("{note}{unproven}<p>Prose.</p>"),
            ] {
                assert_eq!(
                    read_book(&[
                        ("a.xhtml", reference),
                        ("b.xhtml", &body),
                        ("c.xhtml", "<p>End.</p>")
                    ]),
                    [
                        "# ",
                        "Text{Declared note.}.",
                        "# ",
                        "A paragraph. Back",
                        "Prose.",
                        "# ",
                        "End.",
                    ],
                    "{body}"
                );
            }
        }
    }
    // Of two that a reference could prove, the first is the note and the other stays.
    assert_eq!(
        read_chapter(
            r##"<p>Text<sup><a id="r" href="#x">1</a></sup>.</p><p id="x"><a href="#r">1</a> First.</p><p id="x"><a href="#r">1</a> Second.</p>"##
        ),
        ["Text{First.}.", "1 Second."]
    );
}

/// Only a link that is marked as a link back, or that leads to a reference to its note, goes out
/// of the note. Brackets go only with a link that stood alone in them.
#[test]
fn a_note_loses_only_the_links_that_lead_back_to_it() {
    let start = r##"<p>Text<sup><a id="r" href="#n">1</a></sup>.</p>"##;
    let end = r##"<p id="glossary">Return: to go back.</p>"##;
    for (note, expected) in [
        (
            r##"The point of no <a href="#glossary">return</a>."##,
            "The point of no return.",
        ),
        (r##"See <a href="#glossary">↑</a>"##, "See ↑"),
        (
            r##"The point of no <a href="ch1.xhtml">return</a>."##,
            "The point of no return.",
        ),
        (
            r##"The point of no <a href="ch1.xhtml">return</a>. <a href="#r">↩</a>"##,
            "The point of no return.",
        ),
        (
            r##"Note. <a href="#glossary">↩</a> <a href="#r">↩</a>"##,
            "Note. ↩",
        ),
        (
            r##"See the end. <a href="#nowhere">Back</a>"##,
            "See the end. Back",
        ),
        (
            r##"The point of no <a href="#r">return</a>."##,
            "The point of no.",
        ),
        (
            r##"See <a class="footnote-back" href="#glossary">back</a>"##,
            "See",
        ),
        (r##"[] An array [<a href="#r">↩</a>]"##, "[] An array"),
        (r##"[<a href="#r">↩</a>] A call: f()"##, "A call: f()"),
        (r##"() A pair. <a href="#r">↩</a> []"##, "() A pair. []"),
        (r##"A call: f(). <a href="#r">↩</a>"##, "A call: f()."),
        (r##"Text ( <a href="#r">Back</a> )."##, "Text."),
        (
            r##"[<a epub:type="backlink" href="#r">↩</a>] 1. Text."##,
            "Text.",
        ),
        (
            r##"<a epub:type="backlink" href="#r">1</a>. 1. e4 opens."##,
            "1. e4 opens.",
        ),
        (
            r##"Text [<a epub:type="backlink" href="#r">↩</a>]<br/>More."##,
            "Text|More.",
        ),
        (r##"Text <a href="#r">↩</a> goes on."##, "Text ↩ goes on."),
    ] {
        for block in [
            format!(r##"<aside epub:type="footnote" id="n">{note}</aside>"##),
            format!(r##"<p class="footnote" id="n">{note}</p>"##),
        ] {
            assert_eq!(
                read_chapter(&format!("{start}{block}{end}")),
                [
                    format!("Text{{{expected}}}.").as_str(),
                    "Return: to go back."
                ],
                "{block}"
            );
        }
    }
}

/// A link into another file goes out of a note once a reference there turns out to be where it
/// leads, and otherwise its words stay.
#[test]
fn a_link_back_into_another_file_waits_for_the_reference_it_names() {
    let chapter = r##"<p id="p">Text<sup><a id="r" href="b.xhtml#n">1</a></sup>.</p><p id="glossary">Return: to go back.</p>"##;
    for (note, expected) in [
        (
            r##"The point of no <a href="a.xhtml#glossary">return</a>."##,
            "The point of no return.",
        ),
        (
            r##"The point of no <a href="c.xhtml#glossary">return</a>. <a href="a.xhtml#r">Back</a>"##,
            "The point of no return.",
        ),
        (r##"Note. <a href="a.xhtml#p">Back</a>"##, "Note."),
        (r##"Note. <a href="a.xhtml">↩</a>"##, "Note. ↩"),
        (
            r##"The point of no <a href="a.xhtml">return</a>. <a href="a.xhtml#r">↩</a>"##,
            "The point of no return.",
        ),
        // A verified link says nothing about the one beside it.
        (
            r##"Note. <a href="a.xhtml#r">↩</a> <a href="c.xhtml#r">↩2</a>"##,
            "Note. ↩2",
        ),
        (
            r##"Note. <a href="a.xhtml#glossary">↩</a> <a href="a.xhtml#r">↩</a>"##,
            "Note. ↩",
        ),
        (
            r##"<a href="a.xhtml#r">1</a> Corinthians."##,
            "Corinthians.",
        ),
        (
            r##"<a href="a.xhtml#glossary">1</a> Corinthians."##,
            "1 Corinthians.",
        ),
    ] {
        let notes = format!(r##"<aside epub:type="footnote" id="n">{note}</aside>"##);
        let lines = read_book(&[("a.xhtml", chapter), ("b.xhtml", &notes)]);
        assert_eq!(lines[1], format!("Text{{{expected}}}."), "{note}");
        assert_eq!(lines.len(), 3, "{note}: {lines:?}");
    }
}

/// A footnote cannot hold a picture, so a note with one stays where it is, whatever proves it a
/// note, and its reference stays text.
#[test]
fn a_note_with_a_picture_stays_in_the_text() {
    let picture = r##"A<img src="fig.png" alt=""/>B"##;
    for note in [
        format!(r##"<aside id="n1" epub:type="footnote">{picture}</aside>"##),
        format!(r##"<p id="n1" class="footnote">{picture}</p>"##),
        format!(r##"<p id="n1"><a href="#r1">1</a> {picture}</p>"##),
        format!(
            r##"<section epub:type="footnotes"><ol><li id="n1">{picture}</li></ol></section>"##
        ),
    ] {
        for reference in [
            r##"<p>Text<a id="r1" epub:type="noteref" href="#n1">1</a>.</p>"##,
            r##"<p>Text<sup><a id="r1" href="#n1">1</a></sup>.</p>"##,
        ] {
            let one_file = import_book(&[("ch1.xhtml", &format!("{reference}{note}"))]);
            let two_files = import_book(&[
                ("a.xhtml", &reference.replace("#n1", "b.xhtml#n1")),
                ("b.xhtml", &note.replace("#r1", "a.xhtml#r1")),
            ]);
            for work in [one_file, two_files] {
                let lines = book_lines(&work);
                let text = lines.join(" ");
                assert!(!text.contains('{'), "{note}: {lines:?}");
                assert!(text.contains("Text") && text.contains('1'), "{lines:?}");
                assert!(text.contains("AB"), "{note}: {lines:?}");
                assert_eq!(text.matches("[image]").count(), 1, "{note}: {lines:?}");
                assert_eq!(note_decisions(&work), (0, 0, 1), "{note}");
            }
        }
    }
    // The arrow that a marked link back is drawn with is not a picture of the note.
    assert_eq!(
        read_chapter(
            r##"<p>Text<a id="r1" epub:type="noteref" href="#n1">1</a>.</p><aside id="n1" epub:type="footnote">Note. <a epub:type="backlink" href="#r1"><img src="fig.png" alt="back"/></a></aside>"##
        ),
        ["Text{Note.}."]
    );
}

/// A footnote is one run of text, so a note that its markup declares stays where it is when it holds
/// a table, a heading, or preformatted text, and keeps every line of it.
#[test]
fn a_declared_note_keeps_its_blocks_in_the_text() {
    let reference = r##"<p>Text<a epub:type="noteref" href="#n">1</a>.</p>"##;
    for (content, expected) in [
        ("<pre>code\n  indent</pre>", "code|  indent"),
        (
            "<table><tr><td>One</td><td>Two</td></tr></table>",
            "One | Two",
        ),
        ("<h4>Title</h4><p>Words.</p>", "## Title\nWords."),
    ] {
        let note = format!(r##"<aside id="n" epub:type="footnote">{content}</aside>"##);
        let one_file = import_book(&[("ch1.xhtml", &format!("{reference}{note}"))]);
        let two_files = import_book(&[
            ("a.xhtml", &reference.replace("#n", "b.xhtml#n")),
            ("b.xhtml", &note),
        ]);
        for work in [one_file, two_files] {
            let lines = book_lines(&work).join("\n");
            assert!(lines.contains("Text1."), "{content}: {lines}");
            assert!(lines.ends_with(expected), "{content}: {lines}");
            assert_eq!(note_decisions(&work), (0, 0, 1), "{content}");
        }
    }
}

/// A file outside the reading order prints only what references take from it. A note that cannot
/// move into the text for what it holds prints after the book, once, with all of its content, and
/// so do the notes that it names in turn.
#[test]
fn a_rich_note_outside_the_reading_order_prints_after_the_book() {
    const REF: &str = r##"<p>Text<a epub:type="noteref" href="notes.xhtml#n">1</a>.</p>"##;
    const PLAIN_REF: &str = r##"<p>Text<sup><a href="notes.xhtml#n">1</a></sup>.</p>"##;
    const NOTE: &str =
        r##"<aside id="n" epub:type="footnote">Keep me<img src="fig.png" alt=""/></aside>"##;
    for (what, chapters, others, expected, kept) in [
        (
            "a picture",
            vec![REF],
            vec![("notes.xhtml", NOTE.to_string())],
            vec!["# ", "Text1.", "# ", "Keep me", "[image]"],
            1,
        ),
        (
            "the text around it is not in the book",
            vec![PLAIN_REF],
            vec![(
                "notes.xhtml",
                format!(
                    r##"<h1>Notes</h1><section epub:type="footnotes"><h2>One</h2>Stray.<p>Before.</p>{NOTE}<aside id="m" epub:type="footnote">Unused.</aside></section><p>After.</p>"##
                ),
            )],
            vec!["# ", "Text^1^.", "# ", "Keep me", "[image]"],
            1,
        ),
        (
            "two chapters name it",
            vec![REF, PLAIN_REF],
            vec![("notes.xhtml", NOTE.to_string())],
            vec!["# ", "Text1.", "# ", "Text^1^.", "# ", "Keep me", "[image]"],
            1,
        ),
        (
            "preformatted text",
            vec![REF],
            vec![(
                "notes.xhtml",
                r##"<aside id="n" epub:type="footnote"><pre>code
  indent</pre></aside>"##
                    .to_string(),
            )],
            vec!["# ", "Text1.", "# ", "code|  indent"],
            1,
        ),
        (
            "a table under a note class",
            vec![PLAIN_REF],
            vec![(
                "notes.xhtml",
                r##"<div class="footnote" id="n"><p>Keep me</p><table><tr><td>A</td><td>B</td></tr></table></div>"##
                    .to_string(),
            )],
            vec!["# ", "Text^1^.", "# ", "Keep me", "A | B"],
            1,
        ),
        (
            "a picture in a note that its link back proves",
            vec![r##"<p>Text<sup><a id="r" href="notes.xhtml#n">1</a></sup>.</p>"##],
            vec![(
                "notes.xhtml",
                r##"<p id="n"><a href="c0.xhtml#r">1</a> Keep me<img src="fig.png" alt=""/></p>"##
                    .to_string(),
            )],
            vec!["# ", "Text^1^.", "# ", "1 Keep me", "[image]"],
            1,
        ),
        (
            "a picture in a note that its heading proves",
            vec![PLAIN_REF],
            vec![(
                "notes.xhtml",
                r##"<h2>Notes</h2><p id="n">1. Keep me<img src="fig.png" alt=""/></p><p id="m">2. Unused.</p>"##
                    .to_string(),
            )],
            vec!["# ", "Text^1^.", "# ", "1. Keep me", "[image]"],
            1,
        ),
        (
            "a link that proves nothing",
            vec![r##"<p>Text<sup><a id="r" href="notes.xhtml#n">1</a></sup>.</p>"##],
            vec![(
                "notes.xhtml",
                r##"<p id="n"><a href="c0.xhtml#top">1</a> A plate<img src="fig.png" alt=""/></p>"##
                    .to_string(),
            )],
            vec!["# ", "Text^1^."],
            0,
        ),
        (
            "it names a plain note, and a rich one before it in its file",
            vec![REF],
            vec![(
                "notes.xhtml",
                format!(
                    r##"<aside id="r" epub:type="footnote">Second<img src="fig.png" alt=""/></aside><aside id="p" epub:type="footnote">Plain.</aside>{}"##,
                    NOTE.replace(
                        "Keep me",
                        r##"Keep me<a epub:type="noteref" href="#p">2</a><a epub:type="noteref" href="#r">3</a>"##
                    )
                ),
            )],
            vec![
                "# ", "Text1.", "# ", "Second", "[image]", "Keep me{Plain.}3", "[image]",
            ],
            2,
        ),
        (
            "it names a rich note of another file",
            vec![REF],
            vec![
                (
                    "notes.xhtml",
                    NOTE.replace(
                        "Keep me",
                        r##"Keep me<a epub:type="noteref" href="more.xhtml#n">2</a>"##,
                    ),
                ),
                ("more.xhtml", NOTE.replace("Keep me", "More")),
            ],
            vec![
                "# ", "Text1.", "# ", "Keep me2", "[image]", "# ", "More", "[image]",
            ],
            2,
        ),
        (
            "a prose link names no note",
            vec![r##"<p>See the <a href="notes.xhtml#n">list of notes</a>.</p>"##],
            vec![("notes.xhtml", NOTE.to_string())],
            vec!["# ", "See the list of notes."],
            0,
        ),
    ] {
        let names: Vec<String> = (0..chapters.len()).map(|i| format!("c{i}.xhtml")).collect();
        let chapters: Vec<(&str, &str)> =
            names.iter().map(String::as_str).zip(chapters).collect();
        let others: Vec<(&str, &str)> = others.iter().map(|(n, b)| (*n, b.as_str())).collect();
        let work = import_book_with(&chapters, &others);
        assert_eq!(book_lines(&work), expected, "{what}");
        assert_eq!(note_decisions(&work), (0, 0, kept), "{what}");
    }

    // The item of a list keeps the number that its reference shows.
    let list = r##"<ol epub:type="footnotes"><li id="a">One.</li><li id="n">Two<img src="fig.png" alt=""/></li><li id="b">Three.</li></ol>"##;
    let work = import_book_with(&[("a.xhtml", REF)], &[("notes.xhtml", list)]);
    let lists: Vec<_> = work
        .tree
        .iter()
        .flat_map(|node| &node.blocks)
        .filter(|b| matches!(b, Block::List { .. }))
        .collect();
    let two = Block::ordered_list(vec![vec![Inline::Text("Two".into())]], Some(2), None);
    assert_eq!(lists, [&two]);
}

/// A note with a picture inside another one prints with it, once, whichever of the two the book names
/// and whichever the links in them name after that.
#[test]
fn notes_inside_each_other_print_once_after_the_book() {
    let picture = r#"<img src="fig.png" alt=""/>"#;
    let nested = |outer: &str, inner: &str| {
        format!(
            r##"<aside id="o" epub:type="footnote"><p>Outer{outer}.</p>{picture}<aside id="i" epub:type="footnote"><p>Inner{inner}.</p>{picture}</aside><p>End.</p></aside>"##
        )
    };
    let cite = |id: &str| format!(r##"<a epub:type="noteref" href="#{id}">*</a>"##);
    let whole = ["Outer.", "[image]", "Inner.", "[image]", "End."];
    for (what, named, notes, expected, kept) in [
        ("the outer one", "o", nested("", ""), &whole[..], 1),
        ("the inner one", "i", nested("", ""), &whole[2..4], 1),
        (
            "the inner one, which names the outer",
            "i",
            nested("", &cite("o")),
            &whole,
            2,
        ),
        (
            "the outer one, which names the inner",
            "o",
            nested(&cite("i"), ""),
            &whole,
            2,
        ),
        (
            "each names the other",
            "i",
            nested(&cite("i"), &cite("o")),
            &whole,
            2,
        ),
        (
            "a third one names both",
            "t",
            format!(
                r##"<aside id="t" epub:type="footnote">Third{}{}.{picture}</aside>{}"##,
                cite("i"),
                cite("o"),
                nested("", "")
            ),
            &[
                "Third.", "[image]", "Outer.", "[image]", "Inner.", "[image]", "End.",
            ],
            3,
        ),
    ] {
        let chapter =
            format!(r##"<p>Text<a epub:type="noteref" href="notes.xhtml#{named}">1</a>.</p>"##);
        let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
        let lines: Vec<String> = book_lines(&work)[3..]
            .iter()
            .map(|line| line.replace('*', ""))
            .collect();
        assert_eq!(lines, expected, "{what}");
        assert_eq!(note_decisions(&work), (0, 0, kept), "{what}");
    }

    // Links between files reach them the same way, also back into a file named before.
    let first = nested("", r##"<a epub:type="noteref" href="more.xhtml#m">*</a>"##);
    let second = format!(
        r##"<aside id="m" epub:type="footnote">More<a epub:type="noteref" href="notes.xhtml#o">*</a>.{picture}</aside>"##
    );
    let work = import_book_with(
        &[(
            "a.xhtml",
            r##"<p>Text<a epub:type="noteref" href="notes.xhtml#i">1</a>.</p>"##,
        )],
        &[("notes.xhtml", &first), ("more.xhtml", &second)],
    );
    assert_eq!(
        book_lines(&work)[2..],
        [
            "# ", "Outer.", "[image]", "Inner*.", "[image]", "End.", "# ", "More*.", "[image]"
        ]
    );
    assert_eq!(note_decisions(&work), (0, 0, 3));
}

/// A link that names a note before anything proves it one brings the note once a later link does.
#[test]
fn a_note_after_the_book_waits_for_the_link_that_proves_it() {
    let picture = r#"<img src="fig.png" alt=""/>"#;
    let chapter = r##"<p>Text<a epub:type="noteref" href="n1.xhtml#a">1</a>.</p>"##;
    // The first link to `c` has no way back. The second has one, but another marker than the note.
    let first = format!(
        r##"<aside id="a" epub:type="footnote">First <sup><a href="n2.xhtml#c">3</a></sup> <a epub:type="noteref" href="n3.xhtml#b">4</a>{picture}</aside>"##
    );
    let third = format!(
        r##"<aside id="b" epub:type="footnote">Second word<sup><a id="r" href="n2.xhtml#c">9</a></sup>{picture}</aside>"##
    );
    let proven = format!(r##"<p id="c">3. Proven. <a href="n3.xhtml#r">Back</a>{picture}</p>"##);
    let work = import_book_with(
        &[("a.xhtml", chapter)],
        &[
            ("n1.xhtml", &first),
            ("n2.xhtml", &proven),
            ("n3.xhtml", &third),
        ],
    );
    assert_eq!(
        book_lines(&work)[2..],
        [
            "# ",
            "First ^3^ 4",
            "[image]",
            "# ",
            "Second word^9^",
            "[image]",
            "# ",
            "3. Proven. Back",
            "[image]",
        ]
    );
}

/// A long chain of such notes in one file, or back and forth between two, prints each note once, in
/// the order of its file.
#[test]
fn a_long_chain_of_notes_prints_each_once_after_the_book() {
    const NOTES: usize = 400;
    let note = |i: usize, file: &str| {
        format!(
            r##"<aside id="n{i}" epub:type="footnote">Note {i}<a epub:type="noteref" href="{file}#n{}">*</a><img src="fig.png" alt=""/></aside>"##,
            i + 1
        )
    };
    let chapter = r##"<p>Text<a epub:type="noteref" href="n1.xhtml#n1">1</a>.</p>"##;
    let one: String = (1..=NOTES).rev().map(|i| note(i, "")).collect();
    let [mut odd, mut even] = [String::new(), String::new()];
    for i in 1..=NOTES {
        if i % 2 == 1 {
            odd += &note(i, "n2.xhtml");
        } else {
            even += &note(i, "n1.xhtml");
        }
    }
    let line = |i: usize| [format!("Note {i}*"), "[image]".to_string()];
    for (others, order) in [
        (
            vec![("n1.xhtml", one.as_str())],
            vec![(1..=NOTES).rev().collect::<Vec<_>>()],
        ),
        (
            vec![("n1.xhtml", odd.as_str()), ("n2.xhtml", even.as_str())],
            vec![
                (1..=NOTES).step_by(2).collect(),
                (2..=NOTES).step_by(2).collect(),
            ],
        ),
    ] {
        let work = import_book_with(&[("a.xhtml", chapter)], &others);
        let expected: Vec<String> = order
            .into_iter()
            .flat_map(|notes| {
                std::iter::once("# ".to_string()).chain(notes.into_iter().flat_map(line))
            })
            .collect();
        assert_eq!(book_lines(&work)[2..], expected);
        assert_eq!(note_decisions(&work), (0, 0, NOTES));
    }
}

/// The text of a note that moved into the book can name a note with a picture too. That one prints
/// after the book when its file is not in the reading order, and counts wherever it is.
#[test]
fn a_note_that_only_a_moved_note_names_still_prints() {
    let rich = r##"<aside id="r" epub:type="footnote">Rich<img src="fig.png" alt=""/></aside>"##;
    let moved = |to: &str| {
        format!(
            r##"<aside id="p" epub:type="footnote">Plain, see <a epub:type="noteref" href="{to}#r">2</a>.</aside>"##
        )
    };
    let chapter = |to: &str| format!(r##"<p>Text<a epub:type="noteref" href="{to}#p">1</a>.</p>"##);
    const TEXT: [&str; 2] = ["# ", "Text{Plain, see 2.}."];
    const RICH: [&str; 2] = ["Rich", "[image]"];
    for (what, files, others, has_section) in [
        (
            "both in a file outside the reading order",
            vec![("a.xhtml", chapter("n.xhtml"))],
            vec![("n.xhtml", moved("") + rich)],
            true,
        ),
        (
            "each in such a file",
            vec![("a.xhtml", chapter("n.xhtml"))],
            vec![("n.xhtml", moved("m.xhtml")), ("m.xhtml", rich.to_string())],
            true,
        ),
        (
            "the first one in the chapter",
            vec![("a.xhtml", chapter("") + &moved("n.xhtml"))],
            vec![("n.xhtml", rich.to_string())],
            true,
        ),
        (
            "both in the chapter",
            vec![("a.xhtml", chapter("") + &moved("") + rich)],
            vec![],
            false,
        ),
        (
            "both in the notes file of the book",
            vec![
                ("a.xhtml", chapter("n.xhtml")),
                ("n.xhtml", moved("") + rich),
            ],
            vec![],
            true,
        ),
    ] {
        let files: Vec<(&str, &str)> = files.iter().map(|(n, b)| (*n, &**b)).collect();
        let others: Vec<(&str, &str)> = others.iter().map(|(n, b)| (*n, &**b)).collect();
        let work = import_book_with(&files, &others);
        let section = if has_section { &["# "][..] } else { &[] };
        assert_eq!(
            book_lines(&work),
            [&TEXT[..], section, &RICH].concat(),
            "{what}"
        );
        assert_eq!(note_decisions(&work), (0, 0, 1), "{what}");
    }
}

/// A link that prints as text in a ruby, or as the way back of a note, names a note as any other
/// does, whether the note around it stays inside another one or moves into the text.
#[test]
fn a_link_that_a_note_prints_without_reading_it_still_brings_its_note() {
    let rich = r##"<aside epub:type="footnote" id="r"><pre>Rich</pre></aside>"##;
    let aside =
        |id: &str, text: &str| format!(r##"<aside epub:type="footnote" id="{id}">{text}</aside>"##);
    let cite =
        |id: &str| format!(r##"<p>Text<a epub:type="noteref" href="notes.xhtml#{id}">1</a>.</p>"##);
    for (what, link) in [
        (
            "a ruby base",
            r##"<ruby><a epub:type="noteref" href="#r">2</a><rt>two</rt></ruby>"##,
        ),
        (
            "a ruby annotation, raised",
            r##"<ruby>two<rt><sup><b><a href="#r">x</a></b></sup></rt></ruby>"##,
        ),
    ] {
        for (links, notes_of_r) in [
            (link.to_string(), ""),
            (link.replace("#r", "more.xhtml#r"), rich),
        ] {
            let child = aside("p", &format!("See {links}."));
            let here = if notes_of_r.is_empty() { rich } else { "" };
            let notes = format!(
                r##"{}{here}"##,
                aside("outer", &format!("<pre>Outer</pre>{child}"))
            );
            let others = [("notes.xhtml", notes.as_str()), ("more.xhtml", notes_of_r)];

            // The note around the ruby stays in the one that the book names.
            let work = import_book_with(&[("a.xhtml", &cite("outer"))], &others);
            let text = book_lines(&work).join("\n");
            assert_eq!(text.matches("Outer").count(), 1, "{what}: {text}");
            assert_eq!(text.matches("See ").count(), 1, "{what}: {text}");
            assert_eq!(text.matches("Rich").count(), 1, "{what}: {text}");
            assert_eq!(note_decisions(&work), (0, 0, 2), "{what}");

            // It moves into the text.
            let work = import_book_with(&[("a.xhtml", &cite("p"))], &others);
            let text = book_lines(&work).join("\n");
            assert!(text.contains("Text{See "), "{what}: {text}");
            assert!(!text.contains("Outer"), "{what}: {text}");
            assert_eq!(text.matches("Rich").count(), 1, "{what}: {text}");
            assert_eq!(note_decisions(&work), (0, 0, 1), "{what}");
        }
    }

    for (what, child, target) in [
        (
            "a link back by its markup",
            aside("p", r##"Child. <a epub:type="backlink" href="#r">2</a>"##),
            rich.to_string(),
        ),
        (
            "a link back to a reference with another marker",
            r##"<p class="footnote" id="p">1. Child. <sup><a href="#r">↩</a></sup></p>"##.to_string(),
            r##"<p class="footnote" id="r"><img src="fig.png"/>Rich <a href="#p">[2]</a> words.</p>"##
                .to_string(),
        ),
    ] {
        let notes = aside("outer", &format!("<pre>Outer</pre>{child}")) + &target;
        let work = import_book_with(&[("a.xhtml", &cite("outer"))], &[("notes.xhtml", &notes)]);
        let text = book_lines(&work).join("\n");
        assert_eq!(text.matches("Child.").count(), 1, "{what}: {text}");
        assert_eq!(text.matches("Rich").count(), 1, "{what}: {text}");
    }
}

/// Whatever a link in a note is, a link back or not, it reads as any other where the note stays in
/// place, so the note it names after the book prints too, once. A link that shows nothing, or that
/// stands around the note rather than in it, names none.
#[test]
fn every_link_in_a_note_that_stays_in_place_brings_its_note() {
    let target = r##"<aside epub:type="footnote" id="r"><pre>Target</pre></aside>"##;
    let cite = r##"<p>Text<a epub:type="noteref" href="notes.xhtml#o">1</a>.</p>"##;
    for (what, child, brings) in [
        (
            "a link back that a reference may answer",
            r##"<p class="footnote" id="p">Child <sup><a href="FILE#r">↩</a></sup></p>"##,
            true,
        ),
        (
            "a link back by its markup",
            r##"<p class="footnote" id="p">Child <a epub:type="backlink" href="FILE#r">2</a></p>"##,
            true,
        ),
        (
            "a link in a link back",
            r##"<p class="footnote" id="p">Child <a epub:type="backlink" href="#p">back <sup><a epub:type="noteref" href="FILE#r">2</a></sup></a></p>"##,
            true,
        ),
        (
            "a word that is a marker in the raised text around the note",
            r##"<sup><p class="footnote" id="p">Child <a href="FILE#r">b</a></p></sup>"##,
            true,
        ),
        (
            "a link without anything in it",
            r##"<p class="footnote" id="p">Child <a epub:type="noteref" href="FILE#r"/></p>"##,
            false,
        ),
    ] {
        for file in ["more-notes.xhtml", ""] {
            let outer = format!(
                r##"<aside epub:type="footnote" id="o"><pre>Outer</pre>{}</aside>"##,
                child.replace("FILE", file)
            );
            let (notes, more) = match file {
                "" => (outer + target, String::new()),
                _ => (outer, target.to_string()),
            };
            let others = [("notes.xhtml", notes.as_str()), ("more-notes.xhtml", &more)];
            let work = import_book_with(&[("a.xhtml", cite)], &others);
            let text = book_lines(&work).join(" ");
            for (word, times) in [("Outer", 1), ("Child", 1), ("Target", usize::from(brings))] {
                assert_eq!(text.matches(word).count(), times, "{what}, {file}: {text}");
            }
        }
    }

    for around in ["#r", "more-notes.xhtml#r"] {
        let notes = format!(
            r##"<div><a epub:type="noteref" href="{around}"><aside epub:type="footnote" id="o"><pre>Outer</pre></aside></a></div>{target}"##
        );
        let others = [
            ("notes.xhtml", notes.as_str()),
            ("more-notes.xhtml", target),
        ];
        let work = import_book_with(&[("a.xhtml", cite)], &others);
        let text = book_lines(&work).join(" ");
        assert_eq!(text.matches("Outer").count(), 1, "{around}: {text}");
        assert!(!text.contains("Target"), "{around}: {text}");
    }
}

/// A link around a note is no part of it: the note keeps what it holds, and it is not the label of
/// that link, so it stays in the book whatever the link cites.
#[test]
fn a_link_around_a_note_hides_nothing_in_it() {
    let cite = r##"<p>Text<a epub:type="noteref" href="notes.xhtml#o">1</a>.</p>"##;
    let target = r##"<aside epub:type="footnote" id="r">Target.</aside>"##;
    let link = |open: &str| format!(r##"<a {open} href="#r">"##);
    for link in [
        link(r##"epub:type="noteref""##),
        link(r##"epub:type="backlink""##),
        link(""),
    ] {
        for (open, close) in [
            (r##"<aside epub:type="footnote" id="o">"##, "</aside>"),
            (
                r##"<aside epub:type="footnote"><p id="o">"##,
                "</p></aside>",
            ),
            (r##"<div class="footnote" id="o">"##, "</div>"),
            (r##"<ol class="notes"><li id="o">"##, "</li></ol>"),
        ] {
            for (held, lines) in [
                (r##"<img src="fig.png"/>"##, ["Outer.", "[image]"]),
                ("<pre>Lines</pre>", ["Outer.", "Lines"]),
                (
                    "<table><tr><td>A</td><td>B</td></tr></table>",
                    ["Outer.", "A | B"],
                ),
            ] {
                // A paragraph holds no block, and an item takes one into its own text.
                if (open.contains("<p") || open.contains("<li")) && !held.starts_with("<img") {
                    continue;
                }
                let note = format!("{open}Outer.{held}{close}");
                let read = |work: &Work| -> Vec<String> {
                    let lines = book_lines(work);
                    lines
                        .iter()
                        .map(|line| line.trim_start_matches("- ").to_string())
                        .collect()
                };
                for wrapped in [
                    format!("{link}{note}</a>{target}"),
                    format!("{link}<span>{note}</span></a>{target}"),
                ] {
                    let work = import_book_with(&[("a.xhtml", cite)], &[("notes.xhtml", &wrapped)]);
                    assert_eq!(read(&work)[3..], lines, "{wrapped}");
                    // In the reading order it prints also when nothing cites it.
                    for chapter in [cite, "<p>Text.</p>"] {
                        let work = import_book(&[("a.xhtml", chapter), ("notes.xhtml", &wrapped)]);
                        let printed = read(&work);
                        for line in lines {
                            let times = printed.iter().filter(|l| *l == line).count();
                            assert_eq!(times, 1, "{wrapped}: {printed:?}");
                        }
                    }
                }
            }
        }
    }
}

/// An id names the block that spells it the same, whether that is a note or not, and only an id that
/// no block has is read as the escaped form of another. So a link brings the same note when the
/// import looks for the notes to print as when it prints them.
#[test]
fn an_id_whose_block_is_no_note_is_never_read_as_another() {
    let target = r##"<aside epub:type="footnote" id="n1"><pre>Target</pre></aside>"##;
    let cite = r##"<p>Text<a epub:type="noteref" href="notes.xhtml#o">1</a>.</p>"##;
    for (what, literal, brings) in [
        (
            "only a link back",
            r##"<aside epub:type="footnote" id="n%31"><a epub:type="backlink" href="#o">↩</a></aside>"##,
            false,
        ),
        (
            "a link back that a reference may answer",
            r##"<aside epub:type="footnote" id="n%31"><a href="notes.xhtml#o">↩</a></aside>"##,
            false,
        ),
        ("no block", "", true),
    ] {
        for file in ["", "more-notes.xhtml"] {
            for link in [
                r##"<a epub:type="noteref" href="FILE#n%31">1</a>"##,
                r##"x<sup><a href="FILE#n%31">1</a></sup>"##,
            ] {
                let outer = format!(
                    r##"<aside epub:type="footnote" id="o"><pre>Outer</pre>{}</aside>"##,
                    link.replace("FILE", file)
                );
                let rest = format!("{literal}{target}");
                let (notes, more) = match file {
                    "" => (outer + &rest, String::new()),
                    _ => (outer, rest.replace("href=\"#o", "href=\"notes.xhtml#o")),
                };
                let others = [("notes.xhtml", notes.as_str()), ("more-notes.xhtml", &more)];
                let work = import_book_with(&[("a.xhtml", cite)], &others);
                let text = book_lines(&work).join(" ");
                for (word, times) in [("Outer", 1), ("Target", usize::from(brings))] {
                    assert_eq!(
                        text.matches(word).count(),
                        times,
                        "{what}, {file}, {link}: {text}"
                    );
                }
                // The text of a chapter cites by the same rule.
                let direct = link.replace("FILE", "notes.xhtml");
                let work = import_book_with(
                    &[("a.xhtml", &format!("<p>Text{direct}.</p>"))],
                    &[("notes.xhtml", &rest)],
                );
                let text = book_lines(&work).join(" ");
                assert_eq!(text.contains("Target"), brings, "{what}, {link}: {text}");
            }
        }
    }
}

/// A ruby holds no note, so a note that it cites stands right after the pair that cites it. The word
/// that the annotation is for stays, also when it is the text of the link, and so does the
/// annotation. A marker beside that word goes for its note, as it does in the text around a ruby.
#[test]
fn a_note_cited_in_a_ruby_stands_after_it() {
    let ruby = |base: &str, annotation: &str| Inline::Ruby {
        base: base.into(),
        annotation: annotation.into(),
    };
    let text = |text: &str| Inline::Text(text.into());
    let note = |words: &str| Inline::Footnote(vec![text(words)]);
    let one = || ruby("一", "いち");
    let cases = [
        (
            r##"<ruby><a epub:type="noteref" href="#t">一</a><rt>いち</rt></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby><rb><a epub:type="noteref" href="#t">一</a></rb><rp>(</rp><rt>いち</rt><rp>)</rp></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby>一<rt><a epub:type="noteref" href="#t">いち</a></rt></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<span class="ruby"><span class="rb"><a epub:type="noteref" href="#t">一</a></span><span class="rt">いち</span></span>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby><a href="#t">1</a><rt>いち</rt></ruby>"##,
            vec![ruby("1", "いち"), note("First.")],
        ),
        (
            r##"<ruby>一<sup><a href="#t">1</a></sup><rt>いち</rt></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby><a href="#t">[1]</a>一<rt>いち</rt></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby>一<rt>いち</rt><a href="#t">[1]</a></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby>一<rt>いち<a href="#t">[1]</a></rt></ruby>"##,
            vec![one(), note("First.")],
        ),
        (
            r##"<ruby>一<rt><a href="#t">[1]</a></rt></ruby>"##,
            vec![text("一"), note("First.")],
        ),
        (
            r##"<ruby><a epub:type="noteref" href="#t">一</a><rt>いち</rt><a epub:type="noteref" href="#u">二</a><rt>に</rt></ruby>"##,
            vec![one(), note("First."), ruby("二", "に"), note("Second.")],
        ),
        (
            r##"<ruby><a epub:type="noteref" href="#t">一</a><a href="#u">[2]</a><rt>いち</rt></ruby>"##,
            vec![one(), note("First."), note("Second.")],
        ),
    ];
    let notes = r##"<aside epub:type="footnote" id="t">First.</aside><aside epub:type="footnote" id="u">Second.</aside>"##;
    // What follows the word "See".
    fn after_see(inlines: &[Inline]) -> Option<Vec<Inline>> {
        let (Inline::Text(see), rest) = inlines.split_first()? else {
            return None;
        };
        let word = see.strip_prefix("See ")?;
        let word = (!word.is_empty()).then(|| Inline::Text(word.into()));
        Some(word.into_iter().chain(rest.iter().cloned()).collect())
    }
    for (body, expected) in cases {
        for (open, close) in [
            ("<p>See ", "</p>"),
            (r##"<p class="footnote" id="p">See "##, "</p>"),
            ("<ul><li>See ", "</li></ul>"),
            ("<table><tr><td>See ", "</td></tr></table>"),
        ] {
            let chapter = format!("{open}{body}{close}");
            let elsewhere = chapter.replace(r##"href="#"##, r##"href="n.xhtml#"##);
            for work in [
                import_book(&[("a.xhtml", &format!("{chapter}{notes}"))]),
                import_book(&[("a.xhtml", &elsewhere), ("n.xhtml", notes)]),
                import_book_with(&[("a.xhtml", &elsewhere)], &[("n.xhtml", notes)]),
            ] {
                let found = match &work.tree[0].blocks[0] {
                    Block::Paragraph { content, .. } => after_see(content),
                    Block::List { items, .. } => after_see(&items[0]),
                    Block::Table { rows, .. } => after_see(&rows[0][0]),
                    other => panic!("{chapter}: {other:?}"),
                };
                assert_eq!(found.as_ref(), Some(&expected), "{chapter}");
            }
        }
    }

    // A note that stays where it is takes nothing out of the ruby that cites it.
    let rich = r##"<aside epub:type="footnote" id="t"><pre>First.</pre></aside>"##;
    for label in ["一", "1"] {
        let chapter = format!(
            r##"<p>See <ruby><a epub:type="noteref" href="#t">{label}</a><rt>いち</rt></ruby></p>{rich}"##
        );
        let work = import_book(&[("a.xhtml", &chapter)]);
        let Block::Paragraph { content, .. } = &work.tree[0].blocks[0] else {
            panic!("{work:?}");
        };
        assert_eq!(after_see(content), Some(vec![ruby(label, "いち")]));
    }

    // A reference that its own `</a>` never closed ends with the pair that cites. What follows is
    // text, whichever end tag closes the link, and an annotation there has its base.
    for (after, expected) in [
        ("二<b>三</b>", vec![text("二三")]),
        ("二<rt>に</rt>三", vec![ruby("二", "に"), text("三")]),
        ("<rb>二</rb><rt>に</rt>", vec![ruby("二", "に")]),
        ("1984", vec![text("1984")]),
    ] {
        let link = format!(r##"<a epub:type="noteref" href="#t">一<rt>いち</rt>{after}"##);
        for body in [
            format!("<ruby>{link}</ruby>"),
            format!("<ruby>{link}"),
            format!("<ruby><span>{link}</span></ruby>"),
            format!("<ruby><b>{link}</b></ruby>"),
            format!(
                "<ruby>{}</ruby>",
                link.replace("一<rt>いち</rt>", "<i>一<rt>いち</rt></i>")
            ),
            format!(r##"<span class="ruby">{link}</span>"##),
        ] {
            let expected: Vec<Inline> = [one(), note("First.")]
                .into_iter()
                .chain(expected.clone())
                .collect();
            let blocks = import_chapter_blocks(&format!("<p>See {body}</p>{notes}"));
            let Block::Paragraph { content, .. } = &blocks[0] else {
                panic!("{body}: {blocks:?}");
            };
            assert_eq!(after_see(content), Some(expected), "{body}");
        }
    }

    // In a file cut off inside the reference, the text after its label is no part of it.
    for (body, expected) in [
        (
            r##"一<a epub:type="noteref" href="#t">1 <b>二</b> 三"##,
            vec![text("一1 二 三"), note("First.")],
        ),
        (
            r##"<a epub:type="noteref" href="#t">一<rt>いち</rt>二<b>三</b>"##,
            vec![one(), note("First."), text("二三")],
        ),
    ] {
        let blocks = import_document_blocks(&format!(
            r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><aside epub:type="footnote" id="t">First.</aside><p>See <ruby>{body}"##
        ));
        let [Block::Paragraph { content, .. }] = blocks.as_slice() else {
            panic!("{body}: {blocks:?}");
        };
        assert_eq!(after_see(content), Some(expected), "{body}");
    }
}

/// A reference to a note that the book printed in place before it stays text without a word to the
/// user, as nothing is missing. One that leads to no note is reported.
#[test]
fn a_reference_to_a_note_already_in_the_book_is_no_loss() {
    let lost = |work: &Work| {
        let warnings = work.structured_import_warnings.iter();
        warnings
            .filter(|w| w.message.contains("unresolved"))
            .count()
    };
    let cite =
        |id: &str| format!(r##"<p>Text<a epub:type="noteref" href="notes.xhtml#{id}">1</a>.</p>"##);
    for (what, child) in [
        ("its class", r##"<p class="footnote" id="p">Child.</p>"##),
        (
            "its links",
            r##"<p id="p">Child. <a href="b.xhtml#back">↩</a></p>"##,
        ),
    ] {
        // The spine passed the file of the note.
        let later = cite("p").replace("<a ", r##"<a id="back" "##);
        let work = import_book(&[("notes.xhtml", child), ("b.xhtml", &later)]);
        let text = book_lines(&work).join(" ");
        assert_eq!(text.matches("Child.").count(), 1, "{what}: {text}");
        assert!(
            text.contains("Text^1^.") || text.contains("Text1."),
            "{what}: {text}"
        );
        assert_eq!(
            lost(&work),
            0,
            "{what}: {:?}",
            work.structured_import_warnings
        );
    }

    // The note around it printed after the book.
    let first = r##"<aside epub:type="footnote" id="one"><pre>One</pre><p class="footnote" id="p">Child.</p></aside>"##;
    let second = r##"<aside epub:type="footnote" id="two"><pre>Two</pre><p>See<a epub:type="noteref" href="notes.xhtml#p">1</a>.</p></aside>"##;
    let chapter = cite("one") + &cite("two").replace("notes.xhtml", "more.xhtml");
    let work = import_book_with(
        &[("c.xhtml", &chapter)],
        &[("notes.xhtml", first), ("more.xhtml", second)],
    );
    let text = book_lines(&work).join(" ");
    assert_eq!(text.matches("Child.").count(), 1, "{text}");
    assert_eq!(lost(&work), 0, "{text}");

    for target in [
        "<p>Prose.</p>",
        r##"<p id="p">Prose.</p>"##,
        r##"<aside epub:type="footnote" id="p"></aside><p>Prose.</p>"##,
    ] {
        for files in [
            [("notes.xhtml", target), ("b.xhtml", &cite("p"))],
            [("b.xhtml", &cite("p")), ("notes.xhtml", target)],
        ] {
            assert_eq!(lost(&import_book(&files)), 1, "{files:?}");
        }
    }

    // A note in a contents list that the import leaves out is not in the book, whatever else of its
    // file is.
    for (what, held) in [("text", ""), ("a picture", r##"<img src="fig.png"/>"##)] {
        let nav = format!(
            r##"<nav epub:type="toc"><ol><li class="footnote" id="p">Child.{held}</li></ol></nav><p class="footnote" id="q">Printed.{held}</p>"##
        );
        for (id, is_lost) in [("p", true), ("q", false)] {
            let chapter = cite(id).replace("notes.xhtml", "nav.xhtml");
            let work = import_book(&[("nav.xhtml", &nav), ("b.xhtml", &chapter)]);
            let text = book_lines(&work).join(" ");
            assert_eq!(lost(&work), usize::from(is_lost), "{what}, #{id}: {text}");
            assert!(!text.contains("Child."), "{what}, #{id}: {text}");
            assert_eq!(text.matches("Printed.").count(), 1, "{what}, #{id}: {text}");
        }
    }
}

/// A note that only its class or its links prove prints once: in the note around it, which prints
/// after the book, or in the text that names it, whichever file comes first.
#[test]
fn a_note_in_a_note_after_the_book_prints_in_one_place() {
    let cite = |path: &str| format!(r##"<a epub:type="noteref" href="{path}">1</a>"##);
    let around = |id: &str, text: &str| {
        format!(r##"<aside epub:type="footnote" id="{id}"><pre>{id}</pre>{text}</aside>"##)
    };
    for (what, child, reference) in [
        (
            "a class",
            r##"<p class="footnote" id="p">Child.</p>"##,
            cite("CHILD#p"),
        ),
        (
            "the links between them",
            r##"<p id="p"><a href="OTHER#back">1</a> Child.</p>"##,
            r##"<sup><a id="back" href="CHILD#p">1</a></sup>"##.to_string(),
        ),
    ] {
        for (first, second) in [("a.xhtml", "b.xhtml"), ("b.xhtml", "a.xhtml")] {
            // `first` is the file of the child.
            let with_child = around("one", &child.replace("OTHER", second));
            let with_link = around(
                "two",
                &format!("<p>See{}.</p>", reference.replace("CHILD", first)),
            );
            let chapter = format!(
                "<p>Text{} and{}.</p>",
                cite(&format!("{first}#one")),
                cite(&format!("{second}#two"))
            );
            let work = import_book_with(
                &[("c.xhtml", &chapter)],
                &[(first, &with_child), (second, &with_link)],
            );
            let text = book_lines(&work).join(" ");
            assert_eq!(text.matches("Child.").count(), 1, "{what}, {first}: {text}");
            for id in ["one", "two"] {
                assert_eq!(text.matches(id).count(), 1, "{what}, {first}: {text}");
            }
        }
    }

    // A reference in the part of the file that does not print takes the note out of the one around
    // it. The note prints after that one, and not again where a later file names it.
    let first = around("one", r##"<p class="footnote" id="p">Child.</p>"##)
        + r##"<p>Unprinted<a epub:type="noteref" href="#p">1</a>.</p>"##;
    let second = around("two", &format!("<p>See{}.</p>", cite("a.xhtml#p")));
    let chapter = format!("<p>Text{}{}.</p>", cite("a.xhtml#one"), cite("b.xhtml#two"));
    let work = import_book_with(
        &[("c.xhtml", &chapter)],
        &[("a.xhtml", &first), ("b.xhtml", &second)],
    );
    let text = book_lines(&work).join(" ");
    assert_eq!(text.matches("Child.").count(), 1, "{text}");
    assert!(!text.contains("Unprinted"), "{text}");
}

/// Whatever notes stand in each other and wherever their links lead, the ones that print after the
/// book are those the book reaches through the links in the ones that print, each once. A link back
/// is one of those links in a note that stays where it is, in a ruby or in raised text as anywhere
/// else, and may go out of one that moves. A note inside them that only its class proves prints
/// there or where a link names it, never in both.
#[test]
fn random_notes_inside_each_other_print_once_when_the_book_reaches_them() {
    use std::collections::BTreeSet;

    /// A link names this note. One that `is_loose` cites it for sure only where its text prints in
    /// place: it is a link back, or a marker only in raised text.
    #[derive(Clone, Copy)]
    struct Named {
        note: usize,
        is_loose: bool,
    }

    const BOOKS: u64 = 3_000;
    const FILES: usize = 3;
    let mut printed_notes = 0;
    for seed in 1..=BOOKS {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut pick = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        // Each note, its file, the note around it, and what its links name. A note stands after the
        // one around it. Every fourth is text alone, which moves into the book and holds no other.
        // Half of those are notes by their class alone.
        let is_rich = |i: usize| i % 4 != 3;
        let is_inferred = |i: usize| i % 8 == 7;
        let count = 2 + pick(12);
        // Some stand in raised text, which the notes and the links in them do too.
        let own_raised: Vec<bool> = (0..count).map(|_| pick(5) == 0).collect();
        let mut around: Vec<Option<usize>> = Vec::new();
        let mut file: Vec<usize> = Vec::new();
        for i in 0..count {
            let outer = (i > 0 && pick(2) == 0)
                .then(|| pick(i))
                .filter(|&outer| is_rich(outer));
            file.push(outer.map_or_else(|| pick(FILES), |outer| file[outer]));
            around.push(outer);
        }
        let is_raised =
            |i: usize| std::iter::successors(Some(i), |&i| around[i]).any(|i| own_raised[i]);
        let mut cites = vec![Vec::new(); count];
        let mut link = |from: Option<usize>, cites: &mut Vec<Named>| {
            let to = pick(count);
            let path = match from.map(|from| file[from]) {
                Some(from) if from == file[to] => String::new(),
                _ => format!("notes{}.xhtml", file[to]),
            };
            let kind = pick(7);
            if kind != 6 || from.is_some_and(is_raised) {
                cites.push(Named {
                    note: to,
                    is_loose: kind > 2,
                });
            }
            let link = match kind {
                0 => format!(r##"x<a epub:type="noteref" href="{path}#i{to}">any</a>"##),
                1 => format!(r##"x<sup><a href="{path}#i{to}">{to}</a></sup>"##),
                2 => format!(r##"x <a href="{path}#i{to}">[{to}]</a>"##),
                3 => format!(r##"x <sup><a href="{path}#i{to}">↩</a></sup>"##),
                4 => format!(r##"x <a epub:type="backlink" href="{path}#i{to}">{to}</a>"##),
                5 => {
                    format!(r##"x <a epub:type="backlink" href="{path}#i{to}"><b>[{to}]</b></a>"##)
                }
                _ => format!(r##"x <a href="{path}#i{to}">see there</a>"##),
            };
            // A ruby holds some of them.
            match pick(4) {
                0 => format!("<ruby>{link}<rt>r</rt></ruby>"),
                1 => format!("<ruby>r<rt>{link}</rt></ruby>"),
                _ => link,
            }
        };
        let texts: Vec<String> = (0..count)
            .map(|i| {
                let links: String = (0..1 + i % 3)
                    .map(|_| link(Some(i), &mut cites[i]))
                    .collect();
                [
                    "<p>«#»@</p><img src=\"fig.png\"/>",
                    "<pre>«#»</pre><p>@</p>",
                    "<table><tr><td>«#»</td><td>@</td></tr></table>",
                    "<p>«#»@</p>",
                ][i % 4]
                    .replace('#', &i.to_string())
                    .replace('@', &links)
            })
            .collect();
        let mut from_book = Vec::new();
        let mut chapter = format!("<p>{}</p>", link(None, &mut from_book));
        // The text of a note of its own that moved cites notes too.
        let mut from_moved = Vec::new();
        if seed % 2 == 0 {
            chapter += &format!(
                r##"<p>x<a epub:type="noteref" href="#own">1</a></p><aside epub:type="footnote" id="own">Own {}</aside>"##,
                link(None, &mut from_moved)
            );
        }
        fn write(i: usize, around: &[Option<usize>], raised: &[bool], texts: &[String]) -> String {
            let note = if i % 8 == 7 {
                let start = format!(r##"<p class="footnote" id="i{i}">"##);
                texts[i].replacen("<p>", &start, 1)
            } else {
                let inner: String = (0..around.len())
                    .filter(|&n| around[n] == Some(i))
                    .map(|n| write(n, around, raised, texts))
                    .collect();
                format!(
                    r##"<aside epub:type="footnote" id="i{i}">{}{inner}<p>End.</p></aside>"##,
                    texts[i]
                )
            };
            if raised[i] {
                format!("<sup>{note}</sup>")
            } else {
                note
            }
        }
        let docs: Vec<(String, String)> = (0..FILES)
            .map(|f| {
                let top = (0..count).filter(|&i| file[i] == f && around[i].is_none());
                let body = top
                    .map(|i| write(i, &around, &own_raised, &texts))
                    .collect();
                (format!("notes{f}.xhtml"), body)
            })
            .collect();
        let others: Vec<(&str, &str)> = docs.iter().map(|(n, b)| (&**n, &**b)).collect();
        let work = import_book_with(&[("a.xhtml", &chapter)], &others);

        // The notes in the book, and those that a link there names. A link in the text of a note
        // that moved brings only a note that stays. One inside a printed note stays there when no
        // link names it. Another may move or stay, so the links in it bring as much as from a note
        // that moved at least, and at most what they bring from the text.
        let mut named: BTreeSet<usize> = cites.iter().flatten().map(|link| link.note).collect();
        named.extend(from_book.iter().chain(&from_moved).map(|link| link.note));
        let reach = |is_most: bool| {
            let from_moved_text = |link: &&Named| is_rich(link.note) && (is_most || !link.is_loose);
            let mut cited: BTreeSet<usize> = from_book.iter().map(|link| link.note).collect();
            cited.extend(from_moved.iter().filter(from_moved_text).map(|l| l.note));
            let mut reached = BTreeSet::new();
            let mut open: Vec<(usize, bool)> = cited.iter().map(|&i| (i, is_rich(i))).collect();
            while let Some((i, brings_all)) = open.pop() {
                if !reached.insert((i, brings_all)) {
                    continue;
                }
                // A link back in a note that can move takes no other such note of its own file.
                let is_sure = |link: &&Named| {
                    let to = link.note;
                    !link.is_loose || is_rich(i) || is_rich(to) || file[i] != file[to]
                };
                let brought = cites[i]
                    .iter()
                    .filter(|l| (brings_all && (is_most || is_sure(l))) || from_moved_text(l))
                    .map(|link| link.note);
                cited.extend(brought.clone());
                open.extend(brought.map(|i| (i, is_rich(i))));
                let inner = (0..count).filter(|&n| around[n] == Some(i));
                open.extend(inner.map(|n| (n, is_rich(n) || is_most || !named.contains(&n))));
            }
            let reached: BTreeSet<usize> = reached.into_iter().map(|(i, _)| i).collect();
            (reached, cited.into_iter().filter(|&i| is_rich(i)).count())
        };
        let (reached, cited) = reach(false);
        let (may_be_reached, may_be_cited) = reach(true);
        let printed: String = work.tree[1..]
            .iter()
            .flat_map(|node| &node.blocks)
            .map(Block::plain_text)
            .collect();
        let book = book_lines(&work).concat();
        let places = Printed::read(&work);
        for i in 0..count {
            let word = format!("«{i}»");
            let context = || format!("note {i} of book {seed}: {chapter} {docs:#?}");
            if reached.contains(&i) {
                assert!(book.contains(&word), "lost {}", context());
            }
            if is_rich(i) {
                let times = printed.matches(&word).count();
                assert!(times <= 1, "repeated {}", context());
                assert!(
                    times == 0 || may_be_reached.contains(&i),
                    "extra {}",
                    context()
                );
            } else if is_inferred(i) {
                let word = i.to_string();
                let in_text = places.in_text.get(&word).copied().unwrap_or(0);
                let is_in_notes = places.in_notes.contains_key(&word);
                assert!(
                    in_text <= usize::from(!is_in_notes),
                    "repeated {}",
                    context()
                );
            }
        }
        let kept = note_decisions(&work).2;
        assert!(
            (cited..=may_be_cited).contains(&kept),
            "book {seed}: {kept}"
        );
        printed_notes += reached.len();
    }
    assert!(printed_notes > 4_000, "{printed_notes} notes printed");
}

/// The notes from a file outside the reading order are part of the book, whatever that file calls
/// itself, and Quire puts no word of its own language over them.
#[test]
fn notes_after_the_book_take_no_title_and_stay_in_the_default_volume() {
    for lang in ["en", "fr", "ja"] {
        for title in ["Contents", "Notes", "Copyright", "Cover", "aux", ""] {
            let opf = format!(
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Livre</dc:title><dc:language>{lang}</dc:language></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/><item id="n" href="aux.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#
            );
            let page = |title: &str, body: &str| {
                format!(
                    r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>{title}</title></head><body>{body}</body></html>"#
                )
            };
            let chapter = page(
                "Un",
                r##"<h1>Un</h1><p>Texte<a epub:type="noteref" href="aux.xhtml#n">1</a>.</p>"##,
            );
            let notes = page(
                title,
                r##"<h1>Contents</h1><aside id="n" epub:type="footnote"><pre>let x;</pre></aside>"##,
            );
            let work = EpubImporter
                .import(&build_epub(&[
                    ("OEBPS/content.opf", opf.as_bytes()),
                    ("OEBPS/a.xhtml", chapter.as_bytes()),
                    ("OEBPS/aux.xhtml", notes.as_bytes()),
                ]))
                .expect("a note outside the reading order");
            let node = work.tree.last().unwrap();
            assert_eq!(work.tree.len(), 2, "{lang} {title}");
            assert_eq!(node.title, "", "{lang} {title}");
            assert_eq!(node.blocks[0].plain_text(), "let x;", "{lang} {title}");
            assert!(
                work.default_book_node_ids().contains(&node.id),
                "{lang} {title}"
            );
        }
    }
}

/// A picture can be all that a note shows. The document says that it is a note, by its markup, its
/// class, or its place, and any id on what it shows names it. It still counts, and a file outside
/// the reading order still prints it, only when a reference names it.
#[test]
fn a_note_that_only_shows_a_picture_needs_no_text() {
    const IMG: &str = r#"<img src="fig.png" alt=""/>"#;
    for note in [
        format!(r##"<p class="footnote" id="n">{IMG}</p>"##),
        format!(
            r##"<p class="footnote">{}</p>"##,
            IMG.replace("<img", r#"<img id="n""#)
        ),
        format!(r##"<p class="footnote"><a id="n"></a>{IMG}</p>"##),
        format!(r##"<a id="n"/><p class="footnote">{IMG}</p>"##),
        format!(r##"<p class="footnote" id="n">1. {IMG}</p>"##),
        format!(r##"<p class="footnote" id="n">{IMG} <a href="#r">↩</a></p>"##),
        format!(r##"<div class="footnote" id="n"><p>{IMG}</p><p>{IMG}</p></div>"##),
        format!(r##"<aside epub:type="footnote" id="n">{IMG}</aside>"##),
        format!(r##"<aside epub:type="footnote"><p id="n">{IMG}</p></aside>"##),
        format!(r##"<aside epub:type="footnote"><div><p id="n">{IMG}</p></div></aside>"##),
        format!(r##"<aside epub:type="footnote"><p>Words.</p><p id="n">{IMG}</p></aside>"##),
        format!(
            r##"<aside epub:type="footnote"><p>Words. {}</p></aside>"##,
            IMG.replace("<img", r#"<img id="n""#)
        ),
        format!(
            r##"<aside epub:type="footnote"><table id="n"><tr><td>{IMG}</td></tr></table></aside>"##
        ),
        format!(r##"<section epub:type="footnotes"><ol><li id="n">{IMG}</li></ol></section>"##),
        format!(
            r##"<section epub:type="footnotes"><ol><li><p id="n">{IMG}</p></li></ol></section>"##
        ),
        format!(r##"<div class="notes"><p id="n">{IMG}</p></div>"##),
    ] {
        let pictures = note.matches("<img").count();
        for reference in [
            r##"<p>Text<a id="r" epub:type="noteref" href="#n">1</a>.</p>"##,
            r##"<p>Text<sup><a id="r" href="#n">1</a></sup>.</p>"##,
        ] {
            let elsewhere = reference.replace("#n", "b.xhtml#n");
            let note_elsewhere = note.replace("#r", "a.xhtml#r");
            for (what, work) in [
                (
                    "one file",
                    import_book(&[("ch1.xhtml", &format!("{reference}{note}"))]),
                ),
                (
                    "two files",
                    import_book(&[("a.xhtml", &elsewhere), ("b.xhtml", &note_elsewhere)]),
                ),
                (
                    "outside the reading order",
                    import_book_with(&[("a.xhtml", &elsewhere)], &[("b.xhtml", &note_elsewhere)]),
                ),
            ] {
                let lines = book_lines(&work);
                assert_eq!(
                    lines.iter().filter(|l| *l == "[image]").count(),
                    pictures,
                    "{what}: {note}: {lines:?}"
                );
                assert!(!lines.concat().contains('{'), "{what}: {note}: {lines:?}");
                assert_eq!(note_decisions(&work), (0, 0, 1), "{what}: {note}");
            }
        }
        let prose = r##"<p>See <a href="b.xhtml#n">the plate</a>.</p>"##;
        let work = import_book_with(&[("a.xhtml", prose)], &[("b.xhtml", &note)]);
        assert_eq!(book_lines(&work), ["# ", "See the plate."], "{note}");
        assert_eq!(note_decisions(&work), (0, 0, 0), "{note}");
    }
    // Without any of that, a picture with an id is no note.
    let work = import_book_with(
        &[(
            "a.xhtml",
            r##"<p>Text<sup><a href="b.xhtml#n">1</a></sup>.</p>"##,
        )],
        &[("b.xhtml", &format!(r##"<p id="n">{IMG}</p>"##))],
    );
    assert_eq!(book_lines(&work), ["# ", "Text^1^."]);
}

/// A block without anything to see is no note, whatever its markup says, and leaves the links to it
/// as text. An empty heading or `<pre>` keeps no note from moving either.
#[test]
fn an_empty_block_is_no_note_and_keeps_none_in_the_text() {
    for content in [
        "",
        "<pre></pre>",
        "<pre> \n </pre>",
        "<table></table>",
        "<table><tr><td></td></tr></table>",
        "<h3></h3>",
        "<figure></figure>",
        "<div><pre></pre><h3></h3></div>",
    ] {
        for note in [
            format!(r##"<aside epub:type="footnote" id="n">{content}</aside>"##),
            format!(r##"<aside epub:type="footnote"><div id="n">{content}</div></aside>"##),
            format!(r##"<div class="footnote" id="n">{content}</div>"##),
            format!(
                r##"<section epub:type="footnotes"><ol><li id="n">{content}</li></ol></section>"##
            ),
        ] {
            assert_eq!(
                read_chapter(&format!("<p>Body</p>{note}")),
                ["Body"],
                "{note}"
            );
            for reference in [
                r##"<p>Body<a epub:type="noteref" href="#n">1</a></p>"##,
                r##"<p>Body <a href="#n">[1]</a></p>"##,
            ] {
                let elsewhere = reference.replace("#n", "b.xhtml#n");
                for work in [
                    import_book(&[("ch1.xhtml", &format!("{reference}{note}"))]),
                    import_book(&[("a.xhtml", &elsewhere), ("b.xhtml", &note)]),
                    import_book_with(&[("a.xhtml", &elsewhere)], &[("b.xhtml", &note)]),
                ] {
                    let text = book_lines(&work).concat().replace("# ", "");
                    assert_eq!(text.replace(['[', ']', ' '], ""), "Body1", "{note}");
                    assert_eq!(note_decisions(&work), (0, 0, 0), "{note}");
                }
            }
        }
    }
    for empty in ["<pre></pre>", "<h3> </h3>", "<figure></figure>"] {
        let reference = r##"<p>Body<sup><a href="#n">1</a></sup>.</p>"##;
        for note in [
            format!(r##"<aside epub:type="footnote" id="n">{empty}<p>Note.</p></aside>"##),
            format!(r##"<div class="footnote" id="n"><p>Note.</p>{empty}</div>"##),
        ] {
            assert_eq!(
                read_chapter(&format!("{reference}{note}")),
                ["Body{Note.}."],
                "{note}"
            );
        }
    }
}

/// A block that its markup or its class makes a note is one note with the picture and the text in
/// it, also in a notes container, where every block with an id could be one of its own. The ids in
/// it name the whole note. Only a block inside it that says that it is a note stays one.
#[test]
fn a_marked_note_takes_in_the_blocks_that_only_their_place_makes_notes() {
    let endnotes = |note: &str| format!(r##"<section epub:type="endnotes">{note}</section>"##);
    let cite = |id: &str| format!(r##"<p>Body<sup><a href="notes.xhtml#{id}">1</a></sup>.</p>"##);
    const WHOLE: &str = r##"<p id="plate"><img src="fig.png"/></p><p>Explanation.</p>"##;
    for (what, note) in [
        (
            "its class",
            format!(r##"<div class="footnote" id="n">{WHOLE}</div>"##),
        ),
        (
            "its markup",
            format!(r##"<aside epub:type="footnote" id="n">{WHOLE}</aside>"##),
        ),
        ("its list", format!(r##"<ol><li id="n">{WHOLE}</li></ol>"##)),
        (
            "its place, around a picture",
            format!(r##"<div id="n">{WHOLE}</div>"##),
        ),
        (
            "its class, with an id on the text too",
            format!(
                r##"<div class="footnote" id="n">{}</div>"##,
                WHOLE.replace("<p>", r##"<p id="text">"##)
            ),
        ),
    ] {
        let has_text_id = note.contains(r##"id="text""##);
        for id in ["n", "plate", "text"] {
            if id == "text" && !has_text_id {
                continue;
            }
            let work = import_book_with(
                &[("a.xhtml", &cite(id))],
                &[("notes.xhtml", &endnotes(&note))],
            );
            assert_eq!(
                book_lines(&work).join("\n").replace("- ", ""),
                "# \nBody^1^.\n# \n[image]\nExplanation.",
                "{what}, #{id}"
            );
            assert_eq!(note_decisions(&work), (0, 0, 1), "{what}, #{id}");
        }
        // In the reading order it stays where it is, once.
        let work = import_book(&[("a.xhtml", &cite("n")), ("notes.xhtml", &endnotes(&note))]);
        assert_eq!(
            book_lines(&work).join("\n").replace("- ", ""),
            "# \nBody^1^.\n# \n[image]\nExplanation.",
            "{what}"
        );
    }

    // Under a "Notes" heading too, where a paragraph that starts with its marker could be a note.
    for (open, close) in [
        (r##"<div class="footnote" id="n">"##, "</div>"),
        (r##"<aside epub:type="footnote" id="n">"##, "</aside>"),
    ] {
        for id in ["n", "text"] {
            let notes = format!(
                r##"<h2>Notes</h2>{open}<p><img src="fig.png"/></p><p id="text">1. Explanation.</p>{close}"##
            );
            let work = import_book_with(&[("a.xhtml", &cite(id))], &[("notes.xhtml", &notes)]);
            assert_eq!(
                book_lines(&work)[1..],
                ["Body^1^.", "# ", "[image]", "1. Explanation."],
                "{open}, #{id}"
            );
        }
    }

    // A note inside it that its own markup or class names is one for its references, and the note
    // around it one for its own.
    for inner in [
        r##"<aside epub:type="footnote" id="m">Inner.</aside>"##,
        r##"<p class="footnote" id="m">Inner.</p>"##,
    ] {
        for outer in [
            r##"<div class="footnote" id="n">"##,
            r##"<aside epub:type="footnote" id="n">"##,
        ] {
            let end = if outer.starts_with("<div") {
                "</div>"
            } else {
                "</aside>"
            };
            let notes = endnotes(&format!("{outer}{WHOLE}{inner}{end}"));
            for (chapter, expected) in [
                (
                    cite("n"),
                    vec!["Body^1^.", "# ", "[image]", "Explanation.", "Inner."],
                ),
                (cite("m"), vec!["Body{Inner.}."]),
                (
                    cite("n") + &cite("m"),
                    vec!["Body^1^.", "Body{Inner.}.", "# ", "[image]", "Explanation."],
                ),
            ] {
                let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                assert_eq!(book_lines(&work)[1..], expected, "{notes}: {chapter}");
            }
        }
    }

    // A picture beside several notes that only their place names takes none of them in.
    let several = r##"<div id="page"><img src="fig.png"/><p id="m">1. One.</p></div>"##;
    let work = import_book_with(
        &[("a.xhtml", &cite("m"))],
        &[("notes.xhtml", &endnotes(several))],
    );
    assert_eq!(book_lines(&work), ["# ", "Body{One.}."]);
}

/// A block that its class or its markup makes a note is one note with every paragraph in it, whatever
/// has an id there, with a picture or without, in a notes container, under a heading, or alone. Each
/// of the ids brings the whole note. A marked note beside those paragraphs answers for its own id,
/// whichever comes first, and what the wrapper shows keeps the ids that are left.
#[test]
fn every_id_in_a_marked_note_brings_the_note_that_it_names() {
    const IMG: &str = r#"<img src="fig.png"/>"#;
    const INNER: &str = r##"<p class="footnote" id="m">Inner.</p>"##;
    let moved = |text: &str| vec![format!("Body{{{text}}}.")];
    let kept = |lines: &[&str]| {
        let lines = ["Body^1^.", "# "].iter().chain(lines);
        lines.map(|line| line.to_string()).collect::<Vec<_>>()
    };
    let paragraphs = r##"<p id="a">Alpha.</p><p id="b">Beta.</p><p>Gamma.</p><p id="c">End.</p>"##;
    let pictured = format!(r##"<p id="a">Alpha.{IMG}</p><p id="b">Beta.</p>"##);
    let with_inner = format!(r##"<p id="a">Alpha.</p>{INNER}<p id="b">Beta.</p>"##);
    let plate = format!(r##"<p id="plate">{IMG}</p>"##);
    let whole = "Alpha.|Beta.|Gamma.|End.";
    let shows_alpha = kept(&["Alpha.", "[image]", "Beta."]);
    let holds_inner = kept(&["Alpha.", "Inner.", "Beta."]);
    type Named<'a> = Vec<(&'a str, Vec<String>)>;
    let cases: Vec<(String, Named<'_>)> = vec![
        (
            paragraphs.to_string(),
            ["a", "b", "c"].map(|id| (id, moved(whole))).to_vec(),
        ),
        (
            r##"<p id="a">1. Alpha.</p><p id="b">Beta. <a href="a.xhtml#r">↩</a></p>"##.to_string(),
            ["a", "b"].map(|id| (id, moved("Alpha.|Beta."))).to_vec(),
        ),
        (
            pictured,
            ["a", "b"].map(|id| (id, shows_alpha.clone())).to_vec(),
        ),
        (
            with_inner,
            vec![
                ("a", holds_inner.clone()),
                ("b", holds_inner),
                ("m", moved("Inner.")),
            ],
        ),
        (
            format!("{plate}{INNER}"),
            vec![
                ("plate", kept(&["[image]", "Inner."])),
                ("m", moved("Inner.")),
            ],
        ),
        (
            format!("{INNER}{plate}"),
            vec![
                ("plate", kept(&["Inner.", "[image]"])),
                ("m", moved("Inner.")),
            ],
        ),
    ];
    for (open, close) in [
        (r##"<div class="footnote" id="n">"##, "</div>"),
        (r##"<div class="footnote">"##, "</div>"),
        (r##"<aside epub:type="footnote">"##, "</aside>"),
    ] {
        for area in [
            "{}",
            r##"<section epub:type="endnotes">{}</section>"##,
            r##"<h2>Notes</h2>{}"##,
            r##"<div><p>Before.</p>{}<p>After.</p></div>"##,
        ] {
            for (content, named) in &cases {
                let notes = area.replace("{}", &format!("{open}{content}{close}"));
                let mut named = named.clone();
                if open.contains("id=") {
                    // The id of the wrapper names what the first id of its own text does.
                    named.push(("n", named[0].1.clone()));
                }
                for (id, expected) in named {
                    let chapter = format!(
                        r##"<p>Body<sup><a id="r" href="notes.xhtml#{id}">1</a></sup>.</p>"##
                    );
                    let work =
                        import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                    assert_eq!(book_lines(&work)[1..], expected, "{notes}: #{id}");
                }
            }
        }
    }

    // A note by its markup that can move takes a marked note in it along, and both ids name it.
    let nested = format!(r##"<aside epub:type="footnote" id="n"><p>Alpha.</p>{INNER}</aside>"##);
    for id in ["n", "m"] {
        let chapter = format!(r##"<p>Body<a epub:type="noteref" href="#{id}">1</a>.</p>{nested}"##);
        assert_eq!(read_chapter(&chapter), ["Body{Alpha.|Inner.}."], "#{id}");
    }
}

/// Paragraphs that each start with a marker or each link back are notes one by one, whatever class
/// the elements around them have, and so are several marked notes and the items of a list of notes.
/// Without a class of its own, an element around notes takes none of them in either.
#[test]
fn a_wrapper_around_several_notes_takes_none_of_them_in() {
    let back = r##"<a href="a.xhtml#r">↩</a>"##;
    let numbered = r##"<p id="a">1. Alpha.</p><p id="b">2. Beta.</p>"##.to_string();
    let returning = format!(r##"<p id="a">Alpha. {back}</p><p id="b">Beta. {back}</p>"##);
    let marked = r##"<p class="footnote" id="a">Alpha.</p><p class="footnote" id="b">Beta.</p>"##;
    let items = r##"<li id="a" value="1">Alpha.</li><li id="b" value="2">Beta.</li>"##;
    let inner_ids = r##"<li><p id="a">Alpha.</p></li><li><p id="b">Beta.</p></li>"##;
    for content in [
        numbered,
        returning,
        marked.to_string(),
        format!(r##"<ol class="notes">{items}</ol>"##),
        format!(r##"<ul class="notes">{items}</ul>"##),
        format!(r##"<ol class="notes">{}</ol>"##, items.replace("</li>", "")),
        format!("<ol>{items}</ol>"),
        format!("<ol>{inner_ids}</ol>"),
    ] {
        for (open, close) in [
            (r##"<div class="footnote">"##, "</div>"),
            (r##"<div class="footnote" id="n">"##, "</div>"),
            (
                r##"<div class="footnote"><div class="footnote" id="n">"##,
                "</div></div>",
            ),
            (
                r##"<section epub:type="endnotes"><div class="footnote" id="n">"##,
                "</div></section>",
            ),
            (
                r##"<section epub:type="endnotes"><div class="footnote">"##,
                "</div></section>",
            ),
            (
                r##"<section epub:type="endnotes"><div>"##,
                "</div></section>",
            ),
            (
                r##"<section epub:type="endnotes"><div id="n">"##,
                "</div></section>",
            ),
        ] {
            let notes = format!("{open}{content}{close}");
            for (id, marker, text) in [("a", 1, "Alpha."), ("b", 2, "Beta.")] {
                let chapter = format!(
                    r##"<p>Body<sup><a id="r" href="notes.xhtml#{id}">{marker}</a></sup>.</p>"##
                );
                let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                let moved = format!("Body{{{text}}}.");
                assert_eq!(book_lines(&work)[1..], [moved.as_str()], "{notes}: #{id}");
                // In the reading order the other one stays in its place.
                let work = import_book(&[("a.xhtml", &chapter), ("notes.xhtml", &notes)]);
                let lines = book_lines(&work);
                assert_eq!(lines[1], moved, "{notes}: #{id}");
                let rest = lines[2..].concat();
                assert!(!rest.contains(text), "{notes}: #{id}: {lines:?}");
                let other = if id == "a" { "Beta." } else { "Alpha." };
                assert_eq!(rest.matches(other).count(), 1, "{notes}: #{id}: {lines:?}");
            }
        }
        // The wrapper is a note of its own when its class says so and a reference names it.
        let notes = format!(r##"<div class="footnote" id="n">{content}</div>"##);
        let chapter = r##"<p>Body<sup><a href="notes.xhtml#n">1</a></sup>.</p>"##;
        let work = import_book_with(&[("a.xhtml", chapter)], &[("notes.xhtml", &notes)]);
        let text = book_lines(&work)[1..].concat();
        for word in ["Body^1^.", "Alpha.", "Beta."] {
            assert_eq!(text.matches(word).count(), 1, "{notes}: {text}");
        }
    }

    // So are more paragraphs than one note has ids for: a reference brings the one it names and no
    // other, and in the reading order the rest stay in place.
    let count = 30;
    let many: String = (0..count)
        .map(|i| format!(r##"<p id="p{i}">Text {i}.</p>"##))
        .collect();
    for (open, close) in [
        (r##"<div class="footnote" id="n">"##, "</div>"),
        (r##"<div class="footnote">"##, "</div>"),
        (
            r##"<section epub:type="endnotes"><div class="footnote" id="n">"##,
            "</div></section>",
        ),
        (r##"<aside epub:type="footnote" id="n">"##, "</aside>"),
        (
            r##"<section epub:type="endnotes"><aside epub:type="footnote" id="n">"##,
            "</aside></section>",
        ),
    ] {
        for picture in ["", r##"<p><img src="fig.png"/></p>"##] {
            let notes = format!("{open}{picture}{many}{close}");
            let cite =
                |id: &str| format!(r##"<p>Body<sup><a href="notes.xhtml#{id}">1</a></sup>.</p>"##);
            for i in 0..count {
                let chapter = cite(&format!("p{i}"));
                let moved = format!("Body{{Text {i}.}}.");
                let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                assert_eq!(book_lines(&work)[1..], [moved.as_str()], "{open}: #p{i}");

                let work = import_book(&[("a.xhtml", &chapter), ("notes.xhtml", &notes)]);
                let rest = (0..count).filter(|&n| n != i).map(|n| format!("Text {n}."));
                let picture = (!picture.is_empty()).then(|| "[image]".to_string());
                let expected: Vec<String> = [moved, "# ".to_string()]
                    .into_iter()
                    .chain(picture)
                    .chain(rest)
                    .collect();
                assert_eq!(book_lines(&work)[1..], expected, "{open}: #p{i}");
            }
            // The id of the wrapper brings them all.
            if open.contains(r##"id="n""##) {
                let work = import_book_with(&[("a.xhtml", &cite("n"))], &[("notes.xhtml", &notes)]);
                let text = book_lines(&work).concat();
                for i in 0..count {
                    assert_eq!(text.matches(&format!("Text {i}.")).count(), 1, "{text}");
                }
            }
        }
    }
}

/// An ordered list numbers notes when it opens a note by its class, under a heading or without one.
/// After other text it belongs to that text, and moves with it.
#[test]
fn an_ordered_list_belongs_to_the_text_before_it() {
    let list = r##"<ol><li id="a">Alpha.</li><li id="b">Beta.</li></ol>"##;
    for (before, whole) in [
        ("", None),
        ("<h3>Notes</h3>", None),
        (r##"<h3 id="h">Notes</h3>"##, None),
        (r##"<p id="h">Notes</p>"##, None),
        ("<p>1. Two things:</p>", Some("Two things:|Alpha.|Beta.")),
        (
            r##"<p id="h">Two things:</p>"##,
            Some("Two things:|Alpha.|Beta."),
        ),
    ] {
        let notes = format!(r##"<div class="footnote" id="n">{before}{list}</div>"##);
        for (id, own) in [("a", "Alpha."), ("b", "Beta."), ("n", "")] {
            let chapter =
                format!(r##"<p>Body<a epub:type="noteref" href="notes.xhtml#{id}">1</a>.</p>"##);
            let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
            let lines = book_lines(&work);
            match whole {
                Some(text) => assert_eq!(lines[1..], [format!("Body{{{text}}}.")], "{notes}"),
                None if id == "n" => {
                    assert_eq!(lines[lines.len() - 2..], ["- Alpha.", "- Beta."], "{notes}");
                }
                None => assert_eq!(lines[1..], [format!("Body{{{own}}}.")], "{notes}: #{id}"),
            }
        }
    }
}

/// The marker of a note is that of its own text. One that stays inside it, whether before its text
/// or after, answers for itself, and both print for their references.
#[test]
fn a_note_does_not_take_the_marker_of_a_note_in_it() {
    const IMG: &str = r#"<img src="fig.png"/>"#;
    let cite = |id: &str, marker: &str| {
        format!(r##"<p>Text<sup><a id="r{id}" href="notes.xhtml#{id}">{marker}</a></sup>.</p>"##)
    };
    let plate = format!(r##"<p id="plate">{IMG}</p>"##);
    let own = format!(r##"<p id="plate">1. Own.{IMG}</p>"##);
    for inner in [
        r##"<p class="footnote" id="m">2. Inner.</p>"##,
        r##"<p class="footnote" id="m"><a href="a.xhtml#rm">2</a> Inner.</p>"##,
        r##"<p class="footnote" id="m">2. Inner. <a href="a.xhtml#rm">↩</a></p>"##,
        r##"<aside epub:type="footnote" id="m">2. Inner.</aside>"##,
        r##"<ol class="notes"><li id="m">2. Inner.</li></ol>"##,
    ] {
        for (content, lines) in [
            (format!("{plate}{inner}"), vec!["[image]"]),
            (format!("{inner}{plate}"), vec!["[image]"]),
            (format!("{own}{inner}"), vec!["1. Own.", "[image]"]),
            (format!("{inner}{own}"), vec!["1. Own.", "[image]"]),
        ] {
            for (open, close) in [
                (r##"<div class="footnote">"##, "</div>"),
                (r##"<div class="footnote" id="n">"##, "</div>"),
                (
                    r##"<section epub:type="endnotes"><div class="footnote">"##,
                    "</div></section>",
                ),
            ] {
                let notes = format!("{open}{content}{close}");
                // Both references in one paragraph, and each in its own.
                let apart = cite("plate", "1") + &cite("m", "2");
                let together = apart.replace(".</p><p>Text", "");
                for (chapter, cited) in [
                    (apart, vec!["Text^1^.", "Text{Inner.}."]),
                    (together, vec!["Text^1^{Inner.}."]),
                ] {
                    let files = [("a.xhtml", chapter.as_str()), ("notes.xhtml", &notes)];
                    let expected = [&cited[..], &["# "], &lines].concat();
                    for in_order in [1, 2] {
                        let (spine, others) = files.split_at(in_order);
                        let work = import_book_with(spine, others);
                        assert_eq!(book_lines(&work)[1..], expected, "{notes}: {chapter}");
                        assert_eq!(note_decisions(&work).2, 1, "{notes}: {chapter}");
                    }
                }
                // Its own marker still tells which references it answers.
                if lines.len() > 1 {
                    let chapter = cite("plate", "2");
                    let work =
                        import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                    assert_eq!(book_lines(&work)[1..], ["Text^2^."], "{notes}");
                }
            }
        }
    }
}

/// An id that an earlier note has leaves a note under the ids that are its own.
#[test]
fn a_note_whose_first_id_is_taken_answers_to_the_others() {
    for (open, close) in [
        (r##"<div class="footnote" id="n">"##, "</div>"),
        (r##"<aside epub:type="footnote" id="n">"##, "</aside>"),
    ] {
        for picture in ["", r##"<img src="fig.png"/>"##] {
            let notes = format!(
                r##"<section epub:type="endnotes"><p class="footnote" id="n">First.</p>{open}<p id="a">Alpha.{picture}</p><p id="b">Beta.</p>{close}</section>"##
            );
            for (id, words) in [
                ("n", vec!["First."]),
                ("a", vec!["Alpha.", "Beta."]),
                ("b", vec!["Alpha.", "Beta."]),
            ] {
                let chapter =
                    format!(r##"<p>Body<sup><a href="notes.xhtml#{id}">1</a></sup>.</p>"##);
                let work = import_book_with(&[("a.xhtml", &chapter)], &[("notes.xhtml", &notes)]);
                let text = book_lines(&work).concat();
                for word in ["First.", "Alpha.", "Beta."] {
                    let times = usize::from(words.contains(&word));
                    assert_eq!(text.matches(word).count(), times, "{notes}, #{id}: {text}");
                }
            }
        }
    }
}

/// However notes and plain blocks stand in each other inside a note, a reference to any of their ids
/// brings the text of the element with that id into the book, once. In the reading order every
/// word prints once, whatever the references take.
#[test]
fn random_ids_in_a_marked_note_bring_the_text_they_name() {
    use quire_core::testkit::{SeededRng, run_seeded};

    /// The words of the element with each id.
    struct Writer<'r> {
        rng: &'r mut SeededRng,
        html: String,
        words: usize,
        ids: Vec<(String, std::ops::Range<usize>)>,
        /// How many of `ids` name an element around several blocks, which is no note of its own.
        around: usize,
    }

    impl Writer<'_> {
        fn block(&mut self, depth: usize) {
            let start = self.words;
            let has_id = self.rng.bool_pct(60);
            let id = if has_id {
                format!(r##" id="i{}""##, self.ids.len())
            } else {
                String::new()
            };
            let slot = self.ids.len();
            if has_id {
                self.ids.push((format!("i{slot}"), 0..0));
            }
            let is_wrapper = depth < 3 && self.rng.bool_pct(30);
            if self.rng.bool_pct(15) {
                let (open, close) = *self.rng.choose(&[
                    ("<ol", "</ol>"),
                    (r##"<ol class="notes""##, "</ol>"),
                    (r##"<ul class="notes""##, "</ul>"),
                ]);
                self.html += &format!("{open}{id}>");
                self.around += usize::from(has_id);
                for _ in 0..1 + self.rng.range(4) {
                    let slot = self.ids.len();
                    let word = self.words;
                    self.ids.push((format!("i{slot}"), word..word + 1));
                    self.html += &format!(r##"<li id="i{slot}">Word «{word}».</li>"##);
                    self.words += 1;
                }
                self.html += close;
            } else if is_wrapper {
                let (open, close) = *self.rng.choose(&[
                    ("div", "div"),
                    (r##"div class="footnote""##, "div"),
                    (r##"aside epub:type="footnote""##, "aside"),
                ]);
                self.html += &format!("<{open}{id}>");
                self.around += usize::from(has_id);
                for _ in 0..1 + self.rng.range(3) {
                    self.block(depth + 1);
                }
                self.html += &format!("</{close}>");
            } else {
                let (open, close) = *self.rng.choose(&[
                    ("<p@>", "</p>"),
                    ("<p@>", "</p>"),
                    (r##"<p class="footnote"@>"##, "</p>"),
                    ("<ul><li@>", "</li></ul>"),
                    ("<p@>1. ", "</p>"),
                    ("<p@>", r##" <a href="a.xhtml#r">↩</a></p>"##),
                ]);
                let picture = *self.rng.choose(&["", "", "", r##"<img src="fig.png"/>"##]);
                let word = self.words;
                self.html += &open.replace('@', &id);
                self.html += &format!("Word «{word}».{picture}{close}");
                self.words += 1;
            }
            if has_id {
                self.ids[slot].1 = start..self.words;
            }
        }
    }

    run_seeded("ids_in_marked_notes", 600, |_, rng| {
        let area = *rng.choose(&["{}", r##"<section epub:type="endnotes">{}</section>"##]);
        let (open, close) = *rng.choose(&[
            (r##"<div class="footnote" id="n">"##, "</div>"),
            (r##"<aside epub:type="footnote" id="n">"##, "</aside>"),
        ]);
        let blocks = 1 + rng.range(4);
        let mut writer = Writer {
            rng,
            html: String::new(),
            words: 0,
            ids: Vec::new(),
            around: 0,
        };
        for _ in 0..blocks {
            writer.block(0);
        }
        let Writer {
            html,
            words,
            ids,
            around,
            ..
        } = writer;
        // One note has ids for no more than so many of those.
        if around > 10 {
            return;
        }
        let notes = area.replace("{}", &format!("{open}{html}{close}"));
        for (id, named) in ids.iter().chain([&("n".to_string(), 0..words)]) {
            let chapter = format!(
                r##"<p>Body<a id="r" epub:type="noteref" href="notes.xhtml#{id}">1</a>.</p>"##
            );
            for is_in_spine in [false, true] {
                let book = [("a.xhtml", chapter.as_str()), ("notes.xhtml", &notes)];
                let (spine, others) = book.split_at(1 + usize::from(is_in_spine));
                let printed = Printed::read(&import_book_with(spine, others));
                for word in 0..words {
                    let text = word.to_string();
                    let times = |map: &std::collections::BTreeMap<String, usize>| {
                        map.get(&text).copied().unwrap_or(0)
                    };
                    let times = times(&printed.in_text) + times(&printed.in_notes);
                    let context = || format!("«{word}» for #{id}, {is_in_spine}: {notes}");
                    assert!(times <= 1, "repeated {}", context());
                    let must_print = is_in_spine || named.contains(&word);
                    assert!(times == 1 || !must_print, "lost {}", context());
                }
            }
        }
    });
}

/// A note that stays in the text answers the marker it starts with and no other, as one that moves
/// does, in its own file, in another, and outside the reading order.
#[test]
fn a_note_with_a_table_answers_only_its_own_marker() {
    let table = "<table><tr><td>A</td><td>B</td></tr></table>";
    for (what, note) in [
        (
            "a marker in the text",
            r##"<div class="footnote" id="n3"><p>3. Note.</p>{}</div>"##,
        ),
        (
            "a marker link",
            r##"<div class="footnote" id="n3"><p><a href="#none">3</a> Note.</p>{}</div>"##,
        ),
    ] {
        for (marker, answers) in [("312", false), ("3", true), ("[3]", true), ("4", false)] {
            let reference = format!(r##"<p>Violet<sup><a href="#n3">{marker}</a></sup>.</p>"##);
            let moved = note.replace("{}", "");
            let work = import_book(&[("ch1.xhtml", &format!("{reference}{moved}"))]);
            assert_eq!(
                book_lines(&work)[1].contains('{'),
                answers,
                "{what} {marker}"
            );

            let kept = note.replace("{}", table);
            let elsewhere = reference.replace("#n3", "b.xhtml#n3");
            let count = usize::from(answers);
            for work in [
                import_book(&[("ch1.xhtml", &format!("{reference}{kept}"))]),
                import_book(&[("a.xhtml", &elsewhere), ("b.xhtml", &kept)]),
            ] {
                assert_eq!(note_decisions(&work), (0, 0, count), "{what} {marker}");
                assert_eq!(book_lines(&work).last().unwrap(), "A | B");
            }
            let work = import_book_with(&[("a.xhtml", &elsewhere)], &[("b.xhtml", &kept)]);
            assert_eq!(note_decisions(&work), (0, 0, count), "{what} {marker}");
            assert_eq!(work.tree.len(), 1 + count, "{what} {marker}");
        }
    }
}

/// A note that stays as an item of its list does not end the list for the items after it, whatever
/// it holds, and each keeps the number that its reference shows.
#[test]
fn a_list_goes_on_after_a_note_that_stays_in_it() {
    let item = |text: &str| vec![Inline::Text(text.into())];
    let numbered = |items: &[&str], start: u32| {
        Block::ordered_list(
            items.iter().map(|text| item(text)).collect(),
            Some(start),
            None,
        )
    };
    const TABLE: &str = "<table><tr><td>A</td><td>B</td></tr></table>";
    let reference = r##"<p>Text<sup><a id="r" href="#n1">1</a></sup>.</p>"##;
    for (what, open, first, lists) in [
        (
            "a table after the words",
            "<ol>",
            format!(r##"<li id="n1"><a href="#r">1</a> One.{TABLE}</li>"##),
            vec![
                numbered(&["1 One."], 1),
                numbered(&["Next item", "Last"], 2),
            ],
        ),
        (
            "a table and words after it",
            "<ol>",
            format!(r##"<li id="n1">{TABLE}<p>One. <a href="#r">Back</a></p></li>"##),
            vec![numbered(&["Next item", "Last"], 2)],
        ),
        (
            "a heading, in a list that starts later",
            r##"<ol start="7">"##,
            r##"<li id="n1"><h4>One</h4><p>Words. <a href="#r">Back</a></p></li>"##.to_string(),
            vec![numbered(&["Next item", "Last"], 8)],
        ),
        (
            "a list of its own",
            r##"<ol epub:type="footnotes">"##,
            format!(r##"<li id="n1">One.<ul><li>x</li></ul>{TABLE}</li>"##),
            vec![
                numbered(&["One."], 1),
                Block::list(false, vec![item("x")]),
                numbered(&["Next item", "Last"], 2),
            ],
        ),
        (
            "an item around its note, in a notes list",
            r##"<ol epub:type="footnotes">"##,
            format!(r##"<li><p id="n0">One.</p>{TABLE}</li>"##),
            vec![numbered(&["One."], 1), numbered(&["Next item", "Last"], 2)],
        ),
        (
            "bullets",
            r##"<ul epub:type="footnotes">"##,
            format!(r##"<li id="n1">One.{TABLE}</li>"##),
            vec![
                Block::list(false, vec![item("One.")]),
                Block::list(false, vec![item("Next item"), item("Last")]),
            ],
        ),
    ] {
        let close = if open.starts_with("<ol") {
            "</ol>"
        } else {
            "</ul>"
        };
        let body = format!("{reference}{open}{first}<li>Next item</li><li>Last</li>{close}");
        let work = import_book(&[("ch1.xhtml", &body)]);
        let found: Vec<&Block> = work.tree[0]
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::List { .. }))
            .collect();
        assert_eq!(found, lists.iter().collect::<Vec<_>>(), "{what}");
        let text = book_lines(&work).join(" ");
        assert_eq!(text.matches("Next item").count(), 1, "{what}: {text}");
    }
}

/// An item that holds nothing but a picture leaves its number out of the list, not to the item after
/// it, and its picture stands between the items around it.
#[test]
fn an_item_with_only_a_picture_keeps_its_number() {
    const IMG: &str = r#"<img src="fig.png"/>"#;
    let list = |start: u32, items: &[&str]| {
        let items = items.iter().map(|text| vec![Inline::Text((*text).into())]);
        // A list that starts at its first item says nothing about its start.
        Block::ordered_list(items.collect(), (start > 0).then_some(start), None)
    };
    let bullets = |items: &[&str]| {
        let items = items.iter().map(|text| vec![Inline::Text((*text).into())]);
        Block::list(false, items.collect())
    };
    for (what, body, expected) in [
        (
            "the first item",
            format!(r##"<ol epub:type="footnotes"><li id="n">{IMG}</li><li>Next</li></ol>"##),
            vec![None, Some(list(2, &["Next"]))],
        ),
        (
            "the first item of a list that starts later",
            format!(
                r##"<ol epub:type="footnotes" start="5"><li id="n">{IMG}</li><li>Next</li></ol>"##
            ),
            vec![None, Some(list(6, &["Next"]))],
        ),
        (
            "an item with a number of its own",
            format!(
                r##"<ol epub:type="footnotes"><li id="n" value="10">{IMG}</li><li>Next</li></ol>"##
            ),
            vec![None, Some(list(11, &["Next"]))],
        ),
        (
            "an item before one with a number of its own",
            format!(
                r##"<ol epub:type="footnotes"><li id="n">{IMG}</li><li value="4">Next</li><li>Last</li></ol>"##
            ),
            vec![None, Some(list(4, &["Next", "Last"]))],
        ),
        (
            "an item in the middle",
            format!("<ol><li>One</li><li>{IMG}</li><li>Three</li><li>Four</li></ol>"),
            vec![
                Some(list(0, &["One"])),
                None,
                Some(list(3, &["Three", "Four"])),
            ],
        ),
        (
            "an item after one that starts with a picture",
            format!("<ol><li>{IMG} One</li><li>{IMG}{IMG}</li><li>Three</li></ol>"),
            vec![
                None,
                Some(list(0, &["One"])),
                None,
                None,
                Some(list(3, &["Three"])),
            ],
        ),
        (
            "two items in a row",
            format!("<ol><li>{IMG}</li><li><p>{IMG}</p></li><li>Three</li></ol>"),
            vec![None, None, Some(list(3, &["Three"]))],
        ),
        (
            "the last item",
            format!("<ol><li>One</li><li>{IMG}</li></ol>"),
            vec![Some(list(0, &["One"])), None],
        ),
        (
            "an item of a list without numbers",
            format!("<ul><li>One</li><li>{IMG}</li><li>Three</li></ul>"),
            vec![Some(bullets(&["One"])), None, Some(bullets(&["Three"]))],
        ),
        (
            "a picture between two items",
            format!("<ul><li>{IMG} One</li>{IMG}<li>Three</li><li>Four</li></ul>"),
            vec![
                None,
                Some(bullets(&["One"])),
                None,
                Some(bullets(&["Three", "Four"])),
            ],
        ),
        (
            "a figure between two items",
            format!("<ol><li>One</li><figure>{IMG}</figure><li>Two</li></ol>"),
            vec![Some(list(0, &["One"])), None, Some(list(2, &["Two"]))],
        ),
        (
            "pictures in the text of the items",
            format!("<ul><li>One {IMG}</li><li>{IMG} Two</li></ul>"),
            vec![Some(bullets(&["One", "Two"])), None, None],
        ),
    ] {
        let work = import_book(&[("ch1.xhtml", &body)]);
        let found: Vec<Option<&Block>> = work
            .tree
            .iter()
            .flat_map(|node| &node.blocks)
            .map(|block| (!matches!(block, Block::Image { .. })).then_some(block))
            .collect();
        let expected: Vec<Option<&Block>> = expected.iter().map(Option::as_ref).collect();
        assert_eq!(found, expected, "{what}");
    }

    // The picture parts the list whatever number the next item has, also the one that follows on.
    for (value, start) in [("", 3), ("1", 0), ("2", 2), ("3", 3), ("5", 5)] {
        let value = match value {
            "" => String::new(),
            _ => format!(r#" value="{value}""#),
        };
        let body = format!("<ol><li>One</li><li>{IMG}</li><li{value}>Next</li><li>Last</li></ol>");
        let work = import_book(&[("ch1.xhtml", &body)]);
        let blocks: Vec<&Block> = work.tree.iter().flat_map(|node| &node.blocks).collect();
        assert_eq!(blocks.len(), 3, "{body}");
        assert_eq!(blocks[0], &list(0, &["One"]), "{body}");
        assert!(matches!(blocks[1], Block::Image { .. }), "{body}");
        assert_eq!(blocks[2], &list(start, &["Next", "Last"]), "{body}");
    }

    // The note beside it that a reference moved counts too.
    let body = format!(
        r##"<p>Body<a epub:type="noteref" href="#b">2</a>.</p><ol epub:type="footnotes"><li id="a">{IMG}</li><li id="b">Moved.</li><li id="c">Third.</li></ol>"##
    );
    let work = import_book(&[("ch1.xhtml", &body)]);
    let last = work.tree.last().unwrap().blocks.last();
    assert_eq!(last, Some(&list(3, &["Third."])));
}

/// Files whose names differ only in how Unicode composes their letters are one file of the archive,
/// so the notes, the references to them, and the links back meet whatever form each uses.
#[test]
fn links_reach_a_file_in_any_unicode_form_of_its_name() {
    const NFC: [&str; 2] = ["cap\u{ed}tulo.xhtml", "n\u{f3}tas.xhtml"];
    const NFD: [&str; 2] = ["capi\u{301}tulo.xhtml", "no\u{301}tas.xhtml"];
    for (names, links) in [(NFC, NFD), (NFD, NFC)] {
        let chapter = |note: &str| {
            format!(
                r##"<p>Text<sup><a id="r" href="{note}#n">1</a></sup>, twice<sup><a href="{}#n">1</a></sup>.</p>"##,
                names[1]
            )
        };
        let chapter = chapter(links[1]);
        let note = format!(r##"<p id="n"><a href="{}#r">1</a> Note.</p>"##, links[0]);
        let work = import_book(&[(names[0], &chapter), (names[1], &note)]);
        assert_eq!(book_lines(&work), ["# ", "Text{Note.}, twice{Note.}."]);
        assert_eq!(note_decisions(&work), (1, 0, 0));

        let picture =
            r##"<aside id="n" epub:type="footnote">Note.<img src="fig.png" alt=""/></aside>"##;
        let rich = ["# ", "Text^1^, twice^1^."];
        let work = import_book(&[(names[0], &chapter), (names[1], picture)]);
        assert_eq!(
            book_lines(&work),
            [&rich[..], &["# ", "Note.", "[image]"]].concat()
        );
        assert_eq!(note_decisions(&work), (0, 0, 1));
        let work = import_book_with(&[(names[0], &chapter)], &[(names[1], picture)]);
        assert_eq!(
            book_lines(&work),
            [&rich[..], &["# ", "Note.", "[image]"]].concat()
        );
        assert_eq!(note_decisions(&work), (0, 0, 1));
    }
}

/// A link that holds a picture is not a marker, for the reference and for the note alike, so its
/// note stays where it stands.
#[test]
fn a_note_that_only_a_link_with_a_picture_names_stays_in_place() {
    let note = r##"<p class="footnote" id="n">1. Note.</p><p>After.</p>"##;
    for reference in [
        r##"<a href="#n"><img src="fig.png" alt=""/>1</a>"##,
        r##"<a href="#n">1<img src="fig.png" alt=""/></a>"##,
        r##"<sup><a href="#n"><img src="fig.png" alt=""/>1</a></sup>"##,
    ] {
        let lines = read_chapter(&format!("<p>Text{reference}.</p>{note}"));
        assert_eq!(
            lines[lines.len() - 2..],
            ["1. Note.", "After."],
            "{lines:?}"
        );
        assert!(!lines.join("").contains('{'), "{lines:?}");
    }
}

/// The title of a drawing says nothing about the document around it.
#[test]
fn the_title_of_a_drawing_is_not_the_title_of_the_document() {
    let numbered = r##"<p>One<sup><a href="#p1">1</a></sup>.</p><p id="p1">1. A point.</p>"##;
    let drawing = r##"<svg xmlns="http://www.w3.org/2000/svg"><title>Notes</title></svg>"##;
    assert_no_notes(
        "a drawing",
        &[("ch1.xhtml", &format!("{drawing}{numbered}"))],
    );
    assert_no_notes(
        "a drawing in another file",
        &[
            (
                "a.xhtml",
                r##"<p>One<sup><a href="b.xhtml#p1">1</a></sup>.</p>"##,
            ),
            ("b.xhtml", &format!("{drawing}{numbered}")),
        ],
    );
}

/// What is hidden in the text is hidden in a note, and it does not count toward the size at which
/// a block with a note class is a chapter.
#[test]
fn hidden_text_neither_prints_in_a_note_nor_makes_it_long() {
    let limit = quire_core::policy::MAX_INFERRED_NOTE_BYTES;
    let filler = "word ".repeat(limit / 4);
    let reference = r##"<p>Text<sup><a id="r1" href="#n1">1</a></sup>.</p>"##;
    for hide in [
        "hidden=\"\"",
        "style=\"display:none\"",
        "style=\"display: none\"",
    ] {
        for hidden in ["Secret.", filler.as_str()] {
            let note = format!(
                r##"<p class="footnote" id="n1">1. A <span {hide}>{hidden} <a href="#r1">2</a></span>note<ruby>漢<rt>kan</rt><rt {hide}>no</rt></ruby>.</p>"##
            );
            let work = import_book(&[("ch1.xhtml", &format!("{reference}{note}"))]);
            assert_eq!(book_lines(&work)[1..], ["Text{A note漢.}."], "{hide}");
            let Block::Paragraph { content, .. } = &work.tree[0].blocks[0] else {
                panic!("a paragraph");
            };
            let mut plain = String::new();
            content.iter().for_each(|i| i.plain_text(&mut plain));
            assert!(
                !plain.contains("no漢") && !plain.contains("Secret"),
                "{plain}"
            );
        }
    }
    let long = format!(r##"{reference}<p class="footnote" id="n1">1. {filler}</p>"##);
    assert_no_notes("a visible text of that length", &[("ch1.xhtml", &long)]);
}

/// The "Notes" heading goes only with the notes that stood under it, and a heading with a note of
/// its own never does.
#[test]
fn only_the_heading_over_the_notes_goes_with_them() {
    const REF: &str = r##"<p>Body<sup><a id="r" href="#n">1</a></sup>.</p>"##;
    const NOTE: &str = r##"<p class="footnote" id="n">1. Note.</p>"##;
    for (what, body, expected, emptied) in [
        (
            "a heading of the same level that carries its own note",
            r##"<p>Body.</p><h2>Notes</h2><h2>Credits<a epub:type="noteref" href="#c">1</a></h2><aside id="c" epub:type="footnote">Credit text.</aside>"##.to_string(),
            vec!["Body.", "## Notes", "## Credits{Credit text.}"],
            0,
        ),
        (
            "a heading after the notes",
            format!("{REF}<h2>Notes</h2>{NOTE}<h2>Credits</h2>"),
            vec!["Body{Note.}.", "## Credits"],
            1,
        ),
        (
            "a higher heading after the notes",
            format!("{REF}<h3>Notes</h3>{NOTE}<h2>Credits</h2><p>Thanks.</p>"),
            vec!["Body{Note.}.", "## Credits", "Thanks."],
            1,
        ),
        (
            "headings below the notes heading, and the rule above it",
            format!("{REF}<hr/><h2>Notes</h2><h3>Chapter One</h3>{NOTE}<h3>Chapter Two</h3>"),
            vec!["Body{Note.}."],
            1,
        ),
        (
            "a heading below with a ruby of its own",
            format!("{REF}<h2>Notes</h2><h3><ruby>漢<rt>kan</rt></ruby></h3>{NOTE}"),
            vec!["Body{Note.}.", "## Notes", "## 漢"],
            0,
        ),
        (
            "a notes heading with a note of its own",
            format!(r##"{REF}<h2>Notes<a epub:type="noteref" href="#c">*</a></h2>{NOTE}<aside id="c" epub:type="footnote">On the notes.</aside>"##),
            vec!["Body{Note.}.", "## Notes{On the notes.}"],
            0,
        ),
        (
            "text left under the heading",
            format!("{REF}<h2>Notes</h2>{NOTE}<p>All from memory.</p>"),
            vec!["Body{Note.}.", "## Notes", "All from memory."],
            0,
        ),
        (
            "a paragraph as the heading, then a real one",
            format!("{REF}<p>NOTES</p>{NOTE}<h4>Credits</h4>"),
            vec!["Body{Note.}.", "## Credits"],
            1,
        ),
        (
            "a container that its notes empty",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Notes</h2>{NOTE}</section><p>End.</p>"##),
            vec!["Body{Note.}.", "End."],
            1,
        ),
        (
            "a container without a heading",
            format!(r##"{REF}<section epub:type="endnotes"><hr/>{NOTE}</section><p>End.</p>"##),
            vec!["Body{Note.}.", "End."],
            0,
        ),
        (
            "a heading beside the notes in their container",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Notes</h2>{NOTE}<h2>Credits</h2></section>"##),
            vec!["Body{Note.}.", "## Credits"],
            1,
        ),
        (
            "text beside the notes in their container",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Notes</h2>{NOTE}<h2>Credits</h2><p>Thanks.</p></section>"##),
            vec!["Body{Note.}.", "## Credits", "Thanks."],
            1,
        ),
        (
            "a heading in the container above that of the notes",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Sources</h2><h2>Notes</h2>{NOTE}</section>"##),
            vec!["Body{Note.}.", "## Sources"],
            1,
        ),
        (
            "a note in the container that no reference took",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Notes</h2>{NOTE}<p class="footnote" id="m">2. Kept.</p></section>"##),
            vec!["Body{Note.}.", "## Notes", "2. Kept."],
            0,
        ),
        (
            "text under a heading in the container, before the notes",
            format!(r##"{REF}<h2>Notes</h2><section epub:type="endnotes"><h2>Credits</h2><p>Thanks.</p>{NOTE}</section>"##),
            vec!["Body{Note.}.", "## Notes", "## Credits", "Thanks."],
            0,
        ),
        (
            "notes in the container before a heading with text",
            format!(r##"{REF}<h2>Notes</h2><section epub:type="endnotes">{NOTE}<h2>Credits</h2><p>Thanks.</p></section>"##),
            vec!["Body{Note.}.", "## Credits", "Thanks."],
            1,
        ),
        (
            "a heading that ends the one before it and goes with its notes",
            format!(r##"{REF}<section epub:type="endnotes"><h2>Notes</h2><h1>One</h1>{NOTE}</section><p>End.</p>"##),
            vec!["Body{Note.}.", "## Notes", "End."],
            1,
        ),
        (
            "two groups of the same level in one container",
            format!(r##"<p>Two<sup><a href="#m">2</a></sup>.</p>{REF}<section epub:type="endnotes"><h2>One</h2>{NOTE}<h2>Two</h2><p class="footnote" id="m">2. More.</p></section><p>End.</p>"##),
            vec!["Two{More.}.", "Body{Note.}.", "End."],
            2,
        ),
        (
            "two groups around text that stays",
            format!(r##"<p>Two<sup><a href="#m">2</a></sup>.</p>{REF}<h1>Notes</h1><section epub:type="endnotes"><h2>One</h2>{NOTE}<h2>Credits</h2><p>Thanks.</p><h2>Two</h2><p class="footnote" id="m">2. More.</p></section>"##),
            vec!["Two{More.}.", "Body{Note.}.", "## Notes", "## Credits", "Thanks."],
            2,
        ),
        (
            "a heading in the container that ends the one around it and goes with its notes",
            format!(r##"{REF}<h2>Notes</h2><section epub:type="endnotes"><h2>Credits</h2>{NOTE}<h2>After</h2><p>Keep.</p></section>"##),
            vec!["Body{Note.}.", "## Notes", "## After", "Keep."],
            1,
        ),
        (
            "a heading in the container below the one around it",
            format!(r##"{REF}<h1>Notes</h1><section epub:type="endnotes"><h2>Credits</h2>{NOTE}<h2>After</h2><p>Keep.</p></section>"##),
            vec!["Body{Note.}.", "## Notes", "## After", "Keep."],
            1,
        ),
        (
            "headings around the container, of which one ends in it",
            format!(r##"{REF}<h1>Notes</h1><h3>Sources</h3><section epub:type="endnotes"><h2>Credits</h2>{NOTE}</section>"##),
            vec!["Body{Note.}."],
            2,
        ),
        (
            "a paragraph as the heading in the container, which ends no other",
            format!(r##"{REF}<p>Notes</p><section epub:type="endnotes"><p>Notes</p>{NOTE}</section>"##),
            vec!["Body{Note.}."],
            2,
        ),
        (
            "the heading around the container",
            format!(r##"{REF}<h1>Notes</h1><section epub:type="endnotes"><h2>One</h2>{NOTE}</section><h1>Index</h1>"##),
            vec!["Body{Note.}.", "## Index"],
            2,
        ),
    ] {
        let work = import_book(&[("ch1.xhtml", &body)]);
        assert_eq!(book_lines(&work)[1..], expected, "{what}");
        assert_eq!(note_decisions(&work).1, emptied, "{what}");
    }

    // A notes file goes when nothing but headings over its notes is left of it.
    let chapter = r##"<p>Body<sup><a id="r" href="end.xhtml#n">1</a></sup>.</p>"##;
    for (what, notes, expected, emptied) in [
        (
            "chapter headings of the same level",
            format!("<h1>Notes</h1><h1>Chapter One</h1>{NOTE}"),
            vec!["# ", "Body{Note.}."],
            1,
        ),
        (
            "a heading that no note was under",
            format!("<h1>Notes</h1>{NOTE}<h1>Credits</h1>"),
            vec!["# ", "Body{Note.}.", "# ", "## Credits"],
            1,
        ),
        (
            "a heading with a note of its own",
            format!(
                r##"<h1>Notes<a epub:type="noteref" href="#c">*</a></h1>{NOTE}<aside id="c" epub:type="footnote">On the notes.</aside>"##
            ),
            vec!["# ", "Body{Note.}.", "# ", "## Notes{On the notes.}"],
            0,
        ),
    ] {
        let work = import_book(&[("a.xhtml", chapter), ("end.xhtml", &notes)]);
        assert_eq!(book_lines(&work), expected, "{what}");
        assert_eq!(note_decisions(&work).1, emptied, "{what}");
    }
}

/// The text of a file that the spine has passed is printed, so a later reference does not print a
/// note of it again unless the book itself marks it as a note.
#[test]
fn a_later_reference_never_prints_an_inferred_note_twice() {
    let reference = r##"<p>Later<sup><a id="r" href="notes.xhtml#n">1</a></sup>.</p>"##;
    for note in [
        r##"<p class="endnote" id="n">1. The note.</p>"##,
        r##"<p id="n"><a href="b.xhtml#r">1</a>. The note.</p>"##,
        r##"<h2>Notes</h2><p id="n">1. The note.</p>"##,
    ] {
        let work = import_book(&[("notes.xhtml", note), ("b.xhtml", reference)]);
        let lines = book_lines(&work);
        assert!(lines.contains(&"1. The note.".to_string()), "{lines:?}");
        assert_eq!(lines.last().unwrap(), "Later^1^.", "{note}");
        assert_eq!(note_decisions(&work).0, 0, "{note}");

        // One that an earlier reference moved out of its file is not printed there.
        let early = r##"<p>Early<sup><a id="r" href="notes.xhtml#n">1</a></sup>.</p>"##;
        let note = note.replace("b.xhtml", "a.xhtml");
        let work = import_book(&[
            ("a.xhtml", early),
            ("notes.xhtml", &format!("{note}<p>End.</p>")),
            ("b.xhtml", reference),
        ]);
        let lines = book_lines(&work);
        assert_eq!(lines[1], "Early{The note.}.");
        assert_eq!(lines.last().unwrap(), "Later{The note.}.");
        assert_eq!(note_decisions(&work).0, 1, "{note}");
    }
}

/// A fragment names an id by its spelling, or by what its escapes stand for, in links to a note
/// and back alike.
#[test]
fn an_escaped_fragment_names_the_id_it_encodes() {
    let note = |back: &str| format!(r##"<p id="nota é1"><a href="{back}">1</a>. Note.</p>"##);
    let reference = |file: &str| {
        format!(r##"<p>Text<sup><a id="ref ç1" href="{file}#nota%20%C3%A91">1</a></sup>.</p>"##)
    };
    assert_eq!(
        read_chapter(&(reference("") + &note("#ref%20%c3%a71"))),
        ["Text{Note.}."]
    );
    assert_eq!(
        read_book(&[
            ("a.xhtml", &reference("b.xhtml")),
            ("b.xhtml", &note("a.xhtml#ref%20%C3%A71"))
        ]),
        ["# ", "Text{Note.}."]
    );
    // An id that itself holds an escape is spelled the same in both.
    assert_eq!(
        read_chapter(
            r##"<p>Text<sup><a href="#n%201">1</a></sup>.</p><p class="footnote" id="n 1">Other.</p><p class="footnote" id="n%201">1. Note.</p>"##
        ),
        ["Text{Note.}.", "Other."]
    );
}

/// A raised marker that opens a paragraph cites a note that its markup or class proves, but
/// proves none itself: the numbers of a contents page look the same.
#[test]
fn a_raised_marker_that_opens_a_paragraph_cites_only_a_proven_note() {
    for marker in [
        r##"<sup><a id="r" href="end.xhtml#n">1</a></sup>"##,
        r##"<a id="r" href="end.xhtml#n"><sup>1</sup></a>"##,
    ] {
        let chapter = format!("<p>{marker} opens the line.</p>");
        for note in [
            r##"<aside id="n" epub:type="footnote">Note.</aside>"##,
            r##"<p class="endnote" id="n">1. Note.</p>"##,
        ] {
            assert_eq!(
                read_book(&[("a.xhtml", &chapter), ("end.xhtml", note)]),
                ["# ", "{Note.} opens the line."],
                "{marker} {note}"
            );
        }
        for target in [
            r##"<p id="n"><a href="a.xhtml#r">1</a> The Beginning</p>"##,
            r##"<p id="n">The Beginning. <a href="a.xhtml#r">Back</a></p>"##,
            r##"<h2>Notes</h2><p id="n">1. The Beginning</p>"##,
            r##"<h1 id="n">1</h1><p>The Beginning.</p>"##,
        ] {
            assert_no_notes(marker, &[("a.xhtml", &chapter), ("end.xhtml", target)]);
        }
    }
}

/// Every reference to a note keeps the number of its element, not a copy of its ids, so a long id
/// costs the text it takes in the file once.
#[test]
fn many_references_through_a_short_id_never_copy_a_long_one() {
    use quire_core::importer::{ImportContext, StructurePolicy, budget, zip_io};

    const REFERENCES: usize = 30_000;
    let long = "n".repeat(200_000);
    let body = format!(
        r##"<p>{}</p><aside epub:type="footnote" id="{long}"><p><a id="s"></a>Note.</p></aside>"##,
        r##"x<a epub:type="noteref" href="#s">1</a>"##.repeat(REFERENCES)
    );
    let mut content_budget = budget::ImportContentBudget::new();
    let work = EpubImporter
        .import_with_context(
            &build_single_chapter_epub(&body, false),
            &mut ImportContext {
                filename: None,
                structure_policy: StructurePolicy::Auto,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_io::ZipBudget::new(),
                warnings: &mut budget::ImportWarningLog::new(),
            },
        )
        .expect("many references");
    let notes = work.tree[0]
        .blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph { content, .. } => content
                .iter()
                .filter(|i| matches!(i, Inline::Footnote(_)))
                .count(),
            _ => 0,
        })
        .sum::<usize>();
    assert_eq!(notes, REFERENCES);
    let debug = format!("{content_budget:?}");
    let rest = &debug[debug.find("text_bytes: ").expect("a counted field") + 12..];
    let text_bytes: usize = rest[..rest.find(',').unwrap()].parse().unwrap();
    let text = REFERENCES * "xNote.".len();
    assert!(
        (long.len() + text..2 * (long.len() + text)).contains(&text_bytes),
        "the id is charged once: {text_bytes}"
    );
}

/// The words (`«1»`) and pictures of a book, in the text and in its notes.
#[derive(Default)]
struct Printed {
    in_text: std::collections::BTreeMap<String, usize>,
    in_notes: std::collections::BTreeMap<String, usize>,
    images: usize,
}

impl Printed {
    fn read(work: &Work) -> Self {
        let mut printed = Self::default();
        for block in work.tree.iter().flat_map(|n| &n.blocks) {
            match block {
                Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                    printed.inlines(content, false);
                }
                Block::List { items, .. } => items.iter().for_each(|i| printed.inlines(i, false)),
                Block::Image { .. } => printed.images += 1,
                _ => {}
            }
        }
        printed
    }

    fn inlines(&mut self, inlines: &[Inline], in_note: bool) {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    let words = if in_note {
                        &mut self.in_notes
                    } else {
                        &mut self.in_text
                    };
                    for word in s.split('«').filter_map(|rest| rest.split_once('»')) {
                        *words.entry(word.0.to_string()).or_default() += 1;
                    }
                }
                Inline::Emphasis(c) | Inline::Strong(c) => self.inlines(c, in_note),
                Inline::Footnote(c) => self.inlines(c, true),
                Inline::Ruby { .. } | Inline::LineBreak => {}
            }
        }
    }
}

/// Whatever ids the files of a book repeat, and wherever their links lead, no word or picture is
/// lost, and a note that only its class or links prove prints in the text or in notes, never in
/// both. Only a heading whose notes all moved out of its file can go, and the import says so. A
/// file outside the reading order prints only notes, each of them whole.
#[test]
fn random_links_between_files_never_lose_or_repeat_a_word() {
    const FILES: [&str; 3] = ["a.xhtml", "b.xhtml", "c.xhtml"];
    const BOOKS: u64 = 1_500;
    let mut outside = 0;
    for seed in 1..=BOOKS {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut pick = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        let (mut words, mut images) = (0, 0);
        let (mut inferred, mut headings) = (Vec::new(), Vec::new());
        // The first word of each block with a picture in the last file.
        let mut pictured = Vec::new();
        let mut before_last = (0, 0);
        let mut docs = Vec::new();
        for file in FILES {
            let mut body = String::new();
            if file == FILES[2] {
                before_last = (words, images);
            }
            for _ in 0..2 + pick(7) {
                let mut word = || {
                    words += 1;
                    format!("«{words}»")
                };
                let (first, last) = (word(), word());
                let mut link = |own_id: bool| {
                    let target = FILES[pick(3)];
                    let target = if target == file && pick(4) > 0 {
                        ""
                    } else {
                        target
                    };
                    let id = ["x", "y", "z", "r1", "r2", "none"][pick(6)];
                    let own = if own_id && pick(2) == 0 {
                        format!(r#" id="{}""#, ["r1", "r2", "x"][pick(3)])
                    } else {
                        String::new()
                    };
                    (own, format!("{target}#{id}"))
                };
                let (own, href) = link(true);
                let (_, back) = link(false);
                let id = ["", r#" id="x""#, r#" id="y""#, r#" id="z""#][pick(4)];
                let number = 1 + pick(2);
                let reference = match pick(5) {
                    0 => format!(r##"<a{own} epub:type="noteref" href="{href}">{number}</a>"##),
                    1 => format!(r##"<sup><a{own} href="{href}">{number}</a></sup>"##),
                    2 => format!(r##" <a{own} href="{href}">[{number}]</a>"##),
                    3 => format!(r##" more <a{own} href="{href}">{number}</a>"##),
                    _ => String::new(),
                };
                let image = if pick(8) == 0 {
                    images += 1;
                    r#"<img src="fig.png" alt=""/>"#
                } else {
                    ""
                };
                if !image.is_empty() && file == FILES[2] {
                    pictured.push(words - 1);
                }
                let sign = ["↩", "Back", "return"][pick(3)];
                body += &match pick(9) {
                    0 | 1 => format!("<p{id}>{first}{reference} {last}{image}.</p>"),
                    2 => format!("<p{id}>{reference} {first}{image} {last}.</p>"),
                    3 => format!(
                        r##"<aside epub:type="footnote"{id}><p>{number}. {first}{image}{reference} {last} <a href="{back}">{sign}</a></p></aside>"##
                    ),
                    kind @ 4..=6 => {
                        inferred.extend([first.clone(), last.clone()]);
                        let class = if kind == 4 {
                            r#" class="footnote""#
                        } else {
                            ""
                        };
                        if pick(2) == 0 {
                            format!(
                                r##"<p{class}{id}><a href="{back}">{number}</a> {first}{image}{reference} {last}.</p>"##
                            )
                        } else {
                            format!(
                                r##"<p{class}{id}>{number}. {first}{reference} {last}{image} [<a href="{back}">{sign}</a>].</p>"##
                            )
                        }
                    }
                    7 => {
                        let level = 1 + pick(3);
                        headings.extend([first.clone(), last.clone()]);
                        format!("<h{level}{id}>{first}{reference} {last}{image}</h{level}>")
                    }
                    _ => {
                        words -= 2;
                        if !image.is_empty() {
                            images -= 1;
                            pictured.pop();
                        }
                        let level = 1 + pick(3);
                        format!("<hr/><h{level}{id}>Notes</h{level}>")
                    }
                };
            }
            docs.push(body);
        }
        let files: Vec<(&str, &str)> = FILES
            .into_iter()
            .zip(docs.iter().map(String::as_str))
            .collect();
        // All three files in the reading order, and then the last one outside it.
        for in_order in [3, 2] {
            let book = format!("book {seed}, {in_order} files in order: {docs:#?}");
            let work = import_book_with(&files[..in_order], &files[in_order..]);
            let printed = Printed::read(&work);
            let (words_in_order, images_in_order) = if in_order == 3 {
                (words, images)
            } else {
                before_last
            };
            for number in 1..=words {
                let word = number.to_string();
                let in_text = printed.in_text.get(&word).copied().unwrap_or(0);
                let in_notes = printed.in_notes.get(&word).copied().unwrap_or(0);
                let quoted = format!("«{word}»");
                // A heading can also move into the title of its chapter.
                let is_printed =
                    in_text + in_notes > 0 || work.tree.iter().any(|n| n.title.contains(&quoted));
                assert!(
                    is_printed
                        || number > words_in_order
                        || (headings.contains(&quoted) && note_decisions(&work).1 > 0),
                    "lost {word} of {book}"
                );
                assert!(in_text <= 1, "repeated {word} of {book}");
                assert!(
                    in_text == 0 || in_notes == 0 || !inferred.contains(&quoted),
                    "printed {word} in the text and in a note of {book}"
                );
            }
            // A picture outside the reading order comes with the words of its note.
            let brought = |word: &&usize| {
                **word > words_in_order && printed.in_text.contains_key(&word.to_string())
            };
            let brought = pictured.iter().filter(brought).count();
            outside += brought;
            assert_eq!(printed.images, images_in_order + brought, "{book}");
        }
    }
    assert!(outside > 20, "{outside} notes printed after the book");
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
