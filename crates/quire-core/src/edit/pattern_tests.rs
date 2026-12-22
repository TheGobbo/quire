//! Find & Replace with a regular expression, over the same titles, captions and formatted runs a
//! literal search reads.

use std::collections::BTreeMap;

use super::*;
use crate::model::NodeKind;
use crate::pattern::PatternError;
use crate::policy::MAX_ARCHIVE_TOTAL_BYTES;
use crate::testkit::{SeededRng, run_seeded};

fn literal() -> ReplaceOptions {
    ReplaceOptions {
        caption_placements: false,
        case_sensitive: true,
        include_titles: false,
        whole_word: false,
        regex: false,
        samples: SampleWindow {
            limit: MAX_SAMPLE_LIMIT,
            ..Default::default()
        },
        skip: None,
        only: None,
    }
}

fn pattern() -> ReplaceOptions {
    ReplaceOptions {
        regex: true,
        ..literal()
    }
}

/// One chapter, a paragraph for each markup string.
fn chapter(paragraphs: &[&str]) -> Work {
    Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 12: The Bindery".into(),
            blocks: paragraphs
                .iter()
                .map(|markup| Block::paragraph(parse_inlines_markup(markup).unwrap()))
                .collect(),
            children: Vec::new(),
        }],
        ..Work::default()
    }
}

fn run(
    work: &mut Work,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> Result<ReplaceReport, EditError> {
    let mut overrides = BTreeMap::new();
    let budget = EditBudget::manuscript(work, &overrides);
    replace_text_with_budget(
        work,
        &mut overrides,
        None,
        find,
        replace,
        opts,
        dry_run,
        budget,
    )
}

fn text_of(work: &Work) -> (String, Vec<Block>) {
    (work.tree[0].title.clone(), work.tree[0].blocks.clone())
}

fn markup_of(block: &Block) -> String {
    let Block::Paragraph { content, .. } = block else {
        panic!("a paragraph");
    };
    format_inlines_markup(content)
}

/// The changes of a dry run, as `(text, after)`.
fn changes(report: &ReplaceReport) -> Vec<(String, String)> {
    report
        .samples
        .iter()
        .flat_map(|sample| &sample.segments)
        .filter_map(|s| Some((s.text.clone(), s.after.clone()?)))
        .collect()
}

/// `markup` with every match replaced. The dry run must change nothing and show the same text.
fn replaced(markup: &str, find: &str, replace: &str, opts: &ReplaceOptions) -> (usize, String) {
    let mut work = chapter(&[markup]);
    let before = text_of(&work);
    let dry = run(&mut work, find, replace, opts, true).unwrap();
    assert_eq!(text_of(&work), before, "a dry run changes nothing");
    assert_eq!(changes(&dry).len(), dry.replacements);
    let shown = dry.samples.iter().map(|s| s.after.clone()).next();
    let done = run(&mut work, find, replace, opts, false).unwrap();
    assert_eq!(done.replacements, dry.replacements);
    if let Some(shown) = shown {
        assert_eq!(work.tree[0].blocks[0].plain_text(), shown, "{find}");
    }
    (done.replacements, markup_of(&work.tree[0].blocks[0]))
}

#[test]
fn metacharacters_and_references_work_only_with_the_pattern_option() {
    for (find, replace, opts, want) in [
        ("a.c", "$1 $$", literal(), (1, "$1 $$ abc a+c")),
        ("a.c", "[$0]", pattern(), (3, "[a.c] [abc] [a+c]")),
        ("a+", "x", literal(), (1, "a.c abc xc")),
        ("a+", "x", pattern(), (3, "x.c xbc x+c")),
        ("(a)(.)c", "$2$1", pattern(), (3, ".a ba +a")),
        ("a(?P<mid>.)c", "${mid}!$mid", pattern(), (3, ".!. b!b +!+")),
        // `$1x` names a group `1x`, which is not there; braces end the name.
        (
            "a(.)c",
            "$1x|${1}x|$$|$9",
            pattern(),
            (3, "|.x|$| |bx|$| |+x|$|"),
        ),
        (
            "a.c",
            "$$1 costs $$5",
            pattern(),
            (3, "$1 costs $5 $1 costs $5 $1 costs $5"),
        ),
    ] {
        let (count, text) = replaced("a.c abc a+c", find, replace, &opts);
        assert_eq!((count, text.as_str()), want, "{find} -> {replace}");
    }
}

#[test]
fn case_and_word_edges_apply_to_what_a_pattern_matches() {
    let folded = ReplaceOptions {
        case_sensitive: false,
        ..pattern()
    };
    let words = ReplaceOptions {
        whole_word: true,
        ..pattern()
    };
    for (text, find, opts, want) in [
        ("Émile émile", "émile", &pattern(), (1, "Émile #")),
        ("Émile émile", "émile", &folded, (2, "# #")),
        ("ΟΔΟΣ οδος οδοσ", "οδος", &folded, (3, "# # #")),
        (
            "cat catalog bobcat cat.",
            "c.t",
            &words,
            (2, "# catalog bobcat #."),
        ),
        ("cat catalog bobcat", "c.t", &pattern(), (3, "# #alog bob#")),
        // Digits and the underscore continue a word. A dash does not, on either side of the edge.
        ("12 a12 1_2 1-2", r"\d+", &words, (3, "# a12 1_2 #-#")),
        ("a--b", "-+", &words, (1, "a#b")),
        // The edges judge the match. The pattern reads the words around it as it is written.
        ("cat category", "cat|category", &words, (1, "# category")),
        ("cat category", "category|cat", &words, (2, "# #")),
    ] {
        let (count, text) = replaced(text, find, "#", opts);
        assert_eq!((count, text.as_str()), want, "{find} in {text}");
    }
}

/// `^`, `$`, `\b` and `a*` match between two characters too. Those have no text to mark, count or
/// replace, and must not stop the search.
#[test]
fn matches_without_text_are_skipped() {
    for (find, want) in [
        ("a*", (2, "b# #n")),
        ("^", (0, "baa an")),
        ("$", (0, "baa an")),
        (r"\b", (0, "baa an")),
        ("(?:)", (0, "baa an")),
        ("a??", (0, "baa an")),
        ("^b*|n?$", (2, "#aa a#")),
        ("|a", (0, "baa an")),
    ] {
        let (count, text) = replaced("baa an", find, "#", &pattern());
        assert_eq!((count, text.as_str()), want, "{find}");
    }
    let empty = run(&mut chapter(&[""]), "a*", "#", &pattern(), true).unwrap();
    assert_eq!((empty.replacements, empty.samples.len()), (0, 0));
}

#[test]
fn text_a_pattern_puts_back_keeps_its_formatting() {
    let quoted = "He said \"it was <i>never</i> sewn\" twice.";
    for (markup, find, replace, want) in [
        (
            quoted,
            "\"([^\"]+)\"",
            "“$1”",
            "He said “it was <i>never</i> sewn” twice.",
        ),
        // The same words typed into a literal replacement land in the first run, as they always did.
        (
            "end.<i>Next</i>",
            r"(\w)\.(\w)",
            "$1. $2",
            "end. <i>Next</i>",
        ),
        (
            "Chapter 1: The <b>Big</b> Day",
            r"Chapter (\d+): (.*)",
            "$2",
            "The <b>Big</b> Day",
        ),
        // Every line break reads as a space, and one that a pattern puts back stays a line break.
        ("one<br/>two  three", r"\s+", " ", "one<br/>two three"),
        (
            "Roses are red,<br/>violets are blue",
            r"red,\s(\w+)",
            "white, $1",
            "Roses are white,<br/>violets are blue",
        ),
        (
            "See <ruby>漢字<rt>かんじ</rt></ruby> here",
            r"(\w+) here",
            "$1 there",
            "See <ruby>漢字<rt>かんじ</rt></ruby> there",
        ),
        // Moved text joins the text it now follows.
        (
            "Binder, <i>Jane</i>",
            r"(\w+), (\w+)",
            "$2 $1",
            "<i>Jane Binder</i>",
        ),
        ("x<b>y</b>z", "xyz", "", ""),
    ] {
        let (count, text) = replaced(markup, find, replace, &pattern());
        assert!(count > 0, "{find}");
        assert_eq!(text, want, "{find}");
    }
    let typed = replaced(
        quoted,
        "\"it was never sewn\"",
        "“it was never sewn”",
        &literal(),
    );
    assert_eq!(typed.1, "He said “it was never sewn” twice.");

    // The preview places each part of the result in the run it ends up in.
    let work = &mut chapter(&[quoted]);
    let dry = run(work, "\"([^\"]+)\"", "“$1”", &pattern(), true).unwrap();
    let change = dry.samples[0]
        .segments
        .iter()
        .find(|s| s.after.is_some())
        .unwrap();
    assert_eq!(change.after.as_deref(), Some("“it was never sewn”"));
    let parts: Vec<_> = change
        .marks
        .iter()
        .map(|m| (m.leaf.clone(), m.after.as_deref().unwrap()))
        .collect();
    assert_eq!(
        parts,
        [
            (vec![0], "“it was "),
            (vec![1, 0], "never"),
            (vec![2], " sewn”")
        ]
    );
    // One run, or a literal search, has nothing to divide.
    let dry = run(work, "He", "She", &pattern(), true).unwrap();
    assert!(dry.samples[0].segments[0].marks[0].after.is_none());
    let dry = run(work, "was never", "is", &literal(), true).unwrap();
    assert!(
        dry.samples[0].segments[1]
            .marks
            .iter()
            .all(|m| m.after.is_none())
    );
}

/// The same space typed over a line break keeps the break for a pattern and takes its place for a
/// literal search, so the preview must tell the two apart.
#[test]
fn a_space_put_back_over_a_line_break_says_whether_the_break_stays() {
    let folded = ReplaceOptions {
        case_sensitive: false,
        ..literal()
    };
    for (find, opts, after, want) in [
        (r"\s", pattern(), Some(" "), "one<br/>two"),
        (" ", folded, None, "one two"),
    ] {
        let mut work = chapter(&["one<br/>two"]);
        let dry = run(&mut work, find, " ", &opts, true).unwrap();
        let change = &dry.samples[0].segments[1];
        assert_eq!(change.after.as_deref(), Some(" "));
        let [mark] = change.marks.as_slice() else {
            panic!("one leaf: {:?}", change.marks);
        };
        assert_eq!(
            (mark.leaf.as_slice(), mark.after.as_deref()),
            (&[1][..], after)
        );
        run(&mut work, find, " ", &opts, false).unwrap();
        assert_eq!(markup_of(&work.tree[0].blocks[0]), want, "{find}");
    }
}

/// A note hangs between two characters. A pattern reads up to it as up to the end of a line, never
/// over it, and a note at either end does not move the ends of the text.
#[test]
fn a_pattern_never_takes_in_a_note() {
    let noted = "First.<fn>Gilt.</fn>  Then <i>paste.</i><fn>Wheat.</fn>";
    for (find, replace, want) in [
        (
            r"\.$",
            "!",
            "First.<fn>Gilt!</fn>  Then <i>paste!</i><fn>Wheat!</fn>",
        ),
        (
            r"\s{2,}",
            " ",
            "First.<fn>Gilt.</fn> Then <i>paste.</i><fn>Wheat.</fn>",
        ),
        (
            "^(.*)",
            "[$1]",
            "[First.]<fn>[Gilt.]</fn>  Then <i>paste.</i><fn>[Wheat.]</fn>",
        ),
        // Over a note, on either side of it or both, nothing is replaced.
        (r"First[^T]+Then", "#", noted),
        (r"First\W+", "#", noted),
        (r"(?s)First.*paste", "#", noted),
    ] {
        let (_, text) = replaced(noted, find, replace, &pattern());
        assert_eq!(text, want, "{find}");
    }
    // A note inside a note reads the same way, and matches count in reading order.
    let text = |s: &str| Inline::Text(s.into());
    let inner = Inline::Footnote(vec![text("c a")]);
    let mut work = chapter(&[]);
    work.tree[0].blocks = vec![Block::paragraph(vec![
        text("a"),
        Inline::Footnote(vec![text("b"), inner, text(" a")]),
    ])];
    let second = ReplaceOptions {
        only: Some(vec![ChangeOccurrence {
            node_id: NodeId(1),
            block_index: Some(0),
            ordinal: 1,
        }]),
        ..pattern()
    };
    let done = run(&mut work, "a$", "$0!", &second, false).unwrap();
    assert_eq!(done.replacements, 1);
    assert_eq!(work.tree[0].blocks[0].plain_text(), "a [b [c a!] a]");
}

#[test]
fn titles_and_captions_take_the_pattern_and_keep_their_limits() {
    let figure = AssetId("plate.png".into());
    let mut work = chapter(&["Fig. 3 shows the press."]);
    work.tree[0].blocks.push(Block::Image {
        asset_id: figure.clone(),
        alt: String::new(),
        caption: Some("Fig. 3: The press".into()),
    });
    let titles = ReplaceOptions {
        include_titles: true,
        ..pattern()
    };
    let report = run(&mut work, r"(\d+): The (\w+)", "$1. $2", &titles, false).unwrap();
    assert_eq!(report.replacements, 2);
    assert_eq!(work.tree[0].title, "Chapter 12. Bindery");
    assert_eq!(
        work.tree[0].blocks[1],
        Block::Image {
            asset_id: figure,
            alt: String::new(),
            caption: Some("Fig. 3. press".into()),
        }
    );

    let before = text_of(&work);
    let title_limit = crate::model::bounds::MAX_PAGE_TITLE_CHARS;
    for (find, replace, opts, want) in [
        ("(.+Bindery)", "$1".repeat(title_limit), &titles, "title"),
        (
            "(.+press)$",
            "$1".repeat(MAX_IMAGE_CAPTION_CHARS),
            &pattern(),
            "caption",
        ),
        (".+", String::new(), &titles, "empty"),
    ] {
        for dry_run in [true, false] {
            let error = run(&mut work, find, &replace, opts, dry_run)
                .unwrap_err()
                .into_message();
            assert!(error.contains(want), "{find}: {error}");
            assert_eq!(text_of(&work), before);
        }
    }
}

#[test]
fn a_reviewed_selection_applies_only_its_matches() {
    let text = "p. 4, p. 15, p. 162 and p. 7";
    let mut dry = chapter(&[text]);
    let report = run(&mut dry, r"p\. (\d+)", "page $1", &pattern(), true).unwrap();
    let ordinals: Vec<_> = report.samples[0]
        .segments
        .iter()
        .filter_map(|s| s.ordinal)
        .collect();
    assert_eq!(ordinals, [0, 1, 2, 3]);
    let hit = |ordinal| ChangeOccurrence {
        node_id: NodeId(1),
        block_index: Some(0),
        ordinal,
    };
    for (skip, only, want) in [
        (
            Some(vec![hit(1), hit(3)]),
            None,
            "page 4, p. 15, page 162 and p. 7",
        ),
        (None, Some(vec![hit(2)]), "p. 4, p. 15, page 162 and p. 7"),
        (None, Some(Vec::new()), text),
    ] {
        let opts = ReplaceOptions {
            skip,
            only,
            ..pattern()
        };
        let mut work = chapter(&[text]);
        run(&mut work, r"p\. (\d+)", "page $1", &opts, false).unwrap();
        assert_eq!(markup_of(&work.tree[0].blocks[0]), want);
    }
}

#[test]
fn a_refused_pattern_names_its_fault_and_changes_nothing() {
    let mut work = chapter(&["Chapter ("]);
    let before = text_of(&work);
    for (find, want) in [
        ("Chapter (", PatternError::Invalid("unclosed group".into())),
        (r"(?:\w{100}){100}", PatternError::TooComplex),
    ] {
        for dry_run in [true, false] {
            let error = run(&mut work, find, "$1", &pattern(), dry_run).unwrap_err();
            assert_eq!(error, EditError::Pattern(want.clone()), "{find}");
        }
    }
    // The limits on typed text hold for a pattern too, and literal text is never read as one.
    let long = "a".repeat(crate::model::bounds::MAX_FIND_REPLACE_CHARS + 1);
    for (find, replace) in [
        (long.as_str(), ""),
        ("a", long.as_str()),
        ("", "x"),
        ("a", "\0"),
    ] {
        let error = run(&mut work, find, replace, &pattern(), true).unwrap_err();
        assert!(matches!(error, EditError::InvalidInput(_)), "{error:?}");
    }
    assert_eq!(text_of(&work), before);
    assert_eq!(replaced("Chapter (", "Chapter (", "#", &literal()).1, "#");
}

/// References can multiply a long match, so the block and project limits hold for the text they
/// write, and a replacement no block could hold is refused before it is built.
#[test]
fn references_that_outgrow_a_limit_are_refused_before_any_block_changes() {
    let prose = "sewn ".repeat(20_000);
    let mut work = chapter(&["sewn", prose.trim_end()]);
    let before = text_of(&work);
    for (find, replace) in [
        // Six copies of 100 KB pass the 512 KiB block limit by a little.
        ("^(.+)$", "$1".repeat(6)),
        // 2,048 copies would take 200 MB to build.
        ("^(.+)$", "$1".repeat(2_048)),
        // Many short matches grow past the limit together.
        (r"(\w+)", "$1".repeat(8)),
    ] {
        for dry_run in [true, false] {
            let error = run(&mut work, find, &replace, &pattern(), dry_run).unwrap_err();
            assert!(
                matches!(error, EditError::Markup(MarkupParseError::TooLarge { .. })),
                "{error:?}"
            );
            assert_eq!(text_of(&work), before, "the first block matched too");
        }
    }
    // Dollar signs are not references, and dropping text always fits.
    let (count, _) = replaced(&prose, "sewn", &"$$".repeat(3), &pattern());
    assert_eq!(count, 20_000);

    let mut overrides = BTreeMap::new();
    let error = replace_text_with_budget(
        &mut work,
        &mut overrides,
        None,
        r"(\w+)",
        "$1$1",
        &pattern(),
        false,
        EditBudget {
            capacity: crate::archive::EditCapacity::new(0, MAX_ARCHIVE_TOTAL_BYTES - 50_000),
            books: &[],
        },
    )
    .unwrap_err();
    assert!(matches!(error, EditError::ArchiveFull(_)), "{error:?}");
    assert_eq!(text_of(&work), before);
}

const RUNS: &[&str] = &[
    "Sewn", " ", "  ", "in ", "12", ". ", ", ", "\"", "é", "漢字", "𝒜b", "-", "(", ")", "a a",
];

fn random_run(rng: &mut SeededRng, depth: usize) -> Vec<Inline> {
    let mut out = Vec::new();
    for _ in 0..1 + rng.range(5) {
        let text = |rng: &mut SeededRng| -> String {
            (0..1 + rng.range(3)).map(|_| *rng.choose(RUNS)).collect()
        };
        out.push(match rng.range(if depth == 0 { 5 } else { 8 }) {
            0..=2 => Inline::Text(text(rng)),
            3 => Inline::LineBreak,
            4 => Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            },
            5 => Inline::Emphasis(random_run(rng, depth - 1)),
            6 => Inline::Strong(random_run(rng, depth - 1)),
            _ => Inline::Footnote(random_run(rng, depth - 1)),
        });
    }
    normalize_inlines(out)
}

fn count(run: &[Inline], is: fn(&Inline) -> bool) -> usize {
    run.iter()
        .map(|inline| {
            let inside = match inline {
                Inline::Footnote(run) | Inline::Emphasis(run) | Inline::Strong(run) => {
                    count(run, is)
                }
                _ => 0,
            };
            usize::from(is(inline)) + inside
        })
        .sum()
}

fn is_line_break(run: &[Inline], leaf: &[usize]) -> bool {
    match &run[leaf[0]] {
        Inline::Footnote(run) | Inline::Emphasis(run) | Inline::Strong(run) => {
            is_line_break(run, &leaf[1..])
        }
        inline => *inline == Inline::LineBreak,
    }
}

/// Whatever the formatting: a dry run shows exactly the text that applying leaves, all at once or
/// one match at a time. A match put back whole changes nothing, no note is lost, only a line break
/// that stays a space stays, and without notes the text is what the regular expression engine makes
/// of it.
#[test]
fn a_dry_run_an_apply_and_the_engine_agree_on_any_formatted_run() {
    const FINDS: &[&str] = &[
        r"\s+",
        r"(\w+) (\w+)",
        ".+",
        r"[^\w\s]+",
        "\"([^\"]*)\"",
        r"(\d)(\d)?",
        r"\w",
        "(a) a|é",
        r"^(\W*)(\w+)",
        r"(\w+)(\W*)$",
    ];
    const REPLACES: &[&str] = &["", "$0", "$1", "$2 $1", "[$0]", "$$", "x", "$1$1"];
    let with = |segments: &[DiffSegment], changed: &dyn Fn(usize) -> bool| -> String {
        let shown = |s: &DiffSegment| match (&s.after, s.ordinal) {
            (Some(after), Some(ordinal)) if changed(ordinal) => after.clone(),
            _ => s.text.clone(),
        };
        segments.iter().map(shown).collect()
    };
    run_seeded("pattern_replace", 400, |_, rng| {
        let content = random_run(rng, 2);
        let mut work = chapter(&[]);
        work.tree[0].blocks = vec![Block::paragraph(content.clone())];
        let original = work.clone();
        let plain = original.tree[0].blocks[0].plain_text();
        let find = *rng.choose(FINDS);
        let replace = *rng.choose(REPLACES);
        let case = format!("{find} -> {replace} in {content:?}");

        let dry = run(&mut work, find, replace, &pattern(), true).unwrap();
        assert_eq!(text_of(&work), text_of(&original), "{case}");
        let segments = dry.samples.first().map_or(&[][..], |s| &s.segments);
        let mut broken = 0;
        for change in segments.iter().filter(|s| s.after.is_some()) {
            assert!(!change.text.is_empty(), "{case}");
            assert!(change.marks.iter().all(|m| m.start < m.end), "{case}");
            let parts: Option<String> = change.marks.iter().map(|m| m.after.as_deref()).collect();
            assert!(parts.is_none() || parts == change.after, "{case}");
            broken += (change.marks.iter())
                .filter(|m| is_line_break(&content, &m.leaf) && m.after.as_deref() != Some(" "))
                .count();
        }
        // A sample shortens the unchanged text of a long run.
        let whole = dry.replacements > 0 && with(segments, &|_| false) == plain;

        run(&mut work, find, replace, &pattern(), false).unwrap();
        let block = &work.tree[0].blocks[0];
        let Block::Paragraph { content: after, .. } = block else {
            panic!("a paragraph");
        };
        if whole {
            assert_eq!(block.plain_text(), with(segments, &|_| true), "{case}");
        }
        let notes = |run| count(run, |inline| matches!(inline, Inline::Footnote(_)));
        let breaks = |run| count(run, |inline| *inline == Inline::LineBreak);
        assert_eq!(notes(after), notes(&content), "{case}");
        assert_eq!(breaks(after), breaks(&content) - broken, "{case}");
        if replace == "$0" || dry.replacements == 0 {
            assert_eq!(after, &content, "{case}");
        }
        if notes(&content) == 0 {
            let engine = regex::Regex::new(find).unwrap();
            let expected = engine.replace_all(&plain, |found: &regex::Captures| {
                let mut text = String::new();
                if !found[0].is_empty() {
                    found.expand(replace, &mut text);
                }
                text
            });
            assert_eq!(block.plain_text(), expected, "{case}");
        }

        for ordinal in 0..dry.replacements {
            let opts = ReplaceOptions {
                only: Some(vec![ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(0),
                    ordinal,
                }]),
                ..pattern()
            };
            let mut work = original.clone();
            let done = run(&mut work, find, replace, &opts, false).unwrap();
            assert_eq!(done.replacements, 1, "{case}");
            if whole {
                let want = with(segments, &|changed| changed == ordinal);
                assert_eq!(work.tree[0].blocks[0].plain_text(), want, "{case}");
            }
        }
    });
}
