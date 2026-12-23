//! Paragraphs in a `QuireGenerated*` style. A book layout adds them around the manuscript, so
//! nothing in them may reach the book, and no damage in them may cost it the text beside them.

use quire_core::diagnostics::WarningDetail;
use quire_core::export::docx::style_names::{CONTENTS_ENTRIES, DIVIDERS, GENERATED};
use quire_core::importer::budget::MAX_IMPORT_XML_ELEMENTS;
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{Block, NodeKind, PageDirection, Work};
use quire_core::policy::MAX_NESTING_DEPTH;
use quire_import_docx::DocxImporter;

use super::{
    DocxBuilder, TRANS_COMMENTS_REL, TRANS_CORE_REL, TRANS_ENDNOTES_REL, TRANS_FOOTER_REL,
    TRANS_FOOTNOTES_REL, TRANS_HEADER_REL, TRANS_HYPERLINK_REL, TRANS_IMAGE_REL, collect_plain,
    picture_run, standard_styles_xml, tiny_png,
};

/// A generated style as Quire writes it, one whose ID Word changed but whose name it kept, and a
/// style of the writer's that is only based on one.
const STYLES: &str = r#"
    <w:style w:type="paragraph" w:customStyle="1" w:styleId="QuireGeneratedTitle">
      <w:name w:val="QuireGeneratedTitle"/>
    </w:style>
    <w:style w:type="paragraph" w:customStyle="1" w:styleId="a7">
      <w:name w:val="Quire Generated Added"/>
    </w:style>
    <w:style w:type="paragraph" w:customStyle="1" w:styleId="MyMotto">
      <w:name w:val="My Motto"/><w:basedOn w:val="QuireGeneratedTitle"/>
    </w:style>"#;

const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#;
const SEPARATE: &str = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn instruction(text: &str) -> String {
    format!(r#"<w:r><w:instrText xml:space="preserve"> {text} </w:instrText></w:r>"#)
}

/// A tracked insertion of `content`.
fn inserted(content: &str) -> String {
    format!(r#"<w:ins w:id="7" w:author="ed">{content}</w:ins>"#)
}

fn styled(style: &str, content: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{content}</w:p>"#)
}

fn prose(text: &str) -> String {
    format!("<w:p>{}</w:p>", run(text))
}

fn package(body: &str) -> Vec<u8> {
    let mut builder = DocxBuilder::new();
    builder.set_styles(&format!("{}{STYLES}", standard_styles_xml()));
    builder.add_entry("word/media/plate.png", tiny_png());
    builder.add_doc_rel("rPlate", TRANS_IMAGE_REL, "media/plate.png", false);
    builder.add_doc_rel("rLink", TRANS_HYPERLINK_REL, "https://example.com/", true);
    builder.add_doc_rel("rNotes", TRANS_FOOTNOTES_REL, "footnotes.xml", false);
    builder.add_entry(
        "word/footnotes.xml",
        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:footnote w:id="2"><w:p><w:r><w:t>A note.</w:t></w:r></w:p></w:footnote>
        </w:footnotes>"#,
    );
    builder.build_with_body(body)
}

fn import(body: &str) -> Work {
    DocxImporter
        .import(&package(body))
        .expect("import a document with generated paragraphs")
}

/// Imports a paragraph with a footnote and an endnote that hold `note` and `endnote`.
fn import_notes(styles: &str, note: &str, endnote: &str) -> Work {
    let mut builder = DocxBuilder::new();
    builder.set_styles(&format!("{}{styles}", standard_styles_xml()));
    for (id, ty, kind, content) in [
        ("rNotes", TRANS_FOOTNOTES_REL, "footnote", note),
        ("rEnds", TRANS_ENDNOTES_REL, "endnote", endnote),
    ] {
        builder.add_doc_rel(id, ty, &format!("{kind}s.xml"), false);
        builder.add_entry(
            &format!("word/{kind}s.xml"),
            format!(
                r#"<w:{kind}s xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:{kind} w:id="2">{content}</w:{kind}></w:{kind}s>"#
            ),
        );
    }
    let body = format!(
        r#"<w:p>{}<w:r><w:footnoteReference w:id="2"/></w:r>{}<w:r><w:endnoteReference w:id="2"/></w:r></w:p>"#,
        run("One"),
        run(" two")
    );
    DocxImporter
        .import(&builder.build_with_body(&body))
        .expect("import a document with notes")
}

/// The whole book that a file gives, and the warnings with it.
fn book(work: &Work) -> String {
    format!(
        "{:#?}\n{:#?}\n{:#?}\n{} pictures",
        work.tree,
        work.import_warnings,
        work.structured_import_warnings,
        work.assets.len()
    )
}

fn paragraphs(work: &Work) -> Vec<String> {
    work.tree
        .iter()
        .flat_map(|node| &node.blocks)
        .map(|block| match block {
            Block::Paragraph { content, .. } => collect_plain(content),
            other => panic!("expected a paragraph: {other:?}"),
        })
        .collect()
}

#[test]
fn docx_generated_paragraphs_leave_no_trace_in_the_book() {
    let title = styled("Heading1", &run("Landfall"));
    let first = prose("The boat came in at dawn.");
    let last = prose("Nobody met it.");
    let clean = import(&format!("{title}{first}{last}"));
    assert_eq!(clean.tree.len(), 1);

    let contents = [
        ("nothing", String::new()),
        ("text", run("A Tale of the Sea")),
        ("a picture", picture_run("rPlate")),
        ("a picture that is missing", picture_run("rNowhere")),
        (
            "a note",
            r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#.into(),
        ),
        (
            "a note that is missing",
            r#"<w:r><w:footnoteReference w:id="99"/></w:r>"#.into(),
        ),
        (
            "a link",
            format!(r#"<w:hyperlink r:id="rLink">{}</w:hyperlink>"#, run("Site")),
        ),
        (
            "a simple field",
            format!(
                r#"<w:fldSimple w:instr=" PAGE ">{}</w:fldSimple>"#,
                run("7")
            ),
        ),
        (
            "a complex field",
            format!(
                "{BEGIN}{}{SEPARATE}{}{END}",
                instruction(r#"STYLEREF "QuireChapter""#),
                run("Landfall")
            ),
        ),
        (
            "an equation",
            "<m:oMath><m:r><m:t>x+1</m:t></m:r></m:oMath>".into(),
        ),
        (
            "a tracked change",
            format!(
                r#"<w:ins w:id="1" w:author="ed">{}</w:ins><w:del w:id="2" w:author="ed"><w:r><w:delText>Gone</w:delText></w:r></w:del>"#,
                run("Added")
            ),
        ),
        (
            "hidden text",
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>"#.into(),
        ),
        (
            "a page break",
            format!(r#"<w:r><w:br w:type="page"/></w:r>{}"#, run("After")),
        ),
        (
            "a text box",
            format!(
                r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wps:wsp><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx></wps:wsp></w:drawing></mc:Choice></mc:AlternateContent></w:r>"#,
                prose("In a box")
            ),
        ),
    ];
    // The last ID is in no style sheet: a file can lose its styles.
    for style in ["QuireGeneratedTitle", "a7", "QuireGeneratedAdded"] {
        for (what, content) in &contents {
            let extra = styled(style, content);
            for (place, body) in [
                ("before the book", format!("{extra}{title}{first}{last}")),
                ("above the text", format!("{title}{extra}{first}{last}")),
                ("in the text", format!("{title}{first}{extra}{last}")),
                ("after the book", format!("{title}{first}{last}{extra}")),
            ] {
                let read = import(&body);
                assert_eq!(book(&read), book(&clean), "{what} in {style}, {place}");
            }
        }
    }
}

#[test]
fn docx_a_style_based_on_a_generated_one_is_the_writers_own() {
    let work = import(&format!(
        "{}{}{}",
        styled("QuireGeneratedTitle", &run("The Book")),
        styled("MyMotto", &run("Hold fast.")),
        prose("The boat came in at dawn."),
    ));
    assert_eq!(
        paragraphs(&work),
        ["Hold fast.", "The boat came in at dawn."]
    );
}

#[test]
fn docx_broken_fields_in_generated_paragraphs_never_hide_the_text_after_them() {
    let toc = instruction(r#"TOC \o "1-3" \h \z \u"#);
    let broken = [
        ("a field without an end", format!("{BEGIN}{toc}{SEPARATE}")),
        ("a field that only begins", BEGIN.to_string()),
        ("an end without a field", END.repeat(3)),
        ("a separator without a field", SEPARATE.to_string()),
        ("an instruction without a field", toc.clone()),
        ("fields in fields", format!("{BEGIN}{toc}").repeat(40)),
        (
            "more ends than fields",
            format!("{BEGIN}{toc}{SEPARATE}{}", END.repeat(40)),
        ),
        (
            "a field of an unknown kind",
            r#"<w:r><w:fldChar w:fldCharType="sideways"/><w:fldChar/></w:r>"#.to_string(),
        ),
    ];
    let (before, after) = (prose("Before."), prose("After."));
    let clean = import(&format!("{before}{after}"));
    assert_eq!(paragraphs(&clean), ["Before.", "After."]);
    for (what, content) in &broken {
        let extra = styled("QuireGeneratedToc", content);
        let work = import(&format!("{before}{extra}{after}"));
        assert_eq!(book(&work), book(&clean), "{what}");
    }
}

/// The line of a chapter in a contents list, with the number of its page in a field of its own.
fn entry(text: &str, page: &str) -> String {
    format!(
        r#"<w:hyperlink w:anchor="_Toc1">{}{BEGIN}{}{SEPARATE}{}{END}</w:hyperlink>"#,
        run(text),
        instruction(r#"PAGEREF _Toc1 \h"#),
        run(page)
    )
}

/// How the field of a contents list starts, up to its first line.
fn contents_field() -> String {
    format!(
        "{BEGIN}{}{SEPARATE}",
        instruction(r#"TOC \o "1-3" \h \z \u"#)
    )
}

fn harbour_chapter() -> String {
    format!(
        "{}{}",
        styled("Heading1", &run("Landfall")),
        prose("The boat came in at dawn.")
    )
}

/// Word gives the lines of the contents its own `TOC 1` style when it updates them. It can update
/// all of them or only some, and the paragraph that closes the field keeps the style of Quire's.
#[test]
fn docx_contents_that_word_updated_stay_out_of_the_book_and_its_warnings() {
    let chapter = harbour_chapter();
    let clean = import(&chapter);
    assert_eq!(paragraphs(&clean), ["The boat came in at dawn."]);

    let (own, words) = ("QuireGeneratedToc1", "TOC1");
    for styles in [
        [own, own, own],
        [words, words, words],
        [own, words, own],
        [words, own, words],
        [own, words, words],
        [words, own, own],
    ] {
        let list = [
            styled("QuireGeneratedToc", &run("Contents")),
            styled(
                styles[0],
                &format!("{}{}", contents_field(), entry("Landfall", "5")),
            ),
            styled(styles[1], &entry("The Harbour", "19")),
            styled(styles[2], &entry("The Hill", "31")),
            styled("QuireGeneratedPageBreak", END),
        ]
        .concat();
        for body in [format!("{list}{chapter}"), format!("{chapter}{list}")] {
            assert_eq!(book(&import(&body)), book(&clean), "{styles:?}");
        }
    }
}

/// Every text that has fields of its own: the body and a note of either kind, a table cell in each,
/// and the cell of a table in a cell. The cell and the note before each hold something too, so
/// nothing can come over from there.
fn in_every_text(content: &str) -> [(&'static str, Work); 8] {
    let cells = table(&[content, &prose("Next.")]);
    let nested = table(&[&format!("{cells}{}", prose("Last."))]);
    let own = prose("A note.");
    let above = |table: &str| format!("{table}{}", prose("Below the table."));
    [
        ("the body", import(content)),
        ("a cell", import(&above(&cells))),
        ("a table in a cell", import(&above(&nested))),
        ("a footnote", import_notes(STYLES, content, &own)),
        ("an endnote", import_notes(STYLES, &own, content)),
        (
            "a cell in a footnote",
            import_notes(STYLES, &above(&cells), &own),
        ),
        (
            "a cell in an endnote",
            import_notes(STYLES, &own, &above(&cells)),
        ),
        (
            "a table in a cell in a footnote",
            import_notes(STYLES, &above(&nested), &own),
        ),
    ]
}

/// Asserts that `with` gives the same book as `without` it, wherever they stand.
fn assert_same_book(with: &str, without: &str, what: &str) {
    for ((place, read), (_, clean)) in in_every_text(with).iter().zip(&in_every_text(without)) {
        assert_eq!(book(read), book(clean), "{what} in {place}");
    }
}

/// Contents lists as Quire writes them, Word saves them and Word updates them, each with its title.
/// The fields in a line can end in a later line. The paragraphs come apart, the last one with the
/// end of the list.
fn generated_lists() -> Vec<(String, Vec<String>)> {
    let link = instruction(r#"HYPERLINK \l "_Toc1""#);
    let page = instruction(r#"PAGEREF _Toc1 \h"#);
    let nested = |depth: usize| format!("{BEGIN}{link}{SEPARATE}").repeat(depth);
    let lines = [
        (
            "one line",
            vec![format!("{}{}", contents_field(), entry("Landfall", "5"))],
        ),
        (
            "whole lines",
            vec![
                format!("{}{}", contents_field(), entry("Landfall", "5")),
                entry("The Harbour", "19"),
                String::new(),
            ],
        ),
        (
            "a link over two lines",
            vec![
                format!("{}{}{}", contents_field(), nested(1), run("Landfall")),
                format!("{}{END}{}", run("and after"), entry("The Harbour", "19")),
                entry("The Hill", "31"),
            ],
        ),
        (
            "a page number over two lines",
            vec![
                format!("{}{}{BEGIN}{page}", contents_field(), run("Landfall")),
                format!("{SEPARATE}{}{END}", run("5")),
                entry("The Harbour", "19"),
            ],
        ),
        (
            "more fields in one another than are followed",
            vec![
                format!("{}{}{}", contents_field(), nested(40), run("Landfall")),
                format!("{}{}", run("still a link"), END.repeat(40)),
                entry("The Harbour", "19"),
            ],
        ),
        (
            "tracked changes",
            vec![
                format!(
                    r#"<w:ins w:id="1" w:author="ed">{}{}</w:ins>"#,
                    contents_field(),
                    run("Landfall")
                ),
                format!(
                    r#"<w:del w:id="2" w:author="ed"><w:r><w:delText>4</w:delText></w:r></w:del><w:ins w:id="3" w:author="ed">{}</w:ins>"#,
                    run("5")
                ),
            ],
        ),
        (
            "a link to another place",
            vec![format!(
                r#"{}<w:hyperlink r:id="rLink">{}</w:hyperlink><w:fldSimple w:instr=" PAGE ">{}</w:fldSimple>"#,
                contents_field(),
                run("Landfall"),
                run("5")
            )],
        ),
    ];
    let mut lists = Vec::new();
    for (what, lines) in lines {
        for style in ["QuireGeneratedToc1", "TOC1"] {
            let mut list = vec![styled("QuireGeneratedToc", &run("Contents"))];
            list.extend(lines.iter().map(|line| styled(style, line)));
            lists.push((format!("{what} in {style}"), list));
        }
    }
    lists
}

#[test]
fn docx_a_generated_contents_list_ends_with_its_field_in_every_text() {
    let line = |content: &str| styled("TOC1", content);
    let after = [
        prose("The boat came in at dawn."),
        // Word's contents styles hold the text of the writer too.
        line(&run("A line of the writer")),
        format!("{}{}", line(&run("One line")), prose("and another")),
    ];
    for (what, list) in generated_lists() {
        let list = format!(
            "{}{}",
            list.concat(),
            styled("QuireGeneratedPageBreak", END)
        );
        for after in &after {
            assert_same_book(&format!("{list}{after}"), after, &what);
        }
    }
}

/// The parts of the field can stand in paragraphs of their own, each in either style of a line. What
/// the field is comes with its instruction, wherever its beginning is.
#[test]
fn docx_a_generated_contents_list_can_begin_lines_before_its_instruction() {
    let instr = |text: &str| format!(r#"<w:r><w:instrText>{text}</w:instrText></w:r>"#);
    let entry = entry("Landfall", "5");
    let toc = instruction(r#"TOC \o "1-3""#);
    let named = format!("{toc}{SEPARATE}{entry}");
    let parts: [(&str, Vec<String>); 6] = [
        (
            "an empty line first",
            vec![String::new(), format!("{BEGIN}{named}")],
        ),
        ("the beginning alone", vec![BEGIN.into(), named.clone()]),
        (
            "every part alone",
            vec![
                BEGIN.into(),
                toc.clone(),
                SEPARATE.into(),
                entry.clone(),
                entry.clone(),
            ],
        ),
        (
            "empty lines",
            vec![BEGIN.into(), String::new(), named.clone(), String::new()],
        ),
        (
            "an instruction in pieces",
            vec![
                BEGIN.into(),
                instr("  "),
                instr(" T"),
                format!("{}{SEPARATE}{entry}", instr("OC \\h")),
            ],
        ),
        (
            "a beginning without an end before it",
            vec![BEGIN.into(), format!("{BEGIN}{named}")],
        ),
    ];
    let own_line = styled("TOC1", &run("A line of the writer"));
    let prose = prose("The boat came in at dawn.");
    let after = [prose.clone(), format!("{prose}{own_line}")];
    for (what, lines) in &parts {
        for styles in [
            ["TOC1", "TOC1"],
            ["QuireGeneratedToc1", "TOC1"],
            ["TOC1", "QuireGeneratedToc1"],
            ["QuireGeneratedToc1", "QuireGeneratedToc1"],
        ] {
            let mut list = styled("QuireGeneratedToc", &run("Contents"));
            for (line, style) in lines.iter().zip(styles.iter().cycle()) {
                list.push_str(&styled(style, line));
            }
            let what = format!("{what} in {styles:?}");
            let end = styled("TOC1", END);
            for after in &after {
                assert_same_book(&format!("{list}{after}"), after, &what);
                assert_same_book(&format!("{list}{end}{after}"), after, &what);
            }
        }
    }

    // A field that never gets an instruction is no list, and hides nothing.
    let title = styled("QuireGeneratedToc", &run("Contents"));
    for begin in [
        styled("TOC1", BEGIN),
        styled("QuireGeneratedToc1", BEGIN),
        styled("TOC1", &BEGIN.repeat(40)),
    ] {
        for after in [&prose, &format!("{own_line}{prose}")] {
            assert_same_book(&format!("{title}{begin}{after}"), after, "a beginning only");
        }
    }
}

/// `parts`, joined into one line or more in every way that keeps their order.
fn split_over_lines(parts: &[String]) -> Vec<Vec<String>> {
    (0..1_usize << (parts.len() - 1))
        .map(|breaks| {
            let mut lines = vec![parts[0].clone()];
            for (at, part) in parts[1..].iter().enumerate() {
                if breaks >> at & 1 == 1 {
                    lines.push(part.clone());
                } else {
                    lines.last_mut().expect("a line").push_str(part);
                }
            }
            lines
        })
        .collect()
}

/// `lines` in paragraphs that take `styles` in turn.
fn styled_in_turn(styles: &[&str], lines: &[String]) -> String {
    (lines.iter().zip(styles.iter().cycle()))
        .map(|(line, style)| styled(style, line))
        .collect()
}

/// An instruction in pieces, one for each of `letters`, written in one of the ways of XML.
fn letter_by_letter(letters: &str, write: fn(char) -> String) -> Vec<String> {
    let piece = |c| format!("<w:r><w:instrText>{}</w:instrText></w:r>", write(c));
    letters.chars().map(piece).collect()
}

const WAYS_TO_WRITE_A_LETTER: [fn(char) -> String; 3] = [
    |c| c.to_string(),
    |c| format!("&#{};", u32::from(c)),
    |c| format!("<![CDATA[{c}]]>"),
];

/// The name of the field can come apart anywhere, over paragraphs of either style. The tracked
/// changes around its beginning are Quire's with it.
#[test]
fn docx_a_generated_contents_list_is_known_however_its_name_is_split() {
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let after = format!(
        "{}{}",
        prose("The boat came in at dawn."),
        styled("TOC1", &run("A line of the writer"))
    );
    for write in WAYS_TO_WRITE_A_LETTER {
        let mut parts = vec![inserted(BEGIN)];
        parts.extend(letter_by_letter("TOC", write));
        parts.push(format!("{SEPARATE}{}", entry("Landfall", "5")));
        for lines in split_over_lines(&parts) {
            for styles in [
                ["TOC1", "TOC1"],
                ["QuireGeneratedToc1", "TOC1"],
                ["TOC1", "QuireGeneratedToc1"],
                ["QuireGeneratedToc1", "QuireGeneratedToc1"],
            ] {
                let list = styled_in_turn(&styles, &lines);
                for end in [String::new(), styled("TOC1", END)] {
                    let with = format!("{title}{list}{end}{after}");
                    assert_same_book(&with, &after, &format!("{styles:?}: {lines:?}"));
                }
            }
        }
    }
}

/// A field whose name only starts like that of a contents list is the writer's from its beginning,
/// with the tracked changes around it. The whole of that name can be such a start too.
#[test]
fn docx_a_field_that_is_no_contents_list_is_the_writers_however_its_name_is_split() {
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let after = prose("The boat came in at dawn.");
    let assert_is_the_writers = |name: &str, lines: &[String]| {
        let own = format!("{}{after}", styled_in_turn(&["TOC1"], lines));
        let work = import(&format!("{title}{own}"));
        assert_eq!(book(&work), book(&import(&own)), "{name}: {lines:?}");
    };
    for name in [
        "T", "TO", "TC", "TOA", "TITLE", "QUOTE", "PAGE", "TOCX", "TOC1", "TOC_",
    ] {
        let result = format!("{SEPARATE}{}{END}", run("Landfall"));
        for write in WAYS_TO_WRITE_A_LETTER {
            let mut parts = vec![inserted(BEGIN)];
            parts.extend(letter_by_letter(name, write));
            parts.push(result.clone());
            for lines in split_over_lines(&parts) {
                assert_is_the_writers(name, &lines);
            }
            // The letters of one instruction can be written in different ways too.
            for at in 0..name.len() {
                let written: String = name[at..].chars().map(write).collect();
                let instr = format!("<w:instrText>{}{written}</w:instrText>", &name[..at]);
                let line = format!("{}<w:r>{instr}</w:r>{result}", inserted(BEGIN));
                assert_is_the_writers(name, &[line]);
            }
        }
    }
}

/// The tracked changes around the start of a generated list are Quire's. Those that come before it in
/// its line, or in a line above it, are the writer's, whatever they are around.
#[test]
fn docx_a_tracked_change_before_a_generated_list_is_reported() {
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let list = format!(
        "{}{}{END}",
        inserted(&contents_field()),
        entry("Landfall", "5")
    );
    let typed = |element: &str| inserted(&format!("<w:r><w:{element}/></w:r>"));
    let instr = |text: &str| format!(r#"<w:r><w:instrText>{text}</w:instrText></w:r>"#);
    let xe = format!("{BEGIN}{}", instr("XE "));
    let harbour = instr("\"Harbour\"");
    let quote = format!("{BEGIN}{}", instr("QUOTE"));
    let deleted = r#"<w:del w:id="8" w:author="ed"><w:r><w:delInstrText>"Port"</w:delInstrText></w:r></w:del>"#;
    // Words come before the first ones, and the others show nothing at all.
    let among_words = [
        ("spaces", inserted(&run(" "))),
        ("a tab", typed("tab")),
        ("a line break", typed("br")),
        ("a carriage return", typed("cr")),
        ("a soft hyphen", typed("softHyphen")),
        (
            "the separator of a field",
            format!("{quote}{}{}{END}", inserted(SEPARATE), run("Said")),
        ),
        (
            "the end of a field with words",
            format!("{quote}{SEPARATE}{}{}", run("Said"), inserted(END)),
        ),
    ];
    let without_words = [
        (
            "a part of an instruction",
            format!("{xe}{}{END}", inserted(&harbour)),
        ),
        (
            "nothing, in an instruction",
            format!("{xe}{}{harbour}{END}", inserted("")),
        ),
        (
            "words that an instruction lost",
            format!("{xe}{deleted}{harbour}{END}"),
        ),
        (
            "the end of a field",
            format!("{xe}{harbour}{}", inserted(END)),
        ),
    ];
    let after = run(" After");
    let prose = prose("The boat came in at dawn.");
    let in_words = among_words.map(|(what, own)| (what, format!("{}{own}", run("Before"))));
    for (what, own) in in_words.iter().chain(&without_words) {
        let clean = styled("TOC1", &format!("{own}{after}"));
        for (place, work) in in_every_text(&clean) {
            let warnings = &work.structured_import_warnings;
            assert!(
                (warnings.iter()).any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::DocxTrackChangesResolved { .. })
                )),
                "{what} in {place}: {warnings:?}"
            );
        }
        let with = styled("TOC1", &format!("{own}{list}{after}"));
        assert_same_book(&format!("{title}{with}"), &clean, what);
    }
    for (what, own) in &without_words {
        let own = styled("TOC1", own);
        let with = format!("{title}{own}{}{prose}", styled("TOC1", &list));
        let in_lines = format!("{what}, in a line above");
        assert_same_book(&with, &format!("{own}{prose}"), &in_lines);
    }
    // Nothing above the title belongs to the list, also where a field that lost its end came first.
    let begun = styled("QuireGeneratedToc1", BEGIN);
    let own = styled("TOC1", &typed("tab"));
    let with = format!("{begun}{own}{title}{}{prose}", styled("TOC1", &list));
    assert_same_book(&with, &format!("{own}{prose}"), "a tab above the title");
}

/// A field of Quire's can come apart over its paragraphs inside one of the writer's, which goes on to
/// an end of its own. The end that a field of Quire's lost is not taken from the writer's.
#[test]
fn docx_a_generated_field_inside_one_of_the_writers_leaves_that_one_as_it_is() {
    let child = [
        BEGIN.to_string(),
        instruction("PAGE"),
        SEPARATE.to_string(),
        run("7"),
        END.to_string(),
    ];
    let mut whole: Vec<String> = split_over_lines(&child)
        .iter()
        .map(|lines| styled_in_turn(&["QuireGeneratedToc1"], lines))
        .collect();
    // An empty paragraph and the end of a section can come between the parts.
    let section = r#"<w:pPr><w:pStyle w:val="QuireGeneratedPageBreak"/><w:sectPr/></w:pPr>"#;
    let in_sections = child
        .each_ref()
        .map(|part| format!("<w:p>{section}{part}</w:p>"));
    whole.push(in_sections.concat());
    let in_lines = child
        .each_ref()
        .map(|part| styled("QuireGeneratedToc1", part));
    whole.push(in_lines.join("<w:p/>"));
    // Word can take a line over with the end of the field in it.
    whole.push(format!(
        "{}{}",
        styled("QuireGeneratedToc1", &child[..4].concat()),
        styled("TOC1", END)
    ));
    let broken: Vec<String> = (1..child.len())
        .flat_map(|parts| split_over_lines(&child[..parts]))
        .map(|lines| styled_in_turn(&["QuireGeneratedToc1"], &lines))
        .collect();
    let lists: Vec<String> = generated_lists()
        .iter()
        .map(|(_, list)| {
            format!(
                "{}{}",
                list.concat(),
                styled("QuireGeneratedPageBreak", END)
            )
        })
        .collect();

    for (outer, is_hidden) in [("INDEX", true), ("QUOTE", false)] {
        let parts = [
            BEGIN.to_string(),
            instruction(outer),
            SEPARATE.to_string(),
            run("Boat, 7"),
            format!("{END}{}", run(" It came in at dawn.")),
        ];
        for style in ["Normal", "TOC1"] {
            // What Quire generated can stand between any two parts of the field.
            for at in 1..parts.len() {
                let before = styled(style, &parts[..at].concat());
                let after = format!("{}{}", styled(style, &parts[at..].concat()), prose("Kept."));
                let clean = format!("{before}{after}");
                for (place, work) in in_every_text(&clean) {
                    let text = format!("{:?}", work.tree);
                    let what = format!("{outer} in {place}: {text}");
                    assert_eq!(text.contains("Boat, 7"), !is_hidden, "{what}");
                    assert!(text.contains("It came in at dawn."), "{what}");
                }
                let mut inside = whole.clone();
                // No list starts in an instruction.
                if at >= 3 {
                    inside.extend(lists.clone());
                }
                // Nothing tells whose end comes first in a line that Word may have taken over.
                if at < 4 || style == "Normal" {
                    inside.extend(broken.clone());
                }
                for inside in inside {
                    let what = format!("{outer} in {style} at {at}: {inside}");
                    assert_same_book(&format!("{before}{inside}{after}"), &clean, &what);
                }
            }
        }
    }
}

/// The list that Quire starts under its title is known, whatever fields without an end came before.
#[test]
fn docx_broken_generated_fields_leave_room_for_the_list_after_them() {
    let page = format!("{BEGIN}{}{SEPARATE}{}", instruction("PAGE"), run("7"));
    let list = [
        styled("QuireGeneratedToc", &run("Contents")),
        styled(
            "TOC1",
            &format!("{}{}", contents_field(), entry("Landfall", "5")),
        ),
        styled("TOC1", &format!("{}{END}", entry("The Hill", "31"))),
    ]
    .concat();
    let after = format!("{}{}", styled("TOC1", &run("Own line")), prose("Dawn."));
    for (broken, count) in [(BEGIN, 1), (BEGIN, 40), (&page, 1), (&page, 40)] {
        let fields = styled("QuireGeneratedTitle", broken).repeat(count);
        let what = format!("{count} of {broken}");
        assert_same_book(&format!("{fields}{list}{after}"), &after, &what);
    }
}

/// Quire's fields begin in Quire's paragraphs. One that lost its end is over with them, whatever it
/// is and wherever its parts stand.
#[test]
fn docx_a_field_that_begins_in_a_generated_paragraph_never_runs_into_the_manuscript() {
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let page = format!("{BEGIN}{}{SEPARATE}{}{END}", instruction("PAGE"), run("7"));
    let own_line = styled("TOC1", &run("A line of the writer"));
    let after = [
        prose("The boat came in at dawn."),
        format!("<w:p>{}{page}{}</w:p>", run("On "), run(" it goes.")),
        format!("<w:p>{page}</w:p>{own_line}"),
        format!("{}<w:p>{page}</w:p>{own_line}", prose("Dawn.")),
        own_line.clone(),
    ];
    for name in [
        "PAGE",
        "NUMPAGES",
        "INDEX",
        "QUOTE",
        "HYPERLINK",
        "T",
        "TITLE",
    ] {
        let parts = [
            BEGIN.to_string(),
            instruction(name),
            SEPARATE.to_string(),
            run("7"),
        ];
        for lines in split_over_lines(&parts) {
            let generated = styled_in_turn(&["QuireGeneratedToc1"], &lines);
            let mut fields = vec![format!("{title}{generated}"), generated.clone()];
            // Under the title of the contents it can begin in a line that Word updated, where
            // nothing tells whose it is.
            if lines[0] == BEGIN {
                let borrowed = generated.replacen("QuireGeneratedToc1", "TOC1", 1);
                fields.push(format!("{title}{borrowed}"));
            }
            for field in &fields {
                for after in &after {
                    let what = format!("{name}: {lines:?}");
                    assert_same_book(&format!("{field}{after}"), after, &what);
                }
            }
        }
    }
}

/// The first thing of the writer's ends a list that lost its end, also when the book gets nothing of
/// it. The lines after it are the writer's again.
#[test]
fn docx_whatever_the_writer_has_in_a_paragraph_ends_a_broken_generated_list() {
    let own_line = styled("TOC1", &run("A line of the writer"));
    let complex =
        |instr: &str, result: &str| format!("{BEGIN}{}{SEPARATE}{result}{END}", instruction(instr));
    for (what, content) in [
        (
            "an empty simple field",
            r#"<w:fldSimple w:instr="PAGE"/>"#.to_string(),
        ),
        (
            "a simple field",
            format!(r#"<w:fldSimple w:instr="PAGE">{}</w:fldSimple>"#, run("7")),
        ),
        (
            "a simple field that stays",
            format!(
                r#"<w:fldSimple w:instr="QUOTE">{}</w:fldSimple>"#,
                run("Said")
            ),
        ),
        ("a field", complex("PAGE", &run("7"))),
        ("a field without a result", complex("XE", "")),
        (
            "hidden text",
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>"#.to_string(),
        ),
        (
            "a deletion",
            r#"<w:del w:id="2" w:author="ed"><w:r><w:delText>Gone</w:delText></w:r></w:del>"#
                .to_string(),
        ),
        ("a picture that is missing", picture_run("rNowhere")),
        (
            "a note that is missing",
            r#"<w:r><w:footnoteReference w:id="99"/></w:r>"#.to_string(),
        ),
        (
            "a letter that no font shows",
            r#"<w:r><w:sym w:font="Runes" w:char="F041"/></w:r>"#.to_string(),
        ),
    ] {
        let after = format!("<w:p>{content}</w:p>{own_line}");
        for (list, lines) in generated_lists() {
            let list_in = format!("{what} after {list}");
            assert_same_book(&format!("{}{after}", lines.concat()), &after, &list_in);
        }
        // A list that nothing has named yet is over too.
        let begun = format!(
            "{}{}",
            styled("QuireGeneratedToc", &run("Contents")),
            styled("QuireGeneratedToc1", BEGIN)
        );
        let own_list = styled(
            "TOC1",
            &format!("{}{}{END}", contents_field(), entry("Landfall", "5")),
        );
        let after = format!("{after}{own_list}");
        assert_same_book(&format!("{begun}{after}"), &after, what);
    }
}

/// An empty paragraph in a style of the manuscript can come between the lines of the list, and the
/// end of the field can stand in one. Neither makes the lines after it the writer's. Spaces and
/// breaks do not fill a paragraph.
#[test]
fn docx_an_empty_paragraph_leaves_a_generated_contents_list_open() {
    let after = prose("The boat came in at dawn.");
    let typed = |element: &str| format!("<w:p><w:r><w:{element}/></w:r></w:p>");
    for empty in [
        "<w:p><w:pPr/></w:p>".to_string(),
        prose(" "),
        typed("tab"),
        typed("br"),
        typed("softHyphen"),
    ] {
        for (what, lines) in generated_lists() {
            let own = empty.repeat(lines.len() - 1);
            assert_same_book(
                &format!("{}<w:p>{END}</w:p>{after}", lines.join(&empty)),
                &format!("{own}{after}"),
                &format!("{what} around {empty}"),
            );
        }
    }
}

/// The fields of a list that lost its end take no room from those of the manuscript.
#[test]
fn docx_the_first_field_after_a_broken_generated_list_is_read_as_any_other() {
    let field = |instr: &str, result: &str| {
        format!(
            "{BEGIN}{}{SEPARATE}{}{END}",
            instruction(instr),
            run(result)
        )
    };
    let link = r#"HYPERLINK "https://example.com/""#;
    let omitted = |work: &Work| {
        (work.structured_import_warnings.iter()).any(|w| {
            matches!(
                w.detail,
                Some(WarningDetail::DocxFieldsOmitted { count: 1 })
            )
        })
    };
    for depth in [0, 30, 31, 32, 33, 40] {
        let nested = format!("{BEGIN}{}{SEPARATE}", instruction(link)).repeat(depth);
        let list = format!(
            "{}{}",
            styled("QuireGeneratedToc", &run("Contents")),
            styled(
                "TOC1",
                &format!("{}{nested}{}", contents_field(), run("Landfall"))
            )
        );
        for (first, kept) in [
            (field("PAGE", "7"), ""),
            (field("QUOTE", "Said the writer"), "Said the writer"),
            (field(link, "The harbour"), "The harbour"),
        ] {
            let after = format!("<w:p>{first}{}</w:p>", run(" and on."));
            let work = import(&format!("{list}{after}"));
            let shown = format!("{kept} and on.");
            assert_eq!(paragraphs(&work), [shown.trim_start()], "{depth}");
            assert_eq!(omitted(&work), kept.is_empty(), "{depth}");
            assert_same_book(
                &format!("{list}{after}"),
                &after,
                &format!("{depth}, {kept}"),
            );
        }
    }
}

/// XML can write the same characters in several ways, and every text reads them alike.
#[test]
fn docx_an_instruction_reads_the_same_however_its_characters_are_written() {
    let written = |instr: &str, result: &str| {
        format!(
            r#"{BEGIN}<w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r>{SEPARATE}{}"#,
            run(result)
        )
    };
    let after = prose("The boat came in at dawn.");
    let title = styled("QuireGeneratedToc", &run("Contents"));
    for toc in [
        "TOC",
        "T&#79;C",
        "&#84;&#x4F;&#x43;",
        "&#32;TOC &#92;o &quot;1-3&quot;",
        "<![CDATA[ TOC ]]>",
        "T<![CDATA[O]]>C",
        "&#32;<!-- . -->T<!-- . -->OC",
    ] {
        let list = format!(
            "{title}{}",
            styled(
                "TOC1",
                &format!(
                    r#"<w:ins w:id="1" w:author="ed">{}</w:ins>"#,
                    written(toc, "Landfall")
                )
            )
        );
        assert_same_book(&format!("{list}{after}"), &after, toc);
    }
    for (plain, other) in [
        ("PAGE", "P&#65;GE"),
        ("INDEX", "<![CDATA[IND]]>&#x45;X"),
        (
            r#"HYPERLINK "a?b&amp;c""#,
            "HYPER&#76;INK&#32;&quot;a?b&amp;c&quot;",
        ),
    ] {
        let in_line = |instr: &str| {
            let field = format!("{}{END}", written(instr, "7"));
            format!("<w:p>{field}{}</w:p>", run(" and on."))
        };
        assert_same_book(&in_line(other), &in_line(plain), other);
    }
    // So does the text beside the fields.
    for (place, read) in in_every_text(&prose("Salt &amp; sail<![CDATA[ & tar]]>&#33;")) {
        let text = format!("{:?}", read.tree);
        assert!(text.contains("Salt & sail & tar!"), "{place}: {text}");
    }
}

/// The field of the list can end in the middle of a line, and the rest of the line is the writer's.
#[test]
fn docx_what_stands_around_a_generated_list_in_its_lines_is_the_writers() {
    let own = [
        ("text", run("A postscript of the writer")),
        ("a picture", picture_run("rPlate")),
        (
            "a note",
            r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#.to_string(),
        ),
        (
            "a link",
            format!(
                r#"<w:hyperlink r:id="rLink">{}</w:hyperlink>"#,
                run("The harbour")
            ),
        ),
        (
            "a tracked change",
            format!(
                r#"<w:ins w:id="7" w:author="ed">{}</w:ins>"#,
                run("Added by the writer")
            ),
        ),
        (
            "a picture in a tracked change",
            format!(
                r#"<w:ins w:id="7" w:author="ed">{}</w:ins>"#,
                picture_run("rPlate")
            ),
        ),
        (
            "a deletion",
            format!(
                r#"{}<w:del w:id="7" w:author="ed"><w:r><w:delText>Gone</w:delText></w:r></w:del>"#,
                run("Kept")
            ),
        ),
        (
            "a field",
            format!(
                "{BEGIN}{}{SEPARATE}{}{END}",
                instruction("QUOTE"),
                run("Said the writer")
            ),
        ),
        (
            "an index entry in a tracked change",
            format!(
                r#"<w:ins w:id="7" w:author="ed">{BEGIN}{}{END}</w:ins>"#,
                instruction(r#"XE "Harbour""#)
            ),
        ),
        (
            "a field that is over, in a tracked change",
            format!(r#"<w:ins w:id="7" w:author="ed">{BEGIN}{END}</w:ins>"#),
        ),
        (
            "a page number in a tracked change",
            format!(
                r#"<w:ins w:id="7" w:author="ed"><w:fldSimple w:instr="PAGE">{}</w:fldSimple></w:ins>"#,
                run("7")
            ),
        ),
        (
            "text and a page number",
            format!(
                "{}{BEGIN}{}{SEPARATE}{}{END}",
                run("Page"),
                instruction("PAGE"),
                run("7")
            ),
        ),
    ];
    let chapter = harbour_chapter();
    for (what, own) in &own {
        let clean = import(&format!("{}{chapter}", styled("TOC1", own)));
        for (list, lines) in generated_lists() {
            let list_in = format!("{what} after {list}");
            let mut lines = lines;
            let last = lines.pop().expect("a line");
            let last = last.replace("QuireGeneratedToc1", "TOC1");
            let last = last.replace("</w:p>", &format!("{END}{own}</w:p>"));
            let read = import(&format!("{}{last}{chapter}", lines.concat()));
            assert_eq!(book(&read), book(&clean), "{list_in}");
        }
        // The field can start in the middle of a line too.
        let title = styled("QuireGeneratedToc", &run("Contents"));
        let first = styled(
            "TOC1",
            &format!("{own}{}{}", contents_field(), entry("Landfall", "5")),
        );
        let last = styled("TOC1", &format!("{}{END}", entry("The Harbour", "19")));
        let read = import(&format!("{title}{first}{last}{chapter}"));
        assert_eq!(book(&read), book(&clean), "{what} before the list");
    }
}

/// The title of a generated list makes nothing after it generated. Only the field of a list does.
#[test]
fn docx_a_line_in_a_contents_style_without_a_contents_field_is_the_writers() {
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let named = format!("{}{SEPARATE}", instruction(r#"TOC \o "1-3""#));
    let tracked = format!(
        r#"<w:ins w:id="1" w:author="ed">{}</w:ins>"#,
        run("Added by the writer")
    );
    let reported = import(&format!(
        "{title}{}",
        styled("TOC1", &format!("{END}{named}{tracked}"))
    ));
    assert_eq!(paragraphs(&reported), ["Added by the writer"]);
    let warnings = &reported.structured_import_warnings;
    assert!(
        (warnings.iter()).any(|w| matches!(
            w.detail,
            Some(WarningDetail::DocxTrackChangesResolved { .. })
        )),
        "{warnings:?}"
    );
    for (what, line) in [
        ("text", run("A line of the writer")),
        ("a line like those of a list", entry("Landfall", "5")),
        (
            "a link in a tracked change",
            format!(
                r#"<w:ins w:id="1" w:author="ed"><w:hyperlink r:id="rLink">{}</w:hyperlink></w:ins>"#,
                run("The harbour")
            ),
        ),
        (
            "the instruction of a field that never begins",
            format!(
                "{}{SEPARATE}{}",
                instruction(r#"TOC \o "1-3""#),
                run("A line of the writer")
            ),
        ),
        (
            "the end of a field that never began",
            format!("{END}{}", run("A line of the writer")),
        ),
        (
            "the rest of a field that never began, and a tracked change",
            format!("{END}{named}{tracked}"),
        ),
        (
            "the rest of a field that is over, and a tracked change",
            format!("{BEGIN}{END}{named}{tracked}"),
        ),
        (
            "the rest of a field whose beginning is deleted, and a tracked change",
            format!(r#"<w:del w:id="2" w:author="ed">{BEGIN}</w:del>{named}{tracked}"#),
        ),
        (
            "a field of another kind",
            format!(
                "{BEGIN}{}{SEPARATE}{}{END}",
                instruction("QUOTE"),
                run("Said the writer")
            ),
        ),
    ] {
        let own = format!("{}{}", styled("TOC1", &line), prose("Dawn."));
        assert_same_book(&format!("{title}{own}"), &own, what);
    }
}

/// A contents list whose field lost its end hides nothing that follows it.
#[test]
fn docx_generated_contents_without_an_end_stop_at_the_manuscript() {
    let section_end = r#"<w:p><w:pPr><w:sectPr/></w:pPr></w:p>"#;
    let cell = "<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>".replace("{}", &prose("In a cell."));
    // A line in one of Word's contents styles is the writer's again once the list is over.
    let own_line = styled("TOC1", &run("A line of the writer"));
    for (what, after) in [
        ("a heading", harbour_chapter()),
        ("prose", prose("The boat came in at dawn.")),
        (
            "prose, then a line",
            format!("{}{own_line}", prose("Dawn.")),
        ),
        ("the end of a section", format!("{section_end}{own_line}")),
        ("a table", format!("{cell}{own_line}")),
        (
            "an untitled chapter",
            format!("{}{own_line}", styled("Heading1", "")),
        ),
    ] {
        let clean = import(&after);
        for (list, lines) in generated_lists() {
            let read = import(&format!("{}{after}", lines.concat()));
            assert_eq!(book(&read), book(&clean), "{what} after {list}");
        }
    }
}

/// A list that lost its end stops at the first paragraph of the manuscript in every text, and with
/// the text it is in, which no field runs out of.
#[test]
fn docx_no_generated_contents_run_from_one_text_into_another() {
    let own_line = styled("TOC1", &run("A line of the writer"));
    let prose_first = format!("{}{own_line}", prose("The boat came in at dawn."));
    for (what, list) in generated_lists() {
        let list = list.concat();
        assert_same_book(&format!("{list}{prose_first}"), &prose_first, &what);

        let empty = "<w:p/>";
        let nested = |first: &str| table(&[&format!("{}{own_line}", table(&[first, &own_line]))]);
        for (place, with, without) in [
            (
                "the cell before",
                table(&[&list, &own_line]),
                table(&[empty, &own_line]),
            ),
            (
                "the cell before, then prose",
                table(&[&list, &prose_first]),
                table(&[empty, &prose_first]),
            ),
            ("a table in the cell", nested(&list), nested(empty)),
            (
                "above the table",
                format!("{list}{}", table(&[&own_line])),
                table(&[&own_line]),
            ),
            (
                "the table above",
                format!("{}{own_line}", table(&[&list, &prose_first])),
                format!("{}{own_line}", table(&[empty, &prose_first])),
            ),
        ] {
            assert_eq!(
                book(&import(&with)),
                book(&import(&without)),
                "{what}, {place}"
            );
        }
        let notes = import_notes(STYLES, &list, &own_line);
        assert!(format!("{:?}", notes.tree).contains("A line of the writer"));
        let clean = import_notes(STYLES, &own_line, &own_line);
        assert_eq!(notes.import_warnings, clean.import_warnings, "{what}");
    }
}

/// A field of the writer's runs over the paragraphs of its cell or note, and no further.
#[test]
fn docx_a_field_ends_with_the_cell_or_the_note_it_is_in() {
    let index = format!(
        "<w:p>{BEGIN}{}{SEPARATE}{}</w:p>{}",
        instruction("INDEX"),
        run("Anchor, 4"),
        prose("Boat, 7")
    );
    let (kept, end) = (prose("Kept."), format!("<w:p>{END}</w:p>"));
    let ended = format!("{index}{end}{kept}");
    let tree = |work: &Work| format!("{:?}", work.tree);
    let reports = |work: &Work| work.import_warnings.join("\n").contains("unterminated");
    for (place, read) in in_every_text(&ended) {
        let text = tree(&read);
        assert!(text.contains("Kept."), "{place}");
        assert!(
            !text.contains("Anchor") && !text.contains("Boat"),
            "{place}"
        );
        assert!(!reports(&read), "{place}");
    }
    for (place, read) in [
        ("a cell", import(&table(&[&index, &kept]))),
        (
            "a table in a cell",
            import(&table(&[&table(&[&index, &kept])])),
        ),
        ("a table", import(&format!("{}{kept}", table(&[&index])))),
        ("a note", import_notes(STYLES, &index, &kept)),
    ] {
        assert!(tree(&read).contains("Kept."), "{place}");
        assert!(!tree(&read).contains("Boat"), "{place}");
        assert!(reports(&read), "{place}");
    }
    // In a note, the next cell and the words around the table all stay.
    let empty = "<w:p/>";
    for (place, cells) in [
        (
            "a cell",
            [&index, empty].map(|first| table(&[first, &kept])),
        ),
        (
            "a table in a cell",
            [&index, empty]
                .map(|first| table(&[&format!("{}{kept}", table(&[first, &kept])), &kept])),
        ),
    ] {
        let [with, without] =
            cells.map(|cells| format!("{}{cells}{}", prose("Above."), prose("Below.")));
        for (kind, read, clean) in [
            (
                "a footnote",
                import_notes(STYLES, &with, &kept),
                import_notes(STYLES, &without, &kept),
            ),
            (
                "an endnote",
                import_notes(STYLES, &kept, &with),
                import_notes(STYLES, &kept, &without),
            ),
        ] {
            assert_eq!(tree(&read), tree(&clean), "{place} in {kind}");
            assert!(tree(&read).contains("Below."), "{place} in {kind}");
            assert!(reports(&read), "{place} in {kind}");
        }
    }
    // A table in a field is part of what the field holds.
    let around = import(&format!(
        "{index}{}{end}{kept}",
        table(&[&prose("In a cell.")])
    ));
    assert!(!tree(&around).contains("In a cell."));
    assert!(tree(&around).contains("Kept."));
}

/// The same styles of Word's hold the contents that a writer made, which the import reports.
#[test]
fn docx_contents_of_the_writers_own_are_left_out_with_a_warning() {
    let list = format!(
        "{}{}{}",
        styled(
            "TOC1",
            &format!("{}{}", contents_field(), entry("Landfall", "5"))
        ),
        styled("TOC1", &entry("The Harbour", "19")),
        styled("TOC1", END),
    );
    let chapter = harbour_chapter();
    let plain = import(&chapter);
    for body in [
        format!("{list}{chapter}"),
        format!(
            "{}{chapter}{list}",
            styled("QuireGeneratedTitle", &run("The Book"))
        ),
        // Other words came between the title that Quire wrote and this list.
        format!(
            "{}{}{list}{chapter}",
            styled("QuireGeneratedToc", &run("Contents")),
            prose("Before.")
        ),
    ] {
        let work = import(&body);
        assert_eq!(paragraphs(&work).last(), paragraphs(&plain).last());
        assert!(!paragraphs(&work).iter().any(|p| p.contains("The Harbour")));
        assert!(
            (work.structured_import_warnings.iter())
                .any(|w| matches!(w.detail, Some(WarningDetail::DocxFieldsOmitted { .. }))),
            "{:?}",
            work.structured_import_warnings
        );
    }
}

fn paragraph_style(id: &str, name: &str) -> String {
    format!(
        r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="{id}"><w:name w:val="{name}"/></w:style>"#
    )
}

/// Names that start like `style` and go on past what an import keeps of a name, also where the
/// characters are written in a longer way.
fn names_cut_after(style: &str) -> [String; 4] {
    let end = "\u{539f}\u{7a3f}";
    [
        format!("{style}{}{end}", " ".repeat(256 - style.len())),
        format!("{style}{}{end}", " ".repeat(5_000)),
        format!("{style}{}{end}", "&#x00000020;".repeat(130)),
        format!("&#{}81;{}", "0".repeat(5_000), &style[1..]),
    ]
}

/// Only the styles that Quire writes are generated ones, also after Word made their IDs anew.
#[test]
fn docx_a_style_that_only_resembles_a_generated_one_keeps_its_text_pictures_and_notes() {
    // Whether the text of the style reaches the book from the body, with a picture, and from a note
    // of either kind. All three agree.
    let keeps = |id: &str, name: &str| {
        let styles = paragraph_style(id, name);
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!("{}{styles}", standard_styles_xml()));
        builder.add_entry("word/media/plate.png", tiny_png());
        builder.add_doc_rel("rPlate", TRANS_IMAGE_REL, "media/plate.png", false);
        let own = styled(
            id,
            &format!("{}{}", run("Hold fast."), picture_run("rPlate")),
        );
        let body = format!("{own}{}", prose("The boat came in at dawn."));
        let work = DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import");
        let tree = format!("{:?}", work.tree);
        let kept = tree.contains("Hold fast.");
        assert_eq!(tree.matches("Image {").count(), usize::from(kept));
        assert_eq!(work.assets.len(), usize::from(kept));

        let note = styled(id, &run("Hold fast."));
        let noted = import_notes(&styles, &note, &note);
        let in_notes = format!("{:?}", noted.tree).matches("Hold fast.").count();
        assert_eq!(in_notes, if kept { 2 } else { 0 }, "{id}, {name}");
        kept
    };
    for (id, name) in [
        ("AuthorNote", "\u{539f}\u{7a3f} Quire Generated Title"),
        ("AuthorNote", "My Quire Generated Title"),
        ("AuthorNote", "Quire Generated Title \u{539f}\u{7a3f}"),
        ("AuthorNote", "Quire-Generated Title"),
        ("AuthorMotto", "Quire Generated Title Notes"),
        ("AuthorMotto", "QuireGeneratedTitle1"),
        ("QuireGeneratedAuthorDraft", "Quire Generated Author Draft"),
        ("QuireGeneratedAuthorDraft", ""),
        // The writer took a generated style over and gave it a name.
        ("QuireGeneratedAuthor", "QuireGeneratedAuthorDraft"),
        ("QuireGeneratedTitle", "Motto of the Harbour"),
        // The lines of one level are not those of another.
        ("QuireGeneratedToc1", "toc 2"),
        ("QuireGeneratedToc", "toc 1"),
    ] {
        assert!(keeps(id, name), "{id}, {name}");
    }
    // What is left of a long name says nothing, and neither does the ID beside it.
    for name in names_cut_after("QuireGeneratedTitle") {
        for id in ["AuthorNote", "QuireGeneratedTitle"] {
            assert!(keeps(id, &name), "{id}, {name:.60}");
        }
    }
    for (id, name) in [
        ("QuireGeneratedTitle", "QuireGeneratedTitle"),
        ("QuireGeneratedTitle", ""),
        ("QuireGeneratedTitle1", "QuireGeneratedTitle"),
        ("a3", "QuireGeneratedTitle"),
        ("Quiregeneratedtitle0", "Quire Generated Title"),
        ("QuireGeneratedToc1", "toc 1"),
    ] {
        assert!(!keeps(id, name), "{id}, {name}");
    }
}

/// The titles that a book layout puts on a page of their own are chapters. No other style may be
/// taken for theirs: its text would become the title of a chapter.
#[test]
fn docx_a_divider_is_known_by_its_whole_name() {
    let read = |id: &str, name: &str| {
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!(
            "{}{}",
            standard_styles_xml(),
            paragraph_style(id, name)
        ));
        let body = format!(
            "{}{}{}",
            prose("Before."),
            styled(id, &run("Hold fast.")),
            prose("The boat came in at dawn.")
        );
        DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import")
    };
    let ordinary = read("Narrator", "Narrator");
    assert_eq!(
        paragraphs(&ordinary),
        ["Before.", "Hold fast.", "The boat came in at dawn."]
    );
    for (style, kind) in [
        ("QuireFrontMatterDivider", NodeKind::FrontMatter),
        ("QuireChapterDivider", NodeKind::Chapter),
        ("QuireBackMatterDivider", NodeKind::BackMatter),
    ] {
        let spaced = style.replacen("Quire", "Quire ", 1);
        for (id, name) in [(style, style), (style, ""), ("a7", style), ("a7", &spaced)] {
            let work = read(id, name);
            let opened = work.tree.last().expect("a chapter");
            assert_eq!(
                (opened.title.as_str(), opened.kind),
                ("Hold fast.", kind),
                "{id}, {name}"
            );
        }
        for (id, name) in [
            // The writer took the style over and gave it a name.
            (style, "Narrator".to_string()),
            ("AuthorNote", format!("\u{539f}\u{7a3f} {spaced}")),
            ("AuthorNote", format!("{spaced} \u{539f}\u{7a3f}")),
            ("AuthorNote", format!("My {spaced}")),
            ("AuthorNote", format!("{spaced} Notes")),
            ("AuthorNote", format!("{style}1")),
            ("AuthorNote", spaced.replacen(' ', "-", 1)),
            ("AuthorNote", format!("({spaced})")),
            (&*format!("{style}Notes"), String::new()),
        ] {
            assert_eq!(book(&read(id, &name)), book(&ordinary), "{id}, {name}");
        }
        for name in names_cut_after(style) {
            for id in ["AuthorNote", style] {
                assert_eq!(book(&read(id, &name)), book(&ordinary), "{id}, {name:.60}");
            }
        }
    }
}

/// An import keeps a limited number of styles. One past the limit has a name that nobody read, so
/// its ID alone makes it neither a generated style nor a divider.
#[test]
fn docx_a_style_past_the_limit_is_not_taken_for_one_of_the_layout() {
    let ids: Vec<&'static str> = (GENERATED.into_iter())
        .chain(CONTENTS_ENTRIES.map(|(style, _)| style))
        .chain(DIVIDERS.map(|(style, _)| style))
        .collect();
    let read = |others: usize, name: &str, body: &str| {
        let mut styles: String = (0..others)
            .map(|n| paragraph_style(&format!("Other{n}"), &format!("Other {n}")))
            .collect();
        styles.extend(ids.iter().map(|id| paragraph_style(id, name)));
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!("{}{styles}", standard_styles_xml()));
        DocxImporter
            .import(&builder.build_with_body(body))
            .expect("import a document with many styles")
    };
    let lines = |id_of: &dyn Fn(usize) -> &'static str| -> String {
        (0..ids.len())
            .map(|n| styled(id_of(n), &run(&format!("Line {n}."))))
            .collect()
    };
    let (own, ordinary) = (lines(&|n| ids[n]), lines(&|_| "Narrator"));
    for others in [0, 4_096] {
        let work = read(others, "Narrator", &own);
        assert_eq!(paragraphs(&work).len(), ids.len(), "{others} other styles");
        assert_eq!(
            book(&work),
            book(&read(others, "Narrator", &ordinary)),
            "{others} other styles"
        );
    }
    // Without a style sheet to say otherwise, the ID is all there is.
    let (generated, own) = (
        styled("QuireGeneratedTitle", &run("The Book")),
        prose("Dawn."),
    );
    let work = DocxImporter
        .import(&DocxBuilder::new().build_with_body(&format!("{generated}{own}")))
        .expect("import a document without styles");
    assert_eq!(paragraphs(&work), ["Dawn."]);
}

/// Word sets the lines of a contents list in styles of its own, and a file can define them past the
/// limit. Their ID together with their name still tells what they are.
#[test]
fn docx_the_contents_styles_of_word_are_known_past_the_limit_on_styles() {
    let read = |contents: &str, body: &str| {
        let others: String = (0..4_096)
            .map(|n| paragraph_style(&format!("Other{n}"), &format!("Other {n}")))
            .collect();
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!(
            "{}{}{others}{contents}",
            standard_styles_xml(),
            paragraph_style("QuireGeneratedToc", "QuireGeneratedToc"),
        ));
        DocxImporter
            .import(&builder.build_with_body(body))
            .expect("import a document with many styles")
    };
    let title = styled("QuireGeneratedToc", &run("Contents"));
    let after = prose("The boat came in at dawn.");
    let field = format!("{}{}", contents_field(), entry("Landfall", "5"));

    let all: String = (1..=9)
        .map(|level| paragraph_style(&format!("TOC{level}"), &format!("toc {level}")))
        .collect();
    let clean = read(&all, &after);
    for level in 1..=9 {
        let id = format!("TOC{level}");
        for end in ["", END] {
            let list = styled(&id, &format!("{field}{end}"));
            let work = read(&all, &format!("{title}{list}{after}"));
            assert_eq!(book(&work), book(&clean), "{id}");
        }
    }

    // Under any other name the style is one of the writer's, and so is what stands in it, also
    // where the list of Quire's would start.
    let word = paragraph_style("TOC1", "toc 1");
    let words_in = |id: &str| format!("{title}{}{after}", styled(id, &run("Hold fast.")));
    let field_in = |id: &str| format!("{title}{}{after}", styled(id, &format!("{field}{END}")));
    let ordinary_words = read("", &words_in("Narrator"));
    assert_eq!(
        paragraphs(&ordinary_words),
        ["Hold fast.", "The boat came in at dawn."]
    );
    let ordinary_field = read("", &field_in("Narrator"));
    let omits_a_field = |work: &Work| {
        (work.structured_import_warnings.iter())
            .any(|w| matches!(w.detail, Some(WarningDetail::DocxFieldsOmitted { .. })))
    };
    assert!(omits_a_field(&ordinary_field) && !omits_a_field(&clean));
    let named = |name: &str| paragraph_style("TOC1", name);
    let cut = names_cut_after("toc 1").map(|name| named(&name));
    for contents in [
        named("Narrator"),
        named("toc 2"),
        named("toc 1 Notes"),
        // The last definition of a style counts.
        format!("{word}{}", named("Narrator")),
        String::new(),
    ]
    .into_iter()
    .chain(cut)
    {
        let [words, field] =
            [words_in("TOC1"), field_in("TOC1")].map(|body| read(&contents, &body));
        assert_eq!(book(&words), book(&ordinary_words), "{contents:.80}");
        assert_eq!(book(&field), book(&ordinary_field), "{contents:.80}");
    }
}

fn table(cells: &[&str]) -> String {
    let cells: String = (cells.iter())
        .map(|content| format!("<w:tc>{content}</w:tc>"))
        .collect();
    format!("<w:tbl><w:tr>{cells}</w:tr></w:tbl>")
}

#[test]
fn docx_a_table_of_generated_paragraphs_is_no_table_of_the_book() {
    let generated = styled("QuireGeneratedAdded", &run("Printed in Porto"));
    let (before, after) = (prose("Before."), prose("After."));
    let clean = import(&format!("{before}{after}"));
    for extra in [
        table(&[&generated]),
        table(&[&generated, &format!("{generated}{generated}")]),
        table(&[&format!("{}{generated}", table(&[&generated]))]),
    ] {
        let work = import(&format!("{before}{extra}{after}"));
        assert_eq!(book(&work), book(&clean), "{extra}");
    }

    let tables = |body: &str| {
        let work = import(&format!("{before}{body}{after}"));
        let blocks = work.tree.into_iter().flat_map(|node| node.blocks);
        blocks.filter(|b| matches!(b, Block::Table { .. })).count()
    };
    // The writer can leave a table empty on purpose, to be filled in by hand.
    for empty in [
        "<w:p/>",
        "<w:p></w:p>",
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#,
    ] {
        assert_eq!(tables(&table(&[empty, empty])), 1, "{empty}");
        assert_eq!(tables(&table(&[&generated, empty])), 1, "{empty}");
        let nested = format!("{}{generated}", table(&[empty]));
        assert_eq!(tables(&table(&[&nested])), 1, "{empty}");
    }
    assert_eq!(tables(&table(&[&generated, &prose("Kept.")])), 1);
}

#[test]
fn docx_generated_paragraphs_in_a_note_stay_out_of_the_note() {
    let read = |note: &str, endnote: &str| import_notes(STYLES, note, endnote);
    let page_number = format!("{BEGIN}{}{SEPARATE}{}{END}", instruction("PAGE"), run("7"));
    let generated = styled("a7", &format!("{}{page_number}", run("Set by Quire")));
    let own = prose("A note.");

    let clean = read(&own, &own);
    let notes = |work: &Work| format!("{:?}", work.tree).matches("Footnote(").count();
    assert_eq!(notes(&clean), 2);
    for note in [format!("{generated}{own}"), format!("{own}{generated}")] {
        assert_eq!(book(&read(&note, &note)), book(&clean));
    }
    // A note with nothing else is no note, and its number is no broken link either.
    let without = read(&generated, &generated);
    assert_eq!(notes(&without), 0);
    assert_eq!(book(&without), book(&import(&prose("One two"))));
}

/// The case of a Quire title is a setting of the book. Any other one is lost, and the import says
/// so.
#[test]
fn docx_only_the_case_that_a_quire_title_sets_goes_unreported() {
    let reported = |styles: &str, body: &str| {
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!("{}{styles}", standard_styles_xml()));
        let body = format!("{body}{}", prose("The boat came in at dawn."));
        let work = DocxImporter
            .import(&builder.build_with_body(&body))
            .expect("import");
        let warnings = format!("{:?}", work.structured_import_warnings);
        warnings.contains("Casing")
    };
    let title = |r_pr: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:styleId="QuireChapter"><w:name w:val="QuireChapter"/>
            <w:basedOn w:val="Normal"/><w:rPr>{r_pr}</w:rPr></w:style>"#
        )
    };
    let based = |on: &str, r_pr: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Mine"><w:name w:val="Mine"/>
            <w:basedOn w:val="{on}"/><w:rPr>{r_pr}</w:rPr></w:style>"#
        )
    };
    let capitals = r#"<w:r><w:rPr><w:caps/></w:rPr><w:t>Landfall</w:t></w:r>"#;
    for case in ["<w:caps/>", "<w:smallCaps/>"] {
        let words = run("Landfall");
        assert!(!reported(&title(case), &styled("QuireChapter", &words)));
        // A style that is only based on the title says nothing of the case itself.
        let plain = format!("{}{}", title(case), based("QuireChapter", ""));
        assert!(!reported(&plain, &styled("Mine", &words)));

        let derived = format!("{}{}", title(""), based("QuireChapter", case));
        assert!(reported(&derived, &styled("Mine", &words)));
        let both = format!("{}{}", title(case), based("QuireChapter", case));
        assert!(reported(&both, &styled("Mine", &words)));
        assert!(reported(&based("Heading1", case), &styled("Mine", &words)));
        assert!(reported(&title(case), &styled("QuireChapter", capitals)));
    }
}

/// A field can run over many paragraphs, and a generated page can stand between two of them.
#[test]
fn docx_generated_paragraphs_leave_the_field_around_them_open() {
    let work = import(&format!(
        "{}{}{}{}",
        format_args!(
            "<w:p>{BEGIN}{}{SEPARATE}{}</w:p>",
            instruction("QUOTE"),
            run("Before.")
        ),
        styled(
            "QuireGeneratedAdded",
            &format!("{BEGIN}{}{SEPARATE}{}{END}", instruction("PAGE"), run("3"))
        ),
        prose("Between."),
        format_args!("<w:p>{}{END}</w:p>", run("After.")),
    ));
    assert_eq!(paragraphs(&work), ["Before.", "Between.", "After."]);
}

#[test]
fn docx_only_running_heads_of_the_writers_own_are_reported() {
    // How many of the two the import reports as left out.
    let reported = |header: &str, footer: &str| {
        let mut builder = DocxBuilder::new();
        builder.set_styles(&format!("{}{STYLES}", standard_styles_xml()));
        for (id, ty, name, tag, content) in [
            ("rHead", TRANS_HEADER_REL, "header1.xml", "hdr", header),
            ("rFoot", TRANS_FOOTER_REL, "footer1.xml", "ftr", footer),
        ] {
            builder.add_doc_rel(id, ty, name, false);
            builder.add_entry(
                &format!("word/{name}"),
                format!(
                    r#"<w:{tag} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{content}</w:{tag}>"#
                ),
            );
        }
        let work = DocxImporter
            .import(&builder.build_with_body(&prose("The boat came in at dawn.")))
            .expect("import a document with a header and a footer");
        work.structured_import_warnings
            .iter()
            .find_map(|warning| match warning.detail {
                Some(WarningDetail::DocxHeadersFootersOmitted { count }) => Some(count),
                _ => None,
            })
    };
    let head = styled("QuireGeneratedHeader", &run("Landfall"));
    let renamed = styled("a7", &run("Landfall"));
    let folio = styled(
        "QuireGeneratedFolio",
        &format!("{BEGIN}{}{SEPARATE}{}{END}", instruction("PAGE"), run("1")),
    );
    let own = prose("Draft of 3 May");
    assert_eq!(reported(&head, &folio), None);
    assert_eq!(reported(&renamed, &folio), None);
    assert_eq!(reported(&own, &folio), Some(1));
    assert_eq!(reported(&format!("{head}{own}"), &folio), Some(1));
    assert_eq!(reported(&own, &format!("{own}{folio}")), Some(2));
    // A tracked change says what the paragraph was before, not what it is.
    let taken_over = format!(
        r#"<w:p><w:pPr><w:jc w:val="left"/><w:pPrChange w:id="1" w:author="ed"><w:pPr><w:pStyle w:val="QuireGeneratedHeader"/></w:pPr></w:pPrChange></w:pPr>{}</w:p>"#,
        run("Draft of 3 May")
    );
    assert_eq!(reported(&taken_over, &folio), Some(1));
    let given_back = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="QuireGeneratedHeader"/><w:pPrChange w:id="1" w:author="ed"><w:pPr><w:pStyle w:val="Normal"/></w:pPr></w:pPrChange></w:pPr>{}</w:p>"#,
        run("Landfall")
    );
    assert_eq!(reported(&given_back, &folio), None);
}

#[test]
fn docx_generated_paragraphs_keep_the_limits_of_the_importer() {
    let nested = |levels: usize| {
        styled(
            "QuireGeneratedAdded",
            &format!("{}{}", "<w:ins>".repeat(levels), "</w:ins>".repeat(levels)),
        )
    };
    let text = prose("The boat came in at dawn.");
    assert_eq!(
        paragraphs(&import(&format!("{}{text}", nested(MAX_NESTING_DEPTH / 2)))),
        ["The boat came in at dawn."]
    );
    let refused = DocxImporter.import(&package(&format!("{}{text}", nested(MAX_NESTING_DEPTH))));
    assert!(
        matches!(refused, Err(ImportError::InvalidStructure { .. })),
        "{refused:?}"
    );

    // Nothing is read ahead of the limits: a line that may start a contents list has those of any
    // other paragraph.
    let title = styled("QuireGeneratedToc", &run("Contents"));
    for flood in [
        format!(
            "{}{}",
            "<w:ins>".repeat(MAX_NESTING_DEPTH),
            "</w:ins>".repeat(MAX_NESTING_DEPTH)
        ),
        "<w:r/>".repeat(MAX_IMPORT_XML_ELEMENTS),
    ] {
        let refusal = |style: &str| {
            let line = styled(style, &format!("{}{flood}{BEGIN}", run("A line")));
            let refused = DocxImporter.import(&package(&format!("{title}{line}")));
            refused.expect_err("past a limit").to_string()
        };
        assert_eq!(refusal("TOC1"), refusal("MyMotto"));
    }

    // An element that never closes is damage here too.
    let damaged =
        package(r#"<w:p><w:pPr><w:pStyle w:val="QuireGeneratedEnd"/></w:pPr><w:r></w:p>"#);
    assert!(DocxImporter.import(&damaged).is_err());
}

/// An element nests as deep written as one empty tag as with an end tag, so both reach the limit at
/// the same depth, in every part of the file that nests freely.
#[test]
fn docx_an_empty_tag_reaches_the_limit_on_nesting_where_a_pair_of_tags_does() {
    let notes = |note: &str| {
        let mut builder = DocxBuilder::new();
        builder.add_doc_rel("rNotes", TRANS_FOOTNOTES_REL, "footnotes.xml", false);
        builder.add_entry(
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes xmlns:w="w"><w:footnote w:id="2">{note}</w:footnote></w:footnotes>"#
            ),
        );
        builder.build_with_body(&prose("Dawn."))
    };
    let body =
        |content: &str| DocxBuilder::new().build_with_body(&format!("{}{content}", prose("Dawn.")));
    let beside = |ty: &str, name: &str, xml: String| {
        let mut builder = DocxBuilder::new();
        builder.add_doc_rel("rPart", ty, name, false);
        builder.add_entry(&format!("word/{name}"), xml);
        builder.build_with_body(&prose("Dawn."))
    };
    let core = |properties: &str| {
        let mut builder = DocxBuilder::new();
        builder.add_root_rel("rCore", TRANS_CORE_REL, "docProps/core.xml");
        builder.add_entry(
            "docProps/core.xml",
            format!(r#"<cp:coreProperties xmlns:cp="cp">{properties}</cp:coreProperties>"#),
        );
        builder.build_with_body(&prose("Dawn."))
    };
    type Package<'p> = &'p dyn Fn(&str) -> Vec<u8>;
    let places: [(&str, &str, &str, Package<'_>); 9] = [
        ("a note", "w:ins", r#"w:fldSimple w:instr="PAGE""#, &|x| {
            notes(&format!("<w:p>{x}</w:p>"))
        }),
        ("a run of a note", "w:x", "w:tab", &|x| {
            notes(&format!("<w:p><w:r>{x}</w:r></w:p>"))
        }),
        ("a ruby of a note", "w:x", "w:x", &|x| {
            notes(&format!("<w:p><w:r><w:ruby>{x}</w:ruby></w:r></w:p>"))
        }),
        ("the body", "w:ins", r#"w:fldSimple w:instr="PAGE""#, &|x| {
            body(&format!("<w:p>{x}</w:p>"))
        }),
        ("a ruby", "w:x", "w:x", &|x| {
            body(&format!("<w:p><w:r><w:ruby>{x}</w:ruby></w:r></w:p>"))
        }),
        ("an equation", "m:e", "m:r", &|x| {
            body(&format!("<w:p><m:oMath>{x}</m:oMath></w:p>"))
        }),
        ("the comments", "w:x", "w:comment", &|x| {
            let xml = format!(r#"<w:comments xmlns:w="w">{x}</w:comments>"#);
            beside(TRANS_COMMENTS_REL, "comments.xml", xml)
        }),
        ("a header", "w:x", "w:x", &|x| {
            let xml = format!(r#"<w:hdr xmlns:w="w">{x}</w:hdr>"#);
            beside(TRANS_HEADER_REL, "header1.xml", xml)
        }),
        ("the properties", "cp:x", "cp:x", &core),
    ];
    for (place, around, leaf, package) in places {
        let tag = leaf.split(' ').next().expect("a tag");
        // The most elements that can stand around the leaf, and how one more is refused.
        let [pair, empty] = [format!("<{leaf}></{tag}>"), format!("<{leaf}/>")].map(|leaf| {
            (0..=MAX_NESTING_DEPTH)
                .find_map(|levels| {
                    let (open, close) = (format!("<{around}>"), format!("</{around}>"));
                    let nested = format!("{}{leaf}{}", open.repeat(levels), close.repeat(levels));
                    let refused = DocxImporter.import(&package(&nested)).err()?;
                    assert!(
                        matches!(refused, ImportError::InvalidStructure { .. }),
                        "{place}: {refused:?}"
                    );
                    Some((levels, refused.to_string()))
                })
                .unwrap_or_else(|| panic!("no limit in {place}"))
        });
        assert!(pair.0 > MAX_NESTING_DEPTH / 2, "{place}: {pair:?}");
        assert_eq!(empty, pair, "{place}");
    }
}

/// A section ends in its last paragraph, and in a book layout that is often a generated one.
#[test]
fn docx_sections_that_end_in_a_generated_paragraph_are_still_read() {
    let with_section = |props: &str| {
        import(&format!(
            r#"{}<w:p><w:pPr><w:pStyle w:val="QuireGeneratedPageBreak"/><w:sectPr>{props}</w:sectPr></w:pPr></w:p>"#,
            prose("The boat came in at dawn.")
        ))
    };
    assert_eq!(with_section("").source_page_direction, None);
    assert_eq!(
        with_section("<w:rtlGutter/>").source_page_direction,
        Some(PageDirection::Rtl)
    );
}
