//! Which blocks of a document are notes and which links cite them, read once before the notes are
//! indexed.
//!
//! EPUB 3 names its notes (`epub:type="footnote"`, `role="doc-footnote"`). Older books only link
//! a marker to a paragraph and the paragraph back to the marker, often with the target id on an
//! anchor at the start of the note. A block is a note here on one of three proofs:
//! - **Declared:** the EPUB 3 or ARIA markup, or an `<li id>` of an HTML footnotes list.
//! - **Styled:** a note class (`footnote`, `endnote-text`, ...), or a place in a notes container,
//!   on a short block with one id to link to.
//! - **Linked:** a short block of one paragraph that links back to the text run of a reference to
//!   it, or that sits under a "Notes" heading and starts with the marker of the reference. This
//!   proof holds only together with that reference: a chapter that links back to the contents
//!   page, or a paragraph that a cross-reference points at, is never a note.
//!
//! **One owner for each id.** A note is its element: `NoteLinks::names` says which element each id
//! names, and the index, the cross-file cache, and lowering all go by that element. When several
//! blocks carry one id, a declared or styled note comes before a linked one, and then the first in
//! the document. The others are never notes and read in place.
//!
//! **What proves a linked note.** The link back must lead to the run of text that holds the
//! reference: to an anchor in it or right beside it, or to the paragraph, heading, or cell it
//! fills. A link back that names no element, or the top of the file, says nothing about the
//! block it stands in. The reference can be in another file, so a block keeps its links into other
//! files until one of them is read (`Backlink::proves`). The same evidence, link by link, takes a
//! link back out of the text of a note; only the document's own backlink markup does without it.
//!
//! **What an id names.** The text in its element, whatever stands beside that text. An empty
//! element names the text beside it. A picture, a rule, a table, and everything else to see that is
//! not text ends that: an id on it, around it alone, or right before it names no text.
//!
//! An element without its own end tag is no note unless its markup declares it one.
//!
//! **Rich notes.** A printed footnote is one run of text, with no place for a picture, a table, a
//! heading, or preformatted text. A note that holds one of them is *rich*, whatever proves it a
//! note: it stays in the flow with all it holds, and its reference stays text.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportContentBudget, MAX_IMPORT_PATH_BYTES};
use quire_core::importer::postprocess::{collapse_inline_ws, collapse_ws};
use quire_core::importer::zip_io::{ZipIndex, percent_decode, resolve_href};
use quire_core::policy::MAX_INFERRED_NOTE_BYTES;

use super::dom::{Dom, NodeId, ROOT};
use super::footnotes::{
    MAX_NOTEREF_LABEL_BYTES, looks_like_plain_footnote_marker, marker_core, match_marker,
};
use super::ruby::is_ruby_root;
use super::tags::{Tag, TagKind, mark};

/// The most ids one note answers to, nearest to its text first: its own, those at its start, and
/// those of the empty anchors before it.
const MAX_NOTE_IDS: usize = 12;
/// The most return links kept for one note; a note cited many times has one for each.
const MAX_RETURN_LINKS: usize = 32;
/// The most links back of one note: its return links, and those that open its first line and its
/// last.
pub(super) const MAX_BACKLINKS: usize = MAX_RETURN_LINKS + 2;

/// The note blocks of one document and the links that cite notes.
#[derive(Default)]
pub(super) struct NoteLinks {
    /// The notes that leave the flow for a reference.
    pub(super) blocks: HashMap<NodeId, NoteBlock>,
    /// The element of the note that each id names, rich notes included.
    pub(super) names: BTreeMap<String, NodeId>,
    /// The notes that stay in the flow for what they hold: a picture, a table, a heading, or
    /// preformatted text.
    pub(super) rich: BTreeMap<NodeId, NoteProof>,
    /// The links in running text that cite notes.
    pub(super) citations: HashMap<NodeId, Citing>,
    /// The links of the notes that lead back to a reference, or may.
    pub(super) backs: HashMap<NodeId, Back>,
    /// Where each element with an id stands, for the links back from other files
    /// (`places_by_id`).
    pub(super) places: Vec<(NodeId, Place)>,
}

/// A block that is a note.
pub(super) struct NoteBlock {
    /// The marker the note starts with, as `marker_key` reduces it. A reference with another
    /// label does not cite this note. `None` for a declared note, and when the first word may
    /// be text.
    pub(super) marker: Option<String>,
    pub(super) proof: NoteProof,
}

/// What makes a block a note.
pub(super) struct NoteProof {
    pub(super) evidence: Evidence,
    /// Its links back into other files.
    pub(super) backlinks: Vec<Backlink>,
}

impl NoteProof {
    /// Whether nothing in the file of the block proves it a note.
    pub(super) fn is_missing(&self) -> bool {
        matches!(self.evidence, Evidence::Unproven { .. })
    }

    /// Whether `reference`, in another file, proves the block a note.
    pub(super) fn is_given_by(&self, reference: &Reference<'_>) -> bool {
        let Evidence::Unproven { head } = &self.evidence else {
            return false;
        };
        self.backlinks.iter().any(|link| link.proves(reference))
            || head
                .as_deref()
                .is_some_and(|head| answers_heading(reference, head))
    }

    pub(super) fn heap_bytes(&self) -> usize {
        let head = match &self.evidence {
            Evidence::Unproven { head: Some(head) } => head.capacity(),
            _ => 0,
        };
        let links = self.backlinks.iter().map(Backlink::heap_bytes);
        head + self.backlinks.capacity() * size_of::<Backlink>() + links.sum::<usize>()
    }
}

/// How a block is known to be a note.
pub(super) enum Evidence {
    /// The document's own note markup.
    Markup,
    /// Its class, its place, or the links between it and a reference in its file.
    Inferred,
    /// Nothing in its file. A reference in another file proves it when a link back leads to that
    /// reference, or when it answers `head`, the start of a block under a "Notes" heading.
    Unproven { head: Option<String> },
}

/// Which text an element with an id names.
#[derive(Clone, Copy, Default)]
pub(super) struct Place {
    /// The run of text it holds, or stands beside when it is empty. `None` for one around several
    /// runs, and for one that names something else to see, such as a picture.
    run: Option<u32>,
    /// The citing link it is on, or right before.
    link: Option<NodeId>,
}

/// A reference to a note.
pub(super) struct Citing {
    run: u32,
    /// `None` for an explicit `noteref`, whose text may be anything.
    pub(super) citation: Option<Citation>,
}

/// A link in running text whose text reads as a note marker.
pub(super) struct Citation {
    /// The marker, as `marker_key` reduces it.
    label: String,
    standing: Standing,
}

impl Citing {
    pub(super) fn heap_bytes(&self) -> usize {
        self.citation.as_ref().map_or(0, |c| c.label.capacity())
    }
}

/// How surely a citing link is a note marker, which decides what it proves about a linked note.
/// Any of them can cite a note that is proven otherwise.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Raised, a symbol, in brackets, or right after a word.
    Attached,
    /// A bare number after a space, which can also count chapters or pages. The link back must
    /// name the link itself, by an id on it or right before it.
    Apart,
    /// A bare number after a single word, as in `Chapter 1`, or a raised marker that opens its
    /// paragraph, as the entries of a contents page do. It proves nothing.
    Loose,
}

/// A link of a note that leads back to a reference, or may.
#[derive(Clone, Copy)]
pub(super) struct Back {
    /// Its text is the marker of the note, which goes only when it repeats the reference. A
    /// return sign or word goes with the link.
    pub(super) is_marker: bool,
    /// The place in `NoteProof::backlinks` of a link into another file, which only a reference
    /// there settles. `None` for one that leads to a reference in its own file.
    pub(super) backlink: Option<u32>,
}

/// A link from a note to another file.
pub(super) struct Backlink {
    /// The file, as `DocBase::file` names it.
    path: String,
    fragment: String,
    /// The marker that is its text. `None` for a return sign or word.
    label: Option<String>,
}

/// A reference to a note in another file, seen from that note.
pub(super) struct Reference<'r> {
    /// The file it is in, as `DocBase::file` names it, and where the ids of that file stand.
    pub(super) source: &'r str,
    pub(super) places: &'r BTreeMap<&'r str, Place>,
    pub(super) node: NodeId,
    pub(super) citing: Option<&'r Citing>,
}

impl Reference<'_> {
    fn citation(&self) -> Option<&Citation> {
        self.citing.and_then(|c| c.citation.as_ref())
    }
}

impl Backlink {
    /// Where the link leads in the file of `reference`, when that is the text around it.
    fn place(&self, reference: &Reference<'_>) -> Option<Place> {
        let run = reference.citing?.run;
        find_by_fragment(&self.fragment, |id| reference.places.get(id).copied())
            .filter(|place| place.run == Some(run))
    }

    /// Whether the link goes back to the text around `reference`.
    pub(super) fn leads_to(&self, reference: &Reference<'_>) -> bool {
        self.path == reference.source
            && self.place(reference).is_some()
            && match (reference.citation(), &self.label) {
                (Some(citation), Some(label)) => *label == citation.label,
                _ => true,
            }
    }

    /// Whether the link and `reference` name each other, which makes the block of the link a note.
    fn proves(&self, reference: &Reference<'_>) -> bool {
        self.path == reference.source
            && self.place(reference).is_some_and(|place| {
                reference
                    .citation()
                    .is_none_or(|c| c.answers(reference.node, place, self.label.as_deref()))
            })
    }

    fn heap_bytes(&self) -> usize {
        let label = self.label.as_ref().map_or(0, String::capacity);
        self.path.capacity() + self.fragment.capacity() + label
    }
}

impl Citation {
    /// Whether a link back to `place`, in the run of this citation on link `node`, answers it.
    fn answers(&self, node: NodeId, place: Place, label: Option<&str>) -> bool {
        let is_named = match self.standing {
            Standing::Attached => true,
            Standing::Apart => place.link == Some(node),
            Standing::Loose => false,
        };
        is_named && label.is_none_or(|label| label == self.label)
    }
}

/// Whether a block under a "Notes" heading that starts with `head` answers `reference`.
fn answers_heading(reference: &Reference<'_>, head: &str) -> bool {
    reference.citation().is_none_or(|citation| {
        citation.standing != Standing::Loose
            && !citation.label.is_empty()
            && match_marker(&head.to_lowercase(), &citation.label).is_some()
    })
}

/// The document that a pass reads, for the links in it.
#[derive(Clone, Copy)]
pub(crate) struct DocBase<'b> {
    /// The canonical name of the file (`ZipIndex::canonical_path`), by which every table of notes
    /// and every link into it goes.
    pub(super) file: &'b str,
    pub(super) dir: &'b str,
    /// The archive the document is in. `None` for a standalone HTML file.
    pub(super) zip_index: Option<&'b ZipIndex>,
}

impl<'b> DocBase<'b> {
    /// The base of the archive member `file`.
    pub(crate) fn of_member(file: &'b str, zip_index: &'b ZipIndex) -> Self {
        Self {
            file: "",
            dir: "",
            zip_index: Some(zip_index),
        }
        .beside(file)
    }

    /// The base of `file` in the same archive.
    pub(super) fn beside(self, file: &'b str) -> Self {
        Self {
            file,
            dir: file.rsplit_once('/').map_or("", |(dir, _)| dir),
            ..self
        }
    }

    pub(crate) fn file(self) -> &'b str {
        self.file
    }

    /// The base of a document that is a file of its own.
    pub(crate) fn standalone(file: &'b str) -> Self {
        Self {
            file,
            dir: "",
            zip_index: None,
        }
    }
}

/// Where an internal link leads. The fragment is as the link spells it.
pub(super) enum LinkTarget<'h> {
    /// Into its own document. The fragment is empty when it names the whole file.
    Here(&'h str),
    File {
        /// The canonical name of the file.
        path: String,
        fragment: &'h str,
    },
}

/// Reads the `href` of a link in the document `base`. `None` for a link that leaves the book,
/// leads nowhere, or is longer than any path in an archive.
pub(super) fn link_target<'h>(
    href: &'h str,
    base: DocBase<'_>,
    budget: &mut ImportContentBudget,
) -> Result<Option<LinkTarget<'h>>, ImportError> {
    let href = href.trim();
    if is_external_href(href) {
        return Ok(None);
    }
    let (file, fragment) = href.split_once('#').unwrap_or((href, ""));
    if file.is_empty() {
        return Ok((!fragment.is_empty()).then_some(LinkTarget::Here(fragment)));
    }
    budget.add_path_work(base.dir.len().saturating_add(file.len()).max(1))?;
    if file.len() > MAX_IMPORT_PATH_BYTES * 4 {
        return Ok(None);
    }
    let path = resolve_href(base.dir, file);
    let path = match base.zip_index {
        Some(zip_index) => zip_index.canonical_path(path),
        None => path,
    };
    Ok(Some(if path == base.file {
        LinkTarget::Here(fragment)
    } else {
        LinkTarget::File { path, fragment }
    }))
}

pub(super) fn is_external_href(href: &str) -> bool {
    ["http://", "https://", "mailto:", "tel:", "data:"]
        .iter()
        .any(|scheme| {
            href.get(..scheme.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
        })
}

/// What `get` holds for the element that `fragment` names: the one whose id is spelled the same,
/// else the one whose id the fragment percent-encodes, as a browser looks it up.
pub(super) fn find_by_fragment<T>(fragment: &str, get: impl Fn(&str) -> Option<T>) -> Option<T> {
    get(fragment).or_else(|| {
        (fragment.len() <= MAX_IMPORT_PATH_BYTES && fragment.contains('%'))
            .then(|| get(&percent_decode(fragment)))
            .flatten()
    })
}

/// The ids that name element `n`: its `id`, and the `name` of an anchor.
fn anchor_ids(dom: &Dom, n: NodeId) -> impl Iterator<Item = &str> {
    let name = (dom.tag(n) == Tag::A)
        .then(|| dom.attr(n, "name"))
        .flatten();
    [dom.attr(n, "id"), name]
        .into_iter()
        .flatten()
        .filter(|id| !id.is_empty())
}

/// `NoteLinks::places` by id. The first element with an id is the one a link reaches.
pub(super) fn places_by_id<'d>(
    dom: &'d Dom,
    places: &[(NodeId, Place)],
) -> BTreeMap<&'d str, Place> {
    let mut by_id = BTreeMap::new();
    for &(n, place) in places {
        for id in anchor_ids(dom, n) {
            by_id.entry(id).or_insert(place);
        }
    }
    by_id
}

/// What the markers of one note have in common: `[1]`, `1.`, and `Note 1` all reduce to `1`.
pub(super) fn marker_key(label: &str) -> String {
    let core = marker_core(&collapse_ws(label)).to_lowercase();
    match core.strip_prefix("note ") {
        Some(rest) => rest.trim().to_string(),
        None => core,
    }
}

/// Whether `text` is a heading that names a notes section, in the languages Quire speaks.
pub(super) fn is_notes_title(text: &str) -> bool {
    const TITLES: &[&str] = &[
        "notes",
        "endnotes",
        "end notes",
        "footnotes",
        "foot notes",
        "chapter notes",
        "notes and references",
        "references and notes",
        "notas",
        "notas finais",
        "notas de fim",
        "notas de rodapé",
        "notas e referências",
        "notas finales",
        "notas al final",
        "notas al pie",
        "notas a pie de página",
        "notas y referencias",
        "notes de bas de page",
        "notes de fin",
        "notes et références",
        "anmerkungen",
        "endnoten",
        "fußnoten",
        "fussnoten",
        "anmerkungen und nachweise",
    ];
    let title = collapse_ws(text).to_lowercase();
    TITLES.contains(&title.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// Whether the text of a link only says "go back": an arrow or another return sign, with an
/// optional number for the second reference on, or a word for it.
pub(super) fn is_return_text(raw: &str) -> bool {
    const SIGNS: &[char] = &[
        '↩', '↪', '↑', '⇑', '⇧', '⬆', '⤴', '⤶', '↖', '↰', '←', '⇐', '⟵', '⬅', '↵', '⏎', '⮌', '⮐',
        '⬑', '▲', '△', '^', '«', '‹', '🔙',
    ];
    const WORDS: &[&str] = &[
        "back",
        "go back",
        "back to text",
        "back to reference",
        "return",
        "return to text",
        "return to reference",
        "voltar",
        "voltar ao texto",
        "volver",
        "volver al texto",
        "regresar",
        "retour",
        "retour au texte",
        "zurück",
        "zurück zum text",
    ];
    let is_wrapper = |c: char| {
        c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | '.' | '\u{FE0E}' | '\u{FE0F}')
    };
    let text = raw.trim_matches(is_wrapper);
    let rest = text.trim_start_matches(|c: char| SIGNS.contains(&c) || is_wrapper(c));
    (rest.len() < text.len() && rest.bytes().all(|b| b.is_ascii_digit()))
        || WORDS.contains(&rest.to_lowercase().as_str())
}

/// The marker at the start of a note: a symbol, or a number or letter with brackets or closing
/// punctuation. A bare number may be the first word of the text (`1984 was ...`).
fn decorated_marker(head: &str) -> Option<String> {
    let head = head.trim_start();
    let symbols = head
        .find(|c: char| !matches!(c, '*' | '†' | '‡' | '§' | '¶' | '※' | '∗'))
        .unwrap_or(head.len());
    let token = match symbols {
        0 => head.split_whitespace().next()?,
        end => &head[..end],
    };
    (token.chars().any(|c| !c.is_alphanumeric()) && looks_like_plain_footnote_marker(token, false))
        .then(|| marker_key(token))
}

/// The visible text of a plain link to a note, with whitespace runs collapsed, and whether any
/// of it sits in a `<sup>`. `None` when the link holds more than styled text (a block, a line
/// break, an image, ruby, or another link), which makes it prose.
fn plain_anchor_marker(dom: &Dom, n: NodeId) -> Option<(String, bool)> {
    fn walk(dom: &Dom, n: NodeId, text: &mut String, sup: &mut bool) -> Option<()> {
        for c in dom.children(n) {
            if dom.is_text(c) {
                if text.len() <= MAX_NOTEREF_LABEL_BYTES {
                    text.push_str(&collapse_inline_ws(dom.text(c)));
                }
                continue;
            }
            if dom.pruned(c) {
                continue;
            }
            let tag = dom.tag(c);
            // A reopened copy of a link has no `href` of its own but links all the same.
            let simple = tag.kind() == TagKind::Inline
                && !dom.self_closed(c)
                && !is_ruby_root(dom, c)
                && !matches!(tag, Tag::Image | Tag::Rb | Tag::Rt | Tag::Rp)
                && !(tag == Tag::A && (dom.attr(c, "href").is_some() || dom.copy_of(c).is_some()));
            if !simple {
                return None;
            }
            *sup |= tag == Tag::Sup;
            walk(dom, c, text, sup)?;
        }
        Some(())
    }
    let mut text = String::new();
    let mut sup = false;
    walk(dom, n, &mut text, &mut sup)?;
    Some((text, sup))
}

/// The text of link `n` when it reads as a note marker (`1`, `[2]`, `*`), or `None` when the link
/// is prose. A link still open at the end of the document holds the rest of it, not a marker. The
/// survey, the index, and lowering all ask here, so a note leaves its place for exactly the
/// references that print it.
pub(super) fn reference_marker(dom: &Dom, n: NodeId, in_sup: bool) -> Option<String> {
    if dom.open_at_eof(n) {
        return None;
    }
    let (text, has_sup) = plain_anchor_marker(dom, n)?;
    looks_like_plain_footnote_marker(&text, in_sup || has_sup).then_some(text)
}

/// Reads the note blocks of `dom` and the links that cite notes, in time linear in the document.
/// `title` is the title its `<head>` gives it.
pub(super) fn survey(
    dom: &Dom,
    base: DocBase<'_>,
    title: &str,
    budget: &mut ImportContentBudget,
) -> Result<NoteLinks, ImportError> {
    let mut survey = Survey {
        dom,
        blocks: Vec::new(),
        run: None,
        runs_before: 0,
        waiting_ids: Vec::new(),
        places: Vec::new(),
        place_of: BTreeMap::new(),
        open_places: Vec::new(),
        empty_places: Vec::new(),
        objects: 0,
        last_text_run: None,
        follows_text: false,
        found: Vec::new(),
        links: Vec::new(),
        notes_level: is_notes_title(title).then_some(0),
    };
    survey.walk();
    survey.settle(base, budget)
}

/// A link that may lead back from a note to its reference.
#[derive(Clone)]
struct MaybeBack<'d> {
    node: NodeId,
    href: &'d str,
    /// The marker that is its text, or `None` for a return sign or word.
    label: Option<String>,
}

/// The text between two block boundaries.
#[derive(Default)]
struct Run<'d> {
    /// The ids of the elements that start before its text does.
    ids: Vec<&'d str>,
    /// The ids with none of its text after them. Empty anchors at the end of a paragraph name
    /// the next block.
    late_ids: Vec<&'d str>,
    /// The start of its text, links included.
    head: String,
    /// Words outside links.
    words: u32,
    in_word: bool,
    ends_with_space: bool,
    /// The start of the text was raised, and the text after it is not.
    in_sup: bool,
    /// Only separators follow the last attached citation, as in `text¹, ²`.
    follows_citation: bool,
    /// The link its text starts with, when that may lead back.
    lead: Option<MaybeBack<'d>>,
    /// Return links with no word after them.
    returns: Vec<MaybeBack<'d>>,
    /// It holds a letter outside `lead` and `returns`.
    has_body: bool,
    bytes: usize,
}

/// How a block starts: its first run of text.
struct Opening<'d> {
    ids: Vec<&'d str>,
    lead: Option<MaybeBack<'d>>,
    head: String,
    /// The position of the run in the document.
    run: u32,
    in_notes_section: bool,
}

/// An open block-level element.
struct OpenBlock<'d> {
    node: NodeId,
    own_id: Option<&'d str>,
    /// Its index in `Survey::places`, when it has an id.
    place: Option<usize>,
    /// Ids of the empty anchors right before it.
    ids_before: Vec<&'d str>,
    /// `Survey::objects` when it opened.
    objects_before: u32,
    /// The document's markup makes it a note, and it has an id of its own.
    is_declared: bool,
    in_notes_container: bool,
    /// Inside an HTML footnotes list, whose `<li id>` items are declared notes.
    in_notes_list: bool,
    in_table: bool,
    opening: Option<Opening<'d>>,
    returns: Vec<MaybeBack<'d>>,
    runs: u32,
    /// Runs with an id before their text.
    named_runs: u32,
    /// Some run is directly in the element rather than in a block inside it.
    has_own_run: bool,
    has_body: bool,
    bytes: usize,
    /// It is or holds a heading, a table, preformatted text, or a figure.
    is_barred: bool,
    /// It holds a picture, a heading, a table, or preformatted text.
    is_rich: bool,
    /// Where the notes found inside it start in `Survey::found`.
    first_found: usize,
}

enum Proof {
    Declared,
    Styled,
    Linked { head: Option<String> },
}

struct Found<'d> {
    node: NodeId,
    ids: Vec<&'d str>,
    marker: Option<String>,
    run: u32,
    proof: Proof,
    /// The links that may lead back to a reference, the one that opens the note first.
    backs: Vec<MaybeBack<'d>>,
    is_rich: bool,
}

struct CitingLink<'d> {
    node: NodeId,
    href: &'d str,
    citing: Citing,
}

/// An open element with an id that no text has come in yet.
struct OpenPlace {
    /// Its index in `Survey::places`.
    place: usize,
    /// `Survey::objects` when it opened.
    objects_before: u32,
}

struct Survey<'d> {
    dom: &'d Dom,
    blocks: Vec<OpenBlock<'d>>,
    run: Option<Run<'d>>,
    /// Finished runs, which is the position of the current run or the next one.
    runs_before: u32,
    /// Ids with no text after them yet.
    waiting_ids: Vec<&'d str>,
    /// The elements with an id, in reading order.
    places: Vec<(NodeId, Place)>,
    /// The index in `places` of the first element with each id.
    place_of: BTreeMap<&'d str, usize>,
    open_places: Vec<OpenPlace>,
    /// The closed elements with an id and nothing in them, since the last text or object.
    empty_places: Vec<usize>,
    /// How many things to see that are not text came so far.
    objects: u32,
    last_text_run: Option<u32>,
    /// The last thing to see in the current run was text.
    follows_text: bool,
    found: Vec<Found<'d>>,
    links: Vec<CitingLink<'d>>,
    /// The level of the "Notes" heading that the text is under. The document title is level 0
    /// and a paragraph that serves as a heading level 7.
    notes_level: Option<u8>,
}

/// What a text run belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkText {
    /// Not a link.
    Prose,
    /// A citation, or a link back to one.
    Marker,
    Link,
}

#[derive(Clone, Copy)]
struct Around {
    link: LinkText,
    in_sup: bool,
}

/// Whether an element of `tag` keeps the note it stands in in the flow.
fn is_rich_block(tag: Tag) -> bool {
    tag.heading_level().is_some() || matches!(tag, Tag::Table | Tag::Pre)
}

fn push_id<'d>(ids: &mut Vec<&'d str>, id: &'d str) {
    if ids.len() == MAX_NOTE_IDS {
        ids.remove(0);
    }
    ids.push(id);
}

impl<'d> Survey<'d> {
    /// Visits the body in reading order, without the elements that never reach the flow. An
    /// explicit stack keeps deep markup off the call stack.
    fn walk(&mut self) {
        enum Step {
            Enter(NodeId, Around),
            LeaveBlock,
            LeaveInline(usize),
        }
        let dom = self.dom;
        let body = Around {
            link: LinkText::Prose,
            in_sup: false,
        };
        let mut steps = vec![Step::Enter(ROOT, body)];
        while let Some(step) = steps.pop() {
            let (n, around) = match step {
                Step::Enter(n, around) => (n, around),
                Step::LeaveBlock => {
                    self.leave_block();
                    continue;
                }
                Step::LeaveInline(place) => {
                    self.leave_place(place);
                    continue;
                }
            };
            let mut inner = around;
            if dom.is_text(n) {
                self.text(dom.text(n), around);
                continue;
            } else if dom.is_element(n) {
                let tag = dom.tag(n);
                if tag == Tag::Head || dom.pruned(n) {
                    if tag.is_embedded_media() {
                        self.see_object();
                    }
                    continue;
                }
                let is_empty = dom.self_closed(n) || tag.is_void();
                if tag.is_block_level() && !is_empty {
                    self.enter_block(n, tag);
                    steps.push(Step::LeaveBlock);
                } else {
                    if tag.is_block_level() {
                        self.finish_run();
                    }
                    let place = self.note_place(n);
                    self.inline(n, tag, is_empty, around, &mut inner);
                    match place {
                        Some(place) if is_empty => self.leave_place(place),
                        Some(place) => steps.push(Step::LeaveInline(place)),
                        None => {}
                    }
                }
                if is_empty {
                    continue;
                }
            } else if n != ROOT {
                continue;
            }
            let first = steps.len();
            steps.extend(dom.children(n).map(|c| Step::Enter(c, inner)));
            steps[first..].reverse();
        }
        self.finish_run();
    }

    /// Opens the place of element `n` when it has an id. Returns its index in `places`.
    fn note_place(&mut self, n: NodeId) -> Option<usize> {
        let place = self.places.len();
        let mut has_id = false;
        for id in anchor_ids(self.dom, n) {
            has_id = true;
            self.place_of.entry(id).or_insert(place);
        }
        has_id.then(|| {
            self.places.push((n, Place::default()));
            self.open_places.push(OpenPlace {
                place,
                objects_before: self.objects,
            });
            place
        })
    }

    /// Text came in the current run, on the citing link `link` if any. It is what the elements
    /// that wait for text name, so each of them is settled once.
    fn name_text(&mut self, link: Option<NodeId>) {
        let run = Some(self.runs_before);
        let open = self.open_places.drain(..).map(|open| open.place);
        for place in open.chain(self.empty_places.drain(..)) {
            self.places[place].1 = Place { run, link };
        }
        self.last_text_run = run;
        self.follows_text = true;
    }

    /// Settles the empty elements on the text of the current run right before them.
    fn name_text_before(&mut self) {
        for place in self.empty_places.drain(..) {
            self.places[place].1.run = Some(self.runs_before);
        }
    }

    /// Something to see that is not text came, such as a picture. The empty elements before it name
    /// the text on their other side, or nothing.
    fn see_object(&mut self) {
        if self.follows_text {
            self.name_text_before();
        }
        self.empty_places.clear();
        self.follows_text = false;
        self.objects = self.objects.saturating_add(1);
    }

    /// Closes the place of an element with an id.
    fn leave_place(&mut self, place: usize) {
        if let Some(open) = self.open_places.pop_if(|open| open.place == place) {
            if open.objects_before == self.objects {
                self.empty_places.push(place);
            }
        } else if self.places[place].1.run != self.last_text_run {
            self.places[place].1.run = None;
        }
    }

    fn enter_block(&mut self, n: NodeId, tag: Tag) {
        let dom = self.dom;
        self.finish_run();
        let own_id = dom.attr(n, "id").filter(|id| !id.is_empty());
        let place = self.note_place(n);
        let parent = self.blocks.last();
        let is_container = |b: &OpenBlock<'_>| dom.marked(b.node, mark::NOTES | mark::NOTE_AREA);
        let in_notes_list =
            parent.is_some_and(|p| p.in_notes_list || dom.marked(p.node, mark::NOTES_LIST));
        self.blocks.push(OpenBlock {
            node: n,
            own_id,
            place,
            ids_before: std::mem::take(&mut self.waiting_ids),
            objects_before: self.objects,
            is_declared: own_id.is_some()
                && (dom.marked(n, mark::NOTE_DEF) || (tag == Tag::Li && in_notes_list)),
            in_notes_container: parent.is_some_and(|p| p.in_notes_container || is_container(p)),
            in_notes_list,
            in_table: parent.is_some_and(|p| p.in_table || dom.tag(p.node) == Tag::Table),
            opening: None,
            returns: Vec::new(),
            runs: 0,
            named_runs: 0,
            has_own_run: false,
            has_body: false,
            bytes: 0,
            is_barred: is_rich_block(tag) || matches!(tag, Tag::Svg | Tag::Figure),
            is_rich: matches!(tag, Tag::Table | Tag::Pre),
            first_found: self.found.len(),
        });
        if matches!(tag, Tag::Svg | Tag::Table) {
            self.see_object();
        }
    }

    /// An inline element, or an empty one.
    fn inline(&mut self, n: NodeId, tag: Tag, is_empty: bool, around: Around, inner: &mut Around) {
        let dom = self.dom;
        for id in anchor_ids(dom, n) {
            match &mut self.run {
                Some(run) if run.has_body => push_id(&mut run.late_ids, id),
                Some(run) => push_id(&mut run.ids, id),
                None => push_id(&mut self.waiting_ids, id),
            }
        }
        match tag {
            // A picture on a marked link goes with that link, as it does in the text.
            Tag::Img | Tag::Image if around.link != LinkText::Marker => {
                self.see_object();
                if let Some(block) = self.blocks.last_mut() {
                    block.is_rich = true;
                }
            }
            Tag::Hr | Tag::Embed | Tag::Input => self.see_object(),
            Tag::Other if matches!(dom.name(n), "canvas" | "math") => self.see_object(),
            Tag::Br => {
                if let Some(run) = &mut self.run {
                    run.ends_with_space = true;
                    run.in_word = false;
                }
            }
            Tag::Sup => inner.in_sup = true,
            Tag::A if !is_empty && around.link == LinkText::Prose => {
                if let Some(href) = dom.attr(n, "href") {
                    inner.link = self.link(n, href.trim(), around.in_sup);
                }
            }
            _ => {}
        }
    }

    /// Reads a link as a citation, a link back to one, or neither.
    fn link(&mut self, n: NodeId, href: &'d str, in_sup: bool) -> LinkText {
        let dom = self.dom;
        if is_external_href(href) || dom.open_at_eof(n) {
            return LinkText::Link;
        }
        // A marker names its target. A return sign that names only a file still says that its block
        // is a note, though not which reference it goes back to.
        let is_marker = href.contains('#') && reference_marker(dom, n, in_sup).is_some();
        let (text, has_sup) = plain_anchor_marker(dom, n).unwrap_or_default();
        let in_sup = in_sup || has_sup;
        let is_return = dom.marked(n, mark::BACKLINK) || is_return_text(&text);
        let is_noteref = dom.marked(n, mark::NOTEREF);
        let position = self.runs_before;
        if !is_marker && !is_return && !is_noteref {
            return LinkText::Link;
        }
        let waiting_ids = &mut self.waiting_ids;
        let run = self.run.get_or_insert_with(|| Run {
            ids: std::mem::take(waiting_ids),
            ..Run::default()
        });
        if is_return && !is_noteref {
            let back = MaybeBack {
                node: n,
                href,
                label: None,
            };
            // The number of the note may stand before the sign: `1. ↩ Text`.
            let starts_run = run.words == 0 || looks_like_plain_footnote_marker(&run.head, false);
            if run.lead.is_none() && starts_run && !run.has_body {
                run.lead = Some(back);
            } else if run.returns.len() < MAX_RETURN_LINKS {
                run.returns.push(back);
            }
            return LinkText::Marker;
        }
        if run.words == 0 && run.lead.is_none() && is_marker && !is_noteref {
            let label = marker_key(&text);
            run.lead = Some(MaybeBack {
                node: n,
                href,
                label: Some(label.clone()),
            });
            if in_sup {
                self.links.push(CitingLink {
                    node: n,
                    href,
                    citing: Citing {
                        run: position,
                        citation: Some(Citation {
                            label,
                            standing: Standing::Loose,
                        }),
                    },
                });
            }
            return LinkText::Marker;
        }
        if !is_noteref && run.words == 0 {
            return LinkText::Link;
        }
        let is_bare = text.trim().chars().all(char::is_alphanumeric);
        let standing = if !is_bare || in_sup || !run.ends_with_space || run.follows_citation {
            Standing::Attached
        } else if run.words < 2 {
            Standing::Loose
        } else {
            Standing::Apart
        };
        run.follows_citation = is_noteref || standing == Standing::Attached;
        run.ends_with_space = false;
        self.name_text(Some(n));
        self.links.push(CitingLink {
            node: n,
            href,
            citing: Citing {
                run: position,
                citation: (!is_noteref).then(|| Citation {
                    label: marker_key(&text),
                    standing,
                }),
            },
        });
        LinkText::Marker
    }

    fn text(&mut self, text: &'d str, around: Around) {
        let is_blank = text.trim().is_empty();
        if self.run.is_none() {
            if is_blank {
                return;
            }
            self.run = Some(Run {
                ids: std::mem::take(&mut self.waiting_ids),
                ..Run::default()
            });
        }
        if !is_blank {
            self.name_text(None);
        }
        let Some(run) = &mut self.run else {
            return;
        };
        run.bytes += text.len();
        if !is_blank {
            run.late_ids.clear();
        }
        if run.in_sup && !around.in_sup {
            // `<sup>1</sup>Text` starts with the marker `1`.
            super::head::push_bounded_utf8(&mut run.head, " ", MAX_NOTEREF_LABEL_BYTES);
        }
        run.in_sup = around.in_sup;
        super::head::push_bounded_utf8(&mut run.head, text, MAX_NOTEREF_LABEL_BYTES);
        if around.link == LinkText::Marker {
            return;
        }
        let has_letter = text.chars().any(char::is_alphabetic);
        run.has_body |= has_letter;
        if has_letter || text.chars().any(char::is_alphanumeric) {
            run.returns.clear();
        }
        if around.link == LinkText::Link {
            run.follows_citation = false;
            run.in_word = false;
            run.ends_with_space = false;
            return;
        }
        for c in text.chars() {
            let is_word = c.is_alphanumeric();
            if is_word && !run.in_word {
                run.words = run.words.saturating_add(1);
            }
            run.in_word = is_word;
            run.follows_citation &= c.is_whitespace() || matches!(c, ',' | ';' | '-' | '–');
        }
        if let Some(last) = text.chars().next_back() {
            run.ends_with_space = last.is_whitespace();
        }
    }

    /// Ends the current run and gives it to the block it is in.
    fn finish_run(&mut self) {
        let Some(run) = self.run.take() else {
            return;
        };
        if std::mem::take(&mut self.follows_text) {
            self.name_text_before();
        }
        let position = self.runs_before;
        self.runs_before = self.runs_before.saturating_add(1);
        self.waiting_ids = run.late_ids;
        let Some(block) = self.blocks.last_mut() else {
            return;
        };
        block.runs += 1;
        block.named_runs += u32::from(!run.ids.is_empty());
        block.has_own_run = true;
        block.has_body |= run.has_body;
        block.bytes = block.bytes.saturating_add(run.bytes);
        block.returns = run.returns;
        // A return link on a line of its own can end the note as well as start it.
        if !run.has_body {
            block
                .returns
                .extend(run.lead.iter().filter(|l| l.label.is_none()).cloned());
        }
        if block.opening.is_none() {
            block.opening = Some(Opening {
                ids: run.ids,
                lead: run.lead,
                head: run.head,
                run: position,
                in_notes_section: self.notes_level.is_some(),
            });
        }
    }

    fn leave_block(&mut self) {
        self.finish_run();
        let Some(mut block) = self.blocks.pop() else {
            return;
        };
        let tag = self.dom.tag(block.node);
        if let Some(place) = block.place {
            self.leave_place(place);
            // The id of a page or a chapter does not say which text it means.
            if matches!(
                tag,
                Tag::Html | Tag::Body | Tag::Main | Tag::Section | Tag::Article
            ) {
                self.empty_places.retain(|&empty| empty != place);
                self.places[place].1.run = None;
            }
        }
        if let Some(opening) = &mut block.opening {
            let had_ids = !opening.ids.is_empty();
            let own = block.own_id.into_iter();
            let mut ids: Vec<&'d str> = own.chain(opening.ids.drain(..)).collect();
            ids.extend(block.ids_before.iter().rev());
            ids.truncate(MAX_NOTE_IDS);
            opening.ids = ids;
            block.named_runs += u32::from(!had_ids && !opening.ids.is_empty());
        } else if block.objects_before != self.objects {
            // The anchors in it and right before it name what it shows.
            self.waiting_ids.clear();
        } else {
            // An empty block holds nothing but anchors for the text after it.
            block.ids_before.append(&mut self.waiting_ids);
            self.waiting_ids = std::mem::take(&mut block.ids_before);
            let excess = self.waiting_ids.len().saturating_sub(MAX_NOTE_IDS);
            self.waiting_ids.drain(..excess);
        }
        self.track_notes_section(&block, tag);
        self.find_note(&mut block, tag);
        let Some(parent) = self.blocks.last_mut() else {
            return;
        };
        parent.is_barred |= block.is_barred;
        parent.is_rich |= block.is_rich || (tag.heading_level().is_some() && block.runs > 0);
        if block.runs > 0 {
            parent.runs += block.runs;
            parent.named_runs += block.named_runs;
            parent.has_body |= block.has_body;
            parent.bytes = parent.bytes.saturating_add(block.bytes);
            parent.returns = block.returns;
            if parent.opening.is_none() {
                parent.opening = block.opening;
            }
        }
    }

    /// A "Notes" heading starts a notes section, which lasts until a heading of its level or
    /// above. Converted books often write their headings as plain paragraphs.
    fn track_notes_section(&mut self, block: &OpenBlock<'_>, tag: Tag) {
        let is_title = block.runs == 1
            && block
                .opening
                .as_ref()
                .is_some_and(|o| o.head.len() == block.bytes && is_notes_title(&o.head));
        match tag.heading_level() {
            Some(level) if is_title => self.notes_level = Some(level),
            Some(level) if self.notes_level.is_some_and(|open| level <= open) => {
                self.notes_level = None;
            }
            None if is_title && self.notes_level.is_none() => self.notes_level = Some(7),
            _ => {}
        }
    }

    /// Records `block` as a note when something proves it one, in place of the notes inside it.
    fn find_note(&mut self, block: &mut OpenBlock<'d>, tag: Tag) {
        let dom = self.dom;
        let n = block.node;
        if block.is_declared {
            // An element without content defines nothing, and leaves its id to the next one.
            if block.opening.is_none() && !block.is_rich {
                return;
            }
            let opening = block.opening.as_ref();
            let ids = opening.map_or_else(
                || block.own_id.into_iter().collect(),
                |opening| opening.ids.clone(),
            );
            let run = opening.map_or(self.runs_before, |opening| opening.run);
            self.record(block, ids, None, run, Proof::Declared);
            return;
        }
        let Some(opening) = &block.opening else {
            return;
        };
        if !matches!(tag, Tag::P | Tag::Li | Tag::Div | Tag::Aside | Tag::Section)
            || block.in_table
            || (block.is_barred && !block.is_rich)
            || block.named_runs > 1
            || !block.has_body
            || block.bytes > MAX_INFERRED_NOTE_BYTES
            || opening.ids.is_empty()
            || !dom.closed_by_end_tag(n)
            || dom.marked(n, mark::NOTES | mark::NOTE_AREA)
            || self.found[block.first_found..]
                .iter()
                .any(|f| matches!(f.proof, Proof::Declared))
        {
            return;
        }
        let lead_label = opening.lead.as_ref().and_then(|lead| lead.label.clone());
        let marker = lead_label.or_else(|| decorated_marker(&opening.head));
        let has_backlink = opening.lead.is_some() || !block.returns.is_empty();
        let is_line = block.runs == 1 || tag == Tag::Li;
        // A plain wrapper around one paragraph is not the note: the paragraph is.
        let is_the_block = matches!(tag, Tag::P | Tag::Li)
            || block.has_own_run
            || block.own_id.is_some()
            || !block.ids_before.is_empty();
        let holds_styled = self.found[block.first_found..]
            .iter()
            .any(|f| matches!(f.proof, Proof::Styled));
        let is_styled = dom.marked(n, mark::NOTE_DEF | mark::NOTE_CLASS)
            || (block.in_notes_container && (is_line || marker.is_some() || has_backlink))
            || (holds_styled && is_line && is_the_block);
        let (ids, run) = (opening.ids.clone(), opening.run);
        if is_styled {
            // The picture of a wrapper can stay without the note inside it.
            if !(block.is_rich && holds_styled) {
                self.record(block, ids, marker, run, Proof::Styled);
            }
            return;
        }
        if !is_line || !is_the_block || holds_styled || !(has_backlink || opening.in_notes_section)
        {
            return;
        }
        let head = opening.in_notes_section.then(|| collapse_ws(&opening.head));
        self.record(block, ids, marker, run, Proof::Linked { head });
    }

    fn record(
        &mut self,
        block: &OpenBlock<'d>,
        ids: Vec<&'d str>,
        marker: Option<String>,
        run: u32,
        proof: Proof,
    ) {
        let lead = block.opening.as_ref().and_then(|o| o.lead.as_ref());
        let backs = lead.into_iter().chain(&block.returns).cloned().collect();
        // A note takes in the notes inside it. A rich one stays, and leaves them alone.
        if !block.is_rich {
            self.found.truncate(block.first_found);
        }
        self.found.push(Found {
            node: block.node,
            ids,
            marker,
            run,
            proof,
            backs,
            is_rich: block.is_rich,
        });
    }

    /// Decides which element each id names, matches the blocks that only their links prove with
    /// the links that cite them, and keeps those that a reference in another file may still cite.
    fn settle(
        self,
        base: DocBase<'_>,
        budget: &mut ImportContentBudget,
    ) -> Result<NoteLinks, ImportError> {
        let Self {
            dom,
            found,
            links,
            places,
            place_of,
            ..
        } = self;
        let ids = found.iter().flat_map(|f| &f.ids);
        let mut index = CiteIndex::new(ids.copied());
        for link in &links {
            if link.href.contains('#')
                && let Some(LinkTarget::Here(fragment)) = link_target(link.href, base, budget)?
            {
                index.add(link, fragment);
            }
        }

        let mut owners = Owners::default();
        let is_linked = |f: &Found<'_>| matches!(f.proof, Proof::Linked { .. });
        for (i, f) in found.iter().enumerate().filter(|(_, f)| !is_linked(f)) {
            owners.claim(f.ids[0], i);
        }
        for (i, f) in found.iter().enumerate() {
            owners.claim_others(f, i);
        }
        // Where each link back leads, by note. Only the links of a block that may be a note are
        // read, so a repeated id costs no more than its text.
        let mut backs_of: BTreeMap<usize, Vec<Lead>> = BTreeMap::new();
        let mut waiting = Vec::new();
        for (i, f) in found.iter().enumerate() {
            let is_open = match &f.proof {
                Proof::Linked { .. } => !owners.is_taken(f.ids[0]),
                _ => owners.owns(f.ids[0], i),
            };
            if !is_open {
                continue;
            }
            let mut leads = Vec::with_capacity(f.backs.len());
            for back in &f.backs {
                let target = link_target(back.href, base, budget)?;
                leads.push(match target {
                    Some(LinkTarget::Here(fragment)) => {
                        let place = find_by_fragment(fragment, |id| place_of.get(id).copied());
                        place.map_or(Lead::Nowhere, |p| Lead::Place(places[p].1))
                    }
                    Some(LinkTarget::File { path, fragment })
                        if (1..=MAX_IMPORT_PATH_BYTES).contains(&fragment.len()) =>
                    {
                        Lead::Other(Backlink {
                            path,
                            fragment: fragment.to_string(),
                            label: back.label.clone(),
                        })
                    }
                    _ => Lead::Nowhere,
                });
            }
            if let Proof::Linked { head } = &f.proof {
                let free = || f.ids.iter().filter(|id| !owners.is_taken(id));
                let is_proven = f.backs.iter().zip(&leads).any(|(back, lead)| {
                    matches!(lead, Lead::Place(place)
                        if free().any(|id| index.proves(id, *place, back.label.as_deref(), f.run)))
                }) || head
                    .as_deref()
                    .is_some_and(|head| free().any(|id| index.answers_head(id, head, f.run)));
                if is_proven {
                    owners.claim(f.ids[0], i);
                    owners.claim_others(f, i);
                } else if head.is_some() || leads.iter().any(|lead| matches!(lead, Lead::Other(_)))
                {
                    waiting.push(i);
                } else {
                    continue;
                }
            }
            backs_of.insert(i, leads);
        }
        let proven_here = owners.notes.clone();
        for i in waiting {
            owners.claim(found[i].ids[0], i);
            owners.claim_others(&found[i], i);
        }

        let mut out = NoteLinks {
            places,
            ..NoteLinks::default()
        };
        let mut leading = HashSet::new();
        for (i, f) in found.iter().enumerate() {
            if !owners.notes.contains(&i) {
                continue;
            }
            let own_ids = || f.ids.iter().filter(|id| owners.owns(id, i));
            for id in own_ids() {
                budget.add_text_bytes(id.len())?;
                out.names.insert((*id).to_string(), f.node);
            }
            let is_waiting = !proven_here.contains(&i);
            let mut backlinks = Vec::new();
            for (back, lead) in f.backs.iter().zip(backs_of.remove(&i).unwrap_or_default()) {
                let label = back.label.as_deref();
                let backlink = match lead {
                    Lead::Nowhere => continue,
                    Lead::Place(place)
                        if !own_ids().any(|id| index.is_around(id, place, label, f.run)) =>
                    {
                        continue;
                    }
                    Lead::Place(_) => None,
                    Lead::Other(link) => {
                        backlinks.push(link);
                        Some(backlinks.len() as u32 - 1)
                    }
                };
                if !is_waiting {
                    leading.insert(back.node);
                }
                out.backs.insert(
                    back.node,
                    Back {
                        is_marker: back.label.is_some(),
                        backlink,
                    },
                );
            }
            let evidence = match &f.proof {
                Proof::Declared => Evidence::Markup,
                // Marked as a note, with its id on an element inside it.
                Proof::Styled if dom.marked(f.node, mark::NOTE_DEF) => Evidence::Markup,
                Proof::Linked { head } if is_waiting => Evidence::Unproven { head: head.clone() },
                Proof::Styled | Proof::Linked { .. } => Evidence::Inferred,
            };
            let proof = NoteProof {
                evidence,
                backlinks,
            };
            if f.is_rich {
                out.rich.insert(f.node, proof);
            } else {
                let marker = f.marker.clone();
                out.blocks.insert(f.node, NoteBlock { marker, proof });
            }
        }
        for link in links {
            // The link back that opens a note cites nothing. The one that opens a block no
            // reference proved yet may.
            if !leading.contains(&link.node) {
                out.citations.insert(link.node, link.citing);
            }
        }
        Ok(out)
    }
}

/// Which note each id names, as indices into `Survey::found`. A claim never takes an id from the
/// note that has it.
#[derive(Default)]
struct Owners<'d> {
    by_id: BTreeMap<&'d str, usize>,
    /// The blocks that own the first of their ids, which makes them the notes.
    notes: BTreeSet<usize>,
}

impl<'d> Owners<'d> {
    /// Makes block `i` a note under `id`, the first of its ids, when that is free.
    fn claim(&mut self, id: &'d str, i: usize) {
        if let Entry::Vacant(slot) = self.by_id.entry(id) {
            slot.insert(i);
            self.notes.insert(i);
        }
    }

    /// Gives note `i` those of its other ids that are free.
    fn claim_others(&mut self, note: &Found<'d>, i: usize) {
        if self.notes.contains(&i) {
            for id in &note.ids[1..] {
                self.by_id.entry(id).or_insert(i);
            }
        }
    }

    fn is_taken(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    fn owns(&self, id: &str, i: usize) -> bool {
        self.by_id.get(id) == Some(&i)
    }
}

/// Where a link of a note leads.
enum Lead {
    /// Out of the book, to an id that no element has, or to a file and none of its elements.
    Nowhere,
    Place(Place),
    Other(Backlink),
}

/// The links of a document that cite the blocks in it, looked up by the id they name and the run
/// they stand in, so that however many blocks share an id, each finds its reference without a
/// scan of them all.
struct CiteIndex<'d> {
    ids: BTreeMap<&'d str, u32>,
    runs: BTreeMap<(u32, u32), RunCites<'d>>,
    /// The first run with each marker that may answer a block under a "Notes" heading.
    first_marker: BTreeMap<(u32, &'d str), u32>,
    first_noteref: BTreeMap<u32, u32>,
    apart: HashMap<NodeId, (u32, &'d str)>,
}

/// The citing links to one id in one run of text.
#[derive(Default)]
struct RunCites<'d> {
    has_noteref: bool,
    labels: BTreeSet<&'d str>,
    /// The labels of the links that stand as `Standing::Attached`.
    attached: BTreeSet<&'d str>,
}

impl<'d> CiteIndex<'d> {
    /// An index of the links to `ids`.
    fn new(ids: impl Iterator<Item = &'d str>) -> Self {
        let mut by_id = BTreeMap::new();
        for id in ids {
            let next = by_id.len() as u32;
            by_id.entry(id).or_insert(next);
        }
        Self {
            ids: by_id,
            runs: BTreeMap::new(),
            first_marker: BTreeMap::new(),
            first_noteref: BTreeMap::new(),
            apart: HashMap::new(),
        }
    }

    fn add(&mut self, link: &'d CitingLink<'_>, fragment: &str) {
        let Some(id) = find_by_fragment(fragment, |id| self.ids.get(id).copied()) else {
            return;
        };
        let run = link.citing.run;
        let cites = self.runs.entry((id, run)).or_default();
        let Some(citation) = &link.citing.citation else {
            cites.has_noteref = true;
            self.first_noteref.entry(id).or_insert(run);
            return;
        };
        let label = citation.label.as_str();
        cites.labels.insert(label);
        match citation.standing {
            Standing::Attached => {
                cites.attached.insert(label);
            }
            Standing::Apart => {
                self.apart.insert(link.node, (id, label));
            }
            Standing::Loose => return,
        }
        self.first_marker.entry((id, label)).or_insert(run);
    }

    /// The links to `id` in the run at `place`, when that is not `note_run`.
    fn cites_at(&self, id: &str, place: Place, note_run: u32) -> Option<(u32, u32, &RunCites<'d>)> {
        let run = place.run.filter(|&run| run != note_run)?;
        let id = *self.ids.get(id)?;
        self.runs.get(&(id, run)).map(|cites| (id, run, cites))
    }

    /// Whether `place` is in the text around a link to `id` with the text `label`.
    fn is_around(&self, id: &str, place: Place, label: Option<&str>, note_run: u32) -> bool {
        self.cites_at(id, place, note_run)
            .is_some_and(|(.., cites)| {
                cites.has_noteref || label.is_none_or(|label| cites.labels.contains(label))
            })
    }

    /// Whether a link back to `place` with the text `label` answers a link to `id` that stands
    /// before the block at `note_run`, as `Citation::answers` decides it for one link.
    fn proves(&self, id: &str, place: Place, label: Option<&str>, note_run: u32) -> bool {
        let Some((id, run, cites)) = self.cites_at(id, place, note_run) else {
            return false;
        };
        let is_attached = match label {
            None => !cites.attached.is_empty(),
            Some(label) => cites.attached.contains(label),
        };
        let is_named = || {
            let link = place.link.and_then(|node| self.apart.get(&node));
            link.is_some_and(|&(cited, text)| {
                cited == id && label.is_none_or(|label| label == text)
            })
        };
        run < note_run && (cites.has_noteref || is_attached || is_named())
    }

    /// Whether a block that starts with `head` under a "Notes" heading answers a link to `id`
    /// that stands before it. Only the markers `head` can start with are looked up.
    fn answers_head(&self, id: &str, head: &str, note_run: u32) -> bool {
        let Some(&id) = self.ids.get(id) else {
            return false;
        };
        let is_before = |run: Option<&u32>| run.is_some_and(|&run| run < note_run);
        if is_before(self.first_noteref.get(&id)) {
            return true;
        }
        let head = head.to_lowercase();
        let body = head.trim_start().trim_start_matches(['[', '(']);
        body.char_indices()
            .map(|(i, c)| &body[..i + c.len_utf8()])
            .any(|marker| {
                is_before(self.first_marker.get(&(id, marker)))
                    && match_marker(&head, marker).is_some()
            })
    }
}
