use crate::importer::ImportContext;
use crate::importer::postprocess::collapse_title_ws;
use crate::model::PageDirection;
use crate::warning_classify::{StructuredWarning, WarningDetail};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MdDirection {
    Ltr,
    Rtl,
    VerticalRl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MdStructureHint {
    Parts,
    Flat,
}

#[derive(Default)]
pub(super) struct Frontmatter {
    pub(super) title: Option<String>,
    pub(super) authors: Vec<String>,
    pub(super) language: Option<String>,
    pub(super) structure_hint: Option<MdStructureHint>,
    pub(super) dir: Option<MdDirection>,
    /// The side of the spine alone, as Pandoc writes it for EPUB (`page-progression-direction`).
    pub(super) page_direction: Option<PageDirection>,
}

fn parse_md_direction(raw: &str) -> Option<MdDirection> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some(MdDirection::Rtl),
        "ltr" => Some(MdDirection::Ltr),
        "vertical-rl" | "vertical_rl" | "ttb-rl" => Some(MdDirection::VerticalRl),
        _ => None,
    }
}

struct ActiveBlockScalar {
    key: String,
    parent_indent: usize,
    lines: Vec<String>,
}

fn finish_yaml_block_scalar(fm: &mut Frontmatter, scalar: ActiveBlockScalar) {
    let joined = collapse_title_ws(&scalar.lines.join(" "));
    if joined.is_empty() {
        return;
    }
    match scalar.key.as_str() {
        "title" => {
            fm.title = Some(joined);
        }
        "author" | "authors" => {
            fm.authors.push(joined);
        }
        "lang" | "language" => {
            fm.language = Some(joined);
        }
        "dir" | "direction" => {
            if let Some(d) = parse_md_direction(&joined) {
                fm.dir = Some(d);
            }
        }
        "writing-mode" | "writing_mode"
            if parse_md_direction(&joined) == Some(MdDirection::VerticalRl) =>
        {
            fm.dir = Some(MdDirection::VerticalRl);
        }
        _ => {}
    }
}

fn looks_like_yaml_mapping_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    let mut i = 1usize;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
    {
        i += 1;
    }
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    bytes.get(i) == Some(&b':') && !line[i..].starts_with("://")
}

pub(super) fn parse_frontmatter(
    lines: &[&str],
    ctx: &mut ImportContext<'_>,
) -> (Frontmatter, usize) {
    let Some(&first) = lines.first() else {
        return (Frontmatter::default(), 0);
    };
    if first.trim_end() != "---" {
        return (Frontmatter::default(), 0);
    }
    // Only enter YAML frontmatter when line 2 is a non-empty YAML mapping key (`key:`),
    // or a YAML comment (`# ...`) directly followed (without blank lines) by a mapping key.
    // A leading `---` followed by a blank line, `# Heading`, or prose is a thematic break,
    // never frontmatter that could silently drop manuscript text.
    let mut first_key_idx = 1usize;
    while let Some(&candidate) = lines.get(first_key_idx) {
        if candidate.trim_start().starts_with('#') {
            first_key_idx += 1;
        } else {
            break;
        }
    }
    let Some(&first_mapping) = lines.get(first_key_idx) else {
        return (Frontmatter::default(), 0);
    };
    if !looks_like_yaml_mapping_line(first_mapping) {
        return (Frontmatter::default(), 0);
    }
    let Some(close_rel) = lines[1..]
        .iter()
        .position(|l| matches!(l.trim_end(), "---" | "..."))
    else {
        ctx.warnings
            .push_structured_summary(StructuredWarning::from(
                WarningDetail::MarkdownMalformedFrontmatter,
            ));
        return (Frontmatter::default(), 0);
    };
    let fm_lines = &lines[1..1 + close_rel];
    let after_fence = close_rel + 2;
    let mut fm = Frontmatter::default();
    let mut active_list_key: Option<String> = None;
    let mut active_block_scalar: Option<ActiveBlockScalar> = None;
    let mut saw_blank_outside_scalar = false;
    let mut saw_known_meta_key = false;

    for &raw in fm_lines {
        let trimmed = raw.trim();
        let line_indent = yaml_leading_indent(raw);

        if let Some(ref mut scalar) = active_block_scalar {
            if trimmed.is_empty() || line_indent > scalar.parent_indent {
                if !trimmed.is_empty()
                    && matches!(
                        scalar.key.as_str(),
                        "title" | "author" | "authors" | "lang" | "language"
                    )
                {
                    scalar.lines.push(trimmed.to_string());
                }
                continue;
            }
            if let Some(done) = active_block_scalar.take() {
                finish_yaml_block_scalar(&mut fm, done);
            }
        }

        if trimmed.is_empty() {
            saw_blank_outside_scalar = true;
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(item_raw) = trimmed.strip_prefix("- ") {
            let Some(ref key) = active_list_key else {
                if !saw_blank_outside_scalar || saw_known_meta_key {
                    ctx.warnings
                        .push_structured_summary(StructuredWarning::from(
                            WarningDetail::MarkdownMalformedFrontmatter,
                        ));
                }
                return (Frontmatter::default(), 0);
            };
            if matches!(key.as_str(), "author" | "authors") {
                let val = unquote_yaml_scalar(item_raw);
                if !val.is_empty() {
                    fm.authors.push(val);
                }
            }
            continue;
        }
        // Reject non-list lines without a valid `key: value` pair, returning 0 so manuscript
        // prose between leading `---` and a later `---` scene break is never silently lost.
        let Some((key_raw, val_raw)) = trimmed.split_once(':') else {
            if !saw_blank_outside_scalar || saw_known_meta_key {
                ctx.warnings
                    .push_structured_summary(StructuredWarning::from(
                        WarningDetail::MarkdownMalformedFrontmatter,
                    ));
            }
            return (Frontmatter::default(), 0);
        };
        let key = key_raw.trim().to_ascii_lowercase();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            if !saw_blank_outside_scalar || saw_known_meta_key {
                ctx.warnings
                    .push_structured_summary(StructuredWarning::from(
                        WarningDetail::MarkdownMalformedFrontmatter,
                    ));
            }
            return (Frontmatter::default(), 0);
        }
        if matches!(
            key.as_str(),
            "title"
                | "author"
                | "authors"
                | "lang"
                | "language"
                | "quire_structure"
                | "subtitle"
                | "date"
                | "publisher"
                | "isbn"
                | "description"
                | "abstract"
                | "tags"
                | "keywords"
                | "dir"
                | "direction"
                | "writing-mode"
                | "writing_mode"
                | "page-progression-direction"
        ) {
            saw_known_meta_key = true;
        }
        let val_trim = val_raw.trim();
        if val_trim.is_empty() {
            active_list_key = Some(key);
            continue;
        }
        active_list_key = None;
        if is_yaml_block_scalar(val_trim) {
            active_block_scalar = Some(ActiveBlockScalar {
                key,
                parent_indent: line_indent,
                lines: Vec::new(),
            });
            continue;
        }
        match key.as_str() {
            "title" => {
                let s = unquote_yaml_scalar(val_trim);
                if !s.is_empty() {
                    fm.title = Some(s);
                }
            }
            "author" | "authors" => {
                if val_trim.starts_with('[') && val_trim.ends_with(']') {
                    let inner = &val_trim[1..val_trim.len() - 1];
                    for part in split_yaml_inline_list(inner) {
                        let s = unquote_yaml_scalar(&part);
                        if !s.is_empty() {
                            fm.authors.push(s);
                        }
                    }
                } else {
                    let s = unquote_yaml_scalar(val_trim);
                    if !s.is_empty() {
                        fm.authors.push(s);
                    }
                }
            }
            "lang" | "language" => {
                let s = unquote_yaml_scalar(val_trim);
                if !s.is_empty() {
                    fm.language = Some(s);
                }
            }
            "quire_structure" => {
                let s = unquote_yaml_scalar(val_trim).to_ascii_lowercase();
                fm.structure_hint = match s.as_str() {
                    "parts" => Some(MdStructureHint::Parts),
                    "flat" => Some(MdStructureHint::Flat),
                    _ => None,
                };
            }
            "dir" | "direction" => {
                let s = unquote_yaml_scalar(val_trim);
                if let Some(d) = parse_md_direction(&s) {
                    fm.dir = Some(d);
                }
            }
            "writing-mode" | "writing_mode" => {
                let s = unquote_yaml_scalar(val_trim);
                if parse_md_direction(&s) == Some(MdDirection::VerticalRl) {
                    fm.dir = Some(MdDirection::VerticalRl);
                }
            }
            "page-progression-direction" => {
                fm.page_direction = match parse_md_direction(&unquote_yaml_scalar(val_trim)) {
                    Some(MdDirection::Rtl) => Some(PageDirection::Rtl),
                    Some(MdDirection::Ltr) => Some(PageDirection::Ltr),
                    _ => None,
                };
            }
            _ => {}
        }
    }

    if let Some(done) = active_block_scalar.take() {
        finish_yaml_block_scalar(&mut fm, done);
    }

    if saw_blank_outside_scalar && !saw_known_meta_key {
        return (Frontmatter::default(), 0);
    }

    (fm, after_fence)
}

fn yaml_leading_indent(line: &str) -> usize {
    line.bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .map(|b| if b == b'\t' { 2 } else { 1 })
        .sum()
}

fn is_yaml_block_scalar(val: &str) -> bool {
    let header = val.split('#').next().unwrap_or(val).trim();
    let Some(rest) = header
        .strip_prefix('|')
        .or_else(|| header.strip_prefix('>'))
    else {
        return false;
    };
    rest.len() <= 2 && rest.bytes().all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9'))
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push(' '),
                    Some('t') => out.push(' '),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return collapse_title_ws(&out);
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        let inner = &s[1..s.len() - 1];
        return collapse_title_ws(&inner.replace("''", "'"));
    }
    collapse_title_ws(s)
}

fn split_yaml_inline_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote == Some('"') {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            cur.push(ch);
        } else if ch == ',' {
            items.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        items.push(cur);
    }
    items
}
