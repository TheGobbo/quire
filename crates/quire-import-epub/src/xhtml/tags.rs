//! Tag semantics for the XHTML arena DOM: one table of what each known element is, plus the
//! attribute predicates that the passes ask of a single element.

use std::borrow::Cow;

use quire_core::model::NodeKind;

use crate::css::declares_display_none;

use super::dom::{Dom, NodeId};

/// Every element the importer treats specially, in the order of `TAGS`, which is sorted by name.
/// Anything else is `Other` and behaves as an unknown inline element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Tag {
    A,
    Area,
    Article,
    Aside,
    Audio,
    B,
    Base,
    Blockquote,
    Body,
    Br,
    Button,
    Caption,
    Center,
    Col,
    Colgroup,
    Dd,
    Desc,
    Div,
    Dl,
    Dt,
    Em,
    Embed,
    Figcaption,
    Figure,
    Footer,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Head,
    Header,
    Hr,
    Html,
    I,
    Iframe,
    Image,
    Img,
    Input,
    Li,
    Link,
    Main,
    Meta,
    Metadata,
    Nav,
    Noscript,
    Object,
    Ol,
    P,
    Param,
    Pre,
    Rb,
    Rp,
    Rt,
    Ruby,
    Script,
    Section,
    Source,
    Span,
    Strong,
    Style,
    Sub,
    Sup,
    Svg,
    Table,
    Tbody,
    Td,
    Template,
    Tfoot,
    Th,
    Thead,
    Title,
    Tr,
    Track,
    Ul,
    Video,
    Wbr,
    Other,
}

/// How an element takes part in tree construction and lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TagKind {
    /// Never has children; an end tag for it is ignored.
    Void,
    /// Phrasing content. Implicit closes and the `</p>` scope pass through it.
    Inline,
    /// A block or structural element. Implicit closes stop at it.
    Block,
    /// A table part (`caption`, `colgroup`, row groups, rows, cells).
    TablePart,
    /// A list or list part.
    ListPart,
    /// Content that never reaches the body flow (`script`, `style`, `title`, embedded media).
    Skipped,
}

/// What a start tag closes before it opens.
#[derive(Clone, Copy)]
pub(super) enum Close {
    Nothing,
    /// The nearest open `<p>`, unless a non-inline element or a text style sits between. A
    /// block that starts inside an emphasis keeps that style, so the style stays open around it.
    Para,
    /// The nearest open `<p>` or heading, with the same barrier.
    TextBlock,
    /// The open item of its list (non-inline elements other than `<div>` and `<p>` bar the
    /// way), then any `<p>` it would sit in.
    Item,
    /// The open `<dt>` or `<dd>`, then any `<p>`, as for `Item`.
    DefItem,
    /// The open cell of its row.
    Cell,
    /// The open row or caption of its table.
    Row,
    /// Everything inside the nearest open `<table>`, unless a cell sits between them.
    Caption,
    /// Everything inside the nearest open `<table>`.
    RowGroup,
}

/// The open elements an end tag may not reach past when it looks for the element it closes.
#[derive(Clone, Copy)]
enum EndScope {
    /// Any non-inline element (`</p>` and every inline end tag): the end of a phrase never
    /// closes the block it sits in.
    Phrase,
    /// A list, table, cell, or caption (`</li>`).
    List,
    /// A definition list, table, cell, or caption (`</dt>`, `</dd>`).
    DefList,
    /// A table (`</td>`, `</tr>`, ...).
    Table,
    /// Nothing: a block-level end tag also ends a table its block holds, closed or not.
    Free,
    /// A cell or caption.
    Cell,
}

/// Block containers that hold other blocks and have no block of their own.
const CONTAINER: u16 = 1;
/// `text-align` and `align` resolve to a frame that descendants inherit.
const ALIGN: u16 = 1 << 2;
/// May sit in `<head>`; any other start tag ends a `<head>` that the document never closed.
const HEAD: u16 = 1 << 3;
/// Head child whose content is raw: nothing inside it ends the `<head>`.
const RAW_HEAD: u16 = 1 << 4;
/// Can only live in the body; inside an open `<title>` or `<style>` of an unclosed `<head>` it
/// ends the head.
const BODY_ONLY: u16 = 1 << 5;
/// Ends an unclosed `<table>` when it starts outside the table's cells.
const TABLE_BREAK: u16 = 1 << 6;
/// Inside a note definition its content is a line of its own.
const NOTE_BLOCK: u16 = 1 << 7;

const BOX: u16 = CONTAINER | ALIGN | BODY_ONLY | NOTE_BLOCK;
const HEADING: u16 = ALIGN | BODY_ONLY | TABLE_BREAK | NOTE_BLOCK;

struct Spec {
    name: &'static str,
    tag: Tag,
    kind: TagKind,
    flags: u16,
    close: Close,
    end: EndScope,
}

const fn row(
    name: &'static str,
    tag: Tag,
    kind: TagKind,
    flags: u16,
    close: Close,
    end: EndScope,
) -> Spec {
    Spec {
        name,
        tag,
        kind,
        flags,
        close,
        end,
    }
}

use Close as C;
use EndScope as E;
use Tag as T;
use TagKind::{Block, Inline, ListPart, Skipped, TablePart, Void};

#[rustfmt::skip]
static TAGS: [Spec; T::Other as usize] = [
    row("a", T::A, Inline, 0, C::Nothing, E::Phrase),
    row("area", T::Area, Void, 0, C::Nothing, E::Cell),
    row("article", T::Article, Block, BOX, C::Para, E::Free),
    row("aside", T::Aside, Block, BOX, C::Para, E::Free),
    row("audio", T::Audio, Skipped, 0, C::Nothing, E::Cell),
    row("b", T::B, Inline, 0, C::Nothing, E::Phrase),
    row("base", T::Base, Void, HEAD, C::Nothing, E::Cell),
    row("blockquote", T::Blockquote, Block, ALIGN | BODY_ONLY | TABLE_BREAK | NOTE_BLOCK, C::TextBlock, E::Free),
    row("body", T::Body, Block, ALIGN | BODY_ONLY, C::Nothing, E::Free),
    row("br", T::Br, Void, 0, C::Nothing, E::Cell),
    row("button", T::Button, Skipped, 0, C::Nothing, E::Cell),
    row("caption", T::Caption, TablePart, ALIGN, C::Caption, E::Table),
    row("center", T::Center, Block, CONTAINER | ALIGN | BODY_ONLY, C::Para, E::Free),
    row("col", T::Col, Void, 0, C::Nothing, E::Cell),
    row("colgroup", T::Colgroup, TablePart, 0, C::RowGroup, E::Table),
    row("dd", T::Dd, ListPart, NOTE_BLOCK, C::DefItem, E::DefList),
    row("desc", T::Desc, Inline, 0, C::Nothing, E::Phrase),
    row("div", T::Div, Block, BOX, C::Para, E::Free),
    row("dl", T::Dl, ListPart, BODY_ONLY | TABLE_BREAK, C::Nothing, E::Cell),
    row("dt", T::Dt, ListPart, NOTE_BLOCK, C::DefItem, E::DefList),
    row("em", T::Em, Inline, 0, C::Nothing, E::Phrase),
    row("embed", T::Embed, Void, 0, C::Nothing, E::Cell),
    row("figcaption", T::Figcaption, Block, NOTE_BLOCK, C::Nothing, E::Cell),
    row("figure", T::Figure, Block, BODY_ONLY | NOTE_BLOCK, C::TextBlock, E::Free),
    row("footer", T::Footer, Block, BOX, C::Para, E::Free),
    row("h1", T::H1, Block, HEADING, C::TextBlock, E::Cell),
    row("h2", T::H2, Block, HEADING, C::TextBlock, E::Cell),
    row("h3", T::H3, Block, HEADING, C::TextBlock, E::Cell),
    row("h4", T::H4, Block, HEADING, C::TextBlock, E::Cell),
    row("h5", T::H5, Block, HEADING, C::TextBlock, E::Cell),
    row("h6", T::H6, Block, HEADING, C::TextBlock, E::Cell),
    row("head", T::Head, Block, HEAD, C::Nothing, E::Free),
    row("header", T::Header, Block, BOX, C::Para, E::Free),
    row("hr", T::Hr, Void, BODY_ONLY | TABLE_BREAK | NOTE_BLOCK, C::TextBlock, E::Cell),
    row("html", T::Html, Block, HEAD, C::Nothing, E::Free),
    row("i", T::I, Inline, 0, C::Nothing, E::Phrase),
    row("iframe", T::Iframe, Skipped, 0, C::Nothing, E::Cell),
    row("image", T::Image, Inline, 0, C::Nothing, E::Phrase),
    row("img", T::Img, Void, BODY_ONLY, C::Nothing, E::Cell),
    row("input", T::Input, Void, 0, C::Nothing, E::Cell),
    row("li", T::Li, ListPart, BODY_ONLY | NOTE_BLOCK, C::Item, E::List),
    row("link", T::Link, Void, HEAD, C::Nothing, E::Cell),
    row("main", T::Main, Block, CONTAINER | ALIGN | BODY_ONLY, C::Para, E::Free),
    row("meta", T::Meta, Void, HEAD, C::Nothing, E::Cell),
    row("metadata", T::Metadata, Inline, 0, C::Nothing, E::Phrase),
    row("nav", T::Nav, Block, NOTE_BLOCK, C::Nothing, E::Free),
    row("noscript", T::Noscript, Skipped, HEAD | RAW_HEAD, C::Nothing, E::Cell),
    row("object", T::Object, Skipped, 0, C::Nothing, E::Cell),
    row("ol", T::Ol, ListPart, BODY_ONLY | TABLE_BREAK, C::TextBlock, E::Cell),
    row("p", T::P, Block, ALIGN | BODY_ONLY | TABLE_BREAK | NOTE_BLOCK, C::TextBlock, E::Phrase),
    row("param", T::Param, Void, 0, C::Nothing, E::Cell),
    row("pre", T::Pre, Block, BODY_ONLY | TABLE_BREAK | NOTE_BLOCK, C::Nothing, E::Cell),
    row("rb", T::Rb, Inline, 0, C::Nothing, E::Phrase),
    row("rp", T::Rp, Inline, 0, C::Nothing, E::Phrase),
    row("rt", T::Rt, Inline, 0, C::Nothing, E::Phrase),
    row("ruby", T::Ruby, Inline, 0, C::Nothing, E::Phrase),
    row("script", T::Script, Skipped, HEAD | RAW_HEAD, C::Nothing, E::Cell),
    row("section", T::Section, Block, BOX, C::Para, E::Free),
    row("source", T::Source, Void, 0, C::Nothing, E::Cell),
    row("span", T::Span, Inline, 0, C::Nothing, E::Phrase),
    row("strong", T::Strong, Inline, 0, C::Nothing, E::Phrase),
    row("style", T::Style, Skipped, HEAD, C::Nothing, E::Cell),
    row("sub", T::Sub, Inline, 0, C::Nothing, E::Phrase),
    row("sup", T::Sup, Inline, 0, C::Nothing, E::Phrase),
    row("svg", T::Svg, Block, BODY_ONLY, C::Nothing, E::Cell),
    row("table", T::Table, Block, BODY_ONLY | TABLE_BREAK, C::TextBlock, E::Free),
    row("tbody", T::Tbody, TablePart, 0, C::RowGroup, E::Table),
    row("td", T::Td, TablePart, NOTE_BLOCK, C::Cell, E::Table),
    row("template", T::Template, Inline, HEAD | RAW_HEAD, C::Nothing, E::Phrase),
    row("tfoot", T::Tfoot, TablePart, 0, C::RowGroup, E::Table),
    row("th", T::Th, TablePart, NOTE_BLOCK, C::Cell, E::Table),
    row("thead", T::Thead, TablePart, 0, C::RowGroup, E::Table),
    row("title", T::Title, Skipped, HEAD, C::Nothing, E::Cell),
    row("tr", T::Tr, TablePart, NOTE_BLOCK, C::Row, E::Table),
    row("track", T::Track, Void, 0, C::Nothing, E::Cell),
    row("ul", T::Ul, ListPart, BODY_ONLY | TABLE_BREAK, C::TextBlock, E::Cell),
    row("video", T::Video, Skipped, 0, C::Nothing, E::Cell),
    row("wbr", T::Wbr, Void, 0, C::Nothing, E::Cell),
];

const OTHER: Spec = row("", T::Other, Inline, 0, C::Nothing, E::Phrase);

/// A set of tags as bits, one per `Tag` discriminant.
pub(super) type TagSet = u128;

const fn set(tags: &[Tag]) -> TagSet {
    let mut s = 0;
    let mut i = 0;
    while i < tags.len() {
        s |= (1 as TagSet) << tags[i] as u8;
        i += 1;
    }
    s
}

const NON_INLINE: TagSet = {
    let mut s = 0;
    let mut i = 0;
    while i < TAGS.len() {
        if !matches!(TAGS[i].kind, Inline) {
            s |= (1 as TagSet) << i;
        }
        i += 1;
    }
    s
};
/// Text styles. Lowering gives each text node inside one its own styled inline.
pub(super) const STYLES: TagSet = set(&[T::Em, T::I, T::Strong, T::B, T::Sup, T::Sub]);
/// Formatting that a block boundary does not end: closed by one, it reopens at the next
/// inline content, as HTML reconstructs its active formatting elements.
const REOPENED: TagSet = STYLES | set(&[T::A]);
const HEADINGS: TagSet = set(&[T::H1, T::H2, T::H3, T::H4, T::H5, T::H6]);
const PARA: TagSet = set(&[T::P]);
/// A text style stays open around a block that starts inside it.
pub(super) const PARA_SCOPE: TagSet = NON_INLINE | STYLES;
const ITEM_SCOPE: TagSet = NON_INLINE & !set(&[T::Div, T::P]);
const TABLE: TagSet = set(&[T::Table]);

impl Close {
    /// The elements this rule closes, the elements it may not reach past, and whether it then
    /// closes a `<p>` too. Empty for the rules that close up to a table.
    pub(super) fn sets(self) -> (TagSet, TagSet, bool) {
        match self {
            C::Nothing | C::Caption | C::RowGroup => (0, 0, false),
            C::Para => (PARA, PARA_SCOPE, false),
            C::TextBlock => (PARA | HEADINGS, PARA_SCOPE, false),
            C::Item => (set(&[T::Li]), ITEM_SCOPE, true),
            C::DefItem => (set(&[T::Dt, T::Dd]), ITEM_SCOPE, true),
            C::Cell => (
                set(&[T::Td, T::Th]),
                set(&[T::Tr, T::Table, T::Thead, T::Tbody, T::Tfoot]),
                false,
            ),
            C::Row => (set(&[T::Tr, T::Caption]), TABLE, false),
        }
    }
}

impl Tag {
    pub(super) fn from_name(name: &str) -> Self {
        TAGS.binary_search_by(|s| s.name.cmp(name))
            .map_or(Self::Other, |i| TAGS[i].tag)
    }

    fn spec(self) -> &'static Spec {
        TAGS.get(self as usize).unwrap_or(&OTHER)
    }

    fn has(self, flag: u16) -> bool {
        self.spec().flags & flag != 0
    }

    pub(super) fn bit(self) -> TagSet {
        1 << self as u8
    }

    pub(super) fn kind(self) -> TagKind {
        self.spec().kind
    }

    pub(super) fn close(self) -> Close {
        self.spec().close
    }

    /// The open elements this end tag may not reach past.
    pub(super) fn end_barrier(self) -> TagSet {
        match self.spec().end {
            E::Phrase => NON_INLINE,
            E::List => set(&[T::Ul, T::Ol, T::Table, T::Td, T::Th, T::Caption]),
            E::DefList => set(&[T::Dl, T::Table, T::Td, T::Th, T::Caption]),
            E::Table => TABLE,
            E::Free => 0,
            E::Cell => set(&[T::Td, T::Th, T::Caption]),
        }
    }

    pub(super) fn name(self) -> &'static str {
        self.spec().name
    }

    pub(super) fn is_void(self) -> bool {
        self.kind() == TagKind::Void
    }

    pub(super) fn is_inline(self) -> bool {
        self.kind() == TagKind::Inline
    }

    /// Phrasing content: an inline element, or a void one that is not a block (`<hr/>`).
    pub(super) fn is_phrasing(self) -> bool {
        match self.kind() {
            TagKind::Inline => true,
            TagKind::Void => self != T::Hr,
            _ => false,
        }
    }

    /// Neither phrasing nor pruned: its start tag ends an open `<ruby>`, which holds phrasing
    /// content only, and its end tag ends the paragraph open where it stands. Inside a table
    /// cell, caption, or list item, whose text is one run, its start and end separate words.
    pub(super) fn is_block_level(self) -> bool {
        !self.is_phrasing() && self.kind() != TagKind::Skipped
    }

    /// Media the importer cannot print, which a reader shows where it stands.
    pub(super) fn is_embedded_media(self) -> bool {
        matches!(
            self,
            T::Audio | T::Button | T::Iframe | T::Object | T::Video
        )
    }

    /// Formatting that reopens after a block boundary closes it (see `REOPENED`).
    pub(super) fn is_reopened(self) -> bool {
        self.bit() & REOPENED != 0
    }

    pub(super) fn heading_level(self) -> Option<u8> {
        (self.bit() & HEADINGS != 0).then(|| self as u8 - T::H1 as u8 + 1)
    }

    pub(super) fn is_block_container(self) -> bool {
        self.has(CONTAINER)
    }

    pub(super) fn is_align_container(self) -> bool {
        self.has(ALIGN)
    }

    pub(super) fn is_head_content(self) -> bool {
        self.has(HEAD)
    }

    pub(super) fn is_raw_head_child(self) -> bool {
        self.has(RAW_HEAD)
    }

    pub(super) fn is_body_content(self) -> bool {
        self.has(BODY_ONLY)
    }

    pub(super) fn breaks_unclosed_table(self) -> bool {
        self.has(TABLE_BREAK)
    }

    pub(super) fn is_note_block(self) -> bool {
        self.has(NOTE_BLOCK)
    }
}

/// What an element's own tag and attributes decide, read once when the DOM is built. Passes
/// test these bits instead of reading attributes again.
pub(super) mod mark {
    /// A note definition (`epub:type="footnote"`, `role="doc-footnote"`, ...).
    pub(in super::super) const NOTE_DEF: u16 = 1;
    /// An HTML footnotes list whose `<li id>` items are notes.
    pub(in super::super) const NOTES_LIST: u16 = 1 << 1;
    /// An endnotes container that becomes its own section.
    pub(in super::super) const NOTES: u16 = 1 << 2;
    pub(in super::super) const PG_HEADER: u16 = 1 << 3;
    pub(in super::super) const PG_FOOTER: u16 = 1 << 4;
    /// An explicit front-matter wrapper such as AO3's preface.
    pub(in super::super) const FRONTMATTER: u16 = 1 << 5;
    /// An `<h1 class="quire-chapter-title">`.
    pub(in super::super) const CHAPTER_TITLE: u16 = 1 << 6;
    pub(in super::super) const FIGURE: u16 = 1 << 7;
    pub(in super::super) const FIGURE_CAPTION: u16 = 1 << 8;
    pub(in super::super) const NOTEREF: u16 = 1 << 9;
    pub(in super::super) const BACKLINK: u16 = 1 << 10;
    /// A `<p>` or `<li>` whose text is kept literally (`quire-literal-p`, `quire-literal-li`).
    pub(in super::super) const LITERAL: u16 = 1 << 11;
    /// A `<section>` of a node with no title of its own ([`crate::UNTITLED_CLASS`]).
    pub(in super::super) const UNTITLED: u16 = 1 << 12;
    /// A block whose class names one note (`footnote`, `endnote-text`, `MsoFootnoteText`).
    pub(in super::super) const NOTE_CLASS: u16 = 1 << 13;
    /// An element whose class says it holds notes (`notes`, `endnotes`, `rearnotes`).
    pub(in super::super) const NOTE_AREA: u16 = 1 << 14;
}

/// The part of a class that names its role: lowercase letters without separators or a trailing
/// number, so `Footnote-Text1` reads as `footnotetext`.
fn class_role(class: &str) -> String {
    let letters: String = class
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    letters
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

fn contains_ascii_icase(haystack: &str, needle_lower: &[u8]) -> bool {
    haystack
        .as_bytes()
        .windows(needle_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// The `NOTE_CLASS` and `NOTE_AREA` marks that the classes of an element with `tag` give it.
fn note_class_marks(tag: Tag, raw_class: Option<&str>) -> u16 {
    const NOTE: &[&str] = &[
        "footnote",
        "endnote",
        "rearnote",
        "footnotetext",
        "endnotetext",
        "rearnotetext",
        "footnotebody",
        "endnotebody",
        "footnotepara",
        "footnoteparagraph",
        "footnoteitem",
        "endnoteitem",
        "footnotedefinition",
        "fn",
        "fntext",
        "ftn",
        "calibrefootnote",
        "calibreendnote",
        "idfootnote",
        "idendnote",
        "msofootnotetext",
        "msoendnotetext",
    ];
    const NOTES: &[&str] = &[
        "notes",
        "footnotes",
        "endnotes",
        "rearnotes",
        "chapternotes",
        "footnotesection",
        "endnotesection",
        "notessection",
        "idfootnotes",
        "idendnotes",
    ];
    let holds_blocks = matches!(tag, Tag::Aside | Tag::Div | Tag::Section);
    let is_block = holds_blocks || matches!(tag, Tag::Li | Tag::P);
    let is_container = holds_blocks
        || matches!(
            tag,
            Tag::Body | Tag::Main | Tag::Article | Tag::Ol | Tag::Ul
        );
    if !is_block && !is_container {
        return 0;
    }
    let Some(raw) = raw_class else {
        return 0;
    };
    let mut marks = 0;
    for class in raw.split_whitespace() {
        let bytes = class.as_bytes();
        let maybe_note = contains_ascii_icase(class, b"note")
            || (bytes.len() >= 2 && bytes[..2].eq_ignore_ascii_case(b"fn"))
            || (bytes.len() >= 3 && bytes[..3].eq_ignore_ascii_case(b"ftn"));
        if !maybe_note {
            continue;
        }
        let role = class_role(class);
        if is_block && NOTE.contains(&role.as_str()) {
            marks |= mark::NOTE_CLASS;
        }
        if is_container && NOTES.contains(&role.as_str()) {
            marks |= mark::NOTE_AREA;
        }
    }
    marks
}

pub(super) fn element_marks(dom: &Dom, n: NodeId) -> u16 {
    let [mut id, mut class, mut etype, mut role] = [None; 4];
    for (key, value) in dom.attrs(n) {
        if key == "epub:type" || key.ends_with(":type") {
            etype.get_or_insert(value);
            continue;
        }
        let slot = match crate::opf::local_name(key) {
            "id" => &mut id,
            "class" => &mut class,
            "role" => &mut role,
            _ => continue,
        };
        slot.get_or_insert(value);
    }
    fn has(raw: Option<&str>, wanted: &[&str]) -> bool {
        raw.is_some_and(|s| {
            s.split_whitespace()
                .any(|tok| wanted.iter().any(|w| tok.eq_ignore_ascii_case(w)))
        })
    }
    let tag = dom.tag(n);
    let id = id.unwrap_or_default();
    let notes_class = has(class, &["footnotes", "endnotes"]);
    let pg = has(class, &["pg-boilerplate"]);
    let mut marks = note_class_marks(tag, class);
    let mut set = |bit: u16, on: bool| {
        if on {
            marks |= bit;
        }
    };
    let mut is_notes_container = false;
    if matches!(
        tag,
        Tag::Aside | Tag::Div | Tag::Section | Tag::Ol | Tag::Ul
    ) {
        const NOTES_TOKENS: &[&str] = &[
            "endnotes",
            "footnotes",
            "rearnotes",
            "doc-endnotes",
            "doc-footnotes",
        ];
        is_notes_container = has(etype, NOTES_TOKENS) || has(role, NOTES_TOKENS) || notes_class;
        set(mark::NOTES_LIST, is_notes_container);
        set(mark::NOTES, is_notes_container);
    }
    if !is_notes_container && matches!(tag, Tag::Aside | Tag::Div | Tag::Section | Tag::Li | Tag::P)
    {
        set(
            mark::NOTE_DEF,
            has(etype, &["footnote", "endnote", "rearnote", "note"])
                || has(role, &["doc-footnote", "doc-endnote"]),
        );
    }
    if matches!(tag, Tag::Header | Tag::Section | Tag::Footer | Tag::Div) {
        let footer = id.eq_ignore_ascii_case("pg-footer")
            || id
                .as_bytes()
                .get(..10)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"pg-footer-"))
            || id.eq_ignore_ascii_case("pg-end-separator")
            || (pg && (has(class, &["pgfooter"]) || tag == Tag::Footer));
        let header =
            !footer && (id.eq_ignore_ascii_case("pg-header") || (pg && has(class, &["pgheader"])));
        set(mark::PG_HEADER, header);
        set(mark::PG_FOOTER, footer);
    }
    set(
        mark::FRONTMATTER,
        (tag == Tag::Div
            && (id.trim().eq_ignore_ascii_case("preface") || has(class, &["preface"])))
            || (matches!(tag, Tag::Section | Tag::Div) && has(etype, &["frontmatter"])),
    );
    set(
        mark::CHAPTER_TITLE,
        tag == Tag::H1 && has(class, &["quire-chapter-title"]),
    );
    const FIGURE_CLASSES: &[&str] = &[
        "figure",
        "informalfigure",
        "fig",
        "figcenter",
        "figleft",
        "figright",
        "illustration",
        "plate",
    ];
    set(
        mark::FIGURE,
        tag == Tag::Figure || (tag == Tag::Div && has(class, FIGURE_CLASSES)),
    );
    set(
        mark::FIGURE_CAPTION,
        tag == Tag::Figcaption || has(class, &["caption", "figcaption", "figure-title"]),
    );
    if tag == Tag::A {
        set(
            mark::NOTEREF,
            has(etype, &["noteref"])
                || has(role, &["doc-noteref"])
                || has(
                    class,
                    &[
                        "noteref",
                        "footnote-ref",
                        "footnoteref",
                        "endnote-ref",
                        "endnoteref",
                    ],
                ),
        );
        set(
            mark::BACKLINK,
            has(etype, &["backlink"])
                || has(role, &["doc-backlink"])
                || has(class, &["footnote-back", "footnote-backref"]),
        );
    }
    set(
        mark::UNTITLED,
        tag == Tag::Section && has(class, &[crate::UNTITLED_CLASS]),
    );
    set(
        mark::LITERAL,
        (tag == Tag::P && has(class, &["quire-literal-p"]))
            || (tag == Tag::Li && has(class, &["quire-literal-li"])),
    );
    marks
}

const PG_HEADER_TITLE: &str = "Project Gutenberg Header";
const PG_FOOTER_TITLE: &str = "Project Gutenberg Footer";

/// The section title of a Project Gutenberg header or footer wrapper.
pub(super) fn pg_boilerplate_title(dom: &Dom, n: NodeId) -> Option<&'static str> {
    if dom.marked(n, mark::PG_HEADER) {
        Some(PG_HEADER_TITLE)
    } else if dom.marked(n, mark::PG_FOOTER) {
        Some(PG_FOOTER_TITLE)
    } else {
        None
    }
}

/// `s` in ASCII lowercase, copied only when it has an uppercase letter.
pub(super) fn ascii_lowercase(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

/// Returns `true` when a `class` or `epub:type` attribute carries a standalone cover token
/// (such as `cover`, `cover-page`, `x-ebookmaker-cover`, or `frontcover`), without matching
/// unrelated words like `discovery`, `recovery`, or `uncovered`.
pub(super) fn has_cover_token(raw: &str) -> bool {
    const COVER_TOKENS: &[&str] = &[
        "cover",
        "coverpage",
        "coverpg",
        "coverimage",
        "coverimg",
        "covertitle",
        "frontcover",
        "bookcover",
        "backcover",
    ];
    raw.split_whitespace().any(|tok| {
        let lower = ascii_lowercase(tok);
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| {
                let trimmed = part.trim_matches(|c: char| c.is_ascii_digit());
                COVER_TOKENS.contains(&trimmed)
            })
    })
}

/// Returns `true` when a `<style>` element's `media` attribute applies to standard EPUB reading
/// flow (omitted, empty, `all`, or unconditional `screen`), skipping print/speech/device-specific
/// styles such as `<style media="print">` or `<style media="amzn-mobi">`.
///
/// Stylesheets follow a different rule. Inside a sheet every `@media` block is skipped,
/// `@media screen` included, and a manifest stylesheet is read whatever `media` the `<link>`
/// that loads it names.
pub(super) fn is_applicable_style_media(dom: &Dom, n: NodeId) -> bool {
    let Some(raw) = dom.attr(n, "media") else {
        return true;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split(',').any(|query| {
        let mut tokens = query.split_whitespace();
        let Some(first) = tokens.next() else {
            return false;
        };
        let media_type = if first.eq_ignore_ascii_case("only") {
            match tokens.next() {
                Some(next) => next,
                None => return false,
            }
        } else {
            first
        };
        tokens.next().is_none()
            && (media_type.eq_ignore_ascii_case("all") || media_type.eq_ignore_ascii_case("screen"))
    })
}

/// Elements whose subtree never reaches the body flow: skipped tags, `hidden` or
/// `display: none` elements, and SVG children that describe the drawing.
pub(super) fn is_pruned_element(dom: &Dom, n: NodeId, in_svg: bool) -> bool {
    let tag = dom.tag(n);
    tag.kind() == TagKind::Skipped
        || (in_svg && matches!(tag, Tag::Title | Tag::Desc | Tag::Metadata))
        || is_hidden_element(dom, n)
}

fn is_hidden_element(dom: &Dom, n: NodeId) -> bool {
    let mut seen_style = false;
    for (key, value) in dom.attrs(n) {
        let k = crate::opf::local_name(key);
        if k.eq_ignore_ascii_case("hidden") {
            return true;
        }
        if k.eq_ignore_ascii_case("style") && !seen_style {
            seen_style = true;
            if declares_display_none(value) {
                return true;
            }
        }
    }
    false
}

/// The `NodeKind` an `epub:type` on `<body>` or `<section>` declares.
pub(super) fn explicit_section_kind(dom: &Dom, n: NodeId) -> Option<NodeKind> {
    let raw = dom
        .attrs(n)
        .find(|(k, _)| *k == "epub:type" || k.ends_with(":type"))
        .map(|(_, v)| v)?;
    raw.split_whitespace()
        .find_map(|tok| match &*ascii_lowercase(tok) {
            "frontmatter" => Some(NodeKind::FrontMatter),
            "backmatter" => Some(NodeKind::BackMatter),
            "book" => Some(NodeKind::Book),
            "volume" => Some(NodeKind::Volume),
            "part" => Some(NodeKind::Part),
            "chapter" => Some(NodeKind::Chapter),
            _ => None,
        })
}

/// A `<nav>` of the navigation document that reading systems use: the contents, landmarks, or
/// page list.
pub(super) fn is_reading_system_nav(dom: &Dom, n: NodeId) -> bool {
    dom.tag(n) == Tag::Nav
        && dom
            .attrs(n)
            .find(|(k, _)| *k == "epub:type" || k.ends_with(":type"))
            .is_some_and(|(_, v)| {
                v.split_whitespace()
                    .any(|tok| matches!(&*ascii_lowercase(tok), "toc" | "landmarks" | "page-list"))
            })
}

#[cfg(test)]
mod tests {
    use quire_core::importer::Importer;
    use quire_core::importer::budget::ImportContentBudget;

    #[test]
    fn unicode_element_ids_crossing_byte_10_never_panic() {
        // Byte 10 lands mid-codepoint in each id below; parsing must not slice on non-UTF-8 bounds.
        let html = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Unicode IDs</title></head><body>
            <section id="abcdefghié"><p>Accented section.</p></section>
            <div id="chapitre-é-un"><p>French chapter.</p></div>
            <header id="第一章第一節"><p>CJK header.</p></header>
            <footer id="章节测试"><p>CJK footer.</p></footer>
            <div id="PG-FOOTER-99"><p>*** END OF THE PROJECT GUTENBERG EBOOK ***</p></div>
        </body></html>"#;
        let mut budget = ImportContentBudget::new();
        let built =
            super::super::dom::build(html, "ch.xhtml", &mut budget).expect("parse unicode ids");
        assert!(built.error.is_none());
        let work = crate::HtmlImporter
            .import(html.as_bytes())
            .expect("standalone HTML import succeeds on non-ASCII element ids");
        assert!(work.total_words() > 0);
    }
}
