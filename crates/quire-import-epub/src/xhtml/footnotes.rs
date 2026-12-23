//! Footnote and endnote analysis over a built document: which elements define notes, which
//! references in the same file point at them, and the spine-wide cache that resolves references
//! to notes in other files.
//!
//! A note is its element. `note_links` decides once which element each id names, and everything
//! here and in lowering goes by the `NodeId` of that element: what a reference takes, what leaves
//! the flow, and what a later file may still copy. A document built twice has the same elements,
//! so the ids hold between the build that indexed a note and the one that prints its file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, count_inline_bytes, count_inline_nodes,
    count_inline_words, short_path,
};
use quire_core::importer::postprocess::{collapse_ws, normalize_inlines};
use quire_core::model::Inline;
use quire_core::policy::MAX_CACHED_NOTE_DOM_BYTES;

use super::align::{BookCss, FontScope, FontWalk, Sheets};
use super::dom::{Built, Dom, NodeId, ROOT};
use super::note_links::{
    self, Back, Backlink, Citing, Evidence, LinkTarget, NoteBlock, NoteLinks, Place, Reference,
    answers_heading, find_by_fragment, is_return_text, link_target, marker_key,
};
use super::push_styled_text;
use super::ruby::{RubyText, is_ruby_root};
use super::tags::{Tag, mark};

/// The text of a note and what is known about it.
pub(super) struct FootnoteDef {
    /// The marker the note starts with (`NoteBlock::marker`).
    marker: Option<String>,
    evidence: Evidence,
    /// Its links back into other files.
    backlinks: Vec<Backlink>,
    lead: Lead,
    text: NoteText,
    /// The size of the whole text, charged for every copy before it is made.
    size: NoteSize,
}

/// The marker link that opens a note, as in `<a href="#ref1">1</a> Text`.
#[derive(Clone, Copy)]
enum Lead {
    None,
    /// It leads to a reference in the file of the note.
    Verified,
    /// It is this one of `FootnoteDef::backlinks`.
    Backlink(u32),
}

enum NoteText {
    Whole(CleanNote),
    /// It holds links into other files that go out only when they lead back to a reference.
    Parts(Vec<Part>),
}

/// A stretch of a note between its links back, or one of those links.
#[derive(Clone)]
struct Part {
    inlines: Vec<Inline>,
    link: Option<PartLink>,
}

#[derive(Clone, Copy)]
enum PartLink {
    /// It leads back to a reference, so it goes out. The number of the note can be its text, as in
    /// `<a role="doc-backlink">1</a> Text`.
    Gone { took_marker: bool },
    /// It goes out once this one of `FootnoteDef::backlinks` leads to a reference.
    Backlink { index: u32, is_sign: bool },
}

#[derive(Clone, Copy, Default)]
struct NoteSize {
    inlines: usize,
    words: usize,
    bytes: usize,
}

impl NoteSize {
    fn add(&mut self, inlines: &[Inline]) {
        self.inlines += count_inline_nodes(inlines);
        self.words += count_inline_words(inlines);
        self.bytes += count_inline_bytes(inlines);
    }
}

/// The text of a note as a reference prints it.
#[derive(Clone, Default)]
pub(super) struct CleanNote {
    pub(super) inlines: Vec<Inline>,
    /// A link back opened the note and took its marker along.
    pub(super) lost_marker: bool,
}

impl FootnoteDef {
    /// Whether a plain link with the marker `label` can cite this note: not when the note
    /// starts with another marker.
    pub(super) fn answers(&self, label: &str) -> bool {
        self.marker
            .as_deref()
            .is_none_or(|marker| marker == marker_key(label))
    }

    /// Whether the note has no note markup of its own.
    pub(super) fn is_inferred(&self) -> bool {
        !matches!(self.evidence, Evidence::Markup)
    }

    fn is_unproven(&self) -> bool {
        matches!(self.evidence, Evidence::Unproven { .. })
    }

    /// The text without the links that lead back to a reference, and whether a marker link that
    /// does so opens it. `answered` holds the places in `backlinks` of those into other files.
    pub(super) fn text(&self, answered: &Answered) -> (CleanNote, bool) {
        let is_answered = |index| answered.contains(&index);
        let clean = match &self.text {
            NoteText::Whole(clean) => clean.clone(),
            NoteText::Parts(parts) => compose(parts.clone(), is_answered),
        };
        let has_marker_link = match self.lead {
            Lead::None => false,
            Lead::Verified => true,
            Lead::Backlink(index) => is_answered(index),
        };
        (clean, has_marker_link)
    }

    fn heap_bytes(&self) -> usize {
        let text = match &self.text {
            NoteText::Whole(clean) => inline_heap_bytes(&clean.inlines),
            NoteText::Parts(parts) => {
                let inlines = parts.iter().map(|p| inline_heap_bytes(&p.inlines));
                parts.capacity() * size_of::<Part>() + inlines.sum::<usize>()
            }
        };
        let head = match &self.evidence {
            Evidence::Unproven { head: Some(head) } => head.capacity(),
            _ => 0,
        };
        let links = self.backlinks.iter().map(Backlink::heap_bytes);
        text + head
            + self.marker.as_ref().map_or(0, String::capacity)
            + self.backlinks.capacity() * size_of::<Backlink>()
            + links.sum::<usize>()
    }
}

/// The bytes `len` entries of a tree or hash map take. Its nodes and buckets are at least half
/// full, so twice the entries covers what stands empty.
fn map_bytes<T>(len: usize) -> usize {
    2 * len * size_of::<T>()
}

fn inline_heap_bytes(inlines: &Vec<Inline>) -> usize {
    let content = inlines.iter().map(|inline| match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => s.capacity(),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            inline_heap_bytes(children)
        }
        Inline::Ruby { base, annotation } => base.capacity() + annotation.capacity(),
        Inline::LineBreak => 0,
    });
    inlines.capacity() * size_of::<Inline>() + content.sum::<usize>()
}

/// The notes of one document. `BTreeMap` gives document-chosen ids a guaranteed `O(log N)`
/// worst-case lookup on `wasm32` without relying on OS hash entropy.
#[derive(Default)]
pub(super) struct NoteDefs {
    /// The note each id names. The one table that says so.
    names: BTreeMap<String, NodeId>,
    defs: BTreeMap<NodeId, FootnoteDef>,
    /// The notes that hold a picture. They read in place, and a reference to one stays text.
    pictured: BTreeSet<NodeId>,
}

impl NoteDefs {
    /// The note that `fragment` names.
    pub(super) fn find(&self, fragment: &str) -> Option<NodeId> {
        find_by_fragment(fragment, |id| self.names.get(id).copied())
    }

    pub(super) fn get(&self, note: NodeId) -> Option<&FootnoteDef> {
        self.defs.get(&note)
    }

    pub(super) fn is_pictured(&self, note: NodeId) -> bool {
        self.pictured.contains(&note)
    }

    /// Whether a reference in the file of `note` can take it.
    fn is_proven_here(&self, note: NodeId) -> bool {
        self.defs.get(&note).is_some_and(|def| !def.is_unproven())
    }

    fn heap_bytes(&self) -> usize {
        let names = self.names.keys().map(String::capacity);
        let defs = self.defs.values().map(FootnoteDef::heap_bytes);
        map_bytes::<(String, NodeId)>(self.names.len())
            + names.sum::<usize>()
            + map_bytes::<(NodeId, FootnoteDef)>(self.defs.len())
            + defs.sum::<usize>()
            + map_bytes::<NodeId>(self.pictured.len())
    }
}

/// The notes one document defines, and those that a reference in the same document consumes.
pub(super) struct FootnoteIndex {
    /// Shared with the spine-wide cache, which answers references from later files with it.
    pub(super) notes: Rc<NoteDefs>,
    /// The links in running text that cite notes.
    pub(super) citations: HashMap<NodeId, Citing>,
    /// Where the elements with an id stand (`note_links::places_by_id`).
    pub(super) places: Vec<(NodeId, Place)>,
    /// The notes that a same-file reference names (`epub:type="noteref"` / `role="doc-noteref"`,
    /// or a plain same-file `#id` link whose marker text satisfies
    /// `looks_like_plain_footnote_marker`), plus the notes that an unconsumed note cites.
    pub(super) same_file_referenced: BTreeSet<NodeId>,
    /// Number of note definitions still open at EOF that were left in place instead of indexed.
    pub(super) unclosed_eof_defs: usize,
}

impl FootnoteIndex {
    /// The heap bytes of the index besides its shared notes.
    fn heap_bytes(&self) -> usize {
        let labels = self.citations.values().map(Citing::heap_bytes);
        map_bytes::<(NodeId, Citing)>(self.citations.len())
            + labels.sum::<usize>()
            + self.places.capacity() * size_of::<(NodeId, Place)>()
            + map_bytes::<NodeId>(self.same_file_referenced.len())
    }
}

/// A spine document built ahead of its turn to resolve a cross-file note reference.
pub(crate) struct ScannedDoc {
    pub(super) built: Built,
    pub(super) index: FootnoteIndex,
}

impl ScannedDoc {
    /// Builds `xhtml` and indexes its notes, charging `budget` with the document and its
    /// `<style>` rules and reporting in `warnings` what those lost. A document that is built or
    /// read again after this takes a spare budget and log, so it counts once.
    pub(super) fn build(
        xhtml: &str,
        path: &str,
        css: &mut BookCss<'_>,
        budget: &mut ImportContentBudget,
        warnings: &mut ImportWarningLog,
    ) -> Result<Self, ImportError> {
        let built = super::dom::build(xhtml, path, budget)?;
        let file_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let local_css = super::head::read_local_css(&built.dom, path, css.rules, budget, warnings)?;
        let sheets = Sheets {
            manifest: css.rules,
            local: local_css.as_ref(),
        };
        let fonts = FontWalk::new(sheets, css.cache);
        let index = index_footnotes(&built.dom, path, file_dir, fonts, budget)?;
        if budget.take_complex_css_warning() {
            let path = short_path(path).into_owned();
            warnings
                .push_structured_summary(StructuredWarning::epub_complex_css_budget_reached(path));
        }
        Ok(Self { built, index })
    }

    /// The heap bytes that go when the document does. Its notes stay with the cache.
    fn heap_bytes(&self) -> usize {
        self.built.dom.heap_bytes() + self.index.heap_bytes()
    }
}

/// The places in `FootnoteDef::backlinks` of the links that lead back to a reference.
pub(super) type Answered = BTreeSet<u32>;

/// The notes of one file as the references of the other files know them.
struct NoteFile {
    notes: Rc<NoteDefs>,
    /// The notes that only a reference in another file proves, once one did.
    proven: BTreeSet<NodeId>,
    /// The notes a reference in another file took.
    consumed: BTreeSet<NodeId>,
    answered: BTreeMap<NodeId, Answered>,
    /// The notes that left the flow of the file, once the spine has passed it.
    moved: Option<BTreeSet<NodeId>>,
}

impl NoteFile {
    fn new(notes: Rc<NoteDefs>) -> Self {
        Self {
            notes,
            proven: BTreeSet::new(),
            consumed: BTreeSet::new(),
            answered: BTreeMap::new(),
            moved: None,
        }
    }

    /// Whether a reference in another file can take `note` now. The text of a file the spine has
    /// passed is printed, so what no reference had moved out of it by then stays text, unless its
    /// own markup says it is a note.
    fn is_open(&self, note: NodeId, def: &FootnoteDef) -> bool {
        match &self.moved {
            None => !def.is_unproven() || self.proven.contains(&note),
            Some(moved) => !def.is_inferred() || moved.contains(&note),
        }
    }
}

/// What the fragment of a link names in another file.
pub(super) enum NamedNote {
    /// A note a reference can take.
    Note(NodeId),
    /// A note that stays in the text for its picture.
    Pictured(NodeId),
}

/// A copy of a note for one reference.
pub(super) struct TakenNote {
    /// No reference had taken the note, and it moves out of a file the spine has yet to reach.
    pub(super) is_first: bool,
    pub(super) is_inferred: bool,
    pub(super) text: CleanNote,
    pub(super) has_marker_link: bool,
}

/// Spine-wide cross-file footnote/endnote resolution cache.
/// Builds a note file before lowering the first document that cites it, and keeps the built
/// document (up to `MAX_CACHED_NOTE_DOM_BYTES` in total, with the notes of every file read) for
/// when the spine reaches that file. A document built early is charged to `ZipBudget` and the
/// content budget then; when the cache cannot keep it, a later build of the same document uses
/// spare budgets, so every document is charged once whatever the cache kept.
#[derive(Default)]
pub(crate) struct CrossFileFootnotes {
    /// The notes of each file, by normalized archive path. A later reference may cite any of
    /// them, so they stay; the content budget that their text and ids were charged to bounds them.
    files: BTreeMap<String, NoteFile>,
    note_bytes: usize,
    /// Normalized archive paths already scanned (even if empty or missing).
    pub(super) scanned_paths: BTreeSet<String>,
    cached_docs: BTreeMap<String, (usize, ScannedDoc)>,
    cached_bytes: usize,
    /// Normalized archive paths built and charged before their spine turn, until that turn.
    charged_early: BTreeSet<String>,
    /// The notes with a picture that a reference named, by file.
    pictured: BTreeSet<(String, NodeId)>,
}

impl CrossFileFootnotes {
    pub(crate) fn take_cached_file(&mut self, path: &str) -> Option<ScannedDoc> {
        let (bytes, doc) = self.cached_docs.remove(path)?;
        self.cached_bytes = self.cached_bytes.saturating_sub(bytes);
        self.charged_early.remove(path);
        Some(doc)
    }

    /// Whether `path` was built and charged before its spine turn, and the cache did not keep
    /// it. Ends that state: a later spine turn of the same path is charged as usual.
    pub(crate) fn take_charged_early(&mut self, path: &str) -> bool {
        self.charged_early.remove(path)
    }

    /// Takes the notes of a document built before its spine turn, and keeps the document for that
    /// turn when it fits beside what is held already. Returns whether it did.
    pub(super) fn store(&mut self, path: String, doc: ScannedDoc) -> bool {
        self.scanned_paths.insert(path.clone());
        self.charged_early.insert(path.clone());
        self.hold_notes(&path, &doc.index.notes);
        let bytes = doc.heap_bytes();
        let held = self.note_bytes.saturating_add(self.cached_bytes);
        if self.cached_docs.contains_key(&path)
            || held.saturating_add(bytes) > MAX_CACHED_NOTE_DOM_BYTES
        {
            return false;
        }
        self.cached_bytes += bytes;
        self.cached_docs.insert(path, (bytes, doc));
        true
    }

    /// Shares the notes of `path` with the document they came from.
    fn hold_notes(&mut self, path: &str, notes: &Rc<NoteDefs>) {
        if !notes.names.is_empty() && !self.files.contains_key(path) {
            // `NoteFile` keeps each note in at most three small sets.
            let records = 3 * map_bytes::<NodeId>(notes.defs.len());
            self.note_bytes = self.note_bytes.saturating_add(notes.heap_bytes() + records);
            self.files
                .insert(path.to_string(), NoteFile::new(Rc::clone(notes)));
        }
    }

    /// Records that the spine has passed `path`, whose notes are `notes`, and that `moved` left
    /// its flow. Everything else in it is printed text now.
    pub(super) fn finish_file(
        &mut self,
        path: &str,
        notes: &Rc<NoteDefs>,
        moved: BTreeSet<NodeId>,
    ) {
        self.scanned_paths.insert(path.to_string());
        self.hold_notes(path, notes);
        if let Some(file) = self.files.get_mut(path) {
            file.moved.get_or_insert_default().extend(moved);
        }
    }

    /// Reads `reference` to the block of file `path` that `fragment` names: which links of that
    /// block lead back to it, and whether it proves the block a note.
    pub(super) fn cite(&mut self, path: &str, fragment: &str, reference: &Reference<'_>) {
        let Some(file) = self.files.get_mut(path) else {
            return;
        };
        let Some(note) = file.notes.find(fragment) else {
            return;
        };
        let Some(def) = file.notes.get(note) else {
            return;
        };
        if !def.backlinks.is_empty() {
            let answered = file.answered.entry(note).or_default();
            for (index, link) in (0u32..).zip(&def.backlinks) {
                if !answered.contains(&index) && link.leads_to(reference) {
                    answered.insert(index);
                }
            }
        }
        if let Evidence::Unproven { head } = &def.evidence
            && !file.proven.contains(&note)
            && (def.backlinks.iter().any(|link| link.proves(reference))
                || head
                    .as_deref()
                    .is_some_and(|head| answers_heading(reference, head)))
        {
            file.proven.insert(note);
        }
    }

    /// The note of file `path` that `fragment` names.
    pub(super) fn named_note(&self, path: &str, fragment: &str) -> Option<NamedNote> {
        let file = self.files.get(path)?;
        let note = file.notes.find(fragment)?;
        if file.notes.is_pictured(note) {
            return Some(NamedNote::Pictured(note));
        }
        let def = file.notes.get(note)?;
        file.is_open(note, def).then_some(NamedNote::Note(note))
    }

    pub(super) fn def(&self, path: &str, note: NodeId) -> Option<&FootnoteDef> {
        self.files.get(path)?.notes.get(note)
    }

    /// A copy of `note` of file `path` for a reference in another file. `budget` pays for every
    /// copy but the one that moves the note.
    pub(super) fn take(
        &mut self,
        path: &str,
        note: NodeId,
        budget: &mut ImportContentBudget,
    ) -> Result<Option<TakenNote>, ImportError> {
        let Some(file) = self.files.get_mut(path) else {
            return Ok(None);
        };
        let Some(def) = file.notes.get(note) else {
            return Ok(None);
        };
        // A note in a file already in the book is copied, not moved, so it is charged in full.
        let is_first = file.consumed.insert(note) && file.moved.is_none();
        let none = Answered::new();
        let answered = file.answered.get(&note).unwrap_or(&none);
        def.take(is_first, answered, budget).map(Some)
    }

    /// The notes of `path` that references in other files took, and which of its links back they
    /// answered.
    pub(super) fn state_of(&self, path: &str) -> (BTreeSet<NodeId>, BTreeMap<NodeId, Answered>) {
        self.files.get(path).map_or_else(Default::default, |file| {
            (file.consumed.clone(), file.answered.clone())
        })
    }

    /// Records a reference to a note with a picture. Returns whether it is the first one.
    pub(super) fn cite_pictured(&mut self, path: &str, note: NodeId) -> bool {
        self.pictured.insert((path.to_string(), note))
    }
}

impl FootnoteDef {
    /// The text of the note for one reference, charged to `budget` before it is copied unless this
    /// reference moves it.
    pub(super) fn take(
        &self,
        is_first: bool,
        answered: &Answered,
        budget: &mut ImportContentBudget,
    ) -> Result<TakenNote, ImportError> {
        if is_first {
            budget.add_inlines(1)?;
        } else {
            budget.add_inlines(1 + self.size.inlines)?;
            budget.add_words(self.size.words)?;
            budget.add_text_bytes(self.size.bytes)?;
        }
        let (text, has_marker_link) = self.text(answered);
        Ok(TakenNote {
            is_first,
            is_inferred: self.is_inferred(),
            text,
            has_marker_link,
        })
    }
}

/// Joins the parts of a note, leaving out the links that lead back to a reference.
///
/// The number of the second reference (`↩ ↩2`) can lead to a file that is read later. So one
/// verified link vouches for the return signs beside it, but never for a word: `the point of no
/// <a href="#glossary">return</a>` keeps its last one.
fn compose(parts: Vec<Part>, is_answered: impl Fn(u32) -> bool) -> CleanNote {
    let is_verified = |link: PartLink| match link {
        PartLink::Gone { .. } => true,
        PartLink::Backlink { index, .. } => is_answered(index),
    };
    let has_verified = parts.iter().filter_map(|p| p.link).any(is_verified);
    let mut note = JoinedNote::default();
    for part in parts {
        match part.link {
            Some(PartLink::Backlink { is_sign: true, .. }) if has_verified => note.cut(false),
            Some(link) if is_verified(link) => {
                note.cut(matches!(link, PartLink::Gone { took_marker: true }));
            }
            _ => note.push(part.inlines),
        }
    }
    note.finish()
}

/// The text of a note while its links back go out. It never starts with whitespace, so it is
/// blank only when it is empty.
#[derive(Default)]
struct JoinedNote {
    inlines: Vec<Inline>,
    /// A link went out since the last text, and whether the marker of the note went with it.
    cut: Option<bool>,
    lost_marker: bool,
}

impl JoinedNote {
    fn cut(&mut self, took_marker: bool) {
        self.cut = Some(self.cut.unwrap_or(false) || took_marker);
    }

    fn push(&mut self, mut next: Vec<Inline>) {
        if next.is_empty() {
            return;
        }
        if let Some(took_marker) = self.cut.take() {
            self.close_gap(&mut next);
            self.lost_marker |= took_marker && self.inlines.is_empty();
            if matches!(next.first(), Some(Inline::Text(s)) if s.is_empty()) {
                next.remove(0);
            }
        }
        if self.inlines.is_empty() {
            trim_note_start(&mut next);
        } else if matches!(next.first(), Some(Inline::LineBreak)) {
            // A line that a link stood on alone goes with it.
            self.trim_end();
            if matches!(self.inlines.last(), Some(Inline::LineBreak)) {
                let breaks = next
                    .iter()
                    .take_while(|i| matches!(i, Inline::LineBreak))
                    .count();
                next.drain(..breaks);
            }
        }
        let mut next = next.into_iter();
        match (self.inlines.last_mut(), next.next()) {
            (Some(Inline::Text(last)), Some(Inline::Text(text))) => {
                let doubles_space = last.ends_with(' ') && text.starts_with(' ');
                last.push_str(if doubles_space {
                    text.trim_start()
                } else {
                    &text
                });
            }
            (Some(Inline::LineBreak), Some(Inline::Text(text))) => self
                .inlines
                .push(Inline::Text(text.trim_start_matches(' ').to_string())),
            (_, first) => self.inlines.extend(first),
        }
        self.inlines.extend(next);
    }

    /// Takes away what only framed the link that went out before `next`: the brackets right around
    /// it, and the space before the punctuation that now ends the text.
    fn close_gap(&mut self, next: &mut [Inline]) {
        let (Some(after), Some(before)) = (
            next.first_mut().and_then(first_leaf),
            self.inlines.last_mut().and_then(last_leaf),
        ) else {
            return;
        };
        let start = after.len() - after.trim_start().len();
        let bracket = match after[start..].chars().next() {
            Some(']') => Some('['),
            Some(')') => Some('('),
            _ => None,
        };
        let open = bracket.and_then(|bracket| before.trim_end().strip_suffix(bracket));
        if let Some(len) = open.map(str::len) {
            before.truncate(len);
            after.drain(..=start);
        }
        if after.starts_with(['.', ',', ';', ':', '!', '?']) {
            before.truncate(before.trim_end_matches(' ').len());
        }
        if self.inlines.len() == 1 && !has_non_ws_inline(&self.inlines) {
            self.inlines.clear();
        }
    }

    /// Drops the whitespace at the end of the line.
    fn trim_end(&mut self) {
        while matches!(self.inlines.last(), Some(Inline::Text(s)) if s.trim().is_empty()) {
            self.inlines.pop();
        }
        if let Some(Inline::Text(last)) = self.inlines.last_mut() {
            last.truncate(last.trim_end().len());
        }
    }

    fn finish(self) -> CleanNote {
        let mut inlines = self.inlines;
        while inlines.last().is_some_and(is_blank_or_break) {
            inlines.pop();
        }
        if self.lost_marker {
            strip_leading_post_backlink_separator(&mut inlines);
        }
        CleanNote {
            inlines: normalize_inlines(inlines),
            lost_marker: self.lost_marker,
        }
    }
}

/// The text that `inline` starts with.
fn first_leaf(inline: &mut Inline) -> Option<&mut String> {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => Some(s),
        Inline::Emphasis(children) | Inline::Strong(children) => {
            children.first_mut().and_then(first_leaf)
        }
        Inline::Footnote(_) | Inline::Ruby { .. } | Inline::LineBreak => None,
    }
}

/// The text that `inline` ends with.
fn last_leaf(inline: &mut Inline) -> Option<&mut String> {
    match inline {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => Some(s),
        Inline::Emphasis(children) | Inline::Strong(children) => {
            children.last_mut().and_then(last_leaf)
        }
        Inline::Footnote(_) | Inline::Ruby { .. } | Inline::LineBreak => None,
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

/// A note reference longer than this is not a marker, so its text is not compared with the note.
pub(super) const MAX_NOTEREF_LABEL_BYTES: usize = 64;

/// The first `MAX_NOTEREF_LABEL_BYTES` bytes of a reference's visible text, with whitespace runs
/// collapsed, and whether any of it sits in a `<sup>`.
fn anchor_marker_text(dom: &Dom, n: NodeId) -> (String, bool) {
    fn walk(dom: &Dom, n: NodeId, text: &mut String, sup: &mut bool) {
        for child in dom.children(n) {
            if dom.is_text(child) {
                if text.len() < MAX_NOTEREF_LABEL_BYTES {
                    push_marker_text(text, dom.text(child));
                }
                continue;
            }
            if dom.self_closed(child) || dom.pruned(child) {
                continue;
            }
            if dom.tag(child) == Tag::Sup {
                *sup = true;
            }
            walk(dom, child, text, sup);
        }
    }
    let mut text = String::new();
    let mut sup = false;
    walk(dom, n, &mut text, &mut sup);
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
    defs: BTreeMap<NodeId, FootnoteDef>,
    /// The notes that explicit references in the text name.
    noterefs: BTreeSet<NodeId>,
    /// The plain links whose text reads as a marker, each with the note it names and its text.
    plain_refs: Vec<(NodeId, String)>,
    /// The same-file references inside each note.
    note_refs_order: Vec<NoteRefs>,
    unclosed_eof_defs: usize,
}

/// A same-file reference inside a note: the note it names and, for a plain link, its text.
type NoteRef = (NodeId, Option<String>);

struct NoteRefs {
    /// The note the references are in. `None` for one that always reads in place.
    note: Option<NodeId>,
    refs: Vec<NoteRef>,
}

#[derive(Clone, Copy, Default)]
struct BodyScope {
    font: FontScope,
    in_sup: bool,
    in_anchor: bool,
}

#[derive(Clone, Copy, Default)]
struct DefScope {
    font: FontScope,
    in_anchor: bool,
}

#[derive(Default)]
struct DefText {
    /// The text since the last link back.
    buf: Vec<Inline>,
    /// What came before it.
    parts: Vec<Part>,
    refs: Vec<NoteRef>,
    lead: Option<Back>,
    /// The note holds text other than whitespace, as `str::trim` and the cleanup of the finished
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

    /// Ends the text before a link back, or the last text of the note.
    fn end_part(&mut self) {
        if !self.buf.is_empty() {
            self.parts.push(Part {
                inlines: std::mem::take(&mut self.buf),
                link: None,
            });
        }
    }

    /// Leaves out a link that leads back to a reference.
    fn drop_backlink(&mut self, took_marker: bool) {
        self.end_part();
        self.parts.push(Part {
            inlines: Vec::new(),
            link: Some(PartLink::Gone { took_marker }),
        });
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
        defs: BTreeMap::new(),
        noterefs: BTreeSet::new(),
        plain_refs: Vec::new(),
        note_refs_order: Vec::new(),
        unclosed_eof_defs: 0,
    };
    ix.walk_body(ROOT, BodyScope::default())?;
    let Indexer {
        links,
        defs,
        noterefs,
        plain_refs,
        note_refs_order,
        unclosed_eof_defs,
        ..
    } = ix;
    let notes = NoteDefs {
        names: links.names,
        defs,
        pictured: links.pictured,
    };
    let answers = |note: NodeId, label: Option<&str>| {
        notes.is_proven_here(note) && label.is_none_or(|label| notes.defs[&note].answers(label))
    };
    let mut referenced: BTreeSet<NodeId> = noterefs
        .into_iter()
        .filter(|&note| answers(note, None))
        .collect();
    for (note, label) in plain_refs {
        if answers(note, Some(&label)) {
            referenced.insert(note);
        }
    }
    // A note that no reference consumes renders in place, so the notes it cites are consumed
    // by it. Roots (notes no other unconsumed note cites) go first, so a chain `[C, B->C, A->B]`
    // consumes only `B` (rendered inside `A`) and keeps `C` in place.
    if !note_refs_order.is_empty() {
        let in_place = |src: &NoteRefs, referenced: &BTreeSet<NodeId>| {
            src.note.is_none_or(|note| !referenced.contains(&note))
        };
        let cited = |src: &NoteRefs| -> Vec<NodeId> {
            let refs = src.refs.iter();
            refs.filter(|(target, label)| {
                src.note != Some(*target) && answers(*target, label.as_deref())
            })
            .map(|(target, _)| *target)
            .collect()
        };
        let mut targeted_by_unskipped: BTreeSet<NodeId> = BTreeSet::new();
        for src in &note_refs_order {
            if in_place(src, &referenced) {
                targeted_by_unskipped.extend(cited(src));
            }
        }
        for src in &note_refs_order {
            let is_root = src
                .note
                .is_none_or(|note| !targeted_by_unskipped.contains(&note));
            if in_place(src, &referenced) && is_root {
                referenced.extend(cited(src));
            }
        }
        for src in &note_refs_order {
            if in_place(src, &referenced) {
                referenced.extend(cited(src));
            }
        }
    }
    Ok(FootnoteIndex {
        notes: Rc::new(notes),
        citations: links.citations,
        places: links.places,
        same_file_referenced: referenced,
        unclosed_eof_defs,
    })
}

impl Indexer<'_, '_> {
    /// The note of this document that link `n` names.
    fn cited_note(&mut self, n: NodeId) -> Result<Option<NodeId>, ImportError> {
        let Some(href) = self.dom.attr(n, "href").filter(|href| href.contains('#')) else {
            return Ok(None);
        };
        let target = link_target(href, self.source_path, self.file_dir, self.content_budget)?;
        let Some(LinkTarget::Here(fragment)) = target else {
            return Ok(None);
        };
        let names = &self.links.names;
        Ok(find_by_fragment(fragment, |id| names.get(id).copied()))
    }

    fn walk_body(&mut self, n: NodeId, scope: BodyScope) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if !dom.is_element(c) {
                continue;
            }
            let tag = dom.tag(c);
            if tag == Tag::Head || dom.pruned(c) {
                continue;
            }
            if dom.self_closed(c) {
                if dom.marked(c, mark::NOTEREF)
                    && let Some(note) = self.cited_note(c)?
                {
                    self.noterefs.insert(note);
                }
                continue;
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let mut inner = BodyScope { font, ..scope };
            if let Some(block) = self.links.blocks.remove(&c) {
                let is_proven = !matches!(block.evidence, Evidence::Unproven { .. });
                self.index_def(c, block, font.around_note())?;
                if is_proven {
                    self.fonts.leave(entered);
                    continue;
                }
            }
            if tag == Tag::A
                && !scope.in_anchor
                && let Some(note) = self.cited_note(c)?
            {
                if dom.marked(c, mark::NOTEREF) {
                    self.noterefs.insert(note);
                } else {
                    inner.in_anchor = true;
                    let (text, has_sup) = anchor_marker_text(dom, c);
                    if looks_like_plain_footnote_marker(&text, scope.in_sup || has_sup) {
                        self.plain_refs.push((note, text));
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
    ) -> Result<(), ImportError> {
        let NoteBlock {
            marker,
            evidence,
            backlinks,
        } = block;
        let mut def = DefText::default();
        let scope = DefScope {
            font,
            in_anchor: false,
        };
        self.walk_def(n, scope, &mut def)?;
        def.end_part();
        let DefText {
            parts, refs, lead, ..
        } = def;
        let is_unproven = matches!(evidence, Evidence::Unproven { .. });
        let is_unclosed = self.dom.open_at_eof(n);
        if is_unclosed {
            self.unclosed_eof_defs = self.unclosed_eof_defs.saturating_add(1);
        }
        let waits = |p: &Part| matches!(p.link, Some(PartLink::Backlink { .. }));
        let mut size = NoteSize::default();
        // A note without a word of its own besides its links back is not one.
        let (text, is_empty) = if parts.iter().any(waits) {
            parts.iter().for_each(|p| size.add(&p.inlines));
            let least = compose(parts.clone(), |_| true);
            (NoteText::Parts(parts), least.inlines.is_empty())
        } else {
            let clean = compose(parts, |_| false);
            size.add(&clean.inlines);
            let is_empty = clean.inlines.is_empty();
            (NoteText::Whole(clean), is_empty)
        };
        let is_note = !is_empty && !is_unclosed;
        if !refs.is_empty() && !is_unproven {
            self.note_refs_order.push(NoteRefs {
                note: is_note.then_some(n),
                refs,
            });
        }
        if !is_note {
            return Ok(());
        }
        self.defs.insert(
            n,
            FootnoteDef {
                marker,
                evidence,
                backlinks,
                lead: match lead {
                    None => Lead::None,
                    Some(Back { backlink: None, .. }) => Lead::Verified,
                    Some(Back {
                        backlink: Some(index),
                        ..
                    }) => Lead::Backlink(index),
                },
                text,
                size,
            },
        );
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
            if dom.pruned(c) {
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
                        if let Some(note) = self.cited_note(c)? {
                            def.refs.push((note, None));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if dom.marked(c, mark::BACKLINK) {
                let (text, _) = anchor_marker_text(dom, c);
                def.drop_backlink(!is_return_text(&text));
                continue;
            }
            let back = self.links.backs.get(&c).copied();
            match back {
                Some(back) if back.is_marker => def.lead = Some(back),
                Some(Back { backlink: None, .. }) => {
                    def.drop_backlink(false);
                    continue;
                }
                _ => {}
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let mut inner = DefScope { font, ..scope };
            if let Some(Back {
                is_marker: false,
                is_sign,
                backlink: Some(index),
            }) = back
            {
                def.end_part();
                self.walk_def(c, inner, def)?;
                def.parts.push(Part {
                    inlines: std::mem::take(&mut def.buf),
                    link: Some(PartLink::Backlink { index, is_sign }),
                });
                self.fonts.leave(entered);
                continue;
            }
            let mut plain_ref: Option<NoteRef> = None;
            if tag == Tag::A
                && !scope.in_anchor
                && let Some(note) = self.cited_note(c)?
            {
                if dom.marked(c, mark::NOTEREF) {
                    def.refs.push((note, None));
                } else {
                    inner.in_anchor = true;
                    let (text, has_sup) = anchor_marker_text(dom, c);
                    if looks_like_plain_footnote_marker(&text, scope.font.style.sup || has_sup) {
                        plain_ref = Some((note, Some(text)));
                    }
                }
            }
            if is_ruby_root(dom, c) {
                let budget = &mut *self.content_budget;
                def.append(|buf| {
                    RubyText::collect(dom, c, budget)?.finish_into(buf, font.style, budget)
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

/// A line break, or whitespace in any styling.
fn is_blank_or_break(inline: &Inline) -> bool {
    !has_non_ws_inline(std::slice::from_ref(inline))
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

/// Removes a marker at the start of a note when it repeats the label of the note reference.
///
/// Only a token equal to the label is removed, in one of the forms `1`, `1.`, `1:`, `1)`,
/// `[1]`, or `(1)`. A different number, or a longer one such as the year in `1984 was`, is
/// note content and stays. A note that holds nothing but the marker also stays. The same goes for
/// a marker inside the emphasis that opens the note, as in `<em>1. Text</em>`.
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
    if cut_leading_marker(note, core, has_leading_backlink_anchor) {
        trim_note_start(note);
        *note = normalize_inlines(std::mem::take(note));
    }
}

/// Cuts the marker `core` that opens `note`. Returns whether there was one.
fn cut_leading_marker(
    note: &mut Vec<Inline>,
    core: &str,
    has_leading_backlink_anchor: bool,
) -> bool {
    match leading_marker(note, core, has_leading_backlink_anchor) {
        Some(MarkerCut::Prefix(len)) => {
            if let Some(Inline::Text(text)) = note.first_mut() {
                text.drain(..len);
            }
            true
        }
        Some(MarkerCut::Whole) => {
            note.remove(0);
            true
        }
        Some(MarkerCut::Inside) => match note.first_mut() {
            Some(Inline::Emphasis(children) | Inline::Strong(children)) => {
                cut_leading_marker(children, core, has_leading_backlink_anchor)
            }
            _ => false,
        },
        None => false,
    }
}

/// Drops the whitespace and line breaks that `inlines` start with, whatever their styling.
fn trim_note_start(inlines: &mut Vec<Inline>) {
    let blank = inlines.iter().take_while(|i| is_blank_or_break(i)).count();
    inlines.drain(..blank);
    if let Some(first) = inlines.first_mut().and_then(first_leaf) {
        first.drain(..first.len() - first.trim_start().len());
    }
}

/// The part of the first inline that is the marker.
enum MarkerCut {
    /// The first bytes of a leading text run.
    Prefix(usize),
    /// The whole first inline.
    Whole,
    /// The start of the text inside the first inline, by the same rules.
    Inside,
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
            if m.len < plain.len() {
                return (!is_raised).then_some(MarkerCut::Inside);
            }
            // A raised number before a slash is the numerator of a fraction, and a number before
            // raised letters is an ordinal.
            let continues = match next {
                Some(Inline::Text(t)) => t.starts_with(['/', '\u{2044}']),
                Some(Inline::Superscript(_)) => !is_raised && !m.decorated && !m.spaced,
                _ => false,
            };
            ((is_raised || !is_bare_word(&m)) && !continues && rest.iter().any(has_text))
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

#[cfg(test)]
mod tests {
    use super::super::align::ComplexCssRuleCache;
    use super::*;
    use crate::css::CssRules;

    fn scan(path: &str, body: &str) -> ScannedDoc {
        let xhtml = format!(
            r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><head/><body>{body}</body></html>"#
        );
        let mut css = BookCss {
            rules: &CssRules::default(),
            cache: &mut ComplexCssRuleCache::default(),
        };
        let budget = &mut ImportContentBudget::new();
        ScannedDoc::build(&xhtml, path, &mut css, budget, &mut ImportWarningLog::new())
            .expect("a note file")
    }

    /// Whatever part of a note file grows, the bytes the cache counts for it grow with it: its
    /// text, its ids, its links back, the start of a block under a "Notes" heading, its references,
    /// and the places of its ids.
    #[test]
    fn every_buffer_of_a_note_file_counts() {
        const GROWTH: usize = 50_000;
        let grown = |unit: &str| unit.repeat(GROWTH / unit.len() + 200);
        let base = r##"<p class="footnote" id="n">1. Note.</p>"##;
        let bytes = |body: &str| {
            let doc = scan("b.xhtml", body);
            (doc.index.notes.heap_bytes(), doc.index.heap_bytes())
        };
        let (base_notes, base_index) = bytes(base);
        let long = "f".repeat(2_000);
        let links_back = format!(
            r##"<aside epub:type="footnote" id="n">Note.{}</aside>"##,
            format!(r##"<a href="{long}.xhtml#{long}">↩</a>"##).repeat(20)
        );
        for (what, body) in [
            (
                "text",
                format!(
                    r##"<aside epub:type="footnote" id="n">{}</aside>"##,
                    grown("word ")
                ),
            ),
            (
                "styled text",
                format!(
                    r##"<aside epub:type="footnote" id="n">{}</aside>"##,
                    grown("<i>word</i>")
                ),
            ),
            (
                "an id",
                format!(
                    r##"<aside epub:type="footnote" id="{}">Note.</aside>"##,
                    grown("n")
                ),
            ),
            ("links back", links_back),
            (
                "blocks a reference may prove",
                format!(
                    "<h2>Notes</h2>{}",
                    (0..1_000)
                        .map(|i| format!(r##"<p id="n{i}">{i}. {}</p>"##, "word ".repeat(12)))
                        .collect::<String>()
                ),
            ),
        ] {
            let (notes, _) = bytes(&body);
            assert!(
                notes > base_notes + GROWTH,
                "{what}: {notes} against {base_notes}"
            );
        }
        for (what, unit) in [
            (
                "references",
                r##"<p>Text<sup><a href="a.xhtml#n">1</a></sup></p>"##,
            ),
            ("places", r##"<p id="p">Text</p>"##),
        ] {
            let (_, index) = bytes(&(base.to_string() + &grown(unit)));
            assert!(
                index > base_index + GROWTH / unit.len() * size_of::<NodeId>(),
                "{what}: {index} against {base_index}"
            );
        }
    }

    /// The cache shares the notes of a document instead of copying them, and never holds more than
    /// its limit: a document that does not fit goes, while its notes still answer references.
    #[test]
    fn the_cache_shares_notes_and_stays_within_its_limit() {
        const FILES: usize = 14;
        let mut cross = CrossFileFootnotes::default();
        let filler = "w".repeat(MAX_CACHED_NOTE_DOM_BYTES / 10);
        let mut kept = 0;
        for i in 0..FILES {
            let path = format!("n{i}.xhtml");
            let doc = scan(
                &path,
                &format!(
                    r##"<p>{filler}</p><aside epub:type="footnote" id="n">Note {i}.</aside>"##
                ),
            );
            let notes = Rc::clone(&doc.index.notes);
            let is_kept = cross.store(path.clone(), doc);
            kept += usize::from(is_kept);
            assert!(Rc::ptr_eq(&notes, &cross.files[&path].notes), "one copy");
            assert_eq!(Rc::strong_count(&notes), 2 + usize::from(is_kept));
            assert!(cross.cached_bytes + cross.note_bytes <= MAX_CACHED_NOTE_DOM_BYTES);
            assert!(matches!(
                cross.named_note(&path, "n"),
                Some(NamedNote::Note(_))
            ));
        }
        assert!((2..FILES).contains(&kept), "{kept} documents fit");
        let note_bytes = cross.note_bytes;
        for i in 0..FILES {
            let path = format!("n{i}.xhtml");
            assert_eq!(cross.take_cached_file(&path).is_some(), i < kept);
            assert!(cross.named_note(&path, "n").is_some());
        }
        assert_eq!((cross.cached_bytes, cross.note_bytes), (0, note_bytes));
    }
}
