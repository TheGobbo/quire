//! Tolerant arena DOM for one spine document.
//!
//! One `quick_xml::Reader` pass builds the tree and applies HTML error recovery once:
//!
//! - Void elements never stay open, and an end tag for one is ignored.
//! - A start tag first closes the open elements that its `tags::Close` rule names
//!   (`<p>` ends an open `<p>`, `<li>` an open `<li>`, `<td>` an open cell, and so on).
//!   Content that may never reach the flow leaves the elements around it as they are: a
//!   pruned element closes nothing, and a note definition (an element marked as a note, with
//!   an `id`) closes only a list item before it, a `<ruby>` it stands in, or a note definition
//!   that its own tag rule ends, such as a note `<p>` whose `</p>` the document left out. No
//!   other close rule reaches past an open note definition, except that a list item ends a
//!   note item before it, so a paragraph or block inside a note stays in the note.
//! - An unclosed `<head>` ends at the first start tag that cannot sit in a head, or at the
//!   first non-whitespace text. An element the tag table does not know stays in the head.
//!   Inside it, or inside the head's `<title>` or `<style>`, only body-only elements end the
//!   head, and nothing ends it inside `<script>`, `<noscript>`, or `<template>`. Until body
//!   content starts, a later head element such as `<style>` or `<meta>` reopens it, so its
//!   rules still apply. A `<head>` that opens after `<body>`, or inside pruned content, is
//!   dropped and its children stay where it stood.
//! - A `<ruby>` holds phrasing content only: a block start tag (`<p>`, `<div>`, `<hr/>`, ...)
//!   inside it ends it first. Its own `</ruby>` closes every open ruby, and an ancestor's end
//!   tag closes it like any other inline element.
//! - Inside an element pruned from the flow (`<script>`, `<style>`, a `hidden` element, ...)
//!   a start tag closes nothing. A pruned child of the head (`<title>`, `<style>`,
//!   `<script>`, ...) holds raw text: start tags inside it open nothing, and only its own end
//!   tag closes it. In the body an end tag inside pruned content closes the innermost open
//!   element whatever it names.
//! - An end tag closes the nearest open element of the same name, together with everything
//!   above it, unless a barrier from `Tag::end_barrier` sits between them. An inline end tag
//!   never reaches past a block. A block end tag that finds nothing closes nothing but stays
//!   in the tree as a stray end marker, because the end of a block still ends the paragraph
//!   that is open there. Only lowering reads the markers; `Dom::children` skips them. An
//!   inline end tag that finds nothing leaves no trace. This holds for end tags that outnumber
//!   every open element and for end tags after `</html>`: none of them fails the document.
//! - Formatting (`em`, `i`, `strong`, `b`, `sup`, `sub`, and an `<a>` that links to a file)
//!   that a block boundary or another element's end closes is remembered and reopens, as a
//!   copy without its `id`, at the next visible text or phrasing start tag. Its own end tag
//!   forgets it, and inside a block it holds ends its run, so it does not reopen. At most
//!   `MAX_REOPENED_FORMATTING_PER_NAME` entries share a name, as in HTML's list of active
//!   formatting elements, so the list never outgrows a small constant. A copy holds no
//!   attributes: it names the original it stands for (`Dom::copy_of`), and a pass that needs
//!   the original's attributes for a copy reads them once per original, so every copy costs
//!   constant room and constant work however long those attributes are.
//! - At most `MAX_NESTING_DEPTH - 1` elements are open at once. A deeper element goes into the
//!   deepest open one without being pushed, and holds what follows until the next end tag,
//!   whatever it names, ends it or another deeper element opens beside it; content after that
//!   follows it as a sibling. Pruned content
//!   past the cap stays out of the tree. Every scan of the open elements is therefore bounded
//!   by the cap, so building is linear in the input, and passes that recurse over the tree
//!   stay bounded by the cap.
//! - Adjacent text, character references, and CDATA join one text node, except inside a text
//!   style (`em`, `strong`, `sup`, ...), whose lowering styles each piece apart. There each
//!   piece after the first is charged to `MAX_IMPORT_XML_ELEMENTS`, so the node count stays
//!   within a small multiple of that budget.
//!
//! Each element records whether its own end tag closed it, so later passes can tell a closed
//! `<table>` from one that the document left open.
//!
//! A raw-text element (`<script>`, `<style>`, `<title>`, `<noscript>`) that its own end tag does
//! not close hides what follows it until the rules above end it, which may be the end of the
//! file. In HTML its content is raw text, so the words after a tag inside it are text the
//! missing end tag hid. Words before the first tag cannot be told from its own content and are
//! not counted. `Built::hidden_by_unclosed` holds the count so the import can report it.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::model::ScriptWordCounter;
use quire_core::policy::{MAX_NESTING_DEPTH, MAX_REOPENED_FORMATTING_PER_NAME};

use crate::opf::{format_xml_error, local_name};

use super::decode_entity_ref;
use super::tags::{
    Close, PARA_SCOPE, STYLES, Tag, TagSet, ascii_lowercase, element_marks, is_pruned_element, mark,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct NodeId(u32);

pub(super) const ROOT: NodeId = NodeId(0);
const NONE: u32 = u32::MAX;

const CLOSED_BY_END_TAG: u8 = 1;
const OPEN_AT_EOF: u8 = 2;
const SELF_CLOSED: u8 = 4;
const PRUNED: u8 = 8;
/// A reopened copy of formatting; its `b` is the original element and it has no attributes.
const COPY: u8 = 16;
const FLAGS_MASK: u8 = 0x1F;
const KIND_SHIFT: u8 = 5;
/// Bitmask flags tracking whether a DOM touches external archive media, `<style>`, or `<a href>`.
const PARALLEL_HAS_MEDIA: u8 = 1;
const PARALLEL_HAS_STYLE: u8 = 2;
const PARALLEL_HAS_ANCHOR_HREF: u8 = 4;
/// Name keys from here on index `Dom::names`; below it they are known tags.
const OTHER_NAMES: u32 = Tag::Other as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Kind {
    Root = 0,
    Text = 1,
    Element = 2,
    StrayEnd = 3,
}

const fn pack_kind_flags(kind: Kind, flags: u8) -> u8 {
    ((kind as u8) << KIND_SHIFT) | (flags & FLAGS_MASK)
}

/// One arena slot (28 bytes, zero padding). For text, `a..a+b` is the text in `Dom::strings`.
/// For an element, `a` is its name key (see `Builder::name_key`) and `b..b+c` its attributes in
/// `Dom::attrs`, except that a reopened copy (`COPY`) keeps its original in `b`. A stray end
/// marker keeps only its `tag`.
#[derive(Debug, Clone, Copy)]
struct Node {
    first_child: u32,
    last_child: u32,
    next_sibling: u32,
    a: u32,
    b: u32,
    c: u32,
    /// `tags::mark` bits of an element.
    marks: u16,
    tag: Tag,
    /// Top 3 bits encode `Kind`, low 5 bits encode node flags.
    kind_flags: u8,
}

impl Node {
    const fn kind(self) -> Kind {
        match self.kind_flags >> KIND_SHIFT {
            0 => Kind::Root,
            1 => Kind::Text,
            2 => Kind::Element,
            _ => Kind::StrayEnd,
        }
    }

    const fn flags(self) -> u8 {
        self.kind_flags & FLAGS_MASK
    }

    fn set_flag(&mut self, bit: u8) {
        self.kind_flags |= bit & FLAGS_MASK;
    }
}

/// An attribute as spans of `Dom::strings`: raw qualified key, then unescaped value.
#[derive(Debug, Clone, Copy)]
struct Attr {
    key: (u32, u32),
    value: (u32, u32),
}

pub(super) struct Dom {
    nodes: Vec<Node>,
    strings: String,
    attrs: Vec<Attr>,
    names: Vec<Box<str>>,
    /// `<html>` and non-self-closed `<body>` elements recorded in document order so `read_head`
    /// never rescans the full body DOM.
    doc_meta_nodes: Vec<NodeId>,
    /// Bitmask of `PARALLEL_HAS_*` flags observed while building this DOM.
    parallel_flags: u8,
}

pub(super) struct Children<'d> {
    dom: &'d Dom,
    next: u32,
    stray_ends: bool,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        while self.next != NONE {
            let id = NodeId(self.next);
            let node = self.dom.node(id);
            self.next = node.next_sibling;
            if self.stray_ends || node.kind() != Kind::StrayEnd {
                return Some(id);
            }
        }
        None
    }
}

impl Dom {
    fn new(xhtml_len: usize) -> Self {
        let mut nodes = Vec::with_capacity((xhtml_len / 64).clamp(16, 2048));
        nodes.push(Node {
            first_child: NONE,
            last_child: NONE,
            next_sibling: NONE,
            a: 0,
            b: 0,
            c: 0,
            marks: 0,
            tag: Tag::Other,
            kind_flags: pack_kind_flags(Kind::Root, 0),
        });
        Self {
            nodes,
            strings: String::with_capacity((xhtml_len / 2).min(64 * 1024)),
            attrs: Vec::with_capacity((xhtml_len / 128).clamp(8, 1024)),
            names: Vec::new(),
            doc_meta_nodes: Vec::with_capacity(2),
            parallel_flags: 0,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn is_parallel_lower_safe(&self) -> bool {
        self.parallel_flags == 0
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
        self.strings.shrink_to_fit();
        self.attrs.shrink_to_fit();
        self.names.shrink_to_fit();
        self.doc_meta_nodes.shrink_to_fit();
    }

    pub(super) fn doc_meta_nodes(&self) -> &[NodeId] {
        &self.doc_meta_nodes
    }

    fn node(&self, n: NodeId) -> &Node {
        &self.nodes[n.0 as usize]
    }

    fn node_mut(&mut self, n: NodeId) -> &mut Node {
        &mut self.nodes[n.0 as usize]
    }

    fn span(&self, (start, len): (u32, u32)) -> &str {
        &self.strings[start as usize..(start + len) as usize]
    }

    fn push_str(&mut self, s: &str) -> (u32, u32) {
        let start = self.strings.len() as u32;
        self.strings.push_str(s);
        (start, s.len() as u32)
    }

    fn push_node(&mut self, kind: Kind, tag: Tag, flags: u8, a: u32, b: u32, c: u32) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            first_child: NONE,
            last_child: NONE,
            next_sibling: NONE,
            a,
            b,
            c,
            marks: 0,
            tag,
            kind_flags: pack_kind_flags(kind, flags),
        });
        id
    }

    /// Links `child` as the last child of `parent`. `child` must not be linked anywhere else.
    pub(super) fn append(&mut self, parent: NodeId, child: NodeId) {
        self.node_mut(child).next_sibling = NONE;
        let last = self.node(parent).last_child;
        if last == NONE {
            self.node_mut(parent).first_child = child.0;
        } else {
            self.nodes[last as usize].next_sibling = child.0;
        }
        self.node_mut(parent).last_child = child.0;
    }

    /// A childless copy of formatting element `n` with its name and marks and no attributes,
    /// standing for the original that `n` is or stands for. Making it reads no attribute, so a
    /// copy costs the same whatever the original carries, and it never answers for the
    /// original's `id`.
    fn clone_formatting(&mut self, n: NodeId) -> NodeId {
        let src = *self.node(n);
        let original = self.copy_of(n).unwrap_or(n);
        let copy = self.push_node(Kind::Element, src.tag, COPY, src.a, original.0, 0);
        self.node_mut(copy).marks = src.marks;
        copy
    }

    /// The heap bytes the tree holds, for caches that keep built documents.
    pub(super) fn heap_bytes(&self) -> usize {
        self.nodes.capacity() * std::mem::size_of::<Node>()
            + self.strings.capacity()
            + self.attrs.capacity() * std::mem::size_of::<Attr>()
            + self.names.capacity() * std::mem::size_of::<Box<str>>()
            + self.names.iter().map(|n| n.len()).sum::<usize>()
    }

    /// Every element, in the order the builder made them: document order, except that formatting
    /// reopened at a phrasing start tag comes after the element whose start reopened it.
    pub(super) fn elements(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len() as u32)
            .map(NodeId)
            .filter(|&n| self.is_element(n))
    }

    /// The text and element children of `n`.
    pub(super) fn children(&self, n: NodeId) -> Children<'_> {
        Children {
            dom: self,
            next: self.node(n).first_child,
            stray_ends: false,
        }
    }

    /// The children of `n` including stray end markers.
    pub(super) fn children_with_stray_ends(&self, n: NodeId) -> Children<'_> {
        Children {
            dom: self,
            next: self.node(n).first_child,
            stray_ends: true,
        }
    }

    /// The tag of a stray end marker, `None` for any other node.
    pub(super) fn stray_end(&self, n: NodeId) -> Option<Tag> {
        let node = self.node(n);
        (node.kind() == Kind::StrayEnd).then_some(node.tag)
    }

    pub(super) fn is_element(&self, n: NodeId) -> bool {
        self.node(n).kind() == Kind::Element
    }

    pub(super) fn is_text(&self, n: NodeId) -> bool {
        self.node(n).kind() == Kind::Text
    }

    /// The element's tag. Text and the root report `Tag::Other`; a stray end marker reports the
    /// tag it ends.
    pub(super) fn tag(&self, n: NodeId) -> Tag {
        self.node(n).tag
    }

    /// The element's lowercase local name.
    pub(super) fn name(&self, n: NodeId) -> &str {
        let node = self.node(n);
        if node.kind() != Kind::Element {
            ""
        } else if node.tag != Tag::Other {
            node.tag.name()
        } else {
            &self.names[(node.a - OTHER_NAMES) as usize]
        }
    }

    pub(super) fn text(&self, n: NodeId) -> &str {
        let node = self.node(n);
        if node.kind() == Kind::Text {
            self.span((node.a, node.b))
        } else {
            ""
        }
    }

    /// Raw qualified keys and unescaped values, in source order. A reopened copy has none.
    pub(super) fn attrs(&self, n: NodeId) -> impl Iterator<Item = (&str, &str)> {
        let node = self.node(n);
        let range = if node.kind() == Kind::Element && node.flags() & COPY == 0 {
            node.b as usize..(node.b + node.c) as usize
        } else {
            0..0
        };
        self.attrs[range]
            .iter()
            .map(|a| (self.span(a.key), self.span(a.value)))
    }

    /// The first attribute whose qualified or local name is `target`.
    pub(super) fn attr(&self, n: NodeId, target: &str) -> Option<&str> {
        self.attrs(n)
            .find(|(k, _)| *k == target || local_name(k) == target)
            .map(|(_, v)| v)
    }

    /// The original element that reopened copy `n` stands for: the formatting a boundary closed,
    /// whose attributes apply to the copy too. `None` for any other node.
    pub(super) fn copy_of(&self, n: NodeId) -> Option<NodeId> {
        let node = self.node(n);
        (node.kind() == Kind::Element && node.flags() & COPY != 0).then_some(NodeId(node.b))
    }

    /// The element's own end tag closed it.
    pub(super) fn closed_by_end_tag(&self, n: NodeId) -> bool {
        self.node(n).flags() & CLOSED_BY_END_TAG != 0
    }

    /// The element was still open when the document ended.
    pub(super) fn open_at_eof(&self, n: NodeId) -> bool {
        self.node(n).flags() & OPEN_AT_EOF != 0
    }

    /// The element came from a self-closing tag such as `<p/>`.
    pub(super) fn self_closed(&self, n: NodeId) -> bool {
        self.node(n).flags() & SELF_CLOSED != 0
    }

    /// Whether the element carries `mark`, one of the `tags::mark` bits.
    pub(super) fn marked(&self, n: NodeId, mark: u16) -> bool {
        self.node(n).marks & mark != 0
    }

    /// The element and its content never reach the flow (`tags::is_pruned_element`).
    pub(super) fn pruned(&self, n: NodeId) -> bool {
        self.node(n).flags() & PRUNED != 0
    }
}

/// A document's tree and, when the XML was malformed past recovery, the parse error that the
/// import reports for it. The tree then holds what came before the error.
pub(crate) struct Built {
    pub(super) dom: Dom,
    pub(super) error: Option<String>,
    /// Number of times formatting closed across a block boundary was reopened as copies.
    pub(super) reopened_formatting: usize,
    /// Text that raw-text elements without their own end tag hid, if any.
    pub(super) hidden_by_unclosed: Option<HiddenText>,
}

/// Words that raw-text elements left open hid from the flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HiddenText {
    /// The first such element, as written in the source (`script`, `style`, ...).
    pub(crate) element: &'static str,
    pub(crate) words: usize,
}

/// An open raw-text element that no pruned element encloses, and what has come inside it.
struct RawWatch {
    /// Its index on the open-element stack.
    depth: usize,
    node: NodeId,
    element: &'static str,
    /// A start tag came inside it, so the text from here on was meant to follow it.
    saw_markup: bool,
    words: ScriptWordCounter,
}

/// The elements whose content is raw text in HTML, as their source name.
fn raw_text_name(tag: Tag) -> Option<&'static str> {
    match tag {
        Tag::Script => Some("script"),
        Tag::Style => Some("style"),
        Tag::Title => Some("title"),
        Tag::Noscript => Some("noscript"),
        _ => None,
    }
}

/// Open elements at most, so a deeper element's leaf sits at `MAX_NESTING_DEPTH`.
const MAX_OPEN: usize = MAX_NESTING_DEPTH - 1;

/// Which open element a close rule may end once it finds the nearest one it names.
#[derive(Clone, Copy)]
enum Ends {
    /// An element that is not a note definition; a note definition bars the way.
    Content,
    /// Either kind.
    Any,
    /// Only a note definition; anything else the rule names stays open.
    Note,
}

struct Open {
    node: NodeId,
    tag: Tag,
    name: u32,
    in_svg: bool,
    /// The element is pruned from the flow (`tags::is_pruned_element`) or sits inside one.
    in_pruned: bool,
    /// Formatting that reopens if a boundary closes it: neither pruned nor ended by its own end
    /// tag from inside a block it holds.
    reopens: bool,
    /// A note definition (`is_note_definition`). A start tag inside it closes nothing past it.
    note_def: bool,
    /// A notes list container (`mark::NOTES_LIST`) whose direct `<li id>` children define notes.
    notes_list: bool,
}

struct Builder {
    dom: Dom,
    /// Intern table for unknown element names during tree construction; dropped on `finish()`.
    /// Uses `BTreeMap` for guaranteed `O(log N)` worst-case time on `wasm32` without hash seeds.
    name_ids: BTreeMap<Box<str>, u32>,
    stack: Vec<Open>,
    /// Open elements per name key, so an end tag for a name with nothing open never scans the
    /// stack.
    open_names: Vec<u32>,
    /// The known tags with an open element, so an implicit close with nothing to close never
    /// scans the stack.
    open_tags: TagSet,
    /// Number of open note definitions currently on `stack`, so note-definition start tags skip
    /// stack scans in O(1) when no note definition is open.
    note_def_depth: usize,
    /// Number of open `mark::NOTES_LIST` containers currently on `stack`.
    notes_list_depth: usize,
    head: Option<usize>,
    /// An unclosed `<head>` that text or an inline element ended before any body content. A
    /// head element that follows (`<style>`, `<meta>`, ...) reopens it.
    paused_head: Option<NodeId>,
    body_seen: bool,
    /// Elements past `MAX_OPEN` that are still open. None of them is on the stack, and the
    /// next end tag ends the innermost one.
    overflow: usize,
    /// The innermost element past `MAX_OPEN`, until another one opens or it ends: the content
    /// that follows goes into it. Content after it goes beside it.
    deep: Option<NodeId>,
    /// The `overflow` count at which the outermost pruned element among them opened. Until it
    /// ends, everything stays out of the tree.
    pruned_overflow: Option<usize>,
    /// Formatting closed by a boundary that did not name it, outermost first, to reopen at the
    /// next inline content.
    reopen: Vec<NodeId>,
    /// Count of formatting reopen events during tree construction.
    reopened_formatting: usize,
    raw_watch: Option<RawWatch>,
    hidden_by_unclosed: Option<HiddenText>,
}

/// Builds the tree of one document, charging every start and empty tag, every stray end
/// marker, and every reopened formatting copy to `MAX_IMPORT_XML_ELEMENTS`.
pub(super) fn build(
    xhtml: &str,
    source_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<Built, ImportError> {
    let mut b = Builder::new(xhtml.len());
    let error = b.read(xhtml, source_path, content_budget)?;
    Ok(b.finish(error))
}

impl Builder {
    fn new(xhtml_len: usize) -> Self {
        Self {
            dom: Dom::new(xhtml_len),
            name_ids: BTreeMap::new(),
            stack: Vec::new(),
            open_names: Vec::new(),
            open_tags: 0,
            note_def_depth: 0,
            notes_list_depth: 0,
            head: None,
            paused_head: None,
            body_seen: false,
            overflow: 0,
            deep: None,
            pruned_overflow: None,
            reopen: Vec::new(),
            reopened_formatting: 0,
            raw_watch: None,
            hidden_by_unclosed: None,
        }
    }

    /// The key that tells element names apart: a known tag's discriminant, or past
    /// `Tag::Other` the index of any other name in `Dom::names`. Known tags skip the name table.
    fn name_key(&mut self, tag: Tag, name: &str) -> u32 {
        if let Some(key) = self.find_name_key(tag, name) {
            return key;
        }
        let key = OTHER_NAMES + self.dom.names.len() as u32;
        self.dom.names.push(name.into());
        self.name_ids.insert(name.into(), key);
        key
    }

    fn find_name_key(&self, tag: Tag, name: &str) -> Option<u32> {
        if tag == Tag::Other {
            self.name_ids.get(name).copied()
        } else {
            Some(tag as u32)
        }
    }

    /// Feeds every event of `xhtml`. Returns the parse error that ended it early, if any.
    fn read(
        &mut self,
        xhtml: &str,
        source_path: &str,
        budget: &mut ImportContentBudget,
    ) -> Result<Option<String>, ImportError> {
        let mut reader = Reader::from_str(xhtml);
        // End tags pair with open elements here, not in the reader: `end` closes what an end
        // tag names and ignores one with nothing to close, as HTML does, even past `</html>`.
        let config = reader.config_mut();
        config.check_end_names = false;
        config.allow_unmatched_ends = true;
        loop {
            let event = match reader.read_event() {
                Ok(event) => event,
                Err(err) => return Ok(Some(format_xml_error(source_path, &err))),
            };
            match event {
                Event::Start(e) => {
                    budget.add_xml_element()?;
                    self.start(&e, false, budget)?;
                }
                Event::Empty(e) => {
                    budget.add_xml_element()?;
                    self.start(&e, true, budget)?;
                }
                Event::Text(e) => self.text(e.as_ref(), budget)?,
                // A CDATA section is character data: it takes the same path as a text node.
                Event::CData(e) => self.text(e.as_ref(), budget)?,
                Event::GeneralRef(e) => {
                    let mut utf8_buf = [0u8; 4];
                    let decoded = decode_entity_ref(e.as_ref(), &mut utf8_buf);
                    self.text(&decoded, budget)?;
                }
                Event::End(e) => {
                    if self.end(&ascii_lowercase(local_name(e.name().as_ref()))) {
                        budget.add_xml_element()?;
                    }
                }
                Event::Eof => return Ok(None),
                _ => {}
            }
        }
    }

    fn finish(mut self, error: Option<String>) -> Built {
        for open in self.stack.iter().map(|o| o.node).chain(self.deep) {
            self.dom.node_mut(open).set_flag(OPEN_AT_EOF);
        }
        self.end_raw_watch();
        Built {
            dom: self.dom,
            error,
            reopened_formatting: self.reopened_formatting,
            hidden_by_unclosed: self.hidden_by_unclosed,
        }
    }

    /// Records the words the watched raw-text element hid, unless its own end tag closed it.
    fn end_raw_watch(&mut self) {
        let Some(watch) = self.raw_watch.take() else {
            return;
        };
        let words = watch.words.finish();
        if words == 0 || self.dom.closed_by_end_tag(watch.node) {
            return;
        }
        let hidden = self.hidden_by_unclosed.get_or_insert(HiddenText {
            element: watch.element,
            words: 0,
        });
        hidden.words = hidden.words.saturating_add(words);
    }

    fn in_pruned(&self) -> bool {
        self.pruned_overflow.is_some() || self.stack.last().is_some_and(|o| o.in_pruned)
    }

    /// The current element is a pruned child of the open `<head>`, whose content is raw text.
    fn in_raw_head_child(&self) -> bool {
        self.in_pruned() && self.head.is_some_and(|h| h + 2 == self.stack.len())
    }

    fn current(&self) -> NodeId {
        self.deep.unwrap_or_else(|| self.top())
    }

    fn top(&self) -> NodeId {
        self.stack.last().map_or(ROOT, |o| o.node)
    }

    fn is_open(&self, name: u32) -> bool {
        self.open_names.get(name as usize).is_some_and(|&n| n > 0)
    }

    fn push(&mut self, node: NodeId, tag: Tag, name: u32, in_svg: bool, in_pruned: bool) {
        let key = name as usize;
        if self.open_names.len() <= key {
            self.open_names.resize(key + 1, 0);
        }
        self.open_names[key] += 1;
        if tag != Tag::Other {
            self.open_tags |= tag.bit();
        }
        let reopens = !in_pruned && reopens(&self.dom, node, tag);
        let note_def = !in_pruned && is_note_definition(&self.dom, node, self.notes_list_depth > 0);
        let notes_list = !in_pruned && self.dom.marked(node, mark::NOTES_LIST);
        if note_def {
            self.note_def_depth += 1;
        }
        if notes_list {
            self.notes_list_depth += 1;
        }
        self.stack.push(Open {
            node,
            tag,
            name,
            in_svg,
            in_pruned,
            reopens,
            note_def,
            notes_list,
        });
    }

    /// Closes the open elements from stack index `i` up. With `named`, the element at `i` is
    /// the one an end tag or a start tag's close rule named; every other formatting element
    /// that closes is remembered to reopen.
    fn close_from(&mut self, i: usize, named: bool) {
        let first_collateral = if named { i + 1 } else { i };
        for k in first_collateral..self.stack.len() {
            let open = &self.stack[k];
            if open.reopens {
                self.remember(open.node, open.name);
            }
        }
        self.truncate(i);
    }

    fn remember(&mut self, node: NodeId, name: u32) {
        let same_name = |&n: &NodeId| self.dom.node(n).a == name;
        if self.reopen.iter().filter(|n| same_name(n)).count() >= MAX_REOPENED_FORMATTING_PER_NAME
            && let Some(oldest) = self.reopen.iter().position(same_name)
        {
            self.reopen.remove(oldest);
        }
        self.reopen.push(node);
    }

    /// Forgets the innermost remembered formatting named `name`. Returns whether one was there.
    fn forget(&mut self, name: u32) -> bool {
        match self
            .reopen
            .iter()
            .rposition(|&n| self.dom.node(n).a == name)
        {
            Some(k) => {
                self.reopen.remove(k);
                true
            }
            None => false,
        }
    }

    /// Opens a copy of every remembered formatting element, outermost first.
    fn reopen_formatting(&mut self, budget: &mut ImportContentBudget) -> Result<(), ImportError> {
        if self.reopen.is_empty() || self.in_pruned() || self.overflow > 0 {
            return Ok(());
        }
        let mut reopened_any = false;
        for src in std::mem::take(&mut self.reopen) {
            if self.stack.len() >= MAX_OPEN {
                break;
            }
            budget.add_xml_element()?;
            let node = self.dom.clone_formatting(src);
            self.dom.append(self.current(), node);
            let in_svg = self.stack.last().is_some_and(|o| o.in_svg);
            let (tag, name) = (self.dom.tag(node), self.dom.node(node).a);
            self.push(node, tag, name, in_svg, false);
            reopened_any = true;
        }
        if reopened_any {
            self.reopened_formatting = self.reopened_formatting.saturating_add(1);
        }
        Ok(())
    }

    fn truncate(&mut self, len: usize) {
        if len >= self.stack.len() {
            return;
        }
        if self.raw_watch.as_ref().is_some_and(|w| w.depth >= len) {
            self.end_raw_watch();
        }
        for open in self.stack.drain(len..) {
            let count = &mut self.open_names[open.name as usize];
            *count -= 1;
            if *count == 0 && open.tag != Tag::Other {
                self.open_tags &= !open.tag.bit();
            }
            if open.note_def {
                self.note_def_depth -= 1;
            }
            if open.notes_list {
                self.notes_list_depth -= 1;
            }
        }
        if self.head.is_some_and(|h| h >= len) {
            self.head = None;
        }
        // The elements past the cap sat inside the element that just closed.
        self.overflow = 0;
        self.deep = None;
        self.pruned_overflow = None;
    }

    fn start(
        &mut self,
        e: &BytesStart<'_>,
        self_closed: bool,
        budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let qname = e.name();
        let name = ascii_lowercase(local_name(qname.as_ref()));
        let tag = Tag::from_name(&name);
        if let Some(watch) = &mut self.raw_watch {
            watch.saw_markup = true;
        }
        if self.pruned_overflow.is_some() {
            if !self_closed && !tag.is_void() {
                self.overflow += 1;
            }
            return Ok(());
        }
        if let Some(head) = self.paused_head
            && tag.is_head_content()
            && tag != Tag::Html
            && !self.in_pruned()
            && self.stack.len() < MAX_OPEN
        {
            self.paused_head = None;
            self.head = Some(self.stack.len());
            let name = self.dom.node(head).a;
            self.push(head, Tag::Head, name, false, false);
        }
        if tag == Tag::Head
            && (self.body_seen || self.head.is_some() || self_closed || self.in_pruned())
        {
            return Ok(());
        }
        self.end_head_before_start(tag);
        if tag.is_body_content() {
            self.paused_head = None;
        }
        if self.in_raw_head_child() {
            return Ok(());
        }
        if tag == Tag::Body && !self_closed {
            self.body_seen = true;
        }
        let name_id = self.name_key(tag, &name);
        let attr_start = self.dom.attrs.len() as u32;
        let mut anchor_has_href = false;
        for attr in e.attributes().with_checks(false).flatten() {
            let key_str = attr.key.as_ref();
            if tag == Tag::A && (key_str == "href" || local_name(key_str) == "href") {
                anchor_has_href = true;
            }
            let key = self.dom.push_str(key_str);
            let raw = attr.value.as_ref();
            let value = if !raw.as_bytes().contains(&b'&') {
                self.dom.push_str(raw)
            } else {
                match quick_xml::escape::unescape(raw) {
                    Ok(unescaped) => self.dom.push_str(&unescaped),
                    Err(_) => self.dom.push_str(raw),
                }
            };
            self.dom.attrs.push(Attr { key, value });
        }
        if anchor_has_href {
            self.dom.parallel_flags |= PARALLEL_HAS_ANCHOR_HREF;
        }
        if tag == Tag::Style {
            self.dom.parallel_flags |= PARALLEL_HAS_STYLE;
        } else if matches!(tag, Tag::Img | Tag::Image | Tag::Svg)
            || (tag == Tag::Other && (name == "image" || name == "imagedata"))
        {
            self.dom.parallel_flags |= PARALLEL_HAS_MEDIA;
        }
        let attr_len = self.dom.attrs.len() as u32 - attr_start;
        let flags = if self_closed { SELF_CLOSED } else { 0 };
        let node = self
            .dom
            .push_node(Kind::Element, tag, flags, name_id, attr_start, attr_len);
        if tag == Tag::Html || (tag == Tag::Body && !self_closed) {
            self.dom.doc_meta_nodes.push(node);
        }
        // Only an SVG description depends on `in_svg` here, and it closes nothing.
        let in_svg = tag == Tag::Svg || self.stack.last().is_some_and(|o| o.in_svg);
        if is_pruned_element(&self.dom, node, in_svg) {
            self.dom.node_mut(node).set_flag(PRUNED);
        }
        self.dom.node_mut(node).marks = element_marks(&self.dom, node);
        // Content that may never reach the flow leaves the elements around it as they are: a
        // pruned element closes nothing, and a note definition closes only a list item before
        // it or a `<ruby>` it stands in, so a paragraph that holds either one goes on after it.
        if !self.dom.pruned(node) {
            if !self_closed || matches!(tag, Tag::Td | Tag::Th | Tag::Hr) {
                let note_def = is_note_definition(&self.dom, node, self.notes_list_depth > 0);
                self.close_implicitly(tag, note_def);
            }
            if tag.is_phrasing() && !tag.is_head_content() {
                self.reopen_formatting(budget)?;
            }
        }
        let in_svg = tag == Tag::Svg || self.stack.last().is_some_and(|o| o.in_svg);
        if self_closed || tag.is_void() {
            self.dom.append(self.current(), node);
            return Ok(());
        }
        if self.stack.len() >= MAX_OPEN {
            // Into the deepest open element, never into the one that went past the cap before.
            self.dom.append(self.top(), node);
            self.overflow += 1;
            self.deep = Some(node);
            if self.dom.pruned(node) {
                self.pruned_overflow = Some(self.overflow);
            }
            return Ok(());
        }
        self.dom.append(self.current(), node);
        if tag == Tag::Head {
            self.head = Some(self.stack.len());
        }
        let enclosed = self.in_pruned();
        let in_pruned = enclosed || self.dom.pruned(node);
        self.push(node, tag, name_id, in_svg, in_pruned);
        if let Some(element) = raw_text_name(tag).filter(|_| !enclosed) {
            self.raw_watch = Some(RawWatch {
                depth: self.stack.len() - 1,
                node,
                element,
                saw_markup: false,
                words: ScriptWordCounter::default(),
            });
        }
        Ok(())
    }

    /// Ends an unclosed `<head>` that the start tag `tag` cannot belong to.
    fn end_head_before_start(&mut self, tag: Tag) {
        let Some(h) = self.head else {
            return;
        };
        let inside = &self.stack[h + 1..];
        if inside.iter().any(|o| o.tag.is_raw_head_child()) {
            return;
        }
        // An element the tag table does not know may be head data, so it does not end the head,
        // and inside it, as inside `<title>` or `<style>`, only body content does.
        let in_text_child = inside
            .iter()
            .any(|o| matches!(o.tag, Tag::Title | Tag::Style | Tag::Other));
        let ends = if in_text_child {
            tag.is_body_content()
        } else {
            !tag.is_head_content() && tag != Tag::Other
        };
        if ends {
            self.end_head_early(h, tag.is_body_content());
        }
    }

    /// Ends the unclosed `<head>` at stack index `h`. Unless body content ended it, it pauses
    /// and a later head element reopens it.
    fn end_head_early(&mut self, h: usize, by_body_content: bool) {
        if !by_body_content {
            self.paused_head = Some(self.stack[h].node);
        }
        self.truncate(h);
    }

    /// Applies the close rule of start tag `tag`. No rule reaches past an open note
    /// definition, except that a list item ends the item before it, which may be a note. The
    /// start of a note definition ends an open `<ruby>`, which holds phrasing content only, and
    /// otherwise ends only what that list item rule ends or a note definition its own rule
    /// would end, so sibling notes whose end tags were left out stay siblings.
    fn close_implicitly(&mut self, tag: Tag, note_def: bool) {
        if self.in_pruned() {
            return;
        }
        if tag.is_block_level() && self.open_tags & Tag::Ruby.bit() != 0 {
            let floor = if self.note_def_depth == 0 {
                0
            } else {
                self.stack
                    .iter()
                    .rposition(|o| o.note_def)
                    .map_or(0, |i| i + 1)
            };
            if let Some(i) = self.stack[floor..].iter().position(|o| o.tag == Tag::Ruby) {
                self.close_from(floor + i, true);
            }
        }
        let rule = tag.close();
        let item = matches!(rule, Close::Item | Close::DefItem);
        if note_def {
            // A text style between two definitions does not keep the first one open, whether
            // it was written inside the note or reopened there from outside the notes.
            let (target, barrier, _) = rule.sets();
            let ends = if item { Ends::Any } else { Ends::Note };
            self.close_nearest(target, barrier & !STYLES, ends);
            return;
        }
        match rule {
            Close::Caption => self.close_to_table(true),
            Close::RowGroup => self.close_to_table(false),
            rule => {
                let (target, barrier, then_p) = rule.sets();
                self.close_nearest(
                    target,
                    barrier,
                    if item { Ends::Any } else { Ends::Content },
                );
                if then_p {
                    self.close_nearest(Tag::P.bit(), PARA_SCOPE, Ends::Content);
                }
            }
        }
    }

    /// Closes everything above the nearest open `<table>`. With `unless_in_cell`, a table cell
    /// between them keeps the new element nested in the cell instead.
    fn close_to_table(&mut self, unless_in_cell: bool) {
        if self.open_tags & Tag::Table.bit() == 0 {
            return;
        }
        for i in (0..self.stack.len()).rev() {
            match self.stack[i].tag {
                Tag::Table => {
                    self.close_from(i + 1, false);
                    return;
                }
                Tag::Td | Tag::Th if unless_in_cell => return,
                _ if self.stack[i].note_def => return,
                _ => {}
            }
        }
    }

    /// Closes the nearest open element matching `target` when `ends` allows it, unless
    /// `barrier` or an open note definition that does not match comes first.
    fn close_nearest(&mut self, target: TagSet, barrier: TagSet, ends: Ends) {
        if self.open_tags & target == 0 || (matches!(ends, Ends::Note) && self.note_def_depth == 0)
        {
            return;
        }
        for i in (0..self.stack.len()).rev() {
            let open = &self.stack[i];
            if target & open.tag.bit() != 0 {
                let closes = match ends {
                    Ends::Content => !open.note_def,
                    Ends::Any => true,
                    Ends::Note => open.note_def,
                };
                if closes {
                    self.close_from(i, true);
                }
                return;
            }
            if open.note_def || barrier & open.tag.bit() != 0 {
                return;
            }
        }
    }

    /// Applies an end tag. Returns whether it left a stray end marker in the tree.
    fn end(&mut self, name: &str) -> bool {
        let tag = Tag::from_name(name);
        if tag.is_void() {
            return false;
        }
        if self.overflow > 0 {
            if let Some(deep) = self.deep.take()
                && Some(self.dom.node(deep).a) == self.find_name_key(tag, name)
            {
                self.dom.node_mut(deep).set_flag(CLOSED_BY_END_TAG);
            }
            if self.pruned_overflow == Some(self.overflow) {
                self.pruned_overflow = None;
            }
            self.overflow -= 1;
            return false;
        }
        if tag == Tag::Head {
            self.paused_head = None;
            if let Some(h) = self.head {
                let node = self.stack[h].node;
                self.dom.node_mut(node).set_flag(CLOSED_BY_END_TAG);
                self.truncate(h);
            }
            return false;
        }
        let name_id = self.find_name_key(tag, name);
        if self.in_pruned() {
            // Pruned content is never lowered. A head child such as `<style>` holds raw text
            // and closes at its own end tag only; in the body end tags pair by position, each
            // closing the innermost open element whatever it names.
            let top = self.stack.len() - 1;
            if self.in_raw_head_child() && Some(self.stack[top].name) != name_id {
                return false;
            }
            if Some(self.stack[top].name) == name_id {
                let node = self.stack[top].node;
                self.dom.node_mut(node).set_flag(CLOSED_BY_END_TAG);
            }
            self.truncate(top);
            return false;
        }
        if let Some(key) = name_id {
            if let Some(i) = self.find_open(key, tag) {
                let node = self.stack[i].node;
                self.dom.node_mut(node).set_flag(CLOSED_BY_END_TAG);
                self.close_from(i, true);
                return false;
            }
            if self.forget(key) {
                return false;
            }
            // Formatting open around the block this end tag sits in ends its run here: it
            // stays open to the end of the block but no longer reopens after it.
            if tag.is_reopened()
                && self.is_open(key)
                && let Some(open) = self
                    .stack
                    .iter_mut()
                    .rev()
                    .find(|o| o.name == key && o.reopens)
            {
                open.reopens = false;
                return false;
            }
        }
        if !tag.is_block_level() {
            return false;
        }
        let node = self.dom.push_node(Kind::StrayEnd, tag, 0, 0, 0, 0);
        self.dom.append(self.current(), node);
        true
    }

    /// The stack index of the open element named `key` that an end tag for `tag` closes.
    fn find_open(&self, key: u32, tag: Tag) -> Option<usize> {
        if !self.is_open(key) {
            return None;
        }
        let barrier = tag.end_barrier();
        let mut matched = None;
        for i in (0..self.stack.len()).rev() {
            let open = &self.stack[i];
            if open.name == key {
                matched = Some(i);
                // A ruby annotation ends at the first `</ruby>`, so it closes every ruby it
                // reaches.
                if tag != Tag::Ruby {
                    break;
                }
            }
            if barrier & open.tag.bit() != 0 {
                break;
            }
        }
        matched
    }

    fn text(&mut self, txt: &str, budget: &mut ImportContentBudget) -> Result<(), ImportError> {
        if let Some(watch) = self.raw_watch.as_mut().filter(|w| w.saw_markup)
            // Text in an element pruned on its own never reaches the flow, end tag or not.
            && self.stack[watch.depth + 1..]
                .iter()
                .all(|o| !self.dom.pruned(o.node))
        {
            watch.words.push(txt);
        }
        if txt.is_empty() || self.pruned_overflow.is_some() {
            return Ok(());
        }
        let visible = !txt.trim().is_empty();
        if let Some(h) = self.head
            && h + 1 == self.stack.len()
            && visible
        {
            self.end_head_early(h, false);
        }
        if visible {
            self.reopen_formatting(budget)?;
        }
        let parent = self.current();
        let last = self.dom.node(parent).last_child;
        if last != NONE && self.dom.nodes[last as usize].kind() == Kind::Text {
            let prev = self.dom.nodes[last as usize];
            if self.open_tags & STYLES == 0 && prev.a + prev.b == self.dom.strings.len() as u32 {
                let (_, len) = self.dom.push_str(txt);
                self.dom.nodes[last as usize].b += len;
                return Ok(());
            }
        }
        // Every newly allocated text node (styled or unstyled) grows the DOM arena, so charge it
        // against the XML node budget just like elements.
        budget.add_xml_element()?;
        let span = self.dom.push_str(txt);
        let node = self
            .dom
            .push_node(Kind::Text, Tag::Other, 0, span.0, span.1, 0);
        self.dom.append(parent, node);
        Ok(())
    }
}

/// Whether element `n` defines a note that the footnote index may take out of the flow: one
/// marked as a note definition with a non-empty `id`, or a `<li id>` inside an open notes list.
fn is_note_definition(dom: &Dom, n: NodeId, in_notes_list: bool) -> bool {
    (dom.marked(n, mark::NOTE_DEF) || (in_notes_list && dom.tag(n) == Tag::Li))
        && dom.attr(n, "id").is_some_and(|id| !id.is_empty())
}

/// Whether open element `n` is formatting that reopens after a boundary closes it. A link
/// into a fragment is left out: a copy of a note reference or a note marker would cite the
/// note again. A copy reopens as its original did, without reading the original again.
fn reopens(dom: &Dom, n: NodeId, tag: Tag) -> bool {
    tag.is_reopened()
        && (tag != Tag::A
            || dom.copy_of(n).is_some()
            || (!dom.marked(n, mark::NOTEREF)
                && dom.attr(n, "href").is_some_and(|h| !h.contains('#'))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(xhtml: &str) -> String {
        let built = build(xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
        assert!(built.error.is_none(), "{:?}", built.error);
        let mut out = String::new();
        render(&built.dom, ROOT, &mut out);
        out
    }

    fn render(dom: &Dom, n: NodeId, out: &mut String) {
        for child in dom.children_with_stray_ends(n) {
            if dom.is_text(child) {
                out.push_str(dom.text(child));
            } else if let Some(tag) = dom.stray_end(child) {
                out.push_str(&format!("</{tag:?}?>"));
            } else {
                out.push('<');
                out.push_str(dom.name(child));
                if !dom.closed_by_end_tag(child) {
                    out.push('~');
                }
                out.push('>');
                render(dom, child, out);
                out.push_str("</>");
            }
        }
    }

    #[test]
    fn start_tags_close_the_open_elements_they_cannot_nest_in() {
        assert_eq!(tree("<p>a<p>b</p>"), "<p~>a</><p>b</>");
        assert_eq!(tree("<p><span>a<p>b</p>"), "<p~><span~>a</></><p>b</>");
        // A text style stays open around the block, which keeps its style.
        assert_eq!(tree("<p><em>a<p>b</p>"), "<p~><em~>a<p>b</></></>");
        // A block container ends the open paragraph; the `</p>` that then finds nothing stays
        // as a stray end marker.
        assert_eq!(
            tree("<p>a<div>b<p>c</p></div></p>"),
            "<p~>a</><div>b<p>c</></></P?>"
        );
        // A heading keeps a block container as part of its text, but not a paragraph.
        assert_eq!(tree("<h2>a<div>b</div></h2>"), "<h2>a<div>b</></>");
        assert_eq!(tree("<h2>a<p>b</p></h2>"), "<h2~>a</><p>b</></H2?>");
        // A list item also ends the paragraph it would sit in.
        assert_eq!(tree("<p>a<li>b</li></p>"), "<p~>a</><li>b</></P?>");
        assert_eq!(
            tree("<ul><li>a<li>b<ul><li>c</ul></ul>"),
            "<ul><li~>a</><li~>b<ul><li~>c</></></></>"
        );
        assert_eq!(
            tree("<table><tr><td>a<td>b<tr><td>c</table>"),
            "<table><tr~><td~>a</><td~>b</></><tr~><td~>c</></></>"
        );
        assert_eq!(
            tree("<table><caption>x<tbody><tr><td>a</td></tr></table>"),
            "<table><caption~>x</><tbody~><tr><td>a</></></></>"
        );
    }

    #[test]
    fn content_that_may_never_reach_the_flow_leaves_the_elements_around_it_open() {
        // A pruned element and a note definition close nothing at their start.
        assert_eq!(
            tree(r#"<p>a<div hidden="">b</div>c</p>"#),
            "<p>a<div>b</>c</>"
        );
        assert_eq!(
            tree(r#"<p>a<aside epub:type="footnote" id="n">b</aside>c</p>"#),
            "<p>a<aside>b</>c</>"
        );
        // Without an `id` nothing can take the element out of the flow, so it closes as usual.
        assert_eq!(
            tree(r#"<p>a<aside epub:type="footnote">b</aside>c</p>"#),
            "<p~>a</><aside>b</>c</P?>"
        );
        // A start tag inside a note definition does not close it or reach past it.
        assert_eq!(
            tree(r#"<p epub:type="footnote" id="f">A<blockquote>B</blockquote>C</p>"#),
            "<p>A<blockquote>B</>C</>"
        );
        assert_eq!(
            tree(r#"<table><tr><aside epub:type="footnote" id="n"><tr>x</tr></aside></table>"#),
            "<table><tr~><aside><tr>x</></></></>"
        );
        // A list item still ends the note item before it, and a note still ends a ruby.
        assert_eq!(
            tree(r#"<ol><li epub:type="footnote" id="a">A<li epub:type="footnote" id="b">B</ol>"#),
            "<ol><li~>A</><li~>B</></>"
        );
        assert_eq!(
            tree(r#"<ruby>a<aside epub:type="footnote" id="n">b</aside>c</ruby>"#),
            "<ruby~>a</><aside>b</>c"
        );
        // A note ends an open note that its own tag rule ends, so sibling notes whose end tags
        // were left out stay siblings, but never the ordinary paragraph it sits in.
        assert_eq!(
            tree(r#"<div><p epub:type="footnote" id="a">A<p epub:type="footnote" id="b">B</div>"#),
            "<div><p~>A</><p~>B</></>"
        );
        assert_eq!(
            tree(r#"<p epub:type="footnote" id="a">A<div epub:type="footnote" id="b">B</div>"#),
            "<p~>A</><div>B</>"
        );
        assert_eq!(
            tree(
                r#"<aside epub:type="footnote" id="a"><p>A<p epub:type="footnote" id="b">B</aside>"#
            ),
            "<aside><p~>A<p~>B</></></>"
        );
        // A style between them, written in the note or reopened there, changes nothing.
        assert_eq!(
            tree(
                r#"<ruby><em><p epub:type="footnote" id="a">A<aside epub:type="footnote" id="b">B"#
            ),
            "<ruby~><em~></></><p~><em~>A</></><aside~><em~>B</></>"
        );
    }

    #[test]
    fn end_tags_close_the_nearest_match_or_are_ignored() {
        assert_eq!(tree("<div><span>a</div>b"), "<div><span~>a</></>b");
        // A block end tag that finds nothing stays as a marker and closes nothing; an inline
        // one leaves no trace.
        assert_eq!(tree("<span></section>x"), "<span~></Section?>x</>");
        assert_eq!(tree("<div>a</p>b"), "<div~>a</P?>b</>");
        assert_eq!(
            tree("<div><div><div>a</q></span>b</div>"),
            "<div~><div~><div>ab</></></>"
        );
        // Inside pruned content in the body, an end tag closes the innermost element.
        assert_eq!(
            tree("<div hidden=\"\"><em>a</p>b</div>c"),
            "<div><em~>a</>b</>c"
        );
        // A block end tag does, and ends the table with its block.
        assert_eq!(
            tree("<div><table><tr><td>a</div>b</td></tr></table>"),
            "<div><table~><tr~><td~>a</></></></>b</Td?></Tr?></Table?>"
        );
        // It does reach past an unclosed table, which then ends with its ancestor.
        assert_eq!(
            tree("<blockquote><table><tr><td>a</td></tr></blockquote>b"),
            "<blockquote><table~><tr><td>a</></></></>b"
        );
    }

    #[test]
    fn unclosed_head_ends_at_body_content_or_text() {
        assert_eq!(
            tree("<html><head><title>T</title><p>x</p></html>"),
            "<html><head~><title>T</></><p>x</></>"
        );
        assert_eq!(
            tree("<html><head><title>T</title>Hello <em>you</em></html>"),
            "<html><head~><title>T</></>Hello <em>you</></>"
        );
        // Inside `<title>`, only body content ends the head, and other tags are raw text.
        assert_eq!(
            tree("<head><title>A<span>B</span></title></head>"),
            "<head><title>AB</></>"
        );
        // Nothing ends it inside `<script>`.
        assert_eq!(
            tree("<head><script><p>x</p><script>y</script></head>"),
            "<head><script>xy</></>"
        );
        // A `<head>` after `<body>` is dropped and its children stay in the body.
        assert_eq!(
            tree("<body><head><title>T</title></head>x</body>"),
            "<body><title>T</>x</>"
        );
    }

    #[test]
    fn an_element_the_tag_table_does_not_know_stays_in_the_head() {
        // In a head that closes, its text is head content.
        assert_eq!(
            tree(
                "<html><head><title>T</title><x-data>internal</x-data></head><body><p>Text</p></body></html>"
            ),
            "<html><head><title>T</><x-data>internal</></><body><p>Text</></></>"
        );
        // In a head that never closes, only body content inside it ends the head.
        assert_eq!(
            tree(
                "<html><head><title>T</title><x-data>internal<em>x</em></x-data><p>Text</p></html>"
            ),
            "<html><head~><title>T</><x-data>internal<em>x</></></><p>Text</></>"
        );
        // A known inline element still ends an unclosed head and starts the body.
        assert_eq!(
            tree("<html><head><title>T</title><em>Inline</em> first</html>"),
            "<html><head~><title>T</></><em>Inline</> first</>"
        );
    }

    #[test]
    fn nesting_past_the_cap_stays_flat_and_keeps_pairing_end_tags() {
        let depth = MAX_NESTING_DEPTH + 20;
        let mut xhtml = r#"<div id="outer">"#.to_string();
        xhtml.push_str(&"<div>".repeat(depth));
        xhtml.push_str("<p>deep</p>");
        xhtml.push_str(&"</div>".repeat(depth));
        xhtml.push_str("<p>inside</p></div><p>outside</p>");
        let built = build(&xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
        let dom = built.dom;
        fn max_depth(dom: &Dom, n: NodeId) -> usize {
            dom.children(n)
                .filter(|&c| dom.is_element(c))
                .map(|c| 1 + max_depth(dom, c))
                .max()
                .unwrap_or(0)
        }
        assert_eq!(max_depth(&dom, ROOT), MAX_NESTING_DEPTH);
        let texts_of = |n: NodeId| -> Vec<String> {
            dom.children(n)
                .filter(|&c| dom.tag(c) == Tag::P)
                .map(|c| dom.children(c).map(|t| dom.text(t)).collect())
                .collect()
        };
        // The over-deep paragraph keeps its text, and every `</div>` closed one of the deep
        // divs, so the next paragraph is still inside the outer one.
        let outer = dom.children(ROOT).next().unwrap();
        assert_eq!(dom.attr(outer, "id"), Some("outer"));
        assert_eq!(texts_of(outer), vec!["inside".to_string()]);
        assert_eq!(texts_of(ROOT), vec!["outside".to_string()]);
        fn texts_in_order(dom: &Dom, n: NodeId, out: &mut Vec<String>) {
            for c in dom.children(n) {
                if dom.is_text(c) {
                    out.push(dom.text(c).to_string());
                } else {
                    texts_in_order(dom, c, out);
                }
            }
        }
        let mut all = Vec::new();
        texts_in_order(&dom, ROOT, &mut all);
        assert_eq!(all, vec!["deep", "inside", "outside"]);
    }

    #[test]
    fn every_start_tag_stray_block_end_and_text_node_is_charged_once() {
        let mut budget = ImportContentBudget::new();
        // 4 elements (`<a/>`, `<b>`, `<b>`, `<c>`) + 1 stray block end (`</p>`) + 1 text node (`x`).
        build("<a/><b><b><c>x</c></p></q>", "t.xhtml", &mut budget).unwrap();
        let mut spent = ImportContentBudget::new();
        for _ in 0..6 {
            spent.add_xml_element().unwrap();
        }
        assert_eq!(format!("{budget:?}"), format!("{spent:?}"));

        // Adjacent unstyled text chunks split only by comments merge into one DOM text node and
        // charge only once.
        let mut merged_budget = ImportContentBudget::new();
        build(
            "<p>a<!-- c -->b<!-- d -->c</p>",
            "t.xhtml",
            &mut merged_budget,
        )
        .unwrap();
        let mut merged_spent = ImportContentBudget::new();
        for _ in 0..2 {
            merged_spent.add_xml_element().unwrap();
        }
        assert_eq!(format!("{merged_budget:?}"), format!("{merged_spent:?}"));
    }

    #[test]
    fn end_tags_with_nothing_to_close_never_fail_the_document() {
        for (xhtml, expected) in [
            (
                "<section>a</span></SECTION><p>b</p>",
                "<section>a</><p>b</>",
            ),
            (
                "<x:html><body>a</em></b></body></x:html>",
                "<html><body>a</></>",
            ),
            ("<p>a</p></div><p>b</p>", "<p>a</></Div?><p>b</>"),
            ("<p>a</span></div><p>b</p>", "<p~>a</Div?></><p>b</>"),
            (
                "<section><p>a</span></em></section><p>b</p>",
                "<section><p~>a</></><p>b</>",
            ),
            (
                "<html><body><p>a</p></body></html></div></span><p>b</p>",
                "<html><body><p>a</></></></Div?><p>b</>",
            ),
        ] {
            let built = build(xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
            assert_eq!(built.error, None, "{xhtml}");
            assert_eq!(tree(xhtml), expected, "{xhtml}");
        }
    }

    #[test]
    fn malformed_xml_keeps_the_tree_before_the_error() {
        let xhtml = "<p>a</span></p><!--";
        let built = build(xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
        assert!(built.error.is_some(), "{xhtml}");
        assert_eq!(built.dom.children(ROOT).count(), 1, "{xhtml}");
    }

    #[test]
    fn inline_end_tags_never_close_a_block() {
        assert_eq!(tree("<span><div>a</span>b</div>"), "<span~><div>ab</></>");
        assert_eq!(tree("<em><p>a</em>b</p>c"), "<em~><p>ab</>c</>");
        assert_eq!(
            tree("<span><table><tr><td>a</span>b</td></tr></table>"),
            "<span~><table><tr><td>ab</></></></>"
        );
        // Inside its block an inline end tag still closes what it names.
        assert_eq!(
            tree("<p><span><em>a</span>b</p>"),
            "<p><span><em~>a</></><em~>b</></>"
        );
    }

    #[test]
    fn ruby_holds_phrasing_content_only() {
        // A block start tag ends the ruby before it opens.
        assert_eq!(
            tree("<p><ruby>a<div>b</div>c</ruby>d</p>"),
            "<p~><ruby~>a</></><div>b</>cd</P?>"
        );
        assert_eq!(
            tree("<ruby>a<rt><hr/>b</rt>c</ruby>d"),
            "<ruby~>a<rt~></></><hr~></>bcd"
        );
        // The end tag of an element around it closes it.
        assert_eq!(
            tree(r#"<aside id="n1"><p><ruby>a<rt>k</rt></p></aside>x"#),
            "<aside><p><ruby~>a<rt>k</></></></>x"
        );
        // `</ruby>` closes every open ruby.
        assert_eq!(
            tree("<ruby><ruby>a</ruby>b</ruby>c"),
            "<ruby><ruby~>a</></>bc"
        );
    }

    #[test]
    fn formatting_a_boundary_closed_reopens_at_the_next_inline_content() {
        assert_eq!(
            tree("<p><em>a</p><p>b</em></p>"),
            "<p><em~>a</></><p><em>b</></>"
        );
        // Whitespace between blocks does not reopen it; the text of the next block does.
        assert_eq!(
            tree("<p><b>a</p> <p>b</p>"),
            "<p><b~>a</></> <p><b~>b</></>"
        );
        // A link around a block keeps its image.
        assert_eq!(
            tree(r#"<p><a href="big.jpg"><div><img src="t.jpg"/></div></a></p>"#),
            "<p~><a~></></><div><a~><img~></></></></P?>"
        );
        // Its own end tag forgets it, and one inside a block it holds ends its run there.
        assert_eq!(tree("<p><em>a</p></em>b"), "<p><em~>a</></>b");
        assert_eq!(
            tree("<div><sup><p>a</sup>b</p></div>c"),
            "<div><sup~><p>ab</></></>c"
        );
        // A note reference does not reopen, so the note is cited once.
        assert_eq!(
            tree(r##"<p><a href="#n1" epub:type="noteref">1</p>x"##),
            "<p><a~>1</></>x"
        );
        // A copy holds no attributes, so it never answers for the original's `id`; it names
        // the original, and so does a copy of a copy.
        let built = build(
            r#"<p><em id="x" class="c">a</p><p>b</p>c"#,
            "t.xhtml",
            &mut ImportContentBudget::new(),
        )
        .unwrap();
        let dom = &built.dom;
        let ems: Vec<NodeId> = dom.elements().filter(|&n| dom.tag(n) == Tag::Em).collect();
        assert_eq!(ems.len(), 3);
        assert_eq!(dom.copy_of(ems[0]), None);
        for &copy in &ems[1..] {
            assert_eq!(dom.copy_of(copy), Some(ems[0]));
            assert_eq!(dom.attrs(copy).count(), 0);
        }
        // At most three entries share a name.
        assert_eq!(
            tree(&format!("<p>{}a</p>b", "<i>".repeat(8))),
            format!(
                "<p>{}a{}</>{}b{}",
                "<i~>".repeat(8),
                "</>".repeat(8),
                "<i~>".repeat(3),
                "</>".repeat(3)
            )
        );
    }

    #[test]
    fn open_elements_never_pass_the_cap_so_building_stays_linear() {
        let n = 5_000;
        let shapes = [
            "<tbody>".repeat(n),
            "<span>".repeat(n) + &"<hr/>".repeat(n),
            "<span>".repeat(n) + &"</q>".repeat(n),
            "<p><b><i>".repeat(n) + &"</p>".repeat(n),
            "<head>".to_string() + &"<html>".repeat(n),
        ];
        for xhtml in shapes {
            let mut b = Builder::new(xhtml.len());
            let error = b
                .read(&xhtml, "t.xhtml", &mut ImportContentBudget::new())
                .unwrap();
            assert_eq!(error, None);
            // Every scan of the open elements is bounded by the stack, and the remembered
            // formatting by the names it may hold.
            assert!(b.stack.len() <= MAX_OPEN, "{} open", b.stack.len());
            assert!(b.reopen.len() <= 7 * MAX_REOPENED_FORMATTING_PER_NAME);
        }
        // Pruned content past the cap stays out of the tree.
        let deep = "<div>".repeat(MAX_NESTING_DEPTH);
        let built = build(
            &format!("{deep}<script>a<p>b</p></script>c"),
            "t.xhtml",
            &mut ImportContentBudget::new(),
        )
        .unwrap();
        let texts: Vec<&str> = (0..built.dom.nodes.len() as u32)
            .map(NodeId)
            .filter(|&n| built.dom.is_text(n))
            .map(|n| built.dom.text(n))
            .collect();
        assert_eq!(texts, ["c"]);
    }

    #[test]
    fn character_references_and_unmatched_inline_ends_add_no_nodes() {
        let n = 10_000;
        // The XML reader pops one element per end tag, so the unmatched ends need as many
        // elements open.
        let xhtml = format!(
            "<div>{}<p>{}</p>{}</div>",
            "<span>".repeat(n),
            "&lt;a&amp;".repeat(n),
            "</q>".repeat(n)
        );
        let built = build(&xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
        assert_eq!(built.error, None);
        // The root, the `<div>`, the spans, the `<p>`, and one text node.
        assert_eq!(built.dom.nodes.len(), n + 4);
        assert_eq!(tree("<p>a &amp; b<![CDATA[ c]]></p>"), "<p>a & b c</>");
    }

    #[test]
    fn arena_node_stays_packed_and_reopened_formatting_is_counted() {
        assert_eq!(std::mem::size_of::<Node>(), 28);
        let built = build(
            "<p><em>a</p><p>b</em></p><p>x<!--c-->y<![CDATA[]]>z</p>",
            "t.xhtml",
            &mut ImportContentBudget::new(),
        )
        .unwrap();
        assert_eq!(built.error, None);
        assert_eq!(built.reopened_formatting, 1);
        // The third paragraph coalesced `x`, `y`, empty CDATA, and `z` into a single text node.
        let third_p = built.dom.children(ROOT).nth(2).unwrap();
        let text_children: Vec<&str> = built
            .dom
            .children(third_p)
            .filter(|&c| built.dom.is_text(c))
            .map(|c| built.dom.text(c))
            .collect();
        assert_eq!(text_children, vec!["xyz"]);
    }

    /// Every word that a missing raw-text end tag keeps out of the flow after a tag is reported,
    /// and nothing is reported when the flow lost no words. The loss is what the same file with
    /// the end tag written in brings to the flow and this one does not.
    #[test]
    fn an_unclosed_raw_text_element_reports_every_word_it_hides() {
        fn flow_words(dom: &Dom, n: NodeId, words: &mut ScriptWordCounter) {
            for child in dom.children(n) {
                if dom.is_text(child) {
                    words.push(dom.text(child));
                    words.push(" ");
                } else if !dom.pruned(child) {
                    flow_words(dom, child, words);
                }
            }
        }
        fn read(xhtml: &str) -> (usize, Option<HiddenText>) {
            let built = build(xhtml, "t.xhtml", &mut ImportContentBudget::new()).unwrap();
            let mut words = ScriptWordCounter::default();
            flow_words(&built.dom, ROOT, &mut words);
            (words.finish(), built.hidden_by_unclosed)
        }
        // `{raw}` stands where the element opens, `{end}` where its end tag belongs.
        let contexts = [
            "<html><head>{raw}var a = 1;{end}<meta charset=\"utf-8\"/>\n<body><p>One two three</p>\n<p>four</p></body></html>",
            "<html><head>{raw}var a = 1;{end}</head><body><p>One two</p></body></html>",
            "<html><head><title>T</title>{raw}x{end}\n<link rel=\"a\"/>\n</head><body><p>One</p></body></html>",
            "<html><body><p>Lead</p>\n{raw}var a = 1;{end}\n<p>One two three</p>\n<p>four <script>x y</script>five</p></body></html>",
            "<html><body><div><p>Lead</p>\n{raw}p {{}}{end}\n<p>One two</p>\n<p>three</p></div>\n<p>After</p></body></html>",
            "<html><body><p>Lead {raw}x{end} <em>tail</em> end</p>\n<p>One two</p></body></html>",
            "<html><body><p>Lead</p>\n{raw}x{end}</body></html>",
            "<html><body><p>Lead</p>\n{raw}x{end}\n<p>Ends in the open \u{4e00}\u{4e8c}\u{4e09}\u{56db}",
        ];
        let mut reported = 0;
        for element in ["script", "style", "title", "noscript"] {
            for context in contexts {
                let fill = |end: &str| {
                    context
                        .replace("{raw}", &format!("<{element}>"))
                        .replace("{end}", end)
                        .replace("{{}}", "{}")
                };
                let (closed_words, closed_hidden) = read(&fill(&format!("</{element}>")));
                let (open_words, open_hidden) = read(&fill(""));
                assert_eq!(closed_hidden, None, "{element} in {context}");
                let lost = closed_words - open_words;
                let expected = (lost > 0).then_some(HiddenText {
                    element,
                    words: lost,
                });
                assert_eq!(open_hidden, expected, "{element} in {context}");
                reported += usize::from(expected.is_some());
            }
        }
        assert!(reported >= 12, "only {reported} cases hid text");
        // Text before the first tag inside the element cannot be told from its own content.
        assert_eq!(read("<p>Lead <script>x tail</p>").1, None);
    }
}
