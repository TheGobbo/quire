//! Line structure of inline runs: the shared rules for preformatted text and verse.

use std::borrow::Cow;

use super::work::Inline;
use crate::policy::{MAX_CODE_LANGUAGE_CHARS, VERSE_MAX_MEDIAN_LINE_COLUMNS};

/// Column interval of a tab stop when tabs in preformatted text are expanded (the CSS initial
/// `tab-size`).
pub const TAB_STOP_COLUMNS: usize = 8;

/// Normalizes an inline sequence by merging adjacent `Inline::Text` and same-kind
/// `Strong`/`Emphasis` runs, collapsing redundant nested same-kind wrappers (`<i><i>x</i></i>`
/// -> `<i>x</i>` so Typst `#emph` never toggles back to upright), and dropping empty wrappers.
pub fn normalize_inlines(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    normalize_into(inlines, false, false, &mut out);
    out
}

fn push_normalized(out: &mut Vec<Inline>, node: Inline) {
    match node {
        Inline::Text(s) => {
            if s.is_empty() {
                return;
            }
            if let Some(Inline::Text(prev)) = out.last_mut() {
                prev.push_str(&s);
            } else {
                out.push(Inline::Text(s));
            }
        }
        Inline::Strong(children) => {
            if children.is_empty() {
                return;
            }
            if let Some(Inline::Strong(prev)) = out.last_mut() {
                for child in children {
                    push_normalized(prev, child);
                }
            } else {
                out.push(Inline::Strong(children));
            }
        }
        Inline::Emphasis(children) => {
            if children.is_empty() {
                return;
            }
            if let Some(Inline::Emphasis(prev)) = out.last_mut() {
                for child in children {
                    push_normalized(prev, child);
                }
            } else {
                out.push(Inline::Emphasis(children));
            }
        }
        other => out.push(other),
    }
}

fn normalize_into(inlines: Vec<Inline>, in_strong: bool, in_em: bool, out: &mut Vec<Inline>) {
    for node in inlines {
        match node {
            Inline::Text(s) => push_normalized(out, Inline::Text(s)),
            Inline::Strong(children) => {
                if in_strong {
                    normalize_into(children, true, in_em, out);
                } else {
                    let mut inner = Vec::with_capacity(children.len());
                    normalize_into(children, true, in_em, &mut inner);
                    push_normalized(out, Inline::Strong(inner));
                }
            }
            Inline::Emphasis(children) => {
                if in_em {
                    normalize_into(children, in_strong, true, out);
                } else {
                    let mut inner = Vec::with_capacity(children.len());
                    normalize_into(children, in_strong, true, &mut inner);
                    push_normalized(out, Inline::Emphasis(inner));
                }
            }
            Inline::Footnote(children) => {
                let norm = normalize_inlines(children);
                if !norm.is_empty() {
                    out.push(Inline::Footnote(norm));
                }
            }
            Inline::Superscript(s) => {
                if !s.is_empty() {
                    out.push(Inline::Superscript(s));
                }
            }
            Inline::Subscript(s) => {
                if !s.is_empty() {
                    out.push(Inline::Subscript(s));
                }
            }
            Inline::Ruby { base, annotation } => {
                if !base.is_empty() {
                    out.push(Inline::Ruby { base, annotation });
                }
            }
            Inline::LineBreak => out.push(Inline::LineBreak),
        }
    }
}

/// Splits `content` into lines at every `Inline::LineBreak`, including breaks inside emphasis and
/// strong runs, whose styling is carried onto each line they span. `n` breaks give `n + 1` lines;
/// a blank line is empty. Breaks inside a footnote stay in the footnote.
pub fn split_inline_lines(content: &[Inline]) -> Vec<Vec<Inline>> {
    let mut lines = vec![Vec::new()];
    for inline in content {
        let wrap: fn(Vec<Inline>) -> Inline = match inline {
            Inline::LineBreak => {
                lines.push(Vec::new());
                continue;
            }
            Inline::Emphasis(_) => Inline::Emphasis,
            Inline::Strong(_) => Inline::Strong,
            other => {
                lines.last_mut().expect("one line").push(other.clone());
                continue;
            }
        };
        let (Inline::Emphasis(children) | Inline::Strong(children)) = inline else {
            unreachable!("matched above");
        };
        for (idx, part) in split_inline_lines(children).into_iter().enumerate() {
            if idx > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().expect("one line").push(wrap(part));
            }
        }
    }
    lines
}

/// Plain text of each line of `content`, split as [`split_inline_lines`] splits it.
pub fn plain_lines(content: &[Inline]) -> Vec<String> {
    split_inline_lines(content)
        .iter()
        .map(|line| {
            let mut text = String::new();
            for inline in line {
                inline.plain_text(&mut text);
            }
            text
        })
        .collect()
}

/// Builds a preformatted inline run from source lines: [`normalize_preformatted`] over the lines
/// joined with `Inline::LineBreak`. Returns an empty run when every line is blank.
pub fn preformatted_inlines<S: AsRef<str>>(lines: &[S]) -> Vec<Inline> {
    let mut joined = Vec::with_capacity(lines.len() * 2);
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            joined.push(Inline::LineBreak);
        }
        joined.push(Inline::Text(line.as_ref().to_string()));
    }
    normalize_preformatted(joined)
}

/// Puts an inline run in the stored shape of a preformatted block, whatever produced it (an
/// importer, an edit, a replace):
///
/// - every CR LF, CR, and LF inside text becomes an `Inline::LineBreak`, and no line break stays
///   inside an emphasis or strong run (the run splits around it);
/// - tabs expand to [`TAB_STOP_COLUMNS`] stops, counting columns from the start of each line
///   across inlines;
/// - blank lines at the start and the end are dropped, so the run never starts or ends with a
///   line break;
/// - adjacent text merges and empty runs go.
///
/// Breaks inside a footnote stay in the footnote; its newlines become breaks there.
pub fn normalize_preformatted(content: Vec<Inline>) -> Vec<Inline> {
    let lines = trim_blank_edge_lines(split_inline_lines(&newlines_as_breaks(content)));
    let mut out = Vec::new();
    for (idx, line) in lines.into_iter().enumerate() {
        if idx > 0 {
            out.push(Inline::LineBreak);
        }
        out.extend(normalize_inlines(expand_line_tabs(line, &mut 0)));
    }
    out
}

/// `lines` without the blank lines (no visible text) at its start and its end.
pub fn trim_blank_edge_lines(mut lines: Vec<Vec<Inline>>) -> Vec<Vec<Inline>> {
    let Some(first) = lines.iter().position(|l| !is_blank_line(l)) else {
        return Vec::new();
    };
    let last = lines
        .iter()
        .rposition(|l| !is_blank_line(l))
        .unwrap_or(first);
    lines.truncate(last + 1);
    lines.drain(..first);
    lines
}

/// Whether a line holds only whitespace text, possibly styled.
fn is_blank_line(line: &[Inline]) -> bool {
    line.iter().all(|inline| inline.is_blank_on_line(None))
}

impl Inline {
    /// An edit can keep just part of a leaf or replace its text. Its ruby reading stays with it.
    pub(crate) fn is_blank_on_line(&self, edited_text: Option<&str>) -> bool {
        match self {
            Self::Text(s) | Self::Superscript(s) | Self::Subscript(s) => {
                edited_text.unwrap_or(s).trim().is_empty()
            }
            Self::Ruby { base, annotation } => {
                edited_text.unwrap_or(base).trim().is_empty() && annotation.trim().is_empty()
            }
            Self::Emphasis(children) | Self::Strong(children) => is_blank_line(children),
            Self::LineBreak => true,
            Self::Footnote(_) => false,
        }
    }
}

/// Whether a line-structured block (`Preformatted` / verse) contains at least one non-blank line
/// after edge-blank trimming. Shared between pagination estimation and Typst markup emission.
pub(crate) fn has_non_blank_line_content(content: &[Inline]) -> bool {
    !is_blank_line(content)
}

/// The lines of `text`, which CR LF, CR and LF end alike.
pub(crate) fn split_newlines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let line = text.split(['\r', '\n']).next().unwrap_or(text);
        let end = &text[line.len()..];
        rest = end.strip_prefix("\r\n").or_else(|| end.get(1..));
        Some(line)
    })
}

/// Every newline inside text, at any depth, as an `Inline::LineBreak` beside the text.
fn newlines_as_breaks(content: Vec<Inline>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(content.len());
    for inline in content {
        match inline {
            Inline::Text(text) if text.contains(['\n', '\r']) => {
                for (idx, piece) in split_newlines(&text).enumerate() {
                    if idx > 0 {
                        out.push(Inline::LineBreak);
                    }
                    if !piece.is_empty() {
                        out.push(Inline::Text(piece.to_string()));
                    }
                }
            }
            Inline::Emphasis(children) => out.push(Inline::Emphasis(newlines_as_breaks(children))),
            Inline::Strong(children) => out.push(Inline::Strong(newlines_as_breaks(children))),
            Inline::Footnote(children) => {
                out.push(Inline::Footnote(newlines_as_breaks(children)));
            }
            other => out.push(other),
        }
    }
    out
}

/// Expands the tabs of one line, `column` counting from the line start across inlines. A
/// footnote takes no column of the line; each of its own lines counts from zero.
fn expand_line_tabs(line: Vec<Inline>, column: &mut usize) -> Vec<Inline> {
    line.into_iter()
        .map(|inline| match inline {
            Inline::Text(text) => Inline::Text(expand_tabs_from(&text, column).into_owned()),
            Inline::Emphasis(children) => Inline::Emphasis(expand_line_tabs(children, column)),
            Inline::Strong(children) => Inline::Strong(expand_line_tabs(children, column)),
            Inline::Footnote(children) => {
                let mut note = Vec::with_capacity(children.len());
                for (idx, note_line) in split_inline_lines(&children).into_iter().enumerate() {
                    if idx > 0 {
                        note.push(Inline::LineBreak);
                    }
                    note.extend(expand_line_tabs(note_line, &mut 0));
                }
                Inline::Footnote(note)
            }
            other => {
                *column += match &other {
                    Inline::Superscript(s) | Inline::Subscript(s) => s.chars().count(),
                    Inline::Ruby { base, .. } => base.chars().count(),
                    _ => 0,
                };
                other
            }
        })
        .collect()
}

/// Columns the last line of `content` takes, as [`normalize_preformatted`] counts them: one per
/// character of text, superscript, subscript, and ruby base, none for a footnote. A streaming
/// importer that appends to `content` passes it on as the column where its next text starts.
pub fn last_line_columns(content: &[Inline]) -> usize {
    walk_last_line(content).0
}

/// Columns after the last line break of `content`, and whether a break ended the walk.
fn walk_last_line(content: &[Inline]) -> (usize, bool) {
    let mut columns = 0usize;
    for inline in content.iter().rev() {
        columns += match inline {
            Inline::LineBreak => return (columns, true),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                let (inner, broke) = walk_last_line(children);
                if broke {
                    return (columns + inner, true);
                }
                inner
            }
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => s.chars().count(),
            Inline::Ruby { base, .. } => base.chars().count(),
            Inline::Footnote(_) => 0,
        };
    }
    (columns, false)
}

/// [`last_line_columns`] for a run that a streaming importer keeps appending to: each measure
/// reads only what the run gained since the one before, so measuring after every appended
/// piece stays linear in the run. The run must only grow at its right edge between measures
/// (inlines pushed at any depth of its rightmost path, text appended to its rightmost text); a
/// line break may trim the text it ends. Anything else is detected where it can be and measured
/// whole.
#[derive(Debug, Default)]
pub struct LastLineMeasure {
    frontier: Option<Frontier>,
}

/// The right edge of a run at its last measure.
#[derive(Debug)]
struct Frontier {
    /// Lengths of the inline lists on the rightmost path, from the run down.
    lens: Vec<usize>,
    /// Bytes of the text that ended the rightmost path, 0 when it ended in no text.
    tail_bytes: usize,
    columns: usize,
}

impl LastLineMeasure {
    pub fn measure(&mut self, run: &[Inline]) -> usize {
        let columns = self
            .frontier
            .as_ref()
            .and_then(|f| {
                let (added, broke) = appended_columns(run, &f.lens, f.tail_bytes)?;
                Some(if broke { added } else { f.columns + added })
            })
            .unwrap_or_else(|| last_line_columns(run));
        let mut frontier = self.frontier.take().unwrap_or(Frontier {
            lens: Vec::new(),
            tail_bytes: 0,
            columns: 0,
        });
        frontier.lens.clear();
        frontier.tail_bytes = 0;
        frontier.columns = columns;
        let mut level = run;
        loop {
            frontier.lens.push(level.len());
            match level.last() {
                Some(Inline::Emphasis(children) | Inline::Strong(children)) => level = children,
                Some(Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s)) => {
                    frontier.tail_bytes = s.len();
                    break;
                }
                _ => break,
            }
        }
        self.frontier = Some(frontier);
        columns
    }
}

/// Columns that `content` gained right of the frontier `lens` / `tail_bytes` up to its end, and
/// whether a line break is among them (the columns then count from the last one). `None` when
/// `content` does not extend the frontier.
fn appended_columns(
    content: &[Inline],
    lens: &[usize],
    tail_bytes: usize,
) -> Option<(usize, bool)> {
    let (&len, deeper) = lens.split_first()?;
    let added = content.get(len..)?;
    let (columns, broke) = walk_last_line(added);
    if broke || len == 0 {
        return Some((columns, broke));
    }
    let (inner, broke) = match (&content[len - 1], deeper.is_empty()) {
        (Inline::Emphasis(children) | Inline::Strong(children), false) => {
            appended_columns(children, deeper, tail_bytes)?
        }
        (Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s), true) => {
            (s.get(tail_bytes..)?.chars().count(), false)
        }
        (Inline::Ruby { .. } | Inline::Footnote(_) | Inline::LineBreak, true)
            if tail_bytes == 0 =>
        {
            (0, false)
        }
        _ => return None,
    };
    Some((columns + inner, broke))
}

/// The column of the first tab stop after `column`.
pub fn next_tab_stop(column: usize) -> usize {
    (column / TAB_STOP_COLUMNS + 1) * TAB_STOP_COLUMNS
}

/// Expands tabs to spaces at [`TAB_STOP_COLUMNS`] stops, counting one column per `char`.
pub fn expand_tabs(line: &str) -> Cow<'_, str> {
    expand_tabs_from(line, &mut 0)
}

/// Bytes [`expand_tabs`] stores for `line`, counted without building it, so an importer can
/// charge the expansion before it allocates.
pub fn expanded_tabs_len(line: &str) -> usize {
    let mut column = 0usize;
    let mut bytes = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let stop = next_tab_stop(column);
            bytes += stop - column;
            column = stop;
        } else {
            bytes += ch.len_utf8();
            column += 1;
        }
    }
    bytes
}

/// [`expand_tabs`] for text that starts at `column` of its line; `column` ends past it.
pub(crate) fn expand_tabs_from<'a>(text: &'a str, column: &mut usize) -> Cow<'a, str> {
    if !text.contains('\t') {
        *column += text.chars().count();
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + TAB_STOP_COLUMNS);
    for ch in text.chars() {
        if ch == '\t' {
            let stop = next_tab_stop(*column);
            out.extend(std::iter::repeat_n(' ', stop - *column));
            *column = stop;
        } else {
            out.push(ch);
            *column += 1;
        }
    }
    Cow::Owned(out)
}

/// Plain text of a preformatted run: its lines joined with `\n`. It has the same length in
/// characters as the plain text of [`Inline::plain_text`], where each line break is a space.
pub fn preformatted_plain_text(content: &[Inline]) -> String {
    plain_lines(content).join("\n")
}

/// Normalizes a code language hint: the first whitespace-separated token, without the `{.`
/// that opens a pandoc attribute (`{.python}`), kept only when it fits
/// [`MAX_CODE_LANGUAGE_CHARS`] and every character is an ASCII letter or digit or one of
/// `+ # . _ -` (`c++`, `c#`, `objective-c`). Anything else drops the hint, so an export can
/// write a kept hint verbatim into a Markdown fence info string or an HTML class name.
pub fn code_language_hint(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?;
    let token = token
        .strip_prefix('{')
        .unwrap_or(token)
        .trim_start_matches('.')
        .trim_end_matches('}');
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '.' | '_' | '-');
    (!token.is_empty() && token.len() <= MAX_CODE_LANGUAGE_CHARS && token.chars().all(allowed))
        .then(|| token.to_string())
}

/// Reads a stored code language hint through [`code_language_hint`], so a hand-edited archive
/// cannot carry a value that an export would write unchecked.
pub(crate) fn deserialize_code_language<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<String> = serde::Deserialize::deserialize(deserializer)?;
    Ok(raw.as_deref().and_then(code_language_hint))
}

/// Display width of `text` in columns: East Asian Wide and Fullwidth characters count two,
/// combining marks zero, everything else one.
pub fn display_columns(text: &str) -> usize {
    text.chars()
        .map(|ch| match ch as u32 {
            0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
            0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x3FFFD => 2,
            _ => 1,
        })
        .sum()
}

/// Whether a line-broken paragraph is verse: it has at least two non-blank lines (see
/// [`split_inline_lines`]) and the median display width of its non-blank lines is at most
/// [`VERSE_MAX_MEDIAN_LINE_COLUMNS`]. Blank lines, at the edges or inside, never count, so one
/// line of prose that ends with a break stays prose. The typesetter sets verse line by line;
/// long line-broken prose keeps the prose rules.
pub fn is_verse_paragraph(content: &[Inline]) -> bool {
    if !splits_into_lines(content) {
        return false;
    }
    let mut widths: Vec<usize> = plain_lines(content)
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(display_columns)
        .collect();
    if widths.len() < 2 {
        return false;
    }
    widths.sort_unstable();
    let mid = widths.len() / 2;
    let median_x2 = if widths.len().is_multiple_of(2) {
        widths[mid - 1] + widths[mid]
    } else {
        widths[mid] * 2
    };
    median_x2 <= VERSE_MAX_MEDIAN_LINE_COLUMNS * 2
}

/// Whether [`split_inline_lines`] would give more than one line: a line break at the top level
/// or inside an emphasis or strong run.
fn splits_into_lines(content: &[Inline]) -> bool {
    content.iter().any(|inline| match inline {
        Inline::LineBreak => true,
        Inline::Emphasis(children) | Inline::Strong(children) => splits_into_lines(children),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_to_inlines(lines: &[String]) -> Vec<Inline> {
        let mut out = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                out.push(Inline::LineBreak);
            }
            if !l.is_empty() {
                out.push(Inline::Text(l.clone()));
            }
        }
        out
    }

    #[test]
    fn verse_rule_follows_the_median_line_width_for_narrow_and_wide_characters() {
        crate::testkit::run_seeded("verse_rule_median", 400, |_, rng| {
            let wide = rng.bool_pct(50);
            let (unit, unit_cols) = if wide { ('詩', 2) } else { ('a', 1) };
            let count = 2 + rng.range(7);
            let lines: Vec<String> = (0..count)
                .map(|_| {
                    let cols = 1 + rng.range(90);
                    std::iter::repeat_n(unit, cols.div_ceil(unit_cols)).collect()
                })
                .collect();
            let mut cols: Vec<usize> = lines.iter().map(|l| display_columns(l)).collect();
            cols.sort_unstable();
            let m = cols.len() / 2;
            let median_x2 = if cols.len().is_multiple_of(2) {
                cols[m - 1] + cols[m]
            } else {
                cols[m] * 2
            };
            assert_eq!(
                is_verse_paragraph(&lines_to_inlines(&lines)),
                median_x2 <= VERSE_MAX_MEDIAN_LINE_COLUMNS * 2,
                "widths {cols:?} (wide: {wide})"
            );
        });
    }

    #[test]
    fn verse_rule_needs_a_line_break_and_ignores_blank_lines() {
        let short = Inline::Text("A short line".into());
        assert!(!is_verse_paragraph(std::slice::from_ref(&short)));
        let with_blanks = vec![
            short.clone(),
            Inline::LineBreak,
            Inline::LineBreak,
            Inline::LineBreak,
            short.clone(),
        ];
        assert!(is_verse_paragraph(&with_blanks));
        let long = Inline::Text("x".repeat(VERSE_MAX_MEDIAN_LINE_COLUMNS + 1));
        assert!(!is_verse_paragraph(&[
            long.clone(),
            Inline::LineBreak,
            long
        ]));
    }

    /// One line of text, however many blank lines surround it (at the edges, inside styled
    /// runs, or whitespace only), is a paragraph of prose, never verse.
    #[test]
    fn a_paragraph_with_one_non_blank_line_is_never_verse() {
        crate::testkit::run_seeded("verse_one_line", 400, |_, rng| {
            let text = |s: &str| Inline::Text(s.into());
            let blank = |rng: &mut crate::testkit::SeededRng| -> Vec<Inline> {
                match rng.range(4) {
                    0 => vec![Inline::LineBreak],
                    1 => vec![text(" "), Inline::LineBreak],
                    2 => vec![Inline::Emphasis(vec![Inline::LineBreak])],
                    _ => vec![Inline::LineBreak, Inline::LineBreak],
                }
            };
            let mut content = Vec::new();
            for _ in 0..rng.range(3) {
                content.extend(blank(rng));
            }
            if rng.bool_pct(85) {
                let words = *rng.choose(&["\"Yes,\" she said.", "Hi", "紅樓", "a b c"]);
                content.push(if rng.bool_pct(30) {
                    Inline::Strong(vec![text(words)])
                } else {
                    text(words)
                });
            }
            for _ in 0..rng.range(3) {
                content.extend(blank(rng));
            }
            assert!(!is_verse_paragraph(&content), "{content:?}");
        });
    }

    fn has_break_in_styled_run(content: &[Inline]) -> bool {
        content.iter().any(|i| match i {
            Inline::Emphasis(c) | Inline::Strong(c) => {
                c.iter().any(|x| matches!(x, Inline::LineBreak)) || has_break_in_styled_run(c)
            }
            _ => false,
        })
    }

    fn text_has_raw_whitespace(content: &[Inline]) -> bool {
        content.iter().any(|i| match i {
            Inline::Text(s) => s.contains(['\t', '\r', '\n']),
            Inline::Emphasis(c) | Inline::Strong(c) | Inline::Footnote(c) => {
                text_has_raw_whitespace(c)
            }
            _ => false,
        })
    }

    /// Whatever text, tabs, newlines (LF, CR LF, CR), breaks, and styled runs a preformatted
    /// run arrives with, the stored run has no tab or newline in any text, no break at either
    /// end or inside a styled run, and the lines a reader expects: the text read with every
    /// newline and break as a line end, each line's tabs expanded from its own start across
    /// inlines, blank edge lines dropped. Normalizing twice changes nothing.
    #[test]
    fn preformatted_normalization_gives_the_stored_shape_and_the_expected_lines() {
        const PIECES: &[&str] = &[
            "a",
            "if (a < b)",
            "\t",
            "  ",
            "\n",
            "\r\n",
            "\r",
            "x\ty",
            "\t\tz",
            "&",
            " ",
        ];
        fn piece_run(rng: &mut crate::testkit::SeededRng, depth: usize) -> Vec<Inline> {
            let mut out = Vec::new();
            for _ in 0..1 + rng.range(4) {
                match rng.range(10) {
                    0 | 1 => out.push(Inline::LineBreak),
                    2 if depth < 2 => out.push(Inline::Emphasis(piece_run(rng, depth + 1))),
                    3 if depth < 2 => out.push(Inline::Strong(piece_run(rng, depth + 1))),
                    _ => out.push(Inline::Text((*rng.choose(PIECES)).to_string())),
                }
            }
            out
        }
        fn source_text(content: &[Inline], out: &mut String) {
            for i in content {
                match i {
                    Inline::Text(s) => out.push_str(&s.replace("\r\n", "\n").replace('\r', "\n")),
                    Inline::LineBreak => out.push('\n'),
                    Inline::Emphasis(c) | Inline::Strong(c) => source_text(c, out),
                    _ => unreachable!("not generated"),
                }
            }
        }
        crate::testkit::run_seeded("preformatted_normalize", 600, |_, rng| {
            let input = piece_run(rng, 0);
            let mut source = String::new();
            source_text(&input, &mut source);
            let mut want: Vec<String> = source
                .split('\n')
                .map(|l| expand_tabs(l).into_owned())
                .collect();
            while want.first().is_some_and(|l| l.trim().is_empty()) {
                want.remove(0);
            }
            while want.last().is_some_and(|l| l.trim().is_empty()) {
                want.pop();
            }

            let got = normalize_preformatted(input.clone());
            let ctx = format!("{input:?} -> {got:?}");
            assert!(!text_has_raw_whitespace(&got), "{ctx}");
            assert!(!matches!(got.first(), Some(Inline::LineBreak)), "{ctx}");
            assert!(!matches!(got.last(), Some(Inline::LineBreak)), "{ctx}");
            assert!(!has_break_in_styled_run(&got), "{ctx}");
            if want.is_empty() {
                assert!(got.is_empty(), "{ctx}");
            } else {
                assert_eq!(plain_lines(&got), want, "{ctx}");
            }
            assert_eq!(normalize_preformatted(got.clone()), got, "{ctx}");
            assert_eq!(preformatted_plain_text(&got), want.join("\n"), "{ctx}");
        });
    }

    /// Whatever a run gains at its right edge between measures (inlines pushed at any depth of
    /// its rightmost path, text appended to its rightmost text, a line break that trims the
    /// spaces it ends), the incremental measure equals measuring the whole run.
    #[test]
    fn incremental_last_line_measure_equals_a_whole_run_measure() {
        fn rightmost_list(run: &mut Vec<Inline>) -> &mut Vec<Inline> {
            match run.last() {
                Some(Inline::Emphasis(_) | Inline::Strong(_)) => match run.last_mut() {
                    Some(Inline::Emphasis(children) | Inline::Strong(children)) => {
                        rightmost_list(children)
                    }
                    _ => unreachable!("matched above"),
                },
                _ => run,
            }
        }
        crate::testkit::run_seeded("last_line_measure", 400, |_, rng| {
            let mut run: Vec<Inline> = Vec::new();
            let mut measure = LastLineMeasure::default();
            for _ in 0..rng.range(60) {
                let word =
                    (*rng.choose(&["a", "bc", "\u{a0}\u{a0}", "é漢", "x  ", " "])).to_string();
                let text = Inline::Text(word.clone());
                match rng.range(9) {
                    0 => run.push(text),
                    1 => {
                        if let Some(Inline::Text(last)) = run.last_mut() {
                            last.truncate(last.trim_end_matches(' ').len());
                        }
                        run.push(Inline::LineBreak);
                    }
                    2 => match rightmost_list(&mut run).last_mut() {
                        Some(Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s)) => {
                            s.push_str(&word);
                        }
                        _ => rightmost_list(&mut run).push(text),
                    },
                    3 => run.push(Inline::Strong(vec![Inline::Emphasis(vec![text])])),
                    4 => run.push(Inline::Emphasis(vec![text])),
                    5 => {
                        let child = if rng.bool_pct(20) {
                            Inline::LineBreak
                        } else if rng.bool_pct(50) {
                            Inline::Emphasis(vec![text])
                        } else {
                            text
                        };
                        rightmost_list(&mut run).push(child);
                    }
                    6 => run.push(Inline::Superscript(word)),
                    7 => run.push(Inline::Footnote(vec![text])),
                    _ => run.push(Inline::Ruby {
                        base: word,
                        annotation: "r".into(),
                    }),
                }
                if rng.bool_pct(10) {
                    run.clear();
                    measure = LastLineMeasure::default();
                }
                if rng.bool_pct(60) {
                    assert_eq!(measure.measure(&run), last_line_columns(&run), "{run:?}");
                }
            }
        });
    }

    #[test]
    fn last_line_columns_is_where_a_whole_line_read_puts_the_next_tab() {
        let text = |s: &str| Inline::Text(s.into());
        let run = vec![
            text("zz"),
            Inline::LineBreak,
            text("ab"),
            Inline::Strong(vec![text("c"), Inline::Superscript("2".into())]),
        ];
        assert_eq!(last_line_columns(&run), 4);
        let mut whole = run.clone();
        whole.push(text("\tx"));
        let lines = plain_lines(&normalize_preformatted(whole));
        assert_eq!(
            lines[1].find('x'),
            Some(next_tab_stop(last_line_columns(&run)))
        );
        assert_eq!(
            last_line_columns(&[Inline::Emphasis(vec![
                text("a"),
                Inline::LineBreak,
                text("bc")
            ])]),
            2
        );
    }

    #[test]
    fn line_splitting_carries_styling_onto_every_line_a_styled_run_spans() {
        let text = |s: &str| Inline::Text(s.into());
        let content = vec![
            text("a "),
            Inline::Emphasis(vec![
                text("b"),
                Inline::LineBreak,
                Inline::Strong(vec![text("c"), Inline::LineBreak]),
                Inline::LineBreak,
            ]),
            Inline::Footnote(vec![text("n"), Inline::LineBreak, text("m")]),
            text("d"),
        ];
        let lines = split_inline_lines(&content);
        assert_eq!(
            lines,
            vec![
                vec![text("a "), Inline::Emphasis(vec![text("b")])],
                vec![Inline::Emphasis(vec![Inline::Strong(vec![text("c")])])],
                vec![],
                vec![
                    Inline::Footnote(vec![text("n"), Inline::LineBreak, text("m")]),
                    text("d")
                ],
            ]
        );
        let breaks = |c: &[Inline]| -> usize {
            fn count(c: &[Inline]) -> usize {
                c.iter()
                    .map(|i| match i {
                        Inline::LineBreak => 1,
                        Inline::Emphasis(ch) | Inline::Strong(ch) => count(ch),
                        _ => 0,
                    })
                    .sum()
            }
            count(c)
        };
        assert_eq!(lines.len(), breaks(&content) + 1);
        assert!(is_verse_paragraph(&[Inline::Emphasis(vec![
            text("Short"),
            Inline::LineBreak,
            text("lines"),
        ])]));
    }

    #[test]
    fn wide_characters_count_two_columns() {
        assert_eq!(display_columns("abc"), 3);
        assert_eq!(display_columns("紅樓夢"), 6);
        assert_eq!(display_columns("ＡＢ"), 4);
        assert_eq!(display_columns("e\u{0301}"), 1);
    }

    #[test]
    fn tab_expansion_lands_on_every_eighth_column() {
        for prefix in 0..20usize {
            let line = format!("{}\tx", "a".repeat(prefix));
            let expanded = expand_tabs(&line);
            for counted in [line.as_str(), &format!("é{line}\t紅\t"), "\t\t", "plain"] {
                assert_eq!(
                    expanded_tabs_len(counted),
                    expand_tabs(counted).len(),
                    "{counted:?}"
                );
            }
            let x_col = expanded.chars().position(|c| c == 'x').unwrap();
            assert_eq!(x_col % TAB_STOP_COLUMNS, 0, "{line:?}");
            assert!(x_col > prefix && x_col <= prefix + TAB_STOP_COLUMNS);
        }
    }

    #[test]
    fn preformatted_inlines_trim_only_outer_blank_lines() {
        let built = preformatted_inlines(&["", "  ", "  a", "", "b  ", " "]);
        assert_eq!(plain_lines(&built), vec!["  a", "", "b  "]);
        assert!(preformatted_inlines(&["", " "]).is_empty());
    }

    /// A kept hint is always safe to write verbatim into a fence info string or a class name:
    /// whatever a hand-edited archive holds, it has no whitespace, backtick, quote, angle
    /// bracket, or ampersand, and fits the bound. Loading a block applies the same rule.
    #[test]
    fn language_hints_from_hostile_values_are_dropped_or_safe() {
        const PARTS: &[&str] = &[
            "py", "\n", "x", "`", "```", " ", "\"", "'", "<", ">", "&", "\r", "c++", "{.", "}",
            "\t", "-", "é", "\u{0}",
        ];
        crate::testkit::run_seeded("language_hint_hostile", 600, |_, rng| {
            let mut raw = String::new();
            for _ in 0..rng.range(8) {
                raw.push_str(rng.choose(PARTS));
            }
            if rng.bool_pct(10) {
                raw.push_str(&"r".repeat(MAX_CODE_LANGUAGE_CHARS + rng.range(3)));
            }
            let hint = code_language_hint(&raw);
            if let Some(h) = &hint {
                assert!(
                    !h.is_empty() && h.len() <= MAX_CODE_LANGUAGE_CHARS,
                    "{raw:?}"
                );
                assert!(
                    h.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "+#._-".contains(c)),
                    "{raw:?} -> {h:?}"
                );
                assert_eq!(
                    code_language_hint(h).as_ref(),
                    Some(h),
                    "a kept hint is stable"
                );
            }
            let json = serde_json::json!({
                "type": "preformatted",
                "data": { "content": [{ "type": "text", "data": "x" }], "language": raw }
            });
            let block: crate::model::Block = serde_json::from_value(json).expect("loads");
            let crate::model::Block::Preformatted { language, .. } = block else {
                panic!("kind kept");
            };
            assert_eq!(language, hint, "{raw:?}");
        });
    }

    #[test]
    fn language_hint_keeps_one_bounded_token() {
        assert_eq!(
            code_language_hint(" rust {.numberLines}"),
            Some("rust".into())
        );
        assert_eq!(code_language_hint("   "), None);
        assert_eq!(
            code_language_hint(&"x".repeat(MAX_CODE_LANGUAGE_CHARS + 1)),
            None
        );
    }
}
