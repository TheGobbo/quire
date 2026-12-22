use thiserror::Error;

use crate::error::MarkupErrorDetail;
use crate::model::{Inline, normalize_inlines};

pub use crate::policy::MAX_MARKUP_BYTES;

/// Maximum nesting depth for recursive inline containers (`<b>`, `<i>`, `<fn>`).
pub const MAX_MARKUP_DEPTH: usize = 16;

/// Typed parse failure returned by [`parse_inlines_markup`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MarkupParseError {
    /// Counting can stop past the limit, so the text may be longer than `bytes`.
    #[error("markup exceeds {} KiB block limit (at least {bytes} bytes)", max_bytes / 1024)]
    TooLarge { bytes: usize, max_bytes: usize },
    #[error("markup must not contain NUL bytes")]
    NulByte,
    #[error("mismatched closing tag '</{found}>' at byte {pos}; expected '</{expected}>'")]
    MismatchedClose {
        found: String,
        expected: String,
        pos: usize,
    },
    #[error("'</br>' at byte {pos} is invalid; <br/> is self-closing")]
    ClosingBr { pos: usize },
    #[error("unexpected closing tag '</{tag}>' at byte {pos}")]
    UnexpectedClose { tag: String, pos: usize },
    #[error("unsupported tag '<{tag}>' at byte {pos}; use canonical '{canonical}'")]
    UnsupportedTagAlias {
        tag: String,
        canonical: &'static str,
        pos: usize,
    },
    #[error("unsupported tag '<{tag}/>' at byte {pos}; use canonical '<br/>'")]
    UnsupportedSelfClosingBrAlias { tag: String, pos: usize },
    #[error("tag '<{tag}/>' at byte {pos} cannot be self-closing; only <br/> is self-closing")]
    InvalidSelfClosing { tag: String, pos: usize },
    #[error(
        "unsupported tag '<{tag}>' at byte {pos}; allowed tags are <b>, <i>, <sup>, <sub>, <br/>, <fn>, and <ruby>BASE<rt>RT</rt></ruby>"
    )]
    UnsupportedTag { tag: String, pos: usize },
    #[error("nested <fn> tag at byte {pos} is not allowed")]
    NestedFootnote { pos: usize },
    #[error("<fn> footnote at byte {pos} must not be empty")]
    EmptyFootnote { pos: usize },
    #[error("<{tag}> at byte {pos} must not be empty")]
    EmptyPlainElement { tag: String, pos: usize },
    #[error("<{tag}> cannot contain nested tags (found tag at byte {pos})")]
    NestedTagInPlainElement { tag: String, pos: usize },
    #[error("<rt> at byte {pos} is only allowed inside <ruby>")]
    RtOutsideRuby { pos: usize },
    #[error("unclosed '<{tag}>' tag; expected '</{tag}>'")]
    UnclosedTag { tag: String },
    #[error("unclosed '<{tag}>' tag starting at byte {pos}; expected '</{tag}>'")]
    UnclosedTagAt { tag: String, pos: usize },
    #[error("markup nesting exceeds maximum depth of {max_depth} at byte {pos}")]
    NestingTooDeep { max_depth: usize, pos: usize },
    #[error("<ruby> base text before '</ruby>' at byte {pos} must be followed by <rt>...</rt>")]
    RubyTrailingBase { pos: usize },
    #[error("<ruby> at byte {pos} must contain base text and <rt>...</rt>")]
    RubyEmpty { pos: usize },
    #[error("<ruby> base text before <rt> at byte {pos} must not be empty")]
    RubyEmptyBase { pos: usize },
    #[error(
        "mismatched closing tag '</{found}>' inside <ruby> at byte {pos}; expected '<rt>' or '</ruby>'"
    )]
    RubyMismatchedClose { found: String, pos: usize },
    #[error(
        "unexpected tag '<{tag}>' inside <ruby> at byte {pos}; only plain base text and <rt>...</rt> are allowed"
    )]
    RubyUnexpectedTag { tag: String, pos: usize },
    #[error("empty numeric character reference '&#;' at byte {pos}")]
    EmptyNumericEntity { pos: usize },
    #[error("invalid numeric character reference '&{body};' at byte {pos}")]
    InvalidNumericEntity { body: String, pos: usize },
    #[error("invalid Unicode scalar value in character reference '&{body};' at byte {pos}")]
    InvalidUnicodeEntity { body: String, pos: usize },
    #[error(
        "unsupported entity '&{body};' at byte {pos}; use literal UTF-8 characters or &amp;, &lt;, &gt;, &quot;, &apos;, or numeric references"
    )]
    UnsupportedEntity { body: String, pos: usize },
    #[error("unescaped '<' or unclosed tag at byte {pos}; escape literal '<' as '&lt;'")]
    UnclosedAngleBracket { pos: usize },
    #[error("unescaped '<' at byte {pos}; escape literal '<' as '&lt;'")]
    UnescapedLt { pos: usize },
    #[error("empty tag '<>' at byte {pos}; escape literal '<' as '&lt;'")]
    EmptyTag { pos: usize },
    #[error("malformed closing tag '</{raw}>' at byte {pos}")]
    MalformedClose { raw: String, pos: usize },
    #[error(
        "malformed or attributed tag '<{raw}>' at byte {pos}; canonical markup tags take no attributes"
    )]
    MalformedSelfClosingTag { raw: String, pos: usize },
    #[error(
        "tag '<{raw}>' at byte {pos} contains attributes or invalid characters; canonical markup tags take no attributes"
    )]
    TagAttributes { raw: String, pos: usize },
}

impl MarkupParseError {
    /// Converts this parse failure into a transport-ready [`MarkupErrorDetail`].
    pub fn to_detail(&self) -> MarkupErrorDetail {
        match self {
            Self::TooLarge { .. } => MarkupErrorDetail::TooLarge,
            Self::NulByte => MarkupErrorDetail::NulByte,
            Self::MismatchedClose {
                found, expected, ..
            } => MarkupErrorDetail::MismatchedClose {
                found: format!("</{found}>"),
                expected: format!("</{expected}>"),
            },
            Self::ClosingBr { .. } => MarkupErrorDetail::ClosingBr,
            Self::UnexpectedClose { tag, .. } => MarkupErrorDetail::UnexpectedClose {
                tag: format!("</{tag}>"),
            },
            Self::UnsupportedTagAlias { tag, canonical, .. } => {
                MarkupErrorDetail::UnsupportedAlias {
                    tag: format!("<{tag}>"),
                    canonical: (*canonical).to_string(),
                }
            }
            Self::UnsupportedSelfClosingBrAlias { tag, .. } => {
                MarkupErrorDetail::UnsupportedAlias {
                    tag: format!("<{tag}/>"),
                    canonical: "<br/>".to_string(),
                }
            }
            Self::InvalidSelfClosing { tag, .. } => MarkupErrorDetail::SelfClosing {
                tag: format!("<{tag}/>"),
            },
            Self::UnsupportedTag { tag, .. } => MarkupErrorDetail::UnsupportedTag {
                tag: format!("<{tag}>"),
            },
            Self::NestedFootnote { .. } => MarkupErrorDetail::NestedFootnote,
            Self::EmptyFootnote { .. } => MarkupErrorDetail::EmptyTag {
                tag: "<fn>".to_string(),
            },
            Self::EmptyPlainElement { tag, .. } => MarkupErrorDetail::EmptyTag {
                tag: format!("<{tag}>"),
            },
            Self::NestedTagInPlainElement { tag, .. } => MarkupErrorDetail::NestedInPlainTag {
                tag: format!("<{tag}>"),
            },
            Self::RtOutsideRuby { .. } => MarkupErrorDetail::RtOutsideRuby,
            Self::UnclosedTag { tag } | Self::UnclosedTagAt { tag, .. } => {
                MarkupErrorDetail::UnclosedTag {
                    tag: format!("<{tag}>"),
                    expected: format!("</{tag}>"),
                }
            }
            Self::NestingTooDeep { max_depth, .. } => {
                MarkupErrorDetail::NestingTooDeep { max: *max_depth }
            }
            Self::RubyTrailingBase { .. }
            | Self::RubyEmpty { .. }
            | Self::RubyEmptyBase { .. }
            | Self::RubyMismatchedClose { .. }
            | Self::RubyUnexpectedTag { .. } => MarkupErrorDetail::RubyFormat,
            Self::EmptyNumericEntity { .. } => MarkupErrorDetail::InvalidEntity {
                entity: "&#;".to_string(),
            },
            Self::InvalidNumericEntity { body, .. }
            | Self::InvalidUnicodeEntity { body, .. }
            | Self::UnsupportedEntity { body, .. } => MarkupErrorDetail::InvalidEntity {
                entity: format!("&{body};"),
            },
            Self::UnclosedAngleBracket { .. }
            | Self::UnescapedLt { .. }
            | Self::EmptyTag { .. } => MarkupErrorDetail::UnescapedLt,
            Self::MalformedClose { raw, .. } => MarkupErrorDetail::MalformedClose {
                tag: format!("</{raw}>"),
            },
            Self::MalformedSelfClosingTag { raw, .. } | Self::TagAttributes { raw, .. } => {
                MarkupErrorDetail::TagAttributes {
                    tag: format!("<{raw}>"),
                }
            }
        }
    }
}

/// Serializes `Inline[]` into Quire's lossless canonical inline markup:
/// `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, and `<ruby>BASE<rt>RT</rt></ruby>`.
pub fn format_inlines_markup(inlines: &[Inline]) -> String {
    let mut out = String::new();
    write_inlines_markup(inlines, &mut |s| out.push_str(s));
    out
}

pub(super) fn markup_bytes(inlines: &[Inline]) -> i64 {
    let mut bytes = 0;
    write_inlines_markup(inlines, &mut |s| bytes += s.len() as i64);
    bytes
}

/// Imports may already exceed the editor's payload limit. Keep an edit that shrinks
/// one such block available even when several steps are needed to reach the limit.
pub(super) fn check_markup_growth<'a>(
    runs: impl Iterator<Item = &'a Vec<Inline>>,
    delta: i64,
) -> Result<(), MarkupParseError> {
    if delta > 0 {
        let before: i64 = runs.map(|run| markup_bytes(run)).sum();
        check_markup_size(before + delta)?;
    }
    Ok(())
}

pub(super) fn check_markup_size(bytes: i64) -> Result<(), MarkupParseError> {
    if bytes > MAX_MARKUP_BYTES as i64 {
        return Err(MarkupParseError::TooLarge {
            bytes: usize::try_from(bytes).unwrap_or(usize::MAX),
            max_bytes: MAX_MARKUP_BYTES,
        });
    }
    Ok(())
}

/// Bytes of markup that `text` takes in a leaf like `leaf`, tags and reading included. Without one
/// it goes on from other text of its leaf and adds only itself.
pub(super) fn leaf_markup_bytes(leaf: Option<&Inline>, text: &str) -> i64 {
    let mut bytes = 0;
    let mut count = |s: &str| bytes += s.len() as i64;
    match leaf {
        Some(leaf) => write_leaf_markup(leaf, text, &mut count),
        None => push_escaped_text(&mut count, text),
    }
    bytes
}

fn write_inlines_markup(inlines: &[Inline], out: &mut dyn FnMut(&str)) {
    for inline in inlines {
        match inline {
            Inline::Strong(children) => {
                out("<b>");
                write_inlines_markup(children, out);
                out("</b>");
            }
            Inline::Emphasis(children) => {
                out("<i>");
                write_inlines_markup(children, out);
                out("</i>");
            }
            Inline::Footnote(children) => {
                out("<fn>");
                write_inlines_markup(children, out);
                out("</fn>");
            }
            Inline::Text(text)
            | Inline::Superscript(text)
            | Inline::Subscript(text)
            | Inline::Ruby { base: text, .. } => write_leaf_markup(inline, text, out),
            Inline::LineBreak => write_leaf_markup(inline, "", out),
        }
    }
}

/// Writes `text` as the text of `leaf`. A line break has none.
fn write_leaf_markup(leaf: &Inline, text: &str, out: &mut dyn FnMut(&str)) {
    let (open, close) = match leaf {
        Inline::LineBreak => return out("<br/>"),
        Inline::Superscript(_) => ("<sup>", "</sup>"),
        Inline::Subscript(_) => ("<sub>", "</sub>"),
        Inline::Ruby { .. } => ("<ruby>", "</rt></ruby>"),
        _ => ("", ""),
    };
    out(open);
    push_escaped_text(out, text);
    if let Inline::Ruby { annotation, .. } = leaf {
        out("<rt>");
        push_escaped_text(out, annotation);
    }
    out(close);
}

fn push_escaped_text(out: &mut dyn FnMut(&str), s: &str) {
    let mut start = 0;
    for (index, byte) in s.bytes().enumerate() {
        let entity = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            _ => continue,
        };
        out(&s[start..index]);
        out(entity);
        start = index + 1;
    }
    out(&s[start..]);
}

/// Parses Quire's canonical inline markup into a normalized `Vec<Inline>`.
///
/// Supported tags: `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>` (also `<br>` / `<br />`),
/// `<fn>`, and `<ruby>BASE<rt>RT</rt></ruby>`.
/// Unknown tags, tag attributes, unclosed/mismatched tags, nested `<fn>`, and nested tags
/// inside `<sup>`, `<sub>`, `<ruby>`, or `<rt>` are rejected with actionable errors.
pub fn parse_inlines_markup(input: &str) -> Result<Vec<Inline>, MarkupParseError> {
    check_markup_size(input.len() as i64)?;
    if input.contains('\0') {
        return Err(MarkupParseError::NulByte);
    }
    let mut parser = MarkupParser { input, pos: 0 };
    let nodes = parser.parse_sequence(None, 0, false)?;
    Ok(normalize_inlines(nodes))
}

#[derive(Debug, PartialEq, Eq)]
enum TagKind<'a> {
    Open(&'a str),
    Close(&'a str),
    SelfClosing(&'a str),
}

struct MarkupParser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> MarkupParser<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn parse_sequence(
        &mut self,
        closing_tag: Option<&str>,
        depth: usize,
        in_footnote: bool,
    ) -> Result<Vec<Inline>, MarkupParseError> {
        let mut out = Vec::new();
        while self.pos < self.input.len() {
            let text = self.read_text_until_lt()?;
            if !text.is_empty() {
                out.push(Inline::Text(text));
            }
            if self.pos >= self.input.len() {
                break;
            }
            let tag_start = self.pos;
            let tag = self.parse_tag()?;
            match tag {
                TagKind::Close(name) => match closing_tag {
                    Some(expected) if expected == name => return Ok(out),
                    Some(expected) => {
                        return Err(MarkupParseError::MismatchedClose {
                            found: name.to_string(),
                            expected: expected.to_string(),
                            pos: tag_start,
                        });
                    }
                    None => {
                        if name == "br" {
                            return Err(MarkupParseError::ClosingBr { pos: tag_start });
                        }
                        return Err(MarkupParseError::UnexpectedClose {
                            tag: name.to_string(),
                            pos: tag_start,
                        });
                    }
                },
                TagKind::SelfClosing("br") | TagKind::Open("br") => {
                    out.push(Inline::LineBreak);
                }
                TagKind::SelfClosing(name) if name.eq_ignore_ascii_case("br") => {
                    return Err(MarkupParseError::UnsupportedSelfClosingBrAlias {
                        tag: name.to_string(),
                        pos: tag_start,
                    });
                }
                TagKind::SelfClosing(name) => {
                    return Err(MarkupParseError::InvalidSelfClosing {
                        tag: name.to_string(),
                        pos: tag_start,
                    });
                }
                TagKind::Open("b") => {
                    self.check_depth(depth, tag_start)?;
                    let children = self.parse_sequence(Some("b"), depth + 1, in_footnote)?;
                    if !children.is_empty() {
                        out.push(Inline::Strong(children));
                    }
                }
                TagKind::Open("i") => {
                    self.check_depth(depth, tag_start)?;
                    let children = self.parse_sequence(Some("i"), depth + 1, in_footnote)?;
                    if !children.is_empty() {
                        out.push(Inline::Emphasis(children));
                    }
                }
                TagKind::Open("fn") => {
                    if in_footnote {
                        return Err(MarkupParseError::NestedFootnote { pos: tag_start });
                    }
                    self.check_depth(depth, tag_start)?;
                    let children = self.parse_sequence(Some("fn"), depth + 1, true)?;
                    let mut plain = String::new();
                    for c in &children {
                        c.plain_text(&mut plain);
                    }
                    if plain.trim().is_empty() {
                        return Err(MarkupParseError::EmptyFootnote { pos: tag_start });
                    }
                    out.push(Inline::Footnote(children));
                }
                TagKind::Open("sup") => {
                    let text = self.parse_plain_element("sup", tag_start)?;
                    out.push(Inline::Superscript(text));
                }
                TagKind::Open("sub") => {
                    let text = self.parse_plain_element("sub", tag_start)?;
                    out.push(Inline::Subscript(text));
                }
                TagKind::Open("ruby") => {
                    let rubies = self.parse_ruby_element(tag_start)?;
                    out.extend(rubies);
                }
                TagKind::Open("rt") => {
                    return Err(MarkupParseError::RtOutsideRuby { pos: tag_start });
                }
                TagKind::Open(other) => {
                    return Err(unsupported_tag_error(other, tag_start));
                }
            }
        }

        if let Some(expected) = closing_tag {
            return Err(MarkupParseError::UnclosedTag {
                tag: expected.to_string(),
            });
        }
        Ok(out)
    }

    fn check_depth(&self, depth: usize, tag_start: usize) -> Result<(), MarkupParseError> {
        if depth >= MAX_MARKUP_DEPTH {
            return Err(MarkupParseError::NestingTooDeep {
                max_depth: MAX_MARKUP_DEPTH,
                pos: tag_start,
            });
        }
        Ok(())
    }

    fn parse_plain_element(
        &mut self,
        name: &str,
        open_pos: usize,
    ) -> Result<String, MarkupParseError> {
        let text = self.read_text_until_lt()?;
        if self.pos >= self.input.len() {
            return Err(MarkupParseError::UnclosedTagAt {
                tag: name.to_string(),
                pos: open_pos,
            });
        }
        let next_pos = self.pos;
        match self.parse_tag()? {
            TagKind::Close(close) if close == name => {
                if text.is_empty() {
                    return Err(MarkupParseError::EmptyPlainElement {
                        tag: name.to_string(),
                        pos: open_pos,
                    });
                }
                Ok(text)
            }
            TagKind::Close(other) => Err(MarkupParseError::MismatchedClose {
                found: other.to_string(),
                expected: name.to_string(),
                pos: next_pos,
            }),
            TagKind::Open(_) | TagKind::SelfClosing(_) => {
                Err(MarkupParseError::NestedTagInPlainElement {
                    tag: name.to_string(),
                    pos: next_pos,
                })
            }
        }
    }

    fn parse_ruby_element(&mut self, open_pos: usize) -> Result<Vec<Inline>, MarkupParseError> {
        let mut out = Vec::new();
        loop {
            let base = self.read_text_until_lt()?;
            if self.pos >= self.input.len() {
                return Err(MarkupParseError::UnclosedTagAt {
                    tag: "ruby".to_string(),
                    pos: open_pos,
                });
            }
            let next_pos = self.pos;
            match self.parse_tag()? {
                TagKind::Close("ruby") => {
                    if !base.is_empty() {
                        return Err(MarkupParseError::RubyTrailingBase { pos: next_pos });
                    }
                    if out.is_empty() {
                        return Err(MarkupParseError::RubyEmpty { pos: open_pos });
                    }
                    return Ok(out);
                }
                TagKind::Open("rt") => {
                    if base.is_empty() {
                        return Err(MarkupParseError::RubyEmptyBase { pos: next_pos });
                    }
                    let annotation = self.parse_plain_element("rt", next_pos)?;
                    out.push(Inline::Ruby { base, annotation });
                }
                TagKind::Close(other) => {
                    return Err(MarkupParseError::RubyMismatchedClose {
                        found: other.to_string(),
                        pos: next_pos,
                    });
                }
                TagKind::Open(other) | TagKind::SelfClosing(other) => {
                    return Err(MarkupParseError::RubyUnexpectedTag {
                        tag: other.to_string(),
                        pos: next_pos,
                    });
                }
            }
        }
    }

    fn read_text_until_lt(&mut self) -> Result<String, MarkupParseError> {
        let mut out = String::new();
        let bytes = self.input.as_bytes();
        let mut chunk_start = self.pos;

        while self.pos < bytes.len() {
            match bytes[self.pos] {
                b'<' => break,
                b'&' => {
                    if self.pos > chunk_start {
                        out.push_str(&self.input[chunk_start..self.pos]);
                    }
                    let ch = self.parse_entity_or_literal_amp()?;
                    out.push(ch);
                    chunk_start = self.pos;
                }
                _ => self.pos += 1,
            }
        }
        if self.pos > chunk_start {
            out.push_str(&self.input[chunk_start..self.pos]);
        }
        Ok(out)
    }

    fn parse_entity_or_literal_amp(&mut self) -> Result<char, MarkupParseError> {
        let start = self.pos;
        let rest = &self.rest()[1..];
        let mut scan = 0usize;
        let bytes = rest.as_bytes();
        while scan < bytes.len() {
            let b = bytes[scan];
            if b == b';' {
                break;
            }
            if !(b.is_ascii_alphanumeric() || b == b'#') {
                // Not an entity candidate (e.g. "A & B; C" or bare "&"): keep '&' literal.
                self.pos += 1;
                return Ok('&');
            }
            scan += 1;
        }
        if scan == 0 || scan >= bytes.len() || bytes[scan] != b';' {
            self.pos += 1;
            return Ok('&');
        }
        let semi = scan;
        let body = &rest[..semi];
        if let Some(num) = body.strip_prefix('#') {
            if num.is_empty() {
                return Err(MarkupParseError::EmptyNumericEntity { pos: start });
            }
            let (codepoint, valid_syntax) =
                if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                    let valid = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
                    let trimmed = hex.trim_start_matches('0');
                    let parsed = if !valid {
                        None
                    } else if trimmed.is_empty() {
                        Some(0u32)
                    } else {
                        u32::from_str_radix(trimmed, 16).ok()
                    };
                    (parsed, valid)
                } else {
                    let valid = num.bytes().all(|b| b.is_ascii_digit());
                    let trimmed = num.trim_start_matches('0');
                    let parsed = if !valid {
                        None
                    } else if trimmed.is_empty() {
                        Some(0u32)
                    } else {
                        trimmed.parse::<u32>().ok()
                    };
                    (parsed, valid)
                };
            if !valid_syntax {
                return Err(MarkupParseError::InvalidNumericEntity {
                    body: body.to_string(),
                    pos: start,
                });
            }
            let Some(ch) = codepoint.and_then(char::from_u32).filter(|&c| c != '\0') else {
                return Err(MarkupParseError::InvalidUnicodeEntity {
                    body: body.to_string(),
                    pos: start,
                });
            };
            self.pos = start + 1 + semi + 1;
            return Ok(ch);
        }

        let is_named_candidate = body.as_bytes()[0].is_ascii_alphabetic()
            && body.bytes().all(|b| b.is_ascii_alphanumeric());
        if !is_named_candidate {
            self.pos += 1;
            return Ok('&');
        }

        let decoded = match body {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                return Err(MarkupParseError::UnsupportedEntity {
                    body: body.to_string(),
                    pos: start,
                });
            }
        };
        self.pos = start + 1 + semi + 1;
        Ok(decoded)
    }

    fn parse_tag(&mut self) -> Result<TagKind<'a>, MarkupParseError> {
        let start = self.pos;
        debug_assert_eq!(self.input.as_bytes()[start], b'<');
        let after_lt = &self.input[start + 1..];
        let Some(gt_rel) = after_lt.find('>') else {
            return Err(MarkupParseError::UnclosedAngleBracket { pos: start });
        };
        let inner = &after_lt[..gt_rel];
        if inner.contains('<') {
            return Err(MarkupParseError::UnescapedLt { pos: start });
        }
        if inner.is_empty() {
            return Err(MarkupParseError::EmptyTag { pos: start });
        }

        let first = inner.as_bytes()[0];
        if first != b'/' && !first.is_ascii_alphabetic() {
            return Err(MarkupParseError::UnescapedLt { pos: start });
        }

        self.pos = start + 1 + gt_rel + 1;

        if let Some(close_raw) = inner.strip_prefix('/') {
            if close_raw.is_empty() || !close_raw.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(MarkupParseError::MalformedClose {
                    raw: close_raw.to_string(),
                    pos: start,
                });
            }
            return Ok(TagKind::Close(close_raw));
        }

        if let Some(self_close_raw) = inner.strip_suffix('/') {
            let trimmed = self_close_raw.trim_end_matches(' ');
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(MarkupParseError::MalformedSelfClosingTag {
                    raw: inner.to_string(),
                    pos: start,
                });
            }
            return Ok(TagKind::SelfClosing(trimmed));
        }

        if !inner.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(MarkupParseError::TagAttributes {
                raw: inner.to_string(),
                pos: start,
            });
        }

        Ok(TagKind::Open(inner))
    }
}

fn unsupported_tag_error(tag: &str, pos: usize) -> MarkupParseError {
    let canonical = match tag {
        "strong" | "B" | "STRONG" => Some("<b>...</b>"),
        "em" | "I" | "EM" => Some("<i>...</i>"),
        "BR" => Some("<br/>"),
        "SUP" => Some("<sup>...</sup>"),
        "SUB" => Some("<sub>...</sub>"),
        "FN" => Some("<fn>...</fn>"),
        "RUBY" => Some("<ruby>BASE<rt>RT</rt></ruby>"),
        _ => None,
    };
    match canonical {
        Some(canonical) => MarkupParseError::UnsupportedTagAlias {
            tag: tag.to_string(),
            canonical,
            pos,
        },
        None => MarkupParseError::UnsupportedTag {
            tag: tag.to_string(),
            pos,
        },
    }
}
