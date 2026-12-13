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

/// Where the emitter adds line break opportunities that Typst's own line breaking lacks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrap {
    /// None: the text breaks only where Typst finds an opportunity.
    Off,
    /// `\u{200B}` inside overly long runs of prose (URLs, hashes, unspaced emphasis).
    Prose,
    /// [`CODE_BREAK`] between code punctuation and the name that follows it (see
    /// [`code_breaks_between`]).
    Code,
}

/// A zero-width box: Typst may break a line after it, and unlike `\u{200B}` it writes nothing
/// into the PDF text, so copied code keeps its exact characters.
const CODE_BREAK: &str = "#box(width: 0pt)";

/// Characters since the last break opportunity after which an underscore inside a name becomes a
/// break opportunity, so only a name too long for a line splits there.
const CODE_LONG_NAME_RUN: usize = 16;

/// Typst function that prints a run of code which may be too long for a line: it measures the
/// run in the font that sets it and, only when the run is wider than a line, lets it break every
/// [`CODE_FIT_PIECE`] characters so it fills each line it crosses instead of running past the
/// margin. Defined by the line block that uses it.
pub(super) const CODE_FIT_BINDING: &str = "quire-fit-run";

/// Characters between the break opportunities of a run too wide for any line.
const CODE_FIT_PIECE: usize = 8;

/// One emitted line of code: the longest stretch without a break opportunity, which a turnover
/// must leave room for, and whether a run went through [`CODE_FIT_BINDING`].
pub(super) struct CodeLine {
    pub(super) longest_unbroken: String,
    pub(super) checks_fit: bool,
}

struct InlineEmitState {
    wrap: Wrap,
    run_len: usize,
    token_is_non_word: bool,
    last_char: Option<char>,
    ws: WsState,
    /// Code only: the text since the last break opportunity, and the longest such stretch.
    unbroken: String,
    longest_unbroken: String,
    /// Code only: runs longer than this many characters may be too wide for a line and go
    /// through [`CODE_FIT_BINDING`]; the characters left in the current run up to its next space
    /// or code break; whether any run went through the binding.
    fit_check_chars: usize,
    run_left: usize,
    checks_fit: bool,
}

impl InlineEmitState {
    fn new(wrap: Wrap) -> Self {
        Self {
            wrap,
            run_len: 0,
            token_is_non_word: false,
            last_char: None,
            ws: WsState::AtStart,
            unbroken: String::new(),
            longest_unbroken: String::new(),
            fit_check_chars: usize::MAX,
            run_left: 0,
            checks_fit: false,
        }
    }

    /// A break opportunity: a space, a code break, or an inline that ends the run.
    fn reset_run(&mut self) {
        self.run_left = 0;
        self.run_len = 0;
        self.token_is_non_word = false;
        if self.unbroken.chars().count() > self.longest_unbroken.chars().count() {
            self.longest_unbroken = std::mem::take(&mut self.unbroken);
        } else {
            self.unbroken.clear();
        }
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
    let mut state = InlineEmitState::new(Wrap::Prose);
    emit_inlines_with_state(out, inlines, &mut state);
}

/// Emits one line of preformatted text. A name or number never splits inside itself unless it is
/// wider than any line (a run longer than `fit_check_chars` is measured by
/// [`CODE_FIT_BINDING`]), and the added break opportunities write nothing into the PDF text (see
/// [`code_breaks_between`]).
pub(super) fn emit_code_inlines(
    out: &mut String,
    inlines: &[Inline],
    fit_check_chars: usize,
) -> CodeLine {
    let mut state = InlineEmitState::new(Wrap::Code);
    state.fit_check_chars = fit_check_chars.max(1);
    emit_inlines_with_state(out, inlines, &mut state);
    state.reset_run();
    CodeLine {
        longest_unbroken: state.longest_unbroken,
        checks_fit: state.checks_fit,
    }
}

/// Whether a long line of code may break between `prev` and `next`: only after code punctuation
/// and before the letter or underscore that starts a name, so `a.b`, `f(x`, and `k=v` can turn
/// over while operators (`=>`, `->`) and numbers (`3.14`) stay whole. An underscore inside a name
/// counts only after [`CODE_LONG_NAME_RUN`] characters without another opportunity.
fn code_breaks_between(prev: char, next: char, run_len: usize) -> bool {
    match prev {
        '.' | '/' | '\\' | ',' | ';' | ':' | '=' | '?' | '&' | '-' | '(' | ')' | '[' | ']'
        | '{' | '}' => next.is_alphabetic() || next == '_',
        '_' => run_len >= CODE_LONG_NAME_RUN && next.is_alphabetic(),
        _ => false,
    }
}

/// Characters from `first` up to the next space or code break, as far as this text reaches.
fn code_run_len(first: char, rest: impl Iterator<Item = char>) -> usize {
    let (mut len, mut prev, mut run) = (1, first, usize::from(!first.is_whitespace()));
    for next in rest {
        if is_collapsible_ws(next) || code_breaks_between(prev, next, run) {
            break;
        }
        len += 1;
        run = if next.is_whitespace() { 0 } else { run + 1 };
        prev = next;
    }
    len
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

/// Emits `s` as Typst string literals (`#"..."`) in content mode while collapsing ASCII/line-break
/// whitespace runs (matching Typst's markup-mode whitespace behavior without invoking markup-mode
/// syntax parsing for numbered lists, headings, or smart quotes), adding the break opportunities
/// `state.wrap` asks for.
fn emit_typst_string_literal(out: &mut String, s: &str, state: &mut InlineEmitState) {
    if state.wrap != Wrap::Code {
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
        return;
    }

    // Finished literals and code break boxes, in order.
    let mut emitted = String::new();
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
            if literal.is_empty() && emitted.is_empty() {
                leading_space = true;
            } else {
                literal.push(' ');
            }
            state.reset_run();
        }
        // The previous character may close an earlier literal or styled span, so a name that
        // starts a new inline still gets its break opportunity.
        if state
            .last_char
            .is_some_and(|prev| code_breaks_between(prev, ch, state.run_len))
        {
            flush_literal(&mut emitted, &mut literal);
            emitted.push_str(CODE_BREAK);
            state.reset_run();
        }
        if state.run_left == 0 {
            let len = code_run_len(ch, chars.clone());
            if len > state.fit_check_chars {
                let run: String = std::iter::once(ch)
                    .chain(chars.by_ref().take(len - 1))
                    .collect();
                flush_literal(&mut emitted, &mut literal);
                emit_fit_checked_run(&mut emitted, &run);
                state.checks_fit = true;
                state.ws = WsState::AfterContent;
                state.last_char = run.chars().next_back();
                state.run_len = run.chars().rev().take_while(|c| !c.is_whitespace()).count();
                state.unbroken.push_str(&run);
                // The next character starts a new run.
                continue;
            }
            state.run_left = len;
        }
        state.run_left -= 1;
        state.ws = WsState::AfterContent;
        state.last_char = Some(ch);

        match ch {
            '\\' => literal.push_str("\\\\"),
            '"' => literal.push_str("\\\""),
            _ => literal.push(ch),
        }

        // A no-break space holds alignment: it ends a name but offers no break.
        state.unbroken.push(ch);
        if ch.is_whitespace() {
            state.run_len = 0;
        } else {
            state.run_len += 1;
        }
    }
    flush_literal(&mut emitted, &mut literal);

    if !emitted.is_empty() {
        if leading_space {
            out.push(' ');
        }
        out.push_str(&emitted);
    }
}

/// Emits `run` as a call to [`CODE_FIT_BINDING`] with its [`CODE_FIT_PIECE`]-character pieces.
fn emit_fit_checked_run(out: &mut String, run: &str) {
    let chars: Vec<char> = run.chars().collect();
    let pieces: Vec<String> = chars
        .chunks(CODE_FIT_PIECE)
        .map(|piece| {
            format!(
                "\"{}\"",
                escape_typst_string(&piece.iter().collect::<String>())
            )
        })
        .collect();
    out.push('#');
    out.push_str(CODE_FIT_BINDING);
    out.push('(');
    out.push_str(&pieces.join(", "));
    out.push(')');
}

fn flush_literal(emitted: &mut String, literal: &mut String) {
    if !literal.is_empty() {
        emitted.push_str("#\"");
        emitted.push_str(literal);
        emitted.push_str("\";");
        literal.clear();
    }
}

/// Counts `ch` into the current prose run and reports whether a `\u{200B}` goes after it: after
/// break punctuation 24 characters into a run, or anywhere 36 characters into a non-word run.
fn prose_breaks_after(ch: char, next: Option<char>, state: &mut InlineEmitState) -> bool {
    if ch.is_whitespace() || is_script_self_breaking(ch) {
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
