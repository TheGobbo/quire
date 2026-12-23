//! The values of `font-style`, `font-weight`, and the `font` shorthand, reduced to whether the
//! text is italic and bold.
//!
//! A reader drops a declaration whose value does not match the grammar and keeps the rule that
//! won before it, so every value is read to its end: `font: bold` without a size and a family, or
//! `font-style: italic 3px`, sets nothing.

use super::strip_css_comments;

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
pub(crate) fn parse_font_decls(declarations: &str) -> FontDecls {
    fn set(slot: &mut Option<FontDecl>, value: Option<bool>, important: bool) {
        if important || slot.is_none_or(|(_, earlier)| !earlier) {
            *slot = Some((value, important));
        }
    }
    let mut font = FontDecls::default();
    let stripped = strip_css_comments(declarations);
    for decl in stripped.split(';') {
        let Some((name, raw)) = decl.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if !name
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("font"))
        {
            continue;
        }
        let (is_style, is_weight, is_shorthand) = (
            name.eq_ignore_ascii_case("font-style"),
            name.eq_ignore_ascii_case("font-weight"),
            name.eq_ignore_ascii_case("font"),
        );
        if !(is_style || is_weight || is_shorthand) {
            continue;
        }
        let Some((value, important)) = split_important(raw) else {
            continue;
        };
        let Some(tokens) = tokenize(&value) else {
            continue;
        };
        if let [Token::Word(word)] = tokens[..]
            && let Some(global) = global_value(word)
        {
            if !is_weight {
                set(&mut font.italic, global, important);
            }
            if !is_style {
                set(&mut font.bold, global, important);
            }
        } else if is_style {
            if let Some((italic, [])) = take_style(&tokens) {
                set(&mut font.italic, Some(italic), important);
            }
        } else if is_weight {
            if let [Token::Word(word)] = tokens[..]
                && let Some(bold) = weight(word)
            {
                set(&mut font.bold, Some(bold), important);
            }
        } else if let Some((italic, bold)) = shorthand(&tokens) {
            set(&mut font.italic, Some(italic), important);
            set(&mut font.bold, Some(bold), important);
        }
    }
    font
}

/// The value of a declaration in lowercase and whether it is `!important`. `None` when what
/// follows the `!` is something else.
fn split_important(raw: &str) -> Option<(String, bool)> {
    let lowered = raw.trim().to_ascii_lowercase();
    match lowered.rsplit_once('!') {
        None => Some((lowered, false)),
        // A `!` in a quoted family name marks nothing.
        Some((_, rest)) if rest.contains(['"', '\'']) => Some((lowered, false)),
        Some((value, rest)) => {
            (rest.trim() == "important").then(|| (value.trim_end().to_string(), true))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'v> {
    /// A run without spaces, quotes, `/`, or `,` outside parentheses.
    Word(&'v str),
    Quoted,
    Slash,
    Comma,
}

/// Splits a value into tokens. `None` when a quote or parenthesis never closes, or when the value
/// needs a `var()`, whose text is not known here.
fn tokenize(value: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut word: Option<usize> = None;
    let mut depth = 0usize;
    let mut chars = value.char_indices();
    while let Some((i, c)) = chars.next() {
        let is_end = depth == 0 && (c.is_ascii_whitespace() || matches!(c, '/' | ',' | '"' | '\''));
        if !is_end {
            word.get_or_insert(i);
            match c {
                '(' => depth += 1,
                ')' => depth = depth.checked_sub(1)?,
                '\\' => {
                    chars.next()?;
                }
                _ => {}
            }
            continue;
        }
        if let Some(start) = word.take() {
            tokens.push(Token::Word(&value[start..i]));
        }
        match c {
            '/' => tokens.push(Token::Slash),
            ',' => tokens.push(Token::Comma),
            '"' | '\'' => {
                loop {
                    match chars.next()? {
                        (_, '\\') => {
                            chars.next()?;
                        }
                        (_, q) if q == c => break,
                        _ => {}
                    }
                }
                tokens.push(Token::Quoted);
            }
            _ => {}
        }
    }
    if depth > 0 || value.contains("var(") {
        return None;
    }
    if let Some(start) = word {
        tokens.push(Token::Word(&value[start..]));
    }
    Some(tokens)
}

/// The keywords every property takes. `None` in the result is `inherit`, and `unset` is the same
/// for an inherited property.
fn global_value(word: &str) -> Option<Option<bool>> {
    match word {
        "initial" => Some(Some(false)),
        "inherit" | "unset" => Some(None),
        _ => None,
    }
}

/// Reads a `font-style` at the start of `tokens`: `normal`, `italic`, or `oblique` with or
/// without an angle. Returns whether it slants the text and the tokens after it.
fn take_style<'t, 'v>(tokens: &'t [Token<'v>]) -> Option<(bool, &'t [Token<'v>])> {
    let (Token::Word(word), rest) = tokens.split_first()? else {
        return None;
    };
    match *word {
        "normal" => Some((false, rest)),
        "italic" => Some((true, rest)),
        "oblique" => match rest.split_first() {
            Some((Token::Word(next), after)) if let Some(degrees) = angle_degrees(next) => {
                // An angle past a right angle is out of range, and upright text has none.
                (degrees.abs() <= 90.0).then_some((degrees != 0.0, after))
            }
            _ => Some((true, rest)),
        },
        _ => None,
    }
}

fn angle_degrees(word: &str) -> Option<f32> {
    let (number, unit) = split_dimension(word)?;
    match unit {
        "deg" => Some(number),
        "grad" => Some(number * 0.9),
        "rad" => Some(number.to_degrees()),
        "turn" => Some(number * 360.0),
        _ => None,
    }
}

/// Whether a `font-weight` is bold: a keyword that is, or a number from 600 to 1000.
fn weight(word: &str) -> Option<bool> {
    match word {
        "bold" | "bolder" => Some(true),
        "normal" | "lighter" => Some(false),
        _ => {
            let (number, "") = split_dimension(word)? else {
                return None;
            };
            (1.0..=1000.0).contains(&number).then_some(number >= 600.0)
        }
    }
}

/// A number and the unit after it, which is empty for a bare number.
fn split_dimension(word: &str) -> Option<(f32, &str)> {
    let digits = word
        .find(|c: char| !matches!(c, '0'..='9' | '.' | '+' | '-'))
        .unwrap_or(word.len());
    let (number, unit) = word.split_at(digits);
    // `1e3px` is a number with an exponent. No font size or weight is written that way.
    number.parse::<f32>().ok().map(|n| (n, unit))
}

fn is_length_or_percentage(word: &str) -> bool {
    const UNITS: &[&str] = &[
        "%", "em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh", "px",
        "pt", "pc", "in", "cm", "mm", "q", "vw", "vh", "vi", "vb", "vmin", "vmax",
    ];
    let is_math = ["calc(", "min(", "max(", "clamp("]
        .iter()
        .any(|f| word.starts_with(f));
    is_math
        || split_dimension(word).is_some_and(|(number, unit)| {
            number >= 0.0 && (UNITS.contains(&unit) || (unit.is_empty() && number == 0.0))
        })
}

fn is_font_size(word: &str) -> bool {
    matches!(
        word,
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "xxx-large"
            | "larger"
            | "smaller"
    ) || is_length_or_percentage(word)
}

fn is_line_height(word: &str) -> bool {
    word == "normal"
        || is_length_or_percentage(word)
        || split_dimension(word).is_some_and(|(number, unit)| number >= 0.0 && unit.is_empty())
}

fn is_stretch(word: &str) -> bool {
    matches!(
        word,
        "ultra-condensed"
            | "extra-condensed"
            | "condensed"
            | "semi-condensed"
            | "semi-expanded"
            | "expanded"
            | "extra-expanded"
            | "ultra-expanded"
    )
}

/// Italics and boldness from a `font` shorthand: up to four of a style, a weight, `small-caps`,
/// and a width in any order, then the size with an optional line height, then the families, such
/// as `italic bold 1em/1.2 serif`. What it leaves out resets to normal. The system fonts
/// (`caption`, `menu`, ...) take the slant and weight of the reader's machine, so they set nothing
/// here.
fn shorthand(tokens: &[Token<'_>]) -> Option<(bool, bool)> {
    let (mut italic, mut bold) = (None, None);
    let (mut has_caps, mut has_stretch, mut normals) = (false, false, 0usize);
    let mut rest = tokens;
    loop {
        let (&Token::Word(word), after) = rest.split_first()? else {
            return None;
        };
        if word == "normal" {
            normals += 1;
        } else if let Some((slanted, after)) = take_style(rest) {
            if italic.replace(slanted).is_some() {
                return None;
            }
            rest = after;
            continue;
        } else if word == "small-caps" {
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
            break;
        }
        rest = after;
    }
    let set = usize::from(italic.is_some())
        + usize::from(bold.is_some())
        + usize::from(has_caps)
        + usize::from(has_stretch);
    if set + normals > 4 {
        return None;
    }
    let (&Token::Word(size), mut families) = rest.split_first()? else {
        return None;
    };
    if !is_font_size(size) {
        return None;
    }
    if let Some((Token::Slash, after)) = families.split_first() {
        let (&Token::Word(height), after) = after.split_first()? else {
            return None;
        };
        if !is_line_height(height) {
            return None;
        }
        families = after;
    }
    let is_family = |family: &[Token<'_>]| match family {
        [Token::Quoted] => true,
        [] => false,
        words => words.iter().all(|t| {
            matches!(t, Token::Word(w) if w.starts_with(|c: char| {
                c.is_alphabetic() || !c.is_ascii() || matches!(c, '_' | '-' | '\\')
            }))
        }),
    };
    families
        .split(|t| *t == Token::Comma)
        .all(is_family)
        .then_some((italic.unwrap_or(false), bold.unwrap_or(false)))
}
