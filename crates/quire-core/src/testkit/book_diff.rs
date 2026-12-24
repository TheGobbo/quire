//! Book comparison for export round-trip tests.
//!
//! Two views of one question, "what did a trip out of Quire and back lose":
//!
//! - [`Inventory`] counts every feature a binder could lose, as Quire prints it: chapters by kind,
//!   nesting, headings, footnotes and where they sit, inline kinds, alignment, code and verse,
//!   images, captions, framing, chapters left out of print, and metadata. Comparing two
//!   inventories with [`Inventory::changes_to`] names each loss or gain by feature, which works on
//!   real books whose trees differ in shape.
//! - [`work_differences`] walks two trees in step and lists every block that differs, for made-up
//!   books where the trip must be exact.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use crate::export::{ExportBlock, resolve_export_blocks};
use crate::importer::postprocess::collapse_inline_ws;
use crate::model::{
    Asset, AssetId, Block, Caption, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind,
    OrderedListStyle, PageDirection, Project, SourceWritingMode, TextAlign, Work,
    image_source_caption, normalize_inlines,
};

/// One countable thing a book can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Feature {
    Title,
    /// The book title, counted only where the same text comes back.
    TitleText,
    Author,
    /// Author names, each counted only where the same name comes back.
    AuthorName,
    Language,
    /// The language tag, counted only where the same tag comes back.
    LanguageTag,
    /// A right-to-left or vertical book. Left-to-right is the default and counts as nothing.
    NonDefaultDirection,
    /// Nodes of one kind, named by [`node_kind_name`].
    Node(&'static str),
    /// A node inside another node (parts holding chapters, chapters holding sections).
    NestedNode,
    NodeTitle,
    /// Node titles, each counted only where a node with the same title text comes back.
    NodeTitleText,
    /// Headings inside chapters by print tier. Levels 1 and 2 count as tier 2, because the
    /// chapter title holds tier 1 and the typesetter draws both levels alike.
    Heading(u8),
    Paragraph,
    /// Non-whitespace characters of body text, titles excluded.
    TextChars,
    /// Visible characters set in italics (counted by text, so regrouping nested styles is no loss).
    EmphasisChars,
    /// Visible characters set in bold.
    StrongChars,
    Superscript,
    Subscript,
    Ruby,
    /// Visible characters of ruby annotations.
    RubyAnnotationChars,
    LineBreak,
    Footnote,
    FootnoteChars,
    /// A footnote whose anchor follows the same words as before.
    FootnoteInPlace,
    /// Paragraphs and headings with one alignment, named by [`align_name`].
    Aligned(&'static str),
    Preformatted,
    PreformattedLanguage,
    SceneBreak,
    BlockQuote,
    OrderedList,
    UnorderedList,
    ListItem,
    /// Ordered lists that start past 1.
    ListStart,
    /// Ordered lists numbered with letters or Roman numerals.
    ListNumbering,
    Table,
    /// Tables with a header row.
    TableHeader,
    TableCell,
    Image,
    ImageAlt,
    /// Pictures with a caption: their own, or a short paragraph under them that the typesetter
    /// prints as the caption.
    Caption,
    /// Visible characters of captions.
    CaptionChars,
    /// An image whose framing (placement, size, rotation, crop, tone) differs from the default.
    ImageFraming,
    /// A chapter that no printed volume holds.
    LeftOutOfPrint,
}

impl fmt::Display for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Feature::Node(kind) => write!(f, "node:{kind}"),
            Feature::Heading(level) => write!(f, "heading:h{level}"),
            Feature::Aligned(align) => write!(f, "aligned:{align}"),
            other => write!(f, "{other:?}"),
        }
    }
}

/// Each node's title as the book prints it and as the Replace report names it: an untitled node
/// gets its numbered fallback, in the language of the volume that prints it.
pub fn printed_titles(project: &Project) -> HashMap<NodeId, String> {
    project
        .work()
        .map(|work| work.resolved_titles_across(&project.volumes))
        .unwrap_or_default()
}

/// Feature key for a node kind. Exhaustive, so a new kind must be named here.
pub fn node_kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::FrontMatter => "front",
        NodeKind::Part => "part",
        NodeKind::Volume => "volume",
        NodeKind::Book => "book",
        NodeKind::Chapter => "chapter",
        NodeKind::BackMatter => "back",
    }
}

/// Feature key for a block alignment. Exhaustive, so a new alignment must be named here.
pub fn align_name(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

/// A feature whose count changed between two books.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub feature: Feature,
    pub before: usize,
    pub after: usize,
}

impl Change {
    pub fn is_loss(&self) -> bool {
        self.after < self.before
    }
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} -> {}", self.feature, self.before, self.after)
    }
}

/// Feature counts of one book. A feature counted by value (the words before each footnote anchor,
/// title and name texts) also keeps each value, so a later book counts only the values it kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    counts: BTreeMap<Feature, usize>,
    values: BTreeMap<Feature, BTreeMap<String, usize>>,
}

/// Characters of text before a footnote anchor that identify where it sits.
const ANCHOR_CONTEXT_CHARS: usize = 24;

impl Inventory {
    /// Counts a literary project, including image framing and chapters left out of print.
    /// A pre-typeset PDF project has no literary features and counts as empty.
    pub fn of_project(project: &Project) -> Self {
        let Some(work) = project.work() else {
            return Self::default();
        };
        let mut inv = Self::of_work_with(work, &project.image_overrides);
        let framed = project
            .image_overrides
            .values()
            .filter(|spec| **spec != ImageSpec::default())
            .count();
        inv.add(Feature::ImageFraming, framed);
        let node_map = work.node_map();
        let printed: HashSet<_> = project
            .volumes
            .iter()
            .flat_map(|vol| {
                Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                    .unwrap_or_else(|_| vol.node_ids.clone())
            })
            .collect();
        let mut left_out = 0;
        visit_nodes(&work.tree, &mut |node, _| {
            let content = !node.blocks.is_empty() || node.children.is_empty();
            if content && !printed.contains(&node.id) {
                left_out += 1;
            }
        });
        inv.add(Feature::LeftOutOfPrint, left_out);
        inv
    }

    /// Counts the manuscript alone: metadata, tree, blocks, and inline kinds.
    pub fn of_work(work: &Work) -> Self {
        Self::of_work_with(work, &BTreeMap::new())
    }

    /// Counts the manuscript with captions as `overrides` print them.
    fn of_work_with(work: &Work, overrides: &BTreeMap<AssetId, ImageSpec>) -> Self {
        let mut inv = Self::default();
        let meta = &work.metadata;
        inv.add(Feature::Title, usize::from(!meta.title.trim().is_empty()));
        if !meta.title.trim().is_empty() {
            inv.add_value(Feature::TitleText, meta.title.clone());
        }
        inv.add(Feature::Author, meta.authors.len());
        for author in &meta.authors {
            inv.add_value(Feature::AuthorName, author.clone());
        }
        inv.add(Feature::Language, usize::from(meta.language.is_some()));
        if let Some(language) = &meta.language {
            inv.add_value(Feature::LanguageTag, language.to_string());
        }
        inv.add(
            Feature::NonDefaultDirection,
            usize::from(work.source_page_direction == Some(PageDirection::Rtl))
                + usize::from(
                    work.source_writing_mode
                        .is_some_and(|m| m != SourceWritingMode::HorizontalLtr),
                ),
        );
        visit_nodes(&work.tree, &mut |node, depth| {
            inv.add(Feature::Node(node_kind_name(node.kind)), 1);
            inv.add(Feature::NestedNode, usize::from(depth > 0));
            inv.add(
                Feature::NodeTitle,
                usize::from(!node.title.trim().is_empty()),
            );
            if !node.title.trim().is_empty() {
                inv.add_value(Feature::NodeTitleText, node.title.clone());
            }
            let scope = BlockScope {
                work,
                overrides,
                node: node.id,
            };
            inv.count_blocks(&node.blocks, &scope, &[]);
        });
        inv
    }

    /// Every feature whose count differs, losses and gains alike, in feature order.
    pub fn changes_to(&self, after: &Inventory) -> Vec<Change> {
        let mut out = Vec::new();
        let keys: std::collections::BTreeSet<Feature> = self
            .counts
            .keys()
            .chain(after.counts.keys())
            .copied()
            .collect();
        for feature in keys {
            let before = self.count(feature);
            let after_count = if self.values.contains_key(&feature) {
                self.values_kept_in(after, feature)
            } else {
                after.count(feature)
            };
            if before != after_count {
                out.push(Change {
                    feature,
                    before,
                    after: after_count,
                });
            }
        }
        out
    }

    pub fn count(&self, feature: Feature) -> usize {
        self.counts.get(&feature).copied().unwrap_or(0)
    }

    /// How many of this book's values of `feature` come back in `after`.
    fn values_kept_in(&self, after: &Inventory, feature: Feature) -> usize {
        let theirs = after.values.get(&feature);
        self.values.get(&feature).map_or(0, |ours| {
            ours.iter()
                .map(|(v, n)| (*n).min(theirs.and_then(|t| t.get(v)).copied().unwrap_or(0)))
                .sum()
        })
    }

    fn add(&mut self, feature: Feature, n: usize) {
        if n > 0 {
            *self.counts.entry(feature).or_insert(0) += n;
        }
    }

    /// Counts one value of a feature counted by value.
    fn add_value(&mut self, feature: Feature, value: String) {
        self.add(feature, 1);
        *self
            .values
            .entry(feature)
            .or_default()
            .entry(value)
            .or_insert(0) += 1;
    }

    /// `path` is the position of `blocks` inside block quotes, as caption occurrence keys use it.
    fn count_blocks(&mut self, blocks: &[Block], scope: &BlockScope<'_>, path: &[usize]) {
        let mut paired_caption_at = None;
        for (idx, block) in blocks.iter().enumerate() {
            let here = || [path, &[idx]].concat();
            if paired_caption_at == Some(idx) {
                continue;
            }
            match block {
                Block::Paragraph { content, align } => {
                    // A paragraph of only spaces and line breaks holds nothing a reader sees.
                    if has_visible_text(content) {
                        self.add(Feature::Paragraph, 1);
                        self.count_aligned(*align);
                    }
                    self.count_inlines(content);
                }
                Block::Heading {
                    level,
                    content,
                    align,
                } => {
                    self.add(Feature::Heading((*level).max(2)), 1);
                    self.count_aligned(*align);
                    self.count_inlines(content);
                }
                Block::SceneBreak => self.add(Feature::SceneBreak, 1),
                Block::BlockQuote(inner) => {
                    self.add(Feature::BlockQuote, 1);
                    self.count_blocks(inner, scope, &here());
                }
                Block::List {
                    ordered,
                    items,
                    start,
                    list_style,
                } => {
                    let kind = if *ordered {
                        Feature::OrderedList
                    } else {
                        Feature::UnorderedList
                    };
                    self.add(kind, 1);
                    self.add(Feature::ListItem, items.len());
                    self.add(
                        Feature::ListStart,
                        usize::from(start.is_some_and(|s| s != 1)),
                    );
                    self.add(
                        Feature::ListNumbering,
                        usize::from(list_style.is_some_and(|s| s != OrderedListStyle::Decimal)),
                    );
                    for item in items {
                        self.count_inlines(item);
                    }
                }
                Block::Table { headers, rows } => {
                    // Empty cells and tables without text are layout, not content.
                    let cells = headers.iter().chain(rows.iter().flatten());
                    let filled = cells.filter(|cell| has_visible_text(cell)).count();
                    self.add(Feature::Table, usize::from(filled > 0));
                    self.add(
                        Feature::TableHeader,
                        usize::from(filled > 0 && headers.iter().any(|h| has_visible_text(h))),
                    );
                    self.add(Feature::TableCell, filled);
                    for cell in headers.iter().chain(rows.iter().flatten()) {
                        self.count_inlines(cell);
                    }
                }
                Block::Image { asset_id, alt, .. } => {
                    self.add(
                        Feature::Image,
                        usize::from(scope.work.assets.get(asset_id).is_some()),
                    );
                    self.add(Feature::ImageAlt, usize::from(!alt.trim().is_empty()));
                    let source = image_source_caption(blocks, idx);
                    if matches!(source, Some(Caption::Paired(_))) {
                        // The typesetter prints the paragraph as the caption, or not at all when
                        // an override replaces it.
                        paired_caption_at = Some(idx + 1);
                    }
                    let key = ImageSpec::occurrence_key_path(scope.node, &here());
                    let resolved = match scope.overrides.get(asset_id) {
                        Some(spec) => spec.resolve_caption_for_key(&key, source),
                        None => source,
                    };
                    match resolved {
                        Some(Caption::Text(text)) => {
                            self.add(Feature::Caption, 1);
                            self.count_caption_inlines(&[Inline::Text(text.to_string())]);
                        }
                        Some(Caption::Paired(inlines)) => {
                            self.add(Feature::Caption, 1);
                            self.count_caption_inlines(inlines);
                        }
                        None => {}
                    }
                }
                Block::Preformatted { content, language } => {
                    self.add(Feature::Preformatted, 1);
                    self.add(
                        Feature::PreformattedLanguage,
                        usize::from(language.is_some()),
                    );
                    self.count_inlines(content);
                }
            }
        }
    }

    fn count_caption_inlines(&mut self, inlines: &[Inline]) {
        let style = Style {
            in_caption: true,
            ..Style::default()
        };
        self.count_inlines_in(inlines, &mut String::new(), style);
    }

    fn count_aligned(&mut self, align: Option<TextAlign>) {
        if let Some(align) = align {
            self.add(Feature::Aligned(align_name(align)), 1);
        }
    }

    fn count_inlines(&mut self, inlines: &[Inline]) {
        // Line breaks at the edges of a block are spacing; only breaks between words count.
        let is_edge = |i: &Inline| match i {
            Inline::LineBreak => true,
            Inline::Text(t) => t.trim().is_empty(),
            _ => false,
        };
        let start = inlines
            .iter()
            .position(|i| !is_edge(i))
            .unwrap_or(inlines.len());
        let end = inlines
            .iter()
            .rposition(|i| !is_edge(i))
            .map_or(start, |i| i + 1);
        let mut context = String::new();
        self.count_inlines_in(&inlines[start..end], &mut context, Style::default());
    }

    /// `context` holds the visible text seen so far in this block, so each footnote can record
    /// the words that precede its anchor.
    fn count_inlines_in(&mut self, inlines: &[Inline], context: &mut String, style: Style) {
        for inline in inlines {
            match inline {
                Inline::Text(s) => self.count_text(s, context, style),
                Inline::Superscript(s) => {
                    self.add(Feature::Superscript, 1);
                    self.count_text(s, context, style);
                }
                Inline::Subscript(s) => {
                    self.add(Feature::Subscript, 1);
                    self.count_text(s, context, style);
                }
                Inline::Ruby { base, annotation } => {
                    self.add(Feature::Ruby, 1);
                    self.add(
                        Feature::RubyAnnotationChars,
                        annotation.chars().filter(|c| !c.is_whitespace()).count(),
                    );
                    self.count_text(base, context, style);
                }
                Inline::Emphasis(children) => {
                    let style = Style {
                        emphasis: true,
                        ..style
                    };
                    self.count_inlines_in(children, context, style);
                }
                Inline::Strong(children) => {
                    let style = Style {
                        strong: true,
                        ..style
                    };
                    self.count_inlines_in(children, context, style);
                }
                Inline::Footnote(children) => {
                    self.add(Feature::Footnote, 1);
                    let start = context
                        .char_indices()
                        .rev()
                        .nth(ANCHOR_CONTEXT_CHARS - 1)
                        .map_or(0, |(i, _)| i);
                    self.add_value(Feature::FootnoteInPlace, context[start..].to_string());
                    let note = Style {
                        in_note: true,
                        ..Style::default()
                    };
                    self.count_inlines_in(children, &mut String::new(), note);
                }
                Inline::LineBreak => self.add(Feature::LineBreak, 1),
            }
        }
    }

    fn count_text(&mut self, text: &str, context: &mut String, style: Style) {
        let visible = text.chars().filter(|c| !c.is_whitespace()).count();
        if style.in_note {
            self.add(Feature::FootnoteChars, visible);
        } else if style.in_caption {
            self.add(Feature::CaptionChars, visible);
        } else {
            self.add(Feature::TextChars, visible);
            context.extend(text.chars().filter(|c| !c.is_whitespace()));
        }
        if style.emphasis {
            self.add(Feature::EmphasisChars, visible);
        }
        if style.strong {
            self.add(Feature::StrongChars, visible);
        }
    }
}

/// Where a run of blocks sits, for resolving caption overrides.
struct BlockScope<'a> {
    work: &'a Work,
    overrides: &'a BTreeMap<AssetId, ImageSpec>,
    node: NodeId,
}

#[derive(Debug, Clone, Copy, Default)]
struct Style {
    emphasis: bool,
    strong: bool,
    in_note: bool,
    in_caption: bool,
}

/// The same bytes, or, for a WebP picture that came back as a PNG (the Word export's one lossless
/// conversion), the same pixels. Any other change of bytes is a change of picture: an export that
/// re-encoded pictures or dropped their colour profiles would alter print.
fn same_picture(expected: &Asset, actual: &Asset) -> bool {
    if expected.mime == actual.mime && expected.bytes == actual.bytes {
        return true;
    }
    if !(expected.mime.eq_ignore_ascii_case("image/webp")
        && actual.mime.eq_ignore_ascii_case("image/png"))
    {
        return false;
    }
    let pixels = |a: &Asset| image::load_from_memory(&a.bytes).ok().map(|i| i.to_rgba8());
    matches!((pixels(expected), pixels(actual)), (Some(e), Some(a)) if e == a)
}

/// The blocks of a node as print shows them: each in [`printed_form`], without paragraphs and
/// tables that show no text, which print leaves as blank space or drops.
fn printed_blocks(blocks: &[Block]) -> Vec<Block> {
    blocks
        .iter()
        .filter(|b| match b {
            Block::Paragraph { content, .. } => has_visible_text(content),
            Block::Table { headers, rows } => {
                headers.iter().any(|c| has_visible_text(c))
                    || rows.iter().flatten().any(|c| has_visible_text(c))
            }
            _ => true,
        })
        .map(printed_form)
        .collect()
}

/// Inline runs in one shape for every way of writing the same styled text: each piece of text,
/// note or mark keeps only whether it is italic and whether it is bold, then runs of one style
/// are grouped again with bold outside italic. In `prose`, each run of spaces is one space.
/// Print sets the text alike in every such shape.
fn canonical_inlines(inlines: &[Inline], prose: bool) -> Vec<Inline> {
    fn flatten(
        inlines: &[Inline],
        style: (bool, bool),
        prose: bool,
        out: &mut Vec<((bool, bool), Inline)>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Emphasis(children) => flatten(children, (true, style.1), prose, out),
                Inline::Strong(children) => flatten(children, (style.0, true), prose, out),
                Inline::Footnote(children) => {
                    out.push((style, Inline::Footnote(canonical_inlines(children, prose))));
                }
                other => out.push((style, other.clone())),
            }
        }
    }
    let mut runs = Vec::new();
    flatten(inlines, (false, false), prose, &mut runs);
    let mut out = Vec::new();
    let mut runs = runs.into_iter().peekable();
    while let Some((style, first)) = runs.next() {
        let mut group = vec![first];
        while let Some((_, next)) = runs.next_if(|(s, _)| *s == style) {
            group.push(next);
        }
        let mut group = normalize_inlines(group);
        if prose {
            for inline in &mut group {
                if let Inline::Text(t) = inline {
                    *t = collapse_inline_ws(t);
                }
            }
        }
        match style {
            (false, false) => out.extend(group),
            (true, false) => out.push(Inline::Emphasis(group)),
            (false, true) => out.push(Inline::Strong(group)),
            (true, true) => out.push(Inline::Strong(vec![Inline::Emphasis(group)])),
        }
    }
    out
}

/// The manuscript as a manuscript export writes it, through the export's own block resolver:
/// a caption set in Quire becomes the picture's caption (replacing the paragraph print would pair
/// with it), and pictures hidden in Quire are left out. A format that holds the whole manuscript
/// brings this back exactly.
pub fn manuscript_as_exported(project: &Project) -> Option<Work> {
    fn owned(block: &ExportBlock<'_>) -> Block {
        match block {
            ExportBlock::Paragraph { content, align } => Block::Paragraph {
                content: content.to_vec(),
                align: *align,
            },
            ExportBlock::Heading {
                level,
                content,
                align,
            } => Block::Heading {
                level: *level,
                content: content.to_vec(),
                align: *align,
            },
            ExportBlock::SceneBreak => Block::SceneBreak,
            ExportBlock::BlockQuote(inner) => Block::BlockQuote(inner.iter().map(owned).collect()),
            ExportBlock::List {
                ordered,
                items,
                start,
                list_style,
            } => Block::List {
                ordered: *ordered,
                items: items.to_vec(),
                start: *start,
                list_style: *list_style,
            },
            ExportBlock::Table { headers, rows } => Block::Table {
                headers: headers.to_vec(),
                rows: rows.to_vec(),
            },
            ExportBlock::Image {
                asset_id,
                alt,
                caption,
                ..
            } => Block::Image {
                asset_id: (*asset_id).clone(),
                alt: (*alt).to_string(),
                caption: caption.clone(),
            },
            ExportBlock::Preformatted { content, language } => Block::Preformatted {
                content: content.to_vec(),
                language: language.map(str::to_string),
            },
        }
    }
    fn walk(nodes: &mut [LiteraryNode], overrides: &BTreeMap<AssetId, ImageSpec>) {
        for node in nodes {
            let mut hidden = 0;
            let blocks: Vec<Block> =
                resolve_export_blocks(node.id, &node.blocks, overrides, false, &mut hidden)
                    .iter()
                    .map(owned)
                    .collect();
            node.blocks = blocks;
            walk(&mut node.children, overrides);
        }
    }
    let mut work = project.work()?.clone();
    walk(&mut work.tree, &project.image_overrides);
    Some(work)
}

/// A block with its inline runs in the form print reads them ([`normalize_inlines`]): runs of
/// one style side by side are one run, and italic inside italic is italic. Two blocks with the
/// same printed form look the same on the page.
fn printed_form(block: &Block) -> Block {
    let norm = |inlines: &Vec<Inline>| canonical_inlines(inlines, true);
    // Line breaks and blank text at the edges of a block are spacing, as the inventory counts.
    let trimmed = |inlines: &Vec<Inline>| {
        let is_edge = |i: &Inline| match i {
            Inline::LineBreak => true,
            Inline::Text(t) => t.trim().is_empty(),
            _ => false,
        };
        let start = inlines
            .iter()
            .position(|i| !is_edge(i))
            .unwrap_or(inlines.len());
        let end = inlines
            .iter()
            .rposition(|i| !is_edge(i))
            .map_or(start, |i| i + 1);
        canonical_inlines(&inlines[start..end], true)
    };
    match block {
        Block::Paragraph { content, align } => Block::Paragraph {
            content: trimmed(content),
            align: *align,
        },
        // The chapter title holds tier 1, so print draws headings of level 1 and 2 alike.
        Block::Heading {
            level,
            content,
            align,
        } => Block::Heading {
            level: (*level).max(2),
            content: trimmed(content),
            align: *align,
        },
        Block::List {
            ordered,
            items,
            start,
            list_style,
        } => Block::List {
            ordered: *ordered,
            items: items.iter().map(norm).collect(),
            start: *start,
            list_style: *list_style,
        },
        Block::Table { headers, rows } => Block::Table {
            headers: headers.iter().map(norm).collect(),
            rows: rows.iter().map(|r| r.iter().map(norm).collect()).collect(),
        },
        Block::Preformatted { content, language } => Block::Preformatted {
            content: canonical_inlines(content, false),
            language: language.clone(),
        },
        Block::BlockQuote(inner) => Block::BlockQuote(inner.iter().map(printed_form).collect()),
        other => other.clone(),
    }
}

fn has_visible_text(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| {
        let mut text = String::new();
        inline.plain_text(&mut text);
        !text.trim().is_empty()
    })
}

fn visit_nodes(nodes: &[LiteraryNode], visit: &mut dyn FnMut(&LiteraryNode, usize)) {
    fn walk(nodes: &[LiteraryNode], depth: usize, visit: &mut dyn FnMut(&LiteraryNode, usize)) {
        for node in nodes {
            visit(node, depth);
            walk(&node.children, depth + 1, visit);
        }
    }
    walk(nodes, 0, visit);
}

/// Every place where `actual` differs from `expected`: metadata, writing direction, the node tree
/// (kind, title, nesting) and each block. Images compare by content, never by asset ID.
/// An empty list means the two manuscripts are the same book.
pub fn work_differences(expected: &Work, actual: &Work) -> Vec<String> {
    let mut out = Vec::new();
    let (em, am) = (&expected.metadata, &actual.metadata);
    if em.title != am.title {
        out.push(format!("title: {:?} -> {:?}", em.title, am.title));
    }
    if em.authors != am.authors {
        out.push(format!("authors: {:?} -> {:?}", em.authors, am.authors));
    }
    if em.language != am.language {
        out.push(format!("language: {:?} -> {:?}", em.language, am.language));
    }
    // An unset direction or writing mode is the default one.
    if expected.source_page_direction.unwrap_or_default()
        != actual.source_page_direction.unwrap_or_default()
    {
        out.push(format!(
            "page direction: {:?} -> {:?}",
            expected.source_page_direction, actual.source_page_direction
        ));
    }
    if expected.source_writing_mode.unwrap_or_default()
        != actual.source_writing_mode.unwrap_or_default()
    {
        out.push(format!(
            "writing mode: {:?} -> {:?}",
            expected.source_writing_mode, actual.source_writing_mode
        ));
    }
    let mut ctx = DiffContext {
        expected,
        actual,
        out: &mut out,
    };
    ctx.nodes(&expected.tree, &actual.tree, "book");
    out
}

/// Panics with every difference listed when the two manuscripts are not the same book.
#[track_caller]
pub fn assert_same_book(expected: &Work, actual: &Work) {
    let diffs = work_differences(expected, actual);
    assert!(
        diffs.is_empty(),
        "{} difference(s):\n  {}",
        diffs.len(),
        diffs.join("\n  ")
    );
}

struct DiffContext<'a> {
    expected: &'a Work,
    actual: &'a Work,
    out: &'a mut Vec<String>,
}

impl DiffContext<'_> {
    fn nodes(&mut self, exp: &[LiteraryNode], act: &[LiteraryNode], path: &str) {
        if exp.len() != act.len() {
            let names = |nodes: &[LiteraryNode]| {
                nodes
                    .iter()
                    .map(|n| format!("{:?} {:?}", n.kind, n.title))
                    .collect::<Vec<_>>()
            };
            self.out.push(format!(
                "{path}: {} node(s) -> {}\n    expected {:?}\n    actual   {:?}",
                exp.len(),
                act.len(),
                names(exp),
                names(act)
            ));
        }
        for (i, (en, an)) in exp.iter().zip(act).enumerate() {
            let here = format!("{path}/{i} {:?}", en.title);
            if en.kind != an.kind {
                self.out
                    .push(format!("{here}: kind {:?} -> {:?}", en.kind, an.kind));
            }
            if en.title != an.title {
                self.out.push(format!("{here}: title -> {:?}", an.title));
            }
            self.blocks(&en.blocks, &an.blocks, &here);
            self.nodes(&en.children, &an.children, &here);
        }
    }

    fn blocks(&mut self, exp: &[Block], act: &[Block], path: &str) {
        let (exp, act) = (&printed_blocks(exp)[..], &printed_blocks(act)[..]);
        if exp.len() != act.len() {
            self.out
                .push(format!("{path}: {} block(s) -> {}", exp.len(), act.len()));
        }
        for (i, (eb, ab)) in exp.iter().zip(act).enumerate() {
            let here = format!("{path} block {i}");
            match (eb, ab) {
                (
                    Block::Image {
                        asset_id: ea,
                        alt: ealt,
                        caption: ecap,
                    },
                    Block::Image {
                        asset_id: aa,
                        alt: aalt,
                        caption: acap,
                    },
                ) => {
                    if ealt != aalt {
                        self.out.push(format!("{here}: alt {ealt:?} -> {aalt:?}"));
                    }
                    if ecap != acap {
                        self.out
                            .push(format!("{here}: caption {ecap:?} -> {acap:?}"));
                    }
                    let (e, a) = (self.expected.assets.get(ea), self.actual.assets.get(aa));
                    match (e, a) {
                        (Some(e), Some(a)) if same_picture(e, a) => {}
                        (Some(e), Some(a)) => self.out.push(format!(
                            "{here}: image {} ({} B) -> {} ({} B)",
                            e.mime,
                            e.bytes.len(),
                            a.mime,
                            a.bytes.len()
                        )),
                        (e, a) => self.out.push(format!(
                            "{here}: image present {} -> {}",
                            e.is_some(),
                            a.is_some()
                        )),
                    }
                }
                (Block::BlockQuote(ei), Block::BlockQuote(ai)) => {
                    self.blocks(ei, ai, &format!("{here} quote"));
                }
                _ if printed_form(eb) != printed_form(ab) => {
                    self.out
                        .push(format!("{here}:\n    expected {eb:?}\n    actual   {ab:?}"));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(content: Vec<Inline>) -> Work {
        Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(content)],
                children: Vec::new(),
            }],
            ..Work::default()
        }
    }

    #[test]
    fn books_that_print_alike_are_the_same_book() {
        let text = |s: &str| Inline::Text(s.into());
        let nested = book(vec![Inline::Emphasis(vec![
            text("to con"),
            Inline::Strong(vec![Inline::Emphasis(vec![text("vert")])]),
        ])]);
        let flat = book(vec![Inline::Emphasis(vec![
            text("to con"),
            Inline::Strong(vec![text("vert")]),
        ])]);
        assert!(work_differences(&nested, &flat).is_empty());

        let split = book(vec![
            Inline::Emphasis(vec![text("Forbidden")]),
            Inline::Emphasis(vec![text("Love")]),
        ]);
        let joined = book(vec![Inline::Emphasis(vec![text("ForbiddenLove")])]);
        assert!(work_differences(&split, &joined).is_empty());

        let bold = book(vec![Inline::Strong(vec![text("ForbiddenLove")])]);
        assert_eq!(work_differences(&joined, &bold).len(), 1);

        let bold_in_italic = book(vec![Inline::Emphasis(vec![
            text("italic "),
            Inline::Strong(vec![text("both")]),
        ])]);
        let italic_in_bold = book(vec![
            Inline::Emphasis(vec![text("italic ")]),
            Inline::Strong(vec![Inline::Emphasis(vec![text("both")])]),
        ]);
        assert!(work_differences(&bold_in_italic, &italic_in_bold).is_empty());
        let italic_only = book(vec![Inline::Emphasis(vec![text("italic both")])]);
        assert_eq!(work_differences(&bold_in_italic, &italic_only).len(), 1);

        // Edge line breaks, blank paragraphs and a level-1 heading inside a chapter print as
        // spacing, as nothing, and as a level-2 heading.
        let mut spaced = book(vec![Inline::LineBreak, text("words"), Inline::LineBreak]);
        spaced.tree[0].blocks.insert(
            0,
            Block::Heading {
                level: 1,
                content: vec![text("Inside")],
                align: None,
            },
        );
        spaced.tree[0]
            .blocks
            .push(Block::paragraph(vec![text(" "), Inline::LineBreak]));
        let mut plain = book(vec![text("words")]);
        plain.tree[0].blocks.insert(
            0,
            Block::Heading {
                level: 2,
                content: vec![text("Inside")],
                align: None,
            },
        );
        assert!(work_differences(&spaced, &plain).is_empty());
        assert!(
            work_differences(
                &book(vec![text("two  spaces")]),
                &book(vec![text("two spaces")])
            )
            .is_empty()
        );
        let broken = book(vec![text("wo"), Inline::LineBreak, text("rds")]);
        assert_eq!(work_differences(&plain, &broken).len(), 2);
    }

    #[test]
    fn a_changed_title_name_language_or_ruby_reading_is_a_loss_even_when_counts_stay() {
        let ruby = |annotation: &str| Inline::Ruby {
            base: "漢字".into(),
            annotation: annotation.into(),
        };
        let mut before = book(vec![ruby("かんじ")]);
        before.metadata.title = "Tome\u{a0}1".into();
        before.metadata.authors = vec!["Ada Lovelace".into()];
        before.metadata.language = Some("fr".into());
        let mut after = book(vec![ruby("かん")]);
        after.tree[0].title = "One!".into();
        after.metadata.title = "Tome 1".into();
        after.metadata.authors = vec!["Ada  Lovelace".into()];
        after.metadata.language = Some("en".into());
        let changes = Inventory::of_work(&before).changes_to(&Inventory::of_work(&after));
        let lost: Vec<String> = changes.iter().map(ToString::to_string).collect();
        assert_eq!(
            lost,
            [
                "TitleText: 1 -> 0",
                "AuthorName: 1 -> 0",
                "LanguageTag: 1 -> 0",
                "NodeTitleText: 1 -> 0",
                "RubyAnnotationChars: 3 -> 2",
            ]
        );
    }
}
