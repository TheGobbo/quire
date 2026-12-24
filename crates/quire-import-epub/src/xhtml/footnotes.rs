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

use quire_core::diagnostics::WarningDetail;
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
use super::figures::ImageSource;
use super::note_links::{
    self, Back, Citing, DocBase, Evidence, LinkTarget, MAX_BACKLINKS, NoteLinks, NoteProof, Place,
    Reference, find_by_fragment, is_return_text, link_target, reference_marker,
};
use super::push_styled_text;
use super::ruby::{RubyText, is_ruby_root};
use super::tags::{Tag, mark};

mod rich;

pub(super) use rich::may_cite_note;
use rich::{Cite, FarLink, NoteCites, RichNote, RichState};

/// The text of a note and what is known about it.
pub(super) struct FootnoteDef {
    proof: NoteProof,
    lead: Lead,
    text: NoteText,
    /// The size of the whole text, charged for every copy before it is made.
    size: NoteSize,
    /// The rich notes that its text cites.
    cites: NoteCites,
}

/// The marker link that opens a note, as in `<a href="#ref1">1</a> Text`.
#[derive(Clone, Copy)]
enum Lead {
    None,
    /// It leads to a reference in the file of the note.
    Verified,
    /// It is this one of `NoteProof::backlinks`.
    Backlink(u32),
}

enum NoteText {
    Whole(CleanNote),
    /// It holds links into other files that go out only when they lead back to a reference.
    Parts(Vec<Part>),
}

/// A stretch of a note, or a link in it that may still go out. Whatever links went out already,
/// a note has at most one part for each inline in it and each of its `backlinks`.
#[derive(Clone)]
struct Part {
    /// A link back went out right before it, and whether the marker of the note went with it, as
    /// in `<a role="doc-backlink">1</a> Text`.
    cut: Option<bool>,
    inlines: Vec<Inline>,
    /// The part is this one of `NoteProof::backlinks`, and goes out once that leads to a
    /// reference.
    backlink: Option<u32>,
    /// It is text, with a character that no link going out beside it can take along.
    is_solid: bool,
}

#[derive(Clone, Copy, Default)]
struct NoteSize {
    /// Its inlines, and the parts they are in.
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
    /// Whether the note has no note markup of its own.
    pub(super) fn is_inferred(&self) -> bool {
        !matches!(self.proof.evidence, Evidence::Markup)
    }

    /// The text without the links that lead back to a reference, and whether a marker link that
    /// does so opens it.
    pub(super) fn text(&self, answered: Answered) -> (CleanNote, bool) {
        let clean = match &self.text {
            NoteText::Whole(clean) => clean.clone(),
            NoteText::Parts(parts) => compose(parts.clone(), answered),
        };
        let has_marker_link = match self.lead {
            Lead::None => false,
            Lead::Verified => true,
            Lead::Backlink(index) => answered.contains(index),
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
        text + self.proof.heap_bytes() + self.cites.heap_bytes()
    }
}

/// The most bytes a B-tree of `len` entries takes: a node has room for 11 entries, and every node
/// but the root holds at least 5.
fn tree_bytes<T>(len: usize) -> usize {
    const LINKS: usize = 4 * size_of::<usize>();
    match len {
        0 => 0,
        _ => (len / 5 + 1) * (11 * size_of::<T>() + LINKS),
    }
}

/// The bytes of a table of strings by their text.
fn names_bytes<T>(table: &BTreeMap<String, T>) -> usize {
    let names = table.keys().map(String::capacity);
    tree_bytes::<(String, T)>(table.len()) + names.sum::<usize>()
}

/// The bytes a hash map with room for `capacity` entries takes: a byte of its own for each bucket,
/// an eighth of which stay empty.
fn hash_bytes<T>(capacity: usize) -> usize {
    capacity.div_ceil(7) * 8 * (size_of::<T>() + 1)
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
    /// The block each id names. The one table that says so, for the index and for lowering. An id
    /// stays also when its block is no note, as one without a word to move is none, and when `defs`
    /// let go of it. So the id is never read as the escaped form of another one (`find`).
    names: BTreeMap<String, NodeId>,
    defs: BTreeMap<NodeId, FootnoteDef>,
    /// The notes that read in place for what they hold (`NoteLinks::rich`). A reference to one
    /// stays text.
    rich: BTreeMap<NodeId, RichNote>,
    /// Where the ids around the `NoteCites::far` links stand, for the links back to those.
    far_places: BTreeMap<String, Place>,
}

impl NoteDefs {
    /// The block that `fragment` names, which is a note when `get` or `proof` knows it.
    pub(super) fn find(&self, fragment: &str) -> Option<NodeId> {
        find_by_fragment(fragment, |id| self.names.get(id).copied())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
            && self.defs.is_empty()
            && self.rich.is_empty()
            && self.far_places.is_empty()
    }

    pub(super) fn get(&self, note: NodeId) -> Option<&FootnoteDef> {
        self.defs.get(&note)
    }

    pub(super) fn is_rich(&self, note: NodeId) -> bool {
        self.rich.contains_key(&note)
    }

    pub(super) fn proof(&self, note: NodeId) -> Option<&NoteProof> {
        let def = self.defs.get(&note).map(|def| &def.proof);
        def.or_else(|| self.rich.get(&note).map(|rich| &rich.proof))
    }

    /// Whether `note` is one for the references in its own file with the marker `label`. An
    /// explicit `noteref` has none to compare.
    fn answers_here(&self, note: NodeId, label: Option<&str>) -> bool {
        self.proof(note).is_some_and(|proof| {
            !proof.is_missing() && label.is_none_or(|label| proof.answers(label))
        })
    }

    /// Whether `note` is one for the references in its own file.
    pub(super) fn is_proven_here(&self, note: NodeId) -> bool {
        self.proof(note).is_some_and(|proof| !proof.is_missing())
    }

    /// The bytes of the tables and of all they hold.
    fn heap_bytes(&self) -> usize {
        let defs = self.defs.values().map(FootnoteDef::heap_bytes);
        let rich = self.rich.values().map(RichNote::heap_bytes);
        names_bytes(&self.names)
            + tree_bytes::<(NodeId, FootnoteDef)>(self.defs.len())
            + defs.sum::<usize>()
            + tree_bytes::<(NodeId, RichNote)>(self.rich.len())
            + rich.sum::<usize>()
            + names_bytes(&self.far_places)
    }

    /// The bytes of the notes behind an `Rc`, its two counts included.
    fn shared_bytes(&self) -> usize {
        2 * size_of::<usize>() + size_of::<Self>() + self.heap_bytes()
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
        hash_bytes::<(NodeId, Citing)>(self.citations.capacity())
            + labels.sum::<usize>()
            + self.places.capacity() * size_of::<(NodeId, Place)>()
            + tree_bytes::<NodeId>(self.same_file_referenced.len())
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
        base: DocBase<'_>,
        css: &mut BookCss<'_>,
        budget: &mut ImportContentBudget,
        warnings: &mut ImportWarningLog,
    ) -> Result<Self, ImportError> {
        let built = super::dom::build(xhtml, base.file, budget)?;
        let head = super::head::scan_head(&built.dom, base.file, css.rules, budget, warnings)?;
        let sheets = Sheets {
            manifest: css.rules,
            local: head.local_css.as_ref(),
        };
        let fonts = FontWalk::new(sheets, css.cache);
        let index = index_footnotes(&built.dom, base, &head.title, fonts, budget)?;
        if budget.take_complex_css_warning() {
            let path = short_path(base.file).into_owned();
            warnings.push_structured_summary(
                WarningDetail::EpubComplexCssBudgetReached { path }.into(),
            );
        }
        Ok(Self { built, index })
    }

    /// The bytes that go when the document does. A `NoteFile` that shares its notes counts those.
    fn bytes(&self) -> usize {
        let error = self.built.error.as_ref().map_or(0, String::capacity);
        size_of::<Self>() + self.built.dom.heap_bytes() + error + self.index.heap_bytes()
    }
}

/// The set of places in `NoteProof::backlinks` of the links that lead back to a reference.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Answered(u64);

const _: () = assert!(MAX_BACKLINKS <= u64::BITS as usize);

impl Answered {
    fn insert(&mut self, backlink: u32) {
        self.0 |= 1 << backlink;
    }

    fn contains(self, backlink: u32) -> bool {
        self.0 & (1 << backlink) != 0
    }
}

/// What the rest of the book did with one note of a file.
#[derive(Clone, Copy, Default)]
struct NoteState {
    answered: Answered,
    /// A reference in another file proved it a note, which nothing in its own file did.
    is_proven: bool,
    /// A reference in another file took it.
    is_taken: bool,
    /// It left the flow of its file.
    has_moved: bool,
    /// Its file printed it in place.
    is_in_text: bool,
    /// `reach_unprinted` followed the links in it.
    is_reached: bool,
    /// A link that `reach_unprinted` followed names it and has its marker, whether anything proved
    /// it a note or not.
    is_named: bool,
}

/// What lowering one document did with the notes in it.
#[derive(Default)]
pub(super) struct NotePass {
    /// The notes that left the flow.
    pub(super) moved: BTreeSet<NodeId>,
    /// The rich notes that a reference in the document names.
    pub(super) cited_rich: BTreeSet<NodeId>,
    /// The notes, rich or not, that went into the book in place.
    pub(super) printed: BTreeSet<NodeId>,
}

impl NotePass {
    /// How many rich notes a reference of the document names and the document printed.
    pub(super) fn kept_rich(&self) -> usize {
        self.cited_rich.intersection(&self.printed).count()
    }
}

/// The notes of one file as the references of the other files know them.
struct NoteFile {
    notes: Rc<NoteDefs>,
    /// The notes that a reference in another file reached, and those the book printed in place.
    states: BTreeMap<NodeId, NoteState>,
    /// The notes of `NoteDefs::rich` that a reference named or the book printed.
    rich: BTreeMap<NodeId, RichState>,
    /// The spine has passed the file.
    is_printed: bool,
    /// The bytes that `CrossFileFootnotes::note_bytes` counts for it.
    bytes: usize,
}

impl NoteFile {
    fn new(notes: Rc<NoteDefs>) -> Self {
        Self {
            notes,
            states: BTreeMap::new(),
            rich: BTreeMap::new(),
            is_printed: false,
            bytes: 0,
        }
    }

    /// The most bytes it takes whatever the references of the rest of the book do, so what it
    /// keeps of them was counted before it came.
    fn most_bytes(&self) -> usize {
        let (defs, rich) = (self.notes.defs.len(), self.notes.rich.len());
        let let_go = |note: &&NodeId| self.notes.proof(**note).is_none();
        let printed = self.states.keys().filter(let_go).count();
        // Any note may also wait for `reach_unprinted`.
        self.notes.shared_bytes()
            + tree_bytes::<(NodeId, NoteState)>(defs + rich + printed)
            + tree_bytes::<(NodeId, RichState)>(rich)
            + tree_bytes::<NodeId>(defs + rich)
    }

    /// Whether a reference in another file can take `note` now. The text of a file the spine has
    /// passed is printed, and so is the text in a rich note that prints after the book. What no
    /// reference had moved out of it by then stays text, unless its own markup says it is a note.
    fn is_open(&self, note: NodeId, def: &FootnoteDef) -> bool {
        let state = self.states.get(&note).copied().unwrap_or_default();
        if self.is_printed || state.is_in_text {
            !def.is_inferred() || state.has_moved
        } else {
            self.is_proven(note)
        }
    }

    /// Whether the references of the book so far make `note` one for a reference in another file.
    fn is_proven(&self, note: NodeId) -> bool {
        self.notes.is_proven_here(note) || self.states.get(&note).is_some_and(|s| s.is_proven)
    }

    /// Records which notes `pass` printed in place and which it moved into the text.
    fn print(&mut self, pass: &NotePass) {
        for &note in &pass.printed {
            if self.notes.is_rich(note) {
                self.rich.entry(note).or_default().is_printed = true;
            } else {
                self.states.entry(note).or_default().is_in_text = true;
            }
        }
        for &note in &pass.moved {
            self.states.entry(note).or_default().has_moved = true;
        }
    }

    /// Records that the spine has passed the file, and lets go of the text of the notes that no
    /// later reference can take, and of the links in those that stay, which lowering followed.
    fn finish(&mut self, pass: &NotePass) {
        self.is_printed = true;
        self.print(pass);
        for &note in &pass.cited_rich {
            self.rich.entry(note).or_default().is_cited = true;
        }
        let states = &mut self.states;
        if let Some(notes) = Rc::get_mut(&mut self.notes) {
            let has_moved = |note| states.get(&note).is_some_and(|state| state.has_moved);
            notes
                .defs
                .retain(|&note, def| !def.is_inferred() || has_moved(note));
            notes.rich.values_mut().for_each(RichNote::forget_links);
            if notes.defs.values().all(|def| def.cites.far.is_empty()) {
                notes.far_places = BTreeMap::new();
            }
            states.retain(|&note, state| state.is_in_text || notes.proof(note).is_some());
        }
    }

    fn kept_rich(&self) -> usize {
        let states = self.rich.values();
        states.filter(|r| r.is_cited && r.is_printed).count()
    }
}

/// What the import knows about a file it read, whatever the cache holds of it.
#[derive(Default)]
struct FileRecord {
    /// `None` when the file names no note, or its notes did not fit in the cache. A reference to
    /// such a note stays text.
    notes: Option<NoteFile>,
    /// It was built and charged before its spine turn, and that turn has not come.
    is_charged_early: bool,
}

/// What the fragment of a link names in another file.
pub(super) enum NamedNote {
    /// A note a reference can take.
    Note(NodeId),
    /// A note that stays in the text for what it holds.
    Rich(NodeId),
    /// A block that a reference could have taken, had the book not printed it in place before.
    Printed,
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
///
/// Builds a note file before lowering the first document that cites it. The notes of every file
/// read stay for the references after it, and the built document for when the spine reaches that
/// file, within `MAX_CACHED_NOTE_DOM_BYTES` for all of them. Whatever is to be kept is measured
/// first: notes take the place of documents, and what still does not fit is not kept. A document
/// shares its notes with the cache, so it is kept only when they are. A document built early is
/// charged to `ZipBudget` and the content budget then; when the cache cannot keep it, a later build
/// of the same document uses spare budgets, so every document is charged once whatever the cache
/// kept.
///
/// Every key is a canonical archive path (`ZipIndex::canonical_path`).
#[derive(Default)]
pub(crate) struct CrossFileFootnotes {
    /// Every file built or lowered so far. A path that reaches no document has none, and the maps
    /// below name only files that are here.
    files: BTreeMap<String, FileRecord>,
    /// The bytes held for `files` and `unprinted`, and for the names of every file.
    note_bytes: usize,
    /// The documents that wait for their spine turn, with the bytes held for each.
    cached_docs: BTreeMap<String, (usize, Box<ScannedDoc>)>,
    cached_bytes: usize,
    /// The rich notes that a reference named and nothing printed, of the files that the spine has
    /// not passed. Those that are left after the spine are of files outside the reading order, and
    /// `reach_unprinted` takes them.
    unprinted: BTreeMap<String, BTreeSet<NodeId>>,
    /// The rich notes kept of files whose notes the cache did not hold.
    kept_rich_unheld: usize,
}

impl CrossFileFootnotes {
    pub(crate) fn take_cached_file(&mut self, path: &str) -> Option<Box<ScannedDoc>> {
        let (bytes, doc) = self.cached_docs.remove(path)?;
        self.cached_bytes -= bytes;
        self.take_charged_early(path);
        Some(doc)
    }

    /// Whether `path` was built and charged before its spine turn, and the cache did not keep
    /// it. Ends that state: a later spine turn of the same path is charged as usual.
    pub(crate) fn take_charged_early(&mut self, path: &str) -> bool {
        self.files
            .get_mut(path)
            .is_some_and(|record| std::mem::take(&mut record.is_charged_early))
    }

    /// Whether the document `path` was read, so its notes are known.
    pub(crate) fn has_read(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// Records that `path` was already lowered in parallel with no notes or citations.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_parsed_empty(&mut self, path: &str) {
        let _ = self.record(path);
    }

    /// Builds and indexes the document `base` names the first time a reference leads into it.
    pub(crate) fn read_note_file(
        &mut self,
        base: DocBase<'_>,
        source: &mut ImageSource<'_, '_>,
        css: &mut BookCss<'_>,
        budget: &mut ImportContentBudget,
        warnings: &mut ImportWarningLog,
    ) -> Result<(), ImportError> {
        if !self.has_read(base.file)
            && let Some(xhtml) = source.read_xhtml(base.file, warnings)?
        {
            let doc = ScannedDoc::build(&xhtml, base, css, budget, warnings)?;
            self.store(base.file, doc);
        }
        Ok(())
    }

    /// Takes the notes of a document built before its spine turn, and keeps the document for that
    /// turn when it fits beside what is held already.
    pub(super) fn store(&mut self, path: &str, mut doc: ScannedDoc) {
        self.record(path).is_charged_early = true;
        doc.built.dom.shrink_to_fit();
        let notes = &doc.index.notes;
        let mut bytes = doc.bytes();
        if notes.names.is_empty() {
            // No `NoteFile` keeps them, so what they take goes with the document.
            bytes += notes.shared_bytes();
        } else if !self.hold_notes(path, NoteFile::new(Rc::clone(notes))) {
            return;
        }
        if self.has_room(bytes) && !self.cached_docs.contains_key(path) {
            self.cached_bytes += bytes;
            self.cached_docs
                .insert(path.to_string(), (bytes, Box::new(doc)));
        }
    }

    /// What is known about the file `path`. The name of a file read is kept whatever the limit, as
    /// a second reading would cost more, and an archive has only so many.
    fn record(&mut self, path: &str) -> &mut FileRecord {
        if !self.files.contains_key(path) {
            self.note_bytes += 3 * path.len();
            self.files.insert(path.to_string(), FileRecord::default());
            self.make_room(0);
        }
        self.files.entry(path.to_string()).or_default()
    }

    /// What the cache holds, or may still come to hold for the files it knows.
    fn held_bytes(&self) -> usize {
        let files = self.files.len();
        self.note_bytes
            + self.cached_bytes
            + tree_bytes::<(String, FileRecord)>(files)
            + tree_bytes::<(String, BTreeSet<NodeId>)>(files)
            + tree_bytes::<(String, (usize, Box<ScannedDoc>))>(files)
    }

    fn has_room(&self, bytes: usize) -> bool {
        self.held_bytes().saturating_add(bytes) <= MAX_CACHED_NOTE_DOM_BYTES
    }

    /// Lets go of cached documents until `bytes` more fit.
    fn make_room(&mut self, bytes: usize) {
        while !self.has_room(bytes)
            && let Some((_, (freed, _))) = self.cached_docs.pop_last()
        {
            self.cached_bytes -= freed;
        }
    }

    /// Keeps the notes of `path` when they fit, in the place of cached documents if they must.
    /// Returns whether it did.
    fn hold_notes(&mut self, path: &str, mut file: NoteFile) -> bool {
        file.bytes = file.most_bytes();
        let without_docs = self.held_bytes() - self.cached_bytes;
        if file.notes.names.is_empty()
            || without_docs.saturating_add(file.bytes) > MAX_CACHED_NOTE_DOM_BYTES
        {
            return false;
        }
        self.make_room(file.bytes);
        self.note_bytes += file.bytes;
        self.record(path).notes = Some(file);
        true
    }

    /// Records that the spine has passed `path`, whose notes are `notes`, and what became of them.
    /// Everything else in it is printed text now.
    pub(super) fn finish_file(&mut self, path: &str, notes: Rc<NoteDefs>, pass: &NotePass) {
        self.unprinted.remove(path);
        let mut file = match self.record(path).notes.take() {
            Some(file) => {
                self.note_bytes -= file.bytes;
                drop(notes);
                file
            }
            None => NoteFile::new(notes),
        };
        file.finish(pass);
        let kept_rich = file.kept_rich();
        if !self.hold_notes(path, file) {
            self.kept_rich_unheld += kept_rich;
        }
    }

    /// Records what became of the notes of `path`, a file outside the reading order, when the rich
    /// ones that references name were printed on their own.
    pub(super) fn finish_unprinted(&mut self, path: &str, pass: &NotePass) {
        if let Some(file) = self.notes_mut(path) {
            file.print(pass);
        }
        for &note in &pass.cited_rich {
            self.cite_rich(path, note);
        }
        debug_assert!(
            self.unprinted.is_empty(),
            "every note after the book is known before one of them prints"
        );
    }

    fn notes_of(&self, path: &str) -> Option<&NoteFile> {
        self.files.get(path)?.notes.as_ref()
    }

    /// What makes `note` of file `path` a note.
    pub(super) fn proof(&self, path: &str, note: NodeId) -> Option<&NoteProof> {
        self.notes_of(path)?.notes.proof(note)
    }

    fn notes_mut(&mut self, path: &str) -> Option<&mut NoteFile> {
        self.files.get_mut(path)?.notes.as_mut()
    }

    /// Reads `reference` to the block of file `path` that `fragment` names: which links of that
    /// block lead back to it, and whether it proves the block a note.
    pub(super) fn cite(&mut self, path: &str, fragment: &str, reference: &Reference<'_>) {
        let Some(NoteFile { notes, states, .. }) = self.notes_mut(path) else {
            return;
        };
        let Some(note) = notes.find(fragment) else {
            return;
        };
        let Some(proof) = notes.proof(note) else {
            return;
        };
        let state = states.entry(note).or_default();
        for (index, link) in (0u32..).zip(&proof.backlinks) {
            if !state.answered.contains(index) && link.leads_to(reference) {
                state.answered.insert(index);
            }
        }
        state.is_proven = state.is_proven || proof.is_given_by(reference);
    }

    /// The note of file `path` that `fragment` names.
    pub(super) fn named_note(&self, path: &str, fragment: &str) -> Option<NamedNote> {
        let file = self.notes_of(path)?;
        let note = file.notes.find(fragment)?;
        // The spine can pass a file without a note in it, as one in a contents list left out.
        if file.notes.is_rich(note) {
            let is_printed = file.rich.get(&note).is_some_and(|state| state.is_printed);
            let is_there = file.is_proven(note) && (is_printed || !file.is_printed);
            return is_there.then_some(NamedNote::Rich(note));
        }
        let state = file.states.get(&note);
        match file.notes.get(note) {
            Some(def) if file.is_open(note, def) => Some(NamedNote::Note(note)),
            _ => state
                .is_some_and(|state| state.is_in_text)
                .then_some(NamedNote::Printed),
        }
    }

    /// A copy of `note` of file `path` for a reference in another file. `budget` pays for every
    /// copy but the one that moves the note.
    pub(super) fn take(
        &mut self,
        path: &str,
        note: NodeId,
        budget: &mut ImportContentBudget,
    ) -> Result<Option<TakenNote>, ImportError> {
        let Some(NoteFile {
            notes,
            states,
            is_printed,
            ..
        }) = self.notes_mut(path)
        else {
            return Ok(None);
        };
        let Some(def) = notes.get(note) else {
            return Ok(None);
        };
        let state = states.entry(note).or_default();
        // A note already in the book is copied, not moved, so it is charged in full.
        let is_in_book = *is_printed || state.has_moved || state.is_in_text;
        let is_first = !std::mem::replace(&mut state.is_taken, true) && !is_in_book;
        def.take(is_first, state.answered, budget).map(Some)
    }

    /// The notes of `path` that references in other files took, and which of its links back they
    /// answered.
    pub(super) fn state_of(&self, path: &str) -> (BTreeSet<NodeId>, BTreeMap<NodeId, Answered>) {
        let Some(file) = self.notes_of(path) else {
            return Default::default();
        };
        let states = || file.states.iter();
        (
            states()
                .filter(|(_, state)| state.is_taken)
                .map(|(&note, _)| note)
                .collect(),
            states()
                .map(|(&note, state)| (note, state.answered))
                .collect(),
        )
    }

    /// Records a reference to rich note `note` of file `path`.
    pub(super) fn cite_rich(&mut self, path: &str, note: NodeId) {
        let Some(file) = self.notes_mut(path) else {
            return;
        };
        let state = file.rich.entry(note).or_default();
        let is_first = !std::mem::replace(&mut state.is_cited, true);
        if is_first && !state.is_printed && !file.is_printed {
            self.unprinted
                .entry(path.to_string())
                .or_default()
                .insert(note);
        }
    }

    /// How many rich notes that a reference names are in the book, in place.
    pub(crate) fn kept_rich_notes(&self) -> usize {
        let files = self.files.values().filter_map(|r| r.notes.as_ref());
        self.kept_rich_unheld + files.map(NoteFile::kept_rich).sum::<usize>()
    }
}

impl FootnoteDef {
    /// The text of the note for one reference, charged to `budget` before it is copied unless this
    /// reference moves it.
    pub(super) fn take(
        &self,
        is_first: bool,
        answered: Answered,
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

/// Joins the parts of a note, leaving out the links that `answered` says lead back to a reference.
/// Each link needs a reference of its own: in `the point of no <a href="ch1.xhtml">return</a>` the
/// last word is text, whatever the other links of the note lead to.
fn compose(parts: Vec<Part>, answered: Answered) -> CleanNote {
    let mut note = JoinedNote::default();
    for part in parts {
        if let Some(took_marker) = part.cut {
            note.cut(took_marker);
        }
        match part.backlink {
            Some(index) if answered.contains(index) => note.cut(false),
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
    has_char(inlines, |c| !c.is_whitespace())
}

fn has_char(inlines: &[Inline], is_wanted: fn(char) -> bool) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => s.contains(is_wanted),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            has_char(children, is_wanted)
        }
        Inline::Ruby { base, annotation } => {
            base.contains(is_wanted) || annotation.contains(is_wanted)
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

/// The first `MAX_NOTEREF_LABEL_BYTES` bytes of the visible text of a link, with whitespace runs
/// collapsed.
fn anchor_text(dom: &Dom, n: NodeId) -> String {
    fn walk(dom: &Dom, n: NodeId, text: &mut String) {
        for child in dom.children(n) {
            if dom.is_text(child) {
                if text.len() < MAX_NOTEREF_LABEL_BYTES {
                    push_marker_text(text, dom.text(child));
                }
            } else if !dom.self_closed(child) && !dom.pruned(child) {
                walk(dom, child, text);
            }
        }
    }
    let mut text = String::new();
    walk(dom, n, &mut text);
    text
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
    base: DocBase<'b>,
    content_budget: &'b mut ImportContentBudget,
    defs: BTreeMap<NodeId, FootnoteDef>,
    rich: BTreeMap<NodeId, RichNote>,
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
    table: TableScope,
    /// The nearest rich note around the text.
    rich: Option<NodeId>,
    /// The note that the text is in stands in raised text. So do its links while it stays there,
    /// which `font`, the style that its text takes along, leaves out.
    is_raised: bool,
}

/// Where the text of an element stands in the table around it. A marker between the cells is stray
/// table text to lowering (`Lowerer::note_marker`), so it cites nothing here either.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TableScope {
    #[default]
    Outside,
    /// Between the cells of a table. The blocks there are text after the table when it has no end
    /// tag of its own.
    Rows { is_unclosed: bool },
    /// Inside a table that stands between the cells of another, whose cells do not count.
    Nested,
    /// In a cell or the caption, tables inside it included.
    Cell,
}

impl TableScope {
    /// The scope inside element `n`, which stands in this one.
    fn enter(self, dom: &Dom, n: NodeId) -> Self {
        match (self, dom.tag(n)) {
            (Self::Outside | Self::Rows { is_unclosed: true }, Tag::Table) => Self::Rows {
                is_unclosed: !dom.closed_by_end_tag(n),
            },
            (Self::Rows { .. }, Tag::Table) => Self::Nested,
            (Self::Rows { .. }, Tag::Td | Tag::Th | Tag::Caption) => Self::Cell,
            (Self::Rows { is_unclosed: true }, tag)
                if tag.breaks_unclosed_table() || tag.is_block_container() =>
            {
                Self::Outside
            }
            _ => self,
        }
    }

    fn is_between_cells(self) -> bool {
        matches!(self, Self::Rows { .. } | Self::Nested)
    }
}

#[derive(Default)]
struct DefText {
    /// The text since the last link back.
    buf: Vec<Inline>,
    /// A link back went out right before `buf` (`Part::cut`).
    cut: Option<bool>,
    /// What came before it.
    parts: Vec<Part>,
    refs: Vec<NoteRef>,
    /// The links in it that may cite a note of another file.
    far: Vec<FarLink>,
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

    /// Ends the text before a link back, or the last text of the note. `backlink` names the link
    /// back that the text is, when it still may go out.
    ///
    /// Text goes to the text before it as soon as nothing that comes later can change how the two
    /// join, so the links that went out leave nothing behind that every copy of the note reads.
    fn end_part(&mut self, backlink: Option<u32>) {
        let inlines = std::mem::take(&mut self.buf);
        if inlines.is_empty() && backlink.is_none() {
            return;
        }
        let cut = self.cut.take();
        if backlink.is_none()
            && let Some(last) = self.parts.last_mut()
            && last.is_solid
        {
            let mut joined = JoinedNote {
                inlines: std::mem::take(&mut last.inlines),
                cut,
                lost_marker: false,
            };
            joined.push(inlines);
            last.inlines = joined.inlines;
            return;
        }
        // Whitespace and brackets can go with a link beside them.
        let is_kept = |c: char| !c.is_whitespace() && !matches!(c, '[' | ']' | '(' | ')');
        let is_solid = backlink.is_none() && has_char(&inlines, is_kept);
        self.parts.push(Part {
            cut,
            inlines,
            backlink,
            is_solid,
        });
    }

    /// Records what a link in its text cites.
    fn cite(&mut self, cite: Cite) {
        match cite {
            Cite::Here(cited) => self.refs.push(cited),
            Cite::Far(link) => self.far.push(link),
        }
    }

    /// Leaves out a link that leads back to a reference.
    fn drop_backlink(&mut self, took_marker: bool) {
        self.end_part(None);
        self.cut = Some(self.cut.unwrap_or(false) || took_marker);
    }
}

/// Indexes the footnote definitions of one document and the same-file references to them.
///
/// Definitions are the blocks that `note_links` reads as notes, outside `<head>` and outside
/// hidden or skipped content. A definition still open when the document ends is not indexed.
/// `title` is the title its `<head>` gives the document.
pub(super) fn index_footnotes(
    dom: &Dom,
    base: DocBase<'_>,
    title: &str,
    fonts: FontWalk<'_>,
    content_budget: &mut ImportContentBudget,
) -> Result<FootnoteIndex, ImportError> {
    let mut links = note_links::survey(dom, base, title, content_budget)?;
    let rich = std::mem::take(&mut links.rich).into_iter();
    let mut ix = Indexer {
        dom,
        fonts,
        rich: rich.map(|(n, proof)| (n, RichNote::new(proof))).collect(),
        links,
        base,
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
        rich,
        noterefs,
        plain_refs,
        note_refs_order,
        unclosed_eof_defs,
        ..
    } = ix;
    let notes = NoteDefs {
        names: links.names,
        defs,
        far_places: BTreeMap::new(),
        rich,
    };
    let notes = NoteDefs {
        far_places: rich::far_places(dom, &links.places, &notes),
        ..notes
    };
    let answers = |note: NodeId, label: Option<&str>| {
        notes.defs.contains_key(&note) && notes.answers_here(note, label)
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
    /// The note that link `n` in the text of `scope` cites, when it is an explicit `noteref` or its
    /// text reads as a marker.
    fn read_link(&mut self, n: NodeId, scope: BodyScope) -> Result<Option<Cite>, ImportError> {
        let dom = self.dom;
        let Some(href) = dom.attr(n, "href").filter(|href| href.contains('#')) else {
            return Ok(None);
        };
        let target = link_target(href, self.base, self.content_budget)?;
        let label = if dom.marked(n, mark::NOTEREF) {
            None
        } else if scope.table.is_between_cells() {
            return Ok(None);
        } else {
            let Some(text) = reference_marker(dom, n, scope.font.style.sup || scope.is_raised)
            else {
                return Ok(None);
            };
            Some(text)
        };
        Ok(match target {
            Some(LinkTarget::Here(fragment)) => {
                let names = &self.links.names;
                let note = find_by_fragment(fragment, |id| names.get(id).copied());
                note.map(|note| Cite::Here((note, label)))
            }
            Some(LinkTarget::File { path, fragment }) if !fragment.is_empty() => {
                Some(Cite::Far(FarLink {
                    node: n,
                    path,
                    fragment: fragment.to_string(),
                    label,
                    citing: self.links.citations.get(&n).cloned(),
                }))
            }
            _ => None,
        })
    }

    /// Records what a link in the text of `scope` cites for the rich note around it, if any.
    fn cite_from_rich(&mut self, scope: BodyScope, cite: &Cite) {
        if let Some(around) = scope.rich.and_then(|n| self.rich.get_mut(&n)) {
            around.cites.push(cite.clone());
        }
    }

    /// Records what the links in `n` cite, when `walk_def` does not walk it: for the rich note
    /// around it, where they all print as they stand, and for `def` when its text keeps them.
    fn cite_from_inside(
        &mut self,
        n: NodeId,
        scope: BodyScope,
        mut def: Option<&mut DefText>,
    ) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if !dom.is_element(c) || dom.pruned(c) || dom.self_closed(c) {
                continue;
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            if dom.tag(c) == Tag::A
                && let Some(cite) = self.read_link(c, scope)?
            {
                self.cite_from_rich(scope, &cite);
                if let Some(def) = def.as_deref_mut() {
                    def.cite(cite);
                }
            }
            self.cite_from_inside(c, BodyScope { font, ..scope }, def.as_deref_mut())?;
            self.fonts.leave(entered);
        }
        Ok(())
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
                // It shows nothing, so no rich note around it cites anything with it.
                if dom.marked(c, mark::NOTEREF)
                    && let Some(Cite::Here((note, _))) = self.read_link(c, scope)?
                {
                    self.noterefs.insert(note);
                }
                continue;
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let inner = BodyScope {
                font,
                table: scope.table.enter(dom, c),
                rich: RichNote::enter(&mut self.rich, c, scope.rich),
                ..scope
            };
            if let Some(proof) = self.links.blocks.remove(&c) {
                let is_proven = !proof.is_missing();
                // What an unproven one cites is read with the text around it below.
                let rich = scope.rich.filter(|_| is_proven);
                let note = BodyScope {
                    font: font.around_note(),
                    rich,
                    is_raised: font.style.sup,
                    ..BodyScope::default()
                };
                self.index_def(c, proof, note)?;
                if is_proven {
                    self.fonts.leave(entered);
                    continue;
                }
            }
            if tag == Tag::A
                && let Some(cite) = self.read_link(c, scope)?
            {
                self.cite_from_rich(scope, &cite);
                match cite {
                    Cite::Here((note, None)) => {
                        self.noterefs.insert(note);
                    }
                    Cite::Here((note, Some(label))) => self.plain_refs.push((note, label)),
                    Cite::Far(_) => {}
                }
            }
            self.walk_body(c, inner)?;
            self.fonts.leave(entered);
        }
        Ok(())
    }

    /// Indexes note `n`, whose text starts in `scope`. The references in a note that nothing proves
    /// yet count where the block is read, not here.
    fn index_def(
        &mut self,
        n: NodeId,
        proof: NoteProof,
        scope: BodyScope,
    ) -> Result<(), ImportError> {
        let mut def = DefText::default();
        self.walk_def(n, scope, &mut def)?;
        def.end_part(None);
        let DefText {
            parts,
            refs,
            far,
            lead,
            ..
        } = def;
        let cites_rich = refs.iter().filter(|(note, _)| self.rich.contains_key(note));
        let cites = NoteCites {
            here: cites_rich.cloned().collect(),
            far,
        };
        let is_unclosed = self.dom.open_at_eof(n);
        if is_unclosed {
            self.unclosed_eof_defs = self.unclosed_eof_defs.saturating_add(1);
        }
        let mut size = NoteSize::default();
        // A note without a word of its own besides its links back is not one.
        let (text, is_empty) = if parts.iter().any(|p| p.backlink.is_some()) {
            size.inlines = parts.len();
            parts.iter().for_each(|p| size.add(&p.inlines));
            let least = compose(parts.clone(), Answered(u64::MAX));
            (NoteText::Parts(parts), least.inlines.is_empty())
        } else {
            let clean = compose(parts, Answered::default());
            size.add(&clean.inlines);
            let is_empty = clean.inlines.is_empty();
            (NoteText::Whole(clean), is_empty)
        };
        let is_note = !is_empty && !is_unclosed;
        if !refs.is_empty() && !proof.is_missing() {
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
                proof,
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
                cites,
            },
        );
        Ok(())
    }

    /// Reads the text that note `n` takes along when it moves, and what its links cite. A note that
    /// stays in place prints as lowering reads it, with the links that its moved text leaves out. So
    /// each link that lowering opens there is recorded for the rich note around it before anything
    /// here decides what becomes of its text.
    fn walk_def(
        &mut self,
        n: NodeId,
        scope: BodyScope,
        def: &mut DefText,
    ) -> Result<(), ImportError> {
        let dom = self.dom;
        for c in dom.children(n) {
            if dom.is_text(c) {
                let (style, budget) = (scope.font.style, &mut *self.content_budget);
                def.append(|buf| push_styled_text(buf, dom.text(c), style, budget))?;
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
                        // It shows nothing, so it brings no rich note, as in `walk_body`.
                        if let Some(Cite::Here(cited)) = self.read_link(c, scope)?
                            && !self.rich.contains_key(&cited.0)
                        {
                            def.refs.push(cited);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let cite = if tag == Tag::A {
                self.read_link(c, scope)?
            } else {
                None
            };
            if let Some(cite) = &cite {
                self.cite_from_rich(scope, cite);
            }
            let (font, entered) = self.fonts.enter(dom, c, scope.font, self.content_budget);
            let inner = BodyScope { font, ..scope };
            let back = self.links.backs.get(&c).copied();
            let is_marked_back = dom.marked(c, mark::BACKLINK);
            let is_return = matches!(
                back,
                Some(Back {
                    is_marker: false,
                    backlink: None
                })
            );
            if is_marked_back || is_return {
                // Only a note that stays in place prints it, and there it reads as any link does.
                self.cite_from_inside(c, inner, None)?;
                def.drop_backlink(is_marked_back && !is_return_text(&anchor_text(dom, c)));
                self.fonts.leave(entered);
                continue;
            }
            // The text keeps every other link, a link back that no reference answers included.
            if let Some(cite) = cite {
                def.cite(cite);
            }
            if let Some(back) = back.filter(|back| back.is_marker) {
                def.lead = Some(back);
            }
            if let Some(Back {
                is_marker: false,
                backlink: backlink @ Some(_),
            }) = back
            {
                def.end_part(None);
                self.walk_def(c, inner, def)?;
                def.end_part(backlink);
                self.fonts.leave(entered);
                continue;
            }
            if is_ruby_root(dom, c) {
                self.cite_from_inside(c, inner, Some(def))?;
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
        let base = DocBase::standalone(path);
        ScannedDoc::build(&xhtml, base, &mut css, budget, &mut ImportWarningLog::new())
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
        let rich_links_back = links_back.replace("Note.", r#"Note.<img src="a.png"/>"#);
        let rich_citing = |link: &str| {
            format!(
                r##"<aside epub:type="footnote" id="r">Rich.<img src="a.png"/>{}</aside>"##,
                link.repeat(GROWTH / 3)
            )
        };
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
            ("links back of a rich note", rich_links_back),
            (
                "references in a rich note to one of its file",
                rich_citing(r##"<a epub:type="noteref" href="#r">1</a>"##),
            ),
            (
                "references in a rich note to another file",
                rich_citing(r##"x<sup><a id="i" href="b2.xhtml#n">1</a></sup>"##),
            ),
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

    const FILES: usize = 14;

    /// Every byte that `cross` keeps alive, counted from what it holds and not from its own sums.
    /// The notes behind one `Rc` count once, whoever holds them.
    fn reachable_bytes(cross: &CrossFileFootnotes) -> usize {
        let mut counted = BTreeSet::new();
        let mut shared = |notes: &Rc<NoteDefs>| {
            let is_new = counted.insert(Rc::as_ptr(notes) as usize);
            if is_new { notes.shared_bytes() } else { 0 }
        };
        let mut bytes = tree_bytes::<(String, FileRecord)>(cross.files.len())
            + tree_bytes::<(String, (usize, Box<ScannedDoc>))>(cross.cached_docs.len())
            + tree_bytes::<(String, BTreeSet<NodeId>)>(cross.unprinted.len());
        for (path, record) in &cross.files {
            bytes += path.capacity();
            if let Some(file) = &record.notes {
                bytes += shared(&file.notes)
                    + tree_bytes::<(NodeId, NoteState)>(file.states.len())
                    + tree_bytes::<(NodeId, RichState)>(file.rich.len());
            }
        }
        for (path, (_, doc)) in &cross.cached_docs {
            let error = doc.built.error.as_ref().map_or(0, String::capacity);
            bytes += path.capacity()
                + size_of::<ScannedDoc>()
                + doc.built.dom.heap_bytes()
                + error
                + doc.index.heap_bytes()
                + shared(&doc.index.notes);
        }
        for (path, notes) in &cross.unprinted {
            bytes += path.capacity() + tree_bytes::<NodeId>(notes.len());
        }
        bytes
    }

    /// Asserts that `cross` holds no more than it counts, and counts no more than its limit.
    fn assert_within_limit(cross: &CrossFileFootnotes) {
        let (reachable, held) = (reachable_bytes(cross), cross.held_bytes());
        assert!(reachable <= held, "{reachable} held against {held} counted");
        assert!(held <= MAX_CACHED_NOTE_DOM_BYTES, "{held} counted");
    }

    /// A cache that got the same `body` as `FILES` files, checked against its limit after each.
    fn filled_cache(body: &str) -> CrossFileFootnotes {
        let mut cross = CrossFileFootnotes::default();
        for i in 0..FILES {
            let path = format!("n{i:02}.xhtml");
            cross.store(&path, scan(&path, body));
            assert!(cross.has_read(&path));
            assert_within_limit(&cross);
        }
        cross
    }

    /// A document keeps the notes that it shares with the cache alive. So one whose notes do not fit
    /// is not kept either, also when it would fit without them, and one without notes counts whole.
    #[test]
    fn a_document_is_kept_only_with_its_notes() {
        let small_notes = (0..4_000)
            .map(|i| format!(r##"<aside epub:type="footnote" id="i{i}">Note.</aside>"##))
            .collect::<String>();
        let doc = scan("d.xhtml", &small_notes);
        let (document, notes) = (
            doc.bytes(),
            NoteFile::new(Rc::clone(&doc.index.notes)).most_bytes(),
        );
        assert!(document < notes, "{document} against {notes}");
        // One long note leaves room for the document and not for its notes.
        let room = (document + notes) / 2;
        let text = "w".repeat(MAX_CACHED_NOTE_DOM_BYTES - room);
        let long_note = format!(r##"<aside epub:type="footnote" id="n">{text}</aside>"##);
        let mut cross = CrossFileFootnotes::default();
        cross.store("a.xhtml", scan("a.xhtml", &long_note));
        assert!(cross.named_note("a.xhtml", "n").is_some() && cross.cached_docs.is_empty());
        assert!(cross.has_room(document) && !cross.has_room(notes));
        cross.store("d.xhtml", doc);
        assert_within_limit(&cross);
        assert!(cross.has_read("d.xhtml") && cross.cached_docs.is_empty());
        assert!(
            cross.take_charged_early("d.xhtml"),
            "its turn builds it again"
        );

        // Without notes there is nothing to share.
        cross.store("e.xhtml", scan("e.xhtml", "<p>Prose.</p>"));
        assert_within_limit(&cross);
        assert!(cross.cached_docs.contains_key("e.xhtml"));
    }

    /// How many files of a `filled_cache` still have their document, and how many their notes.
    fn held(cross: &CrossFileFootnotes) -> (usize, usize) {
        let has_notes = |path: &&String| cross.named_note(path, "n").is_some();
        let notes = cross.files.keys().filter(has_notes);
        (cross.cached_docs.len(), notes.count())
    }

    /// The cache shares the notes of a document instead of copying them, and a document that does
    /// not fit goes while its notes still answer references.
    #[test]
    fn the_cache_keeps_the_notes_of_documents_that_do_not_fit() {
        let filler = "w".repeat(MAX_CACHED_NOTE_DOM_BYTES / 10);
        let body = format!(r##"<p>{filler}</p><aside epub:type="footnote" id="n">Note.</aside>"##);
        let mut cross = filled_cache(&body);
        let (docs, notes) = held(&cross);
        assert!((2..FILES).contains(&docs), "{docs} documents fit");
        assert_eq!(notes, FILES);
        let note_bytes = cross.note_bytes;
        for i in 0..FILES {
            let path = format!("n{i:02}.xhtml");
            let doc = cross.take_cached_file(&path);
            assert_eq!(doc.is_some(), i < docs);
            if let (Some(doc), Some(file)) = (doc, cross.notes_of(&path)) {
                assert!(Rc::ptr_eq(&doc.index.notes, &file.notes), "one copy");
            }
        }
        assert_eq!((cross.cached_bytes, cross.note_bytes), (0, note_bytes));
        assert_eq!(held(&cross), (0, FILES));
    }

    /// Notes count against the limit whatever they grow by: their text, or what the cache keeps
    /// about each of them. They take the place of documents, and stop when they fill it alone.
    #[test]
    fn notes_that_do_not_fit_are_not_kept() {
        let text = "w".repeat(MAX_CACHED_NOTE_DOM_BYTES / 8);
        let long_note = format!(r##"<aside epub:type="footnote" id="n">{text}</aside>"##);
        let small = r##"<aside epub:type="footnote" id="n">Note.</aside>"##;
        let many_notes = (0..9_000)
            .map(|i| format!(r##"<aside epub:type="footnote" id="i{i}">Note.</aside>"##))
            .collect::<String>()
            + small;
        for (what, body) in [("text", long_note), ("notes", many_notes)] {
            let cross = filled_cache(&body);
            let (docs, notes) = held(&cross);
            assert!(
                docs < 4,
                "{what}: {docs} documents fit in what the notes left"
            );
            assert!((4..FILES).contains(&notes), "{what}: {notes} fit");
        }
    }

    /// What references leave behind in the cache was counted before they came, and a file that
    /// the spine passed keeps only the notes that a later reference can still take.
    #[test]
    fn references_add_nothing_that_was_not_counted() {
        const NOTES: usize = 500;
        let body = (0..NOTES)
            .map(|i| {
                format!(
                    r##"<p class="footnote" id="c{i}">{i}. By class.</p><aside epub:type="footnote"
                    id="m{i}">By markup.</aside><aside epub:type="footnote" id="r{i}">Rich.<img
                    src="a.png"/></aside>"##
                )
            })
            .collect::<String>();
        let mut cross = CrossFileFootnotes::default();
        cross.store("n.xhtml", scan("n.xhtml", &body));
        let counted = cross.note_bytes;
        let budget = &mut ImportContentBudget::new();
        let mut pass = NotePass::default();
        for i in 0..NOTES {
            for kind in ["c", "m", "r"] {
                match cross.named_note("n.xhtml", &format!("{kind}{i}")) {
                    Some(NamedNote::Note(note)) => {
                        assert!(
                            cross
                                .take("n.xhtml", note, budget)
                                .is_ok_and(|n| n.is_some())
                        );
                        // The first half of the notes moved into the text, and the rest printed.
                        if i < NOTES / 2 {
                            pass.moved.insert(note);
                        } else {
                            pass.printed.insert(note);
                        }
                    }
                    Some(NamedNote::Rich(note)) => {
                        cross.cite_rich("n.xhtml", note);
                        pass.printed.insert(note);
                    }
                    Some(NamedNote::Printed) | None => panic!("{kind}{i} is a note"),
                }
            }
        }
        let file = cross.notes_of("n.xhtml").expect("the notes fit");
        let kept = file.notes.shared_bytes()
            + tree_bytes::<(NodeId, NoteState)>(file.states.len())
            + tree_bytes::<(NodeId, RichState)>(file.rich.len())
            + tree_bytes::<NodeId>(cross.unprinted["n.xhtml"].len());
        assert!(kept <= file.bytes && file.bytes <= counted);
        assert_within_limit(&cross);
        assert_eq!(cross.note_bytes, counted);

        let doc = cross
            .take_cached_file("n.xhtml")
            .expect("the document fits");
        cross.finish_file("n.xhtml", doc.index.notes, &pass);
        assert!(cross.note_bytes < counted * 9 / 10);
        for (id, is_kept) in [
            ("c0".to_string(), true),
            (format!("c{}", NOTES - 1), false),
            (format!("m{}", NOTES - 1), true),
            (format!("r{}", NOTES - 1), true),
        ] {
            let named = cross.named_note("n.xhtml", &id).expect("a note");
            assert_eq!(!matches!(named, NamedNote::Printed), is_kept, "{id}");
        }
        assert_eq!(cross.kept_rich_notes(), NOTES);
        let after_the_book = cross
            .reach_unprinted(|_, _| Ok(()))
            .expect("nothing to read");
        assert!(after_the_book.is_empty());
    }
}
