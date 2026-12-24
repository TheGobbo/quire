//! Find & Replace with a regular expression, over the same titles, captions and formatted runs a
//! literal search reads.

use std::collections::BTreeMap;

use super::finder::{Finder, Part};
use super::preview_tests::{chapter, listing, literal, markup_of, paragraph, pattern, run};
use super::*;
use crate::pattern::PatternError;
use crate::testkit::run_seeded;

fn text_of(work: &Work) -> (String, Vec<Block>) {
    (work.tree[0].title.clone(), work.tree[0].blocks.clone())
}

/// `markup` with every match replaced, after the checks of [`preview_tests::replaced`].
fn replaced(markup: &str, find: &str, replace: &str, opts: &ReplaceOptions) -> (usize, String) {
    let (changes, after) = preview_tests::replaced(&paragraph(markup), find, replace, opts);
    (changes, markup_of(&after))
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
    let empty = run(
        &mut chapter(vec![paragraph("")]),
        "a*",
        "#",
        &pattern(),
        true,
    )
    .unwrap();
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
        // Text that a group moves takes its own formatting along, and what is typed between two
        // groups has the formatting around both.
        (
            "Binder, <i>Jane</i>",
            r"(\w+), (\w+)",
            "$2 $1",
            "<i>Jane</i> Binder",
        ),
        (
            "Binder, <i>Jane</i>",
            r"(\w+), (\w+)",
            "($2) $1",
            "(<i>Jane</i>) Binder",
        ),
        ("one <i>two</i>", "(.+)", "[$0]", "[one <i>two</i>]"),
        ("one <i>two</i>", r"(\w+)$", "[$1]", "one <i>[two]</i>"),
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

    // The preview names the leaf or list that each part of the result goes in.
    let work = &mut chapter(vec![paragraph(quoted)]);
    let dry = run(work, "\"([^\"]+)\"", "“$1”", &pattern(), true).unwrap();
    let change = dry.samples[0]
        .segments
        .iter()
        .find(|s| s.after.is_some())
        .unwrap();
    assert_eq!(change.after.as_deref(), Some("“it was never sewn”"));
    let runs: Vec<_> = (change.runs.iter())
        .map(|run| (run.path.as_slice(), run.text.as_str()))
        .collect();
    assert_eq!(
        runs,
        [(&[0][..], "“it was "), (&[1, 0], "never"), (&[2], " sewn”")]
    );
    // A result that is all in the first leaf has nothing to tell apart.
    for (find, replace, opts) in [
        ("He", "She", pattern()),
        ("was never", "is", literal()),
        (r"never sewn", "", pattern()),
    ] {
        let dry = run(work, find, replace, &opts, true).unwrap();
        let mut changes = dry.samples[0].segments.iter().filter(|s| s.after.is_some());
        assert!(changes.all(|change| change.runs.is_empty()), "{find}");
    }
}

/// Typed text of a literal search takes the place of all it finds, a line break too.
#[test]
fn a_space_typed_over_a_line_break_takes_its_place() {
    let folded = ReplaceOptions {
        case_sensitive: false,
        ..literal()
    };
    let (changes, text) = replaced("one<br/>two", " ", " ", &folded);
    assert_eq!((changes, text.as_str()), (1, "one two"));
}

/// The engine expands a replacement to text alone. Read as parts, it is the same text.
#[test]
fn a_replacement_reads_as_the_engine_expands_it() {
    const PIECES: &[&str] = &[
        "$", "$$", "$0", "$1", "$2", "$3", "$9", "$12", "${1}", "${2}", "${0}", "${9}", "$name",
        "${name}", "$names", "${names}", "${", "{", "}", "${}", "${ 1}", "${+1}", "$1x", "$_",
        "$-", "$é", "${é}", "x", "é ", "1", "name", "_",
    ];
    let find = r"(\w)(?P<name>\w)?(-)?";
    let engine = regex::Regex::new(find).unwrap();
    let text = "ab c-d é1";
    run_seeded("replacement_parts", 1_000, |_, rng| {
        let replace: String = (0..rng.range(7)).map(|_| *rng.choose(PIECES)).collect();
        let finder = Finder::new(find, Some(&replace), &pattern()).unwrap();
        let hits = finder.find(text);
        assert_eq!(hits.len(), engine.find_iter(text).count());
        for (hit, captures) in hits.iter().zip(engine.captures_iter(text)) {
            let mut expanded = String::new();
            captures.expand(&replace, &mut expanded);
            let read: String = (finder.replacement(text, *hit))
                .map(|part| match part {
                    Part::Source(bytes) => &text[bytes],
                    Part::Typed(typed) => typed,
                })
                .collect();
            assert_eq!(read, expanded, "{replace}");
        }
    });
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
    let mut work = chapter(vec![Block::paragraph(vec![
        text("a"),
        Inline::Footnote(vec![text("b"), inner, text(" a")]),
    ])]);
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
    let mut work = chapter(vec![paragraph("Fig. 3 shows the press.")]);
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

/// Whatever a run finds, puts in place and leaves out, its preview names the titles that the edit
/// may not write, and an edit with none of them leaves no title blank.
#[test]
fn a_preview_names_exactly_the_titles_that_stop_the_edit() {
    let mut stopped = 0;
    run_seeded("emptied_titles", 1_000, |_, rng| {
        let mut work = chapter(vec![paragraph("ink on ink")]);
        for id in 2..=4 {
            let mut node = work.tree[0].clone();
            node.id = NodeId(id);
            work.tree.push(node);
        }
        for node in &mut work.tree {
            let words = 1 + rng.range(3);
            node.title = (0..words)
                .map(|_| *rng.choose(&["ink", "a", "press"]))
                .collect::<Vec<_>>()
                .join(" ");
        }
        let before: Vec<_> = work.tree.iter().map(|node| node.title.clone()).collect();
        let find = *rng.choose(&["ink", "a", r"\w+", r"\w+|\s", ".+", "(a)|ink"]);
        let replace = *rng.choose(&["", " ", "$1", "x"]);
        let skip = (0..rng.range(4))
            .map(|_| ChangeOccurrence {
                node_id: NodeId(1 + rng.range(4) as u32),
                block_index: None,
                ordinal: rng.range(3),
            })
            .collect();
        let mut opts = ReplaceOptions {
            include_titles: true,
            skip: Some(skip),
            ..pattern()
        };
        let preview = run(&mut work, find, replace, &opts, true).unwrap();
        let listed = preview.emptied_titles;
        if let Some(first) = listed.first() {
            stopped += 1;
            let error = run(&mut work, find, replace, &opts, false)
                .unwrap_err()
                .into_message();
            assert!(
                error.contains(&format!("node {} empty", first.0)),
                "{error}"
            );
            let after: Vec<_> = work.tree.iter().map(|node| node.title.clone()).collect();
            assert_eq!(after, before);
        }

        // Those titles are all that stood in the way.
        let whole_title = listed.iter().flat_map(|&node_id| {
            (0..8).map(move |ordinal| ChangeOccurrence {
                node_id,
                block_index: None,
                ordinal,
            })
        });
        opts.skip.as_mut().unwrap().extend(whole_title);
        let applied = run(&mut work, find, replace, &opts, false).unwrap();
        assert_eq!(applied.emptied_titles, []);
        for (node, before) in work.tree.iter().zip(&before) {
            assert!(!node.title.trim().is_empty(), "{find} -> {replace:?}");
            assert!(!listed.contains(&node.id) || node.title == *before);
        }
    });
    assert!(
        stopped > 100,
        "only {stopped} runs would have emptied a title"
    );
}

#[test]
fn a_reviewed_selection_applies_only_its_matches() {
    let text = "p. 4, p. 15, p. 162 and p. 7";
    let mut dry = chapter(vec![paragraph(text)]);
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
        let mut work = chapter(vec![paragraph(text)]);
        run(&mut work, r"p\. (\d+)", "page $1", &opts, false).unwrap();
        assert_eq!(markup_of(&work.tree[0].blocks[0]), want);
    }
}

#[test]
fn a_refused_pattern_names_its_fault_and_changes_nothing() {
    let mut work = chapter(vec![paragraph("Chapter (")]);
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
    let mut work = chapter(vec![paragraph("sewn"), paragraph(prose.trim_end())]);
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
            capacity: crate::archive::EditCapacity::new(
                0,
                crate::policy::runtime_max_archive_total_bytes() - 50_000,
            ),
            books: &[],
        },
    )
    .unwrap_err();
    assert!(matches!(error, EditError::ArchiveFull(_)), "{error:?}");
    assert_eq!(text_of(&work), before);
}

/// How far past the limit a refused edit was counted.
fn counted_past_the_limit(
    block: &Block,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> usize {
    let refused = [true, false].map(|dry_run| {
        let mut work = chapter(vec![block.clone()]);
        let error = run(&mut work, find, replace, opts, dry_run).unwrap_err();
        assert_eq!(work.tree[0].blocks[0], *block);
        match error {
            EditError::Markup(MarkupParseError::TooLarge { bytes, .. }) => bytes - MAX_MARKUP_BYTES,
            other => panic!("{other:?}"),
        }
    });
    assert_eq!(refused[0], refused[1]);
    refused[0]
}

/// A group puts the reading of a ruby back with its text, so a long reading counts for every group
/// that repeats it, before any of them is written.
#[test]
fn readings_that_groups_repeat_count_against_the_limit() {
    let ruby = |reading: usize| {
        Block::paragraph(vec![Inline::Ruby {
            base: "ab".repeat(2_000),
            annotation: "r".repeat(reading),
        }])
    };
    // All 2,000 matches would write their readings in 400 MB. The sixth of them passes the limit.
    let block = ruby(100_000);
    let past = counted_past_the_limit(&block, "(.)(.)", "$2$1", &pattern());
    assert!(past < 100_100, "{past}");
    // Put back once, the reading fits as it did before.
    let (changes, after) = preview_tests::replaced(&block, "(.+)", "[$1]", &pattern());
    assert_eq!((changes, after.plain_text().len()), (1, 4_002));
    // So does a short one that every match repeats.
    let (changes, after) = preview_tests::replaced(&ruby(50), "(.)(.)", "$2$1", &pattern());
    assert_eq!((changes, after.plain_text()), (2_000, "ba".repeat(2_000)));
}

/// A group that catches many short leaves multiplies them, though their text is short: 4,096 of them
/// put back 2,048 times would be eight million pieces. The count stops as soon as they cannot fit,
/// even when their text alone would.
#[test]
fn leaves_that_groups_repeat_count_against_the_limit() {
    let marks = Block::paragraph(vec![Inline::Superscript("1".into()); 4_096]);
    for block in [
        marks,
        paragraph(&"a<br/>".repeat(2_048)),
        // Each of these has 256 characters, which take exactly the limit in 2,048 copies.
        paragraph(&"a<br/>".repeat(128)),
        paragraph(&"<i>a</i>b".repeat(128)),
        paragraph(&"<b>a<i>b</i></b>cd".repeat(64)),
        paragraph(&"&amp;".repeat(256)),
    ] {
        let past = counted_past_the_limit(&block, "^(.+)$", &"$1".repeat(2_048), &pattern());
        // It stops within one copy of the leaves.
        assert!(past <= markup_of(&block).len(), "{past}");
        // Put back as they are, or a few times, they fit.
        for (replace, copies) in [("$1", 1), ("$1$1$1", 3)] {
            let (changes, after) = preview_tests::replaced(&block, "^(.+)$", replace, &pattern());
            assert_eq!(changes, usize::from(copies > 1));
            let length = block.plain_text().len();
            assert_eq!(after.plain_text().len(), copies * length);
        }
    }
}

/// Emphasized text put back next to other emphasized text is one stretch with it, so its tags count
/// where the emphasis starts and not for every copy.
#[test]
fn copies_that_share_their_emphasis_are_not_refused_for_its_tags() {
    let block = paragraph(&"<i>a</i>x<i>b</i>".repeat(100));
    let copies = "$1$2".repeat(1_024);
    let (changes, after) = preview_tests::replaced(&block, "(a)x(b)", &copies, &pattern());
    let want = format!("<i>{}</i>", "ab".repeat(1_024 * 100));
    assert_eq!((changes, markup_of(&after)), (100, want));
}

/// A match inside a ruby goes on under the reading the ruby has. Put back where it was, it writes no
/// reading at all, and what is typed beside it adds only itself.
#[test]
fn a_long_ruby_writes_its_reading_once_for_all_of_its_matches() {
    let letters = "a".repeat(200_000);
    let ruby = |base: &str| {
        Block::paragraph(vec![Inline::Ruby {
            base: base.into(),
            annotation: "r".repeat(50),
        }])
    };
    let block = ruby(&letters);
    for (find, replace, opts) in [
        ("(.)", "$1", pattern()),
        ("(.)(.)", "$1$2", pattern()),
        (".", "a", pattern()),
        ("a", "a", literal()),
    ] {
        let (changes, after) = preview_tests::replaced(&block, find, replace, &opts);
        assert_eq!((changes, after), (0, block.clone()), "{find} -> {replace}");
    }
    // What is typed after the last letter goes after the ruby.
    let (changes, after) = preview_tests::replaced(&block, "(.)", "${1}x", &pattern());
    let Block::Paragraph { mut content, .. } = ruby(&("ax".repeat(199_999) + "a")) else {
        panic!("a paragraph");
    };
    content.push(Inline::Text("x".into()));
    assert_eq!((changes, after), (200_000, Block::paragraph(content)));
}

/// A listing stores a typed newline as a line break, which is longer in markup and splits the text
/// around it, and a typed tab as the spaces up to its stop. Both count as what it stores.
#[test]
fn lines_and_tabs_typed_into_a_listing_count_as_it_stores_them() {
    // 128 matches type 512 KiB, which 262,144 line breaks make 1.5 MiB. The 43rd passes the limit.
    let letters = listing(&("a".repeat(128) + "z"));
    let lines = "x\n".repeat(2_048);
    for opts in [literal(), pattern()] {
        let past = counted_past_the_limit(&letters, "a", &lines, &opts);
        assert_eq!(past, 43 * lines.len() * 3 - MAX_MARKUP_BYTES);
    }
    // A newline in a superscript is a character of it, and prose has no lines of its own.
    let raised = listing(&format!("<sup>{}</sup>", "a".repeat(100)));
    for block in [raised, paragraph(&"a".repeat(100))] {
        let (changes, after) = preview_tests::replaced(&block, "a", &lines, &literal());
        assert_eq!((changes, after.plain_text()), (100, lines.repeat(100)));
    }

    // Each match fills eight columns, so these take the limit to the byte and one more passes it.
    let columns = |matches: usize| listing(&"a".repeat(matches));
    let (_, after) = preview_tests::replaced(&columns(65_536), "a", "x\t", &literal());
    assert_eq!(after, listing(&"x       ".repeat(65_536)));
    let past = counted_past_the_limit(&columns(65_537), "a", "x\t", &literal());
    assert_eq!(past, 8);

    // The text after a line break needs the tags again that were open before it.
    let formatted = listing(&format!("<b><i>{}</i></b>", "ab".repeat(52_000)));
    let past = counted_past_the_limit(&formatted, "a", "\n", &literal());
    assert!(past <= "<br/><b><i></i></b>".len(), "{past}");
}

/// Parts of one block share its limit, whichever of them the text grows in. An import past the limit
/// may still be edited as long as it does not grow.
#[test]
fn the_limit_of_a_block_holds_for_all_of_its_parts_together() {
    let cells = |rows: usize, text: &str| Block::Table {
        headers: vec![vec![Inline::Text("sewn".into())]],
        rows: vec![vec![vec![Inline::Text(text.into())]]; rows],
    };
    // Every cell fits alone, and the sixth passes the limit with those before it.
    let table = cells(10, &"a".repeat(50_000));
    let past = counted_past_the_limit(&table, "(a+)", "$1$1", &pattern());
    assert!(past <= 100_000, "{past}");

    let long = cells(3, &"a".repeat(MAX_MARKUP_BYTES));
    for (find, replace) in [("a{40}", "b"), ("(a{40})", "$1"), ("(a{20})(a{20})", "$2")] {
        let (_, after) = preview_tests::replaced(&long, find, replace, &pattern());
        assert!(after.plain_text().len() <= long.plain_text().len());
    }
    counted_past_the_limit(&long, "(a+)", "${1}b", &pattern());
}

/// `$$` types one dollar sign, so a replacement that fits is not refused for the length it is
/// written in. 180,000 letters become 360,000 bytes, under the 512 KiB a block may hold.
#[test]
fn escaped_dollar_signs_count_as_what_they_type() {
    let block = paragraph(&"a".repeat(180_000));
    let (changes, after) = preview_tests::replaced(&block, "a", "$$$$", &pattern());
    assert_eq!(changes, 180_000);
    assert_eq!(after.plain_text(), "$".repeat(360_000));
    // Three to a letter pass the limit.
    for dry_run in [true, false] {
        let mut work = chapter(vec![block.clone()]);
        let error = run(&mut work, "a", "$$$$$$", &pattern(), dry_run).unwrap_err();
        assert!(
            matches!(error, EditError::Markup(MarkupParseError::TooLarge { .. })),
            "{error:?}"
        );
        assert_eq!(work.tree[0].blocks[0], block);
    }
}
