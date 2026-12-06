use quick_xml::events::BytesStart;

use crate::opf::{attr_value, local_name};

pub(super) fn pg_boilerplate_section_title(tag: &str, e: &BytesStart<'_>) -> Option<&'static str> {
    if !matches!(tag, "header" | "section" | "footer" | "div") {
        return None;
    }
    let id = attr_value(e, "id").unwrap_or_default().to_ascii_lowercase();
    let has_pg_boilerplate = has_class_token(e, |t| t == "pg-boilerplate");
    if id == "pg-header" || (has_pg_boilerplate && has_class_token(e, |t| t == "pgheader")) {
        Some("Project Gutenberg Header")
    } else if id == "pg-footer" || (has_pg_boilerplate && has_class_token(e, |t| t == "pgfooter")) {
        Some("Project Gutenberg Footer")
    } else {
        None
    }
}

/// Returns `true` for explicit standalone-HTML front-matter wrappers such as AO3's
/// `<div id="preface">`, `<div class="preface">`, or `<section epub:type="frontmatter">`.
pub(super) fn is_explicit_frontmatter_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if tag == "div" {
        if attr_value(e, "id")
            .as_deref()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("preface"))
        {
            return true;
        }
        if has_class_token(e, |t| t == "preface") {
            return true;
        }
    }
    matches!(tag, "section" | "div")
        && attr_value(e, "type")
            .or_else(|| attr_value(e, "epub:type"))
            .is_some_and(|raw| {
                raw.split_whitespace()
                    .any(|tok| tok.eq_ignore_ascii_case("frontmatter"))
            })
}

pub(super) fn has_class_token(e: &BytesStart<'_>, pred: impl Fn(&str) -> bool) -> bool {
    attr_value(e, "class").is_some_and(|c| {
        c.split_whitespace()
            .any(|t| pred(t.to_ascii_lowercase().as_str()))
    })
}

/// Returns `true` when a `class` or `epub:type` attribute carries a standalone cover token
/// (such as `cover`, `cover-page`, `x-ebookmaker-cover`, or `frontcover`), without matching
/// unrelated words like `discovery`, `recovery`, or `uncovered`.
pub(super) fn has_cover_token(raw: &str) -> bool {
    const COVER_TOKENS: &[&str] = &[
        "cover",
        "coverpage",
        "coverpg",
        "coverimage",
        "coverimg",
        "covertitle",
        "frontcover",
        "bookcover",
        "backcover",
    ];
    raw.split_whitespace().any(|tok| {
        let lower = tok.to_ascii_lowercase();
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| {
                let trimmed = part.trim_matches(|c: char| c.is_ascii_digit());
                COVER_TOKENS.contains(&trimmed)
            })
    })
}

/// Returns `true` when a `<style>` element's `media` attribute applies to standard EPUB reading
/// flow (omitted, empty, `all`, or unconditional `screen`), skipping print/speech/device-specific
/// styles such as `<style media="print">` or `<style media="amzn-mobi">`.
///
/// Stylesheets follow a different rule. Inside a sheet every `@media` block is skipped,
/// `@media screen` included, and a manifest stylesheet is read whatever `media` the `<link>`
/// that loads it names.
pub(super) fn is_applicable_style_media(e: &BytesStart<'_>) -> bool {
    let Some(raw) = attr_value(e, "media") else {
        return true;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split(',').any(|query| {
        let mut tokens = query.split_whitespace();
        let Some(first) = tokens.next() else {
            return false;
        };
        let media_type = if first.eq_ignore_ascii_case("only") {
            match tokens.next() {
                Some(next) => next,
                None => return false,
            }
        } else {
            first
        };
        tokens.next().is_none()
            && (media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("screen"))
    })
}

/// Block containers that hold other blocks and have no block of their own.
pub(super) fn is_block_container_tag(tag: &str) -> bool {
    matches!(
        tag,
        "div" | "section" | "article" | "aside" | "header" | "footer" | "main" | "center"
    )
}

/// Elements that can only live in the body, so meeting one while `<head>` is still open ends
/// the unclosed `<head>` (including documents that omit `<body>` altogether).
pub(super) fn is_body_content_tag(tag: &str) -> bool {
    is_block_container_tag(tag)
        || matches!(
            tag,
            "body"
                | "p"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "blockquote"
                | "ol"
                | "ul"
                | "li"
                | "table"
                | "figure"
                | "hr"
                | "img"
                | "svg"
                | "pre"
                | "dl"
        )
}

/// SVG children that describe the drawing and never render: their text is not body prose.
pub(super) fn is_svg_metadata_tag(tag: &str) -> bool {
    matches!(tag, "title" | "desc" | "metadata")
}

pub(super) fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "title"
            | "button"
            | "iframe"
            | "audio"
            | "video"
            | "object"
            | "noscript"
    )
}

/// HTML5 void elements have no closing tag when parsed leniently (`check_end_names = false`),
/// so they must never increment/decrement nesting depth counters.
pub(super) fn is_html_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub(super) fn is_hidden_element(e: &BytesStart<'_>) -> bool {
    let mut seen_style = false;
    for attr in e.attributes().with_checks(false).flatten() {
        let k = local_name(attr.key.as_ref());
        if k.eq_ignore_ascii_case("hidden") {
            return true;
        }
        if k.eq_ignore_ascii_case("style") && !seen_style {
            seen_style = true;
            let v = attr.value.as_ref().to_ascii_lowercase();
            for decl in v.split(';') {
                if let Some((prop, val)) = decl.split_once(':')
                    && prop.trim() == "display"
                    && val
                        .split_whitespace()
                        .next()
                        .is_some_and(|tok| tok == "none" || tok == "none!important")
                {
                    return true;
                }
            }
        }
    }
    false
}
