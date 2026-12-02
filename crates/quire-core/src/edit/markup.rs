use crate::model::Inline;

/// Hard size cap for a single block's canonical markup payload (512 KiB).
pub const MAX_MARKUP_BYTES: usize = 512 * 1024;

/// Maximum nesting depth for recursive inline containers (`<b>`, `<i>`, `<fn>`).
pub const MAX_MARKUP_DEPTH: usize = 16;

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

/// Serializes `Inline[]` into Quire's lossless canonical inline markup:
/// `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>`, `<fn>`, and `<ruby>BASE<rt>RT</rt></ruby>`.
pub fn format_inlines_markup(inlines: &[Inline]) -> String {
    let mut out = String::new();
    write_inlines_markup(inlines, &mut out);
    out
}

fn write_inlines_markup(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => push_escaped_text(out, s),
            Inline::Strong(children) => {
                out.push_str("<b>");
                write_inlines_markup(children, out);
                out.push_str("</b>");
            }
            Inline::Emphasis(children) => {
                out.push_str("<i>");
                write_inlines_markup(children, out);
                out.push_str("</i>");
            }
            Inline::Superscript(s) => {
                out.push_str("<sup>");
                push_escaped_text(out, s);
                out.push_str("</sup>");
            }
            Inline::Subscript(s) => {
                out.push_str("<sub>");
                push_escaped_text(out, s);
                out.push_str("</sub>");
            }
            Inline::LineBreak => out.push_str("<br/>"),
            Inline::Footnote(children) => {
                out.push_str("<fn>");
                write_inlines_markup(children, out);
                out.push_str("</fn>");
            }
            Inline::Ruby { base, annotation } => {
                out.push_str("<ruby>");
                push_escaped_text(out, base);
                out.push_str("<rt>");
                push_escaped_text(out, annotation);
                out.push_str("</rt></ruby>");
            }
        }
    }
}

fn push_escaped_text(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            _ => out.push(ch),
        }
    }
}

/// Parses Quire's canonical inline markup into a normalized `Vec<Inline>`.
///
/// Supported tags: `<b>`, `<i>`, `<sup>`, `<sub>`, `<br/>` (also `<br>` / `<br />`),
/// `<fn>`, and `<ruby>BASE<rt>RT</rt></ruby>`.
/// Unknown tags, tag attributes, unclosed/mismatched tags, nested `<fn>`, and nested tags
/// inside `<sup>`, `<sub>`, `<ruby>`, or `<rt>` are rejected with actionable errors.
pub fn parse_inlines_markup(input: &str) -> Result<Vec<Inline>, String> {
    if input.len() > MAX_MARKUP_BYTES {
        return Err(format!(
            "markup exceeds {} KiB block limit ({} bytes)",
            MAX_MARKUP_BYTES / 1024,
            input.len()
        ));
    }
    if input.contains('\0') {
        return Err("markup must not contain NUL bytes".into());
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
    ) -> Result<Vec<Inline>, String> {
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
                        return Err(format!(
                            "mismatched closing tag '</{name}>' at byte {tag_start}; expected '</{expected}>'"
                        ));
                    }
                    None => {
                        if name == "br" {
                            return Err(format!(
                                "'</br>' at byte {tag_start} is invalid; <br/> is self-closing"
                            ));
                        }
                        return Err(format!(
                            "unexpected closing tag '</{name}>' at byte {tag_start}"
                        ));
                    }
                },
                TagKind::SelfClosing("br") | TagKind::Open("br") => {
                    out.push(Inline::LineBreak);
                }
                TagKind::SelfClosing(name) if name.eq_ignore_ascii_case("br") => {
                    return Err(format!(
                        "unsupported tag '<{name}/>' at byte {tag_start}; use canonical '<br/>'"
                    ));
                }
                TagKind::SelfClosing(name) => {
                    return Err(format!(
                        "tag '<{name}/>' at byte {tag_start} cannot be self-closing; only <br/> is self-closing"
                    ));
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
                        return Err(format!(
                            "nested <fn> tag at byte {tag_start} is not allowed"
                        ));
                    }
                    self.check_depth(depth, tag_start)?;
                    let children = self.parse_sequence(Some("fn"), depth + 1, true)?;
                    let mut plain = String::new();
                    for c in &children {
                        c.plain_text(&mut plain);
                    }
                    if plain.trim().is_empty() {
                        return Err(format!(
                            "<fn> footnote at byte {tag_start} must not be empty"
                        ));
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
                    return Err(format!(
                        "<rt> at byte {tag_start} is only allowed inside <ruby>"
                    ));
                }
                TagKind::Open(other) => {
                    return Err(unsupported_tag_error(other, tag_start));
                }
            }
        }

        if let Some(expected) = closing_tag {
            return Err(format!(
                "unclosed '<{expected}>' tag; expected '</{expected}>'"
            ));
        }
        Ok(out)
    }

    fn check_depth(&self, depth: usize, tag_start: usize) -> Result<(), String> {
        if depth >= MAX_MARKUP_DEPTH {
            return Err(format!(
                "markup nesting exceeds maximum depth of {MAX_MARKUP_DEPTH} at byte {tag_start}"
            ));
        }
        Ok(())
    }

    fn parse_plain_element(&mut self, name: &str, open_pos: usize) -> Result<String, String> {
        let text = self.read_text_until_lt()?;
        if self.pos >= self.input.len() {
            return Err(format!(
                "unclosed '<{name}>' tag starting at byte {open_pos}; expected '</{name}>'"
            ));
        }
        let next_pos = self.pos;
        match self.parse_tag()? {
            TagKind::Close(close) if close == name => {
                if text.is_empty() {
                    return Err(format!("<{name}> at byte {open_pos} must not be empty"));
                }
                Ok(text)
            }
            TagKind::Close(other) => Err(format!(
                "mismatched closing tag '</{other}>' at byte {next_pos}; expected '</{name}>'"
            )),
            TagKind::Open(_) | TagKind::SelfClosing(_) => Err(format!(
                "<{name}> cannot contain nested tags (found tag at byte {next_pos})"
            )),
        }
    }

    fn parse_ruby_element(&mut self, open_pos: usize) -> Result<Vec<Inline>, String> {
        let mut out = Vec::new();
        loop {
            let base = self.read_text_until_lt()?;
            if self.pos >= self.input.len() {
                return Err(format!(
                    "unclosed '<ruby>' tag starting at byte {open_pos}; expected '</ruby>'"
                ));
            }
            let next_pos = self.pos;
            match self.parse_tag()? {
                TagKind::Close("ruby") => {
                    if !base.is_empty() {
                        return Err(format!(
                            "<ruby> base text before '</ruby>' at byte {next_pos} must be followed by <rt>...</rt>"
                        ));
                    }
                    if out.is_empty() {
                        return Err(format!(
                            "<ruby> at byte {open_pos} must contain base text and <rt>...</rt>"
                        ));
                    }
                    return Ok(out);
                }
                TagKind::Open("rt") => {
                    if base.is_empty() {
                        return Err(format!(
                            "<ruby> base text before <rt> at byte {next_pos} must not be empty"
                        ));
                    }
                    let annotation = self.parse_plain_element("rt", next_pos)?;
                    out.push(Inline::Ruby { base, annotation });
                }
                TagKind::Close(other) => {
                    return Err(format!(
                        "mismatched closing tag '</{other}>' inside <ruby> at byte {next_pos}; expected '<rt>' or '</ruby>'"
                    ));
                }
                TagKind::Open(other) | TagKind::SelfClosing(other) => {
                    return Err(format!(
                        "unexpected tag '<{other}>' inside <ruby> at byte {next_pos}; only plain base text and <rt>...</rt> are allowed"
                    ));
                }
            }
        }
    }

    fn read_text_until_lt(&mut self) -> Result<String, String> {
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

    fn parse_entity_or_literal_amp(&mut self) -> Result<char, String> {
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
                return Err(format!(
                    "empty numeric character reference '&#;' at byte {start}"
                ));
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
                return Err(format!(
                    "invalid numeric character reference '&{body};' at byte {start}"
                ));
            }
            let Some(ch) = codepoint.and_then(char::from_u32).filter(|&c| c != '\0') else {
                return Err(format!(
                    "invalid Unicode scalar value in character reference '&{body};' at byte {start}"
                ));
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
                return Err(format!(
                    "unsupported entity '&{body};' at byte {start}; use literal UTF-8 characters or &amp;, &lt;, &gt;, &quot;, &apos;, or numeric references"
                ));
            }
        };
        self.pos = start + 1 + semi + 1;
        Ok(decoded)
    }

    fn parse_tag(&mut self) -> Result<TagKind<'a>, String> {
        let start = self.pos;
        debug_assert_eq!(self.input.as_bytes()[start], b'<');
        let after_lt = &self.input[start + 1..];
        let Some(gt_rel) = after_lt.find('>') else {
            return Err(format!(
                "unescaped '<' or unclosed tag at byte {start}; escape literal '<' as '&lt;'"
            ));
        };
        let inner = &after_lt[..gt_rel];
        if inner.contains('<') {
            return Err(format!(
                "unescaped '<' at byte {start}; escape literal '<' as '&lt;'"
            ));
        }
        if inner.is_empty() {
            return Err(format!(
                "empty tag '<>' at byte {start}; escape literal '<' as '&lt;'"
            ));
        }

        let first = inner.as_bytes()[0];
        if first != b'/' && !first.is_ascii_alphabetic() {
            return Err(format!(
                "unescaped '<' at byte {start}; escape literal '<' as '&lt;'"
            ));
        }

        self.pos = start + 1 + gt_rel + 1;

        if let Some(close_raw) = inner.strip_prefix('/') {
            if close_raw.is_empty() || !close_raw.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(format!(
                    "malformed closing tag '</{close_raw}>' at byte {start}"
                ));
            }
            return Ok(TagKind::Close(close_raw));
        }

        if let Some(self_close_raw) = inner.strip_suffix('/') {
            let trimmed = self_close_raw.trim_end_matches(' ');
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
                return Err(format!(
                    "malformed or attributed tag '<{inner}>' at byte {start}; canonical markup tags take no attributes"
                ));
            }
            return Ok(TagKind::SelfClosing(trimmed));
        }

        if !inner.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!(
                "tag '<{inner}>' at byte {start} contains attributes or invalid characters; canonical markup tags take no attributes"
            ));
        }

        Ok(TagKind::Open(inner))
    }
}

fn unsupported_tag_error(tag: &str, pos: usize) -> String {
    match tag {
        "strong" | "B" | "STRONG" => {
            format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<b>...</b>'")
        }
        "em" | "I" | "EM" => {
            format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<i>...</i>'")
        }
        "BR" => format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<br/>'"),
        "SUP" => format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<sup>...</sup>'"),
        "SUB" => format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<sub>...</sub>'"),
        "FN" => format!("unsupported tag '<{tag}>' at byte {pos}; use canonical '<fn>...</fn>'"),
        "RUBY" => format!(
            "unsupported tag '<{tag}>' at byte {pos}; use canonical '<ruby>BASE<rt>RT</rt></ruby>'"
        ),
        _ => format!(
            "unsupported tag '<{tag}>' at byte {pos}; allowed tags are <b>, <i>, <sup>, <sub>, <br/>, <fn>, and <ruby>BASE<rt>RT</rt></ruby>"
        ),
    }
}
