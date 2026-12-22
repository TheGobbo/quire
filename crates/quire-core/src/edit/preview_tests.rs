//! What a dry run of Find & Replace reports, checked against what applying it stores. A reader of
//! the report has its marks and runs only, so these tests rebuild the edited block from those.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use super::replace::search_text;
use super::*;
use crate::model::{Project, normalize_inlines};
use crate::policy::{MAX_PREVIEW_BYTES, MAX_PREVIEW_CHANGES};
use crate::testkit::{SeededRng, run_seeded};
use crate::typeset::generate_typst_source;

pub(super) fn literal() -> ReplaceOptions {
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

pub(super) fn pattern() -> ReplaceOptions {
    ReplaceOptions {
        regex: true,
        ..literal()
    }
}

/// [`pattern`] for one match of the first block.
fn only(ordinal: usize) -> ReplaceOptions {
    ReplaceOptions {
        only: Some(vec![ChangeOccurrence {
            node_id: NodeId(1),
            block_index: Some(0),
            ordinal,
        }]),
        ..pattern()
    }
}

pub(super) fn paragraph(markup: &str) -> Block {
    Block::paragraph(parse_inlines_markup(markup).unwrap())
}

fn listing(markup: &str) -> Block {
    Block::Preformatted {
        content: normalize_preformatted(parse_inlines_markup(markup).unwrap()),
        language: None,
    }
}

pub(super) fn chapter(blocks: Vec<Block>) -> Work {
    Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 12: The Bindery".into(),
            blocks,
            children: Vec::new(),
        }],
        ..Work::default()
    }
}

pub(super) fn run(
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

pub(super) fn markup_of(block: &Block) -> String {
    let (Block::Paragraph { content, .. } | Block::Preformatted { content, .. }) = block else {
        panic!("one run of inlines");
    };
    format_inlines_markup(content)
}

/// Every change a report lists in its first sample.
fn listed(report: &ReplaceReport) -> impl Iterator<Item = &DiffSegment> {
    (report.samples.iter().take(1))
        .flat_map(|sample| &sample.segments)
        .filter(|segment| segment.ordinal.is_some())
}

/// Replaces every match in one block. The dry run must change nothing, and the block rebuilt from
/// its report must be the one that applying leaves.
pub(super) fn replaced(
    block: &Block,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
) -> (usize, Block) {
    let case = format!("{find:?} -> {replace:?} in {block:?}");
    let mut work = chapter(vec![block.clone()]);
    let dry = run(&mut work, find, replace, opts, true).unwrap();
    assert_eq!(work.tree[0].blocks[0], *block, "a dry run writes: {case}");
    let done = run(&mut work, find, replace, opts, false).unwrap();
    assert_eq!(
        (done.matches, done.replacements),
        (dry.matches, dry.replacements),
        "{case}"
    );
    let after = work.tree[0].blocks.remove(0);
    assert_eq!(dry.samples.len(), usize::from(dry.replacements > 0));
    assert_eq!(after != *block, dry.replacements > 0, "{case}");
    for sample in &dry.samples {
        assert_eq!(sample.count, dry.replacements);
        // A long block lists its first changes only.
        if listed(&dry).count() == sample.count {
            assert_eq!(previewed(block, sample), after, "{case}");
        }
        // The text around the changes of a long block is cut too.
        if sample.before == block.plain_text() {
            assert_eq!(sample.after, after.plain_text(), "{case}");
        }
    }
    (done.replacements, after)
}

/// `block` with the changes that `sample` lists, rebuilt from their marks and runs.
fn previewed(block: &Block, sample: &TypographyDiffSample) -> Block {
    let mut shown = block.clone();
    for (path, preformatted, run) in runs_of(&mut shown, &[]) {
        let changes: Vec<&DiffSegment> = (sample.segments.iter())
            .filter(|s| s.after.is_some() && s.marks[0].leaf.starts_with(&path))
            .collect();
        if changes.is_empty() {
            continue;
        }
        let edited = in_lists(run, &stretches(run, &path, &changes));
        *run = if preformatted {
            normalize_preformatted(edited)
        } else {
            normalize_inlines(edited)
        };
    }
    shown
}

/// The runs of inlines in `block`, each with the path its marks begin with and whether its spaces
/// and lines are kept as they are.
fn runs_of<'a>(
    block: &'a mut Block,
    path: &[usize],
) -> Vec<(Vec<usize>, bool, &'a mut Vec<Inline>)> {
    let at = |index: &[usize]| [path, index].concat();
    match block {
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            vec![(at(&[]), false, content)]
        }
        Block::Preformatted { content, .. } => vec![(at(&[]), true, content)],
        Block::List { items, .. } => (items.iter_mut().enumerate())
            .map(|(index, item)| (at(&[index]), false, item))
            .collect(),
        Block::Table { headers, rows } => (std::iter::once(headers).chain(rows).enumerate())
            .flat_map(|(row, cells)| {
                (cells.iter_mut().enumerate())
                    .map(move |(column, cell)| (at(&[row, column]), false, cell))
            })
            .collect(),
        Block::BlockQuote(children) => (children.iter_mut().enumerate())
            .flat_map(|(index, child)| runs_of(child, &at(&[index])))
            .collect(),
        Block::Image { .. } | Block::SceneBreak => Vec::new(),
    }
}

/// Text of an edited run with the leaf or list it goes in, addressed as in the run before the edit.
struct Stretch {
    path: Vec<usize>,
    text: String,
    line_break: bool,
    /// Not the first stretch of its change, so more of the same ruby is another ruby.
    again: bool,
}

/// The leaves of `run` cut at the marks of `changes`, with what each change leaves where its first
/// mark stands.
fn stretches(run: &[Inline], prefix: &[usize], changes: &[&DiffSegment]) -> Vec<Stretch> {
    let mut marks = (changes.iter())
        .flat_map(|change| {
            (change.marks.iter().enumerate())
                .map(move |(index, mark)| (mark, (index == 0).then_some(*change)))
        })
        .peekable();
    let mut out = Vec::new();
    for_each_leaf(run, &mut Vec::new(), &mut |path, text, line_break| {
        let units: Vec<u16> = text.encode_utf16().collect();
        let kept = |range: Range<usize>| Stretch {
            path: path.to_vec(),
            text: String::from_utf16(&units[range]).unwrap(),
            line_break,
            again: false,
        };
        let mut at = 0;
        while let Some((mark, change)) =
            marks.next_if(|(mark, _)| mark.leaf.strip_prefix(prefix) == Some(path))
        {
            assert!(mark.start < mark.end);
            out.push(kept(at..mark.start));
            out.extend(
                change
                    .into_iter()
                    .flat_map(|c| result_of(c, prefix, path, line_break)),
            );
            at = mark.end;
        }
        out.push(kept(at..units.len()));
    });
    assert!(marks.next().is_none(), "a mark that is in no leaf");
    out.retain(|stretch| !stretch.text.is_empty());
    out
}

fn result_of(
    change: &DiffSegment,
    prefix: &[usize],
    first_leaf: &[usize],
    over_break: bool,
) -> Vec<Stretch> {
    let after = change.after.clone().expect("a change has a result");
    if change.runs.is_empty() {
        // All of it is text of the first leaf, or plain text in the place of a line break.
        let list = &first_leaf[..first_leaf.len() - usize::from(over_break)];
        return vec![Stretch {
            path: list.to_vec(),
            text: after,
            line_break: false,
            again: false,
        }];
    }
    let text: String = change.runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(text, after);
    (change.runs.iter().enumerate())
        .map(|(index, run)| Stretch {
            path: run.path.strip_prefix(prefix).unwrap().to_vec(),
            text: run.text.clone(),
            line_break: run.line_break,
            again: index > 0,
        })
        .collect()
}

fn for_each_leaf(
    run: &[Inline],
    path: &mut Vec<usize>,
    visit: &mut dyn FnMut(&[usize], &str, bool),
) {
    for (index, inline) in run.iter().enumerate() {
        path.push(index);
        match inline {
            Inline::Text(text)
            | Inline::Superscript(text)
            | Inline::Subscript(text)
            | Inline::Ruby { base: text, .. } => visit(path, text, false),
            Inline::LineBreak => visit(path, " ", true),
            Inline::Emphasis(run) | Inline::Strong(run) | Inline::Footnote(run) => {
                for_each_leaf(run, path, visit);
            }
        }
        path.pop();
    }
}

fn inline_at<'a>(run: &'a [Inline], path: &[usize]) -> Option<&'a Inline> {
    let (&index, below) = path.split_first()?;
    match &run[index] {
        Inline::Emphasis(run) | Inline::Strong(run) | Inline::Footnote(run)
            if !below.is_empty() =>
        {
            inline_at(run, below)
        }
        inline => {
            assert!(below.is_empty(), "nothing at {path:?}");
            Some(inline)
        }
    }
}

/// `stretches` as inlines again. An emphasis or note that none of them goes in is gone.
fn in_lists(run: &[Inline], stretches: &[Stretch]) -> Vec<Inline> {
    let mut open: Vec<(&[usize], Vec<Inline>)> = vec![(&[], Vec::new())];
    let close = |open: &mut Vec<(&[usize], Vec<Inline>)>| {
        let (path, inlines) = open.pop().unwrap();
        let list = match inline_at(run, path) {
            Some(Inline::Emphasis(_)) => Inline::Emphasis(inlines),
            Some(Inline::Strong(_)) => Inline::Strong(inlines),
            Some(Inline::Footnote(_)) => Inline::Footnote(inlines),
            other => panic!("no list: {other:?}"),
        };
        open.last_mut().unwrap().1.push(list);
    };
    let mut last: Option<&[usize]> = None;
    for stretch in stretches {
        let leaf = inline_at(run, &stretch.path).filter(|inline| {
            !matches!(
                inline,
                Inline::Emphasis(_) | Inline::Strong(_) | Inline::Footnote(_)
            )
        });
        let list = &stretch.path[..stretch.path.len() - usize::from(leaf.is_some())];
        while !list.starts_with(open.last().unwrap().0) {
            close(&mut open);
        }
        for depth in open.last().unwrap().0.len()..list.len() {
            open.push((&list[..=depth], Vec::new()));
        }
        let text = stretch.text.clone();
        let next = match leaf {
            _ if stretch.line_break => Inline::LineBreak,
            Some(Inline::Superscript(_)) => Inline::Superscript(text),
            Some(Inline::Subscript(_)) => Inline::Subscript(text),
            Some(Inline::Ruby { annotation, .. }) => Inline::Ruby {
                base: text,
                annotation: annotation.clone(),
            },
            _ => Inline::Text(text),
        };
        let same_leaf = last == Some(&stretch.path);
        let inlines = &mut open.last_mut().unwrap().1;
        match (inlines.last_mut(), next) {
            (Some(Inline::Superscript(text)), Inline::Superscript(more))
            | (Some(Inline::Subscript(text)), Inline::Subscript(more))
                if same_leaf =>
            {
                text.push_str(&more);
            }
            (Some(Inline::Ruby { base, .. }), Inline::Ruby { base: more, .. })
                if same_leaf && !stretch.again =>
            {
                base.push_str(&more);
            }
            (_, next) => inlines.push(next),
        }
        last = Some(&stretch.path);
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.remove(0).1
}

/// Two words that read the same and differ in how they are said or set. What a group catches comes
/// back as it was there, whatever the text alone could tell.
#[test]
fn text_a_group_puts_back_is_the_text_it_caught() {
    const LIFE: &str = "<ruby>生<rt>せい</rt></ruby>";
    const RAW: &str = "<ruby>生<rt>なま</rt></ruby>";
    let rubies = format!("{LIFE} {RAW}");
    let emphasis = "word <i>word</i>";
    let nested = "<b>bold <i>both</i></b> plain";
    let person = |base: &str| format!("<ruby>{base}<rt>ひと</rt></ruby>");
    let (cut_first, cut_last) = (
        person("大人") + &person("人"),
        person("人") + &person("人大"),
    );
    for (markup, find, replace, want) in [
        (rubies.as_str(), "^(生) (生)$", "$2", RAW.to_string()),
        (&rubies, "^(生) (生)$", "$1", LIFE.into()),
        (&rubies, "^(生) (生)$", "$2 $1", format!("{RAW} {LIFE}")),
        (&rubies, "^(生) (生)$", "$2$1", format!("{RAW}{LIFE}")),
        (&rubies, "^(生) (生)$", "$1 $1", format!("{LIFE} {LIFE}")),
        (&rubies, "^(生) (生)$", "$2$2", format!("{RAW}{RAW}")),
        (&rubies, "^(生) (生)$", "[$2]", format!("[{RAW}]")),
        (&rubies, "生$", "$0$0", format!("{LIFE} {RAW}{RAW}")),
        (&rubies, "^(生) (生)$", "$1 $2", rubies.clone()),
        (emphasis, "(word) (word)", "$2", "<i>word</i>".into()),
        (emphasis, "(word) (word)", "$1", "word".into()),
        (
            emphasis,
            "(word) (word)",
            "$2 $1",
            "<i>word</i> word".into(),
        ),
        (emphasis, "(word) (word)", "$1 $1", "word word".into()),
        (
            emphasis,
            "(word) (word)",
            "$2 $2",
            "<i>word word</i>".into(),
        ),
        (emphasis, "(word) (word)", "$1 $2", emphasis.into()),
        (
            emphasis,
            "(?P<first>word) (?P<second>word)",
            "${second}, $first",
            "<i>word</i>, word".into(),
        ),
        (
            nested,
            r"(\w+) (\w+) (\w+)",
            "$3 $2 $1",
            "plain <b><i>both</i> bold</b>".into(),
        ),
        (
            "H<sub>2</sub>O",
            "(H)(2)(O)",
            "$3$2$1",
            "O<sub>2</sub>H".into(),
        ),
        (
            "x<sup>12</sup>",
            r"(\d)(\d)",
            "$2$1",
            "x<sup>21</sup>".into(),
        ),
        // Typed text takes the reading of a ruby only where it replaces nothing but its base.
        (
            &rubies,
            "^生",
            "正",
            format!("<ruby>正<rt>せい</rt></ruby> {RAW}"),
        ),
        (&rubies, "^生 ", "正", format!("正{RAW}")),
        (&rubies, "生 生", "生, 生", format!("{LIFE}, {RAW}")),
        // Half a ruby still has the reading of the whole.
        (
            "<ruby>漢字<rt>かんじ</rt></ruby>",
            "(漢)(字)",
            "$1",
            "<ruby>漢<rt>かんじ</rt></ruby>".into(),
        ),
        // The same letter under the same reading, and yet each comes out of the other ruby.
        (
            &cut_first,
            "(人)(人)",
            "$2$1",
            ["大", "人", "人"].map(person).concat(),
        ),
        (
            &cut_last,
            "(人)(人)",
            "$2$1",
            ["人", "人", "大"].map(person).concat(),
        ),
    ] {
        let (changes, after) = replaced(&paragraph(markup), find, replace, &pattern());
        assert_eq!(markup_of(&after), want, "{find} -> {replace} in {markup}");
        assert_eq!(changes, usize::from(want != markup), "{find} -> {replace}");
    }
}

/// A reading that the preview shows is the one the book prints.
#[test]
fn a_reading_a_group_puts_back_is_the_one_in_print() {
    let block = paragraph("<ruby>生<rt>せい</rt></ruby> <ruby>生<rt>なま</rt></ruby>");
    let typst = |block: &Block| {
        let work = chapter(vec![block.clone()]);
        let book = &Project::from_work(work.clone()).volumes[0];
        let nodes = work.reading_order_nodes();
        generate_typst_source(&work, book, &nodes, &HashMap::new(), &BTreeMap::new())
    };
    let (life, raw) = (
        r##"#quire-ruby[#"生";][#"せい";]"##,
        r##"#quire-ruby[#"生";][#"なま";]"##,
    );
    for (replace, want) in [
        ("$2", raw.to_string()),
        ("$2 $1", format!("{raw} {life}")),
        ("$1", life.to_string()),
    ] {
        let mut work = chapter(vec![block.clone()]);
        let dry = run(&mut work, "^(生) (生)$", replace, &pattern(), true).unwrap();
        run(&mut work, "^(生) (生)$", replace, &pattern(), false).unwrap();
        for shown in [
            previewed(&block, &dry.samples[0]),
            work.tree[0].blocks[0].clone(),
        ] {
            let source = typst(&shown);
            assert!(source.contains(&want), "{replace}: {source}");
            let readings = source.matches(r##"#quire-ruby[#"生";]"##).count();
            assert_eq!(readings, want.matches("#quire-ruby").count(), "{replace}");
        }
    }
}

/// A group that catches a line break puts a line break back, whatever changes on either side of it.
#[test]
fn a_line_break_a_group_puts_back_stays_one() {
    for (markup, find, replace, want) in [
        ("one<br/>two", r"(\w+)(\s)(\w+)", "x${2}y", "x<br/>y"),
        ("one<br/>two", r"\w+(\s)\w+", "$1", "<br/>"),
        ("one<br/>two", r"(\w+)(\s)(\w+)", "$3$2$1", "two<br/>one"),
        (
            "one<br/>two",
            r"(\w+)(\s)(\w+)",
            "[$1]$2[$3]",
            "[one]<br/>[two]",
        ),
        (
            "one<br/>two",
            r"(\w+)(\s)(\w+)",
            "$1$2$2$3",
            "one<br/><br/>two",
        ),
        (
            "<i>one</i><br/><b>two</b>",
            r"(\w+)(\s)(\w+)",
            "$1,$2$3.",
            "<i>one</i>,<br/><b>two</b>.",
        ),
        // Typed between the words it stood between, a space leaves the break where it is.
        ("one<br/>two", r"(\w+)\s(\w+)", "$1, $2", "one,<br/>two"),
        ("one<br/>two", r"(\w+)\s(\w+)", "$2 $1", "two one"),
        ("one<br/>two", r"\s", "-", "one-two"),
    ] {
        let (changes, after) = replaced(&paragraph(markup), find, replace, &pattern());
        assert_eq!(markup_of(&after), want, "{find} -> {replace} in {markup}");
        assert_eq!(changes, 1, "{find} -> {replace}");
    }
}

/// A preformatted block keeps no blank line at either end, no tab and no newline inside its text.
/// The preview shows it without them too.
#[test]
fn a_changed_listing_is_shown_with_the_lines_it_is_stored_in() {
    for (markup, find, replace, want) in [
        ("head<br/>body", "head", "", "body"),
        ("head<br/>body", "body", "", "head"),
        ("head<br/><br/>body", "head", "", "body"),
        ("head<br/>  mid<br/>body", "head", "", "  mid<br/>body"),
        ("head<br/>body", "head", "  ", "body"),
        ("head<br/>body<br/>tail", "body", "", "head<br/><br/>tail"),
        (
            "head<br/>body",
            "body",
            "\n\nbody\n",
            "head<br/><br/><br/>body",
        ),
        ("head<br/>body", "head", "\ntop", "top<br/>body"),
        ("a;b", ";", "\r\n", "a<br/>b"),
        ("a;b", ";", "\r", "a<br/>b"),
        // A tab fills to the next eighth column of its line.
        ("a=1", "=", "\t", "a       1"),
        ("漢字=1", "=", "\t", "漢字      1"),
        ("a=b=c", "=", "\t", "a       b       c"),
        ("abcdefg=b<br/>c=d", "=", "\t", "abcdefg b<br/>c       d"),
        ("a=1", "=", "\n\t", "a<br/>        1"),
        ("<i>a</i>=<b>1</b>", "=", "\t|", "<i>a</i>       |<b>1</b>"),
    ] {
        let block = listing(markup);
        for opts in [literal(), pattern()] {
            let (changes, after) = replaced(&block, find, replace, &opts);
            assert_eq!(
                markup_of(&after),
                want,
                "{find:?} -> {replace:?} in {markup}"
            );
            assert!(changes > 0, "{find:?} -> {replace:?} in {markup}");
        }
    }
    // Lines that the block would drop again change nothing.
    for (find, replace) in [("head", "\nhead"), ("body", "body \n \n"), ("head", "head")] {
        for opts in [literal(), pattern()] {
            let (changes, _) = replaced(&listing("head<br/>body "), find, replace, &opts);
            assert_eq!(changes, 0, "{find:?} -> {replace:?}");
        }
    }
    // Nothing is left of a listing that loses all its text.
    let (changes, after) = replaced(&listing("head<br/>body"), "head|body", "", &pattern());
    assert_eq!((changes, markup_of(&after).as_str()), (2, ""));
}

/// A match can come back exactly as it was. It is found and numbered all the same, and it is no
/// change: neither the dry run nor the edit counts it.
#[test]
fn a_match_that_stays_as_it_is_counts_as_found_and_not_as_changed() {
    let formatted = "He said \"<i>never</i>\"<br/><ruby>漢字<rt>かんじ</rt></ruby>.<fn>Gilt.</fn>";
    for (markup, find, replace, opts, matches) in [
        (formatted, "(.+)", "$0", pattern(), 2),
        (formatted, "(.+)", "$1", pattern(), 2),
        (formatted, r"(\S)(\S)", "$1$2", pattern(), 9),
        (formatted, r"\s", " ", pattern(), 3),
        (formatted, "never", "never", literal(), 1),
        ("one two", " +", " ", pattern(), 1),
        ("one two", " ", " ", literal(), 1),
        // A superscript has no reading, so its digits look the same out of the next one.
        ("<sup>21</sup><sup>12</sup>", "(1)(1)", "$2$1", pattern(), 1),
        // One match loses the letter that the next one doubles.
        ("aaa", "(a)a|(a)", "$1$2$2", pattern(), 2),
    ] {
        let block = paragraph(markup);
        assert_eq!(replaced(&block, find, replace, &opts), (0, block.clone()));
        let dry = run(&mut chapter(vec![block]), find, replace, &opts, true).unwrap();
        assert_eq!(dry.matches, matches, "{find} -> {replace} in {markup}");
        assert!(dry.affected_nodes.is_empty() && dry.by_node.is_empty());
        assert_eq!(dry.samples_total, 0);
    }

    // Real changes keep the numbers they have among all matches.
    let block = paragraph("one  two three   four");
    let dry = run(
        &mut chapter(vec![block.clone()]),
        r"\s+",
        " ",
        &pattern(),
        true,
    )
    .unwrap();
    assert_eq!((dry.matches, dry.replacements), (3, 2));
    let ordinals: Vec<_> = listed(&dry).filter_map(|segment| segment.ordinal).collect();
    assert_eq!(ordinals, [0, 2]);
    for (ordinal, changes, want) in [
        (0, 1, "one two three   four"),
        (1, 0, "one  two three   four"),
        (2, 1, "one  two three four"),
    ] {
        let (count, after) = replaced(&block, r"\s+", " ", &only(ordinal));
        assert_eq!((count, markup_of(&after).as_str()), (changes, want));
    }
}

/// An import can put a whole chapter in one superscript or under one reading. Each match there is
/// compared by its own text: reading all of it again for every match would take minutes.
#[test]
fn dense_matches_in_one_long_leaf_are_compared_one_by_one() {
    let long = "ab".repeat(100_000);
    let ruby = |base: String| Inline::Ruby {
        base,
        annotation: "long".into(),
    };
    for leaf in [Inline::Superscript(long.clone()), ruby(long.clone())] {
        let block = Block::paragraph(vec![leaf]);
        assert_eq!(
            replaced(&block, "(.)", "$1", &pattern()),
            (0, block.clone())
        );
    }
    let block = Block::paragraph(vec![ruby(long.clone())]);
    let (changes, after) = replaced(&block, "(.)", "$1", &only(7));
    assert_eq!((changes, after), (0, block.clone()));
    let mut edited = long;
    edited.replace_range(7..8, "[b]");
    let (changes, after) = replaced(&block, "(.)", "[$1]", &only(7));
    assert_eq!((changes, after), (1, Block::paragraph(vec![ruby(edited)])));
}

/// A search has nothing to put in the place of its matches. It lists every one where a dry run lists
/// the changes, with the same numbers.
#[test]
fn a_search_lists_every_match_and_no_change() {
    let work = chapter(vec![
        paragraph("one <i>two</i> three"),
        paragraph("no match"),
        listing("two<br/>2"),
    ]);
    let found = |find: &str, opts: &ReplaceOptions| {
        search_text(&work, &BTreeMap::new(), None, find, opts).unwrap()
    };
    let report = found(r"\btwo|\d", &pattern());
    assert_eq!((report.matches, report.replacements), (3, 0));
    assert_eq!((report.samples_total, report.affected_nodes.len()), (2, 1));
    assert_eq!(report.by_node[0].count, 3);
    let hits: Vec<_> = (report.samples.iter())
        .flat_map(|sample| (sample.segments.iter()).map(move |s| (sample.block_index, s)))
        .filter_map(|(block, s)| Some((block, s.ordinal?, s.text.as_str(), s.plain_start)))
        .collect();
    assert_eq!(
        hits,
        [
            (Some(0), 0, "two", Some(4)),
            (Some(2), 0, "two", Some(0)),
            (Some(2), 1, "2", Some(4)),
        ]
    );
    for sample in &report.samples {
        assert_eq!(sample.before, sample.after);
        assert!(
            sample
                .segments
                .iter()
                .all(|s| s.after.is_none() && s.runs.is_empty())
        );
    }
    let titled = ReplaceOptions {
        include_titles: true,
        ..literal()
    };
    // A title may be a match from end to end, though no edit may take all of it away.
    let title = &work.tree[0].title;
    let report = found(title, &titled);
    assert_eq!((report.matches, report.samples[0].block_index), (1, None));
    let segments = &report.samples[0].segments;
    assert_eq!((segments.len(), &segments[0].text), (1, title));
}

/// A pattern as short as `.` can match every character of a manuscript. The report stays small
/// enough to hand over, its counts stay exact, its pages reach every block, and the edit makes every
/// change.
#[test]
fn a_dense_match_lists_a_bounded_part_and_counts_and_changes_all_of_it() {
    let prose = |sentences: usize| {
        let text = "Sewn on <i>five</i> cords, then \"glued\". ".repeat(sentences);
        paragraph(text.trim_end())
    };
    // The first block alone has more letters than a report lists.
    let mut blocks = vec![prose(1_000)];
    blocks.extend(vec![prose(200); 23]);
    for (find, replace) in [
        (".", "x"),
        (r"(\w)", "$1$1"),
        // A few changes that each repeat a whole block.
        (".+", "[$0]"),
        (".+", &"$0".repeat(12)),
    ] {
        let engine = regex::Regex::new(find).unwrap();
        let matches: Vec<usize> = (blocks.iter())
            .map(|block| engine.find_iter(&block.plain_text()).count())
            .collect();
        let total: usize = matches.iter().sum();
        let mut work = chapter(blocks.clone());
        let mut opts = pattern();
        let mut cut = Vec::new();
        while opts.samples.offset < blocks.len() {
            let report = run(&mut work, find, replace, &opts, true).unwrap();
            assert_eq!((report.matches, report.replacements), (total, total));
            assert_eq!(report.by_node[0].count, total);
            assert_eq!(report.samples_total, blocks.len());
            let bytes = serde_json::to_string(&report).unwrap().len();
            assert!(bytes < MAX_PREVIEW_BYTES, "{find}: {bytes} bytes");
            let mut listed = 0;
            for (index, sample) in (opts.samples.offset..).zip(&report.samples) {
                assert_eq!(sample.block_index, Some(index));
                assert_eq!(sample.count, matches[index]);
                let ordinals: Vec<_> = sample.segments.iter().filter_map(|s| s.ordinal).collect();
                assert!(ordinals.iter().copied().eq(0..ordinals.len()), "{find}");
                if ordinals.len() < sample.count {
                    cut.push(index);
                    assert_eq!(report.samples.len(), 1, "a cut block is alone on its page");
                }
                listed += ordinals.len();
            }
            assert!((1..=MAX_PREVIEW_CHANGES).contains(&listed), "{find}");
            opts.samples.offset += report.samples.len();
        }
        let dense = matches[0] > MAX_PREVIEW_CHANGES;
        assert_eq!(cut, if dense { vec![0] } else { vec![] }, "{find}");

        let applied = run(&mut work, find, replace, &pattern(), false).unwrap();
        assert_eq!(applied.replacements, total);
        assert!(serde_json::to_string(&applied).unwrap().len() < MAX_PREVIEW_BYTES);
        for (before, after) in blocks.iter().zip(&work.tree[0].blocks) {
            let want = engine
                .replace_all(&before.plain_text(), replace)
                .into_owned();
            assert_eq!(after.plain_text(), want);
        }
    }
}

/// An import can put more text in one block than a report holds. A change that takes all of it in
/// is counted and made, and its sample lists nothing.
#[test]
fn a_change_larger_than_a_report_is_counted_and_not_listed() {
    let long = "a".repeat(MAX_PREVIEW_BYTES / 3);
    let blocks = ["ab", &long, "ab"].map(|text| Block::paragraph(vec![Inline::Text(text.into())]));
    let mut work = chapter(blocks.into());
    let mut opts = pattern();
    for (block, changes) in [(0, 1), (1, 0), (2, 1)] {
        opts.samples.offset = block;
        let report = run(&mut work, "(.+).", "$1", &opts, true).unwrap();
        assert_eq!((report.replacements, report.samples_total), (3, 3));
        let [sample] = report.samples.as_slice() else {
            panic!("the long block is alone on its page");
        };
        assert_eq!((sample.block_index, sample.count), (Some(block), 1));
        assert_eq!(listed(&report).count(), changes);
    }
    run(&mut work, "(.+).", "$1", &pattern(), false).unwrap();
    let left = (work.tree[0].blocks.iter()).map(|block| block.plain_text().len());
    assert!(left.eq([1, long.len() - 1, 1]));
}

const WORDS: &[&str] = &[
    "Sewn", " ", "  ", "in ", "12", ". ", ", ", "\"", "é", "漢字", "𝒜b", "-", "(", ")", "a a",
];

fn random_run(rng: &mut SeededRng, depth: usize) -> Vec<Inline> {
    let mut out = Vec::new();
    for _ in 0..1 + rng.range(5) {
        let text = |rng: &mut SeededRng| -> String {
            (0..1 + rng.range(3)).map(|_| *rng.choose(WORDS)).collect()
        };
        out.push(match rng.range(if depth == 0 { 7 } else { 10 }) {
            0..=2 => Inline::Text(text(rng)),
            3 => Inline::LineBreak,
            4 => Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            },
            5 => Inline::Superscript(text(rng)),
            6 => Inline::Subscript(text(rng)),
            7 => Inline::Emphasis(random_run(rng, depth - 1)),
            8 => Inline::Strong(random_run(rng, depth - 1)),
            _ => Inline::Footnote(random_run(rng, depth - 1)),
        });
    }
    normalize_inlines(out)
}

fn random_block(rng: &mut SeededRng, quotes: usize) -> Block {
    let runs = |rng: &mut SeededRng| -> Vec<Vec<Inline>> {
        (0..1 + rng.range(3)).map(|_| random_run(rng, 1)).collect()
    };
    match rng.range(if quotes == 0 { 9 } else { 10 }) {
        0..=2 => Block::paragraph(random_run(rng, 2)),
        3 => Block::heading(2, random_run(rng, 1)),
        4 => Block::List {
            ordered: rng.bool_pct(50),
            items: runs(rng),
            start: None,
            list_style: None,
        },
        5 => Block::Table {
            headers: runs(rng),
            rows: vec![runs(rng), runs(rng)],
        },
        6..=8 => Block::Preformatted {
            content: normalize_preformatted(random_run(rng, 2)),
            language: None,
        },
        _ => Block::BlockQuote(
            (0..1 + rng.range(3))
                .map(|_| random_block(rng, quotes - 1))
                .collect(),
        ),
    }
}

/// How one character looks in print: inside emphasis, inside strong, and in which kind of leaf.
type Look = (char, bool, bool, Inline);

fn looks(run: &[Inline], emphasis: bool, strong: bool, out: &mut Vec<Look>) {
    for inline in run {
        let (text, leaf) = match inline {
            Inline::Text(text) => (text.as_str(), Inline::Text(String::new())),
            Inline::Superscript(text) => (text.as_str(), Inline::Superscript(String::new())),
            Inline::Subscript(text) => (text.as_str(), Inline::Subscript(String::new())),
            Inline::Ruby { base, annotation } => {
                let (base_of, annotation) = (String::new(), annotation.clone());
                (
                    base.as_str(),
                    Inline::Ruby {
                        base: base_of,
                        annotation,
                    },
                )
            }
            Inline::LineBreak => (" ", Inline::LineBreak),
            Inline::Emphasis(run) => {
                looks(run, true, strong, out);
                continue;
            }
            Inline::Strong(run) => {
                looks(run, emphasis, true, out);
                continue;
            }
            Inline::Footnote(_) => panic!("a run without notes"),
        };
        out.extend(text.chars().map(|ch| (ch, emphasis, strong, leaf.clone())));
    }
}

fn holds_note(run: &[Inline]) -> bool {
    run.iter().any(|inline| match inline {
        Inline::Footnote(_) => true,
        Inline::Emphasis(run) | Inline::Strong(run) => holds_note(run),
        _ => false,
    })
}

/// A replacement as the engine reads it, and as what it types and puts back.
const TEMPLATES: &[(&str, &[Result<&str, usize>])] = &[
    ("", &[]),
    ("$0", &[Err(0)]),
    ("$1", &[Err(1)]),
    ("$2 $1", &[Err(2), Ok(" "), Err(1)]),
    ("[$0]", &[Ok("["), Err(0), Ok("]")]),
    ("$$", &[Ok("$")]),
    ("x", &[Ok("x")]),
    (" ", &[Ok(" ")]),
    ("$1$1", &[Err(1), Err(1)]),
    ("$1 $2", &[Err(1), Ok(" "), Err(2)]),
    ("${2}é$2", &[Err(2), Ok("é"), Err(2)]),
];

/// The engine's own answer for a run without notes. A character that a group puts back must look as
/// it did where the group caught it. One that is typed may take any look around it.
fn check_against_engine(find: &str, template: usize, before: &[Inline], after: &[Inline]) {
    let engine = regex::Regex::new(find).unwrap();
    let mut source = Vec::new();
    looks(before, false, false, &mut source);
    let text: String = source.iter().map(|look| look.0).collect();
    let at = |byte: usize| text[..byte].chars().count();
    let mut want: Vec<Result<Look, char>> = Vec::new();
    let mut done = 0;
    for found in engine.captures_iter(&text) {
        let whole = found.get(0).unwrap();
        if whole.is_empty() {
            continue;
        }
        want.extend(source[at(done)..at(whole.start())].iter().cloned().map(Ok));
        done = whole.end();
        for part in TEMPLATES[template].1 {
            match part {
                Ok(typed) => want.extend(typed.chars().map(Err)),
                Err(group) => {
                    let caught = found.get(*group).map_or(0..0, |group| group.range());
                    let chars = at(caught.start)..at(caught.end);
                    want.extend(source[chars].iter().cloned().map(Ok));
                }
            }
        }
    }
    want.extend(source[at(done)..].iter().cloned().map(Ok));
    let mut found = Vec::new();
    looks(after, false, false, &mut found);
    let case = format!(
        "{find} -> {} in {before:?} left {after:?}",
        TEMPLATES[template].0
    );
    assert_eq!(found.len(), want.len(), "{case}");
    for (found, want) in found.into_iter().zip(want) {
        match want {
            Ok(look) => assert_eq!(found, look, "{case}"),
            Err(typed) => assert_eq!(found.0, typed, "{case}"),
        }
    }
}

/// Whatever the block and its formatting: the report rebuilds exactly the block that applying
/// leaves, all at once or one match at a time, a match that changes nothing is not listed, and
/// without notes the result is what the regular expression engine makes of the text.
#[test]
fn a_dry_run_an_apply_and_the_engine_agree_on_any_formatted_block() {
    const FINDS: &[&str] = &[
        r"\s+",
        r"\s",
        r"(\w+) (\w+)",
        r"(\w+)(\s)(\w+)",
        ".+",
        r"[^\w\s]+",
        "\"([^\"]*)\"",
        r"(\d)(\d)?",
        r"\w",
        "(a) a|é",
        r"^(\W*)(\w+)",
        r"(\w+)(\W*)$",
        "(漢)(字)?",
    ];
    run_seeded("pattern_replace", 800, |_, rng| {
        let block = random_block(rng, 1);
        let find = *rng.choose(FINDS);
        let template = rng.range(TEMPLATES.len());
        let replace = TEMPLATES[template].0;
        let case = format!("{find} -> {replace} in {block:?}");

        let (changes, mut after) = replaced(&block, find, replace, &pattern());
        let mut before = block.clone();
        for ((_, preformatted, before), (.., after)) in
            (runs_of(&mut before, &[]).into_iter()).zip(runs_of(&mut after, &[]))
        {
            let stored = if preformatted {
                normalize_preformatted(after.clone())
            } else {
                normalize_inlines(after.clone())
            };
            assert_eq!(*after, stored, "{case}");
            if !preformatted && !holds_note(before) {
                check_against_engine(find, template, before, after);
            }
        }

        let work = chapter(vec![block.clone()]);
        let dry = run(&mut work.clone(), find, replace, &pattern(), true).unwrap();
        let ordinals: Vec<usize> = listed(&dry).filter_map(|s| s.ordinal).collect();
        assert!(ordinals.is_sorted() && ordinals.len() == changes, "{case}");
        let found = search_text(&work, &BTreeMap::new(), None, find, &pattern()).unwrap();
        assert_eq!((found.matches, found.replacements), (dry.matches, 0));
        let numbers = listed(&found).filter_map(|s| s.ordinal);
        assert!(numbers.eq(0..dry.matches), "{case}");
        for ordinal in 0..dry.matches {
            let (alone, _) = replaced(&block, find, replace, &only(ordinal));
            // Changes that undo each other are none together and one each alone.
            if changes > 0 || alone == 0 {
                assert!(alone == usize::from(ordinals.contains(&ordinal)), "{case}");
            }
        }
    });
}

/// The lines and tabs that a replacement brings into a listing, in any formatting.
#[test]
fn a_dry_run_and_an_apply_agree_on_the_lines_of_any_listing() {
    const FINDS: &[&str] = &[
        r"\w+",
        r"\s+",
        r"^\S+",
        r"\S+$",
        "[,.]",
        "(漢)(字)",
        ".+",
        r"\d",
    ];
    const REPLACES: &[&str] = &[
        "", " ", "\t", "\n", "\r\n", "\n\n", "\t$0", "$0\t", "$0\n", "\n$0", "a\tb\nc", "$1\t$2",
    ];
    run_seeded("listing_replace", 600, |_, rng| {
        let block = Block::Preformatted {
            content: normalize_preformatted(random_run(rng, 2)),
            language: None,
        };
        let find = *rng.choose(FINDS);
        let replace = *rng.choose(REPLACES);
        let (_, after) = replaced(&block, find, replace, &pattern());
        let Block::Preformatted { content, .. } = &after else {
            panic!("a listing");
        };
        let case = format!("{find:?} -> {replace:?} in {block:?}");
        assert_eq!(*content, normalize_preformatted(content.clone()), "{case}");
        let work = chapter(vec![block.clone()]);
        let dry = run(&mut work.clone(), find, replace, &pattern(), true).unwrap();
        for ordinal in 0..dry.matches {
            replaced(&block, find, replace, &only(ordinal));
        }
    });
}
