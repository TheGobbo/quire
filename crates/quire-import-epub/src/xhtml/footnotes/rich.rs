//! The notes that stay in the text for what they hold (`NoteLinks::rich`), and which of them print
//! after the book.
//!
//! A file outside the reading order prints nothing of its own. A rich note there prints after the
//! book when a reference names it: one in the text, in a note that moved into the text, or in a rich
//! note that prints. So `CrossFileFootnotes::reach_unprinted` follows the links in all of those
//! first, through what the index of each file says about them, and no document is built for it but a
//! file that was not read yet. Each file then prints all of its notes at once, in document order. A
//! note inside another one that prints comes with it, whichever of the two was named first. One that
//! could move stays there too, unless a reference took it before its file prints, and then only its
//! own markup lets a later reference print it again (`NoteFile::is_open`).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use quire_core::importer::ImportError;

use super::super::UnprintedNotes;
use super::super::dom::{Dom, NodeId};
use super::super::note_links::{Citing, NoteProof, Place, Reference, places_by_id};
use super::{CrossFileFootnotes, NoteDefs, NoteFile, NoteRef};

/// A note that stays in the text.
pub(super) struct RichNote {
    pub(super) proof: NoteProof,
    /// The rich notes in it, without those inside another one in it.
    inner: Vec<NodeId>,
    /// What the links in it cite, those in the notes inside it that are not rich included.
    pub(super) cites: NoteCites,
}

/// The notes that the links in one note cite.
#[derive(Default)]
pub(super) struct NoteCites {
    /// Those of its own file.
    pub(super) here: Vec<NoteRef>,
    /// The links that may cite one of another file.
    pub(super) far: Vec<FarLink>,
}

/// What a link with an explicit `noteref` or the text of a note marker leads to.
#[derive(Clone)]
pub(super) enum Cite {
    /// A note of its own file.
    Here(NoteRef),
    Far(FarLink),
}

/// A link to a place in another file.
#[derive(Clone)]
pub(super) struct FarLink {
    pub(super) node: NodeId,
    /// The canonical name of the file.
    pub(super) path: String,
    pub(super) fragment: String,
    /// The marker that is its text. `None` for an explicit `noteref`.
    pub(super) label: Option<String>,
    /// How it cites, when it stands in running text (`NoteLinks::citations`).
    pub(super) citing: Option<Citing>,
}

impl RichNote {
    pub(super) fn new(proof: NoteProof) -> Self {
        Self {
            proof,
            inner: Vec::new(),
            cites: NoteCites::default(),
        }
    }

    /// The nearest rich note around what is in element `n`, which `outer` is around.
    pub(super) fn enter(
        rich: &mut BTreeMap<NodeId, Self>,
        n: NodeId,
        outer: Option<NodeId>,
    ) -> Option<NodeId> {
        if !rich.contains_key(&n) {
            return outer;
        }
        if let Some(outer) = outer.and_then(|outer| rich.get_mut(&outer)) {
            outer.inner.push(n);
        }
        Some(n)
    }

    pub(super) fn forget_links(&mut self) {
        self.inner = Vec::new();
        self.cites = NoteCites::default();
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.proof.heap_bytes()
            + self.inner.capacity() * size_of::<NodeId>()
            + self.cites.heap_bytes()
    }
}

impl NoteCites {
    pub(super) fn push(&mut self, cite: Cite) {
        match cite {
            Cite::Here(cited) => self.here.push(cited),
            Cite::Far(link) => self.far.push(link),
        }
    }

    pub(super) fn heap_bytes(&self) -> usize {
        let text = |text: &Option<String>| text.as_ref().map_or(0, String::capacity);
        let here = self.here.iter().map(|(_, label)| text(label));
        let far = self.far.iter().map(|link| {
            let citing = link.citing.as_ref().map_or(0, Citing::heap_bytes);
            link.path.capacity() + link.fragment.capacity() + text(&link.label) + citing
        });
        self.here.capacity() * size_of::<NoteRef>()
            + here.sum::<usize>()
            + self.far.capacity() * size_of::<FarLink>()
            + far.sum::<usize>()
    }
}

/// Where the ids in the text around the `far` links of `notes` stand. A link back from another file
/// to any other id proves nothing for them.
pub(super) fn far_places(
    dom: &Dom,
    places: &[(NodeId, Place)],
    notes: &NoteDefs,
) -> BTreeMap<String, Place> {
    let rich = notes.rich.values().map(|note| &note.cites);
    let links = notes.defs.values().map(|def| &def.cites).chain(rich);
    let stretches: BTreeSet<u32> = links
        .flat_map(|cites| &cites.far)
        .filter_map(|link| link.citing.as_ref())
        .map(|citing| citing.stretch)
        .collect();
    if stretches.is_empty() {
        return BTreeMap::new();
    }
    let is_around = |place: &Place| {
        let text = place.stretches();
        text.is_some_and(|text| stretches.range(text).next().is_some())
    };
    places_by_id(dom, places)
        .into_iter()
        .filter(|(_, place)| is_around(place))
        .map(|(id, place)| (id.to_string(), place))
        .collect()
}

/// What became of one rich note of a file.
#[derive(Clone, Copy, Default)]
pub(super) struct RichState {
    /// A reference names it.
    pub(super) is_cited: bool,
    /// Its content is in the book.
    pub(super) is_printed: bool,
    /// The links in it were followed.
    is_reached: bool,
    /// It is inside a rich note that prints after the book.
    is_inside: bool,
    /// A link that was followed names it and has its marker, whether anything proved it a note or
    /// not.
    is_named: bool,
}

impl NoteFile {
    /// Whether the links in `note` are still to follow. Lowering followed those of the rich notes
    /// that the spine passed. The next call says no.
    fn reach(&mut self, note: NodeId) -> bool {
        let is_reached = if !self.notes.is_rich(note) {
            &mut self.states.entry(note).or_default().is_reached
        } else if !self.is_printed {
            &mut self.rich.entry(note).or_default().is_reached
        } else {
            return false;
        };
        !std::mem::replace(is_reached, true)
    }

    /// Records a link to `note`, which `has_marker` says is one with the marker of the note.
    /// Returns whether the link brings the note into the book, which can be for a link before it, as
    /// this one may be what proves the block a note.
    fn name(&mut self, note: NodeId, has_marker: bool) -> bool {
        let is_note = match self.notes.get(note) {
            Some(def) => self.is_open(note, def),
            None => self.is_proven(note),
        };
        if self.notes.is_rich(note) {
            let state = self.rich.entry(note).or_default();
            state.is_named |= has_marker;
            state.is_cited |= state.is_named && is_note;
            state.is_named && is_note
        } else {
            let state = self.states.entry(note).or_default();
            state.is_named |= has_marker;
            state.is_named && is_note
        }
    }

    /// The notes whose text moved into the book, if they cite rich ones.
    fn moved_citing(&self) -> impl Iterator<Item = NodeId> {
        let moved = self.states.iter().filter(|(note, state)| {
            let cites = self.notes.get(**note).map(|def| &def.cites);
            (state.is_taken || state.has_moved)
                && cites.is_some_and(|c| !c.here.is_empty() || !c.far.is_empty())
        });
        moved.map(|(&note, _)| note)
    }
}

impl CrossFileFootnotes {
    /// All the notes that print after the book, once the spine is lowered: each file once, in the
    /// order the links reach them. `read` reads a file into this cache unless it was read already.
    pub(crate) fn reach_unprinted(
        &mut self,
        mut read: impl FnMut(&mut Self, &str) -> Result<(), ImportError>,
    ) -> Result<Vec<UnprintedNotes>, ImportError> {
        let mut waiting = std::mem::take(&mut self.unprinted);
        for (path, record) in &self.files {
            let moved: Vec<NodeId> = record
                .notes
                .iter()
                .flat_map(NoteFile::moved_citing)
                .collect();
            if !moved.is_empty() {
                waiting.entry(path.clone()).or_default().extend(moved);
            }
        }
        // Each file with its place in the order.
        let mut reached: BTreeMap<String, usize> = BTreeMap::new();
        while let Some((path, notes)) = waiting.pop_first() {
            let Some(defs) = self.notes_of(&path).map(|file| Rc::clone(&file.notes)) else {
                continue;
            };
            let mut notes = Vec::from_iter(notes);
            while let Some(note) = notes.pop() {
                let Some(file) = self.notes_mut(&path).filter(|_| defs.proof(note).is_some())
                else {
                    continue;
                };
                if !file.reach(note) {
                    continue;
                }
                let rich = defs.rich.get(&note);
                for &inner in rich.iter().flat_map(|rich| &rich.inner) {
                    file.rich.entry(inner).or_default().is_inside = true;
                    notes.push(inner);
                }
                let def = defs.get(note).map(|def| &def.cites);
                let Some(cites) = rich.map(|rich| &rich.cites).or(def) else {
                    continue;
                };
                // A note that moved is one run of text, so no other note can move into it.
                let brings = |defs: &NoteDefs, cited| rich.is_some() || defs.is_rich(cited);
                for (cited, label) in &cites.here {
                    if !brings(&defs, *cited) || !defs.answers_here(*cited, label.as_deref()) {
                        continue;
                    }
                    if defs.is_rich(*cited) {
                        file.rich.entry(*cited).or_default().is_cited = true;
                    }
                    notes.push(*cited);
                }
                for link in cites.far.iter().filter(|link| link.may_cite_note()) {
                    read(self, &link.path)?;
                    let Some(cited) = self.follow(&path, &defs, link, brings) else {
                        continue;
                    };
                    match waiting.get_mut(&link.path) {
                        Some(notes) => {
                            notes.insert(cited);
                        }
                        None => {
                            waiting.insert(link.path.clone(), BTreeSet::from([cited]));
                        }
                    }
                }
            }
            let next = reached.len();
            reached.entry(path).or_insert(next);
        }
        let mut reached = Vec::from_iter(reached);
        reached.sort_unstable_by_key(|&(_, place)| place);
        let after_the_book = reached.into_iter().filter_map(|(path, _)| {
            let states = self.notes_of(&path).into_iter().flat_map(|file| &file.rich);
            let notes = states.filter(|(_, state)| state.is_reached && !state.is_inside);
            let notes: BTreeSet<NodeId> = notes.map(|(&note, _)| note).collect();
            (!notes.is_empty()).then_some(UnprintedNotes { path, notes })
        });
        Ok(after_the_book.collect())
    }

    /// Follows `link`, which stands in a note of file `path` whose text is in the book. Returns the
    /// note that it brings into the book, if any.
    fn follow(
        &mut self,
        path: &str,
        defs: &NoteDefs,
        link: &FarLink,
        brings: impl Fn(&NoteDefs, NodeId) -> bool,
    ) -> Option<NodeId> {
        if link.is_citation() {
            let reference = Reference {
                source: path,
                place_of: &|id| defs.far_places.get(id).copied(),
                node: link.node,
                citing: link.citing.as_ref(),
            };
            self.cite(&link.path, &link.fragment, &reference);
        }
        let file = self.notes_mut(&link.path)?;
        let note = file.notes.find(&link.fragment)?;
        let proof = file.notes.proof(note)?;
        let label = link.label.as_deref();
        let has_marker =
            brings(&file.notes, note) && label.is_none_or(|label| proof.answers(label));
        file.name(note, has_marker).then_some(note)
    }
}

impl FarLink {
    fn is_citation(&self) -> bool {
        self.label.is_none() || self.citing.is_some()
    }

    fn may_cite_note(&self) -> bool {
        may_cite_note(self.is_citation(), &self.path)
    }
}

/// Whether a link into the file `path` can cite a note there: a citation, or any marker when the
/// file is named after its notes.
pub(in super::super) fn may_cite_note(is_citation: bool, path: &str) -> bool {
    is_citation || path.to_ascii_lowercase().contains("note")
}
