use crate::importer::postprocess::is_collapsible_ws;
use crate::model::Inline;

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

struct InlineEmitState {
    run_len: usize,
    token_is_non_word: bool,
    last_char: Option<char>,
    ws: WsState,
}

impl InlineEmitState {
    fn new() -> Self {
        Self {
            run_len: 0,
            token_is_non_word: false,
            last_char: None,
            ws: WsState::AtStart,
        }
    }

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

fn classify_inlines_lead(inlines: &[Inline]) -> InlineLeadKind {
    let mut saw_ws = false;
    for inline in inlines {
        let kind = match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                if s.chars().any(|c| !is_collapsible_ws(c)) {
                    InlineLeadKind::Visible
                } else if !s.is_empty() {
                    InlineLeadKind::WhitespaceOnly
                } else {
                    InlineLeadKind::Empty
                }
            }
            Inline::Ruby { .. } | Inline::Footnote(_) => InlineLeadKind::Visible,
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
    let mut state = InlineEmitState::new();
    emit_inlines_with_state(out, inlines, &mut state);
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
            } else if state.run_len >= 16 {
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
            Inline::Text(s) => emit_typst_string_literal(out, s, state, true),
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
                emit_typst_string_literal(out, s, state, true);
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
                emit_typst_string_literal(out, s, state, true);
                out.push(']');
            }
            Inline::Ruby { base, annotation } => {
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
                let mut fn_state = InlineEmitState::new();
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

/// Returns `true` for scripts with native UAX#14 or dictionary line-breaking in Typst
/// (CJK ideographs/kana, Thai, Lao, Khmer, Myanmar) where injecting `\u{200B}` would
/// disrupt kinsoku rules or split words mid-syllable.
fn is_script_self_breaking(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x2E80..=0x9FFF // CJK Radicals, Symbols, Hiragana, Katakana, Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFE30..=0xFE4F // CJK Compatibility Forms
            | 0xFF00..=0xFFEF // Fullwidth & Halfwidth Forms
            | 0x20000..=0x2FA1F // CJK Extensions
    )
}

/// Emits `s` as a Typst string literal (`#"..."`) in content mode while collapsing ASCII/line-break
/// whitespace runs (matching Typst's markup-mode whitespace behavior without invoking markup-mode
/// syntax parsing for numbered lists, headings, or smart quotes).
fn emit_typst_string_literal(
    out: &mut String,
    s: &str,
    state: &mut InlineEmitState,
    soft_wrap: bool,
) {
    let mut literal = String::new();
    let mut leading_space = false;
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

        if state.ws == WsState::PendingSpace {
            if literal.is_empty() {
                leading_space = true;
            } else {
                literal.push(' ');
            }
            state.reset_run();
        }
        state.ws = WsState::AfterContent;
        state.last_char = Some(ch);

        match ch {
            '\\' => literal.push_str("\\\\"),
            '"' => literal.push_str("\\\""),
            _ => literal.push(ch),
        }

        if soft_wrap {
            if ch.is_whitespace() || is_script_self_breaking(ch) {
                state.reset_run();
                continue;
            }
            state.run_len += 1;
            if !ch.is_alphabetic() && !is_prose_word_punct(ch) {
                state.token_is_non_word = true;
            }
            let next_can_break_before = chars.peek().copied().is_some_and(|n| {
                !n.is_whitespace()
                    && (!is_no_break_before_punct(n) || (ch == n && state.run_len >= 36))
            });
            let is_break_punct = matches!(
                ch,
                '/' | '-' | '_' | '.' | ',' | ';' | ':' | '?' | '&' | '=' | ']' | ')' | '—' | '…'
            );
            if next_can_break_before
                && ((state.run_len >= 24 && is_break_punct)
                    || (state.run_len >= 36 && state.token_is_non_word))
            {
                literal.push('\u{200B}');
                state.run_len = 0;
            }
        }
    }

    if !literal.is_empty() {
        if leading_space {
            out.push(' ');
        }
        out.push_str("#\"");
        out.push_str(&literal);
        out.push_str("\";");
    }
}

/// Emits `s` as a Typst string literal (`#"..."`) in content mode without soft-wrap breaks.
pub(super) fn escape_typst_markup_no_wrap(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 6);
    let mut state = InlineEmitState::new();
    emit_typst_string_literal(&mut out, s, &mut state, false);
    out
}

pub(in crate::typeset) fn escape_typst_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut state = InlineEmitState::new();
    emit_typst_string_literal(&mut out, s, &mut state, true);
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
