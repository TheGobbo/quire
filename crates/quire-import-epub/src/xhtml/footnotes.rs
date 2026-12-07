use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, count_inline_bytes, count_inline_nodes, count_inline_words,
};
use quire_core::importer::postprocess::{collapse_ws, normalize_inlines};
use quire_core::model::Inline;

use crate::opf::{attr_value, local_name};

use super::ruby::{RubySpanRole, RubyState, classify_ruby_span};
use super::tags::{
    is_body_content_tag, is_hidden_element, is_html_void_tag, is_skipped_tag, is_svg_metadata_tag,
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
    /// Byte offsets (matching `quick_xml::Reader::buffer_position()` after `Event::Start`) of
    /// `<table>` start tags that have no matching `</table>` before `</body>` or EOF.
    pub(super) unclosed_tables: HashSet<u64>,
}

/// Pre-scans an XHTML document for EPUB3 footnote/endnote `<aside>` definitions keyed by `id`
/// and records which `<table>` start tags lack a matching `</table>` end tag so closed tables
/// are never torn by stray non-cell markup while truly unclosed tables recover cleanly.
///
/// This scan reads every element of the document before the section parser does, so it is
/// where the document's elements are charged to `MAX_EPUB_XML_ELEMENTS`. The section parser
/// reads the same elements again and does not charge them a second time.
pub(super) fn prescan_xhtml(
    xhtml: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<XhtmlPrescan, ImportError> {
    let mut defs: HashMap<String, FootnoteDef> = HashMap::new();
    let mut open_tables: Vec<u64> = Vec::new();
    let mut unclosed_tables: HashSet<u64> = HashSet::new();
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut in_head = false;
    let mut head_skip_tag: Option<String> = None;
    let mut seen_body = false;
    let mut body_skip_depth = 0usize;
    let mut body_svg_depth = 0usize;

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
                    if is_footnote_container(&tag, &e)
                        && let Some(id) = attr_value(&e, "id")
                        && !id.is_empty()
                    {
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
                    } else if tag == "table" {
                        open_tables.push(event_pos);
                    }
                } else {
                    if !is_void {
                        depth += 1;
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
                        && !ruby.active
                        && !has_non_ws_inline(&buf)
                        && attr_value(&e, "href").is_some_and(|h| h.contains('#'))
                    {
                        has_leading_backlink_anchor = true;
                    } else {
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
                } else if skip_backlink_depth == 0 && skip_svg_meta_depth == 0 && tag == "br" {
                    content_budget.add_inlines(1)?;
                    buf.push(Inline::LineBreak);
                }
            }
            // Text nodes, CDATA sections, and entity references are all character data.
            Ok(ev @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_)))
                if active_id.is_some() && skip_backlink_depth == 0 && skip_svg_meta_depth == 0 =>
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
                    if tag == "svg" {
                        body_svg_depth = body_svg_depth.saturating_sub(1);
                    } else if tag == "table" {
                        open_tables.pop();
                    } else if tag == "body" {
                        unclosed_tables.extend(open_tables.drain(..));
                    }
                    continue;
                }
                if skip_backlink_depth > 0 {
                    skip_backlink_depth -= 1;
                } else if skip_svg_meta_depth > 0 {
                    skip_svg_meta_depth -= 1;
                } else {
                    if tag == "svg" {
                        svg_depth = svg_depth.saturating_sub(1);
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
                    let cleaned = normalize_inlines(std::mem::take(&mut buf));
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
    unclosed_tables.extend(open_tables);
    Ok(XhtmlPrescan {
        footnote_defs: defs,
        unclosed_tables,
    })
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

pub(super) fn is_noteref_anchor(e: &BytesStart<'_>) -> bool {
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype.split_whitespace().any(|t| t == "noteref") || role == "doc-noteref"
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
