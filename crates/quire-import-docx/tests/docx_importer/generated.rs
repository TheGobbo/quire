//! Paragraphs in a `QuireGenerated*` style. A book layout adds them around the manuscript, so
//! nothing in them may reach the book, and no damage in them may cost it the text beside them.

use quire_core::diagnostics::WarningDetail;
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{Block, PageDirection, Work};
use quire_core::policy::MAX_NESTING_DEPTH;
use quire_import_docx::DocxImporter;

use super::{
    DocxBuilder, TRANS_FOOTER_REL, TRANS_FOOTNOTES_REL, TRANS_HEADER_REL, TRANS_HYPERLINK_REL,
    TRANS_IMAGE_REL, collect_plain, picture_run, standard_styles_xml, tiny_png,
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
    for style in ["QuireGeneratedTitle", "a7", "QuireGeneratedNewer"] {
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

/// Word gives the lines of the contents its own `TOC 1` style when it updates them, and only the
/// paragraph that closes the field keeps the style that Quire gave it.
#[test]
fn docx_contents_that_word_updated_stay_out_of_the_book() {
    let entry = |text: &str, page: &str| {
        format!(
            "{}{BEGIN}{}{SEPARATE}{}{END}",
            run(text),
            instruction(r#"PAGEREF _Toc1 \h"#),
            run(page)
        )
    };
    let work = import(&format!(
        "{}{}{}{}{}{}",
        styled("QuireGeneratedToc", &run("Contents")),
        styled(
            "TOC1",
            &format!(
                "{BEGIN}{}{SEPARATE}{}",
                instruction(r#"TOC \o "1-3" \h \z \u"#),
                entry("Landfall", "5")
            )
        ),
        styled("TOC1", &entry("The Harbour", "19")),
        styled("QuireGeneratedToc", END),
        styled("Heading1", &run("Landfall")),
        prose("The boat came in at dawn."),
    ));
    assert_eq!(work.tree.len(), 1);
    assert_eq!(work.tree[0].title, "Landfall");
    assert_eq!(paragraphs(&work), ["The boat came in at dawn."]);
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

    // An element that never closes is damage here too.
    let damaged =
        package(r#"<w:p><w:pPr><w:pStyle w:val="QuireGeneratedEnd"/></w:pPr><w:r></w:p>"#);
    assert!(DocxImporter.import(&damaged).is_err());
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
