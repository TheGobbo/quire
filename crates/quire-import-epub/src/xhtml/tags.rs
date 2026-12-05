use quick_xml::events::BytesStart;

use crate::opf::{attr_value, local_name};

pub(super) fn pg_boilerplate_section_title(tag: &str, e: &BytesStart<'_>) -> Option<&'static str> {
    if !matches!(tag, "header" | "section" | "footer" | "div") {
        return None;
    }
    let id = attr_value(e, "id").unwrap_or_default().to_ascii_lowercase();
    let class = attr_value(e, "class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if id == "pg-header" || (class.contains("pg-boilerplate") && class.contains("pgheader")) {
        Some("Project Gutenberg Header")
    } else if id == "pg-footer" || (class.contains("pg-boilerplate") && class.contains("pgfooter"))
    {
        Some("Project Gutenberg Footer")
    } else {
        None
    }
}

pub(super) fn has_class_token(e: &BytesStart<'_>, pred: impl Fn(&str) -> bool) -> bool {
    attr_value(e, "class").is_some_and(|c| {
        c.split_whitespace()
            .any(|t| pred(t.to_ascii_lowercase().as_str()))
    })
}

pub(super) fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "button" | "iframe" | "audio" | "video" | "object" | "noscript"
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
