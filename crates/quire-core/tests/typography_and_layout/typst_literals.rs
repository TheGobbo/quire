use std::collections::BTreeMap;

use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};
use quire_core::session::TypographyPatch;
use quire_core::typeset::{compile_document_with_library, new_library};

use crate::common;

/// Typst prints straight quotes, apostrophes, and dot runs exactly as the text model holds them.
/// Only Smart Typography curls them, and the laid-out text then matches `read_chapter`.
#[test]
fn typst_prints_quotes_and_dot_runs_exactly_as_the_text_model_holds_them() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    if let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf") {
        fonts.add_font_bytes(bytes);
    }
    let library = new_library();
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(600, 400));
    let work = Work {
        metadata: WorkMetadata {
            title: "Author's Note".into(),
            authors: vec!["Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "\"quoted\" wait...".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text(
                    "The '90s were rock 'n' roll, wait...".into(),
                )]),
                Block::paragraph(vec![Inline::Text("צה\"ל ור' יוסף".into())]),
                Block::Image {
                    asset_id: AssetId("fig".into()),
                    alt: String::new(),
                    caption: Some("Author's \"quoted\" note...".into()),
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();

    let laid_out = |session: &quire_core::session::QuireSession| -> String {
        let project = session.project().unwrap();
        let work = project.work().unwrap();
        let book = project.volume(1).unwrap();
        let (doc, _, _) = compile_document_with_library(
            work,
            book,
            &fonts,
            &library,
            &AssetStore::default(),
            &project.image_overrides,
            &book.imposition,
        )
        .expect("compile quotes book");
        doc.pages()
            .iter()
            .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 10_000.0))
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Every string the model holds for this book, read back the way an editor sees it.
    let model_strings = |session: &quire_core::session::QuireSession| -> Vec<String> {
        let chapter = session.read_chapter(NodeId(1), 0, 10).unwrap();
        let mut out = vec![session.get_volume_settings(1).unwrap().title, chapter.title];
        for block in chapter.blocks {
            if block.kind == "image" {
                out.extend(block.caption);
            } else {
                out.push(block.text);
            }
        }
        out
    };

    let raw = laid_out(&session);
    for curly in ['\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2026}'] {
        assert!(
            !raw.contains(curly),
            "Typst must not inject {curly:?} into unsmartened text:\n{raw}"
        );
    }
    let raw_model = model_strings(&session);
    assert_eq!(raw_model.len(), 5, "{raw_model:?}");
    for s in &raw_model {
        assert!(
            raw.contains(s.as_str()),
            "{s:?} must print verbatim:\n{raw}"
        );
    }

    session.apply_smart_typography(None, false).unwrap();
    let smart = laid_out(&session);
    let smart_model = model_strings(&session);
    for s in &smart_model {
        assert!(
            smart.contains(s.as_str()),
            "{s:?} must print verbatim:\n{smart}"
        );
    }
    for expected in [
        "\u{2019}90s",
        "\u{2019}n\u{2019}",
        "Author\u{2019}s \u{201C}quoted\u{201D} note\u{2026}",
        "\u{201C}quoted\u{201D} wait\u{2026}",
        "\u{05F4}",
        "\u{05F3}",
    ] {
        assert!(
            smart_model.iter().any(|s| s.contains(expected)),
            "Smart Typography must produce {expected:?}: {smart_model:?}"
        );
    }
}

#[test]
fn typst_preserves_numbered_line_after_br_dropcap_trailing_footnote_and_double_newlines() {
    use quire_core::edit::parse_inlines_markup;
    use quire_core::model::{DropCapStyle, TextAlign};
    use typst::layout::{Frame, FrameItem};

    fn collect_text(frame: &Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => collect_text(&g.frame, out),
                FrameItem::Text(t) => {
                    out.push_str(&t.text);
                    out.push(' ');
                }
                _ => {}
            }
        }
    }

    let work = Work {
        metadata: WorkMetadata {
            title: "Print Fidelity Proof".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Drop-cap opening paragraph with a trailing footnote preceded by whitespace.
                Block::paragraph(
                    parse_inlines_markup(
                        "Once upon a quiet evening the binder sewed linen cords carefully <fn>DROPCAP_FN_KEEP</fn>",
                    )
                    .unwrap(),
                ),
                // Centered paragraph with <br/> followed by a numbered line (must NEVER be dropped as #enum).
                Block::aligned_paragraph(
                    parse_inlines_markup("First<br/>1984. KEPT_AFTER_BR").unwrap(),
                    Some(TextAlign::Center),
                ),
                // Bold span containing <br/> followed by a numbered line.
                Block::paragraph(
                    parse_inlines_markup("<b>Bold1<br/>2. KEPT_IN_BOLD</b>").unwrap(),
                ),
                // Raw double newline in text leaf (must stay spaced, never glue WORD_AWORD_B or warn).
                Block::aligned_paragraph(
                    vec![Inline::Text("WORD_A\n\nWORD_B\n5. KEPT_NL".into())],
                    Some(TextAlign::Center),
                ),
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                drop_cap: Some(DropCapStyle::Typographic {
                    font_family: None,
                    lines: 3,
                    gap_mm: 2.0,
                }),
                ..Default::default()
            },
        )
        .unwrap();

    let diag = session.compile_and_inspect(1).unwrap();
    let unexpected_warnings: Vec<&String> = diag
        .warnings
        .iter()
        .filter(|w| !w.contains("no bold face loaded"))
        .collect();
    assert!(
        unexpected_warnings.is_empty(),
        "expected zero Typst layout warnings, got: {unexpected_warnings:?}"
    );

    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &fonts,
        &lib,
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("direct Typst compile");

    let mut all_text = String::new();
    for page in doc.pages() {
        collect_text(&page.frame, &mut all_text);
    }

    assert!(
        all_text.contains("DROPCAP_FN_KEEP"),
        "drop-cap trailing footnote must print: {all_text}"
    );
    assert!(
        all_text.contains("1984.") && all_text.contains("KEPT_AFTER_BR"),
        "numbered line after <br/> must print: {all_text}"
    );
    assert!(
        all_text.contains("2.") && all_text.contains("KEPT_IN_BOLD"),
        "numbered line after <br/> inside <b> must print: {all_text}"
    );
    assert!(
        all_text.contains("WORD_A WORD_B") && all_text.contains("KEPT_NL"),
        "raw double newline must stay spaced without gluing words: {all_text}"
    );
}

#[test]
fn typst_string_literals_preserve_numbered_inline_wrappers_nbsp_nested_emph_and_align_undo() {
    use quire_core::diagnostics::{WarningCode, classify_warning};
    use quire_core::edit::{BlockAlignPatch, ReadChapterOptions, TextFormat, parse_inlines_markup};
    use quire_core::model::TextAlign;
    use typst::layout::{Frame, FrameItem};

    fn collect_text(frame: &Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => collect_text(&g.frame, out),
                FrameItem::Text(t) => {
                    out.push_str(&t.text);
                    out.push(' ');
                }
                _ => {}
            }
        }
    }

    // Verify DroppedContent diagnostic classification covers Typst ignored-content warnings.
    assert_eq!(
        classify_warning("block may not occur inside of a paragraph and was ignored").code,
        WarningCode::DroppedContent
    );

    let work = Work {
        metadata: WorkMetadata {
            title: "String Literal Print Fidelity".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Leading numbered inline wrapper on chapter's first paragraph (was dropped by Typst #enum).
                Block::paragraph(
                    parse_inlines_markup("<i>1984. Was a year</i> first-para-A.").unwrap(),
                ),
                // Centered bold numbered lead.
                Block::aligned_paragraph(
                    parse_inlines_markup("<b>3. Centered lead</b> tail-B.").unwrap(),
                    Some(TextAlign::Center),
                ),
                // Right-aligned NBSP numbered marker.
                Block::aligned_paragraph(
                    vec![Inline::Text("7.\u{00a0}NBSP marker tail-C".into())],
                    Some(TextAlign::Right),
                ),
                // Superscript and footnote with numbered italic starts + nested italic collapsing.
                Block::paragraph(
                    parse_inlines_markup(
                        "x<sup>2. sup</sup> note<fn><i>3. it</i></fn> and <i><i>nested italic</i></i>.",
                    )
                    .unwrap(),
                ),
                // Heading, blockquote, list item, and table cell starting with numbered inline wrappers.
                Block::heading(
                    2,
                    parse_inlines_markup("<i>7. Emph heading</i> tail-D").unwrap(),
                ),
                Block::BlockQuote(vec![Block::paragraph(
                    parse_inlines_markup("<i>5. Quote item</i> tail-E").unwrap(),
                )]),
                Block::List {
                    ordered: false,
                    items: vec![parse_inlines_markup("<i>9. List item</i> tail-F").unwrap()],
                },
                Block::Table {
                    headers: vec![vec![Inline::Text("Col".into())]],
                    rows: vec![vec![
                        parse_inlines_markup("<i>11. Cell item</i> tail-G").unwrap(),
                    ]],
                },
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    let diag = session.compile_and_inspect(1).unwrap();
    let unexpected: Vec<&String> = diag
        .warnings
        .iter()
        .filter(|w| !w.contains("no bold face loaded") && !w.contains("no italic face loaded"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "expected zero Typst layout/dropped-content warnings, got: {unexpected:?}"
    );

    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &fonts,
        &lib,
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("direct Typst compile");

    let mut all_text = String::new();
    for page in doc.pages() {
        collect_text(&page.frame, &mut all_text);
    }

    for needle in [
        "1984. Was a year",
        "first-para-A.",
        "3. Centered lead",
        "tail-B.",
        "NBSP marker tail-C",
        "2. sup",
        "3. it",
        "nested italic",
        "7. Emph heading",
        "tail-D",
        "5. Quote item",
        "9. List item",
        "11. Cell item",
    ] {
        assert!(
            all_text.contains(needle),
            "expected {needle:?} to survive Typst compile intact; got: {all_text}"
        );
    }

    // Alignment-only edit records a distinct "edit_block_align" undo action,
    // both when `new_text` is omitted and when `new_text` equals the existing text.
    session
        .edit_block_with(
            NodeId(1),
            0,
            None,
            TextFormat::Plain,
            Some(BlockAlignPatch::Right),
        )
        .unwrap();
    let undo_rep = session.undo().unwrap();
    assert_eq!(undo_rep.reverted_action, "edit_block_align");

    let current_markup = session
        .read_chapter_with(
            NodeId(1),
            0,
            1,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_inlines: false,
            },
        )
        .unwrap()
        .blocks[0]
        .markup
        .clone()
        .unwrap();
    session
        .edit_block_with(
            NodeId(1),
            0,
            Some(current_markup),
            TextFormat::Markup,
            Some(BlockAlignPatch::Center),
        )
        .unwrap();
    let undo_same_text = session.undo().unwrap();
    assert_eq!(undo_same_text.reverted_action, "edit_block_align");
}

#[test]
fn typst_normalizes_whitespace_inside_string_literals_and_drop_cap_preserves_non_alpha_styled_leads()
 {
    use quire_core::edit::parse_inlines_markup;
    use quire_core::model::{DropCapStyle, TextAlign};

    // 1. Whitespace normalization across <br/>, inline boundaries, trailing spaces on right-aligned
    //    blocks, tabs, and Unicode line/paragraph separators.
    let ws_work = Work {
        metadata: WorkMetadata {
            title: "Whitespace Proof".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Verse lines after <br/> with leading pretty-print indentation must stay flush left.
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Verse line one,".into()),
                        Inline::LineBreak,
                        Inline::Text("\n   verse line two,".into()),
                        Inline::LineBreak,
                        Inline::Text("\n   verse line three.".into()),
                    ],
                    Some(TextAlign::Left),
                ),
                // Double spaces across inline edges and whitespace-only styled spans collapse to one space.
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("aa ".into()),
                        Inline::Emphasis(vec![Inline::Text(" bb".into())]),
                        Inline::Text(" ".into()),
                        Inline::Strong(vec![Inline::Text(" ".into())]),
                        Inline::Text(" cc".into()),
                    ],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text("aa bb cc".into())],
                    Some(TextAlign::Left),
                ),
                // Leading space inside italic does not indent; trailing space inside italic does not
                // shift right-aligned text off the right margin.
                Block::aligned_paragraph(
                    vec![Inline::Emphasis(vec![Inline::Text(" lead-flush".into())])],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Signed, ".into()),
                        Inline::Emphasis(vec![Inline::Text("Name ".into())]),
                    ],
                    Some(TextAlign::Right),
                ),
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Signed, ".into()),
                        Inline::Emphasis(vec![Inline::Text("Name".into())]),
                    ],
                    Some(TextAlign::Right),
                ),
                // Tabs and Unicode line/paragraph separators fold to single spaces (never glued or broken).
                Block::aligned_paragraph(
                    vec![Inline::Text("Three.\tTabbed\t\tword.".into())],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text(
                        "SepA\u{2028}SepB\u{2029}SepC\u{0085}SepD\x0BSepE\x0CSepF".into(),
                    )],
                    Some(TextAlign::Left),
                ),
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let mut ws_book = Project::from_work(ws_work.clone()).volumes[0].clone();
    ws_book.layout.include_title_page = false;
    let (ws_doc, _, _) = compile_document_with_library(
        &ws_work,
        &ws_book,
        &fonts,
        &lib,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ws_book.imposition,
    )
    .expect("compile whitespace work");
    let lines = common::extract_frame_lines(&ws_doc.pages()[0].frame, 0.0, 900.0);
    let find_line = |needle: &str| {
        lines
            .iter()
            .find(|l| l.text.contains(needle))
            .unwrap_or_else(|| panic!("missing line containing {needle:?} in {lines:?}"))
    };

    let v1 = find_line("Verse line one,");
    let v2 = find_line("verse line two,");
    let v3 = find_line("verse line three.");
    assert!(
        (v1.min_x_pt - v2.min_x_pt).abs() <= 0.25 && (v1.min_x_pt - v3.min_x_pt).abs() <= 0.25,
        "lines after <br/> must not be indented: v1={v1:?}, v2={v2:?}, v3={v3:?}"
    );

    let lead_line = find_line("lead-flush");
    assert!(
        (lead_line.min_x_pt - v1.min_x_pt).abs() <= 0.25,
        "leading space inside <i> must be trimmed: lead={lead_line:?}, ref={v1:?}"
    );

    let aa_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.text.contains("aa") && l.text.contains("cc"))
        .collect();
    assert_eq!(
        aa_lines.len(),
        2,
        "expected two 'aa bb cc' lines: {lines:?}"
    );
    let w_styled = aa_lines[0].max_x_pt - aa_lines[0].min_x_pt;
    let w_plain = aa_lines[1].max_x_pt - aa_lines[1].min_x_pt;
    assert!(
        (w_styled - w_plain).abs() <= 1.0,
        "collapsed inter-inline spaces must not double-width: styled={w_styled:.2}pt vs plain={w_plain:.2}pt"
    );

    let signed_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.text.contains("Signed,"))
        .collect();
    assert_eq!(
        signed_lines.len(),
        2,
        "expected two Signed lines: {lines:?}"
    );
    assert!(
        (signed_lines[0].max_x_pt - signed_lines[1].max_x_pt).abs() <= 0.25,
        "trailing space inside <i> must not pull right-aligned text off margin: {signed_lines:?}"
    );

    let tab_line = find_line("Three.");
    assert!(
        tab_line.text.contains("Three. Tabbed word."),
        "tabs must fold to single spaces, never glue words: {tab_line:?}"
    );

    let sep_line = find_line("SepA");
    assert!(
        sep_line.text.contains("SepA SepB SepC SepD SepE SepF"),
        "Unicode separators/VT/FF must fold to single spaces on one line: {sep_line:?}"
    );

    // 2. Drop caps must NEVER silently delete an opening styled run whose first char is non-alphabetic.
    for (label, markup, must_keep) in [
        (
            "italic quoted lead",
            "<i>\"Quoted italic\"</i> and the story goes on cleanly.",
            "Quoted italic",
        ),
        (
            "bold digit lead",
            "<b>1984</b> was a bright cold day in April.",
            "1984",
        ),
        (
            "superscript lead",
            "<sup>1</sup>Opening numbered note goes here.",
            "Opening numbered note",
        ),
    ] {
        let dc_work = Work {
            metadata: WorkMetadata {
                title: "Drop Cap Guard".into(),
                authors: vec!["Quire".into()],
                ..WorkMetadata::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(parse_inlines_markup(markup).unwrap())],
                children: vec![],
            }],
            ..Work::default()
        };
        let mut dc_book = Project::from_work(dc_work.clone()).volumes[0].clone();
        dc_book.layout.include_title_page = false;
        dc_book.layout.drop_cap = DropCapStyle::Typographic {
            font_family: None,
            lines: 3,
            gap_mm: 2.0,
        };
        let (dc_doc, _, _) = compile_document_with_library(
            &dc_work,
            &dc_book,
            &fonts,
            &lib,
            &AssetStore::default(),
            &BTreeMap::new(),
            &dc_book.imposition,
        )
        .expect("compile drop-cap guard work");
        let dc_text: String = common::extract_frame_lines(&dc_doc.pages()[0].frame, 0.0, 900.0)
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            dc_text.contains(must_keep),
            "drop cap ({label}) dropped opening text; expected {must_keep:?} in {dc_text:?}"
        );
    }
}

#[test]
fn typst_soft_wrap_preserves_mid_word_spans_and_long_words_while_wrapping_urls() {
    use std::collections::HashMap;

    use quire_core::edit::parse_inlines_markup;
    use quire_core::typeset::generate_typst_source;
    use typst::layout::{Frame, FrameItem};

    fn collect_raw_text(frame: &Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => collect_raw_text(&g.frame, out),
                FrameItem::Text(t) => out.push_str(&t.text),
                _ => {}
            }
        }
    }

    let compound = "Donaudampfschifffahrtsgesellschaftskapitän";
    assert_eq!(compound.chars().count(), 42);
    let url_slashes = "https://example.com/craft/bookbinding/signatures/imposition/guide";
    let url_unbroken = "https://example.com/verylongunbrokenurlpathsegmentwithoutslashes";
    assert!(url_slashes.chars().count() >= 60);
    assert!(url_unbroken.chars().count() >= 60);

    let work = Work {
        metadata: WorkMetadata {
            title: "Soft Wrap Guard".into(),
            authors: vec!["Quire".into()],
            language: Some("de".into()),
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(
                    parse_inlines_markup(
                        "She acted uncharacteristic<i>ally</i> and uncharacteristic<b>ally</b> today.",
                    )
                    .unwrap(),
                ),
                Block::paragraph(vec![Inline::Text(format!(
                    "Der {compound} las das Buch."
                ))]),
                Block::paragraph(vec![Inline::Text(format!(
                    "See {url_slashes} and {url_unbroken}"
                ))]),
            ],
            children: Vec::new(),
        }],
        ..Work::default()
    };

    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.include_title_page = false;

    let nodes = vec![&work.tree[0]];
    let typst_src = generate_typst_source(&work, &book, &nodes, &HashMap::new(), &BTreeMap::new());
    assert!(
        typst_src.contains("uncharacteristic\";#emph[#\"ally\";]"),
        "must not insert ZWSP mid-word before <i>: {typst_src}"
    );
    assert!(
        typst_src.contains("uncharacteristic\";#strong[#\"ally\";]"),
        "must not insert ZWSP mid-word before <b>: {typst_src}"
    );
    assert!(
        !typst_src.contains("uncharacteristic\";\u{200B}"),
        "unexpected ZWSP after mid-word stem: {typst_src}"
    );
    assert!(
        typst_src.contains(compound),
        "42-char German compound word must not be chopped with ZWSP: {typst_src}"
    );
    assert!(
        typst_src.contains("https://example.com/craft/\u{200B}"),
        "slash-delimited URL must keep soft-wrap ZWSP: {typst_src}"
    );
    assert!(
        typst_src.contains("https://example.com/verylongunbroken\u{200B}"),
        "60+ char unbroken URL must receive soft-wrap ZWSP: {typst_src}"
    );

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let lib = new_library();
    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &lib,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile soft-wrap guard work");
    assert!(
        !diag.warnings.iter().any(|w| w.contains("line overflows")),
        "60-char URLs must wrap cleanly without line overflow warnings: {:?}",
        diag.warnings
    );

    let mut raw_text = String::new();
    for page in doc.pages() {
        collect_raw_text(&page.frame, &mut raw_text);
    }
    assert!(
        !raw_text.contains("uncharacteristic\u{200B}"),
        "compiled frame must not split uncharacteristically with ZWSP: {raw_text:?}"
    );
    assert!(
        !raw_text.contains("Donaudampfschifffahrtsgesellschaftsk\u{200B}"),
        "compiled frame must not chop German compound with ZWSP: {raw_text:?}"
    );
}
