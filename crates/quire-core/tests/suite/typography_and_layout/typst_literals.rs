use std::collections::BTreeMap;

use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, TypographyPatch};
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
    // The warnings checked here are about type, not about the printer.
    session
        .set_imposition(
            1,
            ImpositionPatch {
                printer_checked: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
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
        .structured_warnings
        .iter()
        .filter(|w| !w.is_informational())
        .map(|w| &w.message)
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
                Block::list(
                    false,
                    vec![parse_inlines_markup("<i>9. List item</i> tail-F").unwrap()],
                ),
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
    // The warnings checked here are about type, not about the printer.
    session
        .set_imposition(
            1,
            ImpositionPatch {
                printer_checked: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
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
                include_neighbors: false,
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

fn line_broken(lines: &[&str]) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push(Inline::LineBreak);
        }
        if !l.is_empty() {
            out.push(Inline::Text((*l).to_string()));
        }
    }
    out
}

fn one_chapter_work(blocks: Vec<Block>) -> Work {
    Work {
        metadata: WorkMetadata {
            title: "Lines".into(),
            authors: vec!["Quire".into()],
            language: Some("en".into()),
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks,
            children: Vec::new(),
        }],
        ..Work::default()
    }
}

fn typst_source_for(work: &Work, edit: impl FnOnce(&mut quire_core::model::LayoutSpec)) -> String {
    use std::collections::HashMap;
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.include_title_page = false;
    edit(&mut book.layout);
    let nodes = vec![&work.tree[0]];
    quire_core::typeset::generate_typst_source(
        work,
        &book,
        &nodes,
        &HashMap::new(),
        &BTreeMap::new(),
    )
}

/// Preformatted text and short-lined paragraphs print one Typst paragraph per source line inside
/// one block that turns off the first-line indent, justification, and hyphenation and hangs the
/// turnovers; spaces keep their width and a blank line keeps its height.
#[test]
fn preformatted_and_verse_emit_one_unjustified_unhyphenated_paragraph_per_line() {
    let code = Block::Preformatted {
        content: line_broken(&["class Teal:", "    def run(self):", "", "        x  = 1"]),
        language: Some("python".into()),
    };
    // Kept indentation reaches verse as no-break spaces; ordinary leading spaces are collapsed
    // source whitespace (a newline after a break inside a styled run) and print nothing.
    let verse = Block::paragraph(vec![
        Inline::Text("Full fathom five".into()),
        Inline::LineBreak,
        Inline::Text("\u{00A0}\u{00A0}thy father lies".into()),
        Inline::LineBreak,
        Inline::Emphasis(vec![
            Inline::Text("Of his bones".into()),
            Inline::LineBreak,
            Inline::Text(" are coral made".into()),
        ]),
    ]);
    let long_lines = Block::paragraph(line_broken(&[&"long prose ".repeat(12), "tail"]));
    let work = one_chapter_work(vec![
        code.clone(),
        verse,
        long_lines,
        Block::BlockQuote(vec![code]),
    ]);

    let src = typst_source_for(&work, |_| {});
    let nb = '\u{00A0}';
    let turnover = "#let quire-turnover(indent, unbroken: (), lead: \"\", lead-piece: \"\", body) = context { let col = ";
    let code_open = "breakable: true)[#set text(hyphenate: false, ligatures: false)\n#set par(first-line-indent: 0pt, justify: false, hanging-indent: 2em)\n\n#show par:";
    let code_lines = format!(
        "if ind-fits {{ indent }} else if keep > 0 {{ \"\\u{{00A0}}\" * keep }}; body }}\n\n#\"class Teal:\";\n\n#quire-turnover(\"{}\", unbroken: (\"self):\",), lead: \"def\")[#\"def run(\";#box(width: 0pt)#\"self):\";]\n\n~\n\n#quire-turnover(\"{}\", unbroken: (\"x{nb}\",), lead: \"x{nb}\")[#\"x{nb} = 1\";]\n\n]",
        nb.to_string().repeat(4),
        nb.to_string().repeat(8)
    );
    assert_eq!(
        src.matches(code_open).count(),
        2,
        "code at top level and inside a blockquote: {src}"
    );
    assert_eq!(src.matches(&code_lines).count(), 2, "{src}");
    assert!(
        src.contains(&format!(
            "breakable: true)[#set text(hyphenate: false)\n#set par(first-line-indent: 0pt, justify: false, hanging-indent: 1em)\n\n{turnover}"
        )),
        "{src}"
    );
    assert!(
        src.contains(&format!(
            "if ind-fits {{ indent }} else if keep > 0 {{ \"\\u{{00A0}}\" * keep }}; body }}\n\n#\"Full fathom five\";\n\n#quire-turnover(\"{nb}{nb}\", lead: \"thy\")[#\"thy father lies\";]\n\n#emph[#\"Of his bones\";]\n\n#emph[#\"are coral made\";]\n\n]"
        )),
        "{src}"
    );
    assert!(
        src.contains("#linebreak()")
            && src
                .matches("#set par(first-line-indent: 0pt, justify: false, hanging-indent")
                .count()
                == 3,
        "long line-broken prose keeps the prose path: {src}"
    );
    assert!(!src.contains("quire-monospace-font"), "{src}");
    assert_eq!(
        src.matches("#set text(hyphenate: false, ligatures: false)")
            .count(),
        2,
        "preformatted text in the body font keeps body size and drops ligatures: {src}"
    );

    let with_font = typst_source_for(&work, |l| l.monospace_font = Some(" Fira Mono ".into()));
    assert!(
        with_font.contains("#let quire-monospace-font = (\"Fira Mono\""),
        "{with_font}"
    );
    assert_eq!(
        with_font
            .matches(
                "#set text(font: quire-monospace-font, size: 0.9em, hyphenate: false, ligatures: false)"
            )
            .count(),
        2,
        "{with_font}"
    );
}

/// A paragraph with at most one non-blank line (an EPUB `<p>` that ends with `<br/>`, a DOCX
/// trailing Shift+Enter, breaks inside a styled run) is prose: it keeps the prose path and its
/// first-line indent, and emits exactly what the same paragraph without its breaks emits, plus
/// the breaks themselves.
#[test]
fn a_paragraph_with_one_non_blank_line_keeps_the_prose_emission() {
    use quire_core::testkit::run_seeded;
    run_seeded("one_line_prose_emission", 120, |_, rng| {
        let text = |s: &str| Inline::Text(s.into());
        let words = *rng.choose(&["\"Yes,\" she said.", "Short.", "紅樓夢", "a b"]);
        let line = if rng.bool_pct(30) {
            Inline::Emphasis(vec![text(words)])
        } else {
            text(words)
        };
        let mut content = Vec::new();
        for _ in 0..rng.range(3) {
            content.push(Inline::LineBreak);
        }
        if rng.bool_pct(25) {
            content.push(Inline::Strong(vec![Inline::LineBreak]));
        }
        content.push(line.clone());
        for _ in 0..rng.range(3) {
            content.push(Inline::LineBreak);
        }
        if !content
            .iter()
            .any(|i| matches!(i, Inline::LineBreak | Inline::Strong(_)))
        {
            content.push(Inline::LineBreak);
        }
        let lead = Block::paragraph(vec![text("Lead paragraph.")]);
        let with_breaks = one_chapter_work(vec![lead.clone(), Block::paragraph(content.clone())]);
        let without = one_chapter_work(vec![lead, Block::paragraph(vec![line])]);

        let src = typst_source_for(&with_breaks, |_| {});
        assert!(!src.contains("hanging-indent"), "{content:?}: {src}");
        assert_eq!(
            src.replace("#linebreak()", "").replace("#strong[]", ""),
            typst_source_for(&without, |_| {}),
            "{content:?}"
        );
    });
}

/// Prose paragraphs without line breaks emit exactly the Typst they emitted before preformatted
/// text and verse existed, whatever the layout says about monospace fonts.
#[test]
fn prose_paragraph_emission_is_unchanged_by_line_structured_blocks() {
    use quire_core::model::TextAlign;
    let work = one_chapter_work(vec![
        Block::paragraph(vec![Inline::Text(
            "First paragraph after the heading.".into(),
        )]),
        Block::paragraph(vec![
            Inline::Text("Second with ".into()),
            Inline::Emphasis(vec![Inline::Text("emphasis".into())]),
            Inline::Text(".".into()),
        ]),
        Block::aligned_paragraph(line_broken(&["Centered", "short"]), Some(TextAlign::Center)),
    ]);
    let expected = "#par(first-line-indent: 0pt)[#\"First paragraph after the heading.\";]\n\n\
#\"Second with\"; #emph[#\"emphasis\";]#\".\";\n\n\
#[#set align(center)\n#par(justify: false, first-line-indent: 0pt)[#\"Centered\";#linebreak()#\"short\";]]\n\n";
    for mono in [None, Some("Fira Mono".to_string())] {
        let src = typst_source_for(&work, |l| l.monospace_font = mono.clone());
        assert!(src.contains(expected), "{src}");
        assert!(!src.contains("hanging-indent"), "{src}");
        assert_eq!(
            src.contains("quire-monospace-font"),
            mono.is_some(),
            "only a set monospace font adds its preamble binding: {src}"
        );
    }
}

/// On the printed page a code line starts at the text edge even with a book-wide indent, its
/// leading spaces keep their width, a blank code line keeps its height, and a verse line that
/// wraps turns over with a hanging indent, ragged right and unhyphenated, while justified prose
/// stays justified.
#[test]
fn preformatted_and_verse_lines_keep_their_shape_on_the_page() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let prose = "The binder folds each sheet, gathers the signatures, and sews them through the fold \
                 so the book opens flat and stays together for generations of careful readers.";
    let long_verse = "Those are pearls that were his eyes, nothing of him that doth fade but doth \
                      suffer a sea change into something rich and strange, sea nymphs hourly ring his knell";
    let work = one_chapter_work(vec![
        Block::paragraph(vec![Inline::Text(prose.into())]),
        Block::paragraph(vec![Inline::Text(prose.into())]),
        Block::Preformatted {
            content: line_broken(&["alpha()", "", "beta()", "    gamma()", "gamma()"]),
            language: None,
        },
        Block::paragraph(line_broken(&[
            "Full fathom five",
            "Thy father lies",
            long_verse,
        ])),
    ]);
    let mut project = Project::from_work(work);
    {
        let l = &mut project.volumes[0].layout;
        l.include_title_page = false;
        l.justify = true;
        l.hyphenate = true;
        l.indent_em = 1.5;
    }
    let book = project.volumes[0].clone();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &project.image_overrides,
        &book.imposition,
    )
    .expect("compile");
    let lines: Vec<_> = doc
        .pages()
        .iter()
        .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 10_000.0))
        .collect();
    let find = |needle: &str| {
        lines
            .iter()
            .find(|l| l.text.trim_start_matches('\u{00A0}').starts_with(needle))
            .unwrap_or_else(|| panic!("no line starting {needle:?}: {lines:#?}"))
    };
    let pt = book.layout.font_size_pt;

    // Justified prose: the first lines of both paragraphs end on one right edge.
    let prose_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.text.contains("binder") || l.text.contains("signatures"))
        .collect();
    let right_edge = prose_lines
        .iter()
        .map(|l| l.max_x_pt)
        .fold(f64::MIN, f64::max);
    let left_edge = lines.iter().map(|l| l.min_x_pt).fold(f64::MAX, f64::min);
    let indented_prose = find("The binder");
    assert!(
        lines
            .iter()
            .filter(|l| l.text.starts_with("The binder"))
            .any(|l| l.min_x_pt > left_edge + pt),
        "the second prose paragraph keeps its first-line indent: {indented_prose:?}"
    );

    let alpha = find("alpha()");
    let beta = find("beta()");
    let gamma_plain = lines
        .iter()
        .find(|l| l.text == "gamma()")
        .expect("plain gamma");
    let gamma_indented = lines
        .iter()
        .find(|l| l.text.contains("gamma()") && l.text.starts_with('\u{00A0}'))
        .unwrap_or_else(|| panic!("leading spaces survive as glyphs: {lines:#?}"));
    assert!(
        (alpha.min_x_pt - left_edge).abs() < 0.5,
        "no first-line indent on code: {alpha:?}"
    );
    let pitch = gamma_plain.y_pt - gamma_indented.y_pt;
    assert!(pitch > 0.0);
    assert!(
        ((beta.y_pt - alpha.y_pt) - 2.0 * pitch).abs() < 0.5,
        "a blank code line keeps one line of height: alpha {alpha:?} beta {beta:?} pitch {pitch}"
    );
    assert!(
        gamma_indented.max_x_pt - gamma_plain.max_x_pt > 1.0,
        "four leading spaces push the line right: {gamma_indented:?} vs {gamma_plain:?}"
    );

    let first_verse = find("Full fathom five");
    assert!(
        (first_verse.min_x_pt - left_edge).abs() < 0.5,
        "{first_verse:?}"
    );
    let pearl_start = find("Those are pearls");
    let pearl_idx = lines
        .iter()
        .position(|l| std::ptr::eq(l, pearl_start))
        .unwrap();
    let turnover = &lines[pearl_idx + 1];
    assert!(
        turnover.text.contains("sea")
            || turnover.text.contains("knell")
            || turnover.text.contains("change"),
        "the long verse line wraps: {lines:#?}"
    );
    assert!(
        (turnover.min_x_pt - (left_edge + pt)).abs() < 0.5,
        "verse turnovers hang by 1em: {turnover:?} (edge {left_edge})"
    );
    assert!(
        pearl_start.max_x_pt < right_edge - 0.5,
        "verse is set ragged right: {pearl_start:?} vs edge {right_edge}"
    );
    for l in [pearl_start, turnover] {
        assert!(!l.text.ends_with('-'), "verse is not hyphenated: {l:?}");
    }
}

/// One printed line of a laid-out page: its baseline, where its first visible glyph starts, where
/// it ends, and its text exactly as the PDF text layer holds it (runs joined with nothing added).
#[derive(Debug)]
struct PrintedLine {
    y_pt: f64,
    start_x_pt: f64,
    end_x_pt: f64,
    text: String,
}

/// The printed lines of `pages` whose baseline lies between `min_y_pt` and `max_y_pt`, in reading
/// order.
fn printed_lines(pages: &[typst_layout::Page], min_y_pt: f64, max_y_pt: f64) -> Vec<PrintedLine> {
    use typst::layout::{Frame, FrameItem, Transform};
    struct Run {
        y: f64,
        x: f64,
        visible_x: Option<f64>,
        end_x: f64,
        text: String,
    }
    fn walk(frame: &Frame, transform: Transform, out: &mut Vec<Run>) {
        for (pos, item) in frame.items() {
            let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
            match item {
                FrameItem::Group(group) => {
                    walk(&group.frame, local.pre_concat(group.transform), out)
                }
                FrameItem::Text(text) => {
                    let x = local.tx.to_pt();
                    let mut end_x = x;
                    let mut visible_x = None;
                    for glyph in &text.glyphs {
                        if visible_x.is_none()
                            && !text.text[glyph.range()].chars().all(char::is_whitespace)
                        {
                            visible_x = Some(end_x);
                        }
                        end_x += glyph.x_advance.at(text.size).to_pt();
                    }
                    out.push(Run {
                        y: local.ty.to_pt(),
                        x,
                        visible_x,
                        end_x,
                        text: text.text.to_string(),
                    });
                }
                _ => {}
            }
        }
    }
    let mut lines = Vec::new();
    for page in pages {
        let mut runs = Vec::new();
        walk(&page.frame, Transform::identity(), &mut runs);
        runs.retain(|r| r.y >= min_y_pt && r.y <= max_y_pt);
        runs.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut page_lines: Vec<PrintedLine> = Vec::new();
        for run in runs {
            let line = match page_lines.last_mut() {
                Some(line) if (run.y - line.y_pt).abs() <= 1.0 => line,
                _ => {
                    page_lines.push(PrintedLine {
                        y_pt: run.y,
                        start_x_pt: f64::MAX,
                        end_x_pt: f64::MIN,
                        text: String::new(),
                    });
                    page_lines.last_mut().unwrap()
                }
            };
            if let Some(x) = run.visible_x {
                line.start_x_pt = line.start_x_pt.min(x);
            }
            line.end_x_pt = line.end_x_pt.max(run.end_x);
            line.text.push_str(&run.text);
        }
        lines.extend(page_lines.into_iter().filter(|l| l.start_x_pt < f64::MAX));
    }
    lines
}

fn without_spaces(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Splits `printed` into the printed lines of each source line in turn: the text of each group,
/// spaces aside, is exactly its source line, so nothing was added (a hyphen, `U+200B`) or lost.
fn group_by_source<'a>(printed: &'a [PrintedLine], sources: &[String]) -> Vec<&'a [PrintedLine]> {
    let first = without_spaces(&sources[0]);
    let mut at = printed
        .iter()
        .position(|l| first.starts_with(&without_spaces(&l.text)))
        .unwrap_or_else(|| panic!("no printed line starts {first:?}: {printed:#?}"));
    let mut groups = Vec::new();
    for source in sources {
        let want = without_spaces(source);
        let start = at;
        let mut got = String::new();
        while got != want {
            let line = printed
                .get(at)
                .unwrap_or_else(|| panic!("ran out of lines printing {source:?}: got {got:?}"));
            got.push_str(&without_spaces(&line.text));
            assert!(
                want.starts_with(&got),
                "printed text differs from the source line {source:?}: {got:?}"
            );
            at += 1;
        }
        groups.push(&printed[start..at]);
    }
    groups
}

/// A long line of code turns over only after code punctuation or at a space, never inside a name
/// that a line could hold, and adds nothing to the text the PDF holds; a run longer than any line
/// breaks inside rather than running past the margin. Its turnovers hang under the line's own text, a
/// turnover indent further in, measured in the font that sets it: no further than 55% of the
/// column, and no further than leaves room for the line's longest unbreakable stretch, so text
/// that fits the column never runs past it. An indented verse line hangs the same way under its
/// own text.
#[test]
fn long_code_and_verse_lines_turn_over_under_their_own_indent_without_splitting_names() {
    use quire_core::model::MM_TO_PT;
    use quire_core::testkit::run_seeded;
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    const SYLLABLES: [&str; 12] = [
        "find", "by", "remote", "order", "customer", "handle", "value", "item", "map", "get", "to",
        "id",
    ];
    const JOINERS: [&str; 9] = [".", "(", ", ", ").", "/", "=", " = ", "::", "["];
    const INDENTS: [usize; 11] = [0, 2, 4, 8, 12, 16, 20, 24, 30, 34, 38];
    // Names stay under the long-name run, so an underscore never breaks one.
    let name = |rng: &mut quire_core::testkit::SeededRng, max: usize| {
        let target = 3 + rng.range(max - 2);
        let mut out = String::new();
        loop {
            let syl = *rng.choose(&SYLLABLES);
            if !out.is_empty() && out.len() + syl.len() > target {
                break;
            }
            if out.is_empty() {
                out.push_str(syl);
            } else {
                out.push_str(&syl[..1].to_uppercase());
                out.push_str(&syl[1..]);
            }
        }
        out
    };
    let repro = "x = service.findByIdentifierOrThrowRemoteExceptionWhenMissing(id).andThenCallTheRemoteExceptionHandler();";
    let long_snake =
        "config = configuration_value_for_the_remote_exception_handler_in_the_production_cluster;";
    // Longer than any line holds, so it is the one run that may break inside.
    let blob =
        "eyJzdWIiOiIxMjMiLCJuYW1lIjoiU2FtIE5ld21hbiIsImV4cCI6MTYwNjc0MTczNiwiZ3JhbnQiOiJyZWFkIn0";

    run_seeded("code_turnovers", 3, |_, rng| {
        let generated = |rng: &mut quire_core::testkit::SeededRng, i: usize| {
            let mut line = format!(
                "{}v{i} = {}",
                " ".repeat(*rng.choose(&INDENTS)),
                name(rng, 14)
            );
            for _ in 0..3 + rng.range(6) {
                line.push_str(rng.choose(&JOINERS));
                if rng.bool_pct(20) {
                    let head = name(rng, 7);
                    let tail = name(rng, 7);
                    line.push_str(&format!("{}_{}", head.to_lowercase(), tail.to_lowercase()));
                } else {
                    line.push_str(&name(rng, 14));
                }
            }
            line.push_str(");");
            line
        };
        let mut top: Vec<String> = [0, 12, 34, 38]
            .iter()
            .map(|n| format!("{}{repro}", " ".repeat(*n)))
            .collect();
        top.push(format!("        {long_snake}"));
        top.push(format!("        token = {blob};"));
        top.extend((0..12).map(|i| generated(rng, i)));
        let mut quoted: Vec<String> = [0, 34, 38]
            .iter()
            .map(|n| format!("{}{repro}", " ".repeat(*n)))
            .collect();
        quoted.extend((12..18).map(|i| generated(rng, i)));
        let nb = "\u{00A0}".repeat(6);
        let long_verse = "Those are pearls that were his eyes, nothing of him that doth fade but \
                          doth suffer a sea change into something rich and strange";
        let as_code = |lines: &[String]| Block::Preformatted {
            content: line_broken(&lines.iter().map(String::as_str).collect::<Vec<_>>()),
            language: None,
        };
        let work = one_chapter_work(vec![
            as_code(&top),
            Block::BlockQuote(vec![as_code(&quoted)]),
            Block::paragraph(vec![
                Inline::Text("Full fathom five".into()),
                Inline::LineBreak,
                Inline::Text("Thy father lies".into()),
                Inline::LineBreak,
                Inline::Text(format!("{nb}{long_verse}")),
            ]),
        ]);
        let mut project = Project::from_work(work);
        let layout = {
            let l = &mut project.volumes[0].layout;
            l.include_title_page = false;
            l.trim_width_mm = 130.0;
            l.margin_inner_mm = 15.0;
            l.margin_outer_mm = 15.0;
            // Preformatted text without a monospace font prints at the body size; 9pt keeps the
            // fixture's long names inside the column.
            l.font_size_pt = 9.0;
            l.clone()
        };
        let book = project.volumes[0].clone();
        let (doc, _, _) = compile_document_with_library(
            project.work().unwrap(),
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &project.image_overrides,
            &book.imposition,
        )
        .expect("compile");
        let printed = printed_lines(
            doc.pages(),
            layout.margin_top_mm * MM_TO_PT,
            (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT,
        );
        assert!(
            printed.iter().all(|l| !l.text.contains('\u{200B}')),
            "{printed:#?}"
        );

        // Without a monospace font, preformatted text keeps the body size.
        let code_em = layout.font_size_pt;
        let page_left = layout.margin_inner_mm * MM_TO_PT;
        let column = (layout.trim_width_mm - 30.0) * MM_TO_PT;
        let mut turnovers = 0;
        // Both code blocks print in source order, so one pass groups every line.
        let sources: Vec<String> = top.iter().chain(&quoted).cloned().collect();
        let groups = group_by_source(&printed, &sources);
        let quote_left = page_left + 8.0 * MM_TO_PT;
        let quote_column = column - 12.0 * MM_TO_PT;
        for (i, (source, lines)) in sources.iter().zip(groups).enumerate() {
            let (left, column) = if i < top.len() {
                (page_left, column)
            } else {
                (quote_left, quote_column)
            };
            let cap = 0.55 * column;
            let first = &lines[0];
            let indent_w = first.start_x_pt - left;
            let room_bound = source.contains(repro);
            for pair in lines.windows(2) {
                let (a, b) = (pair[0].text.trim_end(), pair[1].text.trim_start());
                let (end, start) = (a.chars().last().unwrap(), b.chars().next().unwrap());
                assert!(
                    !(end.is_alphanumeric() && start.is_alphanumeric()) || source.contains(blob),
                    "a name splits across lines: {a:?} / {b:?}"
                );
                assert!(
                    end != '_' || source.contains(long_snake),
                    "a short name splits at its underscore: {a:?} / {b:?}"
                );
            }
            for line in lines {
                assert!(
                    line.end_x_pt <= left + column + 0.5,
                    "{source:?} runs past the column ({:.1}pt): {line:?}",
                    left + column
                );
            }
            for turnover in &lines[1..] {
                turnovers += 1;
                let hang = turnover.start_x_pt - left;
                if indent_w < 0.5 {
                    assert!(
                        (hang - 2.0 * code_em).abs() < 0.6,
                        "{source:?}: {turnover:?}"
                    );
                } else if room_bound {
                    assert!(
                        hang >= 2.0 * code_em - 0.6 && hang <= cap + 0.6,
                        "{source:?}: {turnover:?}"
                    );
                } else {
                    let expected = (indent_w + 2.0 * code_em).min(cap);
                    assert!(
                        (hang - expected).abs() < 0.6,
                        "{source:?}: hang {hang:.2} expected {expected:.2} ({turnover:?})"
                    );
                    if indent_w + 2.0 * code_em <= cap {
                        assert!(
                            turnover.start_x_pt > first.start_x_pt + code_em,
                            "a turnover reads as deeper than its own line: {first:?} / {turnover:?}"
                        );
                    }
                }
            }
        }
        assert!(turnovers >= 8, "the long lines wrap: {printed:#?}");

        let verse = group_by_source(&printed, &[format!("{nb}{long_verse}")])[0];
        assert!(verse.len() >= 2, "{verse:#?}");
        let indent_w = verse[0].start_x_pt - page_left;
        assert!(indent_w > 1.0, "{verse:#?}");
        for turnover in &verse[1..] {
            assert!(
                (turnover.start_x_pt - page_left - (indent_w + layout.font_size_pt)).abs() < 0.6,
                "an indented verse line hangs 1em under its own text: {verse:#?}"
            );
        }
    });
}

/// A verse paragraph whose nearest printing neighbour above it in the same container (top level
/// or one blockquote) is also verse is the next stanza: its block opens one line further down.
/// Verse after prose, a heading, or a blockquote keeps the ordinary paragraph gap, and a
/// paragraph that prints nothing does not separate two stanzas.
#[test]
fn consecutive_verse_paragraphs_are_separated_by_one_blank_line() {
    use quire_core::testkit::run_seeded;
    #[derive(Clone, Copy)]
    enum Shape {
        Verse,
        Prose,
        Heading,
        Empty,
    }
    fn block(shape: Shape) -> Block {
        match shape {
            Shape::Verse => Block::paragraph(line_broken(&["Full fathom five", "thy father lies"])),
            Shape::Prose => Block::paragraph(vec![Inline::Text("A prose paragraph.".into())]),
            Shape::Heading => Block::Heading {
                level: 2,
                content: vec![Inline::Text("Song".into())],
                align: None,
            },
            Shape::Empty => Block::paragraph(Vec::new()),
        }
    }
    /// Appends the expected stanza flag of every verse block in `shapes`, in emission order.
    fn expect(shapes: &[Shape], out: &mut Vec<bool>) {
        let mut prev_verse = false;
        for shape in shapes {
            match shape {
                Shape::Verse => {
                    out.push(prev_verse);
                    prev_verse = true;
                }
                Shape::Empty => {}
                Shape::Prose | Shape::Heading => prev_verse = false,
            }
        }
    }
    let leading = quire_core::model::LayoutSpec::default().leading_pt;
    run_seeded("verse_stanza_gap", 150, |_, rng| {
        let pick = |rng: &mut quire_core::testkit::SeededRng, heading: bool| {
            let shapes: &[Shape] = if heading {
                &[
                    Shape::Verse,
                    Shape::Verse,
                    Shape::Prose,
                    Shape::Heading,
                    Shape::Empty,
                ]
            } else {
                &[Shape::Verse, Shape::Verse, Shape::Prose, Shape::Empty]
            };
            *rng.choose(shapes)
        };
        // A short lead paragraph keeps any drop cap off the generated blocks.
        let mut blocks = vec![block(Shape::Prose)];
        let mut expected = Vec::new();
        let mut run: Vec<Shape> = Vec::new();
        for _ in 0..1 + rng.range(8) {
            if rng.bool_pct(20) {
                expect(&run, &mut expected);
                run.clear();
                let inner: Vec<Shape> = (0..1 + rng.range(4)).map(|_| pick(rng, false)).collect();
                expect(&inner, &mut expected);
                blocks.push(Block::BlockQuote(inner.iter().map(|s| block(*s)).collect()));
            } else {
                let shape = pick(rng, true);
                run.push(shape);
                blocks.push(block(shape));
            }
        }
        expect(&run, &mut expected);

        let src = typst_source_for(&one_chapter_work(blocks.clone()), |_| {});
        let verse_rule = "breakable: true)[#set text(hyphenate: false)\n";
        let gaps: Vec<bool> = src
            .match_indices(verse_rule)
            .map(|(at, _)| {
                let open = src[..at].rfind("#block(above: ").expect("block opens");
                let head = &src[open + "#block(above: ".len()..at];
                let (above, rest) = head.split_once("pt, below: ").expect("above");
                let below = rest.trim_end_matches("pt, ").trim_end_matches("pt");
                let extra = above.parse::<f64>().unwrap() - below.parse::<f64>().unwrap();
                assert!(
                    extra.abs() < 0.01 || (extra - leading).abs() < 0.01,
                    "the extra gap is none or one line: {head}"
                );
                extra > 0.01
            })
            .collect();
        assert_eq!(gaps, expected, "{blocks:?}\n{src}");
    });
}

/// On the page, the lines of one stanza sit one line pitch apart and two stanzas sit two pitches
/// apart, at top level and inside a blockquote, while verse right after prose follows at the
/// ordinary paragraph distance. A compile that sets verse records how many paragraphs took that
/// path in one informational note; a book without verse gets none.
#[test]
fn stanzas_print_a_blank_line_apart_and_the_compile_records_the_verse_paragraphs() {
    use quire_core::diagnostics::WarningDetail;
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let stanza = |a: &str, b: &str| Block::paragraph(line_broken(&[a, b]));
    let compile = |blocks: Vec<Block>| {
        let mut project = Project::from_work(one_chapter_work(blocks));
        project.volumes[0].layout.include_title_page = false;
        project.volumes[0].layout.drop_cap = quire_core::model::DropCapStyle::None;
        let book = project.volumes[0].clone();
        let (doc, diagnostics, _) = compile_document_with_library(
            project.work().unwrap(),
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &project.image_overrides,
            &book.imposition,
        )
        .expect("compile");
        let lines: Vec<_> = doc
            .pages()
            .iter()
            .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 10_000.0))
            .collect();
        (
            lines,
            diagnostics.structured_warnings,
            book.layout.leading_pt,
        )
    };
    let (lines, warnings, pitch) = compile(vec![
        Block::paragraph(vec![Inline::Text("Prose opens the chapter.".into())]),
        stanza("Alpha one", "Alpha two"),
        stanza("Beta one", "Beta two"),
        Block::paragraph(vec![Inline::Text("Prose between.".into())]),
        stanza("Gamma one", "Gamma two"),
        Block::BlockQuote(vec![
            stanza("Delta one", "Delta two"),
            stanza("Epsilon one", "Epsilon two"),
        ]),
    ]);
    let y = |needle: &str| {
        lines
            .iter()
            .find(|l| l.text.starts_with(needle))
            .unwrap_or_else(|| panic!("no line {needle:?}: {lines:#?}"))
            .y_pt
    };
    let close = |a: f64, b: f64| (a - b).abs() < 0.5;
    for (first, second) in [("Alpha one", "Alpha two"), ("Delta one", "Delta two")] {
        assert!(close(y(second) - y(first), pitch), "{first}: {lines:#?}");
    }
    for (last, next) in [("Alpha two", "Beta one"), ("Delta two", "Epsilon one")] {
        assert!(
            close(y(next) - y(last), 2.0 * pitch),
            "a blank line between stanzas {last} and {next}: {lines:#?}"
        );
    }
    for (prose, verse) in [("Prose opens", "Alpha one"), ("Prose between", "Gamma one")] {
        assert!(
            close(y(verse) - y(prose), pitch),
            "verse after prose keeps the paragraph gap: {lines:#?}"
        );
    }
    let notes: Vec<_> = warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(WarningDetail::VerseParagraphsSet { count }) => {
                assert!(w.is_informational());
                Some(*count)
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes, vec![5], "{warnings:#?}");

    let (_, prose_only, _) = compile(vec![
        Block::paragraph(vec![Inline::Text("Only prose here.".into())]),
        Block::paragraph(line_broken(&[&"long prose ".repeat(12), "tail"])),
    ]);
    assert!(
        !prose_only
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::VerseParagraphsSet { .. }))),
        "{prose_only:#?}"
    );
}

#[test]
fn preformatted_wrapping_preserves_styled_indent_deep_line_one_ellipses_medium_snake_graphemes_and_non_masking()
 {
    use quire_core::model::MM_TO_PT;

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let medium_snake = "service_configuration_value";
    let ellipsis_line = "fn spread(prefix_alpha, prefix_beta, prefix_gamma, ...trailingArgs)";
    let combining_blob: String = "e\u{0301}".repeat(38);
    let deep_indent_wide = format!(
        "{}wide_first_stretch_that_is_glued_to_a_deep_indent",
        " ".repeat(44)
    );
    let huge_blob = "A".repeat(80);
    let masked_check =
        format!("                                {huge_blob} medium_fixed_stretch_here");

    let blocks = vec![
        Block::Preformatted {
            content: vec![
                // Styled leading indent must peel through outer Emphasis so turnovers hang under
                // the line's indent rather than falling back to the block margin.
                Inline::Emphasis(vec![Inline::Text(
                    "        styled_indented_line_with_enough_words_to_wrap_onto_a_second_turnover_line_here"
                        .into(),
                )]),
                Inline::LineBreak,
                Inline::Text(deep_indent_wide),
                Inline::LineBreak,
                Inline::Text(format!("    result = prefix_call(arg_a, arg_b, {medium_snake})")),
                Inline::LineBreak,
                Inline::Text(ellipsis_line.into()),
                Inline::LineBreak,
                // Overlong unbroken run split across adjacent inline style boundaries.
                Inline::Text("aaaaaaaaaaaaaa".into()),
                Inline::Emphasis(vec![Inline::Text("bbbbbbbbbbbbbb".into())]),
                Inline::Strong(vec![Inline::Text("cccccccccccccc".into())]),
                Inline::LineBreak,
                Inline::Text(combining_blob),
                Inline::LineBreak,
                Inline::Text(masked_check),
            ],
            language: None,
        },
    ];

    let work = one_chapter_work(blocks);
    let mut project = Project::from_work(work);
    let layout = {
        let l = &mut project.volumes[0].layout;
        l.include_title_page = false;
        l.trim_width_mm = 115.0;
        l.margin_inner_mm = 15.0;
        l.margin_outer_mm = 15.0;
        l.font_size_pt = 9.0;
        l.clone()
    };
    let book = project.volumes[0].clone();
    let (doc, diag, _) = compile_document_with_library(
        project.work().unwrap(),
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &project.image_overrides,
        &book.imposition,
    )
    .expect("compile preformatted edge cases");

    let left = layout.margin_inner_mm * MM_TO_PT;
    let column = (layout.trim_width_mm - 30.0) * MM_TO_PT;
    let lines = printed_lines(
        doc.pages(),
        layout.margin_top_mm * MM_TO_PT,
        (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT,
    );

    // Every single rendered line (including deep line-1 indent, cross-inline run, and non-masked
    // fixed stretch) must stay strictly inside the column.
    for line in &lines {
        assert!(
            line.end_x_pt <= left + column + 0.6,
            "preformatted line overflowed column ({:.1}pt): {line:?}",
            left + column
        );
    }

    // Medium snake_case name that fits a line must appear whole on one line, never split at `_`.
    assert!(
        lines.iter().any(|l| l.text.contains(medium_snake)),
        "medium snake_case name should stay intact on one line: {lines:#?}"
    );

    // Ellipsis `...trailingArgs` must never split the dots (`..` / `.`).
    assert!(
        lines.iter().any(|l| l.text.contains("...trailingArgs")),
        "ellipsis must stay intact without splitting dots: {lines:#?}"
    );

    // Combining acute accents must never start a wrapped line detached from their base `e`.
    for line in &lines {
        assert!(
            !line.text.starts_with('\u{0301}'),
            "combining mark was split away from its base character: {line:?}"
        );
    }

    // Styled leading indent line must have a turnover indented deeper than the bare 2em floor.
    let styled_idx = lines
        .iter()
        .position(|l| l.text.contains("styled_indented_line"))
        .expect("styled indented line");
    assert!(
        lines[styled_idx].start_x_pt > left + 1.0,
        "styled line kept its leading indent: {:?}",
        lines[styled_idx]
    );

    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(quire_core::diagnostics::WarningDetail::PreformattedLinesExceedMeasure { .. })
        )),
        "expected PreformattedLinesExceedMeasure warning: {:?}",
        diag.structured_warnings
    );
}

#[test]
fn printed_code_reports_missing_code_font_glyphs_and_non_fixed_pitch_monospace_pick() {
    use quire_core::diagnostics::WarningDetail;
    use quire_core::session::TypographyPatch;

    let work = one_chapter_work(vec![Block::Preformatted {
        // Contains Tibetan characters missing from Liberation Serif.
        content: vec![Inline::Text("let tibetan = \"བོད\";".into())],
        language: None,
    }]);
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    session
        .set_typography(
            1,
            TypographyPatch {
                monospace_font: Some(Some("Liberation Serif".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let diag = session.compile_and_inspect(1).unwrap();
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::MonospaceFontNotFixedPitch { font_family })
                if font_family == "Liberation Serif"
        )),
        "expected MonospaceFontNotFixedPitch: {:?}",
        diag.structured_warnings
    );
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::MonospaceFontMissingGlyphs { font_family, count, .. })
                if font_family == "Liberation Serif" && *count >= 2
        )),
        "expected MonospaceFontMissingGlyphs: {:?}",
        diag.structured_warnings
    );
}

#[test]
fn multiline_image_caption_text_emits_typst_linebreaks() {
    use quire_core::model::AssetId;
    use quire_core::typeset::{PreparedAsset, generate_typst_source};
    use std::collections::HashMap;

    let mut work = one_chapter_work(vec![Block::Image {
        asset_id: AssetId("fig.png".into()),
        alt: "Figure".into(),
        caption: Some("First caption line\nSecond caption line".into()),
    }]);
    work.assets
        .insert("fig.png", "image/png", common::make_png(120, 80));
    let book = Project::from_work(work.clone()).volumes[0].clone();
    let nodes = work.reading_order_nodes();
    let mut prepared = HashMap::new();
    prepared.insert(
        AssetId("fig.png".into()),
        PreparedAsset {
            vpath: "assets/fig.png".into(),
            width_px: Some(120),
            height_px: Some(80),
            intrinsic_size: Some((120.0, 80.0)),
            faded_vpaths: Default::default(),
        },
    );
    let src = generate_typst_source(&work, &book, &nodes, &prepared, &BTreeMap::new());
    assert!(
        src.contains("First caption line\";#linebreak()#\"Second caption line"),
        "embedded newline in Caption::Text must emit #linebreak():\n{src}"
    );
}
