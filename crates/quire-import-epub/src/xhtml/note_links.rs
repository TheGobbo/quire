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
//! The reference to a linked note can be in another file, so `LinkProof` keeps what it must match
//! until that file is lowered. No heading, table, image, or preformatted text ever becomes part of a
//! note that only its class or links prove, and neither does an element without its own end tag.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportContentBudget, MAX_IMPORT_PATH_BYTES};
use quire_core::importer::postprocess::{collapse_inline_ws, collapse_ws};
use quire_core::importer::zip_io::resolve_href;
use quire_core::policy::MAX_INFERRED_NOTE_BYTES;

use super::dom::{Dom, NodeId, ROOT};
use super::footnotes::{
    MAX_NOTEREF_LABEL_BYTES, is_external_href, looks_like_plain_footnote_marker, marker_core,
    match_marker, same_file_fragment,
};
use super::ruby::is_ruby_root;
use super::tags::{Tag, TagKind, mark};

/// The most ids one note answers to, nearest to its text first: its own, those at its start, and
/// those of the empty anchors before it.
const MAX_NOTE_IDS: usize = 12;
/// The most return links kept for one note; a note cited many times has one for each.
const MAX_RETURN_LINKS: usize = 32;

/// The note blocks of one document and the links that cite notes.
#[derive(Default)]
pub(super) struct NoteLinks {
    pub(super) blocks: HashMap<NodeId, NoteBlock>,
    /// The id each note is indexed under, by every other id that names it.
    pub(super) aliases: BTreeMap<String, String>,
    pub(super) citations: HashMap<NodeId, Citation>,
    /// Links at the start or end of a note that only lead back to its reference (`↩`, `Back`).
    pub(super) return_links: HashSet<NodeId>,
}

/// A block that is a note.
pub(super) struct NoteBlock {
    /// The id the note is indexed under.
    pub(super) id: String,
    /// The marker the note starts with, as `marker_key` reduces it. A reference with another
    /// label does not cite this note. `None` for a declared note, and when the first word may
    /// be text.
    pub(super) marker: Option<String>,
    /// What a reference in another file must match, when nothing else proves the note.
    pub(super) unproven: Option<LinkProof>,
}

/// A link in running text whose text reads as a note marker.
pub(super) struct Citation {
    /// The marker, as `marker_key` reduces it.
    pub(super) label: String,
    standing: Standing,
}

/// How surely a citing link is a note marker, which decides what it proves about a linked note.
/// Any of them can cite a note that is proven otherwise.
enum Standing {
    /// Raised, a symbol, in brackets, or right after a word.
    Attached,
    /// A bare number after a space, which can also count chapters or pages. The link back must
    /// name the link itself, by one of these ids on it or right before it.
    Apart(Vec<String>),
    /// A bare number after a single word, as in `Chapter 1`. It proves nothing.
    Label,
}

/// The links back to its reference, or the place under a "Notes" heading, that make a block a
/// note.
#[derive(Clone)]
pub(super) struct LinkProof {
    backlinks: Vec<Backlink>,
    /// The start of the text, when the block is under a "Notes" heading.
    head: Option<String>,
}

/// A link from a note to another file.
#[derive(Clone)]
struct Backlink {
    path: String,
    fragment: String,
    /// The marker that is its text. `None` for a return sign or word.
    label: Option<String>,
}

impl LinkProof {
    /// Whether a reference in the file `source` proves the note. `citation` is `None` for an
    /// explicit `noteref`, whose text may be anything.
    pub(super) fn holds_for(&self, source: &str, citation: Option<&Citation>) -> bool {
        self.backlinks.iter().any(|back| {
            back.path == source && answers_link(citation, &back.fragment, back.label.as_deref())
        }) || answers_heading(citation, self.head.as_deref())
    }
}

/// Whether a link back to `fragment` with the text `label` answers `citation`.
fn answers_link(citation: Option<&Citation>, fragment: &str, label: Option<&str>) -> bool {
    let Some(citation) = citation else {
        return true;
    };
    let is_named = match &citation.standing {
        Standing::Attached => true,
        Standing::Apart(ids) => ids.iter().any(|id| id == fragment),
        Standing::Label => false,
    };
    is_named && label.is_none_or(|label| label == citation.label)
}

/// Whether a block under a "Notes" heading that starts with `head` answers `citation`.
fn answers_heading(citation: Option<&Citation>, head: Option<&str>) -> bool {
    match (head, citation) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(head), Some(citation)) => {
            !matches!(citation.standing, Standing::Label)
                && match_marker(&head.to_lowercase(), &citation.label).is_some()
        }
    }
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
fn is_return_text(raw: &str) -> bool {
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
pub(super) fn plain_anchor_marker(dom: &Dom, n: NodeId) -> Option<(String, bool)> {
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

/// Reads the note blocks of `dom` and the links that cite notes, in time linear in the document.
pub(super) fn survey(
    dom: &Dom,
    source_path: &str,
    file_dir: &str,
    budget: &mut ImportContentBudget,
) -> Result<NoteLinks, ImportError> {
    let mut survey = Survey {
        dom,
        blocks: Vec::new(),
        run: None,
        runs_before: 0,
        waiting_ids: Vec::new(),
        id_runs: BTreeMap::new(),
        found: Vec::new(),
        links: Vec::new(),
        notes_level: document_title(dom)
            .is_some_and(|t| is_notes_title(&t))
            .then_some(0),
    };
    survey.walk();
    survey.settle(source_path, file_dir, budget)
}

fn document_title(dom: &Dom) -> Option<String> {
    let title = dom.elements().find(|&n| dom.tag(n) == Tag::Title)?;
    let mut text = String::new();
    for c in dom.children(title).filter(|&c| dom.is_text(c)) {
        super::head::push_bounded_utf8(&mut text, dom.text(c), MAX_NOTEREF_LABEL_BYTES);
    }
    Some(text)
}

/// A link that may lead back from a note to its reference.
#[derive(Clone)]
struct Back<'d> {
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
    lead: Option<Back<'d>>,
    /// Return links with no word after them.
    returns: Vec<Back<'d>>,
    /// It holds a letter outside `lead` and `returns`.
    has_body: bool,
    bytes: usize,
}

/// How a block starts: its first run of text.
struct Opening<'d> {
    ids: Vec<&'d str>,
    lead: Option<Back<'d>>,
    head: String,
    /// The position of the run in the document.
    run: u32,
    in_notes_section: bool,
}

/// An open block-level element.
struct OpenBlock<'d> {
    node: NodeId,
    own_id: Option<&'d str>,
    /// Ids of the empty anchors right before it.
    ids_before: Vec<&'d str>,
    /// The document's markup makes it a note, and it has an id of its own.
    is_declared: bool,
    in_notes_container: bool,
    /// Inside an HTML footnotes list, whose `<li id>` items are declared notes.
    in_notes_list: bool,
    in_table: bool,
    opening: Option<Opening<'d>>,
    returns: Vec<Back<'d>>,
    runs: u32,
    /// Runs with an id before their text.
    named_runs: u32,
    /// Some run is directly in the element rather than in a block inside it.
    has_own_run: bool,
    has_body: bool,
    bytes: usize,
    /// It holds a heading, a table, an image, or preformatted text.
    is_barred: bool,
    /// Where the notes found inside it start in `Survey::found`.
    first_found: usize,
}

enum Proof<'d> {
    Declared,
    Styled,
    Linked {
        backlinks: Vec<Back<'d>>,
        head: Option<String>,
    },
}

struct Found<'d> {
    node: NodeId,
    ids: Vec<&'d str>,
    marker: Option<String>,
    run: u32,
    proof: Proof<'d>,
    /// The links in it that only lead back.
    return_links: Vec<NodeId>,
}

struct CitingLink<'d> {
    node: NodeId,
    href: &'d str,
    run: u32,
    /// `None` for an explicit `noteref`.
    citation: Option<Citation>,
}

struct Survey<'d> {
    dom: &'d Dom,
    blocks: Vec<OpenBlock<'d>>,
    run: Option<Run<'d>>,
    /// Finished runs, which is the position of the current run or the next one.
    runs_before: u32,
    /// Ids with no text after them yet.
    waiting_ids: Vec<&'d str>,
    /// The run each id is in, or right before.
    id_runs: BTreeMap<&'d str, u32>,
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
struct Place {
    link: LinkText,
    in_sup: bool,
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
            Enter(NodeId, Place),
            Leave,
        }
        let dom = self.dom;
        let body = Place {
            link: LinkText::Prose,
            in_sup: false,
        };
        let mut steps = vec![Step::Enter(ROOT, body)];
        while let Some(step) = steps.pop() {
            let (n, place) = match step {
                Step::Enter(n, place) => (n, place),
                Step::Leave => {
                    self.leave_block();
                    continue;
                }
            };
            let mut inner = place;
            if dom.is_text(n) {
                self.text(dom.text(n), place);
                continue;
            } else if dom.is_element(n) {
                let tag = dom.tag(n);
                if tag == Tag::Head || dom.pruned(n) {
                    continue;
                }
                let is_empty = dom.self_closed(n) || tag.is_void();
                if tag.is_block_level() && !is_empty {
                    self.enter_block(n, tag);
                    steps.push(Step::Leave);
                } else {
                    if tag.is_block_level() {
                        self.finish_run();
                    }
                    self.inline(n, tag, is_empty, place, &mut inner);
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

    fn enter_block(&mut self, n: NodeId, tag: Tag) {
        let dom = self.dom;
        self.finish_run();
        let own_id = dom.attr(n, "id").filter(|id| !id.is_empty());
        if let Some(id) = own_id {
            self.id_runs.entry(id).or_insert(self.runs_before);
        }
        let parent = self.blocks.last();
        let is_container = |b: &OpenBlock<'_>| dom.marked(b.node, mark::NOTES | mark::NOTE_AREA);
        let in_notes_list =
            parent.is_some_and(|p| p.in_notes_list || dom.marked(p.node, mark::NOTES_LIST));
        self.blocks.push(OpenBlock {
            node: n,
            own_id,
            ids_before: std::mem::take(&mut self.waiting_ids),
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
            is_barred: tag.heading_level().is_some()
                || matches!(tag, Tag::Table | Tag::Pre | Tag::Svg | Tag::Figure),
            first_found: self.found.len(),
        });
    }

    /// An inline element, or an empty one.
    fn inline(&mut self, n: NodeId, tag: Tag, is_empty: bool, place: Place, inner: &mut Place) {
        let dom = self.dom;
        let name = (tag == Tag::A).then(|| dom.attr(n, "name")).flatten();
        for id in [dom.attr(n, "id"), name].into_iter().flatten() {
            if id.is_empty() {
                continue;
            }
            self.id_runs.entry(id).or_insert(self.runs_before);
            match &mut self.run {
                Some(run) if run.has_body => push_id(&mut run.late_ids, id),
                Some(run) => push_id(&mut run.ids, id),
                None => push_id(&mut self.waiting_ids, id),
            }
        }
        match tag {
            Tag::Img | Tag::Image => {
                if let Some(block) = self.blocks.last_mut() {
                    block.is_barred = true;
                }
            }
            Tag::Br => {
                if let Some(run) = &mut self.run {
                    run.ends_with_space = true;
                    run.in_word = false;
                }
            }
            Tag::Sup => inner.in_sup = true,
            Tag::A if !is_empty && place.link == LinkText::Prose => {
                if let Some(href) = dom.attr(n, "href") {
                    inner.link = self.link(n, href.trim(), place.in_sup);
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
        let marker = plain_anchor_marker(dom, n);
        let (text, has_sup) = marker.unwrap_or_default();
        let in_sup = in_sup || has_sup;
        // A return sign may lead to the file of the reference; a marker names its target.
        let has_target = href.contains('#');
        let is_marker = has_target && looks_like_plain_footnote_marker(&text, in_sup);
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
            let back = Back {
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
            run.lead = Some(Back {
                node: n,
                href,
                label: Some(marker_key(&text)),
            });
            return LinkText::Marker;
        }
        if !is_noteref && run.words == 0 {
            return LinkText::Link;
        }
        let is_bare = text.trim().chars().all(char::is_alphanumeric);
        let standing = if !is_bare || in_sup || !run.ends_with_space || run.follows_citation {
            Standing::Attached
        } else if run.words < 2 {
            Standing::Label
        } else {
            Standing::Apart(run.late_ids.iter().map(|id| (*id).to_string()).collect())
        };
        run.follows_citation = is_noteref || matches!(standing, Standing::Attached);
        run.ends_with_space = false;
        self.links.push(CitingLink {
            node: n,
            href,
            run: position,
            citation: (!is_noteref).then(|| Citation {
                label: marker_key(&text),
                standing,
            }),
        });
        LinkText::Marker
    }

    fn text(&mut self, text: &'d str, place: Place) {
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
        let Some(run) = &mut self.run else {
            return;
        };
        run.bytes += text.len();
        if !is_blank {
            run.late_ids.clear();
        }
        if run.in_sup && !place.in_sup {
            // `<sup>1</sup>Text` starts with the marker `1`.
            super::head::push_bounded_utf8(&mut run.head, " ", MAX_NOTEREF_LABEL_BYTES);
        }
        run.in_sup = place.in_sup;
        super::head::push_bounded_utf8(&mut run.head, text, MAX_NOTEREF_LABEL_BYTES);
        if place.link == LinkText::Marker {
            return;
        }
        let has_letter = text.chars().any(char::is_alphabetic);
        run.has_body |= has_letter;
        if has_letter || text.chars().any(char::is_alphanumeric) {
            run.returns.clear();
        }
        if place.link == LinkText::Link {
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
        if let Some(opening) = &mut block.opening {
            let had_ids = !opening.ids.is_empty();
            let own = block.own_id.into_iter();
            let mut ids: Vec<&'d str> = own.chain(opening.ids.drain(..)).collect();
            ids.extend(block.ids_before.iter().rev());
            ids.truncate(MAX_NOTE_IDS);
            opening.ids = ids;
            block.named_runs += u32::from(!had_ids && !opening.ids.is_empty());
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
            || block.is_barred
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
            self.record(block, ids, marker, run, Proof::Styled);
            return;
        }
        if !is_line || !is_the_block || holds_styled || !(has_backlink || opening.in_notes_section)
        {
            return;
        }
        let head = opening.in_notes_section.then(|| collapse_ws(&opening.head));
        let backlinks = opening.lead.iter().chain(&block.returns).cloned().collect();
        self.record(block, ids, marker, run, Proof::Linked { backlinks, head });
    }

    fn record(
        &mut self,
        block: &OpenBlock<'d>,
        ids: Vec<&'d str>,
        marker: Option<String>,
        run: u32,
        proof: Proof<'d>,
    ) {
        let lead = block.opening.as_ref().and_then(|o| o.lead.as_ref());
        let return_links = lead
            .into_iter()
            .chain(&block.returns)
            .filter(|back| back.label.is_none())
            .map(|back| back.node)
            .collect();
        self.found.truncate(block.first_found);
        self.found.push(Found {
            node: block.node,
            ids,
            marker,
            run,
            proof,
            return_links,
        });
    }

    /// Matches the blocks that only their links prove with the links that cite them, and keeps
    /// the proof of those that a reference in another file may still cite.
    fn settle(
        self,
        source_path: &str,
        file_dir: &str,
        budget: &mut ImportContentBudget,
    ) -> Result<NoteLinks, ImportError> {
        let mut out = NoteLinks::default();
        let primary: BTreeSet<&str> = self.found.iter().map(|f| f.ids[0]).collect();
        let mut name_of: BTreeMap<&str, &str> = BTreeMap::new();
        for f in &self.found {
            for id in &f.ids {
                if *id == f.ids[0] || !primary.contains(id) {
                    name_of.entry(id).or_insert(f.ids[0]);
                }
            }
        }
        let mut cited_by: BTreeMap<&str, Vec<&CitingLink<'_>>> = BTreeMap::new();
        for link in &self.links {
            if let Some(frag) = same_file_fragment(link.href, source_path, file_dir, budget)?
                && let Some(&name) = name_of.get(frag)
            {
                cited_by.entry(name).or_default().push(link);
            }
        }
        for f in &self.found {
            let mut unproven = None;
            if let Proof::Linked { backlinks, head } = &f.proof {
                let citing = cited_by.get(f.ids[0]).map_or(&[][..], Vec::as_slice);
                let mut elsewhere = Vec::new();
                let mut proven = false;
                for back in backlinks {
                    let here = same_file_fragment(back.href, source_path, file_dir, budget)?;
                    if let Some(frag) = here {
                        // The link back leads to the text run of the reference.
                        let target = self.id_runs.get(frag).copied();
                        proven |= citing.iter().any(|link| {
                            Some(link.run) == target
                                && link.run < f.run
                                && answers_link(link.citation.as_ref(), frag, back.label.as_deref())
                        });
                        continue;
                    }
                    let (raw, frag) = back.href.split_once('#').unwrap_or((back.href, ""));
                    if !raw.is_empty() && raw.len() <= MAX_IMPORT_PATH_BYTES * 4 {
                        elsewhere.push(Backlink {
                            path: resolve_href(file_dir, raw),
                            fragment: frag.to_string(),
                            label: back.label.clone(),
                        });
                    }
                }
                proven |= citing.iter().any(|link| {
                    link.run < f.run && answers_heading(link.citation.as_ref(), head.as_deref())
                });
                if !proven {
                    if elsewhere.is_empty() && head.is_none() {
                        continue;
                    }
                    unproven = Some(LinkProof {
                        backlinks: elsewhere,
                        head: head.clone(),
                    });
                }
            }
            for id in &f.ids[1..] {
                if name_of.get(id) == Some(&f.ids[0]) {
                    out.aliases.insert((*id).to_string(), f.ids[0].to_string());
                }
            }
            out.return_links.extend(&f.return_links);
            out.blocks.insert(
                f.node,
                NoteBlock {
                    id: f.ids[0].to_string(),
                    marker: f.marker.clone(),
                    unproven,
                },
            );
        }
        for link in self.links {
            if let Some(citation) = link.citation {
                out.citations.insert(link.node, citation);
            }
        }
        Ok(out)
    }
}
