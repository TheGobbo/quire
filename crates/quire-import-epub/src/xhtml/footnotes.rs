use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, MAX_IMPORT_PATH_BYTES, count_inline_bytes, count_inline_nodes,
    count_inline_words,
};
use quire_core::importer::postprocess::{collapse_ws, normalize_inlines};
use quire_core::importer::zip_io::resolve_href;
use quire_core::model::Inline;
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::opf::{attr_value, local_name};

use super::ruby::{RubySpanRole, RubyState, classify_ruby_span};
use super::tags::{
    has_class_token, is_body_content_tag, is_hidden_element, is_html_void_tag, is_skipped_tag,
    is_svg_metadata_tag,
};
use super::{push_entity_ref, push_styled_text};

#[derive(Clone)]
pub(super) struct FootnoteDef {
    pub(super) inlines: Vec<Inline>,
    pub(super) inline_count: usize,
    pub(super) word_count: usize,
    pub(super) text_bytes: usize,
    pub(super) stripped_leading_backlink: bool,
    pub(super) has_leading_backlink_anchor: bool,
}

/// Spine-wide cross-file footnote/endnote resolution cache (`P5-05`).
/// Lazily prescans target archive files on first cross-file noteref and reuses both the decoded
/// XHTML (up to 16 MiB) and prescan when the spine later reaches that file, so neither
/// `ZipBudget` nor `MAX_EPUB_XML_ELEMENTS` is double-charged.
#[derive(Default)]
pub(crate) struct CrossFileFootnotes {
    /// Parsed footnote definitions keyed by normalized archive path, then fragment ID.
    pub(super) defs_by_file: HashMap<String, HashMap<String, FootnoteDef>>,
    /// Normalized archive paths already scanned (even if empty or missing).
    pub(super) scanned_paths: HashSet<String>,
    /// Normalized archive paths whose main spine parse already completed (`W5-07`).
    pub(super) parsed_paths: HashSet<String>,
    /// Cached `(decoded_xhtml, prescan)` waiting for the main spine loop to visit `path`.
    cached_files: HashMap<String, (String, XhtmlPrescan)>,
    cached_xhtml_bytes: usize,
    /// Fragment IDs already consumed by a cross-file noteref, keyed by normalized archive path
    /// (`W5-01` O(1) lookup per spine file).
    pub(super) consumed: HashMap<String, HashSet<String>>,
}

const MAX_CACHED_ENDNOTE_XHTML_BYTES: usize = 16 * 1024 * 1024;

impl CrossFileFootnotes {
    pub(crate) fn take_cached_file(&mut self, path: &str) -> Option<(String, XhtmlPrescan)> {
        let entry = self.cached_files.remove(path)?;
        self.cached_xhtml_bytes = self.cached_xhtml_bytes.saturating_sub(entry.0.len());
        Some(entry)
    }

    pub(super) fn store_scanned_file(
        &mut self,
        path: String,
        xhtml: String,
        prescan: XhtmlPrescan,
    ) {
        self.scanned_paths.insert(path.clone());
        if !prescan.footnote_defs.is_empty() {
            self.defs_by_file
                .insert(path.clone(), prescan.footnote_defs.clone());
        }
        if self.cached_xhtml_bytes.saturating_add(xhtml.len()) <= MAX_CACHED_ENDNOTE_XHTML_BYTES {
            self.cached_xhtml_bytes += xhtml.len();
            self.cached_files.insert(path, (xhtml, prescan));
        }
    }

    pub(super) fn record_parsed_file_defs(
        &mut self,
        path: &str,
        defs: &HashMap<String, FootnoteDef>,
    ) {
        self.scanned_paths.insert(path.to_string());
        self.parsed_paths.insert(path.to_string());
        if !defs.is_empty() && !self.defs_by_file.contains_key(path) {
            self.defs_by_file.insert(path.to_string(), defs.clone());
        }
    }

    pub(super) fn consumed_ids_for(&self, path: &str) -> Vec<String> {
        self.consumed
            .get(path)
            .map(|ids| ids.iter().cloned().collect())
            .unwrap_or_default()
    }
}

fn has_non_ws_inline(inlines: &[Inline]) -> bool {
    for inl in inlines {
        match inl {
            Inline::Text(s) => {
                if !s.trim().is_empty() {
                    return true;
                }
            }
            Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
                if has_non_ws_inline(children) {
                    return true;
                }
            }
            Inline::Superscript(s) | Inline::Subscript(s) => {
                if !s.trim().is_empty() {
                    return true;
                }
            }
            Inline::Ruby { base, annotation } => {
                if !base.trim().is_empty() || !annotation.trim().is_empty() {
                    return true;
                }
            }
            Inline::LineBreak => {}
        }
    }
    false
}

/// Information collected during the single-pass pre-scan of an XHTML spine document.
pub(crate) struct XhtmlPrescan {
    pub(super) footnote_defs: HashMap<String, FootnoteDef>,
    /// Fragment IDs referenced by a same-file note reference (`epub:type="noteref"` /
    /// `role="doc-noteref"`, or a plain same-file `#id` link whose marker text satisfies
    /// `looks_like_plain_footnote_marker`).
    pub(super) same_file_referenced_footnotes: HashSet<String>,
    /// Byte offsets (matching `quick_xml::Reader::buffer_position()` after `Event::Start`) of
    /// `<table>` start tags that have no matching `</table>` before `</body>` or EOF.
    pub(super) unclosed_tables: HashSet<u64>,
}

fn is_footnote_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "li"
            | "blockquote"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "dt"
            | "dd"
            | "td"
            | "th"
            | "tr"
            | "section"
            | "header"
            | "footer"
            | "aside"
            | "article"
            | "nav"
            | "hr"
            | "figure"
            | "figcaption"
            | "pre"
    )
}

fn push_footnote_block_break(
    buf: &mut Vec<Inline>,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if !has_non_ws_inline(buf) {
        return Ok(());
    }
    while let Some(Inline::Text(s)) = buf.last() {
        if s.trim().is_empty() {
            buf.pop();
        } else {
            break;
        }
    }
    if let Some(Inline::Text(s)) = buf.last_mut() {
        let trimmed_len = s.trim_end().len();
        s.truncate(trimmed_len);
    }
    if !matches!(buf.last(), Some(Inline::LineBreak)) {
        content_budget.add_inlines(1)?;
        buf.push(Inline::LineBreak);
    }
    Ok(())
}

fn same_file_anchor_fragment(
    e: &BytesStart<'_>,
    source_path: &str,
    file_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<Option<String>, ImportError> {
    let Some(href) = attr_value(e, "href") else {
        return Ok(None);
    };
    let trimmed = href.trim();
    let is_external = ["http://", "https://", "mailto:", "tel:", "data:"]
        .iter()
        .any(|scheme| {
            trimmed
                .get(..scheme.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
        });
    if is_external {
        return Ok(None);
    }
    let Some((raw_file_part, frag)) = trimmed.split_once('#') else {
        return Ok(None);
    };
    if frag.is_empty() {
        return Ok(None);
    }
    if raw_file_part.is_empty() {
        return Ok(Some(frag.to_string()));
    }
    // Bill relative href path normalization to the shared import budget (`R3A-11`).
    content_budget.add_path_work(file_dir.len().saturating_add(raw_file_part.len()).max(1))?;
    if raw_file_part.len() <= MAX_IMPORT_PATH_BYTES * 4
        && resolve_href(file_dir, raw_file_part) == source_path
    {
        return Ok(Some(frag.to_string()));
    }
    Ok(None)
}

fn push_prescan_anchor_text(dst: &mut String, txt: &str) {
    for ch in txt.chars() {
        let is_ws = ch.is_whitespace() || ch == '\u{00A0}';
        if is_ws {
            // Skip leading whitespace before counting toward the 64-byte cap and collapse
            // internal whitespace runs so prescan matches body-parser collapsing (`R3A-09`).
            if dst.is_empty() || dst.ends_with(' ') {
                continue;
            }
            if dst.len() < 64 {
                dst.push(' ');
            } else {
                break;
            }
        } else if dst.len() + ch.len_utf8() <= 64 {
            dst.push(ch);
        } else {
            break;
        }
    }
}

struct PrescanPlainAnchor {
    frag: String,
    depth: usize,
    in_sup: bool,
    text: String,
}

/// Pre-scans an XHTML document for EPUB3 footnote/endnote `<aside>` definitions keyed by `id`,
/// records same-file note references, and records which `<table>` start tags lack a matching
/// `</table>` end tag so closed tables are never torn by stray non-cell markup while truly
/// unclosed tables recover cleanly.
///
/// This scan reads every element of the document before the section parser does, so it is
/// where the document's elements are charged to `MAX_EPUB_XML_ELEMENTS`. The section parser
/// reads the same elements again and does not charge them a second time.
pub(super) fn prescan_xhtml(
    xhtml: &str,
    source_path: &str,
    file_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<XhtmlPrescan, ImportError> {
    let mut defs: HashMap<String, FootnoteDef> = HashMap::new();
    let mut same_file_referenced_footnotes: HashSet<String> = HashSet::new();
    let mut open_tables: Vec<u64> = Vec::new();
    let mut unclosed_tables: HashSet<u64> = HashSet::new();
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut in_head = false;
    let mut head_skip_tag: Option<String> = None;
    let mut seen_body = false;
    let mut body_skip_depth = 0usize;
    let mut body_svg_depth = 0usize;
    let mut body_sup_depth = 0usize;
    let mut html_footnotes_tags: Vec<String> = Vec::new();
    let mut html_footnotes_overflow = 0usize;
    let mut pending_anchor: Option<PrescanPlainAnchor> = None;
    let mut note_refs_order: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur_note_refs: Vec<String> = Vec::new();
    let mut note_pending_anchor: Option<PrescanPlainAnchor> = None;

    let mut active_id: Option<String> = None;
    let mut depth: usize = 0;
    let mut buf: Vec<Inline> = Vec::new();
    let mut em_depth = 0usize;
    let mut strong_depth = 0usize;
    let mut sup_depth = 0usize;
    let mut sub_depth = 0usize;
    let mut skip_backlink_depth = 0usize;
    let mut stripped_leading_backlink = false;
    let mut has_leading_backlink_anchor = false;
    let mut svg_depth = 0usize;
    let mut skip_svg_meta_depth = 0usize;
    let mut ruby = RubyState::default();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                content_budget.add_xml_element()?;
                let event_pos = reader.buffer_position();
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                let is_void = is_html_void_tag(&tag);
                if active_id.is_none() {
                    if in_head {
                        if head_skip_tag.is_some() {
                            continue;
                        }
                        if is_body_content_tag(&tag) {
                            in_head = false;
                        } else {
                            if !is_void
                                && (is_skipped_tag(&tag) || tag == "template")
                                && tag != "title"
                                && tag != "style"
                            {
                                head_skip_tag = Some(tag);
                            }
                            continue;
                        }
                    }
                    if tag == "head" {
                        if !seen_body {
                            in_head = true;
                        }
                        continue;
                    }
                    if body_skip_depth > 0 {
                        if !is_void {
                            body_skip_depth += 1;
                        }
                        continue;
                    }
                    if is_skipped_tag(&tag)
                        || is_hidden_element(&e)
                        || (body_svg_depth > 0 && is_svg_metadata_tag(&tag))
                    {
                        if !is_void {
                            body_skip_depth = 1;
                        }
                        continue;
                    }
                    if tag == "svg" && !is_void {
                        body_svg_depth += 1;
                    }
                    if tag == "body" {
                        seen_body = true;
                    }
                    let is_html_note_li = !html_footnotes_tags.is_empty() && tag == "li";
                    if (is_footnote_container(&tag, &e) || is_html_note_li)
                        && let Some(id) = attr_value(&e, "id")
                        && !id.is_empty()
                    {
                        pending_anchor = None;
                        note_pending_anchor = None;
                        cur_note_refs.clear();
                        active_id = Some(id);
                        depth = 1;
                        buf.clear();
                        em_depth = 0;
                        strong_depth = 0;
                        sup_depth = 0;
                        sub_depth = 0;
                        skip_backlink_depth = 0;
                        stripped_leading_backlink = false;
                        has_leading_backlink_anchor = false;
                        svg_depth = 0;
                        skip_svg_meta_depth = 0;
                        ruby.reset();
                    } else {
                        if !is_void {
                            if !html_footnotes_tags.is_empty() {
                                if html_footnotes_tags.len() >= MAX_NESTING_DEPTH {
                                    html_footnotes_overflow += 1;
                                } else {
                                    html_footnotes_tags.push(tag.clone());
                                }
                            } else if is_html_footnotes_container(&tag, &e) {
                                html_footnotes_tags.push(tag.clone());
                            }
                        }
                        if let Some(ref mut pending) = pending_anchor {
                            if !is_void {
                                pending.depth += 1;
                            }
                            if tag == "sup" {
                                pending.in_sup = true;
                            }
                        } else if tag == "a"
                            && let Some(frag) = same_file_anchor_fragment(
                                &e,
                                source_path,
                                file_dir,
                                content_budget,
                            )?
                        {
                            if is_noteref_anchor(&e) {
                                same_file_referenced_footnotes.insert(frag);
                            } else if !is_void {
                                pending_anchor = Some(PrescanPlainAnchor {
                                    frag,
                                    depth: 1,
                                    in_sup: body_sup_depth > 0,
                                    text: String::new(),
                                });
                            }
                        }
                        if tag == "sup" && !is_void {
                            body_sup_depth += 1;
                        } else if tag == "table" {
                            open_tables.push(event_pos);
                        }
                    }
                } else {
                    if !is_void {
                        depth += 1;
                    }
                    let mut is_nested_noteref = false;
                    if let Some(ref mut pending) = note_pending_anchor {
                        if !is_void {
                            pending.depth += 1;
                        }
                        if skip_backlink_depth == 0 && skip_svg_meta_depth == 0 && tag == "sup" {
                            pending.in_sup = true;
                        }
                    } else if skip_backlink_depth == 0
                        && skip_svg_meta_depth == 0
                        && tag == "a"
                        && !is_backlink_anchor(&e)
                        && let Some(frag) =
                            same_file_anchor_fragment(&e, source_path, file_dir, content_budget)?
                    {
                        if is_noteref_anchor(&e) {
                            cur_note_refs.push(frag);
                            is_nested_noteref = true;
                        } else if !is_void {
                            note_pending_anchor = Some(PrescanPlainAnchor {
                                frag,
                                depth: 1,
                                in_sup: sup_depth > 0,
                                text: String::new(),
                            });
                        }
                    }
                    if skip_backlink_depth > 0 {
                        if !is_void {
                            skip_backlink_depth += 1;
                        }
                    } else if skip_svg_meta_depth > 0 {
                        if !is_void {
                            skip_svg_meta_depth += 1;
                        }
                    } else if svg_depth > 0 && is_svg_metadata_tag(&tag) {
                        if !is_void {
                            skip_svg_meta_depth = 1;
                        }
                    } else if tag == "svg" {
                        if !is_void {
                            svg_depth += 1;
                        }
                    } else if tag == "a" && is_backlink_anchor(&e) {
                        skip_backlink_depth = 1;
                        if !ruby.active && !has_non_ws_inline(&buf) {
                            stripped_leading_backlink = true;
                        }
                    } else if tag == "a"
                        && !is_nested_noteref
                        && !ruby.active
                        && !has_non_ws_inline(&buf)
                        && attr_value(&e, "href").is_some_and(|h| h.contains('#'))
                    {
                        has_leading_backlink_anchor = true;
                    } else {
                        if !ruby.active && is_footnote_block_tag(&tag) {
                            push_footnote_block_break(&mut buf, content_budget)?;
                        }
                        match tag.as_str() {
                            "ruby" => ruby.start(),
                            "rb" if ruby.active => ruby.start_rb(content_budget)?,
                            "rt" if ruby.active => ruby.start_rt(),
                            "rp" if ruby.active => ruby.in_rp = true,
                            "span" => {
                                if !ruby.active {
                                    if classify_ruby_span(&e, false)
                                        == Some(RubySpanRole::Container)
                                    {
                                        ruby.start_span();
                                    }
                                } else {
                                    let role =
                                        classify_ruby_span(&e, true).unwrap_or(RubySpanRole::Other);
                                    ruby.enter_span(role, content_budget)?;
                                }
                            }
                            "em" | "i" => em_depth += 1,
                            "strong" | "b" => strong_depth += 1,
                            "sup" => sup_depth += 1,
                            "sub" => sub_depth += 1,
                            "br" => {
                                content_budget.add_inlines(1)?;
                                buf.push(Inline::LineBreak);
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if active_id.is_none() {
                    if in_head && head_skip_tag.is_none() && is_body_content_tag(&tag) {
                        in_head = false;
                    }
                    if !in_head
                        && body_skip_depth == 0
                        && tag == "a"
                        && is_noteref_anchor(&e)
                        && let Some(frag) =
                            same_file_anchor_fragment(&e, source_path, file_dir, content_budget)?
                    {
                        same_file_referenced_footnotes.insert(frag);
                    }
                } else if skip_backlink_depth == 0 && skip_svg_meta_depth == 0 {
                    if tag == "br" {
                        content_budget.add_inlines(1)?;
                        buf.push(Inline::LineBreak);
                    } else if !ruby.active && tag == "hr" {
                        push_footnote_block_break(&mut buf, content_budget)?;
                    } else if tag == "a"
                        && is_noteref_anchor(&e)
                        && let Some(frag) =
                            same_file_anchor_fragment(&e, source_path, file_dir, content_budget)?
                    {
                        cur_note_refs.push(frag);
                    }
                }
            }
            // Text nodes, CDATA sections, and entity references are all character data.
            Ok(ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_))) => {
                if active_id.is_some() {
                    if skip_backlink_depth == 0 && skip_svg_meta_depth == 0 {
                        let mut decoded = String::new();
                        let txt: &str = match &ev {
                            Event::Text(e) => e.as_ref(),
                            Event::CData(e) => e.as_ref(),
                            Event::GeneralRef(e) => {
                                push_entity_ref(e.as_ref(), &mut decoded);
                                decoded.as_str()
                            }
                            _ => continue,
                        };
                        if let Some(ref mut pending) = note_pending_anchor {
                            push_prescan_anchor_text(&mut pending.text, txt);
                        }
                        if ruby.active {
                            ruby.push_text(txt, content_budget)?;
                        } else {
                            push_styled_text(
                                &mut buf,
                                txt,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                    }
                } else if !in_head
                    && body_skip_depth == 0
                    && let Some(ref mut pending) = pending_anchor
                    && pending.text.len() < 64
                {
                    let mut decoded = String::new();
                    let txt: &str = match &ev {
                        Event::Text(e) => e.as_ref(),
                        Event::CData(e) => e.as_ref(),
                        Event::GeneralRef(e) => {
                            push_entity_ref(e.as_ref(), &mut decoded);
                            decoded.as_str()
                        }
                        _ => continue,
                    };
                    push_prescan_anchor_text(&mut pending.text, txt);
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_html_void_tag(&tag) {
                    continue;
                }
                if active_id.is_none() {
                    if tag == "head" {
                        in_head = false;
                        head_skip_tag = None;
                        continue;
                    }
                    if in_head {
                        if head_skip_tag.as_deref() == Some(tag.as_str()) {
                            head_skip_tag = None;
                        }
                        continue;
                    }
                    if body_skip_depth > 0 {
                        body_skip_depth -= 1;
                        continue;
                    }
                    if let Some(mut pending) = pending_anchor.take() {
                        pending.depth = pending.depth.saturating_sub(1);
                        if pending.depth == 0 {
                            if looks_like_plain_footnote_marker(&pending.text, pending.in_sup) {
                                same_file_referenced_footnotes.insert(pending.frag);
                            }
                        } else {
                            pending_anchor = Some(pending);
                        }
                    }
                    if tag == "sup" {
                        body_sup_depth = body_sup_depth.saturating_sub(1);
                    } else if tag == "svg" {
                        body_svg_depth = body_svg_depth.saturating_sub(1);
                    } else if tag == "table" {
                        open_tables.pop();
                    } else if tag == "body" {
                        unclosed_tables.extend(open_tables.drain(..));
                    }
                    if !html_footnotes_tags.is_empty() {
                        if html_footnotes_overflow > 0 {
                            if matches!(tag.as_str(), "body" | "html")
                                || html_footnotes_tags.first().is_some_and(|r| r == &tag)
                            {
                                html_footnotes_overflow = 0;
                            } else {
                                html_footnotes_overflow -= 1;
                            }
                        }
                        if html_footnotes_overflow == 0 {
                            if matches!(tag.as_str(), "body" | "html") {
                                html_footnotes_tags.clear();
                            } else if let Some(pos) =
                                html_footnotes_tags.iter().rposition(|t| t == &tag)
                            {
                                html_footnotes_tags.truncate(pos);
                            }
                        }
                    }
                    continue;
                }
                if let Some(mut pending) = note_pending_anchor.take() {
                    pending.depth = pending.depth.saturating_sub(1);
                    if pending.depth == 0 {
                        if looks_like_plain_footnote_marker(&pending.text, pending.in_sup) {
                            cur_note_refs.push(pending.frag);
                        }
                    } else {
                        note_pending_anchor = Some(pending);
                    }
                }
                if skip_backlink_depth > 0 {
                    skip_backlink_depth -= 1;
                } else if skip_svg_meta_depth > 0 {
                    skip_svg_meta_depth -= 1;
                } else {
                    if tag == "svg" {
                        svg_depth = svg_depth.saturating_sub(1);
                    }
                    if !ruby.active && depth > 1 && is_footnote_block_tag(&tag) {
                        push_footnote_block_break(&mut buf, content_budget)?;
                    }
                    match tag.as_str() {
                        "rp" if ruby.active => ruby.in_rp = false,
                        "rt" if ruby.active => ruby.end_rt(content_budget)?,
                        "ruby" if ruby.active => {
                            ruby.finish_into(
                                &mut buf,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                        "span" if !ruby.span_stack.is_empty() => {
                            ruby.leave_span(
                                &mut buf,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                                content_budget,
                            )?;
                        }
                        "em" | "i" => em_depth = em_depth.saturating_sub(1),
                        "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                        "sup" => sup_depth = sup_depth.saturating_sub(1),
                        "sub" => sub_depth = sub_depth.saturating_sub(1),
                        _ => {}
                    }
                }
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(id) = active_id.take()
                {
                    note_pending_anchor = None;
                    let refs = std::mem::take(&mut cur_note_refs);
                    if !refs.is_empty() {
                        note_refs_order.push((id.clone(), refs));
                    }
                    let mut cleaned = normalize_inlines(std::mem::take(&mut buf));
                    while matches!(cleaned.first(), Some(Inline::LineBreak))
                        || matches!(cleaned.first(), Some(Inline::Text(s)) if s.trim().is_empty())
                    {
                        cleaned.remove(0);
                    }
                    while matches!(cleaned.last(), Some(Inline::LineBreak))
                        || matches!(cleaned.last(), Some(Inline::Text(s)) if s.trim().is_empty())
                    {
                        cleaned.pop();
                    }
                    if stripped_leading_backlink {
                        strip_leading_post_backlink_separator(&mut cleaned);
                    }
                    let cleaned = normalize_inlines(cleaned);
                    if !cleaned.is_empty() {
                        let inline_count = count_inline_nodes(&cleaned);
                        let word_count = count_inline_words(&cleaned);
                        let text_bytes = count_inline_bytes(&cleaned);
                        defs.insert(
                            id,
                            FootnoteDef {
                                inlines: cleaned,
                                inline_count,
                                word_count,
                                text_bytes,
                                stripped_leading_backlink,
                                has_leading_backlink_anchor,
                            },
                        );
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if let Some(id) = active_id.take()
        && !cur_note_refs.is_empty()
    {
        note_refs_order.push((id, std::mem::take(&mut cur_note_refs)));
    }
    // Propagate nested note references from unreferenced footnote definitions (which the body
    // parser renders in place) so cited targets are skipped instead of duplicated (`R3A-09`).
    // Process roots (notes not targeted by any other unskipped note) before cycles so chains
    // `[C, B->C, A->B]` mark only `B` (rendered via `A`) and keep `C` in place.
    if !note_refs_order.is_empty() {
        let mut targeted_by_unskipped: HashSet<String> = HashSet::new();
        for (src, targets) in &note_refs_order {
            if !same_file_referenced_footnotes.contains(src) {
                for target in targets {
                    if target != src && defs.contains_key(target.as_str()) {
                        targeted_by_unskipped.insert(target.clone());
                    }
                }
            }
        }
        for (src_id, targets) in &note_refs_order {
            if !same_file_referenced_footnotes.contains(src_id)
                && !targeted_by_unskipped.contains(src_id)
            {
                for target in targets {
                    if target != src_id && defs.contains_key(target.as_str()) {
                        same_file_referenced_footnotes.insert(target.clone());
                    }
                }
            }
        }
        for (src_id, targets) in &note_refs_order {
            if !same_file_referenced_footnotes.contains(src_id) {
                for target in targets {
                    if target != src_id && defs.contains_key(target.as_str()) {
                        same_file_referenced_footnotes.insert(target.clone());
                    }
                }
            }
        }
    }
    unclosed_tables.extend(open_tables);
    Ok(XhtmlPrescan {
        footnote_defs: defs,
        same_file_referenced_footnotes,
        unclosed_tables,
    })
}

pub(super) fn looks_like_plain_footnote_marker(raw: &str, in_sup: bool) -> bool {
    let trimmed = raw.trim_matches(|c: char| c.is_whitespace() || c == '\u{00A0}');
    if trimmed.is_empty() {
        return false;
    }
    let char_count = trimmed.chars().count();
    if char_count > 12 {
        return false;
    }
    if in_sup && char_count <= 10 {
        return true;
    }
    let (bracketed, inner) = if let Some(s) = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .or_else(|| trimmed.strip_prefix('(').and_then(|s| s.strip_suffix(')')))
        .or_else(|| trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
    {
        (true, s.trim())
    } else if let Some(s) = trimmed
        .strip_suffix(')')
        .or_else(|| trimmed.strip_suffix('.'))
    {
        (true, s.trim())
    } else {
        (false, trimmed)
    };
    if inner.is_empty() {
        return false;
    }
    if inner.len() <= 4 && inner.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if inner.chars().count() <= 4
        && inner.chars().all(|c| {
            matches!(
                c,
                '*' | '†' | '‡' | '§' | '¶' | '#' | '※' | '∗' | '¹' | '²' | '³' | '\u{2070}'
                    ..='\u{2079}'
            )
        })
    {
        return true;
    }
    if inner.len() <= 6
        && inner
            .bytes()
            .all(|b| matches!(b.to_ascii_lowercase(), b'i' | b'v' | b'x' | b'l'))
        && (bracketed || inner.len() > 1 || inner == "i")
    {
        return true;
    }
    if bracketed && inner.len() == 1 && inner.bytes().all(|b| b.is_ascii_alphabetic()) {
        return true;
    }
    let lower = inner.to_ascii_lowercase();
    for prefix in ["note ", "note", "fn-", "fn ", "fn", "n-", "n", "f", "e"] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.len() <= 4
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

pub(super) fn is_footnote_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "aside" | "div" | "section" | "li" | "p") {
        return false;
    }
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype
        .split_whitespace()
        .any(|t| matches!(t, "footnote" | "endnote" | "rearnote" | "note"))
        || matches!(role.as_str(), "doc-footnote" | "doc-endnote")
}

/// Recognizes HTML5/DPUB-ARIA/Pandoc footnote-list containers (`<aside role="doc-endnotes">`,
/// `<section class="footnotes">`, etc.) whose direct `<li id="...">` items represent individual
/// footnotes without repeating `role="doc-footnote"` on every `<li>` (`R4-17`).
pub(super) fn is_html_footnotes_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "aside" | "section" | "div") {
        return false;
    }
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    role.split_whitespace()
        .any(|t| matches!(t, "doc-endnotes" | "doc-footnotes"))
        || has_class_token(e, |t| matches!(t, "footnotes" | "endnotes"))
}

pub(super) fn is_noteref_anchor(e: &BytesStart<'_>) -> bool {
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype.split_whitespace().any(|t| t == "noteref")
        || role.split_whitespace().any(|t| t == "doc-noteref")
        || has_class_token(e, |t| t == "footnote-ref")
}

fn is_backlink_anchor(e: &BytesStart<'_>) -> bool {
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype.split_whitespace().any(|t| t == "backlink")
        || role.split_whitespace().any(|t| t == "doc-backlink")
        || has_class_token(e, |t| matches!(t, "footnote-back" | "footnote-backref"))
}

/// Removes a separator left immediately after a stripped leading backlink anchor (such as Pandoc's
/// `<a role="doc-backlink">1</a>. Note text`, `R4-16`), without touching leading ellipses (`...`)
/// or notes that did not begin with a stripped backlink anchor.
fn strip_leading_post_backlink_separator(inlines: &mut [Inline]) {
    let has_more = inlines.len() > 1;
    let Some(Inline::Text(first)) = inlines.first_mut() else {
        return;
    };
    let trimmed = first.trim_start();
    let Some(sep) = trimmed.chars().next() else {
        return;
    };
    if !matches!(sep, '.' | ':' | ')' | ']') {
        return;
    }
    let after_sep = &trimmed[sep.len_utf8()..];
    // Preserve leading ellipses (`..` / `...`) and text that runs directly into a word.
    if after_sep.starts_with(char::is_whitespace) || after_sep.starts_with('\u{00A0}') {
        let rest = after_sep.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{00A0}');
        if !rest.is_empty() || has_more {
            *first = rest.to_string();
        }
    } else if after_sep.is_empty() && has_more {
        first.clear();
    }
}

/// Removes a marker at the start of a note when it repeats the label of the note reference.
///
/// Only a token equal to the label is removed, in one of the forms `1`, `1.`, `1:`, `1)`,
/// `[1]`, or `(1)`. A different number, or a longer one such as the year in `1984 was`, is
/// note content and stays. A note that holds nothing but the marker also stays.
pub(super) fn strip_leading_note_marker(
    note: &mut Vec<Inline>,
    noteref_label: &str,
    has_leading_backlink_anchor: bool,
) {
    let label = collapse_ws(noteref_label);
    let core = marker_core(&label);
    if core.is_empty() {
        return;
    }
    match leading_marker(note, core, has_leading_backlink_anchor) {
        Some(MarkerCut::Prefix(len)) => {
            if let Some(Inline::Text(text)) = note.first_mut() {
                text.drain(..len);
            }
        }
        Some(MarkerCut::Whole) => {
            let line_breaks = note[1..]
                .iter()
                .take_while(|i| matches!(i, Inline::LineBreak))
                .count();
            note.drain(..=line_breaks);
        }
        None => return,
    }
    *note = normalize_inlines(std::mem::take(note));
}

/// The part of the first inline that is the marker.
enum MarkerCut {
    /// The first bytes of a leading text run.
    Prefix(usize),
    /// The whole first inline.
    Whole,
}

struct MarkerMatch {
    /// Bytes of the marker and of the whitespace after it.
    len: usize,
    /// The marker has brackets or closing punctuation (`.`, `)`, `:`, `]`, `—`, `–`, `-`).
    decorated: bool,
    /// Whitespace follows the marker.
    spaced: bool,
    /// Separator after the marker included a tab or non-breaking space.
    special_sep: bool,
}

/// A marker label without one pair of brackets and without its closing punctuation.
fn marker_core(label: &str) -> &str {
    let label = label.trim();
    let label = label
        .strip_suffix(|c: char| matches!(c, '.' | ':'))
        .unwrap_or(label);
    let core = if let Some(inner) = label.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
        inner
    } else if let Some(inner) = label.strip_prefix('(').and_then(|l| l.strip_suffix(')')) {
        inner
    } else {
        label.strip_suffix(')').unwrap_or(label)
    };
    core.trim()
}

/// Matches `core` as a complete token at the start of `text`.
///
/// The token ends at whitespace or at the end of `text`. A symbol such as `*` can also stand
/// directly before a word. Any other character after the token makes it part of a longer one.
fn match_marker(text: &str, core: &str) -> Option<MarkerMatch> {
    let body = text.trim_start();
    let (rest, decorated) = if let Some(inner) = body.strip_prefix('[') {
        (inner.strip_prefix(core)?.strip_prefix(']')?, true)
    } else if let Some(inner) = body.strip_prefix('(') {
        (inner.strip_prefix(core)?.strip_prefix(')')?, true)
    } else {
        let rest = body.strip_prefix(core)?;
        match rest.strip_prefix(')') {
            Some(closed) => (closed, true),
            None => (rest, false),
        }
    };
    let (rest, decorated) = match rest.strip_prefix(|c: char| matches!(c, '.' | ':')) {
        Some(punctuated) => (punctuated, true),
        None => (rest, decorated),
    };
    // Optional dash separator (`1 — text`, `1 – text`, `1 - text`, `1—text`).
    // Never treat a numeric range (`1–2 Samuel`, `1 – 3 pages`, `1 - 3 pages`) as a footnote marker.
    let (rest, decorated) = if !decorated {
        let ws_trimmed = rest.trim_start();
        if let Some(after_dash) = ws_trimmed.strip_prefix(['\u{2014}', '\u{2013}'])
            && !after_dash
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
        {
            (after_dash, true)
        } else if ws_trimmed.len() < rest.len()
            && let Some(after_hyphen) = ws_trimmed.strip_prefix('-')
            && after_hyphen.starts_with(char::is_whitespace)
            && !after_hyphen
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
        {
            (after_hyphen, true)
        } else {
            (rest, decorated)
        }
    } else {
        (rest, decorated)
    };
    let after = rest.trim_start();
    let ws_slice = &rest[..rest.len() - after.len()];
    let spaced = !ws_slice.is_empty();
    let special_sep = ws_slice.contains(['\t', '\u{00A0}']);
    let symbol_before_word = !decorated
        && !core.chars().any(char::is_alphanumeric)
        && after.starts_with(char::is_alphanumeric);
    if !spaced && !after.is_empty() && !symbol_before_word {
        return None;
    }
    Some(MarkerMatch {
        len: text.len() - after.len(),
        decorated,
        spaced,
        special_sep,
    })
}

fn leading_marker(
    note: &[Inline],
    core: &str,
    has_leading_backlink_anchor: bool,
) -> Option<MarkerCut> {
    let (first, rest) = note.split_first()?;
    let next = rest.first();
    // A bare letter or word can be the first word of the note, so it needs more evidence.
    let is_bare_word = |m: &MarkerMatch| !m.decorated && core.chars().any(char::is_alphabetic);
    let is_bare_numeral = |m: &MarkerMatch| {
        !m.decorated
            && !m.special_sep
            && !has_leading_backlink_anchor
            && core.chars().all(|c| c.is_ascii_digit())
    };
    match first {
        Inline::Text(text) => {
            let m = match_marker(text, core)?;
            if is_bare_word(&m) {
                return None;
            }
            if m.len < text.len() {
                // Never strip a bare leading numeral separated only by an ordinary ASCII space
                // (e.g. `"1 Corinthians"`, `"1 2 3 go."`, `"1 1/2 cups"`, `"1 mile north"`):
                // genuine footnote markers carry punctuation, a dash, a tab, an NBSP, or markup.
                if is_bare_numeral(&m) {
                    return None;
                }
                return Some(MarkerCut::Prefix(m.len));
            }
            // The text run is only the marker. Without whitespace or punctuation after it, the
            // next inline can continue the token, as the superscript does in `1<sup>st</sup>`.
            let ends_token = m.spaced || m.decorated || matches!(next, Some(Inline::LineBreak));
            if is_bare_numeral(&m) && !matches!(next, Some(Inline::LineBreak)) {
                return None;
            }
            (ends_token && rest.iter().any(has_text)).then_some(MarkerCut::Whole)
        }
        Inline::Superscript(_) | Inline::Subscript(_) | Inline::Strong(_) | Inline::Emphasis(_) => {
            let mut plain = String::new();
            first.plain_text(&mut plain);
            let m = match_marker(&plain, core)?;
            let is_raised = matches!(first, Inline::Superscript(_) | Inline::Subscript(_));
            // A raised number before a slash is the numerator of a fraction.
            let is_numerator = matches!(
                next,
                Some(Inline::Text(t)) if t.starts_with(['/', '\u{2044}'])
            );
            (m.len == plain.len()
                && (is_raised || !is_bare_word(&m))
                && !is_numerator
                && rest.iter().any(has_text))
            .then_some(MarkerCut::Whole)
        }
        _ => None,
    }
}

fn has_text(inline: &Inline) -> bool {
    let mut plain = String::new();
    inline.plain_text(&mut plain);
    !plain.trim().is_empty()
}
