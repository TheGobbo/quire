use unicode_normalization::char::canonical_combining_class;

use crate::importer::postprocess::is_collapsible_ws;
use crate::model::{Inline, is_unspaced_char};

#[derive(Clone, Copy, PartialEq, Eq)]
enum WsState {
    /// Start of block/container or immediately after `#linebreak()`: drop collapsible whitespace.
    AtStart,
    /// Immediately after visible content: collapsible whitespace transitions to `PendingSpace`.
    AfterContent,
    /// Collapsible whitespace seen after content; flush one `' '` before the next visible non-break
    /// item, or drop if the container ends or `#linebreak()` occurs.
    PendingSpace,
    /// One `' '` was just flushed right before opening an inline wrapper (`#emph[`/`#strong[`):
    /// any leading collapsible whitespace inside the wrapper is dropped so spaces never double.
    JustEmittedSpace,
}

/// Where the emitter adds line break opportunities that Typst's own line breaking lacks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrap {
    /// None: the text breaks only where Typst finds an opportunity.
    Off,
    /// `\u{200B}` inside overly long runs of prose (URLs, hashes, unspaced emphasis).
    Prose,
}

/// A zero-width box: Typst may break a line after it, and unlike `\u{200B}` it writes nothing
/// into the PDF text, so copied code keeps its exact characters.
const CODE_BREAK: &str = "#box(width: 0pt)";

/// Typst function that prints a run of code which may be too long for a line: it measures the
/// run in the font that sets it and, only when the run is wider than a line, lets it break at
/// underscore or [`CODE_FIT_PIECE`]-cluster boundaries so it fills each line it crosses instead
/// of running past the margin. Defined by the line block that uses it.
pub(super) const CODE_FIT_BINDING: &str = "quire-fit-run";

/// Extended grapheme clusters between the break opportunities of an unpunctuated run too wide
/// for any line.
const CODE_FIT_PIECE: usize = 8;

/// Maximum distinct fit-checked stretch entries forwarded to `quire-turnover` per line so a
/// pathological line stays O(1) in Typst `measure()` calls while avoiding stretch masking.
const MAX_FIT_CANDIDATES: usize = 6;

/// One emitted line of code: the candidate unbroken stretches for `quire-turnover`, the first
/// unbroken stretch on line 1 (to guard deep `\u{00A0}` indents against column overflow), and
/// whether any run went through [`CODE_FIT_BINDING`].
pub(super) struct CodeLine {
    pub(super) unbroken_exprs: Vec<String>,
    pub(super) lead_expr: Option<String>,
    pub(super) lead_piece_expr: Option<String>,
    pub(super) checks_fit: bool,
}

struct InlineEmitState {
    wrap: Wrap,
    run_len: usize,
    token_is_non_word: bool,
    last_char: Option<char>,
    ws: WsState,
}

impl InlineEmitState {
    fn new(wrap: Wrap) -> Self {
        Self {
            wrap,
            run_len: 0,
            token_is_non_word: false,
            last_char: None,
            ws: WsState::AtStart,
        }
    }

    /// A break opportunity: a space or an inline that ends the run.
    fn reset_run(&mut self) {
        self.run_len = 0;
        self.token_is_non_word = false;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineLeadKind {
    Empty,
    WhitespaceOnly,
    LineBreak,
    Visible,
}

fn has_non_collapsible(s: &str) -> bool {
    s.chars().any(|c| !is_collapsible_ws(c))
}

fn classify_inlines_lead(inlines: &[Inline]) -> InlineLeadKind {
    let mut saw_ws = false;
    for inline in inlines {
        let kind = match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                if has_non_collapsible(s) {
                    InlineLeadKind::Visible
                } else if !s.is_empty() {
                    InlineLeadKind::WhitespaceOnly
                } else {
                    InlineLeadKind::Empty
                }
            }
            Inline::Ruby { base, annotation } => {
                if has_non_collapsible(base) || has_non_collapsible(annotation) {
                    InlineLeadKind::Visible
                } else if !base.is_empty() || !annotation.is_empty() {
                    InlineLeadKind::WhitespaceOnly
                } else {
                    InlineLeadKind::Empty
                }
            }
            Inline::Footnote(_) => InlineLeadKind::Visible,
            Inline::LineBreak => InlineLeadKind::LineBreak,
            Inline::Emphasis(children) | Inline::Strong(children) => {
                classify_inlines_lead(children)
            }
        };
        match kind {
            InlineLeadKind::Empty => {}
            InlineLeadKind::WhitespaceOnly => saw_ws = true,
            InlineLeadKind::LineBreak => return InlineLeadKind::LineBreak,
            InlineLeadKind::Visible => return InlineLeadKind::Visible,
        }
    }
    if saw_ws {
        InlineLeadKind::WhitespaceOnly
    } else {
        InlineLeadKind::Empty
    }
}

fn first_non_empty_char(inlines: &[Inline]) -> Option<char> {
    for inline in inlines {
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                if let Some(ch) = s.chars().next() {
                    return Some(ch);
                }
            }
            Inline::Ruby { base, .. } => {
                if let Some(ch) = base.chars().next() {
                    return Some(ch);
                }
            }
            Inline::Emphasis(children) | Inline::Strong(children) => {
                if let Some(ch) = first_non_empty_char(children) {
                    return Some(ch);
                }
            }
            Inline::Footnote(_) | Inline::LineBreak => return None,
        }
    }
    None
}

fn is_no_break_before_punct(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '”' | '’' | '»' | '…'
    )
}

/// Prose punctuation that may appear attached to a natural-language word without marking the
/// token as a technical non-word run (URL, path, hash, or code identifier).
fn is_prose_word_punct(ch: char) -> bool {
    matches!(
        ch,
        '\'' | '’'
            | '‘'
            | '"'
            | '“'
            | '”'
            | '«'
            | '»'
            | '„'
            | '('
            | ')'
            | '['
            | ']'
            | ','
            | ';'
            | '!'
            | '¡'
            | '¿'
            | '-'
            | '\u{2010}'
            | '–'
            | '—'
            | '…'
            | '\u{00AD}'
    )
}

pub(super) fn emit_inlines(out: &mut String, inlines: &[Inline]) {
    let mut state = InlineEmitState::new(Wrap::Prose);
    emit_inlines_with_state(out, inlines, &mut state);
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct CodeStyle {
    emph: bool,
    strong: bool,
    sup: bool,
    sub: bool,
}

impl CodeStyle {
    const PLAIN: Self = Self {
        emph: false,
        strong: false,
        sup: false,
        sub: false,
    };

    fn is_plain(self) -> bool {
        self == Self::PLAIN
    }
}

enum CodeUnit<'a> {
    Cluster { text: &'a str, style: CodeStyle },
    Space,
    Opaque(&'a Inline),
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

fn is_hangul_l(ch: char) -> bool {
    matches!(ch as u32, 0x1100..=0x115F | 0xA960..=0xA97C)
}

fn is_hangul_v(ch: char) -> bool {
    matches!(ch as u32, 0x1160..=0x11A7 | 0xD7B0..=0xD7C6)
}

fn is_hangul_t(ch: char) -> bool {
    matches!(ch as u32, 0x11A8..=0x11FF | 0xD7CB..=0xD7FB)
}

fn is_hangul_lv(ch: char) -> bool {
    let cp = ch as u32;
    (0xAC00..=0xD7A3).contains(&cp) && (cp - 0xAC00).is_multiple_of(28)
}

fn is_hangul_lvt(ch: char) -> bool {
    let cp = ch as u32;
    (0xAC00..=0xD7A3).contains(&cp) && !(cp - 0xAC00).is_multiple_of(28)
}

/// Returns `true` for Unicode grapheme-extending marks, variation selectors, ZWJ/ZWNJ, and emoji
/// modifiers without pulling in an external segmentation crate.
fn is_grapheme_extend(ch: char) -> bool {
    if ch.is_ascii() {
        return false;
    }
    if canonical_combining_class(ch) > 0 {
        return true;
    }
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0981..=0x0983
            | 0x09BC
            | 0x09BE..=0x09C4
            | 0x09C7..=0x09C8
            | 0x09CB..=0x09CD
            | 0x09D7
            | 0x09E2..=0x09E3
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200C
            | 0x200D
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
    )
}

pub(super) fn continues_grapheme(prev: char, ch: char) -> bool {
    prev == '\u{200D}'
        || is_grapheme_extend(ch)
        || (is_hangul_l(prev)
            && (is_hangul_l(ch) || is_hangul_v(ch) || is_hangul_lv(ch) || is_hangul_lvt(ch)))
        || ((is_hangul_lv(prev) || is_hangul_v(prev)) && (is_hangul_v(ch) || is_hangul_t(ch)))
        || ((is_hangul_lvt(prev) || is_hangul_t(prev)) && is_hangul_t(ch))
}

/// Splits the next Unicode extended grapheme cluster from a non-empty `s`, returning
/// `(cluster, rest)` in O(cluster_len) with zero heap allocations.
pub(super) fn next_grapheme_cluster(s: &str) -> (&str, &str) {
    let mut iter = s.char_indices();
    let Some((_, first)) = iter.next() else {
        return ("", "");
    };
    let mut end = first.len_utf8();
    let mut prev = first;
    if first == '\r' {
        if let Some((_, '\n')) = iter.next() {
            end += 1;
        }
        return (&s[..end], &s[end..]);
    }
    if is_regional_indicator(first) {
        if let Some((_, next)) = iter.next()
            && is_regional_indicator(next)
        {
            end += next.len_utf8();
        }
        return (&s[..end], &s[end..]);
    }
    for (idx, ch) in iter {
        if !continues_grapheme(prev, ch) {
            break;
        }
        end = idx + ch.len_utf8();
        prev = ch;
    }
    (&s[..end], &s[end..])
}

/// Flattens one preformatted line's inline tree into styled grapheme clusters and normalized
/// space boundaries in a single O(n) walk, so overlong-run fit checks and punctuation breaks
/// operate uniformly across adjacent inline boundaries.
fn flatten_code_units<'a>(
    inlines: &'a [Inline],
    style: CodeStyle,
    ws: &mut WsState,
    out: &mut Vec<CodeUnit<'a>>,
) {
    let push_text = |s: &'a str, st: CodeStyle, ws: &mut WsState, out: &mut Vec<CodeUnit<'a>>| {
        let mut rest = s;
        while !rest.is_empty() {
            let (cluster, tail) = next_grapheme_cluster(rest);
            rest = tail;
            if cluster.chars().all(is_collapsible_ws) {
                if *ws == WsState::AfterContent {
                    *ws = WsState::PendingSpace;
                }
                continue;
            }
            if *ws == WsState::PendingSpace {
                out.push(CodeUnit::Space);
            }
            out.push(CodeUnit::Cluster {
                text: cluster,
                style: st,
            });
            *ws = WsState::AfterContent;
        }
    };

    for inline in inlines {
        match inline {
            Inline::Text(s) => push_text(s, style, ws, out),
            Inline::Emphasis(children) => {
                let mut child_style = style;
                child_style.emph = true;
                flatten_code_units(children, child_style, ws, out);
            }
            Inline::Strong(children) => {
                let mut child_style = style;
                child_style.strong = true;
                flatten_code_units(children, child_style, ws, out);
            }
            Inline::Superscript(s) => {
                let mut child_style = style;
                child_style.sup = true;
                push_text(s, child_style, ws, out);
            }
            Inline::Subscript(s) => {
                let mut child_style = style;
                child_style.sub = true;
                push_text(s, child_style, ws, out);
            }
            Inline::Ruby { base, annotation } => {
                if !has_non_collapsible(base) && !has_non_collapsible(annotation) {
                    if (!base.is_empty() || !annotation.is_empty()) && *ws == WsState::AfterContent
                    {
                        *ws = WsState::PendingSpace;
                    }
                    continue;
                }
                if *ws == WsState::PendingSpace {
                    out.push(CodeUnit::Space);
                }
                out.push(CodeUnit::Opaque(inline));
                *ws = WsState::AfterContent;
            }
            Inline::Footnote(_) => {
                if *ws == WsState::PendingSpace {
                    out.push(CodeUnit::Space);
                }
                out.push(CodeUnit::Opaque(inline));
                *ws = WsState::AfterContent;
            }
            Inline::LineBreak => {
                out.push(CodeUnit::Opaque(inline));
                *ws = WsState::AtStart;
            }
        }
    }
}

/// Emits one line of preformatted text. A name or number never splits inside itself unless it is
/// wider than any line (a stretch longer than `fit_check_chars` is measured by
/// [`CODE_FIT_BINDING`]), and the added break opportunities write nothing into the PDF text (see
/// [`code_breaks_between`]).
pub(super) fn emit_code_inlines(
    out: &mut String,
    inlines: &[Inline],
    fit_check_chars: usize,
) -> CodeLine {
    let fit_check_chars = fit_check_chars.max(1);
    let mut units: Vec<CodeUnit<'_>> = Vec::new();
    let mut ws = WsState::AtStart;
    flatten_code_units(inlines, CodeStyle::PLAIN, &mut ws, &mut units);

    let mut pending_plain_lit = String::new();
    let mut pending_space = false;
    let mut checks_fit = false;

    let mut longest_fixed_range: Option<(usize, usize)> = None;
    let mut longest_fixed_clusters = 0usize;
    let mut fit_candidates: Vec<(String, String)> = Vec::new();
    let mut fit_seen_shapes: Vec<(usize, usize)> = Vec::new();
    let mut lead_expr: Option<String> = None;
    let mut lead_piece_expr: Option<String> = None;
    let mut seen_any_content = false;

    let flush_plain = |out: &mut String, lit: &mut String, space: &mut bool| {
        if !lit.is_empty() {
            if *space {
                out.push(' ');
                *space = false;
            }
            out.push_str("#\"");
            out.push_str(lit);
            out.push_str("\";");
            lit.clear();
        }
    };

    let mut idx = 0usize;
    while idx < units.len() {
        match units[idx] {
            CodeUnit::Space => {
                if !pending_plain_lit.is_empty() {
                    pending_plain_lit.push(' ');
                } else if seen_any_content {
                    pending_space = true;
                }
                idx += 1;
            }
            CodeUnit::Opaque(inline) => {
                flush_plain(out, &mut pending_plain_lit, &mut pending_space);
                if pending_space && !matches!(inline, Inline::LineBreak) {
                    out.push(' ');
                    pending_space = false;
                }
                let mut opaque_state = InlineEmitState::new(Wrap::Prose);
                emit_inlines_with_state(out, std::slice::from_ref(inline), &mut opaque_state);
                seen_any_content = true;
                idx += 1;
            }
            CodeUnit::Cluster { .. } => {
                // Collect contiguous cluster run up to the next Space or Opaque unit.
                let run_start = idx;
                while idx < units.len() && matches!(units[idx], CodeUnit::Cluster { .. }) {
                    idx += 1;
                }
                let run_end = idx;

                // Split this contiguous run into unbroken stretches at `code_breaks_between`.
                let mut stretch_start = run_start;
                let mut prev_prev: Option<char> = None;
                let mut prev: Option<char> = None;
                for pos in run_start..=run_end {
                    let is_break = if pos == run_end {
                        true
                    } else if let CodeUnit::Cluster { text, .. } = units[pos] {
                        let next_ch = text.chars().next();
                        prev.is_some_and(|p| {
                            next_ch.is_some_and(|n| code_breaks_between(prev_prev, p, n))
                        })
                    } else {
                        false
                    };

                    if is_break && pos > stretch_start {
                        if stretch_start > run_start {
                            flush_plain(out, &mut pending_plain_lit, &mut pending_space);
                            out.push_str(CODE_BREAK);
                        }
                        let stretch = &units[stretch_start..pos];
                        let stretch_clusters = stretch.len();
                        let is_first = !seen_any_content;
                        seen_any_content = true;

                        if stretch_clusters > fit_check_chars {
                            flush_plain(out, &mut pending_plain_lit, &mut pending_space);
                            if pending_space {
                                out.push(' ');
                                pending_space = false;
                            }
                            let pieces = split_fit_checked_pieces(stretch, fit_check_chars);
                            let all_plain = stretch_is_all_plain(stretch);
                            emit_fit_checked_pieces(out, &pieces, all_plain);
                            checks_fit = true;

                            let full_expr = format_stretch_expr(stretch, all_plain);
                            let first_piece = pieces.first().copied().unwrap_or(stretch);
                            let widest_piece = pieces
                                .iter()
                                .copied()
                                .max_by_key(|p| p.len())
                                .unwrap_or(stretch);
                            if is_first {
                                lead_expr = Some(full_expr.clone());
                                lead_piece_expr = Some(format_stretch_expr(first_piece, all_plain));
                            }
                            let shape = (stretch_clusters, widest_piece.len());
                            if fit_candidates.len() < MAX_FIT_CANDIDATES
                                && !fit_seen_shapes.contains(&shape)
                            {
                                fit_seen_shapes.push(shape);
                                fit_candidates.push((
                                    full_expr,
                                    format_stretch_expr(widest_piece, all_plain),
                                ));
                            }
                        } else {
                            let all_plain = stretch_is_all_plain(stretch);
                            if all_plain {
                                if pending_space {
                                    out.push(' ');
                                    pending_space = false;
                                }
                                append_escaped_plain_units(&mut pending_plain_lit, stretch);
                            } else {
                                flush_plain(out, &mut pending_plain_lit, &mut pending_space);
                                if pending_space {
                                    out.push(' ');
                                    pending_space = false;
                                }
                                emit_styled_code_units(out, stretch);
                            }
                            if is_first {
                                lead_expr = Some(format_stretch_expr(stretch, all_plain));
                            }
                            if stretch_clusters > longest_fixed_clusters {
                                longest_fixed_clusters = stretch_clusters;
                                longest_fixed_range = Some((stretch_start, pos));
                            }
                        }
                        stretch_start = pos;
                    }

                    if pos < run_end
                        && let CodeUnit::Cluster { text, .. } = units[pos]
                    {
                        for ch in text.chars() {
                            prev_prev = prev;
                            prev = Some(ch);
                        }
                    }
                }
            }
        }
    }
    flush_plain(out, &mut pending_plain_lit, &mut pending_space);

    let mut unbroken_exprs = Vec::with_capacity(1 + fit_candidates.len());
    if let Some((start, end)) = longest_fixed_range {
        let stretch = &units[start..end];
        unbroken_exprs.push(format_stretch_expr(stretch, stretch_is_all_plain(stretch)));
    }
    for (full_expr, piece_expr) in fit_candidates {
        unbroken_exprs.push(format!("({full_expr}, {piece_expr})"));
    }

    CodeLine {
        unbroken_exprs,
        lead_expr,
        lead_piece_expr,
        checks_fit,
    }
}

/// Returns the first non-whitespace word of a verse line (for guarding deep `\u{00A0}` indents on
/// line 1 against column overflow), or `None` when the line has no visible word.
pub(super) fn first_verse_lead_word(inlines: &[Inline]) -> Option<String> {
    let mut out = String::new();
    fn collect(inlines: &[Inline], out: &mut String) -> bool {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    for ch in s.chars() {
                        if is_collapsible_ws(ch) {
                            if !out.is_empty() {
                                return true;
                            }
                            continue;
                        }
                        out.push(ch);
                    }
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    if collect(children, out) {
                        return true;
                    }
                }
                Inline::Ruby { base, .. } => {
                    if !base.is_empty() {
                        out.push_str(base);
                        return true;
                    }
                }
                Inline::Footnote(_) | Inline::LineBreak => {
                    if !out.is_empty() {
                        return true;
                    }
                }
            }
        }
        false
    }
    collect(inlines, &mut out);
    (!out.is_empty()).then_some(out)
}

/// Whether a long line of code may break between `prev` and `next`: only after code punctuation
/// and before the letter or underscore that starts a name, so `a.b`, `f(x`, and `k=v` can turn
/// over while operators (`=>`, `->`), numbers (`3.14`), and ellipses (`...args`, `..rest`) stay
/// whole. Underscores inside `snake_case` names are not broken unconditionally; overlong names
/// go through [`CODE_FIT_BINDING`] and split at `_` only when they exceed the line width.
fn code_breaks_between(prev_prev: Option<char>, prev: char, next: char) -> bool {
    match prev {
        '.' => prev_prev != Some('.') && (next.is_alphabetic() || next == '_'),
        '/' | '\\' | ',' | ';' | ':' | '=' | '?' | '&' | '-' | '(' | ')' | '[' | ']' | '{'
        | '}' => next.is_alphabetic() || next == '_',
        _ => false,
    }
}

fn stretch_is_all_plain(stretch: &[CodeUnit<'_>]) -> bool {
    stretch
        .iter()
        .all(|u| matches!(u, CodeUnit::Cluster { style, .. } if style.is_plain()))
}

fn append_escaped_plain_units(out: &mut String, stretch: &[CodeUnit<'_>]) {
    for unit in stretch {
        if let CodeUnit::Cluster { text, .. } = unit {
            for ch in text.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    _ => out.push(ch),
                }
            }
        }
    }
}

fn emit_styled_code_units(out: &mut String, stretch: &[CodeUnit<'_>]) {
    let mut i = 0usize;
    while i < stretch.len() {
        let CodeUnit::Cluster { style, .. } = stretch[i] else {
            i += 1;
            continue;
        };
        let start = i;
        while i < stretch.len()
            && matches!(stretch[i], CodeUnit::Cluster { style: s, .. } if s == style)
        {
            i += 1;
        }
        let mut opens = 0usize;
        if style.strong {
            out.push_str("#strong[");
            opens += 1;
        }
        if style.emph {
            out.push_str("#emph[");
            opens += 1;
        }
        if style.sup {
            out.push_str("#super[");
            opens += 1;
        }
        if style.sub {
            out.push_str("#sub[");
            opens += 1;
        }
        out.push_str("#\"");
        append_escaped_plain_units(out, &stretch[start..i]);
        out.push_str("\";");
        for _ in 0..opens {
            out.push(']');
        }
    }
}

fn format_stretch_expr(stretch: &[CodeUnit<'_>], all_plain: bool) -> String {
    if all_plain {
        let mut out = String::with_capacity(stretch.len() + 4);
        out.push('"');
        append_escaped_plain_units(&mut out, stretch);
        out.push('"');
        out
    } else {
        let mut out = String::with_capacity(stretch.len() + 16);
        out.push('[');
        emit_styled_code_units(&mut out, stretch);
        out.push(']');
        out
    }
}

/// Splits an overlong code stretch into pieces for [`CODE_FIT_BINDING`]: splits preferentially
/// after `_` before an alphabetic cluster (so overlong `snake_case` names break cleanly at word
/// boundaries), and chunks any remaining oversized run by [`CODE_FIT_PIECE`] extended grapheme
/// clusters without slicing inside 2-3 dot ellipses (`..` / `...`).
fn split_fit_checked_pieces<'a>(
    stretch: &'a [CodeUnit<'a>],
    fit_check_chars: usize,
) -> Vec<&'a [CodeUnit<'a>]> {
    let has_snake_break = stretch.windows(2).any(|pair| {
        matches!(
            (&pair[0], &pair[1]),
            (
                CodeUnit::Cluster { text: a, .. },
                CodeUnit::Cluster { text: b, .. }
            ) if *a == "_" && b.chars().next().is_some_and(char::is_alphabetic)
        )
    });
    if has_snake_break {
        let mut pieces = Vec::new();
        let mut start = 0usize;
        for i in 0..stretch.len().saturating_sub(1) {
            let is_snake_sep = matches!(
                (&stretch[i], &stretch[i + 1]),
                (
                    CodeUnit::Cluster { text: a, .. },
                    CodeUnit::Cluster { text: b, .. }
                ) if *a == "_" && b.chars().next().is_some_and(char::is_alphabetic)
            );
            if is_snake_sep {
                let seg = &stretch[start..=i];
                if seg.len() > fit_check_chars {
                    split_grapheme_chunks(seg, &mut pieces);
                } else {
                    pieces.push(seg);
                }
                start = i + 1;
            }
        }
        if start < stretch.len() {
            let tail = &stretch[start..];
            if tail.len() > fit_check_chars {
                split_grapheme_chunks(tail, &mut pieces);
            } else {
                pieces.push(tail);
            }
        }
        return pieces;
    }

    let mut pieces = Vec::new();
    split_grapheme_chunks(stretch, &mut pieces);
    pieces
}

fn is_dot_cluster(unit: &CodeUnit<'_>) -> bool {
    matches!(unit, CodeUnit::Cluster { text: ".", .. })
}

fn split_grapheme_chunks<'a>(stretch: &'a [CodeUnit<'a>], out: &mut Vec<&'a [CodeUnit<'a>]>) {
    let mut start = 0usize;
    while start < stretch.len() {
        let mut end = (start + CODE_FIT_PIECE).min(stretch.len());
        // Keep short ellipses (`..` / `...`) intact inside one piece while still allowing long
        // dot leaders (4+ dots) to break cleanly in O(1) per boundary.
        if end < stretch.len() && is_dot_cluster(&stretch[end - 1]) && is_dot_cluster(&stretch[end])
        {
            let mut dot_start = end - 1;
            while dot_start > 0 && end - dot_start <= 3 && is_dot_cluster(&stretch[dot_start - 1]) {
                dot_start -= 1;
            }
            let mut dot_end = end;
            while dot_end < stretch.len()
                && dot_end - dot_start <= 3
                && is_dot_cluster(&stretch[dot_end])
            {
                dot_end += 1;
            }
            if dot_end - dot_start <= 3 {
                end = dot_end;
            }
        }
        out.push(&stretch[start..end]);
        start = end;
    }
}

/// Emits `pieces` as a call to [`CODE_FIT_BINDING`]. Uses plain Typst strings when the entire run
/// is unstyled and homogeneous content blocks `[...]` when any cluster is styled.
fn emit_fit_checked_pieces(out: &mut String, pieces: &[&[CodeUnit<'_>]], all_plain: bool) {
    out.push('#');
    out.push_str(CODE_FIT_BINDING);
    out.push('(');
    for (idx, piece) in pieces.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format_stretch_expr(piece, all_plain));
    }
    out.push(')');
}

fn emit_styled_span(
    out: &mut String,
    open_tag: &str,
    children: &[Inline],
    state: &mut InlineEmitState,
) {
    match classify_inlines_lead(children) {
        InlineLeadKind::Empty => {}
        InlineLeadKind::WhitespaceOnly => {
            if state.ws == WsState::AfterContent {
                state.ws = WsState::PendingSpace;
                state.reset_run();
                state.last_char = None;
            }
        }
        InlineLeadKind::LineBreak => {
            out.push_str(open_tag);
            emit_inlines_with_state(out, children, state);
            out.push(']');
        }
        InlineLeadKind::Visible => {
            if state.ws == WsState::PendingSpace {
                out.push(' ');
                state.ws = WsState::JustEmittedSpace;
                state.reset_run();
                state.last_char = None;
            } else if state.wrap == Wrap::Prose && state.run_len >= 16 {
                let next_ch = first_non_empty_char(children);
                let is_mid_word = state.last_char.is_some_and(char::is_alphanumeric)
                    && next_ch.is_some_and(char::is_alphanumeric);
                let skip_break = is_mid_word
                    || next_ch.is_some_and(|c| is_collapsible_ws(c) || is_no_break_before_punct(c));
                if !skip_break {
                    out.push('\u{200B}');
                    state.run_len = 0;
                }
            }
            out.push_str(open_tag);
            emit_inlines_with_state(out, children, state);
            out.push(']');
        }
    }
}

/// Emits Typst inline markup using string literals (`#"..."`) while normalizing collapsible
/// whitespace across inline boundaries and inserting `\u{200B}` soft break opportunities inside
/// overly-long non-word runs (e.g. URLs, hashes, or adjacent unspaced `<em>` tokens).
fn emit_inlines_with_state(out: &mut String, inlines: &[Inline], state: &mut InlineEmitState) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => emit_typst_string_literal(out, s, state),
            Inline::Emphasis(children) => emit_styled_span(out, "#emph[", children, state),
            Inline::Strong(children) => emit_styled_span(out, "#strong[", children, state),
            Inline::Superscript(s) => {
                if !s.chars().any(|c| !is_collapsible_ws(c)) {
                    if !s.is_empty() && state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.reset_run();
                        state.last_char = None;
                    }
                    continue;
                }
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                    state.ws = WsState::JustEmittedSpace;
                    state.reset_run();
                    state.last_char = None;
                }
                out.push_str("#super[");
                emit_typst_string_literal(out, s, state);
                out.push(']');
            }
            Inline::Subscript(s) => {
                if !s.chars().any(|c| !is_collapsible_ws(c)) {
                    if !s.is_empty() && state.ws == WsState::AfterContent {
                        state.ws = WsState::PendingSpace;
                        state.reset_run();
                        state.last_char = None;
                    }
                    continue;
                }
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                    state.ws = WsState::JustEmittedSpace;
                    state.reset_run();
                    state.last_char = None;
                }
                out.push_str("#sub[");
                emit_typst_string_literal(out, s, state);
                out.push(']');
            }
            Inline::Ruby { base, annotation } => {
                if !has_non_collapsible(base) && !has_non_collapsible(annotation) {
                    if (!base.is_empty() || !annotation.is_empty())
                        && state.ws == WsState::AfterContent
                    {
                        state.ws = WsState::PendingSpace;
                        state.reset_run();
                        state.last_char = None;
                    }
                    continue;
                }
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                }
                out.push_str("#quire-ruby[");
                out.push_str(&escape_typst_markup_no_wrap(base));
                out.push_str("][");
                out.push_str(&escape_typst_markup_no_wrap(annotation));
                out.push(']');
                state.ws = WsState::AfterContent;
                state.reset_run();
                state.last_char = base.chars().next_back();
            }
            Inline::Footnote(children) => {
                if state.ws == WsState::PendingSpace {
                    out.push(' ');
                }
                out.push_str("#footnote[");
                let mut fn_state = InlineEmitState::new(Wrap::Prose);
                emit_inlines_with_state(out, children, &mut fn_state);
                out.push(']');
                state.ws = WsState::AfterContent;
                state.reset_run();
                state.last_char = None;
            }
            Inline::LineBreak => {
                out.push_str("#linebreak()");
                state.ws = WsState::AtStart;
                state.reset_run();
                state.last_char = None;
            }
        }
    }
}

/// Emits `s` as Typst string literals (`#"..."`) in content mode while collapsing ASCII/line-break
/// whitespace runs (matching Typst's markup-mode whitespace behavior without invoking markup-mode
/// syntax parsing for numbered lists, headings, or smart quotes), adding the break opportunities
/// `state.wrap` asks for.
fn emit_typst_string_literal(out: &mut String, s: &str, state: &mut InlineEmitState) {
    let mut opened = false;
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if is_collapsible_ws(ch) {
            state.reset_run();
            state.last_char = None;
            if state.ws == WsState::AfterContent {
                state.ws = WsState::PendingSpace;
            }
            continue;
        }

        if !opened {
            if state.ws == WsState::PendingSpace {
                out.push(' ');
                state.reset_run();
            }
            out.push_str("#\"");
            opened = true;
        } else if state.ws == WsState::PendingSpace {
            out.push(' ');
            state.reset_run();
        }

        state.ws = WsState::AfterContent;
        state.last_char = Some(ch);

        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }

        if state.wrap == Wrap::Prose && prose_breaks_after(ch, chars.peek().copied(), state) {
            out.push('\u{200B}');
            state.run_len = 0;
        }
    }
    if opened {
        out.push_str("\";");
    }
}

/// Counts `ch` into the current prose run and reports whether a `\u{200B}` goes after it: after
/// break punctuation 24 characters into a run, or anywhere 36 characters into a non-word run.
fn prose_breaks_after(ch: char, next: Option<char>, state: &mut InlineEmitState) -> bool {
    // Leave native and dictionary line breaks to Typst in unspaced scripts.
    if ch.is_whitespace() || is_unspaced_char(ch) {
        state.reset_run();
        return false;
    }
    state.run_len += 1;
    if !ch.is_alphabetic() && !is_prose_word_punct(ch) {
        state.token_is_non_word = true;
    }
    let next_can_break_before = next.is_some_and(|n| {
        !n.is_whitespace() && (!is_no_break_before_punct(n) || (ch == n && state.run_len >= 36))
    });
    let is_break_punct = matches!(
        ch,
        '/' | '-' | '_' | '.' | ',' | ';' | ':' | '?' | '&' | '=' | ']' | ')' | '—' | '…'
    );
    next_can_break_before
        && ((state.run_len >= 24 && is_break_punct)
            || (state.run_len >= 36 && state.token_is_non_word))
}

/// Emits `s` as a Typst string literal (`#"..."`) in content mode without soft-wrap breaks.
pub(super) fn escape_typst_markup_no_wrap(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 6);
    let mut state = InlineEmitState::new(Wrap::Off);
    emit_typst_string_literal(&mut out, s, &mut state);
    out
}

pub(in crate::typeset) fn escape_typst_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut state = InlineEmitState::new(Wrap::Prose);
    emit_typst_string_literal(&mut out, s, &mut state);
    out
}

pub(in crate::typeset) fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}
