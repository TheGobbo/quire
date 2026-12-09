//! Text under a preserving CSS `white-space`: how one line of it is shaped, and the newlines
//! and indentation that wait for the next visible text.
//!
//! Kept spaces become no-break spaces (U+00A0). The typesetter treats an ordinary space as a
//! word gap that may collapse or stretch, and it drops one at the start of a line, so only a
//! no-break space keeps the indentation and the alignment runs of preformatted text.

use std::borrow::Cow;

use quire_core::importer::ImportError;
use quire_core::model::Inline;

use crate::css::WhiteSpace;

/// Columns between tab stops: the CSS initial `tab-size`.
const TAB_SIZE: usize = 8;

/// Newlines and line-start indentation seen since the last visible text of the run.
#[derive(Default)]
pub(super) struct PendingLine {
    /// Capped at 2: one newline breaks the line, two or more end the paragraph.
    pub(super) newlines: u8,
    /// Columns of indentation on the line the newlines opened.
    pub(super) indent: usize,
}

impl PendingLine {
    pub(super) fn newline(&mut self) {
        self.newlines = (self.newlines + 1).min(2);
        self.indent = 0;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.newlines == 0 && self.indent == 0
    }

    /// The no-break spaces that open the line. [`shape_line`] charged their bytes.
    pub(super) fn indent_text(&self) -> String {
        "\u{a0}".repeat(self.indent)
    }
}

/// One line piece of preserved text, shaped.
pub(super) struct ShapedLine {
    /// Columns of whitespace that open the line, when the piece starts a line.
    pub(super) indent: usize,
    pub(super) text: String,
}

/// `txt` with every CR LF pair and lone CR read as LF, as HTML normalizes newlines.
pub(super) fn normalize_newlines(txt: &str) -> Cow<'_, str> {
    if txt.contains('\r') {
        Cow::Owned(txt.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(txt)
    }
}

/// HTML collapsible whitespace other than the newline.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\x0C')
}

/// Shapes `piece`, text with no newline in it. `line_start`: nothing precedes it on its line.
/// `last`: no newline follows it in its text node, so its trailing whitespace may separate it
/// from the next inline element.
///
/// The caller charged the bytes of `piece`. Expanding whitespace into no-break spaces (two bytes
/// each, one per column a tab reaches) stores more than that, so `charge` is called with every
/// byte the shaped line stores beyond the piece, including the indentation that
/// [`PendingLine::indent_text`] stores later, before those bytes are allocated.
pub(super) fn shape_line(
    piece: &str,
    mode: WhiteSpace,
    line_start: bool,
    last: bool,
    charge: &mut impl FnMut(usize) -> Result<(), ImportError>,
) -> Result<ShapedLine, ImportError> {
    let body = if last {
        piece
    } else {
        piece.trim_end_matches(is_space)
    };
    if mode != WhiteSpace::Preserve {
        let body = if line_start {
            body.trim_start_matches(is_space)
        } else {
            body
        };
        let mut text = String::with_capacity(body.len());
        for c in body.chars() {
            if !is_space(c) {
                text.push(c);
            } else if !text.ends_with(' ') {
                text.push(' ');
            }
        }
        return Ok(ShapedLine { indent: 0, text });
    }
    let nbsp_len = '\u{a0}'.len_utf8();
    let mut column = 0usize;
    let mut chars = body.chars().peekable();
    if line_start {
        let mut raw = 0usize;
        while let Some(&c) = chars.peek().filter(|&&c| is_space(c)) {
            column = advance(column, c);
            raw += c.len_utf8();
            chars.next();
        }
        charge((column * nbsp_len).saturating_sub(raw))?;
    }
    let indent = column;
    let mut text = String::with_capacity(body.len());
    while let Some(c) = chars.next() {
        if !is_space(c) {
            text.push(c);
            column += 1;
            continue;
        }
        let start = column;
        let mut raw = c.len_utf8();
        column = advance(column, c);
        while let Some(&c) = chars.peek().filter(|&&c| is_space(c)) {
            column = advance(column, c);
            raw += c.len_utf8();
            chars.next();
        }
        // The last column of a run stays an ordinary space, where the line may wrap.
        let nbsp_columns = column - start - 1;
        charge((nbsp_columns * nbsp_len + 1).saturating_sub(raw))?;
        for _ in 0..nbsp_columns {
            text.push('\u{a0}');
        }
        text.push(' ');
    }
    Ok(ShapedLine { indent, text })
}

fn advance(column: usize, c: char) -> usize {
    if c == '\t' {
        (column / TAB_SIZE + 1) * TAB_SIZE
    } else {
        column + 1
    }
}

/// Whether the current line of `run` holds anything a newline could end: it is not empty and
/// does not end with a line break or blank text.
pub(super) fn line_has_content(run: &[Inline]) -> bool {
    match run.last() {
        None | Some(Inline::LineBreak) => false,
        Some(Inline::Text(s)) => !s.trim().is_empty(),
        Some(_) => true,
    }
}

/// `normalize_inlines` for a preformatted paragraph: the no-break spaces that indent its first
/// line stay.
pub(super) fn normalize_preformatted(mut inlines: Vec<Inline>) -> Vec<Inline> {
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        *first = first
            .trim_start_matches(|c: char| c.is_whitespace() && c != '\u{a0}')
            .to_string();
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        *last = last.trim_end().to_string();
    }
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
    inlines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaping never loses or adds a visible character, and a preserving mode keeps the width
    /// of every whitespace run: tabs reach the next tab stop, and every column but a run's last
    /// is a no-break space. The bytes the shaped line stores, its indentation included, never
    /// exceed the piece's own bytes plus what it charged, and match them exactly when no
    /// trailing whitespace is dropped.
    #[test]
    fn shaping_keeps_visible_text_and_preserved_widths_and_charges_every_stored_byte() {
        let pieces = [
            "",
            "word",
            "  two  spaces  ",
            "\tx\ty",
            "a\t\tb",
            "   ",
            " \u{a0}lead",
            "\t\t\t",
            "x\x0C\ty\t",
        ];
        for piece in pieces {
            for mode in [WhiteSpace::PreserveBreaks, WhiteSpace::Preserve] {
                for line_start in [false, true] {
                    for last in [false, true] {
                        let mut charged = 0usize;
                        let line = shape_line(piece, mode, line_start, last, &mut |n| {
                            charged += n;
                            Ok(())
                        })
                        .unwrap();
                        let visible =
                            |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                        assert_eq!(visible(&line.text), visible(piece), "{piece:?} {mode:?}");
                        assert!(!line.text.contains('\t'), "{piece:?} {mode:?}");
                        let pending = PendingLine {
                            newlines: 0,
                            indent: line.indent,
                        };
                        let stored = line.text.len() + pending.indent_text().len();
                        let ctx = format!("{piece:?} {mode:?} start={line_start} last={last}");
                        assert!(stored <= piece.len() + charged, "{ctx}");
                        if mode == WhiteSpace::Preserve && last {
                            assert_eq!(stored, piece.len() + charged, "{ctx}");
                        }
                        if mode == WhiteSpace::PreserveBreaks {
                            assert_eq!(line.indent, 0);
                            assert_eq!(charged, 0, "{ctx}");
                            assert!(!line.text.contains("  "), "{piece:?}");
                        }
                    }
                }
            }
        }
        let mut no_charge = |_| Ok(());
        let code = shape_line(
            "\tif  x:",
            WhiteSpace::Preserve,
            true,
            false,
            &mut no_charge,
        )
        .unwrap();
        assert_eq!(code.indent, TAB_SIZE);
        assert_eq!(code.text, "if\u{a0} x:");
        let aligned =
            shape_line("ab\tc", WhiteSpace::Preserve, false, true, &mut no_charge).unwrap();
        assert_eq!(aligned.text.chars().count(), TAB_SIZE + 1);
    }
}
