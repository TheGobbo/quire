//! Finding where a long chapter could split (`DA-09`).
//!
//! A read-only scan: each rule names blocks that could open a chapter, and the split validator
//! that `SplitAt` runs decides whether each one can. A candidate reported available therefore
//! always splits, alone or together with every other available candidate.

use std::collections::HashSet;

use crate::error::RangeViolation;
use crate::importer::postprocess::{collapse_inline_ws, is_collapsible_ws, is_invisible_junk};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::importer::outline::split_heading_title_and_footnotes;
use crate::model::work::{
    chapter_label_words, is_cjk_numeral, is_roman_numeral, is_word_numeral, normalize_chapter_char,
};
use crate::model::{Block, Inline, LiteraryNode, NodeId, TextAlign, Work, count_inline_words};
use crate::pattern;
use crate::policy::{
    DEFAULT_SPLIT_MAX_CHARS, MAX_IMPORT_NODES, MAX_SPLIT_CANDIDATES, MAX_SPLIT_PATTERN_CHARS,
    MAX_TITLE_CHARS,
};
use crate::structure::split::{
    PointError, PointShape, SplitChapterUnavailableReason, SplitError, block_word_prefix,
    validate_point,
};

/// Which blocks could open a chapter.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ChapterBreakRule {
    /// Headings at these levels (every level when empty).
    Headings {
        #[serde(default)]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        levels: Vec<u8>,
    },
    /// A chapter label (`Chapter 3`, `Capítulo IV`, `第三章`) or a standalone `Prologue`,
    /// `Epilogue`, or `Interlude`.
    ChapterLabel,
    /// A numeral alone (`7`, `VII.`, `七`) or numbering a title (`1. Name`, `II: Name`, `一、序`).
    Numeral,
    /// Text starting with `prefix`.
    StartsWith {
        prefix: String,
        #[serde(default)]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        case_sensitive: bool,
    },
    /// A formatting signal.
    Format { signal: FormatBreakSignal },
    /// Text matching a regular expression.
    Regex {
        pattern: String,
        #[serde(default)]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        case_sensitive: bool,
    },
}

/// The formatting that marks a chapter opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FormatBreakSignal {
    /// A short centered paragraph.
    Centered,
    /// A short paragraph set entirely in bold.
    Bold,
    /// A scene break, which opens an untitled chapter.
    SceneBreaks,
}

/// What a chapter break rule looks for: the rule itself, or a format rule's signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ChapterBreakMatch {
    Headings,
    ChapterLabel,
    Numeral,
    StartsWith,
    Centered,
    Bold,
    SceneBreaks,
    Regex,
}

/// The matches that read a block's text, so `max_chars` and `include_headings` apply to them.
/// A headings rule takes every heading at its levels, and a scene break has no text.
pub(crate) const TEXT_MATCHES: [ChapterBreakMatch; 6] = [
    ChapterBreakMatch::ChapterLabel,
    ChapterBreakMatch::Numeral,
    ChapterBreakMatch::StartsWith,
    ChapterBreakMatch::Centered,
    ChapterBreakMatch::Bold,
    ChapterBreakMatch::Regex,
];

/// Arguments of `find_chapter_breaks`.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FindChapterBreaksArgs {
    /// Chapters to scan; a part or other group scans its chapters. Omitted scans the whole book.
    pub scope_node_ids: Option<Vec<NodeId>>,
    pub rule: ChapterBreakRule,
    /// Longest block text, in characters, that text and format rules read (default 120, at
    /// most 500). Headings rules read every heading.
    pub max_chars: Option<usize>,
    /// Whether text and format rules also read headings (default true).
    pub include_headings: Option<bool>,
}

/// The kind of block a candidate splits at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SplitBlockKind {
    Heading,
    Paragraph,
    SceneBreak,
}

/// One block that could open a chapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterBreakCandidate {
    pub node_id: NodeId,
    pub block_index: usize,
    pub block_kind: SplitBlockKind,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub heading_level: Option<u8>,
    pub centered: bool,
    pub bold: bool,
    /// The title the split gives the chapter; empty for a scene break.
    pub title: String,
    /// The block opens its chapter, so the split renames that chapter instead of adding one.
    pub retitles_opening: bool,
    /// Words of the chapter this candidate would open, up to the next available candidate.
    pub resulting_words: usize,
    /// The start of the text that would follow the title.
    pub preview_snippet: String,
    /// Why the block cannot split, judged with every available candidate in its chapter.
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub unavailable: Option<SplitChapterUnavailableReason>,
}

/// How many candidates one chapter holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterBreakNodeCount {
    pub node_id: NodeId,
    pub candidates: usize,
}

/// Result of `find_chapter_breaks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterBreakReport {
    /// Pass it to `split_at` as `expected_state_version`.
    pub state_version: u64,
    /// Every candidate found, listed or not.
    pub total_candidates: usize,
    /// More candidates were found than the report lists.
    pub truncated: bool,
    /// Chapters with at least one candidate, in reading order.
    pub by_node: Vec<ChapterBreakNodeCount>,
    /// Candidates in reading order, at most 5,000.
    pub candidates: Vec<ChapterBreakCandidate>,
}

/// Characters of following text a candidate previews.
const SNIPPET_CHARS: usize = 80;

/// Section words that open a chapter by themselves, in the languages `CHAPTER_WORDS` covers
/// with a Latin script (EN, PT, ES, FR, DE).
const STANDALONE_SECTION_WORDS: &[&str] = &[
    "prologue",
    "epilogue",
    "interlude",
    "prólogo",
    "epílogo",
    "interlúdio",
    "interludio",
    "épilogue",
    "prolog",
    "epilog",
    "zwischenspiel",
];

/// Abbreviated chapter words that precede a numeral.
const CHAPTER_ABBREVIATIONS: &[&str] = &["chap.", "ch.", "cap."];

/// CJK counters that close `第…` chapter labels.
const CJK_CHAPTER_COUNTERS: &[char] = &['章', '話', '话', '回', '節', '节'];

/// Characters that end a label's numeral and may separate it from a subtitle.
fn is_label_delimiter(c: char) -> bool {
    matches!(
        c,
        ':' | '.' | '-' | '\u{2013}' | '\u{2014}' | ')' | '|' | '/' | ',' | '\u{FF1A}' | '\u{3002}'
    )
}

enum Matcher {
    Headings(Vec<u8>),
    ChapterLabel,
    Numeral,
    StartsWith {
        prefix: String,
        case_sensitive: bool,
    },
    Centered,
    Bold,
    SceneBreaks,
    Regex(Regex),
}

impl Matcher {
    fn new(rule: &ChapterBreakRule) -> Result<Self, SplitError> {
        Ok(match rule {
            ChapterBreakRule::Headings { levels } => {
                if let Some(&bad) = levels.iter().find(|l| !(1..=6).contains(*l)) {
                    return Err(SplitError::out_of_range("levels", 1, 6, usize::from(bad)));
                }
                Self::Headings(levels.clone())
            }
            ChapterBreakRule::ChapterLabel => Self::ChapterLabel,
            ChapterBreakRule::Numeral => Self::Numeral,
            ChapterBreakRule::StartsWith {
                prefix,
                case_sensitive,
            } => {
                // Titles collapse their spaces and drop leading ones; a trailing space stays, so
                // `Part ` finds `Part I` and not `Partner`.
                let prefix = collapse_inline_ws(prefix.trim_start());
                check_pattern_len("prefix", &prefix, prefix.trim().is_empty())?;
                Self::StartsWith {
                    prefix,
                    case_sensitive: *case_sensitive,
                }
            }
            ChapterBreakRule::Format { signal } => match signal {
                FormatBreakSignal::Centered => Self::Centered,
                FormatBreakSignal::Bold => Self::Bold,
                FormatBreakSignal::SceneBreaks => Self::SceneBreaks,
            },
            ChapterBreakRule::Regex {
                pattern,
                case_sensitive,
            } => {
                check_pattern_len("pattern", pattern, pattern.is_empty())?;
                let regex = pattern::compile(pattern, *case_sensitive);
                Self::Regex(regex.map_err(SplitError::Pattern)?)
            }
        })
    }

    fn kind(&self) -> ChapterBreakMatch {
        match self {
            Self::Headings(_) => ChapterBreakMatch::Headings,
            Self::ChapterLabel => ChapterBreakMatch::ChapterLabel,
            Self::Numeral => ChapterBreakMatch::Numeral,
            Self::StartsWith { .. } => ChapterBreakMatch::StartsWith,
            Self::Centered => ChapterBreakMatch::Centered,
            Self::Bold => ChapterBreakMatch::Bold,
            Self::SceneBreaks => ChapterBreakMatch::SceneBreaks,
            Self::Regex(_) => ChapterBreakMatch::Regex,
        }
    }

    /// Whether the rule reads the block's text, so short-text limits apply.
    fn reads_text(&self) -> bool {
        TEXT_MATCHES.contains(&self.kind())
    }

    fn matches_title(&self, title: &str) -> bool {
        match self {
            Self::Headings(_) | Self::SceneBreaks => true,
            Self::ChapterLabel => is_chapter_label(title),
            Self::Numeral => is_numeral_heading(title),
            Self::StartsWith {
                prefix,
                case_sensitive: true,
            } => title.starts_with(prefix.as_str()),
            Self::StartsWith { prefix, .. } => strip_prefix_ignore_case(title, prefix).is_some(),
            Self::Centered | Self::Bold => !title.is_empty(),
            Self::Regex(regex) => regex.is_match(title),
        }
    }
}

/// A blank prefix or pattern counts as zero characters.
fn check_pattern_len(what: &str, text: &str, blank: bool) -> Result<(), SplitError> {
    let chars = if blank { 0 } else { text.chars().count() };
    if !(1..=MAX_SPLIT_PATTERN_CHARS).contains(&chars) {
        return Err(SplitError::out_of_range(
            what,
            1,
            MAX_SPLIT_PATTERN_CHARS,
            chars,
        ));
    }
    Ok(())
}

/// One block a rule matched, before availability is known.
struct Matched {
    block_index: usize,
    block_kind: SplitBlockKind,
    heading_level: Option<u8>,
    centered: bool,
    bold: bool,
    title: String,
}

struct Scan {
    matcher: Matcher,
    max_chars: usize,
    include_headings: bool,
}

impl Scan {
    fn matched(&self, node: &LiteraryNode, block_index: usize) -> Option<Matched> {
        let block = &node.blocks[block_index];
        let (block_kind, heading_level, content) = match block {
            Block::Heading { level, content, .. } => {
                (SplitBlockKind::Heading, Some(*level), Some(content))
            }
            Block::Paragraph { content, .. } => (SplitBlockKind::Paragraph, None, Some(content)),
            Block::SceneBreak => (SplitBlockKind::SceneBreak, None, None),
            _ => return None,
        };
        let wanted = match (&self.matcher, block_kind) {
            (Matcher::Headings(levels), SplitBlockKind::Heading) => {
                levels.is_empty() || heading_level.is_some_and(|l| levels.contains(&l))
            }
            (Matcher::Headings(_), _) => false,
            (Matcher::SceneBreaks, kind) => kind == SplitBlockKind::SceneBreak,
            (_, SplitBlockKind::SceneBreak) => false,
            (_, SplitBlockKind::Heading) => self.include_headings,
            (_, SplitBlockKind::Paragraph) => true,
        };
        if !wanted {
            return None;
        }
        let centered = block.align() == Some(TextAlign::Center);
        let content = content.map_or(&[][..], Vec::as_slice);
        // Prose is skipped before any allocation: most blocks fail this check.
        if self.matcher.reads_text() && title_exceeds(content, self.max_chars) {
            return None;
        }
        let bold = !content.is_empty() && all_bold(content);
        match self.matcher {
            Matcher::Centered if !centered => return None,
            Matcher::Bold if !bold => return None,
            _ => {}
        }
        let title = if content.is_empty() {
            String::new()
        } else {
            split_heading_title_and_footnotes(content).0
        };
        if self.matcher.reads_text() && title.chars().count() > self.max_chars {
            return None;
        }
        if !self.matcher.matches_title(&title) {
            return None;
        }
        // A heading that repeats its chapter's title is that title, not a new chapter.
        if block_index == 0 && block_kind != SplitBlockKind::SceneBreak && title == node.title {
            return None;
        }
        Some(Matched {
            block_index,
            block_kind,
            heading_level,
            centered,
            bold,
            title,
        })
    }
}

/// Lists the blocks of the chapters in `args.scope_node_ids` (the whole book when omitted) that
/// `args.rule` matches, judged by the split validator. `state_version` is left 0 for the
/// session to fill.
pub(crate) fn find_chapter_breaks(
    work: &Work,
    args: &FindChapterBreaksArgs,
) -> Result<ChapterBreakReport, SplitError> {
    let max_chars = args.max_chars.unwrap_or(DEFAULT_SPLIT_MAX_CHARS);
    if !(1..=MAX_TITLE_CHARS).contains(&max_chars) {
        return Err(SplitError::out_of_range(
            "max_chars",
            1,
            MAX_TITLE_CHARS,
            max_chars,
        ));
    }
    let scan = Scan {
        matcher: Matcher::new(&args.rule)?,
        max_chars,
        include_headings: args.include_headings.unwrap_or(true),
    };
    let chapters = scoped_chapters(work, args.scope_node_ids.as_deref())?;

    let mut report = ChapterBreakReport {
        state_version: 0,
        total_candidates: 0,
        truncated: false,
        by_node: Vec::new(),
        candidates: Vec::new(),
    };
    let mut matched = Vec::new();
    for node in chapters {
        matched.clear();
        matched.extend((0..node.blocks.len()).filter_map(|i| scan.matched(node, i)));
        if matched.is_empty() {
            continue;
        }
        report.total_candidates += matched.len();
        report.by_node.push(ChapterBreakNodeCount {
            node_id: node.id,
            candidates: matched.len(),
        });
        let room = MAX_SPLIT_CANDIDATES.saturating_sub(report.candidates.len());
        report.truncated |= matched.len() > room;
        if room > 0 {
            push_candidates(node, &matched, room, &mut report.candidates);
        }
    }
    Ok(report)
}

/// Judges a chapter's matches from last to first, so each one is validated against the next
/// available match: exactly the split that selecting every available match would make.
fn push_candidates(
    node: &LiteraryNode,
    matched: &[Matched],
    room: usize,
    out: &mut Vec<ChapterBreakCandidate>,
) {
    let words = block_word_prefix(&node.blocks);
    let mut end = node.blocks.len();
    let mut judged = Vec::with_capacity(matched.len());
    for m in matched.iter().rev() {
        let (title, notes, unavailable) = match validate_point(node, m.block_index, false, end) {
            Ok(PointShape::Title { title, footnotes }) => (title, footnotes, None),
            Ok(PointShape::SceneBreak | PointShape::Keep) => (String::new(), Vec::new(), None),
            Err(PointError::Unavailable(reason)) => (m.title.clone(), Vec::new(), Some(reason)),
            // Matches are leaf blocks of splittable kinds; nothing else reaches here.
            Err(_) => continue,
        };
        // `end` is a later block or the chapter's length, so the body is never reversed.
        let body_start = m.block_index + 1;
        // Notes lifted out of a consumed title open the new chapter, as `split_at` places them.
        let lifted = (!notes.is_empty()).then(|| Block::paragraph(footnote_text(&notes)));
        judged.push(ChapterBreakCandidate {
            node_id: node.id,
            block_index: m.block_index,
            block_kind: m.block_kind,
            heading_level: m.heading_level,
            centered: m.centered,
            bold: m.bold,
            title,
            retitles_opening: m.block_index == 0 && m.block_kind != SplitBlockKind::SceneBreak,
            resulting_words: words[end] - words[body_start] + count_inline_words(&notes),
            preview_snippet: preview_snippet(lifted.iter().chain(&node.blocks[body_start..end])),
            unavailable,
        });
        if unavailable.is_none() {
            end = m.block_index;
        }
    }
    out.extend(judged.into_iter().rev().take(room));
}

/// Whether `node` reads as two or more labelled chapters: a labelled opening (its title, or a
/// label at its first block) and labels after it that could split it all together, or two such
/// labels. Stops as soon as it knows. Feeds `single_chapter_split_hint`.
pub(crate) fn holds_labelled_chapters(node: &LiteraryNode) -> bool {
    let scan = Scan {
        matcher: Matcher::ChapterLabel,
        max_chars: DEFAULT_SPLIT_MAX_CHARS,
        include_headings: true,
    };
    let mut opening = is_chapter_label(&node.title);
    let mut labels = 0usize;
    let mut end = node.blocks.len();
    for i in (0..node.blocks.len()).rev() {
        if scan.matched(node, i).is_none() || validate_point(node, i, false, end).is_err() {
            continue;
        }
        if i == 0 {
            opening = true;
        } else {
            labels += 1;
            end = i;
        }
        if labels + usize::from(opening) >= 2 {
            return true;
        }
    }
    false
}

/// The leaf chapters a scan reads, in reading order and each once.
/// A group's own opening blocks are never a chapter here: `split_at` cannot cut a group, so
/// they would only report candidates that never split. An empty scope reads nothing, as it
/// does for `replace_text`.
fn scoped_chapters<'a>(
    work: &'a Work,
    scope: Option<&[NodeId]>,
) -> Result<Vec<&'a LiteraryNode>, SplitError> {
    let leaves = work
        .reading_order_nodes()
        .into_iter()
        .filter(|node| node.children.is_empty());
    let Some(scope) = scope else {
        return Ok(leaves.collect());
    };
    if scope.len() > MAX_IMPORT_NODES {
        return Err(SplitError::OutOfRange(RangeViolation {
            field: "scope_node_ids".into(),
            min: 0.0,
            max: MAX_IMPORT_NODES as f64,
            unit: None,
            got: scope.len() as f64,
        }));
    }
    let nodes = work.node_map();
    let mut wanted = HashSet::new();
    for &id in scope {
        let node = nodes.get(&id).ok_or(SplitError::NodeNotFound(id))?;
        collect_leaves(node, &mut wanted);
    }
    Ok(leaves.filter(|node| wanted.contains(&node.id)).collect())
}

fn collect_leaves(node: &LiteraryNode, out: &mut HashSet<NodeId>) {
    if node.children.is_empty() {
        out.insert(node.id);
    }
    for child in &node.children {
        collect_leaves(child, out);
    }
}

/// Visits the title text of `inlines` (notes left out, line breaks as spaces) until `visit`
/// returns `false`.
fn visit_title_text(inlines: &[Inline], visit: &mut impl FnMut(&str) -> bool) -> bool {
    for inline in inlines {
        let more = match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => visit(s),
            Inline::Ruby { base, .. } => visit(base),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                visit_title_text(children, visit)
            }
            Inline::LineBreak => visit(" "),
            Inline::Footnote(_) => true,
        };
        if !more {
            return false;
        }
    }
    true
}

/// Whether the title text of `inlines` runs past `limit` characters, counted as the stored
/// title is: invisible junk dropped and each run of collapsible spaces counted once. Stops
/// reading at the first character past it and never allocates.
pub(crate) fn title_exceeds(inlines: &[Inline], limit: usize) -> bool {
    let mut count = 0usize;
    let mut in_space = true;
    !visit_title_text(inlines, &mut |text| {
        for c in text.chars() {
            if is_invisible_junk(c) {
                continue;
            }
            let space = is_collapsible_ws(c);
            if !(space && in_space) {
                count += 1;
            }
            in_space = space;
            // One extra for a trailing space the title trims.
            if count > limit + 1 {
                return false;
            }
        }
        true
    })
}

/// Whether every visible character of `inlines` sits inside bold.
fn all_bold(inlines: &[Inline]) -> bool {
    fn walk(inlines: &[Inline], bold: bool, seen: &mut bool) -> bool {
        inlines.iter().all(|inline| match inline {
            Inline::Strong(children) => walk(children, true, seen),
            Inline::Emphasis(children) => walk(children, bold, seen),
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                let visible = s.chars().any(|c| !c.is_whitespace());
                *seen |= visible;
                bold || !visible
            }
            Inline::Ruby { base, .. } => {
                let visible = !base.trim().is_empty();
                *seen |= visible;
                bold || !visible
            }
            Inline::Footnote(_) | Inline::LineBreak => true,
        })
    }
    let mut seen = false;
    walk(inlines, false, &mut seen) && seen
}

/// The text inside `notes`, unwrapped from their footnote markers.
fn footnote_text(notes: &[Inline]) -> Vec<Inline> {
    notes
        .iter()
        .flat_map(|note| match note {
            Inline::Footnote(children) => children.clone(),
            other => vec![other.clone()],
        })
        .collect()
}

/// Up to 80 characters of the first block in `blocks` with text.
fn preview_snippet<'a>(blocks: impl IntoIterator<Item = &'a Block>) -> String {
    for block in blocks {
        let mut out = String::new();
        let mut chars = 0usize;
        let mut in_space = true;
        let mut cut = false;
        let mut push = |text: &str| {
            for c in text.chars() {
                let space = c.is_whitespace();
                if space && in_space {
                    continue;
                }
                in_space = space;
                if chars == SNIPPET_CHARS {
                    cut = true;
                    return false;
                }
                out.push(if space { ' ' } else { c });
                chars += 1;
            }
            true
        };
        match block {
            Block::Paragraph { content, .. }
            | Block::Heading { content, .. }
            | Block::Preformatted { content, .. } => {
                visit_title_text(content, &mut push);
            }
            Block::SceneBreak => continue,
            other => {
                push(&other.plain_text());
            }
        }
        let trimmed = out.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        return if cut {
            format!("{trimmed}\u{2026}")
        } else {
            trimmed.to_string()
        };
    }
    String::new()
}

/// `s` without `prefix`, comparing letters without regard to case. Both sides are compared as
/// full lowercase mappings, so a letter that lowercases to two (`İ` to `i̇`) still matches.
fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let mut want = prefix.chars().flat_map(char::to_lowercase).peekable();
    for (i, c) in s.char_indices() {
        if want.peek().is_none() {
            return Some(&s[i..]);
        }
        for low in c.to_lowercase() {
            if want.next() != Some(low) {
                return None;
            }
        }
    }
    want.peek().is_none().then_some("")
}

/// Whether `token` is a chapter number: up to four digits (any script `normalize_chapter_char`
/// folds), a Roman numeral, a spelled-out number, or CJK numerals.
fn is_numeral_token(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    if is_digits(token) {
        return token.len() <= 4;
    }
    if token.is_ascii() {
        let low = token.to_ascii_lowercase();
        return is_roman_numeral(&low) || is_word_numeral(&low);
    }
    is_cjk_numeral(token) || is_word_numeral(&token.to_lowercase())
}

/// Whether `title` is a numeral, alone or numbering the title text after it. A spelled-out number
/// is prose in both forms.
fn is_numeral_heading(title: &str) -> bool {
    let norm: String = title.trim().chars().map(normalize_chapter_char).collect();
    let alone = norm
        .strip_suffix(['.', ')', '\u{FF0E}', '\u{FF09}'])
        .unwrap_or(&norm)
        .trim_end();
    is_figure(alone) || is_numbered_title(&norm)
}

/// A numeral token written in digits, Roman letters or CJK numerals.
fn is_figure(token: &str) -> bool {
    is_numeral_token(token) && !is_word_numeral(&token.to_lowercase())
}

fn is_digits(token: &str) -> bool {
    token.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `text` holds figures and no words. Lowercase Roman letters count as a word (`Mix`).
fn is_only_figures(text: &str) -> bool {
    let is_figure = |word: &str| {
        is_digits(word) || (is_figure(word) && !word.contains(|c: char| c.is_lowercase()))
    };
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .all(is_figure)
}

fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2013}' | '\u{2014}')
}

/// Whether `title` is a numeral, a delimiter and then text: `1. Name`, `II - Name`, `一、序`. The
/// delimiter is what tells it from prose such as `1928 was a cold year`, so one that also joins
/// words or figures (`3.14`, `12:30`, `20-year-old`) needs a space beside it.
fn is_numbered_title(title: &str) -> bool {
    let is_wide = |c| {
        matches!(
            c,
            '\u{3001}' | '\u{FF0E}' | '\u{FF1A}' | '\u{FF1B}' | '\u{FF09}'
        )
    };
    let is_mark = |c| matches!(c, '.' | ')' | ':' | ';') || is_dash(c) || is_wide(c);
    let Some(end) = title.find(|c: char| c.is_whitespace() || is_mark(c)) else {
        return false;
    };
    let (numeral, rest) = title.split_at(end);
    let marked = rest.trim_start();
    let Some(mark) = marked.chars().next().filter(|&c| is_mark(c)) else {
        return false;
    };
    let tail = &marked[mark.len_utf8()..];
    let spaced = tail.starts_with(char::is_whitespace);
    let separates = match mark {
        // An older setting prints a dash after the period.
        '.' => spaced || tail.starts_with(is_dash),
        ')' | ':' | ';' => spaced,
        '-' | '\u{2013}' => spaced || rest.len() > marked.len(),
        // Wide marks take no space, so a decimal or a time (`３．１４`, `１２：３０`) is told by the
        // figures on both sides. In CJK numerals a title can start with one (`二：三人の男`).
        '\u{FF0E}' | '\u{FF1A}' if is_digits(numeral) => {
            !tail.starts_with(|c: char| c.is_ascii_digit())
        }
        '\u{FF0E}' | '\u{FF1A}' => spaced || !is_only_figures(tail),
        _ => true,
    };
    let text = tail.trim_start_matches(|c: char| c.is_whitespace() || (mark == '.' && is_dash(c)));
    separates
        && is_figure(numeral)
        && text.chars().any(char::is_alphanumeric)
        && !reads_as_prose(numeral, mark, text)
}

/// Whether `numeral`, `mark` and `text` are ordinary words that only look like a numbered title.
fn reads_as_prose(numeral: &str, mark: char, text: &str) -> bool {
    let first_word = || text.split(|c: char| !c.is_alphanumeric()).next();
    // A dash between figures alone is a range (`9 – 12`).
    if is_dash(mark) && is_only_figures(text) {
        return true;
    }
    if is_digits(numeral) {
        // Before more text, two numbers of one length are a range (`1914 – 1918 were the years`).
        return is_dash(mark)
            && first_word().is_some_and(|word| word.len() == numeral.len() && is_digits(word));
    }
    if !numeral.is_ascii() {
        // Two neighbouring numerals are an estimate (`二、三日後`, "a few days later").
        let mut from_numeral = "一二三四五六七八九"
            .chars()
            .skip_while(|c| !numeral.starts_with(*c));
        return mark == '\u{3001}'
            && numeral.chars().count() == 1
            && from_numeral
                .nth(1)
                .is_some_and(|next| text.starts_with(next));
    }
    // Lowercase letters are abbreviations and words (`c. 1850`, `mix: flour`). A lone `D` or `M`
    // is a title (`D. Maria`, `M. Dupont`), and a letter before another one is a set of initials.
    let mut letters = text.chars();
    let initials = numeral.len() == 1
        && mark == '.'
        && letters.next().is_some_and(char::is_uppercase)
        && letters.next() == Some('.');
    if numeral.bytes().any(|b| b.is_ascii_lowercase()) || matches!(numeral, "D" | "M") || initials {
        return true;
    }
    if matches!(mark, '.' | ')') {
        return false;
    }
    // Any other delimiter can follow the pronoun `I`, which goes on in lowercase or stammers.
    text.starts_with(char::is_lowercase)
        || (numeral == "I" && (mark == ';' || first_word() == Some("I")))
}

/// Whether `title` is a chapter label: a chapter word or abbreviation and a numeral, optionally
/// followed by a subtitle; a `第…章` or `제…장` counter label; or a standalone section word.
fn is_chapter_label(title: &str) -> bool {
    let norm: String = title.trim().chars().map(normalize_chapter_char).collect();
    let bare = norm.trim_end_matches(['.', ':']);
    if STANDALONE_SECTION_WORDS.iter().any(|word| {
        bare.chars().count() == word.chars().count()
            && strip_prefix_ignore_case(bare, word).is_some()
    }) {
        return true;
    }
    for (before, after) in chapter_label_words() {
        if after.is_empty() {
            let word = before.trim_end();
            let Some(rest) = strip_prefix_ignore_case(&norm, word) else {
                continue;
            };
            if rest.starts_with(char::is_whitespace) && numeral_then_tail(rest) {
                return true;
            }
        } else if let Some(rest) = norm.strip_prefix(before)
            && counter_label(rest, after)
        {
            return true;
        }
    }
    if let Some(rest) = norm.strip_prefix('第')
        && CJK_CHAPTER_COUNTERS
            .iter()
            .any(|counter| counter_label(rest, counter.encode_utf8(&mut [0; 4])))
    {
        return true;
    }
    CHAPTER_ABBREVIATIONS
        .iter()
        .any(|abbr| strip_prefix_ignore_case(&norm, abbr).is_some_and(numeral_then_tail))
}

/// Whether `rest` is a numeral closed by `counter` (`三章`, `12話`), with anything after it.
fn counter_label(rest: &str, counter: &str) -> bool {
    rest.split_once(counter)
        .is_some_and(|(numeral, _)| is_numeral_token(numeral.trim()))
}

/// Whether `rest` is a numeral and then nothing, a delimiter, or a capitalized subtitle, so
/// prose such as `Chapter one of my life` is not read as a label.
fn numeral_then_tail(rest: &str) -> bool {
    let rest = rest.trim_start();
    let end = rest
        .find(|c: char| c.is_whitespace() || (is_label_delimiter(c) && c != '-'))
        .unwrap_or(rest.len());
    let token = rest[..end].trim_end_matches('-');
    if !is_numeral_token(token) {
        return false;
    }
    let tail = rest[end..].trim_start();
    match tail.chars().next() {
        None => true,
        Some(c) if is_label_delimiter(c) => true,
        Some(c) => !c.is_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NodeKind;
    use crate::pattern::PatternError;

    fn text(s: &str) -> Vec<Inline> {
        vec![Inline::Text(s.into())]
    }

    fn para(s: &str) -> Block {
        Block::Paragraph {
            content: text(s),
            align: None,
        }
    }

    fn work_of(blocks: Vec<Block>) -> Work {
        let mut work = Work::default();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Book".into(),
            blocks,
            children: Vec::new(),
        });
        work.next_node_id = Some(2);
        work
    }

    /// The length limit and the headings switch change what a rule finds exactly when the
    /// contract lists its match as one that reads text.
    #[test]
    fn text_limits_apply_to_exactly_the_matches_the_contract_lists() {
        use ChapterBreakMatch as M;
        fn rule_for(kind: ChapterBreakMatch) -> ChapterBreakRule {
            let format = |signal| ChapterBreakRule::Format { signal };
            match kind {
                M::Headings => ChapterBreakRule::Headings { levels: Vec::new() },
                M::ChapterLabel => ChapterBreakRule::ChapterLabel,
                M::Numeral => ChapterBreakRule::Numeral,
                M::StartsWith => ChapterBreakRule::StartsWith {
                    prefix: "Chap".into(),
                    case_sensitive: false,
                },
                M::Centered => format(FormatBreakSignal::Centered),
                M::Bold => format(FormatBreakSignal::Bold),
                M::SceneBreaks => format(FormatBreakSignal::SceneBreaks),
                M::Regex => ChapterBreakRule::Regex {
                    pattern: "Chapter".into(),
                    case_sensitive: false,
                },
            }
        }
        assert_eq!(
            crate::model::bounds::BOUNDS.chapter_split.text_matches,
            TEXT_MATCHES
        );
        let heading_at = 5;
        let work = work_of(vec![
            para("Opening prose"),
            Block::Paragraph {
                content: vec![Inline::Strong(text("Chapter 12"))],
                align: Some(TextAlign::Center),
            },
            para("body one"),
            para("XII"),
            para("body two"),
            Block::heading(2, text("Chapter 13")),
            para("body three"),
            Block::SceneBreak,
            para("end"),
        ]);
        let scan = |rule, max_chars, include_headings| {
            find_chapter_breaks(
                &work,
                &FindChapterBreaksArgs {
                    scope_node_ids: None,
                    rule,
                    max_chars,
                    include_headings,
                },
            )
            .expect("scan")
            .candidates
            .iter()
            .map(|c| c.block_index)
            .collect::<Vec<_>>()
        };
        for kind in [
            M::Headings,
            M::ChapterLabel,
            M::Numeral,
            M::StartsWith,
            M::Centered,
            M::Bold,
            M::SceneBreaks,
            M::Regex,
        ] {
            assert_eq!(Matcher::new(&rule_for(kind)).unwrap().kind(), kind);
            let reads = TEXT_MATCHES.contains(&kind);
            let all = scan(rule_for(kind), None, None);
            assert!(!all.is_empty(), "{kind:?}");
            let short = scan(rule_for(kind), Some(2), None);
            assert_eq!(short.is_empty(), reads, "{kind:?}: {short:?}");
            if !reads {
                assert_eq!(short, all, "{kind:?}");
            }
            let no_headings = scan(rule_for(kind), None, Some(false));
            let without_heading: Vec<_> =
                all.iter().copied().filter(|&i| i != heading_at).collect();
            let expected = if reads { &without_heading } else { &all };
            assert_eq!(&no_headings, expected, "{kind:?}");
        }
    }

    fn find(work: &Work, rule: ChapterBreakRule) -> ChapterBreakReport {
        find_chapter_breaks(
            work,
            &FindChapterBreaksArgs {
                scope_node_ids: None,
                rule,
                max_chars: None,
                include_headings: None,
            },
        )
        .expect("scan")
    }

    #[test]
    fn chapter_labels_are_recognized_across_languages_and_prose_is_not() {
        for label in [
            "Chapter 1",
            "CHAPTER XII",
            "Chapter Twenty-One",
            "Chapter 3: The Storm",
            "Chapter 4 The Storm",
            "Capítulo 7",
            "Capítulo IV — A Viagem",
            "Chapitre deux",
            "Kapitel 12",
            "Ch. 3",
            "chap. IV",
            "Cap. 2",
            "第三章",
            "第12話 旅立ち",
            "第１回",
            "제3장",
            "الفصل ١",
            "Глава 5",
            "Prologue",
            "Epílogo",
            "Épilogue.",
            "Zwischenspiel",
            "Interludio",
        ] {
            assert!(is_chapter_label(label), "{label} should be a chapter label");
        }
        for prose in [
            "Chapter one of my life began in Ohio.",
            "Chapters",
            "Chapter",
            "Chapter 12345",
            "The prologue was long.",
            "Prologue to a war",
            "Cheese 3",
            "第一",
        ] {
            assert!(!is_chapter_label(prose), "{prose} should not be a label");
        }
    }

    #[test]
    fn standalone_numerals_match_in_every_script_and_words_do_not() {
        for numeral in [
            "7",
            "VII.",
            "iv",
            "1)",
            "12)",
            "七",
            "١٢",
            "３",
            "７．",
            "７）",
            "十二．",
            "VII．",
        ] {
            assert!(is_numeral_heading(numeral), "{numeral}");
        }
        for other in [
            "Seven",
            "One",
            "One.",
            "1984 was a year",
            "12345",
            "I am here",
            "One．",
            "．",
            "",
        ] {
            assert!(!is_numeral_heading(other), "{other}");
        }
    }

    #[test]
    fn a_numeral_and_a_delimiter_before_text_number_a_title_in_every_script() {
        for title in [
            "1. Name",
            "2. different name",
            "1 . Name",
            "2: different name",
            "3: Title",
            "3; Name",
            "4) Title",
            "5 - Title",
            "5 - different name",
            "6 \u{2013} Title",
            "7 \u{2014} Title",
            "8\u{2014}Title",
            "9 : Titre",
            "10\u{a0}: Titre",
            "3 - 20 Years Later",
            "4. 1928",
            "I. The Horror in Clay",
            "I. different name",
            "I - Title",
            "I: Title",
            "I) Title",
            "I.\u{2014}The Horror in Clay",
            "I.- Del t\u{ed}tulo",
            "II. The Tale of Inspector Legrasse",
            "II; Title",
            "III \u{2014} The Madness from the Sea",
            "L. Um meio-termo",
            "CXLVIII. E bem, e o resto?",
            "一、序",
            "三、十年後",
            "二：三人の男",
            "十二．終章",
            "１．序章",
            "１． ２０２４",
            "２：旅立ち",
            "三：一四〇〇年の冬",
            "３ - ２０年後",
            "I - Mix",
            "١. العنوان",
            "٢ - العنوان",
        ] {
            assert!(is_numeral_heading(title), "{title} should number a title");
        }
    }

    #[test]
    fn prose_that_starts_with_a_number_or_a_roman_letter_is_not_a_numbered_title() {
        for prose in [
            "1928 was a cold year",
            "100 miles away",
            "10 years later",
            "One day in autumn",
            "One. The first of many",
            "3.14 is pi",
            "3.14",
            "12:30 is when the train leaves",
            "1.2 Scope",
            "３．１４",
            "３．１４は円周率",
            "１２：３０",
            "１２：３０発の列車",
            "12：30",
            "１．２ Scope",
            "三．一四",
            "十二：三十",
            "1,000 soldiers marched",
            "20-year-old whisky",
            "5th Avenue",
            "1914-1918",
            "1914 \u{2013} 1918",
            "9 \u{2013} 12",
            "9 \u{2013} 12.",
            "9\u{2014}12",
            "10 - 9 - 8",
            "９ \u{2013} １２",
            "九 \u{2013} 十二",
            "IX \u{2013} XII",
            "1914 \u{2013} 1918 were the war years",
            "10 - 12 people came",
            "12345. Too long to be a chapter",
            "7 - ",
            "7. * * *",
            "I went home",
            "I, however, went home",
            "I; however, he stayed",
            "I; Claudius stayed",
            "I - well, I never knew",
            "I\u{2014}I never knew",
            "I: that is, all of us",
            "I-beams held the roof",
            "V. S. Naipaul wrote",
            "C. S. Lewis wrote",
            "M. Dupont arriva",
            "D. Maria sorriu",
            "c. 1850 the mill burned",
            "Mix: flour and eggs",
            "Vi. She said it twice",
            "e.g. this one",
            "二、三日後",
            "四、五人の男",
        ] {
            assert!(
                !is_numeral_heading(prose),
                "{prose} should not number a title"
            );
        }
    }

    /// Numbered titles pass the same length limit and headings switch as bare numerals, and
    /// splitting at them names the chapters after the whole line.
    #[test]
    fn numbered_titles_split_a_book_into_its_named_chapters() {
        let long = format!("4. {}", "word ".repeat(DEFAULT_SPLIT_MAX_CHARS));
        let work = work_of(vec![
            para("1. The Horror in Clay"),
            para("The most merciful thing in the world."),
            Block::heading(2, text("II. The Tale of Inspector Legrasse")),
            para("1908 was the year it began."),
            para(&long),
            para("3) the madness from the sea"),
            para("If heaven ever wishes to grant me a boon."),
        ]);
        let scan = |max_chars, include_headings| {
            find_chapter_breaks(
                &work,
                &FindChapterBreaksArgs {
                    scope_node_ids: None,
                    rule: ChapterBreakRule::Numeral,
                    max_chars,
                    include_headings,
                },
            )
            .expect("scan")
            .candidates
        };
        let at = |found: &[ChapterBreakCandidate]| -> Vec<usize> {
            found.iter().map(|c| c.block_index).collect()
        };
        let found = scan(None, None);
        assert_eq!(at(&found), [0, 2, 5]);
        assert_eq!(at(&scan(None, Some(false))), [0, 5]);
        assert_eq!(at(&scan(Some(21), None)), [0]);

        let mut split = work.clone();
        let points: Vec<_> = (found.iter())
            .map(|c| crate::structure::SplitPoint::title(c.node_id, c.block_index))
            .collect();
        crate::structure::split_literary_at(&mut split, &points).expect("split");
        let titles: Vec<_> = split.tree.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "1. The Horror in Clay",
                "II. The Tale of Inspector Legrasse",
                "3) the madness from the sea"
            ]
        );
    }

    #[test]
    fn each_rule_finds_its_blocks_and_skips_prose_without_reading_it() {
        let long = "word ".repeat(400);
        let work = work_of(vec![
            para("Opening words."),
            Block::Heading {
                level: 2,
                content: text("Chapter 1"),
                align: None,
            },
            para(&long),
            Block::Paragraph {
                content: vec![Inline::Strong(text("II"))],
                align: Some(TextAlign::Center),
            },
            para("More words."),
            Block::SceneBreak,
            para("After the break."),
            para("Part the Third"),
            para("Even more."),
        ]);
        let indices = |report: ChapterBreakReport| {
            report
                .candidates
                .iter()
                .map(|c| c.block_index)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            indices(find(&work, ChapterBreakRule::Headings { levels: vec![2] })),
            [1]
        );
        assert!(indices(find(&work, ChapterBreakRule::Headings { levels: vec![1] })).is_empty());
        assert_eq!(indices(find(&work, ChapterBreakRule::ChapterLabel)), [1]);
        assert_eq!(indices(find(&work, ChapterBreakRule::Numeral)), [3]);
        assert_eq!(
            indices(find(
                &work,
                ChapterBreakRule::StartsWith {
                    prefix: "part".into(),
                    case_sensitive: false,
                }
            )),
            [7]
        );
        assert!(
            indices(find(
                &work,
                ChapterBreakRule::StartsWith {
                    prefix: "part".into(),
                    case_sensitive: true,
                }
            ))
            .is_empty()
        );
        for (signal, expected) in [
            (FormatBreakSignal::Centered, vec![3]),
            (FormatBreakSignal::Bold, vec![3]),
            (FormatBreakSignal::SceneBreaks, vec![5]),
        ] {
            assert_eq!(
                indices(find(&work, ChapterBreakRule::Format { signal })),
                expected,
                "{signal:?}"
            );
        }
        assert_eq!(
            indices(find(
                &work,
                ChapterBreakRule::Regex {
                    pattern: r"^(chapter \d+|ii)$".into(),
                    case_sensitive: false,
                }
            )),
            [1, 3]
        );
        let without_headings = find_chapter_breaks(
            &work,
            &FindChapterBreaksArgs {
                scope_node_ids: Some(vec![NodeId(1)]),
                rule: ChapterBreakRule::ChapterLabel,
                max_chars: Some(20),
                include_headings: Some(false),
            },
        )
        .expect("scan");
        assert!(without_headings.candidates.is_empty());
    }

    #[test]
    fn candidates_carry_the_split_they_would_make() {
        let work = work_of(vec![
            para("Chapter 1"),
            para("one two three"),
            para("Chapter 2"),
            para("four five"),
            para("Chapter 3"),
        ]);
        let report = find(&work, ChapterBreakRule::ChapterLabel);
        assert_eq!(report.total_candidates, 3);
        assert_eq!(
            report.by_node,
            [ChapterBreakNodeCount {
                node_id: NodeId(1),
                candidates: 3
            }]
        );
        let c = &report.candidates;
        assert!(c[0].retitles_opening);
        assert_eq!(c[0].title, "Chapter 1");
        assert_eq!(c[0].resulting_words, 3);
        assert_eq!(c[0].preview_snippet, "one two three");
        // The last label cannot split, so it stays in the chapter the second one opens.
        assert_eq!(c[1].resulting_words, 4);
        assert_eq!(c[1].unavailable, None);
        assert_eq!(
            c[2].unavailable,
            Some(SplitChapterUnavailableReason::EmptyChapter)
        );

        // Splitting at every available candidate succeeds and yields what was reported.
        let mut split = work.clone();
        let points: Vec<_> = c
            .iter()
            .filter(|c| c.unavailable.is_none())
            .map(|c| crate::structure::SplitPoint::title(c.node_id, c.block_index))
            .collect();
        crate::structure::split_literary_at(&mut split, &points).expect("split");
        let titles: Vec<_> = split.tree.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["Chapter 1", "Chapter 2"]);
    }

    fn refusal(work: &Work, rule: ChapterBreakRule, max_chars: Option<usize>) -> SplitError {
        find_chapter_breaks(
            work,
            &FindChapterBreaksArgs {
                scope_node_ids: None,
                rule,
                max_chars,
                include_headings: None,
            },
        )
        .expect_err("refused")
    }

    #[test]
    fn oversized_and_malformed_patterns_are_refused_with_typed_one_line_causes() {
        let work = work_of(vec![para("Chapter 1"), para("text")]);
        let regex = |pattern: String| ChapterBreakRule::Regex {
            pattern,
            case_sensitive: false,
        };
        for (pattern, got) in [
            (
                "a".repeat(MAX_SPLIT_PATTERN_CHARS + 1),
                MAX_SPLIT_PATTERN_CHARS + 1,
            ),
            (String::new(), 0),
        ] {
            let SplitError::OutOfRange(range) = refusal(&work, regex(pattern), None) else {
                panic!("length is a range");
            };
            assert_eq!(range.field, "pattern");
            assert_eq!(range.got, got as f64);
            assert_eq!(range.max, MAX_SPLIT_PATTERN_CHARS as f64);
        }
        assert_eq!(
            refusal(&work, regex(r"(?:\w{100}){100}".into()), None),
            SplitError::Pattern(PatternError::TooComplex)
        );
        assert_eq!(
            refusal(&work, regex("(unclosed".into()), None),
            SplitError::Pattern(PatternError::Invalid("unclosed group".into()))
        );
        for (rule, field) in [
            (
                ChapterBreakRule::StartsWith {
                    prefix: "   ".into(),
                    case_sensitive: false,
                },
                "prefix",
            ),
            (ChapterBreakRule::Headings { levels: vec![7] }, "levels"),
        ] {
            let SplitError::OutOfRange(range) = refusal(&work, rule, None) else {
                panic!("{field} is a range");
            };
            assert_eq!(range.field, field);
        }
        for max_chars in [0, MAX_TITLE_CHARS + 1] {
            let SplitError::OutOfRange(range) =
                refusal(&work, ChapterBreakRule::ChapterLabel, Some(max_chars))
            else {
                panic!("max_chars is a range");
            };
            assert_eq!(
                (range.field.as_str(), range.got),
                ("max_chars", max_chars as f64)
            );
        }
        let err = find_chapter_breaks(
            &work,
            &FindChapterBreaksArgs {
                scope_node_ids: Some(vec![NodeId(9)]),
                rule: ChapterBreakRule::ChapterLabel,
                max_chars: None,
                include_headings: None,
            },
        )
        .expect_err("missing node");
        assert_eq!(err, SplitError::NodeNotFound(NodeId(9)));
    }

    #[test]
    fn a_report_lists_at_most_the_candidate_cap_and_counts_the_rest() {
        let mut blocks = Vec::new();
        for i in 0..MAX_SPLIT_CANDIDATES + 10 {
            blocks.push(para(&format!("{}", i % 9000 + 1)));
            blocks.push(para("body"));
        }
        let work = work_of(blocks);
        let report = find(&work, ChapterBreakRule::Numeral);
        assert_eq!(report.total_candidates, MAX_SPLIT_CANDIDATES + 10);
        assert_eq!(report.candidates.len(), MAX_SPLIT_CANDIDATES);
        assert!(report.truncated);
    }

    #[test]
    fn the_title_test_stops_reading_at_the_limit_and_counts_as_titles_are_stored() {
        assert!(!title_exceeds(&text("  Chapter   1  "), 9));
        assert!(title_exceeds(&text("Chapter 12345"), 9));
        // Invisible junk never reaches a stored title, so it never counts toward the limit.
        assert!(!title_exceeds(
            &text("\u{feff}Chapter\u{1} 1\u{feff}\u{feff}"),
            9
        ));
        // A typographic space is kept in the title, so each one counts.
        assert!(title_exceeds(&text("Tome\u{a0}\u{a0}\u{a0}\u{a0}2"), 7));
        assert!(!all_bold(&text("plain")));
        assert!(all_bold(&[
            Inline::Strong(text("Bold")),
            Inline::Text(" ".into())
        ]));
        assert!(!all_bold(&[Inline::Text(" ".into())]));
        // A ruby with an empty base shows nothing, so it does not make a block bold.
        assert!(!all_bold(&[Inline::Ruby {
            base: " ".into(),
            annotation: "x".into(),
        }]));
    }

    #[test]
    fn spelled_numbers_one_to_twelve_label_chapters_in_every_latin_language() {
        let languages: [(&str, [&str; 12]); 5] = [
            (
                "Chapter",
                [
                    "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten",
                    "Eleven", "Twelve",
                ],
            ),
            (
                "Capítulo",
                [
                    "Um", "Dois", "Três", "Quatro", "Cinco", "Seis", "Sete", "Oito", "Nove", "Dez",
                    "Onze", "Doze",
                ],
            ),
            (
                "Capítulo",
                [
                    "Uno", "Dos", "Tres", "Cuatro", "Cinco", "Seis", "Siete", "Ocho", "Nueve",
                    "Diez", "Once", "Doce",
                ],
            ),
            (
                "Chapitre",
                [
                    "Un", "Deux", "Trois", "Quatre", "Cinq", "Six", "Sept", "Huit", "Neuf", "Dix",
                    "Onze", "Douze",
                ],
            ),
            (
                "Kapitel",
                [
                    "Eins", "Zwei", "Drei", "Vier", "Fünf", "Sechs", "Sieben", "Acht", "Neun",
                    "Zehn", "Elf", "Zwölf",
                ],
            ),
        ];
        for (word, numbers) in languages {
            for number in numbers {
                let label = format!("{word} {number}");
                assert!(is_chapter_label(&label), "{label}");
            }
        }
    }

    #[test]
    fn a_prefix_keeps_its_trailing_space_and_matches_letters_with_long_lowercase_forms() {
        let work = work_of(vec![
            para("Part I"),
            para("one"),
            para("Partner talk"),
            para("two"),
            para("PART II"),
            para("three"),
        ]);
        let starts = |prefix: &str| {
            find(
                &work,
                ChapterBreakRule::StartsWith {
                    prefix: prefix.into(),
                    case_sensitive: false,
                },
            )
            .candidates
            .iter()
            .map(|c| c.block_index)
            .collect::<Vec<_>>()
        };
        assert_eq!(starts("Part "), [0, 4]);
        assert_eq!(starts("  part"), [0, 2, 4]);
        assert!(strip_prefix_ignore_case("İstanbul", "i̇stan").is_some());
        assert_eq!(strip_prefix_ignore_case("İstanbul", "İSTAN"), Some("bul"));
        assert!(strip_prefix_ignore_case("Istanbul", "i̇stan").is_none());
    }

    #[test]
    fn a_scan_reads_only_chapters_and_an_empty_scope_reads_nothing() {
        let mut work = Work::default();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part One".into(),
            // A part's own opening prose, which `split_at` can never cut.
            blocks: vec![para("Chapter 0"), para("intro")],
            children: vec![
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks: vec![para("prose"), para("Chapter 2"), para("more")],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Chapter,
                    title: "Chapter 3".into(),
                    blocks: vec![para("prose"), para("Chapter 4"), para("more")],
                    children: Vec::new(),
                },
            ],
        });
        work.next_node_id = Some(4);
        for scope in [None, Some(vec![NodeId(1)])] {
            let report = find_chapter_breaks(
                &work,
                &FindChapterBreaksArgs {
                    scope_node_ids: scope,
                    rule: ChapterBreakRule::ChapterLabel,
                    max_chars: None,
                    include_headings: None,
                },
            )
            .expect("scan");
            assert!(!report.truncated);
            assert_eq!(report.total_candidates, report.candidates.len());
            let nodes: Vec<_> = report.by_node.iter().map(|n| n.node_id).collect();
            assert_eq!(nodes, [NodeId(2), NodeId(3)]);
        }
        let empty = find_chapter_breaks(
            &work,
            &FindChapterBreaksArgs {
                scope_node_ids: Some(Vec::new()),
                rule: ChapterBreakRule::ChapterLabel,
                max_chars: None,
                include_headings: None,
            },
        )
        .expect("scan");
        assert_eq!(empty.total_candidates, 0);
        let too_many = find_chapter_breaks(
            &work,
            &FindChapterBreaksArgs {
                scope_node_ids: Some(vec![NodeId(2); MAX_IMPORT_NODES + 1]),
                rule: ChapterBreakRule::ChapterLabel,
                max_chars: None,
                include_headings: None,
            },
        )
        .expect_err("scope cap");
        assert!(matches!(too_many, SplitError::OutOfRange(ref r) if r.field == "scope_node_ids"));
    }
}
