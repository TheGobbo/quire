use super::finder::find_match_char_ranges;
use super::samples::SampleCursor;
use super::smarten::{RuleMask, SmartPass};
use super::*;
use crate::model::LiteraryNode;
use crate::policy::MAX_PREVIEW_BYTES;
use crate::testkit::run_seeded;

fn exact() -> ReplaceOptions {
    ReplaceOptions {
        caption_placements: false,
        own_only: false,
        case_sensitive: true,
        include_titles: false,
        whole_word: false,
        regex: false,
        samples: SampleWindow::default(),
        skip: None,
        only: None,
    }
}

fn folded() -> ReplaceOptions {
    ReplaceOptions {
        case_sensitive: false,
        ..exact()
    }
}

/// Makes a replacement in the one block of a chapter and gives the number of changes.
fn replace_in_block(block: &mut Block, find: &str, replace: &str, opts: &ReplaceOptions) -> usize {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![block.clone()],
            children: vec![],
        }],
        ..Work::default()
    };
    let overrides = &mut BTreeMap::new();
    let report = replace_text(&mut work, overrides, None, find, replace, opts, false).unwrap();
    *block = work.tree[0].blocks.remove(0);
    report.replacements
}

#[test]
fn smarten_fixes_quotes_measurements_elisions_and_is_idempotent() {
    assert_eq!(
        smarten_text("An Ordinary Person“s Daily Life -- \"hello\"..."),
        "An Ordinary Person’s Daily Life — “hello”…"
    );
    assert_eq!(
        smarten_text(r#"Cut 12" x 5' 6" board"#),
        "Cut 12″ x 5′ 6″ board"
    );
    assert_eq!(
        smarten_text("'90s rock 'n' roll, 'tis 'em"),
        "’90s rock ’n’ roll, ’tis ’em"
    );
    assert_eq!(smarten_text("''But wait''"), "“But wait”");
    assert_eq!(smarten_text("\"1999\""), "“1999”");
    assert_eq!(
        smarten_text("In \"1999\" we cut 12\" boards"),
        "In “1999” we cut 12″ boards"
    );
    assert_eq!(
        smarten_text("He is 5'11\" and ran 1'30\"."),
        "He is 5′11″ and ran 1′30″."
    );
    assert_eq!(
        smarten_text("key=\"val\" and ★\"star\""),
        "key=“val” and ★“star”"
    );
    assert_eq!(
        smarten_text("See https://example.com/a--b/it's...ok -- \"nice\"."),
        "See https://example.com/a--b/it's...ok — “nice”."
    );

    // Strict idempotency on tricky / already-malformed inputs
    for sample in [
        "The Mysterious\"Philosopher\"",
        "29:\"Jobs\"",
        "\"1999\"",
        "He is 5'11\" and ran 1'30\"",
        "key=\"val\" and ★\"star\"",
        "See https://example.com/a--b/it's...ok -- \"nice\".",
        "Cut 12\" x 5' 6\" board -- '90s 'tis ''hello''...",
        "An Ordinary Person“s Daily Life",
    ] {
        let once = smarten_text(sample);
        let twice = smarten_text(&once);
        assert_eq!(once, twice, "smarten_text not idempotent on: {sample}");
    }
}

#[test]
fn replace_matches_across_emphasis_and_linebreak_boundaries() {
    let mut blk = Block::paragraph(vec![
        Inline::Text("White Pigskin.—".into()),
        Inline::Emphasis(vec![Inline::Text("Basle".into())]),
        Inline::Text(", 1512.".into()),
    ]);
    assert_eq!(blk.plain_text(), "White Pigskin.—Basle, 1512.");
    let n = replace_in_block(&mut blk, "—Basle, 1512", "—BASLE, 1512", &exact());
    assert_eq!(n, 1);
    assert_eq!(blk.plain_text(), "White Pigskin.—BASLE, 1512.");

    // Double-space spanning Text(" ") + LineBreak must match just like read_chapter shows.
    let mut lb_blk = Block::paragraph(vec![
        Inline::Text("SERIES ".into()),
        Inline::LineBreak,
        Inline::Text("OF BOOKS".into()),
    ]);
    assert_eq!(lb_blk.plain_text(), "SERIES  OF BOOKS");
    assert_eq!(replace_in_block(&mut lb_blk, "  ", " ", &exact()), 1);
    assert_eq!(lb_blk.plain_text(), "SERIES OF BOOKS");
}

#[test]
fn insensitive_search_accepts_exact_and_lowercase_text_in_any_context() {
    let opts = folded();
    for letter in ('\0'..=char::MAX).filter(|c| c.is_uppercase()) {
        let word = format!("A{letter}");
        let lower = word.to_lowercase();
        for suffix in ["", "a"] {
            let source = format!("{word}{suffix}");
            for needle in [&word, &lower] {
                assert_eq!(
                    find_match_char_ranges(&source, needle, false, false),
                    [(0, 2)],
                    "{needle:?} in {source:?}"
                );
                // Inline runs also go through a prefilter before allocating their leaf map.
                let mut block = Block::paragraph(vec![Inline::Text(source.clone())]);
                let matches = replace_in_block(&mut block, needle, "X", &opts);
                assert_eq!(matches, 1, "{needle:?} in {source:?}");
                assert_eq!(block.plain_text(), format!("X{suffix}"));
            }
        }
    }
}

#[test]
fn insensitive_search_keeps_original_scalar_boundaries_and_distinctions() {
    for needle in ["ΟΣ", "οσ", "ος"] {
        let text = "ΟΣ ος οσ ΚΟΣΜΟΣ";
        assert_eq!(
            find_match_char_ranges(text, needle, false, false),
            [(0, 2), (3, 5), (6, 8), (10, 12), (13, 15)]
        );
        assert_eq!(
            find_match_char_ranges(text, needle, false, true),
            [(0, 2), (3, 5), (6, 8)]
        );
    }
    for needle in ["İ", "i\u{307}"] {
        assert_eq!(
            find_match_char_ranges("İ i\u{307} i", needle, false, false),
            [(0, 1), (2, 4)]
        );
    }
    for (text, needle) in [
        ("İ", "i"),
        ("İ", "\u{307}"),
        ("ı", "i"),
        ("Straße", "strasse"),
        ("á", "a\u{301}"),
    ] {
        assert!(find_match_char_ranges(text, needle, false, false).is_empty());
    }
}

#[test]
fn insensitive_review_preserves_utf16_offsets_across_titles_and_marked_leaves() {
    use crate::importer::markdown::MarkdownImporter;
    use crate::session::QuireSession;

    let mut session = QuireSession::new();
    let source = "# 📚 İΣ\n\n📚 İ**Σ**\n\n> 📚 İ**Σ**\n";
    session
        .import_source(&MarkdownImporter, source.as_bytes())
        .unwrap();
    let mut opts = ReplaceOptions {
        include_titles: true,
        whole_word: true,
        ..exact()
    };
    let exact = session
        .replace_text_with(None, "İΣ", "ink", &opts, true)
        .unwrap();
    assert_eq!(exact.replacements, 3);
    opts.case_sensitive = false;
    for needle in ["İΣ", "i\u{307}ς", "i\u{307}σ"] {
        let report = session
            .replace_text_with(None, needle, "ink", &opts, true)
            .unwrap();
        assert_eq!(report.samples.len(), exact.samples.len());
        for (sample, expected) in report.samples.iter().zip(&exact.samples) {
            assert_eq!(sample.segments, expected.segments);
            let hit = sample
                .segments
                .iter()
                .find(|s| s.ordinal == Some(0))
                .unwrap();
            assert_eq!((hit.plain_start, hit.plain_end), (Some(3), Some(5)));
            assert_eq!(
                hit.marks.len(),
                if sample.block_index.is_some() { 2 } else { 1 }
            );
        }
    }
}

#[test]
fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
    let tricky = "İİK hello HELLO";
    let mut tricky = Block::paragraph(vec![Inline::Text(tricky.into())]);
    replace_in_block(&mut tricky, "i", "X", &folded());
    let replaced = replace_in_block(&mut tricky, "hello", "world", &folded());
    assert_eq!(replaced, 2);
    assert!(tricky.plain_text().ends_with("world world"));
}

#[test]
fn edit_block_preserves_ruby_on_noop_and_targeted_edits_and_warns_on_overlap() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "一".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Ruby {
                    base: "吾輩".into(),
                    annotation: "わがはい".into(),
                },
                Inline::Text("は".into()),
                Inline::Ruby {
                    base: "猫".into(),
                    annotation: "ねこ".into(),
                },
                Inline::Text("である。誤字あり。".into()),
            ])],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    // 1. No-op edit returns changed = false and keeps every Inline::Ruby intact.
    let noop =
        edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。誤字あり。".into()).unwrap();
    assert!(!noop.changed);
    assert!(noop.warnings.is_empty());
    let Block::Paragraph {
        content: ref inlines,
        ..
    } = work.tree[0].blocks[0]
    else {
        panic!("expected paragraph");
    };
    assert_eq!(
        inlines
            .iter()
            .filter(|i| matches!(i, Inline::Ruby { .. }))
            .count(),
        2
    );

    // 2. Fixing a typo outside the ruby spans preserves BOTH Inline::Ruby nodes!
    let typo =
        edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。修正済み。".into()).unwrap();
    assert!(typo.changed);
    assert!(typo.warnings.is_empty());
    assert_eq!(
        work.tree[0].blocks[0].plain_text(),
        "吾輩は猫である。修正済み。"
    );
    let Block::Paragraph {
        content: ref inlines,
        ..
    } = work.tree[0].blocks[0]
    else {
        panic!("expected paragraph");
    };
    assert_eq!(
        inlines
            .iter()
            .filter(|i| matches!(i, Inline::Ruby { .. }))
            .count(),
        2,
        "untouched ruby annotations must survive typo edit: {inlines:?}"
    );

    // 3. Overwriting directly across ONE ruby span keeps the OTHER ruby and emits a clear warning.
    let overwrite =
        edit_block_text(&mut work, NodeId(1), 0, "吾輩は犬である。修正済み。".into()).unwrap();
    assert!(overwrite.changed);
    assert_eq!(overwrite.warnings.len(), 1);
    assert!(overwrite.warnings[0].message.contains("1 ruby/furigana"));
    assert_eq!(
        work.tree[0].blocks[0].plain_text(),
        "吾輩は犬である。修正済み。"
    );
    let Block::Paragraph {
        content: ref inlines,
        ..
    } = work.tree[0].blocks[0]
    else {
        panic!("expected paragraph");
    };
    assert!(inlines.iter().any(|i| matches!(
        i,
        Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
    )));
}

#[test]
fn canonical_markup_round_trips_all_inline_variants_and_entities() {
    let rich = vec![
        Inline::Text("A & B < C > D ".into()),
        Inline::Strong(vec![
            Inline::Text("bold ".into()),
            Inline::Emphasis(vec![Inline::Text("and italic".into())]),
        ]),
        Inline::Text(" H".into()),
        Inline::Subscript("2".into()),
        Inline::Text("O".into()),
        Inline::Superscript("1".into()),
        Inline::LineBreak,
        Inline::Ruby {
            base: "漢字".into(),
            annotation: "かんじ".into(),
        },
        Inline::Footnote(vec![
            Inline::Text("See ".into()),
            Inline::Emphasis(vec![Inline::Text("note".into())]),
            Inline::Text(" <3 & more".into()),
        ]),
    ];

    let serialized = format_inlines_markup(&rich);
    assert_eq!(
        serialized,
        "A &amp; B &lt; C > D <b>bold <i>and italic</i></b> H<sub>2</sub>O<sup>1</sup><br/><ruby>漢字<rt>かんじ</rt></ruby><fn>See <i>note</i> &lt;3 &amp; more</fn>"
    );
    let reparsed = parse_inlines_markup(&serialized).expect("round-trip parse");
    assert_eq!(reparsed, rich);
    assert_eq!(format_inlines_markup(&reparsed), serialized);

    // Input ergonomics: <br>, <br />, bare &, numeric/hex entities, multi-pair <ruby>.
    let ergonomic = parse_inlines_markup(
        "R&D &#65; &#x42; &quot;hi&apos;<br>line2<br /><ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>",
    )
    .expect("ergonomic parse");
    assert_eq!(
        ergonomic,
        vec![
            Inline::Text("R&D A B \"hi'".into()),
            Inline::LineBreak,
            Inline::Text("line2".into()),
            Inline::LineBreak,
            Inline::Ruby {
                base: "漢".into(),
                annotation: "かん".into(),
            },
            Inline::Ruby {
                base: "字".into(),
                annotation: "じ".into(),
            },
        ]
    );
}

#[test]
fn canonical_markup_rejects_malformed_and_non_canonical_inputs() {
    let cases = [
        ("<strong>hi</strong>", "use canonical '<b>...</b>'"),
        ("<em>hi</em>", "use canonical '<i>...</i>'"),
        ("<b class=\"x\">hi</b>", "no attributes"),
        ("<b>unclosed", "unclosed '<b>'"),
        ("<b><i>bad</b></i>", "mismatched closing tag"),
        ("text</b>", "unexpected closing tag"),
        ("a</br>b", "self-closing"),
        ("<b/>", "only <br/>"),
        ("<fn>outer <fn>inner</fn></fn>", "nested <fn>"),
        ("<fn>   </fn>", "must not be empty"),
        ("<sup><i>nested</i></sup>", "cannot contain nested tags"),
        ("<sup></sup>", "must not be empty"),
        ("<sub><b>nested</b></sub>", "cannot contain nested tags"),
        ("<ruby></ruby>", "must contain base text"),
        ("<ruby>base</ruby>", "must be followed by <rt>"),
        ("<ruby><rt>rt</rt></ruby>", "must not be empty"),
        ("<ruby>base<rt></rt></ruby>", "must not be empty"),
        (
            "<ruby>base<rt><i>x</i></rt></ruby>",
            "cannot contain nested tags",
        ),
        ("<rt>orphan</rt>", "only allowed inside <ruby>"),
        ("a < b", "unescaped '<'"),
        ("a &nbsp; b", "unsupported entity"),
        ("a &#0; b", "invalid Unicode scalar value"),
        ("a &#xD800; b", "invalid Unicode scalar value"),
        ("a\0b", "NUL"),
    ];
    for (input, needle) in cases {
        let err =
            parse_inlines_markup(input).expect_err(&format!("expected error for input: {input:?}"));
        assert!(
            err.to_string().contains(needle),
            "for {input:?}, expected error containing {needle:?}, got: {err}"
        );
    }

    // Excessive nesting depth (> 16).
    let deep = format!("{}x{}", "<b>".repeat(17), "</b>".repeat(17));
    assert!(
        parse_inlines_markup(&deep)
            .unwrap_err()
            .to_string()
            .contains("depth")
    );
}

#[test]
fn plain_edit_multi_hunk_preserves_intermediate_formatting_and_warns_on_straddle() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Text("Start typo ".into()),
                Inline::Emphasis(vec![Inline::Text("preserved italic".into())]),
                Inline::Text(" and ".into()),
                Inline::Strong(vec![Inline::Text("preserved bold".into())]),
                Inline::Text(" end typo.".into()),
            ])],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    // Two-point typo fix on opposite sides of Emphasis and Strong must preserve BOTH spans.
    let res = edit_block_text(
        &mut work,
        NodeId(1),
        0,
        "Start fixed preserved italic and preserved bold end fixed.".into(),
    )
    .unwrap();
    assert!(res.changed);
    assert!(
        res.warnings.is_empty(),
        "multi-hunk edit around untouched spans must not warn: {:?}",
        res.warnings
    );
    let Block::Paragraph {
        content: ref inlines,
        ..
    } = work.tree[0].blocks[0]
    else {
        panic!("expected paragraph");
    };
    assert_eq!(
        format_inlines_markup(inlines),
        "Start fixed <i>preserved italic</i> and <b>preserved bold</b> end fixed."
    );

    // Editing across an Emphasis boundary warns explicitly instead of silently flattening.
    let straddle = edit_block_text(
        &mut work,
        NodeId(1),
        0,
        "Completely rewritten text and preserved bold end fixed.".into(),
    )
    .unwrap();
    assert!(straddle.changed);
    assert!(
        straddle
            .warnings
            .iter()
            .any(|w| w.message.contains("inline formatting span")
                && w.message.contains("format='markup'")),
        "expected explicit formatting loss warning, got: {:?}",
        straddle.warnings
    );
    // Meanwhile the untouched Strong span further right still survived!
    let Block::Paragraph {
        content: ref inlines,
        ..
    } = work.tree[0].blocks[0]
    else {
        panic!("expected paragraph");
    };
    assert!(
        inlines.iter().any(
            |i| matches!(i, Inline::Strong(c) if plain_text_of_inlines(c) == "preserved bold")
        ),
        "untouched bold span should still survive: {inlines:?}"
    );
}

#[test]
fn edit_block_text_with_markup_and_alignment_handles_noops_and_errors() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![
                Block::paragraph(vec![
                    Inline::Text("Hello ".into()),
                    Inline::Emphasis(vec![Inline::Text("world".into())]),
                ]),
                Block::Image {
                    asset_id: AssetId("img1".into()),
                    alt: "alt".into(),
                    caption: Some("Fig. 1".into()),
                },
            ],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    // Markup no-op returns changed = false.
    let noop = edit_block_text_with(
        &mut work,
        NodeId(1),
        0,
        Some("Hello <i>world</i>".into()),
        TextFormat::Markup,
        None,
    )
    .unwrap();
    assert!(!noop.changed);

    // Invalid markup fails without mutating existing content or alignment.
    let bad = edit_block_text_with(
        &mut work,
        NodeId(1),
        0,
        Some("Hello <b>unclosed".into()),
        TextFormat::Markup,
        Some(BlockAlignPatch::Center),
    );
    assert!(bad.is_err());
    assert_eq!(work.tree[0].blocks[0].align(), None);

    // Atomic markup + alignment update succeeds.
    let ok = edit_block_text_with(
        &mut work,
        NodeId(1),
        0,
        Some("Hello <b>brave</b> <i>world</i>".into()),
        TextFormat::Markup,
        Some(BlockAlignPatch::Center),
    )
    .unwrap();
    assert!(ok.changed);
    assert_eq!(work.tree[0].blocks[0].align(), Some(TextAlign::Center));

    // Alignment-only reset to Inherit works without touching text.
    let reset = edit_block_text_with(
        &mut work,
        NodeId(1),
        0,
        None,
        TextFormat::Plain,
        Some(BlockAlignPatch::Inherit),
    )
    .unwrap();
    assert!(reset.changed);
    assert_eq!(work.tree[0].blocks[0].align(), None);
    assert_eq!(work.tree[0].blocks[0].plain_text(), "Hello brave world");

    // Image block rejects align and markup format.
    assert!(
        edit_block_text_with(
            &mut work,
            NodeId(1),
            1,
            None,
            TextFormat::Plain,
            Some(BlockAlignPatch::Center),
        )
        .is_err()
    );
    assert!(
        edit_block_text_with(
            &mut work,
            NodeId(1),
            1,
            Some("<b>Fig. 1</b>".into()),
            TextFormat::Markup,
            None,
        )
        .is_err()
    );
}

#[test]
fn plain_edit_inserting_word_before_footnote_preserves_footnote() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Paragraph {
                content: vec![
                    Inline::Text("word".into()),
                    Inline::Footnote(vec![Inline::Text("note".into())]),
                    Inline::Text(" more.".into()),
                ],
                align: None,
            }],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    let res = edit_block_text(&mut work, NodeId(1), 0, "word extra [note] more.".into()).unwrap();
    assert!(res.changed);
    assert!(
        res.warnings.is_empty(),
        "inserting a word before a footnote must not warn or flatten it: {:?}",
        res.warnings
    );
    let Block::Paragraph { content, .. } = &work.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(
        content,
        &vec![
            Inline::Text("word extra".into()),
            Inline::Footnote(vec![Inline::Text("note".into())]),
            Inline::Text(" more.".into()),
        ]
    );
    assert_eq!(
        work.tree[0].blocks[0].plain_text(),
        "word extra [note] more."
    );

    // An insertion right before `[note]` WITHOUT a trailing space must flatten only the footnote
    // and keep unrelated sibling spans (`Strong("bold")`) intact.
    let mut work2 = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Paragraph {
                content: vec![
                    Inline::Strong(vec![Inline::Text("bold".into())]),
                    Inline::Text(" word".into()),
                    Inline::Footnote(vec![Inline::Text("note".into())]),
                    Inline::Text(" more.".into()),
                ],
                align: None,
            }],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let res2 = edit_block_text(&mut work2, NodeId(1), 0, "bold word x[note] more.".into()).unwrap();
    assert!(res2.changed);
    assert_eq!(
        work2.tree[0].blocks[0].plain_text(),
        "bold word x[note] more."
    );
    let Block::Paragraph { content: c2, .. } = &work2.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(
        c2.first(),
        Some(&Inline::Strong(vec![Inline::Text("bold".into())])),
        "unrelated Strong span must survive when a no-space edit touches the footnote bracket"
    );

    // Same invariant for CJK text inserted directly before a footnote without an ASCII space.
    let mut work3 = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "第一章".into(),
            blocks: vec![Block::Paragraph {
                content: vec![
                    Inline::Strong(vec![Inline::Text("重要".into())]),
                    Inline::Text("日本語".into()),
                    Inline::Footnote(vec![Inline::Text("注".into())]),
                    Inline::Text("です。".into()),
                ],
                align: None,
            }],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let res3 =
        edit_block_text(&mut work3, NodeId(1), 0, "重要日本語漢字[注]です。".into()).unwrap();
    assert!(res3.changed);
    assert_eq!(
        work3.tree[0].blocks[0].plain_text(),
        "重要日本語漢字[注]です。"
    );
    let Block::Paragraph { content: c3, .. } = &work3.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(
        c3.first(),
        Some(&Inline::Strong(vec![Inline::Text("重要".into())])),
        "CJK insertion before footnote without ASCII space must preserve sibling Strong span"
    );
}

#[test]
fn smarten_text_for_lang_handles_greek_polish_hebrew_japanese_twixt_and_dot_leaders() {
    // Greek / Arabic / French / Russian use guillemets.
    assert_eq!(
        smarten_text_for_lang("Είπε \"καλημέρα\" σήμερα.", Some("el")),
        "Είπε «καλημέρα» σήμερα."
    );
    assert_eq!(
        smarten_text_for_lang("قال \"مرحبا\" اليوم.", Some("ar")),
        "قال «مرحبا» اليوم."
    );
    // Polish uses „…”; German uses „…“.
    assert_eq!(
        smarten_text_for_lang("Powiedział \"cześć\".", Some("pl")),
        "Powiedział „cześć”."
    );
    assert_eq!(
        smarten_text_for_lang("Er sagte \"Hallo\".", Some("de")),
        "Er sagte „Hallo“."
    );
    // Hebrew acronyms get gershayim (U+05F4) and abbreviations get geresh (U+05F3).
    assert_eq!(
        smarten_text_for_lang("צה\"ל ור' יוסף אמרו \"שלום\".", Some("he")),
        "צה\u{05F4}ל ור\u{05F3} יוסף אמרו “שלום”."
    );
    // Japanese CJK opening boundaries curl opening single quotes properly.
    assert_eq!(
        smarten_text_for_lang("「'き'」、'x' ... --", Some("ja")),
        "「‘き’」、‘x’ … —"
    );
    // Leading elision `'twixt` gets right apostrophe.
    assert_eq!(
        smarten_text("many a slip 'twixt the cup and the lip"),
        "many a slip ’twixt the cup and the lip"
    );
    // 8-dot Arabic poem separator is NOT turned into mixed `……..`, while exact `...` -> `…`.
    assert_eq!(
        smarten_text_for_lang("رسا ........ وناد ...", Some("ar")),
        "رسا ........ وناد …"
    );

    // Strict idempotency across all language variants.
    for (lang, sample) in [
        (Some("el"), "Είπε \"καλημέρα\"..."),
        (Some("ar"), "قال \"مرحبا\" ........ وناد ..."),
        (Some("pl"), "Powiedział \"cześć\" -- 'twixt"),
        (Some("de"), "Er sagte \"Hallo\"..."),
        (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\""),
        (Some("ja"), "「'き'」、'x' ... --"),
    ] {
        let once = smarten_text_for_lang(sample, lang);
        let twice = smarten_text_for_lang(&once, lang);
        assert_eq!(once, twice, "not idempotent for lang={lang:?}: {sample}");
    }
}

fn smarten_with(input: &str, lang: Option<&str>, rules: &[SmartRule]) -> String {
    let mut out = String::new();
    SmartPass::new(lang, RuleMask::from_rules(Some(rules))).smarten(input, &mut out);
    out
}

/// Prose covering every rule interaction, including touching quotes (`"'`, `'"`, `'''`, `""`),
/// nested quotes (`"'hello'"`, `'"hello"'`, `'''hello'''`), and quotes touching URLs across
/// languages: every way of splitting the rules into passes must land on the all-rules result.
const PROSE: &[(Option<&str>, &str)] = &[
    (None, "An Ordinary Person“s Daily Life -- \"hello\"..."),
    (None, "An Ordinary Person\"s Daily Life -- Person''s"),
    (
        None,
        "Cut 12\" x 5' 6\" board -- '90s rock 'n' roll, 'tis 'em",
    ),
    (None, "''But wait,'' he said..."),
    (
        None,
        "In \"1999\" we cut 12\" boards; he is 5'11\" and ran 1'30\".",
    ),
    (None, "\"He is 5'11\"\" and 5''' and 12\"' and 5'\"hello\""),
    (None, "She said -- \"it's 'fine' ...\"  really,   truly."),
    (None, "See https://example.com/a--b/it's...ok -- \"nice\"."),
    (None, "She got all \"A\"s and Person\"s book arrived."),
    (Some("de"), "Sie bekam nur \"A\"s und Person\"s Buch."),
    (None, "\"'hello'\""),
    (None, "'\"hello\"'"),
    (None, "'''hello'''"),
    (None, "\"hello'\""),
    (None, "'hello\"'"),
    (None, "'''"),
    (None, "\"\""),
    (None, "\"'"),
    (None, "'\""),
    (None, "'''''"),
    (None, "\"'90s\" and '\"hello --\"' and '\"...\"'"),
    (None, "\"https://example.com\""),
    (None, "'https://example.com'"),
    (None, "\"'https://example.com'\""),
    (None, "'\"https://example.com\"'"),
    (None, "'''https://example.com'''"),
    (None, "See \"https://example.com/a--b/it's...ok\"."),
    (None, "See 'https://example.com/a--b/it's...ok'."),
    (None, "https://example.com\" said"),
    (
        None,
        "https://example.com/2024\" and \"https://example.com/\"",
    ),
    (None, "See https://example.com...\"hello\"."),
    (
        Some("en"),
        "\"'hello'\" '\"hello\"' '''hello''' \"https://example.com\"",
    ),
    (Some("de"), "Er sagte \"Hallo\" -- und 'ja' ... 5' 6\""),
    (
        Some("de"),
        "\"'Hallo'\" '\"Hallo\"' '''Hallo''' \"https://example.com\"",
    ),
    (Some("fr"), "Il a dit \"bonjour\"... -- c'est 'bien'"),
    (
        Some("fr"),
        "\"'bonjour'\" '\"bonjour\"' '''bonjour''' \"https://example.com\"",
    ),
    (Some("pl"), "Powiedział \"cześć\" -- 'twixt..."),
    (
        Some("pl"),
        "\"'cześć'\" '\"cześć\"' '''cześć''' \"https://example.com\"",
    ),
    (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\" -- 12\""),
    (
        Some("he"),
        "\"'שלום'\" '\"שלום\"' ר'\" ר\"' \"'ר'\" \"https://example.com\"",
    ),
    (Some("ja"), "「'き'」、'x' ... --"),
    (
        Some("ja"),
        "\"'き'\" '\"き\"' '''き''' \"https://example.com\"",
    ),
];

#[test]
fn smarten_handles_touching_quotes_and_quotes_touching_urls() {
    assert_eq!(smarten_text("\"'hello'\""), "“‘hello’”");
    assert_eq!(smarten_text("'\"hello\"'"), "‘“hello”’");
    assert_eq!(smarten_text("'''hello'''"), "“‘hello”’");
    assert_eq!(smarten_text("\"hello'\""), "“hello’”");
    assert_eq!(smarten_text("'hello\"'"), "‘hello”’");
    assert_eq!(smarten_text("'''"), "“‘");
    assert_eq!(smarten_text("\"\""), "“”");
    assert_eq!(smarten_text("\"'"), "“‘");
    assert_eq!(smarten_text("'\""), "‘”");
    assert_eq!(smarten_text("\"'90s\""), "“’90s”");
    assert_eq!(smarten_text("'\"hello --\"'"), "‘“hello —”’");
    assert_eq!(
        smarten_text("\"https://example.com\""),
        "“https://example.com”"
    );
    assert_eq!(
        smarten_text("'https://example.com'"),
        "‘https://example.com’"
    );
    assert_eq!(
        smarten_text("See \"https://example.com/a--b/it's...ok\"."),
        "See “https://example.com/a--b/it's...ok”."
    );
    assert_eq!(
        smarten_text("https://example.com\" said"),
        "https://example.com” said"
    );
    assert_eq!(
        smarten_text("\"https://example.com/\""),
        "“https://example.com/”"
    );
    assert_eq!(
        smarten_text_for_lang("'\"Hallo\"'", Some("de")),
        "‘„Hallo“’"
    );
    assert_eq!(
        smarten_text_for_lang("\"'bonjour'\" \"https://example.com\"", Some("fr")),
        "«‘bonjour’» «https://example.com»"
    );
    assert_eq!(smarten_text("She got all \"A\"s"), "She got all “A”s");
    assert_eq!(
        smarten_text("Person\"s hat and Person“s coat"),
        "Person’s hat and Person’s coat"
    );
    assert_eq!(
        smarten_text_for_lang("Sie bekam nur \"A\"s", Some("de")),
        "Sie bekam nur „A“s"
    );
    assert_eq!(
        smarten_text_for_lang("\"'cześć'\"", Some("pl")),
        "„‘cześć’”"
    );
}

#[test]
fn smart_rule_subsets_commute_on_combinatorial_touching_patterns() {
    let all = SmartRule::ALL;
    let tokens = [
        "\"",
        "'",
        "''",
        "'''",
        "“",
        "”",
        "‘",
        "’",
        "«",
        "»",
        "„",
        "--",
        "...",
        " ",
        "  ",
        "a",
        "s",
        "n'",
        "5",
        "5'",
        "11\"",
        "90s",
        "ר",
        "ה",
        "https://x.co",
        "https://x.co/",
        "https://x.co/1",
        "www.x.co",
        ".",
        ")",
    ];
    let langs = [None, Some("de"), Some("fr"), Some("pl"), Some("he")];
    let check_sample = |sample: &str| {
        for lang in langs {
            let full = smarten_text_for_lang(sample, lang);
            assert_eq!(
                smarten_text_for_lang(&full, lang),
                full,
                "not idempotent for lang={lang:?} sample={sample:?} -> {full:?}"
            );
            // Check single-rule chains (forward & reverse) and complement 2-pass splits.
            for order in [all.to_vec(), all.iter().rev().copied().collect()] {
                let mut text = sample.to_string();
                for rule in order {
                    let once = smarten_with(&text, lang, &[rule]);
                    assert_eq!(
                        smarten_with(&once, lang, &[rule]),
                        once,
                        "{rule:?} not idempotent on {sample:?} ({lang:?}) -> {once:?}"
                    );
                    text = once;
                }
                assert_eq!(text, full, "rule-by-rule != full on {sample:?} ({lang:?})");
            }
            for mask in [
                SmartRule::DoubleQuotes.bit(),
                SmartRule::SingleQuotes.bit(),
                SmartRule::Primes.bit(),
                SmartRule::Hebrew.bit(),
                SmartRule::DoubleQuotes.bit() | SmartRule::SingleQuotes.bit(),
            ] {
                let a: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() != 0).collect();
                let b: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() == 0).collect();
                let ab = smarten_with(&smarten_with(sample, lang, &a), lang, &b);
                let ba = smarten_with(&smarten_with(sample, lang, &b), lang, &a);
                assert_eq!(
                    ab, full,
                    "{a:?} then {b:?} != full on {sample:?} ({lang:?})"
                );
                assert_eq!(
                    ba, full,
                    "{b:?} then {a:?} != full on {sample:?} ({lang:?})"
                );
            }
        }
    };

    // Deterministic 3- to 5-token concatenations to catch cross-rule edge cases.
    run_seeded("smarten_invariants", 1, |_seed, rng| {
        for _ in 0..400 {
            let count = 3 + rng.range(3);
            let mut s = String::new();
            for _ in 0..count {
                s.push_str(rng.choose(&tokens));
            }
            check_sample(&s);
        }
    });
    // Plus all 2-token pairs of the most quote-dense tokens.
    let dense = [
        "\"",
        "'",
        "''",
        "'''",
        "“",
        "”",
        "5",
        "a",
        "s",
        "ר",
        "https://x.co",
        "--",
        "...",
    ];
    for &a in &dense {
        for &b in &dense {
            check_sample(&format!("{a}{b}"));
        }
    }
}

#[test]
fn smart_rule_subsets_are_idempotent_and_compose_to_the_all_rules_result() {
    let all = SmartRule::ALL;
    for &(lang, sample) in PROSE {
        let full = smarten_text_for_lang(sample, lang);
        assert_eq!(
            smarten_with(sample, lang, &all),
            full,
            "explicit all != default"
        );

        // One rule at a time, forwards and backwards.
        for order in [all.to_vec(), all.iter().rev().copied().collect()] {
            let mut text = sample.to_string();
            for rule in order {
                let once = smarten_with(&text, lang, &[rule]);
                assert_eq!(
                    smarten_with(&once, lang, &[rule]),
                    once,
                    "{rule:?} not idempotent on {sample:?} ({lang:?})"
                );
                text = once;
            }
            assert_eq!(
                text, full,
                "rule-by-rule != all rules on {sample:?} ({lang:?})"
            );
        }

        // Every two-pass split of the rules, in both orders.
        for mask in 1u8..0x7f {
            let a: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() != 0).collect();
            let b: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() == 0).collect();
            for (first, second) in [(&a, &b), (&b, &a)] {
                let once = smarten_with(sample, lang, first);
                assert_eq!(
                    smarten_with(&once, lang, first),
                    once,
                    "{first:?} not idempotent"
                );
                assert_eq!(
                    smarten_with(&once, lang, second),
                    full,
                    "{first:?} then {second:?} != all rules on {sample:?} ({lang:?})"
                );
            }
        }
    }
}

#[test]
fn a_disabled_rule_keeps_its_source_text_but_not_its_decisions() {
    // Quotes off: the mark after 1999 is still read as the closing quote, so it stays `"`.
    assert_eq!(
        smarten_with("In \"1999\" we cut 12\" boards", None, &[SmartRule::Primes]),
        "In \"1999\" we cut 12″ boards"
    );
    // Dashes off: the quote after `--` still opens, as it does after `—`.
    assert_eq!(
        smarten_with("--'hello'", None, &[SmartRule::SingleQuotes]),
        "--‘hello’"
    );
    // `''` with double quotes off but primes on: `5''` still becomes a prime.
    assert_eq!(smarten_with("5''", None, &[SmartRule::Primes]), "5″");
    assert_eq!(smarten_with("a  b -- c", None, &[]), "a  b -- c");
}

#[test]
fn whole_word_matching_respects_word_edges_and_unicode() {
    let ranges = |s: &str, f: &str, cs: bool| find_match_char_ranges(s, f, cs, true);
    assert_eq!(
        ranges("cat catalog bobcat cat.", "cat", true),
        vec![(0, 3), (19, 22)]
    );
    assert_eq!(
        ranges("Café café cafés", "CAFÉ", false),
        vec![(0, 4), (5, 9)]
    );
    // A needle edge that is not a word character needs no boundary on that side.
    assert_eq!(ranges("a--b", "--", true), vec![(1, 3)]);
    assert_eq!(ranges("xcat cat", "cat", true), vec![(5, 8)]);
    let mut block = Block::paragraph(vec![Inline::Text("the theme of the day".into())]);
    let opts = ReplaceOptions {
        whole_word: true,
        ..exact()
    };
    assert_eq!(replace_in_block(&mut block, "the", "a", &opts), 2);
    assert_eq!(block.plain_text(), "a theme of a day");
}

#[test]
fn samples_show_every_change_in_word_aligned_context() {
    let long = "word ".repeat(40);
    let text = format!("{long}\"first\" {long}-- last {long}");
    let mut pass = SmartPass::new(None, RuleMask::ALL);
    pass.write = false;
    let cursor = SampleCursor::new(SampleWindow::default(), MAX_PREVIEW_BYTES);
    pass.begin(NodeId(1), Some(0), cursor.open(NodeId(1), Some(0)));
    let mut leaf = text.clone();
    let n = pass.leaf(&mut leaf);
    assert_eq!(leaf, text, "a dry pass must not write");
    assert_eq!(n, 3);
    let (rules, sample) = pass.finish();
    assert_eq!(rules, vec![SmartRule::Dashes, SmartRule::DoubleQuotes]);
    let kind = SampleLocationKind::Paragraph;
    let sample = sample.unwrap();
    let sample = sample.into_sample(NodeId(1), Some(0), kind, n, rules);
    assert!(sample.before.starts_with("… word"), "{}", sample.before);
    assert!(sample.before.ends_with("word …"), "{}", sample.before);
    assert!(sample.after.contains("“first”") && sample.after.contains("— last"));
    assert_eq!(
        sample.segments.iter().filter(|s| s.after.is_some()).count(),
        3
    );
    assert!(sample.before.chars().count() < text.chars().count() / 2);
}

#[test]
fn smart_typography_curls_quotes_across_inline_span_boundaries() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::paragraph(
                parse_inlines_markup(
                    r#"He said "<i>hello</i>" and '<i>bye</i>'. "<b>Bold</b> world""#,
                )
                .unwrap(),
            )],
            children: vec![],
        }],
        ..Work::default()
    };
    let res = apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    assert_eq!(res.substitutions, 6);
    let Block::Paragraph { ref content, .. } = work.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(
        format_inlines_markup(content),
        "He said “<i>hello</i>” and ‘<i>bye</i>’. “<b>Bold</b> world”"
    );
}

#[test]
fn find_and_replace_does_not_bridge_embedded_footnotes_and_markup_entities_scale() {
    // 1. Find & Replace must never match prose bridged across an embedded footnote.
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::paragraph(
                parse_inlines_markup("Alpha<fn>note</fn> beta.").unwrap(),
            )],
            children: vec![],
        }],
        ..Work::default()
    };
    let res = replace_text(
        &mut work,
        &mut BTreeMap::new(),
        None,
        "Alpha beta",
        "REPL",
        &exact(),
        false,
    )
    .unwrap();
    assert_eq!(res.replacements, 0);

    // 2. Entity parser handles >16-byte entity candidates consistently.
    assert!(parse_inlines_markup("&#9999999999999999;").is_err());
    assert!(parse_inlines_markup("&verylongunsupportedentityname;").is_err());
    let decoded = parse_inlines_markup("&#x00000000000000041;").unwrap();
    assert_eq!(format_inlines_markup(&decoded), "A");
    let bare = parse_inlines_markup("A & B; stays literal").unwrap();
    assert_eq!(format_inlines_markup(&bare), "A &amp; B; stays literal");
}

#[test]
fn qa_regressions_markup_normalization_splicer_smarten_and_read_chapter_markup() {
    // 1. Nested same-kind emphasis/strong collapses, adjacent identical spans merge, and <BR/> gives canonical hint.
    let nested_em = parse_inlines_markup("<i><i>nested</i></i>").unwrap();
    assert_eq!(
        nested_em,
        vec![Inline::Emphasis(vec![Inline::Text("nested".into())])]
    );
    assert_eq!(format_inlines_markup(&nested_em), "<i>nested</i>");

    let nested_strong = parse_inlines_markup("<b><b>bold</b></b><b> tail</b>").unwrap();
    assert_eq!(
        nested_strong,
        vec![Inline::Strong(vec![Inline::Text("bold tail".into())])]
    );
    assert_eq!(format_inlines_markup(&nested_strong), "<b>bold tail</b>");

    let adj_em = parse_inlines_markup("<i>a</i><i>b</i>").unwrap();
    assert_eq!(format_inlines_markup(&adj_em), "<i>ab</i>");

    let br_err = parse_inlines_markup("line1<BR/>line2").unwrap_err();
    assert!(
        br_err.to_string().contains("use canonical '<br/>'"),
        "expected canonical <br/> hint, got: {br_err}"
    );

    // 2. Symmetric 512 KiB size cap applies to plain edits and image caption edits.
    let mut cap_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Cap".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("short".into())]),
                Block::Image {
                    asset_id: AssetId("img1".into()),
                    alt: "alt".into(),
                    caption: Some("cap".into()),
                },
            ],
            children: vec![],
        }],
        ..Work::default()
    };
    let huge = "a".repeat(512 * 1024 + 1);
    assert!(edit_block_text(&mut cap_work, NodeId(1), 0, huge.clone()).is_err());
    assert!(edit_block_text(&mut cap_work, NodeId(1), 1, huge).is_err());

    // 3. Plain edit inside footnote brackets preserves Inline::Footnote, and word-extending suffix
    //    at trailing edge of <b>/<i> stays styled while trailing punctuation stays outside.
    let mut splice_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Splice".into(),
            blocks: vec![
                Block::paragraph(parse_inlines_markup("three<fn>note A</fn> four").unwrap()),
                Block::paragraph(
                    parse_inlines_markup("three<fn>see <b>bold</b></fn> four").unwrap(),
                ),
                Block::paragraph(parse_inlines_markup("The <b>quick</b> fox").unwrap()),
            ],
            children: vec![],
        }],
        ..Work::default()
    };
    assert_eq!(
        splice_work.tree[0].blocks[0].plain_text(),
        "three [note A] four"
    );
    let fn_edit = edit_block_text(
        &mut splice_work,
        NodeId(1),
        0,
        "three [note AA] four".into(),
    )
    .unwrap();
    assert!(fn_edit.changed);
    assert!(
        fn_edit.warnings.is_empty(),
        "in-place footnote edit must not warn: {:?}",
        fn_edit.warnings
    );
    let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(format_inlines_markup(content), "three<fn>note AA</fn> four");

    let styled_fn = edit_block_text(
        &mut splice_work,
        NodeId(1),
        1,
        "three [see bolder] four".into(),
    )
    .unwrap();
    assert!(styled_fn.changed);
    assert!(styled_fn.warnings.is_empty());
    let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[1] else {
        panic!("expected paragraph");
    };
    assert_eq!(
        format_inlines_markup(content),
        "three<fn>see <b>bolder</b></fn> four"
    );

    let word_ext =
        edit_block_text(&mut splice_work, NodeId(1), 2, "The quickly fox".into()).unwrap();
    assert!(word_ext.changed);
    assert!(word_ext.warnings.is_empty());
    let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[2] else {
        panic!("expected paragraph");
    };
    assert_eq!(format_inlines_markup(content), "The <b>quickly</b> fox");

    let punct = edit_block_text(&mut splice_work, NodeId(1), 2, "The quickly! fox".into()).unwrap();
    assert!(punct.changed);
    let Block::Paragraph { ref content, .. } = splice_work.tree[0].blocks[2] else {
        panic!("expected paragraph");
    };
    assert_eq!(format_inlines_markup(content), "The <b>quickly</b>! fox");

    // Word-extending insertion followed by a space keeps the trailing space outside `<b>`.
    let mut glued_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Glued".into(),
            blocks: vec![Block::paragraph(
                parse_inlines_markup("<b>quick</b>fox").unwrap(),
            )],
            children: vec![],
        }],
        ..Work::default()
    };
    let split_res = edit_block_text(&mut glued_work, NodeId(1), 0, "quickly fox".into()).unwrap();
    assert!(split_res.changed);
    assert!(split_res.warnings.is_empty());
    let Block::Paragraph { ref content, .. } = glued_work.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(format_inlines_markup(content), "<b>quickly</b> fox");

    // 4. Smart Typography after a footnote opens quotes cleanly instead of closing them.
    let mut smart_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Smart".into(),
            blocks: vec![Block::paragraph(
                parse_inlines_markup(r#""B"<fn>"C"</fn>"D""#).unwrap(),
            )],
            children: vec![],
        }],
        ..Work::default()
    };
    let smart_res = apply_smart_typography(
        &mut smart_work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    assert_eq!(smart_res.substitutions, 6);
    let Block::Paragraph { ref content, .. } = smart_work.tree[0].blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(format_inlines_markup(content), "“B”<fn>“C”</fn>“D”");

    // 5. read_chapter(format=Markup, include_inlines=false) populates blockquote children + list/table markup.
    let read_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Markup Read".into(),
            blocks: vec![
                Block::BlockQuote(vec![Block::aligned_paragraph(
                    parse_inlines_markup("<i>Epigraph</i>").unwrap(),
                    Some(TextAlign::Right),
                )]),
                Block::list(
                    false,
                    vec![parse_inlines_markup("Item <b>one</b>").unwrap()],
                ),
                Block::Table {
                    headers: vec![parse_inlines_markup("<i>Head</i>").unwrap()],
                    rows: vec![vec![parse_inlines_markup("<b>Cell</b>").unwrap()]],
                },
            ],
            children: vec![],
        }],
        ..Work::default()
    };
    let view = read_chapter_with(
        &read_work,
        &BTreeMap::new(),
        NodeId(1),
        0,
        20,
        ReadChapterOptions {
            format: TextFormat::Markup,
            include_neighbors: false,
            include_inlines: false,
        },
    )
    .unwrap();
    let q_children = view.blocks[0]
        .children
        .as_ref()
        .expect("blockquote children in markup mode");
    assert_eq!(q_children[0].markup.as_deref(), Some("<i>Epigraph</i>"));
    assert_eq!(q_children[0].align, Some(TextAlign::Right));
    assert!(q_children[0].inlines.is_none());
    assert_eq!(
        view.blocks[1].list_items_markup.as_deref(),
        Some(&["Item <b>one</b>".to_string()][..])
    );
    assert_eq!(
        view.blocks[2].table_headers_markup.as_deref(),
        Some(&["<i>Head</i>".to_string()][..])
    );
    assert_eq!(
        view.blocks[2].table_rows_markup.as_deref(),
        Some(&[vec!["<b>Cell</b>".to_string()]][..])
    );
}

#[test]
fn smarten_balances_paired_quotes_around_short_words_and_tags_while_fixing_ocr_contractions() {
    // Plain-text paired quotes glued to letters stay balanced while genuine OCR contractions convert.
    assert_eq!(smarten_text(r#"x"s""#), "x“s”");
    assert_eq!(
        smarten_text(r#"x"t" and x"re" and x"ve" and x"ll""#),
        "x“t” and x“re” and x“ve” and x“ll”"
    );
    assert_eq!(
        smarten_text(r#"it"s a book"s cover, don"t stop"#),
        "it’s a book’s cover, don’t stop"
    );
    assert_eq!(
        smarten_text(r#"Person"s "hat" and Person“s coat"#),
        "Person’s “hat” and Person’s coat"
    );
    assert_eq!(smarten_text_for_lang(r#"x"s""#, Some("de")), "x„s“");
    assert_eq!(smarten_text_for_lang(r#"x"s""#, Some("fr")), "x«s»");
    assert_eq!(smarten_text_for_lang(r#"x"s""#, Some("pl")), "x„s”");

    // Inline tag boundaries: x"s", x<sup>"s"</sup>, <i>x</i>"s", E=mc<sup>"2"</sup> stay balanced.
    let cases = [
        (r#"x"s""#, "x“s”", true),
        (r#"x<sup>"s"</sup>"#, "x<sup>“s”</sup>", true),
        (r#"<i>x</i>"s""#, "<i>x</i>“s”", true),
        (r#"E=mc<sup>"2"</sup>"#, "E=mc<sup>“2”</sup>", true),
        (r#"<i>it</i>"s and don"t"#, "<i>it</i>’s and don’t", false),
    ];
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Quotes".into(),
            blocks: cases
                .iter()
                .map(|(src, _, _)| Block::paragraph(parse_inlines_markup(src).unwrap()))
                .collect(),
            children: Vec::new(),
        }],
        ..Work::default()
    };

    apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    for (idx, (_, expected, expect_balanced_pair)) in cases.iter().enumerate() {
        let Block::Paragraph { ref content, .. } = work.tree[0].blocks[idx] else {
            panic!("expected paragraph");
        };
        assert_eq!(format_inlines_markup(content), *expected);
        if *expect_balanced_pair {
            let plain = work.tree[0].blocks[idx].plain_text();
            assert_eq!(plain.matches('“').count(), 1, "unbalanced open in {plain}");
            assert_eq!(plain.matches('”').count(), 1, "unbalanced close in {plain}");
            assert!(!plain.contains('’'), "unexpected apostrophe in {plain}");
            assert!(!plain.contains('″'), "unexpected prime in {plain}");
        }
    }

    // Strict idempotency on the smartened work.
    let second = apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    assert_eq!(second.substitutions, 0);

    // Subset commutativity across DoubleQuotes, SingleQuotes, and Primes.
    for lang in [None, Some("de"), Some("fr"), Some("pl")] {
        for sample in [r#"x"s""#, r#"E=mc"2""#, r#"it"s"#, r#"book"s"#, r#"don"t"#] {
            let full = smarten_text_for_lang(sample, lang);
            assert_eq!(smarten_text_for_lang(&full, lang), full);
            let dq_then_sq = smarten_with(
                &smarten_with(sample, lang, &[SmartRule::DoubleQuotes]),
                lang,
                &[SmartRule::SingleQuotes, SmartRule::Primes],
            );
            let sq_then_dq = smarten_with(
                &smarten_with(sample, lang, &[SmartRule::SingleQuotes, SmartRule::Primes]),
                lang,
                &[SmartRule::DoubleQuotes],
            );
            assert_eq!(dq_then_sq, full, "dq->sq mismatch on {sample} ({lang:?})");
            assert_eq!(sq_then_dq, full, "sq->dq mismatch on {sample} ({lang:?})");
        }
    }
}

#[test]
fn edit_block_enforces_image_caption_length_parity_and_preserves_long_imported_captions() {
    use crate::archive::export_project_archive;
    use crate::error::SessionError;
    use crate::model::{MAX_IMAGE_CAPTION_CHARS, Project};
    use crate::session::QuireSession;

    let long_imported = "c".repeat(MAX_IMAGE_CAPTION_CHARS + 100);
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Captions".into(),
            blocks: vec![Block::Image {
                asset_id: AssetId("img1".into()),
                alt: "alt".into(),
                caption: Some(long_imported.clone()),
            }],
            children: Vec::new(),
        }],
        ..Work::default()
    };

    // Already-imported captions longer than MAX_IMAGE_CAPTION_CHARS remain valid until edited.
    let project = Project::from_work(work);
    assert!(project.validate().is_ok());
    let archive = export_project_archive(&project).unwrap();
    let mut session = QuireSession::new();
    session.load_project_archive(&archive).unwrap();
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
            .caption
            .as_deref(),
        Some(long_imported.as_str())
    );

    // Editing to 501 ASCII or multi-byte characters fails with InvalidInput and leaves caption intact.
    let over_ascii = "a".repeat(MAX_IMAGE_CAPTION_CHARS + 1);
    let err = session
        .edit_block(NodeId(1), 0, over_ascii)
        .expect_err("501-char caption edit must be rejected");
    assert!(
        err.code() == crate::error::ErrorCode::InvalidInput && err.to_string().contains("500"),
        "expected InvalidInput mentioning 500-char limit, got: {err:?}"
    );
    let over_unicode = "é".repeat(MAX_IMAGE_CAPTION_CHARS + 1);
    assert!(matches!(
        session.edit_block(NodeId(1), 0, over_unicode),
        Err(SessionError::OutOfRange(_))
    ));
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
            .caption
            .as_deref(),
        Some(long_imported.as_str())
    );

    // Editing to exactly 500 characters succeeds and matches ImageSpec::validate's limit.
    let exact_500 = "é".repeat(MAX_IMAGE_CAPTION_CHARS);
    let ok = session
        .edit_block(NodeId(1), 0, exact_500.clone())
        .expect("500-char caption edit must succeed");
    assert!(ok.changed);
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
            .caption
            .as_deref(),
        Some(exact_500.as_str())
    );
    assert!(
        ImageSpec {
            caption_override: Some(exact_500),
            ..Default::default()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ImageSpec {
            caption_override: Some("a".repeat(MAX_IMAGE_CAPTION_CHARS + 1)),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
}

#[test]
fn smart_typography_preserves_space_after_footnotes_and_handles_quotes_cleanly() {
    let cases = [
        // Legitimate single word space after </fn> must never be dropped.
        (
            "Word<fn>First note.</fn> and next word.",
            "Word<fn>First note.</fn> and next word.",
            0usize,
        ),
        // Double space after </fn> still collapses to exactly one space.
        (
            "Word<fn>Note.</fn>  and next",
            "Word<fn>Note.</fn> and next",
            1usize,
        ),
        // Opening quote immediately after </fn> still opens cleanly.
        (
            r#"Word<fn>Note.</fn>"Hello""#,
            "Word<fn>Note.</fn>“Hello”",
            2usize,
        ),
        (
            "Word<fn>Note.</fn>'Hello'",
            "Word<fn>Note.</fn>‘Hello’",
            2usize,
        ),
        // Quotes opened before <fn> and closed right after </fn> close cleanly.
        (r#""Hello<fn>note</fn>""#, "“Hello<fn>note</fn>”", 2usize),
        ("'Hello<fn>note</fn>'", "‘Hello<fn>note</fn>’", 2usize),
        // Smartening inside and after a footnote preserves the separating space.
        (
            r#"Word<fn>Note -- "hi"...</fn> and "next" -- done."#,
            "Word<fn>Note — “hi”…</fn> and “next” — done.",
            7usize,
        ),
        // Existing <br/> behavior stays intact (stray space after line break collapses, quotes open).
        (
            r#"Line one<br/>"Hello"<br/> Line two"#,
            "Line one<br/>“Hello”<br/>Line two",
            3usize,
        ),
    ];

    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Footnotes".into(),
            blocks: cases
                .iter()
                .map(|(src, _, _)| Block::paragraph(parse_inlines_markup(src).unwrap()))
                .collect(),
            children: Vec::new(),
        }],
        ..Work::default()
    };

    let report = apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    let expected_subs: usize = cases.iter().map(|(_, _, n)| *n).sum();
    assert_eq!(report.substitutions, expected_subs);

    for (idx, (src, expected, _)) in cases.iter().enumerate() {
        let Block::Paragraph { ref content, .. } = work.tree[0].blocks[idx] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            format_inlines_markup(content),
            *expected,
            "mismatch on footnote case: {src}"
        );
    }

    // Strict idempotency on the smartened work.
    let second = apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    assert_eq!(second.substitutions, 0);
}

#[test]
fn smart_typography_closes_digit_ended_single_quotes_and_keeps_4digit_years_quoted() {
    // Plain-text single-quoted spans ending in digits, 2-digit numbers, and 4-digit years close
    // with `’`, not `′`.
    assert_eq!(smarten_text("'42'"), "‘42’");
    assert_eq!(smarten_text("He answered '42'."), "He answered ‘42’.");
    assert_eq!(smarten_text("'05'"), "‘05’");
    assert_eq!(smarten_text("'1984'"), "‘1984’");
    assert_eq!(smarten_text("'Chapter 2'"), "‘Chapter 2’");
    assert_eq!(
        smarten_text("Read '1984' and 'Chapter 2' before '2024'."),
        "Read ‘1984’ and ‘Chapter 2’ before ‘2024’."
    );
    // 2-digit year/decade elisions still emit leading right apostrophe `’`.
    assert_eq!(
        smarten_text("the '90s and '05 and '68"),
        "the ’90s and ’05 and ’68"
    );
    assert_eq!(
        smarten_text("Class of '05's reunion"),
        "Class of ’05’s reunion"
    );
    assert_eq!(smarten_text("'90S rock"), "’90S rock");
    assert_eq!(smarten_text("'90sec'"), "‘90sec’");
    // Measurements and compound heights still emit primes, even inside single quotes.
    assert_eq!(smarten_text(r#"5'10""#), "5′10″");
    assert_eq!(
        smarten_text(r#"Cut 5' board and 5'10" beam."#),
        "Cut 5′ board and 5′10″ beam."
    );
    assert_eq!(
        smarten_text(r#"He said 'He is 5'10"'."#),
        "He said ‘He is 5′10″’."
    );
    // Names with internal apostrophes and trailing plural possessive stay apostrophes.
    assert_eq!(
        smarten_text("the O'Connors' house and O'Brien's book"),
        "the O’Connors’ house and O’Brien’s book"
    );

    // Markup cases including `E=mc<sup>'2'</sup>`, outer quotes across `<sup>`, and unquoted suffixes.
    let markup_cases = [
        (r#"E=mc<sup>'2'</sup>"#, "E=mc<sup>‘2’</sup>"),
        (
            r#"He said 'E=mc<sup>2</sup>'"#,
            "He said ‘E=mc<sup>2</sup>’",
        ),
        (
            r#"He said "E=mc<sup>'2'</sup>""#,
            "He said “E=mc<sup>‘2’</sup>”",
        ),
        (
            r#"foo<sup>'s</sup> and 5<sup>'</sup>"#,
            "foo<sup>’s</sup> and 5<sup>′</sup>",
        ),
    ];
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Single Quotes".into(),
            blocks: markup_cases
                .iter()
                .map(|(src, _)| Block::paragraph(parse_inlines_markup(src).unwrap()))
                .collect(),
            children: Vec::new(),
        }],
        ..Work::default()
    };
    apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    for (idx, (src, expected)) in markup_cases.iter().enumerate() {
        let Block::Paragraph { ref content, .. } = work.tree[0].blocks[idx] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            format_inlines_markup(content),
            *expected,
            "mismatch on markup case: {src}"
        );
    }

    // Strict idempotency and SingleQuotes/Primes subset commutativity.
    let second = apply_smart_typography(
        &mut work,
        &mut BTreeMap::new(),
        None,
        false,
        &SmartTypographyOptions::default(),
    )
    .unwrap();
    assert_eq!(second.substitutions, 0);

    for sample in [
        "'1984'",
        "'Chapter 2'",
        "the '90s and '05 and '68",
        r#"5'10""#,
        r#"He said 'He is 5'10"'."#,
        "the O'Connors' house",
    ] {
        let full = smarten_text(sample);
        assert_eq!(smarten_text(&full), full, "not idempotent on {sample}");
        let sq_then_pr = smarten_with(
            &smarten_with(sample, None, &[SmartRule::SingleQuotes]),
            None,
            &[SmartRule::Primes, SmartRule::DoubleQuotes],
        );
        let pr_then_sq = smarten_with(
            &smarten_with(sample, None, &[SmartRule::Primes, SmartRule::DoubleQuotes]),
            None,
            &[SmartRule::SingleQuotes],
        );
        assert_eq!(sq_then_pr, full, "sq->pr mismatch on {sample}");
        assert_eq!(pr_then_sq, full, "pr->sq mismatch on {sample}");
    }
}

#[test]
fn read_chapter_keeps_image_text_in_sync_with_caption_override() {
    let img_with_alt = AssetId("fig-map".into());
    let img_no_alt = AssetId("fig-plain".into());
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Figures".into(),
            blocks: vec![
                Block::Image {
                    asset_id: img_with_alt.clone(),
                    alt: "Harbor map".into(),
                    caption: Some("Original source caption".into()),
                },
                Block::Image {
                    asset_id: img_no_alt.clone(),
                    alt: String::new(),
                    caption: Some("Source caption".into()),
                },
            ],
            children: Vec::new(),
        }],
        ..Work::default()
    };

    // 1. Without overrides, text and caption reflect the source caption.
    let base = read_chapter(&work, &BTreeMap::new(), NodeId(1), 0, 10).unwrap();
    assert_eq!(
        base.blocks[0].caption.as_deref(),
        Some("Original source caption")
    );
    assert_eq!(
        base.blocks[0].text,
        "[Image: fig-map]: Original source caption"
    );
    assert_eq!(base.blocks[1].caption.as_deref(), Some("Source caption"));
    assert_eq!(base.blocks[1].text, "[Image: fig-plain]: Source caption");

    // 2. Custom caption_override updates BOTH caption and text.
    let mut overrides = BTreeMap::new();
    overrides.insert(
        img_with_alt.clone(),
        ImageSpec {
            caption_override: Some("  Custom engraved plate  ".into()),
            ..Default::default()
        },
    );
    let custom = read_chapter(&work, &overrides, NodeId(1), 0, 10).unwrap();
    assert_eq!(
        custom.blocks[0].caption.as_deref(),
        Some("Custom engraved plate")
    );
    assert_eq!(
        custom.blocks[0].text,
        "[Image: fig-map]: Custom engraved plate"
    );

    // 3. Hiding the caption with `""` clears caption and omits the caption suffix from text.
    overrides.insert(
        img_with_alt,
        ImageSpec {
            caption_override: Some(String::new()),
            ..Default::default()
        },
    );
    overrides.insert(
        img_no_alt,
        ImageSpec {
            caption_override: Some(String::new()),
            ..Default::default()
        },
    );
    let hidden = read_chapter(&work, &overrides, NodeId(1), 0, 10).unwrap();
    assert_eq!(hidden.blocks[0].caption, None);
    assert_eq!(hidden.blocks[0].text, "[Image: fig-map] (alt: Harbor map)");
    assert_eq!(hidden.blocks[1].caption, None);
    assert_eq!(hidden.blocks[1].text, "[Image: fig-plain]");
}

#[test]
fn replace_handles_nested_footnotes_and_aligns_blockquote_and_caption_offsets() {
    fn slice_utf16(s: &str, start: usize, end: usize) -> String {
        let units: Vec<u16> = s.encode_utf16().collect();
        String::from_utf16(&units[start..end]).unwrap()
    }

    let img_id = AssetId("bq-fig".into());
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Nested".into(),
            blocks: vec![
                // Block 0: nested Inline::Footnote inside Inline::Footnote.
                Block::paragraph(vec![
                    Inline::Text("Lead ".into()),
                    Inline::Footnote(vec![
                        Inline::Text("outer foo ".into()),
                        Inline::Footnote(vec![Inline::Text("inner foo".into())]),
                    ]),
                    Inline::Text(" tail foo".into()),
                ]),
                // Block 1: BlockQuote with SceneBreak, Paragraph, and Image caption.
                Block::BlockQuote(vec![
                    Block::SceneBreak,
                    Block::paragraph(vec![Inline::Text("Quote foo here".into())]),
                    Block::Image {
                        asset_id: img_id.clone(),
                        alt: "alt".into(),
                        caption: Some("  Caption foo text  ".into()),
                    },
                ]),
                // Block 2: Top-level image with padded caption.
                Block::Image {
                    asset_id: AssetId("top-fig".into()),
                    alt: String::new(),
                    caption: Some("   Top foo caption   ".into()),
                },
            ],
            children: Vec::new(),
        }],
        ..Work::default()
    };

    let overrides = BTreeMap::new();
    let readable = read_chapter(&work, &overrides, NodeId(1), 0, 10).unwrap();

    // 1. Dry run reports every match (including inside the nested footnote) with plain_start/plain_end
    //    matching exact UTF-16 slices of ReadableBlock.text.
    let dry = replace_text(
        &mut work,
        &mut overrides.clone(),
        None,
        "foo",
        "bar",
        &ReplaceOptions {
            caption_placements: false,
            own_only: false,
            case_sensitive: true,
            include_titles: false,
            whole_word: false,
            regex: false,
            samples: SampleWindow::default(),
            skip: None,
            only: None,
        },
        true,
    )
    .unwrap();
    assert_eq!(
        dry.replacements, 6,
        "expected 3 + 2 + 1 matches: {:?}",
        dry.samples
    );
    for sample in &dry.samples {
        let bi = sample.block_index.expect("block sample");
        let text = &readable.blocks[bi].text;
        for seg in sample.segments.iter().filter(|s| s.after.is_some()) {
            assert_eq!(
                slice_utf16(text, seg.plain_start.unwrap(), seg.plain_end.unwrap()),
                "foo",
                "offset mismatch in block {bi}: seg={seg:?}, text={text:?}"
            );
        }
    }

    // 2. Replacing with `only` targeting the nested inner footnote (block 0, ordinal 1) and
    //    the blockquote image caption (block 1, ordinal 1) with equal-length replacement (`bar`)
    //    must keep ordinals synchronized in validate_replace_limits and mutate only those two.
    let mut apply_overrides = BTreeMap::new();
    let applied = replace_text(
        &mut work,
        &mut apply_overrides,
        None,
        "foo",
        "bar",
        &ReplaceOptions {
            caption_placements: false,
            own_only: false,
            case_sensitive: true,
            include_titles: false,
            whole_word: false,
            regex: false,
            samples: SampleWindow::default(),
            skip: None,
            only: Some(vec![
                ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(0),
                    ordinal: 1,
                },
                ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(1),
                    ordinal: 1,
                },
            ]),
        },
        false,
    )
    .unwrap();
    assert_eq!(applied.replacements, 2);
    assert_eq!(
        work.tree[0].blocks[0].plain_text(),
        "Lead  [outer foo  [inner bar]] tail foo"
    );
    let Block::BlockQuote(ref children) = work.tree[0].blocks[1] else {
        panic!("expected blockquote");
    };
    assert_eq!(children[1].plain_text(), "Quote foo here");
    let Block::Image { ref caption, .. } = children[2] else {
        panic!("expected image in blockquote");
    };
    assert_eq!(caption.as_deref(), Some("  Caption bar text  "));
}

#[test]
fn plain_edit_wholly_deleting_formatted_span_with_adjacent_space_does_not_warn() {
    let mut work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Text("When Mr. Hiram B. Otis, ".into()),
                Inline::Strong(vec![Inline::Text("REMOVE ME".into())]),
                Inline::Text(" the American Minister, bought Canterville Chase.".into()),
            ])],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    // Deleting the entire Strong span plus its trailing space must not emit a crossed-span warning.
    let res = edit_block_text(
        &mut work,
        NodeId(1),
        0,
        "When Mr. Hiram B. Otis, the American Minister, bought Canterville Chase.".into(),
    )
    .unwrap();
    assert!(res.changed);
    assert!(
        res.warnings.is_empty(),
        "wholly deleting a formatted span with adjacent space must not warn: {:?}",
        res.warnings
    );
    assert_eq!(
        work.tree[0].blocks[0].plain_text(),
        "When Mr. Hiram B. Otis, the American Minister, bought Canterville Chase."
    );
}

#[test]
fn smart_typography_never_changes_preformatted_text_and_still_smartens_prose_around_it() {
    const CODE: &[&str] = &[
        "print(\"hi\")",
        "x = 'a' -- b",
        "  wait...",
        "a--b---c",
        "'90s \"quote\"",
        "",
    ];
    run_seeded("smarten_skips_preformatted", 60, |_, rng| {
        let mut blocks = Vec::new();
        for _ in 0..1 + rng.range(5) {
            let mut content = Vec::new();
            for i in 0..1 + rng.range(4) {
                if i > 0 {
                    content.push(Inline::LineBreak);
                }
                let line = rng.choose(CODE);
                if !line.is_empty() {
                    content.push(Inline::Text((*line).to_string()));
                }
            }
            let code = Block::Preformatted {
                content,
                language: None,
            };
            blocks.push(if rng.bool_pct(30) {
                Block::BlockQuote(vec![code])
            } else {
                code
            });
            blocks.push(Block::paragraph(vec![Inline::Text(
                "She said \"wait...\" -- then left.".into(),
            )]));
        }
        let make = |blocks: Vec<Block>| Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks,
                children: vec![],
            }],
            ..Work::default()
        };
        let prose_only: Vec<Block> = blocks
            .iter()
            .filter(|b| matches!(b, Block::Paragraph { .. }))
            .cloned()
            .collect();
        let mut work = make(blocks.clone());
        let mut prose_work = make(prose_only);
        let opts = SmartTypographyOptions::default();
        let dry =
            apply_smart_typography(&mut work.clone(), &mut BTreeMap::new(), None, true, &opts)
                .unwrap();
        let res =
            apply_smart_typography(&mut work, &mut BTreeMap::new(), None, false, &opts).unwrap();
        let prose_res =
            apply_smart_typography(&mut prose_work, &mut BTreeMap::new(), None, false, &opts)
                .unwrap();
        assert_eq!(res.substitutions, prose_res.substitutions);
        assert_eq!(dry.substitutions, prose_res.substitutions);
        assert!(res.substitutions > 0);
        for (before, after) in blocks.iter().zip(&work.tree[0].blocks) {
            match before {
                Block::Paragraph { .. } => assert_ne!(before, after),
                _ => assert_eq!(before, after, "preformatted text must stay byte-identical"),
            }
        }
    });
}

#[test]
fn preformatted_markup_round_trips_spaces_and_line_breaks_through_read_and_edit() {
    const PIECES: &[&str] = &["x", "a  b", "<tag>", "&amp;", "   ", "\t", "fn() {", "}"];
    run_seeded("preformatted_markup_round_trip", 80, |_, rng| {
        let mut lines: Vec<String> = Vec::new();
        for _ in 0..1 + rng.range(5) {
            let indent = " ".repeat(rng.range(6));
            let piece = if rng.bool_pct(15) {
                ""
            } else {
                rng.choose(PIECES)
            };
            lines.push(format!("{indent}{piece}"));
        }
        let content = crate::model::preformatted_inlines(&lines);
        if content.is_empty() {
            return;
        }
        let expected_lines = crate::model::plain_lines(&content);
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch".into(),
                blocks: vec![Block::Preformatted {
                    content: content.clone(),
                    language: Some("txt".into()),
                }],
                children: vec![],
            }],
            ..Work::default()
        };
        let view = read_chapter_with(
            &work,
            &BTreeMap::new(),
            NodeId(1),
            0,
            1,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_neighbors: false,
                include_inlines: true,
            },
        )
        .unwrap();
        let block = &view.blocks[0];
        assert_eq!(block.kind, "preformatted");
        assert_eq!(block.inlines.as_deref(), Some(&content[..]));
        let markup = block.markup.clone().unwrap();
        assert_eq!(
            parse_inlines_markup(&markup).unwrap(),
            content,
            "{markup:?}"
        );

        // Re-submitting the markup is a no-op; an edit keeps kind, language, and every space.
        let unchanged = edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            Some(markup.clone()),
            TextFormat::Markup,
            None,
        )
        .unwrap();
        assert!(!unchanged.changed);
        let edited_markup = format!("{markup}<br/>  tail  end");
        edit_block_text_with(
            &mut work,
            NodeId(1),
            0,
            Some(edited_markup),
            TextFormat::Markup,
            None,
        )
        .unwrap();
        let Block::Preformatted { content, language } = &work.tree[0].blocks[0] else {
            panic!("edit must keep the block kind");
        };
        assert_eq!(language.as_deref(), Some("txt"));
        let mut want = expected_lines.clone();
        want.push("  tail  end".into());
        assert_eq!(crate::model::plain_lines(content), want);

        assert!(
            edit_block_text_with(
                &mut work,
                NodeId(1),
                0,
                None,
                TextFormat::Plain,
                Some(BlockAlignPatch::Center),
            )
            .is_err(),
            "preformatted text has no alignment"
        );
    });
}

fn preformatted_block_of(work: &Work) -> &[Inline] {
    fn find(blocks: &[Block]) -> Option<&[Inline]> {
        blocks.iter().find_map(|b| match b {
            Block::Preformatted { content, .. } => Some(&content[..]),
            Block::BlockQuote(inner) => find(inner),
            _ => None,
        })
    }
    work.tree
        .iter()
        .find_map(|n| find(&n.blocks))
        .expect("a preformatted block")
}

/// The stored shape of a preformatted block: no tab or newline in any text, no line break at
/// either end.
fn assert_preformatted_shape(content: &[Inline], ctx: &str) {
    fn raw_whitespace(content: &[Inline]) -> bool {
        content.iter().any(|i| match i {
            Inline::Text(s) => s.contains(['\t', '\r', '\n']),
            Inline::Emphasis(c) | Inline::Strong(c) | Inline::Footnote(c) => raw_whitespace(c),
            _ => false,
        })
    }
    assert!(!raw_whitespace(content), "{ctx}: {content:?}");
    assert!(
        !matches!(content.first(), Some(Inline::LineBreak)),
        "{ctx}: {content:?}"
    );
    assert!(
        !matches!(content.last(), Some(Inline::LineBreak)),
        "{ctx}: {content:?}"
    );
}

/// Whatever text an edit (plain or markup) or a replacement brings into a preformatted block
/// (tabs, CR LF, LF, blank edge lines, styled runs, `<` and `&`), the stored block keeps its
/// shape, and a plain read gives back exactly the lines the edit meant. Re-submitting what a
/// read returns, in either format, changes nothing, so an imported block survives an untouched
/// save.
#[test]
fn preformatted_edits_and_replacements_keep_the_stored_shape() {
    const RAW: &[&str] = &[
        "x",
        "if (a < b && c)",
        "#include <stdio.h>",
        "\t",
        "a\tb",
        "\r\n",
        "\n",
        "\r",
        "  ",
        "&amp;",
        "}",
    ];
    const MARKUP: &[&str] = &[
        "x",
        "if (a &lt; b &amp;&amp; c)",
        "\t",
        "\r\n",
        "\n",
        "<br/>",
        "  ",
        "<i>y\tz</i>",
        "<b>\nw</b>",
    ];
    let source_lines = |text: &str| -> Vec<String> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines: Vec<String> = text
            .split('\n')
            .map(|l| crate::model::expand_tabs(l).into_owned())
            .collect();
        while lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines
    };
    let read = |work: &Work| {
        read_chapter_with(
            work,
            &BTreeMap::new(),
            NodeId(1),
            0,
            usize::MAX,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_neighbors: false,
                include_inlines: true,
            },
        )
        .unwrap()
        .blocks
        .into_iter()
        .find(|b| b.kind == "preformatted")
        .unwrap()
    };
    run_seeded("preformatted_edit_shape", 120, |_, rng| {
        // Import a fenced block, then save it untouched in both formats.
        let mut md = String::from("# Ch\n\n```c\n");
        for _ in 0..1 + rng.range(4) {
            let tab = if rng.bool_pct(30) { "\t" } else { "" };
            md.push_str(&format!(
                "{tab}{}{}\n",
                " ".repeat(rng.range(5)),
                rng.choose(RAW).trim()
            ));
        }
        md.push_str("end\n```\n");
        let mut work = crate::importer::Importer::import(
            &crate::importer::markdown::MarkdownImporter,
            md.as_bytes(),
        )
        .expect("import");
        assert_preformatted_shape(preformatted_block_of(&work), "import");
        let node = work.tree[0].id;
        let index = work.tree[0]
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Preformatted { .. }))
            .unwrap();
        let block = read(&work);
        for (text, format) in [
            (block.text.clone(), TextFormat::Plain),
            (block.markup.clone().unwrap(), TextFormat::Markup),
        ] {
            let res =
                edit_block_text_with(&mut work, node, index, Some(text), format, None).unwrap();
            assert!(!res.changed, "untouched {format:?} save of {md:?}");
        }

        // A plain edit stores exactly the lines it meant, with `<` and `&` kept literal.
        let mut plain = String::new();
        for _ in 0..1 + rng.range(8) {
            plain.push_str(rng.choose(RAW));
        }
        edit_block_text_with(
            &mut work,
            node,
            index,
            Some(plain.clone()),
            TextFormat::Plain,
            None,
        )
        .unwrap();
        let want = source_lines(&plain);
        let stored = preformatted_block_of(&work);
        assert_preformatted_shape(stored, &format!("plain {plain:?}"));
        if !want.is_empty() {
            assert_eq!(crate::model::plain_lines(stored), want, "plain {plain:?}");
            assert_eq!(read(&work).text, want.join("\n"), "plain {plain:?}");
        }

        // A markup edit with styled runs and real newlines.
        let mut markup = String::new();
        for _ in 0..1 + rng.range(8) {
            markup.push_str(rng.choose(MARKUP));
        }
        edit_block_text_with(
            &mut work,
            node,
            index,
            Some(markup.clone()),
            TextFormat::Markup,
            None,
        )
        .unwrap();
        assert_preformatted_shape(preformatted_block_of(&work), &format!("markup {markup:?}"));
        let block = read(&work);
        let again = edit_block_text_with(
            &mut work,
            node,
            index,
            block.markup.clone(),
            TextFormat::Markup,
            None,
        )
        .unwrap();
        assert!(!again.changed, "markup read-back of {markup:?}");

        // A replacement that brings tabs and newlines.
        let replacement = *rng.choose(&["\t", "\n", "\r\n\t", "\n\n", "q"]);
        let _ = replace_text(
            &mut work,
            &mut BTreeMap::new(),
            None,
            "x",
            replacement,
            &exact(),
            false,
        );
        assert_preformatted_shape(
            preformatted_block_of(&work),
            &format!("replace x with {replacement:?}"),
        );
    });
}

#[test]
fn a_preview_lists_a_title_left_blank_and_the_edit_is_refused() {
    let make_work = || Work {
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Prologue".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Prologue body text.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter Two".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Prologue reference here.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Work::default()
    };

    let opts = ReplaceOptions {
        caption_placements: false,
        own_only: false,
        case_sensitive: true,
        include_titles: true,
        whole_word: false,
        regex: false,
        samples: SampleWindow::default(),
        skip: None,
        only: None,
    };

    for replacement in ["", "   \t  "] {
        let mut work = make_work();
        let mut replace = |dry_run| {
            replace_text(
                &mut work,
                &mut BTreeMap::new(),
                None,
                "Prologue",
                replacement,
                &opts,
                dry_run,
            )
        };
        // The preview still counts and lists every match.
        let report = replace(true).expect("a preview shows what the edit would do");
        assert_eq!(report.emptied_titles, [NodeId(1)]);
        assert_eq!((report.matches, report.samples.len()), (3, 3));
        let err = replace(false).expect_err("emptying a chapter title must be rejected");
        assert!(
            err.contains("empty") && err.contains("title"),
            "expected clear empty-title error, got: {err}"
        );
        // Nothing is written, in the title or after it.
        {
            assert_eq!(work.tree[0].title, "Prologue");
            assert_eq!(work.tree[0].blocks[0].plain_text(), "Prologue body text.");
            assert_eq!(
                work.tree[1].blocks[0].plain_text(),
                "Prologue reference here."
            );
        }
    }

    // Partial replacement leaving non-whitespace text in the title still succeeds.
    let mut partial = make_work();
    let rep = replace_text(
        &mut partial,
        &mut BTreeMap::new(),
        None,
        "Chapter",
        "Part",
        &opts,
        false,
    )
    .expect("partial title replacement must succeed");
    assert_eq!(rep.replacements, 1);
    assert_eq!(partial.tree[1].title, "Part Two");

    // With include_titles: false, deleting the same word from body text is allowed.
    let mut body_only = make_work();
    let body_opts = ReplaceOptions {
        caption_placements: false,
        own_only: false,
        case_sensitive: true,
        include_titles: false,
        whole_word: false,
        regex: false,
        samples: SampleWindow::default(),
        skip: None,
        only: None,
    };
    let rep = replace_text(
        &mut body_only,
        &mut BTreeMap::new(),
        None,
        "Prologue",
        "",
        &body_opts,
        false,
    )
    .expect("deleting body text while keeping titles untouched must succeed");
    assert_eq!(rep.replacements, 2);
    assert_eq!(body_only.tree[0].title, "Prologue");
}

#[test]
fn bulk_edits_bound_the_resulting_markup_and_allow_oversize_imports_to_shrink() {
    // Keep an earlier match in scope to check that a failure leaves all blocks intact.
    // Include an escaped character whose replacement grows plain text but shrinks markup.
    for (seed, replacement, change) in [
        ("a'b", Some(("'", "&", true)), 4isize),
        ("a'b", Some(("'", "<", false)), 3),
        ("a<b", Some(("<", "xyz", true)), -1),
        ("a\"b", None, 2),
        ("a  b", None, -1),
    ] {
        for after in [MAX_MARKUP_BYTES, MAX_MARKUP_BYTES + 1] {
            let before = after.checked_add_signed(-change).unwrap();
            let fill = before - format_inlines_markup(&[Inline::Text(seed.into())]).len();
            let text = format!("{seed}{}{}", "&".repeat(fill / 5), "x".repeat(fill % 5));
            let mut work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter".into(),
                    blocks: vec![
                        Block::paragraph(vec![Inline::Text(seed.into())]),
                        Block::paragraph(vec![Inline::Text(text)]),
                    ],
                    children: Vec::new(),
                }],
                ..Work::default()
            };
            let mut overrides = BTreeMap::new();
            for dry in [true, false] {
                let budget = EditBudget::manuscript(&work, &overrides);
                let samples = SampleWindow {
                    limit: 0,
                    ..Default::default()
                };
                let result = if let Some((find, replace, case_sensitive)) = replacement {
                    replace_text_with_budget(
                        &mut work,
                        &mut overrides,
                        None,
                        find,
                        replace,
                        &ReplaceOptions {
                            samples,
                            case_sensitive,
                            ..exact()
                        },
                        dry,
                        budget,
                    )
                    .map(|_| ())
                } else {
                    smarten::apply_smart_typography_with_budget(
                        &mut work,
                        &mut overrides,
                        None,
                        dry,
                        &SmartTypographyOptions {
                            samples,
                            ..Default::default()
                        },
                        budget,
                    )
                    .map(|_| ())
                };
                let rejected = after > MAX_MARKUP_BYTES && change > 0;
                if rejected {
                    assert_eq!(
                        result,
                        Err(EditError::Markup(MarkupParseError::TooLarge {
                            bytes: after,
                            max_bytes: MAX_MARKUP_BYTES,
                        }))
                    );
                } else {
                    result.unwrap();
                }
                let blocks = &work.tree[0].blocks;
                assert_eq!(blocks[0].plain_text() == seed, dry || rejected);
                let Block::Paragraph { content, .. } = &blocks[1] else {
                    unreachable!()
                };
                assert_eq!(
                    format_inlines_markup(content).len(),
                    if dry || rejected { before } else { after }
                );
            }
        }
    }
}

#[test]
fn replace_text_enforces_whole_project_archive_growth_budget() {
    use super::replace::replace_text_with_budget;
    use crate::archive::export_project_archive;
    use crate::model::Project;

    // 1. Expanding many paragraphs past MAX_ARCHIVE_ENTRY_BYTES (64 MiB) is rejected atomically
    //    on both dry_run and apply while keeping every single block below MAX_EDIT_BLOCK_BYTES.
    let block_text = "x ".repeat(1_000); // 1,000 matches per block
    let blocks_per_chapter = 20;
    let chapters = 10; // 200,000 total matches; * 500B replacement = ~100 MiB (> 64 MiB entry cap)
    let make_work = || Work {
        tree: (1..=chapters as u32)
            .map(|i| LiteraryNode {
                id: NodeId(i),
                kind: NodeKind::Chapter,
                title: format!("Chapter {i}"),
                blocks: (0..blocks_per_chapter)
                    .map(|_| Block::paragraph(vec![Inline::Text(block_text.clone())]))
                    .collect(),
                children: Vec::new(),
            })
            .collect(),
        ..Work::default()
    };
    let replacement = "y".repeat(500); // 1,000 * 500 = 500 KiB (< 512 KiB per-block cap)
    let opts = ReplaceOptions {
        caption_placements: false,
        own_only: false,
        case_sensitive: true,
        include_titles: false,
        whole_word: false,
        regex: false,
        samples: SampleWindow::default(),
        skip: None,
        only: None,
    };

    for dry_run in [true, false] {
        let mut work = make_work();
        let err = replace_text(
            &mut work,
            &mut BTreeMap::new(),
            None,
            "x",
            &replacement,
            &opts,
            dry_run,
        )
        .expect_err("whole-project manifest growth past MAX_ARCHIVE_ENTRY_BYTES must be rejected");
        assert!(
            err.contains("archive") && err.contains("limit"),
            "expected archive-limit error, got: {err}"
        );
        // Atomicity: first chapter remains completely untouched.
        assert_eq!(work.tree[0].blocks[0].plain_text(), block_text);
    }

    // 2. When binary assets already consume nearly all of MAX_ARCHIVE_TOTAL_BYTES, even modest
    //    text growth that would push project.json + binaries past MAX_ARCHIVE_TOTAL_BYTES fails.
    let mut small_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Tight Budget".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("a ".repeat(2_000))])],
            children: Vec::new(),
        }],
        ..Work::default()
    };
    let tight_overhead = crate::policy::runtime_max_archive_total_bytes() - 50_000;
    let err = replace_text_with_budget(
        &mut small_work,
        &mut BTreeMap::new(),
        None,
        "a",
        &"b".repeat(100),
        &opts,
        false,
        EditBudget {
            capacity: crate::archive::EditCapacity::new(0, tight_overhead),
            books: &[],
        },
    )
    .expect_err("growth exceeding remaining total archive budget must be rejected")
    .into_message();
    assert!(
        err.contains("project archive limit"),
        "expected project-archive-limit error, got: {err}"
    );
    assert!(small_work.tree[0].blocks[0].plain_text().starts_with("a "));

    // 3. Shrinking replacements still succeed even under tight binary overhead.
    let shrunk = replace_text_with_budget(
        &mut small_work,
        &mut BTreeMap::new(),
        None,
        "a ",
        "z",
        &opts,
        false,
        EditBudget {
            capacity: crate::archive::EditCapacity::new(0, tight_overhead),
            books: &[],
        },
    )
    .expect("shrinking replacement must not be blocked by growth guard");
    assert_eq!(shrunk.replacements, 2_000);

    // 4. Growth that stays comfortably under the limit succeeds and saves via export_project_archive.
    let mut saveable = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Saveable".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("cat ".repeat(50))])],
            children: Vec::new(),
        }],
        ..Work::default()
    };
    let ok = replace_text(
        &mut saveable,
        &mut BTreeMap::new(),
        None,
        "cat",
        "elephant",
        &opts,
        false,
    )
    .expect("moderate growth under budget must succeed");
    assert_eq!(ok.replacements, 50);
    assert!(export_project_archive(&Project::from_work(saveable)).is_ok());
}

#[test]
fn markup_parse_errors_produce_typed_details_across_all_variants() {
    use crate::error::{ErrorCode, ErrorReason, MarkupErrorDetail, SessionError};

    let cases: &[(&str, MarkupErrorDetail)] = &[
        ("bad\0text", MarkupErrorDetail::NulByte),
        ("a < b", MarkupErrorDetail::UnescapedLt),
        (
            "a <i>b",
            MarkupErrorDetail::UnclosedTag {
                tag: "<i>".into(),
                expected: "</i>".into(),
            },
        ),
        (
            "a <b><i>b</b></i>",
            MarkupErrorDetail::MismatchedClose {
                found: "</b>".into(),
                expected: "</i>".into(),
            },
        ),
        ("a </br>", MarkupErrorDetail::ClosingBr),
        (
            "a </i>",
            MarkupErrorDetail::UnexpectedClose { tag: "</i>".into() },
        ),
        (
            "a <b/>",
            MarkupErrorDetail::SelfClosing { tag: "<b/>".into() },
        ),
        (
            "a <span>hi</span>",
            MarkupErrorDetail::UnsupportedTag {
                tag: "<span>".into(),
            },
        ),
        (
            "a <em>hi</em>",
            MarkupErrorDetail::UnsupportedAlias {
                tag: "<em>".into(),
                canonical: "<i>...</i>".into(),
            },
        ),
        (
            "a <BR/> b",
            MarkupErrorDetail::UnsupportedAlias {
                tag: "<BR/>".into(),
                canonical: "<br/>".into(),
            },
        ),
        (
            "<b class='x'>hi</b>",
            MarkupErrorDetail::TagAttributes {
                tag: "<b class='x'>".into(),
            },
        ),
        (
            "<fn>outer <fn>inner</fn></fn>",
            MarkupErrorDetail::NestedFootnote,
        ),
        (
            "<fn></fn>",
            MarkupErrorDetail::EmptyTag { tag: "<fn>".into() },
        ),
        (
            "<sup><i>x</i></sup>",
            MarkupErrorDetail::NestedInPlainTag {
                tag: "<sup>".into(),
            },
        ),
        ("<rt>orphan</rt>", MarkupErrorDetail::RtOutsideRuby),
        (
            "<ruby>base<rt>ann</rt><rt>extra</rt></ruby>",
            MarkupErrorDetail::RubyFormat,
        ),
        ("<ruby>base</ruby>", MarkupErrorDetail::RubyFormat),
        ("<ruby><rt>ann</rt></ruby>", MarkupErrorDetail::RubyFormat),
        (
            "<ruby>base<rt></rt></ruby>",
            MarkupErrorDetail::EmptyTag { tag: "<rt>".into() },
        ),
        (
            "<ruby>base<rt>ann</rt>tail</ruby>",
            MarkupErrorDetail::RubyFormat,
        ),
        (
            "<ruby><i>base</i><rt>ann</rt></ruby>",
            MarkupErrorDetail::RubyFormat,
        ),
        (
            "a &nbsp; b",
            MarkupErrorDetail::InvalidEntity {
                entity: "&nbsp;".into(),
            },
        ),
        (
            "a &#xD800; b",
            MarkupErrorDetail::InvalidEntity {
                entity: "&#xD800;".into(),
            },
        ),
    ];

    for (input, expected_detail) in cases {
        let err = parse_inlines_markup(input)
            .expect_err(&format!("expected typed parse error for {input:?}"));
        let detail = err.to_detail();
        assert_eq!(&detail, expected_detail, "input={input:?}");
        let explanation = err.to_string();
        let session = SessionError::from(err);
        let source = std::error::Error::source(&session).unwrap();
        assert!(source.is::<MarkupParseError>());
        let structured = session.to_structured();
        assert_eq!(structured.causes, [explanation.as_str()]);
        assert_eq!(
            structured.message.matches(&explanation).count(),
            1,
            "{}",
            structured.message
        );
        assert_eq!(structured.code, ErrorCode::InvalidInput);
        assert_eq!(structured.reason, Some(ErrorReason::InvalidInlineMarkup));
        assert_eq!(structured.markup.as_ref(), Some(expected_detail));
    }

    let deep = format!("{}x{}", "<b>".repeat(17), "</b>".repeat(17));
    let deep_err = parse_inlines_markup(&deep).unwrap_err();
    assert_eq!(
        deep_err.to_detail(),
        MarkupErrorDetail::NestingTooDeep { max: 16 }
    );
}

fn shared_plate() -> (Work, AssetId, ImageSpec) {
    let mut work = Work::default();
    work.metadata.title = "Illustrated book".into();
    let id = work.assets.insert("plate.png", "image/png", vec![1, 2, 3]);
    let image = || Block::Image {
        asset_id: id.clone(),
        alt: String::new(),
        caption: Some("Source...".into()),
    };
    let chapter = |i, blocks| LiteraryNode {
        id: NodeId(i),
        kind: NodeKind::Chapter,
        title: format!("Chapter {i}"),
        blocks,
        children: Vec::new(),
    };
    work.tree = vec![
        chapter(1, vec![image(), image()]),
        chapter(
            2,
            vec![Block::BlockQuote(vec![
                image(),
                Block::paragraph(vec![Inline::Text("Prose...".into())]),
            ])],
        ),
        chapter(3, vec![image()]),
        chapter(4, vec![image()]),
    ];
    let spec = ImageSpec {
        caption_override: Some("Shared...".into()),
        occurrence_caption_overrides: BTreeMap::from([("4:0".into(), "Custom".into())]),
        ..ImageSpec::default()
    };
    (work, id, spec)
}

/// Whatever items a window takes, it lists them as the whole list does. A shared caption goes with
/// the first image that shows it, so a window that starts after that image leaves it out.
#[test]
fn every_window_is_a_part_of_the_whole_list_of_samples() {
    let (mut work, id, spec) = shared_plate();
    for node in &mut work.tree {
        node.title.push_str("...");
    }
    for caption_placements in [false, true] {
        let mut list = |offset, limit| {
            let samples = SampleWindow {
                offset,
                limit,
                ..Default::default()
            };
            let replace = ReplaceOptions {
                caption_placements,
                include_titles: true,
                samples,
                ..exact()
            };
            let smart = SmartTypographyOptions {
                caption_placements,
                samples,
                ..Default::default()
            };
            let overrides = &mut BTreeMap::from([(id.clone(), spec.clone())]);
            let edit = replace_text(&mut work, overrides, None, "...", "!", &replace, true);
            let smart = apply_smart_typography(&mut work, overrides, None, true, &smart);
            let (edit, smart) = (edit.unwrap(), smart.unwrap());
            assert_eq!(edit.samples_total, smart.samples_total);
            [edit.samples, smart.samples].map(|samples| -> Vec<_> {
                (samples.iter())
                    .map(|sample| serde_json::to_value(sample).unwrap())
                    .collect()
            })
        };
        let whole = list(0, MAX_SAMPLE_LIMIT);
        let items = whole[0].len();
        // Four titles, the prose, and the shared caption once or in each of its four placements.
        assert_eq!(items, if caption_placements { 8 } else { 6 });
        for offset in 0..=items {
            for limit in 0..=items - offset {
                let part = whole.each_ref().map(|all| &all[offset..offset + limit]);
                assert_eq!(list(offset, limit), part, "{offset}, {limit}");
            }
        }
    }
}

#[test]
fn shared_caption_scopes_preserve_unselected_placements_and_round_trip_history() {
    use crate::archive::export_project_archive;
    use crate::model::Project;
    use crate::session::QuireSession;

    let (work, id, spec) = shared_plate();
    let mut project = Project::from_work(work);
    project.image_overrides.insert(id.clone(), spec.clone());
    let archive = export_project_archive(&project).unwrap();
    let occurrence = |i| ChangeOccurrence {
        node_id: NodeId(i),
        block_index: Some(0),
        ordinal: 0,
    };

    for smart in [false, true] {
        for (ids, only, skip, expected, count) in [
            (vec![1], None, None, vec!["1:0", "1:1"], 1),
            (vec![2, 3], None, None, vec!["2:0.0", "3:0"], 2),
            (vec![2, 3], None, Some(vec![occurrence(2)]), vec![], 1),
            (vec![], Some(vec![occurrence(1)]), None, vec!["1:0"], 1),
            // The shared caption belongs to chapter one. In chapter two
            // ordinal zero therefore names the prose after the nested image.
            (vec![], Some(vec![occurrence(2)]), None, vec![], 1),
        ] {
            let mut session = QuireSession::new();
            session.load_project_archive(&archive).unwrap();
            let ids = ids.into_iter().map(NodeId).collect::<Vec<_>>();
            let scope = (!ids.is_empty()).then_some(ids.as_slice());
            for dry in [true, false] {
                let (changes, samples) = if smart {
                    let options = SmartTypographyOptions {
                        only: only.clone(),
                        skip: skip.clone(),
                        ..Default::default()
                    };
                    let report = session
                        .apply_smart_typography_with(scope, dry, &options)
                        .unwrap();
                    (report.substitutions, report.samples)
                } else {
                    let options = ReplaceOptions {
                        only: only.clone(),
                        skip: skip.clone(),
                        ..exact()
                    };
                    let report = session
                        .replace_text_with(scope, "...", "…", &options, dry)
                        .unwrap();
                    (report.replacements, report.samples)
                };
                assert_eq!(changes, count);
                assert_eq!(samples.iter().map(|s| s.count).sum::<usize>(), count);
                if dry {
                    assert_eq!(session.project().unwrap().image_overrides[&id], spec);
                }
            }
            let mut after = spec.clone();
            for key in expected {
                after
                    .occurrence_caption_overrides
                    .insert(key.into(), "Shared…".into());
            }
            assert_eq!(session.project().unwrap().image_overrides[&id], after);
            let prose = session.read_chapter(NodeId(2), 0, 1).unwrap().blocks[0]
                .text
                .clone();
            assert!(prose.contains(
                if ids.contains(&NodeId(2)) || only == Some(vec![occurrence(2)]) {
                    "Prose…"
                } else {
                    "Prose..."
                }
            ));
            session.undo().unwrap();
            assert_eq!(session.project().unwrap().image_overrides[&id], spec);
            session.redo().unwrap();
            assert_eq!(session.project().unwrap().image_overrides[&id], after);
        }
    }
}

#[test]
fn single_occurrence_history_names_only_the_reviewed_block_for_shared_captions() {
    use crate::archive::export_project_archive;
    use crate::model::Project;
    use crate::session::QuireSession;

    let (work, id, spec) = shared_plate();
    let mut project = Project::from_work(work);
    project.image_overrides.insert(id.clone(), spec.clone());
    let archive = export_project_archive(&project).unwrap();

    for smart in [false, true] {
        for (caption_placements, node, block, key) in [
            (false, 1, 0, "1:0"),
            (true, 1, 1, "1:1"),
            (true, 2, 0, "2:0.0"),
        ] {
            let mut session = QuireSession::new();
            session.load_project_archive(&archive).unwrap();
            let only = Some(vec![ChangeOccurrence {
                node_id: NodeId(node),
                block_index: Some(block),
                ordinal: 0,
            }]);
            if smart {
                let options = SmartTypographyOptions {
                    caption_placements,
                    only,
                    ..Default::default()
                };
                session
                    .apply_smart_typography_with(None, false, &options)
                    .unwrap();
            } else {
                let options = ReplaceOptions {
                    caption_placements,
                    only,
                    ..exact()
                };
                session
                    .replace_text_with(None, "...", "…", &options, false)
                    .unwrap();
            }
            let mut after = spec.clone();
            after
                .occurrence_caption_overrides
                .insert(key.into(), "Shared…".into());
            assert_eq!(session.project().unwrap().image_overrides[&id], after);
            let undo = session.undo().unwrap();
            assert_eq!(undo.scope.node_ids, Some(vec![NodeId(node)]));
            assert_eq!(undo.scope.blocks, Some(vec![block]));
            assert_eq!(session.project().unwrap().image_overrides[&id], spec);
            assert_eq!(session.redo().unwrap().scope, undo.scope);
            assert_eq!(session.project().unwrap().image_overrides[&id], after);
        }
    }
}

#[test]
fn shared_caption_copies_check_capacity_and_archive_growth_before_any_edits() {
    use super::smarten::apply_smart_typography_with_budget;
    use crate::model::MAX_OCCURRENCE_CAPTION_OVERRIDES;

    for smart in [true, false] {
        for dry in [true, false] {
            for overflow in [false, true] {
                let (mut work, id, mut spec) = shared_plate();
                if overflow {
                    let image = work.tree[3].blocks[0].clone();
                    work.tree[3]
                        .blocks
                        .resize(MAX_OCCURRENCE_CAPTION_OVERRIDES, image);
                    for index in 1..MAX_OCCURRENCE_CAPTION_OVERRIDES {
                        spec.occurrence_caption_overrides
                            .insert(format!("4:{index}"), "Custom".into());
                    }
                }
                let mut overrides = BTreeMap::from([(id.clone(), spec.clone())]);
                let extra = if overflow {
                    0
                } else {
                    crate::policy::runtime_max_archive_total_bytes() - 1
                };
                let scope = Some(&[NodeId(2)][..]);
                let err = if smart {
                    apply_smart_typography_with_budget(
                        &mut work,
                        &mut overrides,
                        scope,
                        dry,
                        &Default::default(),
                        EditBudget {
                            capacity: crate::archive::EditCapacity::new(0, extra),
                            books: &[],
                        },
                    )
                    .unwrap_err()
                } else {
                    replace_text_with_budget(
                        &mut work,
                        &mut overrides,
                        scope,
                        "...",
                        "!",
                        &exact(),
                        dry,
                        EditBudget {
                            capacity: crate::archive::EditCapacity::new(0, extra),
                            books: &[],
                        },
                    )
                    .unwrap_err()
                }
                .into_message();
                assert!(
                    err.contains(if overflow {
                        "per-occurrence"
                    } else {
                        "archive"
                    }),
                    "{err}"
                );
                assert_eq!(overrides[&id], spec);
                assert!(work.tree[1].blocks[0].plain_text().contains("Prose..."));
            }
        }
    }
}

#[test]
fn caption_placements_select_only_the_reviewed_ordinals_and_round_trip_history() {
    use crate::archive::export_project_archive;
    use crate::model::Project;
    use crate::session::QuireSession;

    let (work, id, mut spec) = shared_plate();
    spec.caption_override = Some("First... Last...".into());
    let mut project = Project::from_work(work);
    project.image_overrides.insert(id.clone(), spec.clone());
    let archive = export_project_archive(&project).unwrap();
    let at = |node, block, ordinal| ChangeOccurrence {
        node_id: NodeId(node),
        block_index: Some(block),
        ordinal,
    };
    // A repeated image in one chapter, a nested copy and an untouched later copy.
    let included = vec![at(1, 0, 1), at(1, 1, 0), at(2, 0, 1)];
    let excluded = vec![
        at(1, 0, 0),
        at(1, 1, 1),
        at(2, 0, 0),
        at(2, 0, 2),
        at(3, 0, 0),
        at(3, 0, 1),
    ];
    let mut expected = spec.clone();
    for (key, value) in [
        ("1:0", "First... Last…"),
        ("1:1", "First… Last..."),
        ("2:0.0", "First... Last…"),
    ] {
        expected
            .occurrence_caption_overrides
            .insert(key.into(), value.into());
    }
    for smart in [false, true] {
        for only_mode in [false, true] {
            let mut session = QuireSession::new();
            session.load_project_archive(&archive).unwrap();
            for dry in [true, false] {
                let only = only_mode.then(|| included.clone());
                let skip = (!only_mode).then(|| excluded.clone());
                let (count, samples) = if smart {
                    let options = SmartTypographyOptions {
                        caption_placements: true,
                        only,
                        skip,
                        ..Default::default()
                    };
                    let r = session
                        .apply_smart_typography_with(None, dry, &options)
                        .unwrap();
                    (r.substitutions, r.samples)
                } else {
                    let options = ReplaceOptions {
                        caption_placements: true,
                        only,
                        skip,
                        ..exact()
                    };
                    let r = session
                        .replace_text_with(None, "...", "…", &options, dry)
                        .unwrap();
                    (r.replacements, r.samples)
                };
                assert_eq!(count, included.len());
                let mut selected = Vec::new();
                for sample in samples {
                    for seg in sample.segments {
                        if let Some(ordinal) = seg.ordinal {
                            selected.push(at(
                                sample.node_id.0,
                                sample.block_index.unwrap(),
                                ordinal,
                            ));
                        }
                    }
                }
                assert_eq!(selected, included);
                assert_eq!(
                    &session.project().unwrap().image_overrides[&id],
                    if dry { &spec } else { &expected }
                );
                assert!(
                    session.read_chapter(NodeId(2), 0, 1).unwrap().blocks[0]
                        .text
                        .contains("Prose...")
                );
            }
            session.undo().unwrap();
            assert_eq!(session.project().unwrap().image_overrides[&id], spec);
            session.redo().unwrap();
            assert_eq!(session.project().unwrap().image_overrides[&id], expected);
        }
    }
}

#[test]
fn caption_placements_keep_uniform_edits_compact_and_protect_a_skipped_copy() {
    use crate::model::MAX_OCCURRENCE_CAPTION_OVERRIDES;

    for smart in [true, false] {
        for protect in [false, true] {
            let (mut work, id, mut spec) = shared_plate();
            let count = MAX_OCCURRENCE_CAPTION_OVERRIDES + 2;
            work.tree.truncate(1);
            let blocks = &mut work.tree[0].blocks;
            blocks.resize(count, blocks[0].clone());
            spec.occurrence_caption_overrides.clear();
            let mut overrides = BTreeMap::from([(id.clone(), spec.clone())]);
            for dry in [true, false] {
                let skip = protect.then(|| {
                    vec![ChangeOccurrence {
                        node_id: NodeId(1),
                        block_index: Some(1),
                        ordinal: 0,
                    }]
                });
                let changed = if smart {
                    let options = SmartTypographyOptions {
                        caption_placements: true,
                        skip,
                        ..Default::default()
                    };
                    apply_smart_typography(&mut work, &mut overrides, None, dry, &options)
                        .unwrap()
                        .substitutions
                } else {
                    let options = ReplaceOptions {
                        caption_placements: true,
                        skip,
                        ..exact()
                    };
                    replace_text(&mut work, &mut overrides, None, "...", "…", &options, dry)
                        .unwrap()
                        .replacements
                };
                assert_eq!(changed, count - usize::from(protect));
                if dry {
                    assert_eq!(overrides[&id], spec);
                }
            }
            let result = &overrides[&id];
            assert_eq!(result.caption_override.as_deref(), Some("Shared…"));
            assert_eq!(
                result.occurrence_caption_overrides.len(),
                usize::from(protect)
            );
            if protect {
                assert_eq!(result.occurrence_caption_overrides["1:1"], "Shared...");
            }
        }
    }
}

#[test]
fn quote_match_offsets_follow_effective_captions_and_the_prose_after_each_image() {
    let (mut work, id, mut spec) = shared_plate();
    let image = work.tree[0].blocks[0].clone();
    spec.caption_override = Some("🔖 Longer... shared...".into());
    spec.occurrence_caption_overrides
        .insert("1:0.2.0".into(), "Local...".into());
    let text = || Block::paragraph(vec![Inline::Text("Next...".into())]);
    work.tree.truncate(1);
    work.tree[0].blocks = vec![Block::BlockQuote(vec![
        image.clone(),
        Block::SceneBreak,
        Block::BlockQuote(vec![image.clone(), text()]),
        image,
        text(),
    ])];
    for placements in [false, true] {
        let mut overrides = BTreeMap::from([(id.clone(), spec.clone())]);
        let read = read_chapter(&work, &overrides, NodeId(1), 0, 1).unwrap();
        let text = &read.blocks[0].text;
        assert_eq!(text.matches("🔖 Longer... shared...").count(), 2);
        assert!(text.contains("Local..."));
        assert!(!text.contains("Source..."));
        let replace = ReplaceOptions {
            caption_placements: placements,
            ..exact()
        };
        let smart = SmartTypographyOptions {
            caption_placements: placements,
            ..Default::default()
        };
        for report in [
            replace_text(&mut work, &mut overrides, None, "...", "!", &replace, true)
                .unwrap()
                .samples,
            apply_smart_typography(&mut work, &mut overrides, None, true, &smart)
                .unwrap()
                .samples,
        ] {
            let mut last = 0;
            let mut count = 0;
            for segment in &report[0].segments {
                let (Some(start), Some(end)) = (segment.plain_start, segment.plain_end) else {
                    continue;
                };
                assert!(start >= last);
                let actual: Vec<_> = text.encode_utf16().skip(start).take(end - start).collect();
                assert_eq!(String::from_utf16(&actual).unwrap(), segment.text);
                last = end;
                count += 1;
            }
            assert_eq!(count, if placements { 7 } else { 5 });
        }
    }
}

#[test]
fn top_level_caption_offsets_follow_trimmed_text_and_keep_untrimmed_leaf_marks() {
    let (mut work, id, mut spec) = shared_plate();
    let raw = "   🏮 Caption... Repeat...  ";
    spec.caption_override = Some(raw.into());
    spec.occurrence_caption_overrides
        .insert("1:1".into(), raw.into());
    work.tree.truncate(1);
    let mut overrides = BTreeMap::from([(id, spec)]);
    let read = read_chapter(&work, &overrides, NodeId(1), 0, 2).unwrap();
    let slice = |s: &str, start, end| {
        String::from_utf16(&s.encode_utf16().collect::<Vec<_>>()[start..end]).unwrap()
    };
    for caption_placements in [false, true] {
        let replace = ReplaceOptions {
            caption_placements,
            ..exact()
        };
        let smart = SmartTypographyOptions {
            caption_placements,
            ..Default::default()
        };
        for samples in [
            replace_text(&mut work, &mut overrides, None, "...", "!", &replace, true)
                .unwrap()
                .samples,
            apply_smart_typography(&mut work, &mut overrides, None, true, &smart)
                .unwrap()
                .samples,
        ] {
            assert_eq!(samples.len(), 2);
            for sample in samples {
                let text = &read.blocks[sample.block_index.unwrap()].text;
                let mut count = 0;
                for change in sample.segments.iter().filter(|s| s.after.is_some()) {
                    let mark = &change.marks[0];
                    assert_eq!(slice(raw, mark.start, mark.end), change.text);
                    let shown = slice(text, change.plain_start.unwrap(), change.plain_end.unwrap());
                    if change.text.trim().is_empty() {
                        assert!(shown.is_empty());
                    } else {
                        assert_eq!(shown, change.text);
                        count += 1;
                    }
                }
                assert_eq!(count, 2);
            }
        }
    }
}

#[test]
fn repeated_nested_matches_have_distinct_leaf_paths_even_when_filtered() {
    let (mut work, id, mut spec) = shared_plate();
    let image = work.tree[0].blocks[0].clone();
    spec.caption_override = Some("  🏮...  ".into());
    let mut overrides = BTreeMap::from([(id, spec)]);
    let inline = || vec![Inline::Text("🏮...".into())];
    work.tree.truncate(1);
    work.tree[0].blocks = vec![Block::BlockQuote(vec![
        Block::paragraph(inline()),
        Block::list(true, vec![inline(), vec![Inline::Emphasis(inline())]]),
        Block::BlockQuote(vec![
            image,
            Block::Table {
                headers: vec![inline(), inline()],
                rows: vec![vec![inline(), inline()]],
            },
        ]),
        Block::Table {
            headers: Vec::new(),
            rows: vec![vec![inline()]],
        },
    ])];
    let paths: &[&[usize]] = &[
        &[0, 0],
        &[1, 0, 0],
        &[1, 1, 0, 0],
        &[2, 0],
        &[2, 1, 0, 0, 0],
        &[2, 1, 0, 1, 0],
        &[2, 1, 1, 0, 0],
        &[2, 1, 1, 1, 0],
        &[3, 1, 0, 0],
    ];
    let text = read_chapter(&work, &overrides, NodeId(1), 0, 1)
        .unwrap()
        .blocks
        .remove(0)
        .text;
    let positions: Vec<_> = text
        .match_indices("...")
        .map(|(i, _)| text[..i].encode_utf16().count())
        .collect();
    assert_eq!(positions.len(), paths.len());
    let at = |ordinal| ChangeOccurrence {
        node_id: NodeId(1),
        block_index: Some(0),
        ordinal,
    };
    let chosen = vec![at(2), at(3), at(6), at(8)];
    for (only, skip) in [
        (None, None),
        (Some(chosen.clone()), None),
        (None, Some(chosen.clone())),
    ] {
        let expected: Vec<_> = (0..paths.len())
            .filter(|&i| {
                (only.is_none() || chosen.contains(&at(i)))
                    && (skip.is_none() || !chosen.contains(&at(i)))
            })
            .collect();
        let replace = ReplaceOptions {
            caption_placements: true,
            only: only.clone(),
            skip: skip.clone(),
            ..exact()
        };
        let smart = SmartTypographyOptions {
            caption_placements: true,
            rules: Some(vec![SmartRule::Ellipsis]),
            only,
            skip,
            ..Default::default()
        };
        for samples in [
            replace_text(&mut work, &mut overrides, None, "...", "!", &replace, true)
                .unwrap()
                .samples,
            apply_smart_typography(&mut work, &mut overrides, None, true, &smart)
                .unwrap()
                .samples,
        ] {
            let mut found = Vec::new();
            for seg in &samples[0].segments {
                let Some(i) = seg.ordinal else { continue };
                found.push(i);
                assert_eq!(seg.plain_start, Some(positions[i]));
                assert_eq!(seg.plain_end, Some(positions[i] + 3));
                assert_eq!(seg.marks.len(), 1);
                let mark = &seg.marks[0];
                assert_eq!(mark.leaf, paths[i]);
                let start = if i == 3 { 4 } else { 2 };
                assert_eq!((mark.start, mark.end), (start, start + 3));
            }
            assert_eq!(found, expected);
        }
    }
}
