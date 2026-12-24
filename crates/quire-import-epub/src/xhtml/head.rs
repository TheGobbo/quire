//! Document metadata and per-document CSS from `<html>`, `<head>`, and `<body>`.

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog, short_path};
use quire_core::importer::postprocess::collapse_ws;
use quire_core::model::{SourceWritingMode, TextDirection};

use crate::css::{
    CssRules, OriginAllocator, css_declares_vertical_rl, css_rule_limit_warning, parse_css_rules,
    parse_inline_style_direction,
};
use crate::opf::inspect_writing_mode_meta_attrs;

use super::XhtmlDocMeta;
use super::dom::{Dom, NodeId, ROOT};
use super::tags::{Tag, is_applicable_style_media};

const MAX_HEAD_STYLE_BYTES: usize = 256 * 1024;
/// Maximum HTML `<title>` text kept per document, so a malformed multi-megabyte title stays
/// bounded.
pub(super) const MAX_HTML_TITLE_BYTES: usize = 16 * 1024;

pub(super) struct Head {
    pub(super) meta: XhtmlDocMeta,
    /// Raw `<title>` text, at most `MAX_HTML_TITLE_BYTES`.
    pub(super) title: String,
    /// Rules from the head's `<style>` elements, layered over the manifest stylesheets.
    pub(super) local_css: Option<CssRules>,
}

/// Reads `dir`, `lang`, and vertical writing from every `<html>` and `<body>` element, and
/// title, authors, writing mode, and stylesheets from every `<head>` the builder kept (those
/// that open before `<body>`).
pub(super) fn read_head(
    dom: &Dom,
    source_path: &str,
    manifest_css: &CssRules,
    origin_alloc: &mut OriginAllocator,
    budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<Head, ImportError> {
    let mut head = Head {
        meta: XhtmlDocMeta::default(),
        title: String::new(),
        local_css: None,
    };
    let mut html_class_len = None;
    for &n in dom.doc_meta_nodes() {
        let tag = dom.tag(n);
        if !dom.self_closed(n) {
            capture_doc_meta(dom, n, &mut head.meta);
        }
        if html_class_len.is_none() && tag == Tag::Html {
            html_class_len = Some(dom.attr(n, "class").map_or(0, str::len));
        }
    }
    let html_class_len = html_class_len.unwrap_or(0);
    let mut heads = Vec::new();
    find_heads(dom, ROOT, 0, &mut heads);
    let mut reader = HeadReader {
        dom,
        source_path,
        manifest_css,
        origin_alloc,
        budget,
        warnings,
        head: &mut head,
        html_class_len,
        depth: 0,
    };
    for (h, depth) in heads {
        reader.depth = depth;
        reader.walk(h)?;
    }
    Ok(head)
}

/// Reads the head for a pass that reads the document before its spine turn, which a note file
/// outside the reading order never gets. So the work and what the rules lost count here, and a
/// spine turn that reads the head again takes a spare budget and log. The alignment origins are
/// left out, as no block comes of this pass.
pub(super) fn scan_head(
    dom: &Dom,
    source_path: &str,
    manifest_css: &CssRules,
    budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<Head, ImportError> {
    let origins = &mut OriginAllocator::new();
    read_head(dom, source_path, manifest_css, origins, budget, warnings)
}

/// Every `<head>` with the number of elements around it, in document order.
/// Never descends into `<body>`, since the DOM builder drops any `<head>` after `<body>` opens.
fn find_heads(dom: &Dom, n: NodeId, depth: usize, out: &mut Vec<(NodeId, usize)>) {
    for c in dom.children(n) {
        if !dom.is_element(c) {
            continue;
        }
        match dom.tag(c) {
            Tag::Head => out.push((c, depth)),
            Tag::Body => {}
            _ => find_heads(dom, c, depth + 1, out),
        }
    }
}

struct HeadReader<'a, 'b> {
    dom: &'a Dom,
    source_path: &'a str,
    manifest_css: &'a CssRules,
    origin_alloc: &'b mut OriginAllocator,
    budget: &'b mut ImportContentBudget,
    warnings: &'b mut ImportWarningLog,
    head: &'b mut Head,
    html_class_len: usize,
    /// Elements around the `<head>` being read.
    depth: usize,
}

impl HeadReader<'_, '_> {
    fn walk(&mut self, n: NodeId) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if !dom.is_element(c) {
                continue;
            }
            match dom.tag(c) {
                tag if tag.is_raw_head_child() => {}
                Tag::Meta => self.inspect_meta(c),
                Tag::Title if !dom.self_closed(c) => {
                    let added = collect_bounded(dom, c, &mut self.head.title, MAX_HTML_TITLE_BYTES);
                    if added > 0 {
                        self.budget.add_text_bytes(added)?;
                    }
                }
                Tag::Style if !dom.self_closed(c) && is_applicable_style_media(dom, c) => {
                    let mut css = String::new();
                    collect_bounded(dom, c, &mut css, MAX_HEAD_STYLE_BYTES);
                    self.apply_style(&css);
                }
                _ => self.walk(c)?,
            }
        }
        Ok(())
    }

    fn inspect_meta(&mut self, n: NodeId) {
        let dom = self.dom;
        let name = dom.attr(n, "name");
        let content = dom.attr(n, "content");
        let mut meta_mode = None;
        inspect_writing_mode_meta_attrs(
            name,
            content,
            self.source_path,
            &mut meta_mode,
            self.warnings,
        );
        let meta = &mut self.head.meta;
        if meta_mode == Some(SourceWritingMode::VerticalRl) {
            meta.has_vertical_style = true;
        }
        if meta.authors.len() < 64
            && let Some(name) = name
            && (name.trim().eq_ignore_ascii_case("author")
                || name.trim().eq_ignore_ascii_case("dc.creator"))
            && let Some(content) = content
        {
            let author = collapse_ws(content);
            if !author.is_empty() && author.len() <= 512 && !meta.authors.contains(&author) {
                meta.authors.push(author);
            }
        }
    }

    fn apply_style(&mut self, css: &str) {
        if css.trim().is_empty() {
            return;
        }
        if css_declares_vertical_rl(css) {
            self.head.meta.has_vertical_style = true;
        }
        let manifest_css = self.manifest_css;
        let rules = self
            .head
            .local_css
            .get_or_insert_with(|| CssRules::new_local_overlay(manifest_css));
        let prev_revision = rules.complex_revision;
        parse_css_rules(css, rules, Some(manifest_css), self.origin_alloc);
        if rules.take_rule_cap_reached() && self.budget.note_css_rule_cap_reached() {
            self.warnings
                .push_structured_summary(css_rule_limit_warning(self.source_path));
        }
        // New complex rules invalidate what was matched against the elements around this
        // `<head>` and the `<html>` classes, so they cost that much of the complex-CSS budget.
        if rules.complex_revision != prev_revision {
            let units = (self.depth + 1)
                .saturating_mul(4)
                .saturating_add(self.html_class_len);
            self.budget.meter_complex_css(units);
        }
        if self.budget.take_complex_css_warning() {
            self.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::EpubComplexCssBudgetReached {
                        path: short_path(self.source_path).into_owned(),
                    },
                ));
        }
    }
}

/// Appends the text under `n` to `out` up to `max_bytes`, leaving out raw head children.
/// Returns the bytes added.
fn collect_bounded(dom: &Dom, n: NodeId, out: &mut String, max_bytes: usize) -> usize {
    let mut added = 0;
    for c in dom.children(n) {
        added += if dom.is_text(c) {
            push_bounded_utf8(out, dom.text(c), max_bytes)
        } else if !dom.tag(c).is_raw_head_child() {
            collect_bounded(dom, c, out, max_bytes)
        } else {
            0
        };
    }
    added
}

fn capture_doc_meta(dom: &Dom, n: NodeId, meta: &mut XhtmlDocMeta) {
    if let Some(dir) = element_dir(dom, n) {
        meta.dir = Some(dir);
    }
    if let Some(lang) = dom.attr(n, "xml:lang").or_else(|| dom.attr(n, "lang")) {
        let trimmed = lang.trim();
        if !trimmed.is_empty() {
            meta.lang = Some(trimmed.to_string());
        }
    }
    if let Some(style) = dom.attr(n, "style")
        && css_declares_vertical_rl(style)
    {
        meta.has_vertical_style = true;
    }
}

/// An element's own direction: inline `style="direction: ..."` overrides HTML `dir="..."`.
pub(super) fn element_dir_from_attrs(
    style_attr: Option<&str>,
    dir_attr: Option<&str>,
) -> Option<TextDirection> {
    if let Some(style) = style_attr
        && let Some(dir) = parse_inline_style_direction(style)
    {
        return Some(dir);
    }
    let d = dir_attr?.trim();
    if d.eq_ignore_ascii_case("rtl") {
        Some(TextDirection::Rtl)
    } else if d.eq_ignore_ascii_case("ltr") {
        Some(TextDirection::Ltr)
    } else {
        None
    }
}

/// An element's own direction: inline `style="direction: ..."` overrides HTML `dir="..."`.
pub(super) fn element_dir(dom: &Dom, n: NodeId) -> Option<TextDirection> {
    element_dir_from_attrs(dom.attr(n, "style"), dom.attr(n, "dir"))
}

/// Appends as much of `txt` as fits in `max_bytes` on a char boundary. Returns the bytes added.
pub(super) fn push_bounded_utf8(buf: &mut String, txt: &str, max_bytes: usize) -> usize {
    let remaining = max_bytes.saturating_sub(buf.len());
    if remaining == 0 {
        return 0;
    }
    if txt.len() <= remaining {
        buf.push_str(txt);
        txt.len()
    } else {
        let mut end = remaining;
        while end > 0 && !txt.is_char_boundary(end) {
            end -= 1;
        }
        buf.push_str(&txt[..end]);
        end
    }
}
