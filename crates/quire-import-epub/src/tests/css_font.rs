//! Italics and bold from CSS: which declarations count, which rule wins, and where the result
//! reaches the text.

use super::*;
use crate::css::{FontDecls, parse_font_decls};

/// Imports `body` as a chapter with `style` in its `<style>` element beside the manifest
/// stylesheet `css`, and returns the `styled_text` of each heading and paragraph.
fn styled(css: &str, style: &str, body: &str) -> Vec<String> {
    let chapter = format!(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Styled</title><style>{style}</style></head><body>{body}</body></html>"#
    );
    let work = import_styled_chapter(css, &chapter);
    assert_eq!(warnings_besides_summary(&work), Vec::<&str>::new());
    work.tree
        .iter()
        .flat_map(|n| styled_blocks(&n.blocks))
        .collect()
}

#[test]
fn font_declarations_reduce_to_italic_and_bold() {
    const ON: Option<(Option<bool>, bool)> = Some((Some(true), false));
    const OFF: Option<(Option<bool>, bool)> = Some((Some(false), false));
    const INHERIT: Option<(Option<bool>, bool)> = Some((None, false));
    for (decls, italic, bold) in [
        ("font-style: italic", ON, None),
        ("FONT-STYLE: Oblique", ON, None),
        ("font-style: oblique 14deg", ON, None),
        ("font-style: normal", OFF, None),
        ("font-style: inherit", INHERIT, None),
        ("font-style: slanted", None, None),
        ("font-weight: bold", None, ON),
        ("font-weight: bolder", None, ON),
        ("font-weight: 600", None, ON),
        ("font-weight: 1000", None, ON),
        ("font-weight: 599.5", None, OFF),
        ("font-weight: 1", None, OFF),
        ("font-weight: lighter", None, OFF),
        ("font-weight: normal", None, OFF),
        ("font-weight: inherit", None, INHERIT),
        ("font-weight: 0", None, None),
        ("font-weight: 1001", None, None),
        ("font-weight: nan", None, None),
        ("font: italic 1em/1.4 serif", ON, OFF),
        ("font: bold 12pt \"Times\", serif", OFF, ON),
        ("font: oblique 10deg small-caps 700 1em serif", ON, ON),
        ("font: normal bold 1em serif", OFF, ON),
        // The shorthand resets what it leaves out, whatever it opens with.
        ("font: 1em serif", OFF, OFF),
        ("font: normal 12pt serif", OFF, OFF),
        (
            "font: normal normal normal normal 12pt/normal serif",
            OFF,
            OFF,
        ),
        (
            "font: small-caps condensed italic 700 larger/2 a b, \"C D\"",
            ON,
            ON,
        ),
        ("font: bold 12px / 1.5 -x-serif", OFF, ON),
        ("font: italic calc(1em + 2px)/120% serif", ON, OFF),
        ("font: bold 0 \"Wow!\", serif", OFF, ON),
        ("font: inherit", INHERIT, INHERIT),
        ("font: unset", INHERIT, INHERIT),
        ("font: initial", OFF, OFF),
        // Not a shorthand: no size, no family, or something left over.
        ("font: bold", None, None),
        ("font: italic bold", None, None),
        ("font: bold 12pt", None, None),
        ("font: bold serif", None, None),
        ("font: bold 12pt/ serif", None, None),
        ("font: bold 12pt serif,", None, None),
        ("font: bold 12pt, serif", None, None),
        ("font: bold 12pt \"serif", None, None),
        ("font: bold bold 12pt serif", None, None),
        ("font: italic oblique 12pt serif", None, None),
        (
            "font: normal normal normal normal bold 12pt serif",
            None,
            None,
        ),
        ("font: 12pt bold serif, 12", None, None),
        ("font: bold 12 serif", None, None),
        ("font: bold -1em serif", None, None),
        ("font: bold inherit serif", None, None),
        ("font: bold var(--size) serif", None, None),
        ("font: bold calc() serif", None, None),
        ("font: bold calc(1em +) serif", None, None),
        ("font: bold calc(1em+2px) serif", None, None),
        ("font: bold calc(1em + 2) serif", None, None),
        ("font: bold calc(2) serif", None, None),
        ("font: bold calc(1em) 2px serif", None, None),
        ("font: bold clamp(1em, 2em) serif", None, None),
        ("font: bold 1em/calc() serif", None, None),
        ("font: bold min(1em, 5vw)/calc(1 + .5) serif", OFF, ON),
        ("font: bold clamp(1em, calc(2 * 1vw), 3em) serif", OFF, ON),
        ("font: bold calc((1em + 2px) / 2) serif", OFF, ON),
        // A family is a string or identifiers, with nothing else beside them.
        ("font: bold 1em serif?", None, None),
        ("font: bold 1em a?b, serif", None, None),
        ("font: bold 1em \"A\" b", None, None),
        ("font: bold 1em inherit", None, None),
        ("font: bold 1em inherit sans", OFF, ON),
        ("font: bold 1em 3d", None, None),
        ("font: bold 1em \\33 d", OFF, ON),
        ("font: bold 1em ,,", None, None),
        // The fonts of the reader's machine have the slant and weight they have.
        ("font: caption", None, None),
        // Angles, with every unit, before a weight too.
        ("font-style: oblique 0.25turn", ON, None),
        ("font-style: oblique -10deg", ON, None),
        ("font-style: oblique 0deg", OFF, None),
        ("font: oblique 0.2rad 700 1em serif", ON, ON),
        ("font: oblique 15grad 300 1em serif", ON, OFF),
        ("font-style: oblique 91deg", None, None),
        ("font-style: oblique 10px", None, None),
        ("font-style: oblique 14deg italic", None, None),
        ("font-style: italic normal", None, None),
        ("font-weight: bold 700", None, None),
        ("font-weight: 700px", None, None),
        ("font-weight: bold !imp", None, None),
        ("font-weight: inherit bold", None, None),
        ("font-family: Italic, bold", None, None),
        // The last declaration wins, and the shorthand resets what it leaves out.
        ("font-weight: bold; font: italic 1em serif", ON, OFF),
        ("font: italic 1em serif; font-weight: bold", ON, ON),
        ("font-style: italic; font-style: normal", OFF, None),
        // An invalid later value leaves the earlier one in force.
        ("font-style: italic; font-style: 3px", ON, None),
        ("font-style: italic; font-style: normal 3px", ON, None),
        ("font-weight: bold; font-weight: normal bold", None, ON),
        ("font-weight: bold; font: italic", None, ON),
        ("font: italic bold 1em serif; font: 1em", ON, ON),
        ("font-style: italic; font: calc() serif", ON, None),
        ("font-weight: bold; font: 1em serif?", None, ON),
        ("/* font-style: italic */ font-weight: 700", None, ON),
        // A `;` in a string, a `url()`, or brackets is part of its declaration.
        ("font: bold 1em \"Foo;Bar\", serif", OFF, ON),
        ("font-family: \"Foo;font-style:italic\"", None, None),
        (
            "font-family: 'a;font-weight:bold;b'; font-style: italic",
            ON,
            None,
        ),
        ("font-family: \"a\\\";font-style:italic\"", None, None),
        (
            "src: url(data:x;font-style:italic); font-weight: 700",
            None,
            ON,
        ),
        ("src: url(a/*b); font-style: italic; c: url(d*/e)", ON, None),
        ("--a: (x;font-style:italic); font-weight: 700", None, ON),
        (
            "content: \"/*\"; font-style: italic; quotes: \"*/\"",
            ON,
            None,
        ),
        // A string without its closing quote ends with its line.
        ("content: \"a\n; font-style: italic", ON, None),
        // A comment is no part of a name or a number, and it is not a space.
        ("font-style: italic; font-style: nor/**/mal", ON, None),
        ("font-style: italic; font-/**/style: normal", ON, None),
        ("font-weight: bold; font-weight: 4/* */00", None, ON),
        ("font-weight: bold; font-weight: 40/**/.5", None, ON),
        (
            "font-style/**/:/**/italic/**/!/**/important/**/",
            Some((Some(true), true)),
            None,
        ),
        (
            "font:/**/italic/**/bold/**/1em/**//**/1.4/**/serif",
            None,
            None,
        ),
        (
            "font:/**/italic/**/bold/**/1em/**///**/1.4/**/serif",
            ON,
            ON,
        ),
        ("font: bold calc(1em/**/+/**/2px) serif", None, None),
        ("font: bold calc(1em /* a */ + /* b */ 2px) serif", OFF, ON),
        ("font: bold calc/**/(1em) serif", None, None),
    ] {
        assert_eq!(
            parse_font_decls(decls),
            FontDecls { italic, bold },
            "{decls}"
        );
    }
    assert_eq!(
        parse_font_decls("font-style: italic !important; font: bold 1em serif"),
        FontDecls {
            italic: Some((Some(true), true)),
            bold: ON,
        },
        "the shorthand does not replace an important declaration"
    );
}

#[test]
fn stylesheet_classes_style_spans_and_paragraphs() {
    for (css, body, expected) in [
        (
            ".italic { font-style: italic; }",
            r#"<p>He read <span class="italic">Fourth Wing</span> twice.</p>"#,
            "He read _Fourth Wing_ twice.",
        ),
        (
            "span.calibre4 { font-weight: bold; } .calibre4 { font-style: normal; }",
            r#"<p>A <span class="calibre4">loud</span> word.</p>"#,
            "A *loud* word.",
        ),
        (
            "span.calibre4 { font-weight: bold; }",
            r#"<p>An <a class="calibre4">anchor</a> keeps its face.</p>"#,
            "An anchor keeps its face.",
        ),
        (
            ".thought { font-style: italic; font-weight: 700; }",
            r#"<p class="thought">Not again.</p>"#,
            "*_Not again._*",
        ),
        (
            "cite { font-style: italic }",
            r#"<p>See <cite>Emma</cite>.</p>"#,
            "See _Emma_.",
        ),
        // Multi-class, descendant, and child selectors.
        (
            ".a.b { font-style: italic }",
            r#"<p><span class="b a">both</span> <span class="a">one</span></p>"#,
            "_both_ one",
        ),
        (
            ".chapter .italic { font-style: italic }",
            r#"<div class="chapter"><p>in <span class="italic">scope</span></p></div>"#,
            "in _scope_",
        ),
        (
            ".chapter .italic { font-style: italic }",
            r#"<p>out of <span class="italic">scope</span></p>"#,
            "out of scope",
        ),
        (
            "div.letter > p { font-style: italic }",
            r#"<div class="letter"><p>Dear Violet,</p></div>"#,
            "_Dear Violet,_",
        ),
        (
            "blockquote p { font-style: italic } p em { font-weight: bold }",
            r#"<p>Selectors <em>without</em> a class.</p>"#,
            "Selectors *_without_* a class.",
        ),
        // A repeated class counts each time, in a rule of its own and beside other selectors.
        (
            ".x.x { font-style: normal } .x { font-style: italic }",
            r#"<p><span class="x">upright</span></p>"#,
            "upright",
        ),
        (
            "span.x.x { font-weight: 400 } span.x { font-weight: 700 }",
            r#"<p><span class="x">light</span></p>"#,
            "light",
        ),
        (
            ".p .x.x.x { font-style: normal } .p .x.y { font-style: italic }",
            r#"<div class="p"><p><span class="x y">upright</span></p></div>"#,
            "upright",
        ),
        (
            ".p.p .x { font-style: normal } .p .x { font-style: italic }",
            r#"<div class="p"><p><span class="x">upright</span></p></div>"#,
            "upright",
        ),
        // A comment between two parts of a selector is not a space, and it joins no names.
        (
            ".a/**/.b { font-style: italic }",
            r#"<p><span class="a b">both</span> <span class="a">x <span class="b">inside</span></span></p>"#,
            "_both_ x inside",
        ),
        (
            ".a/**/b { font-style: italic } .c/* , */ { font-weight: bold }",
            r#"<p><span class="ab">one</span> <span class="c">two</span></p>"#,
            "one *two*",
        ),
        (
            ".q::before { content: \"} .z { /*\" } .z { font-style: italic }",
            r#"<p><span class="z">after</span></p>"#,
            "_after_",
        ),
        // The more specific rule wins whichever comes first; at equal specificity the last wins.
        (
            "p.x span.y { font-style: normal } .y { font-style: italic }",
            r#"<p class="x"><span class="y">specific</span></p>"#,
            "specific",
        ),
        (
            ".y { font-style: italic } .z { font-style: normal }",
            r#"<p><span class="z y">order</span></p>"#,
            "order",
        ),
    ] {
        assert_eq!(styled(css, "", body), [expected], "{css}");
        assert_eq!(styled("", css, body), [expected], "<style> {css}");
    }
}

#[test]
fn weights_from_600_are_bold() {
    for (weight, expected) in [
        ("400", "word"),
        ("500", "word"),
        ("600", "*word*"),
        ("700", "*word*"),
        ("900", "*word*"),
    ] {
        let css = format!(".w {{ font-weight: {weight} }}");
        let body = r#"<p><span class="w">word</span></p>"#;
        assert_eq!(styled(&css, "", body), [expected], "{weight}");
    }
}

#[test]
fn normal_turns_off_the_styling_of_tags_and_ancestors() {
    let css = ".roman { font-style: normal } .light { font-weight: 400 } \
               .aside { font-style: italic } .same { font-style: inherit }";
    for (body, expected) in [
        (
            r#"<p><em>All <span class="roman">but</span> this</em></p>"#,
            "_All _but_ this_",
        ),
        (r#"<p><i class="roman">upright</i></p>"#, "upright"),
        (
            r#"<p><strong>All <span class="light">but</span> this</strong></p>"#,
            "*All *but* this*",
        ),
        (
            r#"<p><b style="font-weight: normal">plain</b></p>"#,
            "plain",
        ),
        (
            r#"<p class="aside">He read <span class="roman">Emma</span>.</p>"#,
            "_He read _Emma_._",
        ),
        // An `<em>` that inherits takes the face of its parent.
        (r#"<p>An <em class="same">odd</em> one</p>"#, "An odd one"),
        (
            r#"<div class="aside"><p>Inherited.</p></div>"#,
            "_Inherited._",
        ),
    ] {
        assert_eq!(styled(css, "", body), [expected], "{body}");
    }
}

#[test]
fn inline_style_and_important_follow_the_cascade() {
    let css = ".i { font-style: italic } .n { font-style: normal !important } \
               .on { font-weight: bold !important } .later { font-weight: normal }";
    for (body, expected) in [
        (
            r#"<p><span style="font-style: italic; font-weight: 700">both</span></p>"#,
            "*_both_*",
        ),
        // Inline beats a normal rule.
        (
            r#"<p><span class="i" style="font-style: normal">inline</span></p>"#,
            "inline",
        ),
        // An important rule beats normal inline style and a later normal rule.
        (
            r#"<p><span class="n" style="font-style: italic">rule</span></p>"#,
            "rule",
        ),
        (r#"<p><span class="on later">rule</span></p>"#, "*rule*"),
        // Important inline style beats an important rule.
        (
            r#"<p><span class="n" style="font-style: italic !important">inline</span></p>"#,
            "_inline_",
        ),
    ] {
        assert_eq!(styled(css, "", body), [expected], "{body}");
    }
}

/// Rules of the chapter's own `<style>` come after the manifest stylesheets, so they win at the
/// same specificity, and the next chapter does not see them.
#[test]
fn chapter_style_overrides_the_book_stylesheet_for_that_chapter_only() {
    let css = ".t { font-style: italic } .x .u { font-weight: bold }";
    let body =
        r#"<div class="x"><p><span class="t">one</span> <span class="u">two</span></p></div>"#;
    assert_eq!(
        styled(
            css,
            ".t { font-style: normal } .x .u { font-weight: 400 }",
            body
        ),
        ["one two"]
    );
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Two</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="ch2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#;
    let first = format!(
        "<html><head><style>.x .u {{ font-weight: 400 }}</style></head><body><h1>One</h1>{body}</body></html>"
    );
    let second = format!("<html><head/><body><h1>Two</h1>{body}</body></html>");
    let work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/s.css", css.as_bytes()),
            ("OEBPS/ch1.xhtml", first.as_bytes()),
            ("OEBPS/ch2.xhtml", second.as_bytes()),
        ]))
        .expect("two chapters");
    let paragraphs: Vec<String> = work
        .tree
        .iter()
        .flat_map(|n| styled_blocks(&n.blocks))
        .filter(|p| p.contains("one"))
        .collect();
    assert_eq!(paragraphs, ["_one_ two", "_one_ *two*"]);
}

/// Publisher sheets set headings, header cells, and captions in bold or italics, and some set
/// the whole body in one face. Quire's page style sets the face of those, so none of it is
/// emphasis; a span or tag inside them still is.
#[test]
fn faces_that_the_page_style_sets_are_not_emphasis() {
    let css = "body { font-weight: 600; font-style: italic } \
               h1, h2, .title { font-weight: bold; font-style: italic } \
               th { font-weight: bold; font-style: italic } \
               caption, figcaption { font-style: italic } \
               .wrap { font-weight: bold } .hot { font-weight: bold }";
    assert_eq!(
        styled(
            css,
            "",
            r#"<h1>Chapter One</h1><p>Prose.</p>
               <div class="wrap"><h2 class="title">A <span class="hot">hot</span> <em>day</em></h2></div>
               <p class="title">A bold line of prose.</p>"#
        ),
        [
            "Chapter One",
            "Prose.",
            "A *hot* _day_",
            "*_A bold line of prose._*"
        ]
    );
    let work = import_styled_chapter(
        css,
        r#"<html><head/><body><p>Before.</p><table><tr><th>Name</th><th><span class="hot">Rank</span></th></tr><tr><td class="hot">Violet</td><td>Cadet</td></tr></table></body></html>"#,
    );
    let table = work
        .tree
        .iter()
        .flat_map(|n| &n.blocks)
        .find_map(|b| match b {
            Block::Table { headers, rows } => Some((headers, rows)),
            _ => None,
        })
        .expect("table");
    let cells =
        |row: &[Vec<Inline>]| -> Vec<String> { row.iter().map(|c| styled_text(c)).collect() };
    assert_eq!(cells(table.0), ["Name", "*Rank*"]);
    assert_eq!(cells(&table.1[0]), ["*Violet*", "Cadet"]);
}

#[test]
fn notes_take_the_italics_and_bold_of_css() {
    let css = ".it { font-style: italic } aside .key { font-weight: bold } \
               .notes { font-style: italic } .up { font-style: normal }";
    let body = r##"<p>Text<a epub:type="noteref" href="#n1">1</a> and<a epub:type="noteref" href="#n2">2</a>.</p>
        <aside epub:type="footnote" id="n1"><p>See <span class="it">Emma</span>, <span class="key">chapter 2</span>, <em class="up">passim</em>, <b style="font-weight: 400">ibid</b>.</p></aside>
        <div class="notes"><aside epub:type="footnote" id="n2"><p>All <span class="up">but</span> this.</p></aside></div>"##;
    assert_eq!(
        styled(css, "", body),
        ["Text{See _Emma_, *chapter 2*, passim, ibid.} and{_All _but_ this._}."]
    );
    assert_eq!(
        styled("", css, body),
        ["Text{See _Emma_, *chapter 2*, passim, ibid.} and{_All _but_ this._}."]
    );
}

/// A ruby takes the italics and boldness of its own CSS, in the text and in a note.
#[test]
fn a_ruby_takes_its_own_face() {
    let css =
        "ruby.it { font-style: italic } ruby.b { font-weight: bold } .roman { font-style: normal }";
    let rubies = r#"<ruby class="it">一<rt>a</rt></ruby> <ruby class="b">二<rt>b</rt></ruby> <em><ruby class="roman">三<rt>c</rt></ruby> <ruby>四<rt>d</rt></ruby></em>"#;
    let expected = "_一_ *二* 三_ __四_";
    assert_eq!(styled(css, "", &format!("<p>{rubies}</p>")), [expected]);
    let note = format!(
        r##"<p>Text<a epub:type="noteref" href="#n1">1</a>.</p><aside epub:type="footnote" id="n1"><p>{rubies}</p></aside>"##
    );
    assert_eq!(
        styled(css, "", &note),
        [format!("Text{{{expected}}}.").as_str()]
    );
}

/// Past a cap a new selector is skipped. A selector already read can still take a new property when
/// it combines classes, and not when it is a single class, so the warning says that rules may be
/// skipped.
#[test]
fn a_known_selector_past_a_cap_takes_new_properties_only_when_it_is_complex() {
    use crate::css::{
        CssRules, MAX_COMPLEX_CSS_RULES, MAX_SIMPLE_CSS_RULES, OriginAllocator, parse_css_rules,
    };

    let read = |selector: fn(usize) -> String, cap: usize| {
        let sheet: String = (0..cap)
            .map(|i| format!("{} {{ font-style: italic }}\n", selector(i)))
            .chain([0, cap].map(|i| format!("{} {{ font-weight: bold }}\n", selector(i))))
            .collect();
        let mut rules = CssRules::default();
        parse_css_rules(&sheet, &mut rules, None, &mut OriginAllocator::new());
        assert!(rules.take_rule_cap_reached());
        rules
    };
    let simple = read(|i| format!(".c{i}"), MAX_SIMPLE_CSS_RULES);
    assert_eq!(simple.italic.classes.len(), MAX_SIMPLE_CSS_RULES);
    assert!(simple.bold.classes.is_empty());
    let complex = read(|i| format!(".c{i} p"), MAX_COMPLEX_CSS_RULES);
    let bold: Vec<usize> = (0..complex.complex_rules.len())
        .filter(|&i| complex.complex_rules[i].bold.is_some())
        .collect();
    assert_eq!(
        (complex.complex_rules.len(), bold),
        (MAX_COMPLEX_CSS_RULES, vec![0])
    );
}

/// A note file outside the reading order is only ever read for its notes, so that is when what its
/// styles lost is reported. A file that also gets its own turn reports it once.
#[test]
fn a_note_file_reports_the_rules_it_lost_once_wherever_it_stands() {
    use quire_core::diagnostics::WarningDetail;

    let chapter = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><head/><body><h1>One</h1><p>Text<a epub:type="noteref" href="notes.xhtml#n1">1</a>.</p></body></html>"##;
    let rules: String = (0..crate::css::MAX_COMPLEX_CSS_RULES + 8)
        .map(|i| format!(".c{i} p {{ font-style: italic }}\n"))
        .collect();
    let notes = format!(
        r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><head><style>{rules}</style></head><body><h1>Two</h1><p>Prose.</p><aside epub:type="footnote" id="n1"><p>Note.</p></aside></body></html>"##
    );
    for spine in [
        r#"<itemref idref="c1"/>"#,
        r#"<itemref idref="c1"/><itemref idref="n"/>"#,
        r#"<itemref idref="n"/><itemref idref="c1"/>"#,
    ] {
        let opf = format!(
            r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Two</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="n" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{spine}</spine></package>"#
        );
        let work = EpubImporter
            .import(&build_epub(&[
                ("OEBPS/content.opf", opf.as_bytes()),
                ("OEBPS/ch1.xhtml", chapter.as_bytes()),
                ("OEBPS/notes.xhtml", notes.as_bytes()),
            ]))
            .expect("off-spine notes");
        let lost: Vec<&WarningDetail> = work
            .structured_import_warnings
            .iter()
            .filter_map(|w| w.detail.as_ref())
            .filter(|d| matches!(d, WarningDetail::EpubCssRuleLimitReached { .. }))
            .collect();
        assert_eq!(
            lost,
            [&WarningDetail::EpubCssRuleLimitReached {
                path: "OEBPS/notes.xhtml".into()
            }],
            "{spine}"
        );
    }
}

/// A note file is read before its own turn, so the rules of its own `<style>` apply then.
#[test]
fn notes_in_another_file_take_that_files_rules() {
    let opf = br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Two</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="n" href="notes.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="n"/></spine></package>"#;
    let chapter = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><head><style>.local { font-weight: bold }</style></head><body><h1>One</h1><p>Text<a epub:type="noteref" href="notes.xhtml#n1">1</a>.</p></body></html>"##;
    let notes = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><head><style>aside .local { font-style: italic }</style></head><body><aside epub:type="footnote" id="n1"><p>A <span class="local">local</span> and a <span class="book">book</span> rule.</p></aside></body></html>"##;
    let work = EpubImporter
        .import(&build_epub(&[
            ("OEBPS/content.opf", opf),
            ("OEBPS/s.css", b".book { font-weight: bold }"),
            ("OEBPS/ch1.xhtml", chapter.as_bytes()),
            ("OEBPS/notes.xhtml", notes.as_bytes()),
        ]))
        .expect("cross-file note");
    let blocks: Vec<String> = work
        .tree
        .iter()
        .flat_map(|n| styled_blocks(&n.blocks))
        .collect();
    assert!(
        blocks.contains(&"Text{A _local_ and a *book* rule.}.".to_string()),
        "{blocks:?}"
    );
}

/// Formatting that a block boundary closes reopens in the next block as a copy without
/// attributes, which keeps what the original's CSS sets.
#[test]
fn reopened_formatting_keeps_its_css() {
    let css = "i.loud { font-style: normal; font-weight: bold } .x i.odd { font-weight: bold }";
    for (body, expected) in [
        (
            r#"<p>One <i class="loud">two</p><p>three</i> four</p>"#,
            ["One *two*", "*three* four"],
        ),
        (
            r#"<div class="x"><p>One <i class="odd">two</p><p>three</i> four</p></div>"#,
            ["One *_two_*", "*_three_* four"],
        ),
    ] {
        let chapter = format!("<html><head/><body>{body}</body></html>");
        let work = import_styled_chapter(css, &chapter);
        let blocks: Vec<String> = work
            .tree
            .iter()
            .flat_map(|n| styled_blocks(&n.blocks))
            .collect();
        assert_eq!(blocks, expected, "{body}");
    }
}

/// Every element of a book with descendant font rules is matched against them, so the match of
/// one place in the tree is reused for its siblings: a long novel stays far from the budget for
/// complex selectors, whose warning `styled` would reject.
#[test]
fn a_long_book_with_descendant_font_rules_keeps_every_italic() {
    const PARAGRAPHS: usize = 20_000;
    let css = ".chapter .italic { font-style: italic } .chapter p em { font-weight: bold } \
               blockquote p { font-style: italic }";
    let body = format!(
        r#"<div class="chapter">{}</div>"#,
        r#"<p>One <span class="italic">two</span> <em>three</em>.</p>"#.repeat(PARAGRAPHS)
    );
    let blocks = styled(css, "", &body);
    assert_eq!(blocks.len(), PARAGRAPHS);
    assert!(blocks.iter().all(|b| b == "One _two_ *_three_*."));
}
