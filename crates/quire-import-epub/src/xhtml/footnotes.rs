//! Footnote and endnote analysis over a built document: which elements define notes, which
//! references in the same file point at them, and the spine-wide cache that resolves references
//! to notes in other files.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, MAX_IMPORT_PATH_BYTES, count_inline_bytes, count_inline_nodes,
    count_inline_words,
};
use quire_core::importer::postprocess::{collapse_ws, normalize_inlines};
use quire_core::importer::zip_io::resolve_href;
use quire_core::model::Inline;
use quire_core::policy::MAX_CACHED_NOTE_DOM_BYTES;

use super::align::{BookCss, FontScope, FontWalk, Sheets};
use super::dom::{Built, Dom, NodeId, ROOT};
use super::note_links::{self, Citation, LinkProof, NoteBlock, NoteLinks, marker_key};
use super::push_styled_text;
use super::ruby::{RubyText, is_ruby_root};
use super::tags::{Tag, mark};

#[derive(Clone)]
pub(super) struct FootnoteDef {
    /// The element that defines the note: the first indexed one with its id. A later element
    /// with the same id defines nothing, so no reference consumes it and it reads in place.
    pub(super) node: NodeId,
    pub(super) inlines: Vec<Inline>,
    pub(super) inline_count: usize,
    pub(super) word_count: usize,
    pub(super) text_bytes: usize,
    pub(super) stripped_leading_backlink: bool,
    pub(super) has_leading_backlink_anchor: bool,
    /// The marker the note starts with (`NoteBlock::marker`).
    marker: Option<String>,
}

impl FootnoteDef {
    /// Whether a plain link with the marker `label` can cite this note: not when the note
    /// starts with another marker.
    pub(super) fn answers(&self, label: &str) -> bool {
        self.marker
            .as_deref()
            .is_none_or(|marker| marker == marker_key(label))
    }

    fn heap_bytes(&self) -> usize {
        self.text_bytes + self.inline_count * size_of::<Inline>()
    }
}

/// The notes of one document, by id. `BTreeMap` gives document-chosen ids a guaranteed
/// `O(log N)` worst-case lookup on `wasm32` without relying on OS hash entropy.
#[derive(Clone, Default)]
pub(super) struct NoteDefs {
    /// The notes a reference can resolve to.
    proven: BTreeMap<String, FootnoteDef>,
    /// The blocks that are notes only when a reference in another file proves it.
    linked: BTreeMap<String, (LinkProof, FootnoteDef)>,
    /// The id a note is kept under, by its other ids.
    aliases: BTreeMap<String, String>,
}

impl NoteDefs {
    fn is_empty(&self) -> bool {
        self.proven.is_empty() && self.linked.is_empty()
    }

    /// The id that the note named by `fragment` is kept under, or `fragment` itself.
    pub(super) fn id_of<'s>(&'s self, fragment: &'s str) -> &'s str {
        self.aliases.get(fragment).map_or(fragment, String::as_str)
    }

    pub(super) fn get(&self, id: &str) -> Option<&FootnoteDef> {
        self.proven.get(id)
    }

    pub(super) fn remove(&mut self, id: &str) -> Option<FootnoteDef> {
        self.proven.remove(id)
    }

    /// Takes the note `id` as proven. Returns whether there is one.
    pub(super) fn prove(&mut self, id: &str) -> bool {
        if let Some((id, (_, def))) = self.linked.remove_entry(id) {
            self.proven.insert(id, def);
            return true;
        }
        self.proven.contains_key(id)
    }

    /// The elements that define the proven notes, with the ids of those notes.
    pub(super) fn nodes(&self) -> HashMap<NodeId, String> {
        self.proven
            .iter()
            .map(|(id, def)| (def.node, id.clone()))
            .collect()
    }

    fn heap_bytes(&self) -> usize {
        let proven = self.proven.iter();
        let linked = self.linked.iter().map(|(id, (_, def))| (id, def));
        let aliases = self.aliases.iter().map(|(a, id)| a.len() + id.len());
        proven
            .chain(linked)
            .map(|(id, def)| id.len() + def.heap_bytes())
            .chain(aliases)
            .sum()
    }
}

/// The notes one document defines, and the ids that a reference in the same document consumes.
pub(super) struct FootnoteIndex {
    pub(super) notes: NoteDefs,
    /// The links in running text that read as note markers.
    pub(super) citations: HashMap<NodeId, Citation>,
    /// Fragment ids referenced by a same-file note reference (`epub:type="noteref"` /
    /// `role="doc-noteref"`, or a plain same-file `#id` link whose marker text satisfies
    /// `looks_like_plain_footnote_marker`), plus the notes that an unconsumed note cites.
    pub(super) same_file_referenced: BTreeSet<String>,
    /// Number of note definitions still open at EOF that were left in place instead of indexed.
    pub(super) unclosed_eof_defs: usize,
}

/// A spine document built ahead of its turn to resolve a cross-file note reference.
pub(crate) struct ScannedDoc {
    pub(super) built: Built,
    pub(super) index: FootnoteIndex,
}

impl ScannedDoc {
    /// Builds `xhtml` and indexes its notes, charging `budget`. The document's `<style>` rules
    /// are charged, and what they lost reported, when its spine turn reads its head.
    pub(super) fn build(
        xhtml: &str,
        path: &str,
        css: &mut BookCss<'_>,
        budget: &mut ImportContentBudget,
    ) -> Result<Self, ImportError> {
        let built = super::dom::build(xhtml, path, budget)?;
        let file_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let local_css = super::head::read_local_css(&built.dom, path, css.rules)?;
        let sheets = Sheets {
            manifest: css.rules,
            local: local_css.as_ref(),
        };
        let fonts = FontWalk::new(sheets, css.cache);
        let index = index_footnotes(&built.dom, path, file_dir, fonts, budget)?;
        Ok(Self { built, index })
    }

    /// The heap bytes the tree and the note index hold.
    fn heap_bytes(&self) -> usize {
        let index = &self.index;
        let referenced: usize = index.same_file_referenced.iter().map(String::len).sum();
        let citations = index.citations.len() * size_of::<(NodeId, Citation)>();
        self.built.dom.heap_bytes() + index.notes.heap_bytes() + referenced + citations
    }
}

/// Spine-wide cross-file footnote/endnote resolution cache.
/// Builds a note file before lowering the first document that cites it, and keeps the built
/// document (up to `MAX_CACHED_NOTE_DOM_BYTES` in total) for when the spine reaches that file.
/// A document built early is charged to `ZipBudget` and the content budget then; when the cache
/// cannot keep it, a later build of the same document uses spare budgets, so every document is
/// charged once whatever the cache kept.
#[derive(Default)]
pub(crate) struct CrossFileFootnotes {
    /// The notes of each file, by normalized archive path.
    notes_by_file: BTreeMap<String, NoteDefs>,
    /// Normalized archive paths already scanned (even if empty or missing).
    pub(super) scanned_paths: BTreeSet<String>,
    /// Normalized archive paths whose own spine turn already completed.
    pub(super) parsed_paths: BTreeSet<String>,
    cached_files: BTreeMap<String, (usize, ScannedDoc)>,
    cached_bytes: usize,
    /// Normalized archive paths built and charged before their spine turn, until that turn.
    charged_early: BTreeSet<String>,
    /// Fragment IDs already consumed by a cross-file noteref, keyed by normalized archive path.
    pub(super) consumed: BTreeMap<String, BTreeSet<String>>,
}

impl CrossFileFootnotes {
    pub(crate) fn take_cached_file(&mut self, path: &str) -> Option<ScannedDoc> {
        let (bytes, doc) = self.cached_files.remove(path)?;
        self.cached_bytes = self.cached_bytes.saturating_sub(bytes);
        self.charged_early.remove(path);
        Some(doc)
    }

    /// Whether `path` was built and charged before its spine turn, and the cache did not keep
    /// it. Ends that state: a later spine turn of the same path is charged as usual.
    pub(crate) fn take_charged_early(&mut self, path: &str) -> bool {
        self.charged_early.remove(path)
    }

    pub(super) fn was_charged_early(&self, path: &str) -> bool {
        self.charged_early.contains(path)
    }

    pub(super) fn store_scanned_file(&mut self, path: String, doc: ScannedDoc) {
        self.scanned_paths.insert(path.clone());
        self.charged_early.insert(path.clone());
        if !doc.index.notes.is_empty() {
            self.notes_by_file
                .insert(path.clone(), doc.index.notes.clone());
        }
        let bytes = doc.heap_bytes();
        if self.cached_bytes.saturating_add(bytes) <= MAX_CACHED_NOTE_DOM_BYTES {
            self.cached_bytes += bytes;
            self.cached_files.insert(path, (bytes, doc));
        }
    }

    /// Keeps a document built before its spine turn for another reason (the TOC structure
    /// scan), under the same byte bound, without reading its notes yet.
    /// Returns whether it kept the document.
    pub(super) fn cache_built_file(&mut self, path: String, doc: ScannedDoc) -> bool {
        self.charged_early.insert(path.clone());
        let bytes = doc.heap_bytes();
        if self.cached_files.contains_key(&path)
            || self.cached_bytes.saturating_add(bytes) > MAX_CACHED_NOTE_DOM_BYTES
        {
            return false;
        }
        self.cached_bytes += bytes;
        self.cached_files.insert(path, (bytes, doc));
        true
    }

    /// Reads the notes of a document already cached, so a note scan never builds it again.
    pub(super) fn adopt_cached_file(&mut self, path: &str) -> bool {
        let Some((_, doc)) = self.cached_files.get(path) else {
            return false;
        };
        if !doc.index.notes.is_empty() && !self.notes_by_file.contains_key(path) {
            self.notes_by_file
                .insert(path.to_string(), doc.index.notes.clone());
        }
        true
    }

    /// Records that the spine reached `path`, whose notes are `notes`. What no reference has
    /// proven a note by now is about to be read as text, so it can no longer become one.
    pub(super) fn record_parsed_file(&mut self, path: &str, notes: &NoteDefs) {
        self.scanned_paths.insert(path.to_string());
        self.parsed_paths.insert(path.to_string());
        if let Some(known) = self.notes_by_file.get_mut(path) {
            known.linked.clear();
        } else if !notes.proven.is_empty() {
            let notes = NoteDefs {
                proven: notes.proven.clone(),
                linked: BTreeMap::new(),
                aliases: notes.aliases.clone(),
            };
            self.notes_by_file.insert(path.to_string(), notes);
        }
    }

    /// Takes the block of file `path` that `fragment` names as a note when the reference
    /// `citation` in the file `source` proves it one. An explicit `noteref` has no `citation`.
    pub(super) fn prove_note(
        &mut self,
        path: &str,
        fragment: &str,
        source: &str,
        citation: Option<&Citation>,
    ) {
        let Some(notes) = self.notes_by_file.get_mut(path) else {
            return;
        };
        let id = notes.id_of(fragment);
        if let Some((proof, _)) = notes.linked.get(id)
            && proof.holds_for(source, citation)
        {
            let id = id.to_string();
            notes.prove(&id);
        }
    }

    /// The note of file `path` that `fragment` names, with the id it is kept under.
    pub(super) fn note(&self, path: &str, fragment: &str) -> Option<(&str, &FootnoteDef)> {
        let notes = self.notes_by_file.get(path)?;
        let (id, def) = notes.proven.get_key_value(notes.id_of(fragment))?;
        Some((id, def))
    }

    pub(super) fn consumed_ids_for(&self, path: &str) -> Vec<String> {
        self.consumed
            .get(path)
            .map(|ids| ids.iter().cloned().collect())
            .unwrap_or_default()
    }
}

fn has_non_ws_inline(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => !s.trim().is_empty(),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            has_non_ws_inline(children)
        }
        Inline::Ruby { base, annotation } => {
            !base.trim().is_empty() || !annotation.trim().is_empty()
        }
        Inline::LineBreak => false,
    })
}

fn push_footnote_block_break(
    def: &mut DefText,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if !def.has_text {
        return Ok(());
    }
    let buf = &mut def.buf;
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

/// The fragment of an `href` that points into `source_path` itself.
pub(super) fn same_file_fragment<'h>(
    href: &'h str,
    source_path: &str,
    file_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<Option<&'h str>, ImportError> {
    let trimmed = href.trim();
    if is_external_href(trimmed) {
        return Ok(None);
    }
    let Some((raw_file_part, frag)) = trimmed.split_once('#') else {
        return Ok(None);
    };
    if frag.is_empty() {
        return Ok(None);
    }
    if raw_file_part.is_empty() {
        return Ok(Some(frag));
    }
    content_budget.add_path_work(file_dir.len().saturating_add(raw_file_part.len()).max(1))?;
    if raw_file_part.len() <= MAX_IMPORT_PATH_BYTES * 4
        && resolve_href(file_dir, raw_file_part) == source_path
    {
        return Ok(Some(frag));
    }
    Ok(None)
}

pub(super) fn is_external_href(href: &str) -> bool {
    ["http://", "https://", "mailto:", "tel:", "data:"]
        .iter()
        .any(|scheme| {
            href.get(..scheme.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
        })
}

/// A note reference longer than this is not a marker, so its text is not compared with the note.
pub(super) const MAX_NOTEREF_LABEL_BYTES: usize = 64;

/// The first `MAX_NOTEREF_LABEL_BYTES` bytes of a reference's visible text, with whitespace runs collapsed, and
/// whether any of it sits in a `<sup>`.
fn anchor_marker_text(dom: &Dom, n: NodeId, prune: bool) -> (String, bool) {
    fn walk(dom: &Dom, n: NodeId, prune: bool, text: &mut String, sup: &mut bool) {
        for child in dom.children(n) {
            if dom.is_text(child) {
                if text.len() < MAX_NOTEREF_LABEL_BYTES {
                    push_marker_text(text, dom.text(child));
                }
                continue;
            }
            if dom.self_closed(child) || (prune && dom.pruned(child)) {
                continue;
            }
            if dom.tag(child) == Tag::Sup {
                *sup = true;
            }
            walk(dom, child, prune, text, sup);
        }
    }
    let mut text = String::new();
    let mut sup = false;
    walk(dom, n, prune, &mut text, &mut sup);
    (text, sup)
}

fn push_marker_text(dst: &mut String, txt: &str) {
    for ch in txt.chars() {
        let is_ws = ch.is_whitespace() || ch == '\u{00A0}';
        if is_ws {
            // Leading whitespace does not count toward the cap, and internal runs
            // collapse the way body text does.
            if dst.is_empty() || dst.ends_with(' ') {
                continue;
            }
            if dst.len() < MAX_NOTEREF_LABEL_BYTES {
                dst.push(' ');
            } else {
                break;
            }
        } else if dst.len() + ch.len_utf8() <= MAX_NOTEREF_LABEL_BYTES {
            dst.push(ch);
        } else {
            break;
        }
    }
}

struct Indexer<'d, 'b> {
    dom: &'d Dom,
    fonts: FontWalk<'b>,
    links: NoteLinks,
    source_path: &'b str,
    file_dir: &'b str,
    content_budget: &'b mut ImportContentBudget,
    notes: NoteDefs,
    referenced: BTreeSet<String>,
    /// The plain links whose text reads as a marker, each with the id it names and its text.
    plain_refs: Vec<(String, String)>,
    /// The same-file references inside each note definition, keyed by the note's id, or by
    /// `None` for an element whose id an earlier definition took, which always reads in place.
    note_refs_order: Vec<(Option<String>, Vec<NoteRef>)>,
    unclosed_eof_defs: usize,
}

/// A same-file reference inside a note: the id it names and, for a plain link, its text.
type NoteRef = (String, Option<String>);

#[derive(Clone, Copy, Default)]
struct BodyScope {
    font: FontScope,
    in_sup: bool,
    in_svg: bool,
    in_anchor: bool,
}

#[derive(Clone, Copy, Default)]
struct DefScope {
    font: FontScope,
    in_svg: bool,
    in_anchor: bool,
}

#[derive(Default)]
struct DefText {
    buf: Vec<Inline>,
    refs: Vec<NoteRef>,
    stripped_leading_backlink: bool,
    has_leading_backlink_anchor: bool,
    /// A link that only led back to the reference was left out.
    dropped_backlink: bool,
    /// `buf` holds text other than whitespace, as `str::trim` and the cleanup of the finished
    /// note count it. Text reaches `buf` only through `DefText::append`, which reads only what
    /// it adds. Once set it stays set: a block break trims only the whitespace after that text.
    has_text: bool,
}

impl DefText {
    /// Runs `add`, which may only append to `buf`: push inlines or extend the text of its last
    /// one. Until `buf` holds text, only the inlines `add` pushed and the text it appended are
    /// read, so a definition costs time linear in its size however many blocks it holds.
    fn append<R>(
        &mut self,
        add: impl FnOnce(&mut Vec<Inline>) -> Result<R, ImportError>,
    ) -> Result<R, ImportError> {
        if self.has_text {
            return add(&mut self.buf);
        }
        let len = self.buf.len();
        let last_text_len = match self.buf.last() {
            Some(Inline::Text(s)) => Some(s.len()),
            _ => None,
        };
        let added = add(&mut self.buf)?;
        let extended = match (last_text_len, len.checked_sub(1).map(|i| &self.buf[i])) {
            (Some(old), Some(Inline::Text(s))) => !s[old..].trim().is_empty(),
            _ => false,
        };
        self.has_text = extended || has_non_ws_inline(&self.buf[len..]);
        Ok(added)
    }
}

/// Indexes the footnote definitions of one document and the same-file references to them.
///
/// Definitions are the blocks that `note_links` reads as notes, outside `<head>` and outside
/// hidden or skipped content. A definition still open when the document ends is not indexed.
pub(super) fn index_footnotes(
    dom: &Dom,
    source_path: &str,
    file_dir: &str,
    fonts: FontWalk<'_>,
    content_budget: &mut ImportContentBudget,
) -> Result<FootnoteIndex, ImportError> {
    let mut ix = Indexer {
        dom,
        fonts,
        links: note_links::survey(dom, source_path, file_dir, content_budget)?,
        source_path,
        file_dir,
        content_budget,
        notes: NoteDefs::default(),
        referenced: BTreeSet::new(),
        plain_refs: Vec::new(),
        note_refs_order: Vec::new(),
        unclosed_eof_defs: 0,
    };
    ix.walk_body(ROOT, BodyScope::default())?;
    let Indexer {
        links,
        mut notes,
        mut referenced,
        plain_refs,
        note_refs_order,
        unclosed_eof_defs,
        ..
    } = ix;
    let defs = &notes.proven;
    let answers = |id: &str, label: &str| defs.get(id).is_none_or(|def| def.answers(label));
    for (id, label) in plain_refs {
        if answers(&id, &label) {
            referenced.insert(id);
        }
    }
    // A note that no reference consumes renders in place, so the notes it cites are consumed
    // by it. Roots (notes no other unconsumed note cites) go first, so a chain `[C, B->C, A->B]`
    // consumes only `B` (rendered inside `A`) and keeps `C` in place.
    if !note_refs_order.is_empty() {
        let in_place = |src: &Option<String>, referenced: &BTreeSet<String>| {
            src.as_ref().is_none_or(|id| !referenced.contains(id))
        };
        let cites = |src: &Option<String>, (target, label): &NoteRef| {
            src.as_ref() != Some(target)
                && defs.contains_key(target.as_str())
                && label.as_deref().is_none_or(|label| answers(target, label))
        };
        let mut targeted_by_unskipped: BTreeSet<String> = BTreeSet::new();
        for (src, targets) in &note_refs_order {
            if in_place(src, &referenced) {
                for (target, _) in targets.iter().filter(|t| cites(src, t)) {
                    targeted_by_unskipped.insert(target.clone());
                }
            }
        }
        for (src, targets) in &note_refs_order {
            let is_root = src
                .as_ref()
                .is_none_or(|id| !targeted_by_unskipped.contains(id));
            if in_place(src, &referenced) && is_root {
                for (target, _) in targets.iter().filter(|t| cites(src, t)) {
                    referenced.insert(target.clone());
                }
            }
        }
        for (src, targets) in &note_refs_order {
            if in_place(src, &referenced) {
                for (target, _) in targets.iter().filter(|t| cites(src, t)) {
                    referenced.insert(target.clone());
                }
            }
        }
    }
    notes.aliases = links.aliases;
    Ok(FootnoteIndex {
        notes,
        citations: links.citations,
        same_file_referenced: referenced,
        unclosed_eof_defs,
    })
}

impl Indexer<'_, '_> {
    /// The id that a link into this document names, or that the note it names is kept under.
    fn same_file_fragment(&mut self, n: NodeId) -> Result<Option<String>, ImportError> {
        let Some(href) = self.dom.attr(n, "href") else {
            return Ok(None);
        };
        let fragment =
            same_file_fragment(href, self.source_path, self.file_dir, self.content_budget)?;
        let aliases = &self.links.aliases;
        Ok(fragment.map(|id| aliases.get(id).map_or(id, String::as_str).to_string()))
    }

    fn walk_body(&mut self, n: NodeId, scope: BodyScope) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if !dom.is_element(c) {
                continue;
            }
            let tag = dom.tag(c);
            if dom.self_closed(c) {
                if dom.marked(c, mark::NOTEREF)
                    && let Some(frag) = self.same_file_fragment(c)?
                {
                    self.referenced.insert(frag);
                }
                continue;
            }
            if tag == Tag::Head || dom.pruned(c) {
                continue;
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let mut inner = BodyScope { font, ..scope };
            if tag == Tag::Svg {
                inner.in_svg = true;
            }
            if let Some(block) = self.links.blocks.remove(&c) {
                let is_proven = block.unproven.is_none();
                self.index_def(c, block, font.around_note(), scope.in_svg)?;
                if is_proven {
                    self.fonts.leave(entered);
                    continue;
                }
            }
            if tag == Tag::A
                && !scope.in_anchor
                && let Some(frag) = self.same_file_fragment(c)?
            {
                if dom.marked(c, mark::NOTEREF) {
                    self.referenced.insert(frag);
                } else {
                    inner.in_anchor = true;
                    let (text, has_sup) = anchor_marker_text(dom, c, true);
                    if looks_like_plain_footnote_marker(&text, scope.in_sup || has_sup) {
                        self.plain_refs.push((frag, text));
                    }
                }
            }
            if tag == Tag::Sup {
                inner.in_sup = true;
            }
            self.walk_body(c, inner)?;
            self.fonts.leave(entered);
        }
        Ok(())
    }

    /// Indexes note `n`, whose text starts in `font`. The references in a note that nothing
    /// proves yet count where the block is read, not here.
    fn index_def(
        &mut self,
        n: NodeId,
        block: NoteBlock,
        font: FontScope,
        in_svg: bool,
    ) -> Result<(), ImportError> {
        let NoteBlock {
            id,
            marker,
            unproven,
        } = block;
        let mut def = DefText::default();
        let scope = DefScope {
            font,
            in_svg,
            in_anchor: false,
        };
        self.walk_def(n, scope, &mut def)?;
        let defined_earlier = self.notes.proven.contains_key(&id);
        if !def.refs.is_empty() && unproven.is_none() {
            let src = (!defined_earlier).then(|| id.clone());
            self.note_refs_order
                .push((src, std::mem::take(&mut def.refs)));
        }
        if defined_earlier {
            return Ok(());
        }
        if self.dom.open_at_eof(n) {
            self.unclosed_eof_defs = self.unclosed_eof_defs.saturating_add(1);
            return Ok(());
        }
        let mut cleaned = normalize_inlines(def.buf);
        let leading = cleaned.iter().take_while(|i| is_blank_or_break(i)).count();
        cleaned.drain(..leading);
        while cleaned.last().is_some_and(is_blank_or_break) {
            cleaned.pop();
        }
        if def.stripped_leading_backlink {
            strip_leading_post_backlink_separator(&mut cleaned);
        }
        if def.dropped_backlink {
            strip_emptied_brackets(&mut cleaned);
        }
        let cleaned = normalize_inlines(cleaned);
        if !cleaned.is_empty() {
            let inline_count = count_inline_nodes(&cleaned);
            let word_count = count_inline_words(&cleaned);
            let text_bytes = count_inline_bytes(&cleaned);
            let def = FootnoteDef {
                node: n,
                inlines: cleaned,
                inline_count,
                word_count,
                text_bytes,
                stripped_leading_backlink: def.stripped_leading_backlink,
                has_leading_backlink_anchor: def.has_leading_backlink_anchor,
                marker,
            };
            match unproven {
                Some(proof) => {
                    self.notes.linked.entry(id).or_insert((proof, def));
                }
                None => {
                    self.notes.proven.insert(id, def);
                }
            }
        }
        Ok(())
    }

    fn walk_def(
        &mut self,
        n: NodeId,
        scope: DefScope,
        def: &mut DefText,
    ) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if dom.is_text(c) {
                let budget = &mut *self.content_budget;
                def.append(|buf| push_styled_text(buf, dom.text(c), scope.font.style, budget))?;
                continue;
            }
            let tag = dom.tag(c);
            if dom.self_closed(c) {
                match tag {
                    Tag::Br => {
                        self.content_budget.add_inlines(1)?;
                        def.buf.push(Inline::LineBreak);
                    }
                    Tag::Hr => push_footnote_block_break(def, self.content_budget)?,
                    Tag::A if dom.marked(c, mark::NOTEREF) => {
                        if let Some(frag) = self.same_file_fragment(c)? {
                            def.refs.push((frag, None));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if scope.in_svg && matches!(tag, Tag::Title | Tag::Desc | Tag::Metadata) {
                continue;
            }
            if dom.marked(c, mark::BACKLINK) {
                if !def.has_text {
                    def.stripped_leading_backlink = true;
                }
                def.dropped_backlink = true;
                continue;
            }
            if self.links.return_links.contains(&c) {
                def.dropped_backlink = true;
                continue;
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let mut inner = DefScope { font, ..scope };
            let mut is_nested_noteref = false;
            let mut plain_ref: Option<NoteRef> = None;
            if tag == Tag::A
                && !scope.in_anchor
                && let Some(frag) = self.same_file_fragment(c)?
            {
                if dom.marked(c, mark::NOTEREF) {
                    def.refs.push((frag, None));
                    is_nested_noteref = true;
                } else {
                    inner.in_anchor = true;
                    let (text, has_sup) = anchor_marker_text(dom, c, false);
                    if looks_like_plain_footnote_marker(&text, scope.font.style.sup || has_sup) {
                        plain_ref = Some((frag, Some(text)));
                    }
                }
            }
            if tag == Tag::Svg {
                inner.in_svg = true;
                self.walk_def(c, inner, def)?;
            } else if tag == Tag::A
                && !is_nested_noteref
                && !def.has_text
                && dom.attr(c, "href").is_some_and(|h| h.contains('#'))
            {
                def.has_leading_backlink_anchor = true;
                self.walk_def(c, inner, def)?;
            } else if is_ruby_root(dom, c) {
                let budget = &mut *self.content_budget;
                def.append(|buf| {
                    RubyText::collect(dom, c, false, budget)?.finish_into(
                        buf,
                        scope.font.style,
                        budget,
                    )
                })?;
            } else {
                let block = tag.is_note_block();
                if block {
                    push_footnote_block_break(def, self.content_budget)?;
                }
                if tag == Tag::Br {
                    self.content_budget.add_inlines(1)?;
                    def.buf.push(Inline::LineBreak);
                }
                self.walk_def(c, inner, def)?;
                if block && !tag.is_void() {
                    push_footnote_block_break(def, self.content_budget)?;
                }
            }
            def.refs.extend(plain_ref);
            self.fonts.leave(entered);
        }
        Ok(())
    }
}

fn is_blank_or_break(inline: &Inline) -> bool {
    matches!(inline, Inline::LineBreak) || matches!(inline, Inline::Text(s) if s.trim().is_empty())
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

/// Removes a separator left immediately after a stripped leading backlink anchor (such as Pandoc's
/// `<a role="doc-backlink">1</a>. Note text`), without touching leading ellipses (`...`)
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

/// Removes the brackets that a dropped backlink leaves empty at either end of a note, as in
/// `[<a href="#ref1">↩</a>] Note text`.
fn strip_emptied_brackets(inlines: &mut [Inline]) {
    const EMPTIED: &[&str] = &["[]", "()"];
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        let text = first.trim_start();
        if let Some(rest) = EMPTIED.iter().find_map(|b| text.strip_prefix(b)) {
            *first = rest.trim_start().to_string();
        }
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        let text = last.trim_end();
        if let Some(rest) = EMPTIED.iter().find_map(|b| text.strip_suffix(b)) {
            last.truncate(rest.trim_end().len());
        }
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

pub(super) struct MarkerMatch {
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
pub(super) fn marker_core(label: &str) -> &str {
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
pub(super) fn match_marker(text: &str, core: &str) -> Option<MarkerMatch> {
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
