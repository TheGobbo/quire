//! The values of `font-style`, `font-weight`, and the `font` shorthand, reduced to whether the
//! text is italic and bold.
//!
//! A reader drops a declaration whose value does not match the grammar and keeps the rule that
//! won before it, so every value is read to its end: `font: bold` without a size and a family, or
//! `font-style: italic 3px`, sets nothing. `Cursor` hands out one token at a time and nothing is
//! copied, so a value costs no memory and a malformed one is left at its first wrong token.

use quire_core::policy::MAX_NESTING_DEPTH;

use super::{EMPTY_COMMENT, declarations, strip_css_comments};

/// Whether a declaration turns italic or bold on or off, or `None` for `inherit`, with its
/// `!important` flag.
pub(crate) type FontDecl = (Option<bool>, bool);

/// The italics and boldness a declaration list sets. A property it does not set is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FontDecls {
    pub(crate) italic: Option<FontDecl>,
    pub(crate) bold: Option<FontDecl>,
}

/// The italics and boldness a declaration list sets through `font-style`, `font-weight`, and the
/// `font` shorthand. A later declaration replaces an earlier one unless only the earlier one is
/// `!important`.
pub(crate) fn parse_font_decls(style: &str) -> FontDecls {
    fn set(slot: &mut Option<FontDecl>, value: Option<bool>, important: bool) {
        if important || slot.is_none_or(|(_, earlier)| !earlier) {
            *slot = Some((value, important));
        }
    }
    let mut font = FontDecls::default();
    let stripped = strip_css_comments(style);
    for (name, value) in declarations(&stripped) {
        let (is_style, is_weight) = (
            name.eq_ignore_ascii_case("font-style"),
            name.eq_ignore_ascii_case("font-weight"),
        );
        if !(is_style || is_weight || name.eq_ignore_ascii_case("font")) {
            continue;
        }
        let value = Cursor { rest: value };
        if let Some((global, important)) = global_value(value) {
            if !is_weight {
                set(&mut font.italic, global, important);
            }
            if !is_style {
                set(&mut font.bold, global, important);
            }
        } else if is_style {
            if let Some((italic, rest)) = take_style(value)
                && let Some(important) = rest.importance()
            {
                set(&mut font.italic, Some(italic), important);
            }
        } else if is_weight {
            let mut rest = value;
            if let Token::Word(word) = rest.take()
                && let Some(bold) = weight(word)
                && let Some(important) = rest.importance()
            {
                set(&mut font.bold, Some(bold), important);
            }
        } else if let Some(((italic, bold), important)) = shorthand(value) {
            set(&mut font.italic, Some(italic), important);
            set(&mut font.bold, Some(bold), important);
        }
    }
    font
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'v> {
    /// A run without spaces, quotes, `/`, `,`, or `!`, or a function with all its arguments.
    Word(&'v str),
    Quoted,
    Slash,
    Comma,
    Bang,
    End,
    /// A quote or parenthesis that never closes. No grammar here takes it.
    Bad,
}

/// The part of a value not read yet. A copy looks ahead.
#[derive(Debug, Clone, Copy)]
struct Cursor<'v> {
    rest: &'v str,
}

impl<'v> Cursor<'v> {
    fn take(&mut self) -> Token<'v> {
        let mut text = trim_space(self.rest);
        while let Some(after) = text.strip_prefix(EMPTY_COMMENT) {
            text = trim_space(after);
        }
        let (token, len) = match text.as_bytes().first() {
            None => (Token::End, 0),
            Some(b'/') => (Token::Slash, 1),
            Some(b',') => (Token::Comma, 1),
            Some(b'!') => (Token::Bang, 1),
            Some(&quote @ (b'"' | b'\'')) => match quoted_len(text, quote) {
                Some(len) => (Token::Quoted, len),
                None => (Token::Bad, 0),
            },
            Some(_) => match word_len(text) {
                Some(len) => (Token::Word(&text[..len]), len),
                None => (Token::Bad, 0),
            },
        };
        self.rest = &text[len..];
        token
    }

    /// Reads the end of a declaration: whether it is `!important`, or `None` when something else
    /// is left.
    fn importance(mut self) -> Option<bool> {
        match self.take() {
            Token::End => Some(false),
            Token::Bang => {
                let is_important = matches!(self.take(), Token::Word(word) if word.eq_ignore_ascii_case("important"));
                (is_important && self.take() == Token::End).then_some(true)
            }
            _ => None,
        }
    }
}

fn trim_space(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

/// The bytes of the string `text` opens with, its quotes included. A line break ends no string that
/// it does not leave open.
fn quoted_len(text: &str, quote: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 1;
    loop {
        match *bytes.get(at)? {
            b'\\' => at += 2,
            b'\n' | b'\r' | b'\x0c' => return None,
            b if b == quote => return Some(at + 1),
            _ => at += 1,
        }
    }
}

/// The bytes of the word `text` opens with. A function ends at its last parenthesis.
fn word_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut at, mut depth) = (0, 0usize);
    while let Some(&b) = bytes.get(at) {
        match b {
            b'\\' => {
                bytes.get(at + 1)?;
                at += 1;
            }
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            b'"' | b'\'' | b'/' | b',' | b'!' if depth == 0 => return Some(at),
            _ if depth == 0 && b.is_ascii_whitespace() => return Some(at),
            _ => {}
        }
        at += 1;
    }
    (depth == 0).then_some(at)
}

fn is_one_of(word: &str, keywords: &[&str]) -> bool {
    keywords.iter().any(|k| word.eq_ignore_ascii_case(k))
}

/// A value that is one of the keywords every property takes, with its importance. `None` as the
/// value is `inherit`, and `unset` is the same for an inherited property.
fn global_value(mut value: Cursor<'_>) -> Option<FontDecl> {
    let Token::Word(word) = value.take() else {
        return None;
    };
    let global = if word.eq_ignore_ascii_case("initial") {
        Some(false)
    } else if is_one_of(word, &["inherit", "unset"]) {
        None
    } else {
        return None;
    };
    value.importance().map(|important| (global, important))
}

/// Reads a `font-style` at the start of `value`: `normal`, `italic`, or `oblique` with or without
/// an angle. Returns whether it slants the text and what follows it.
fn take_style(mut value: Cursor<'_>) -> Option<(bool, Cursor<'_>)> {
    let Token::Word(word) = value.take() else {
        return None;
    };
    if word.eq_ignore_ascii_case("normal") {
        return Some((false, value));
    }
    if word.eq_ignore_ascii_case("italic") {
        return Some((true, value));
    }
    if !word.eq_ignore_ascii_case("oblique") {
        return None;
    }
    let mut after = value;
    match after.take() {
        Token::Word(next) if let Some(degrees) = angle_degrees(next) => {
            // An angle past a right angle is out of range, and upright text has none.
            (degrees.abs() <= 90.0).then_some((degrees != 0.0, after))
        }
        _ => Some((true, value)),
    }
}

fn angle_degrees(word: &str) -> Option<f32> {
    let (number, unit) = split_number(word)?;
    [
        ("deg", number),
        ("grad", number * 0.9),
        ("rad", number.to_degrees()),
        ("turn", number * 360.0),
    ]
    .into_iter()
    .find_map(|(name, degrees)| unit.eq_ignore_ascii_case(name).then_some(degrees))
}

/// Whether a `font-weight` is bold: a keyword that is, or a number from 600 to 1000.
fn weight(word: &str) -> Option<bool> {
    if is_one_of(word, &["bold", "bolder"]) {
        return Some(true);
    }
    if is_one_of(word, &["normal", "lighter"]) {
        return Some(false);
    }
    let (number, "") = split_number(word)? else {
        return None;
    };
    (1.0..=1000.0).contains(&number).then_some(number >= 600.0)
}

/// The number `text` opens with, and what follows it: the unit of a dimension.
fn split_number(text: &str) -> Option<(f32, &str)> {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let sign = |at: usize| usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
    let mut end = sign(0);
    let whole = digits(end);
    end += whole;
    let fraction = if bytes.get(end) == Some(&b'.') {
        digits(end + 1)
    } else {
        0
    };
    if fraction > 0 {
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return None;
    }
    // `1em` has a unit where `1e3` has an exponent.
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let signed = end + 1 + sign(end + 1);
        let exponent = digits(signed);
        if exponent > 0 {
            end = signed + exponent;
        }
    }
    let (number, rest) = text.split_at(end);
    number.parse().ok().map(|n| (n, rest))
}

fn is_length_unit(unit: &str) -> bool {
    is_one_of(
        unit,
        &[
            "%", "em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh",
            "px", "pt", "pc", "in", "cm", "mm", "q", "vw", "vh", "vi", "vb", "vmin", "vmax",
        ],
    )
}

/// What a math function gives. Percentages of a font size are lengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quantity {
    Number,
    Length,
}

/// The kind of value `word` gives when it is a whole `calc()`, `min()`, `max()`, or `clamp()`
/// whose operands fit together. `calc()`, `calc(1em + 2)`, and one that needs a `var()` give none.
fn math_function(word: &str) -> Option<Quantity> {
    let mut math = Math { rest: word };
    let quantity = math.function(MAX_NESTING_DEPTH)?;
    math.rest.is_empty().then_some(quantity)
}

/// Reads a math function one operand at a time. `depth` is how many more parentheses may open.
struct Math<'v> {
    rest: &'v str,
}

impl<'v> Math<'v> {
    /// Skips spaces and comments, and returns whether a space was among them.
    fn skip_space(&mut self) -> bool {
        let mut skipped = false;
        loop {
            let text = trim_space(self.rest);
            skipped |= text.len() < self.rest.len();
            let after_comment = text.strip_prefix(EMPTY_COMMENT);
            self.rest = after_comment.unwrap_or(text);
            if after_comment.is_none() {
                return skipped;
            }
        }
    }

    fn eat(&mut self, c: char) -> bool {
        let after = self.rest.strip_prefix(c);
        self.rest = after.unwrap_or(self.rest);
        after.is_some()
    }

    fn name(&mut self) -> &'v str {
        let len = self
            .rest
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        let (name, rest) = self.rest.split_at(len);
        self.rest = rest;
        name
    }

    fn function(&mut self, depth: usize) -> Option<Quantity> {
        let name = self.name();
        self.arguments(name, depth)
    }

    fn arguments(&mut self, name: &str, depth: usize) -> Option<Quantity> {
        let counts = if name.eq_ignore_ascii_case("calc") {
            1..=1
        } else if name.eq_ignore_ascii_case("clamp") {
            3..=3
        } else if is_one_of(name, &["min", "max"]) {
            1..=usize::MAX
        } else {
            return None;
        };
        if !self.eat('(') {
            return None;
        }
        let depth = depth.checked_sub(1)?;
        let quantity = self.sum(depth)?;
        let mut count = 1;
        while self.eat(',') {
            if self.sum(depth)? != quantity {
                return None;
            }
            count += 1;
        }
        (self.eat(')') && counts.contains(&count)).then_some(quantity)
    }

    fn sum(&mut self, depth: usize) -> Option<Quantity> {
        self.skip_space();
        let quantity = self.product(depth)?;
        loop {
            // Without a space on both sides, a `+` or `-` is the sign of a number.
            let is_spaced = self.skip_space();
            if !(self.eat('+') || self.eat('-')) {
                return Some(quantity);
            }
            if !(is_spaced && self.skip_space()) || self.product(depth)? != quantity {
                return None;
            }
        }
    }

    fn product(&mut self, depth: usize) -> Option<Quantity> {
        let mut quantity = self.value(depth)?;
        loop {
            // The space before a `+` or `-` is left for `sum`.
            let before = self.rest;
            self.skip_space();
            let is_division = self.eat('/');
            if !is_division && !self.eat('*') {
                self.rest = before;
                return Some(quantity);
            }
            self.skip_space();
            quantity = match (quantity, self.value(depth)?) {
                (left, Quantity::Number) => left,
                (Quantity::Number, Quantity::Length) if !is_division => Quantity::Length,
                _ => return None,
            };
        }
    }

    fn value(&mut self, depth: usize) -> Option<Quantity> {
        if self.eat('(') {
            let quantity = self.sum(depth.checked_sub(1)?)?;
            return self.eat(')').then_some(quantity);
        }
        let name = self.name();
        if !name.is_empty() {
            return if is_one_of(name, &["e", "pi", "infinity", "nan"]) {
                Some(Quantity::Number)
            } else {
                self.arguments(name, depth)
            };
        }
        let (_, rest) = split_number(self.rest)?;
        self.rest = rest;
        if self.eat('%') {
            return Some(Quantity::Length);
        }
        let unit = self.name();
        if unit.is_empty() {
            Some(Quantity::Number)
        } else {
            is_length_unit(unit).then_some(Quantity::Length)
        }
    }
}

fn is_font_size(word: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "xx-small",
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
        "larger",
        "smaller",
    ];
    match split_number(word) {
        Some((number, "")) => number == 0.0,
        Some((number, unit)) => number >= 0.0 && is_length_unit(unit),
        None => is_one_of(word, KEYWORDS) || math_function(word) == Some(Quantity::Length),
    }
}

fn is_line_height(word: &str) -> bool {
    match split_number(word) {
        Some((number, unit)) => number >= 0.0 && (unit.is_empty() || is_length_unit(unit)),
        None => word.eq_ignore_ascii_case("normal") || math_function(word).is_some(),
    }
}

fn is_stretch(word: &str) -> bool {
    is_one_of(
        word,
        &[
            "ultra-condensed",
            "extra-condensed",
            "condensed",
            "semi-condensed",
            "semi-expanded",
            "expanded",
            "extra-expanded",
            "ultra-expanded",
        ],
    )
}

/// Italics, boldness, and importance from a `font` shorthand: up to four of a style, a weight,
/// `small-caps`, and a width in any order, then the size with an optional line height, then the
/// families, such as `italic bold 1em/1.2 serif`. What it leaves out resets to normal. The system
/// fonts (`caption`, `menu`, ...) take the slant and weight of the reader's machine, so they set
/// nothing here.
fn shorthand(value: Cursor<'_>) -> Option<((bool, bool), bool)> {
    let (mut italic, mut bold) = (None, None);
    let (mut has_caps, mut has_stretch) = (false, false);
    let mut rest = value;
    let mut leading = 0;
    let size = loop {
        let mut after = rest;
        let Token::Word(word) = after.take() else {
            return None;
        };
        if word.eq_ignore_ascii_case("normal") {
            // It resets one of the four, whichever that is.
        } else if let Some((slanted, after_style)) = take_style(rest) {
            if italic.replace(slanted).is_some() {
                return None;
            }
            after = after_style;
        } else if word.eq_ignore_ascii_case("small-caps") {
            if std::mem::replace(&mut has_caps, true) {
                return None;
            }
        } else if is_stretch(word) {
            if std::mem::replace(&mut has_stretch, true) {
                return None;
            }
        } else if let Some(is_bold) = weight(word) {
            if bold.replace(is_bold).is_some() {
                return None;
            }
        } else {
            rest = after;
            break word;
        }
        leading += 1;
        if leading > 4 {
            return None;
        }
        rest = after;
    };
    if !is_font_size(size) {
        return None;
    }
    let mut after = rest;
    if after.take() == Token::Slash {
        if !matches!(after.take(), Token::Word(height) if is_line_height(height)) {
            return None;
        }
        rest = after;
    }
    let important = families(rest)?;
    Some(((italic.unwrap_or(false), bold.unwrap_or(false)), important))
}

/// Reads a list of font families to the end of the declaration and returns its importance. A
/// family is one string, or identifiers that are not a keyword of every property on their own.
fn families(mut value: Cursor<'_>) -> Option<bool> {
    loop {
        match value.take() {
            Token::Quoted => {}
            Token::Word(first) if is_identifier(first) => {
                let mut has_more = false;
                let mut after = value;
                while let Token::Word(word) = after.take() {
                    if !is_identifier(word) {
                        return None;
                    }
                    has_more = true;
                    value = after;
                }
                const RESERVED: &[&str] = &[
                    "inherit",
                    "initial",
                    "unset",
                    "revert",
                    "revert-layer",
                    "default",
                ];
                if !has_more && is_one_of(first, RESERVED) {
                    return None;
                }
            }
            _ => return None,
        }
        let mut after = value;
        if after.take() != Token::Comma {
            return value.importance();
        }
        value = after;
    }
}

fn is_identifier(word: &str) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-') || !c.is_ascii();
    let unsigned = word.strip_prefix('-').unwrap_or(word);
    if !unsigned.starts_with(|c: char| c == '\\' || (is_name(c) && !c.is_ascii_digit())) {
        return false;
    }
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        let is_part = if c == '\\' {
            chars
                .next()
                .is_some_and(|escaped| !matches!(escaped, '\n' | '\r' | '\x0c'))
        } else {
            is_name(c)
        };
        if !is_part {
            return false;
        }
    }
    true
}
