//! Format-agnostic Outline IR and shared tree builder (`DA-12`).
//!
//! Shared by Markdown, DOCX (standard headings), and Plain Text importers so all three apply
//! identical chapter-boundary rules with zero global empty-heading suppression heuristics and
//! zero English titles synthesized into the canonical AST. `StructurePolicy::Auto` picks the
//! split tier (`TwoTier` / `FlatH1` / `FlatH2` / `Single`) from heading levels and H1/H2
//! container shape (independent of metadata title, so stale frontmatter or `core.xml` titles
//! never flip the split tier), while empty headings obey pure local rules (chapter-level empty
//! headings stay `title: ""`; empty subheadings below chapter level are dropped and counted in
//! `StructureDecision`).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::{ImportSplitRule, StructuredWarning, WarningDetail};
use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
use crate::importer::postprocess::{classify_node, normalize_heading_compare};
use crate::importer::{ImportError, ImportStructureReason};
use crate::model::work::is_auto_excluded_boilerplate;
use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, SourceFormat, TextAlign};

/// Maximum block count for an opening preamble to classify as `NodeKind::FrontMatter`.
pub const PREAMBLE_FRONT_MATTER_MAX_BLOCKS: usize = 4;
/// Maximum word count for an opening preamble to classify as `NodeKind::FrontMatter`.
pub const PREAMBLE_FRONT_MATTER_MAX_WORDS: usize = 120;

/// Explicit chapter-splitting policy passed into manuscript imports (`DA-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StructurePolicy {
    #[default]
    Auto,
    H1PartsH2Chapters,
    H1Chapters,
    H2Chapters,
    SingleChapter,
}

impl StructurePolicy {
    /// The levels this policy splits at: heading levels, or contents-list levels in an EPUB.
    /// `Auto` picks its own and `SingleChapter` splits at none.
    pub const fn split_levels(self) -> &'static [u8] {
        match self {
            Self::H1PartsH2Chapters => &[1, 2],
            Self::H1Chapters => &[1],
            Self::H2Chapters => &[2],
            Self::Auto | Self::SingleChapter => &[],
        }
    }
}

/// The notice for a chosen policy that splits at a level the source has nothing at, given how
/// many headings (in an EPUB, contents-list entries) sit at each level. The policy stays as
/// chosen. A level is missing when nothing sits at it, so `H1PartsH2Chapters` warns when either
/// of its two levels is missing: the book then has no parts, or no chapters inside them. A
/// source with no headings at all already gets `import_no_headings_single_chapter` and gets no
/// second notice.
pub fn policy_levels_notice(
    format: SourceFormat,
    policy: StructurePolicy,
    level_counts: &[usize; 6],
) -> Option<StructuredWarning> {
    let present: Vec<u8> = (1..=6u8)
        .filter(|&level| level_counts[usize::from(level - 1)] > 0)
        .collect();
    let lacks_one = policy
        .split_levels()
        .iter()
        .any(|level| !present.contains(level));
    (lacks_one && !present.is_empty()).then(|| {
        StructuredWarning::from(WarningDetail::ImportPolicyLevelsMissing {
            format,
            policy,
            present_levels: present,
        })
    })
}

/// How preamble blocks preceding the first split heading were classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PreambleDecision {
    #[default]
    None,
    FrontMatter,
    Chapter,
}

/// Observable decision record capturing how headings were normalized into `Work.tree` (`DA-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct StructureDecision {
    pub policy: StructurePolicy,
    pub split_rule: ImportSplitRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub part_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_level: Option<u8>,
    pub heading_counts: [usize; 6],
    pub part_count: usize,
    pub chapter_count: usize,
    pub untitled_chapters: usize,
    pub untitled_parts: usize,
    pub dropped_empty_subheadings: usize,
    #[serde(default)]
    pub dropped_empty_sections: usize,
    #[serde(default)]
    pub preamble: PreambleDecision,
    /// How an EPUB table of contents resolved, when anything needs telling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub toc: Option<TocResolution>,
}

/// What an EPUB table of contents decided beyond the node counts, so the user can see why an
/// entry did not become a node (`DA-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TocResolution {
    /// Entries kept as headings inside the chapter they fall in.
    pub in_text_entries: usize,
    /// Entries that point where an earlier entry points.
    pub alias_entries: usize,
    /// Entries whose file or fragment is missing.
    pub dangling_entries: usize,
    /// Contents, landmarks, and page-list `<nav>`s left out of the navigation document.
    pub nav_lists_skipped: usize,
    /// Reading-order items marked `linear="no"`, imported in place.
    pub non_linear_items: usize,
    /// Entries a contents-list limit changed: group labels left out past
    /// `MAX_TOC_GROUP_LABELS`, and entries kept as plain nodes past `MAX_TOC_CONTAINERS` or
    /// `MAX_CONTAINER_DEPTH`.
    #[serde(default)]
    pub entries_over_limit: usize,
    /// The contents list gave one body chapter that kept its own entries as in-text headings,
    /// so that chapter was read as a wrapper and its entries became the chapters.
    #[serde(default)]
    pub lone_chapter_unwrapped: bool,
    /// Untitled reading-order files with no contents entry, joined to the chapter before them.
    /// A book whose contents list names one chapter but whose spine holds many files shows
    /// here as one long chapter worth splitting.
    #[serde(default)]
    pub joined_spine_files: usize,
}

/// Format-agnostic outline item fed by Markdown, DOCX, and Plain Text parsers into [`build_outline_tree`].
#[derive(Debug, Clone)]
pub enum OutlineItem {
    Heading {
        /// From 1, the outermost, as the source counts it. It can pass 6: the subheadings of a
        /// chapter are counted from that chapter, however deep it is.
        level: u8,
        title: String,
        inlines: Vec<Inline>,
        align: Option<TextAlign>,
        explicit_kind: Option<NodeKind>,
        footnotes: Vec<Inline>,
    },
    Block {
        block: Block,
        align_explicit: bool,
    },
}

/// Document-level context passed alongside an [`OutlineItem`] stream to [`build_outline_tree`].
pub struct OutlineMeta<'a> {
    pub source_format: SourceFormat,
    pub explicit_title: Option<&'a str>,
    pub fallback_title: &'a str,
    pub format_policy_hint: Option<StructurePolicy>,
}

/// Result of [`build_outline_tree`].
pub struct OutlineTreeResult {
    pub tree: Vec<LiteraryNode>,
    pub decision: StructureDecision,
    pub no_headings: bool,
    pub inferred_title: Option<String>,
    pub explicit_align: HashMap<NodeId, HashSet<usize>>,
}

/// Classifies preamble blocks before the first split heading using one shared rule across
/// Markdown, DOCX, Plain Text, and single-file EPUB splitting.
pub fn classify_preamble_kind(
    blocks: &[Block],
    fallback_title: &str,
) -> (NodeKind, PreambleDecision) {
    let words: usize = blocks.iter().map(Block::word_count).sum();
    if blocks.len() <= PREAMBLE_FRONT_MATTER_MAX_BLOCKS && words <= PREAMBLE_FRONT_MATTER_MAX_WORDS
    {
        (NodeKind::FrontMatter, PreambleDecision::FrontMatter)
    } else {
        let kind = classify_node("", fallback_title, true);
        let dec = if kind == NodeKind::FrontMatter {
            PreambleDecision::FrontMatter
        } else {
            PreambleDecision::Chapter
        };
        (kind, dec)
    }
}

/// Extracts visible heading text (collapsed whitespace, excluding footnote bodies) and any
/// attached `Inline::Footnote` nodes in one pass so chapter/part headings never embed `[note]`
/// into titles or drop footnotes when promoted into structural `LiteraryNode`s.
pub fn split_heading_title_and_footnotes(inlines: &[Inline]) -> (String, Vec<Inline>) {
    fn walk(inlines: &[Inline], title_out: &mut String, footnotes: &mut Vec<Inline>) {
        for inl in inlines {
            match inl {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    title_out.push_str(s);
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    walk(children, title_out, footnotes);
                }
                Inline::Ruby { base, .. } => title_out.push_str(base),
                Inline::LineBreak => title_out.push(' '),
                Inline::Footnote(children) => footnotes.push(Inline::Footnote(children.clone())),
            }
        }
    }
    let mut raw = String::new();
    let mut footnotes = Vec::new();
    walk(inlines, &mut raw, &mut footnotes);
    (
        crate::importer::postprocess::collapse_title_ws(&raw),
        footnotes,
    )
}

/// Extracts `Inline::Footnote` nodes recursively from heading inlines without building a title string.
pub fn extract_footnotes(inlines: &[Inline]) -> Vec<Inline> {
    fn walk(inlines: &[Inline], out: &mut Vec<Inline>) {
        for inline in inlines {
            match inline {
                Inline::Emphasis(children) | Inline::Strong(children) => walk(children, out),
                Inline::Footnote(children) => out.push(Inline::Footnote(children.clone())),
                Inline::Text(_)
                | Inline::Superscript(_)
                | Inline::Subscript(_)
                | Inline::Ruby { .. }
                | Inline::LineBreak => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(inlines, &mut out);
    out
}

/// Emits the standard structured import summary, untitled-heading notice, missing-level notice,
/// and no-heading notice.
pub fn emit_structure_decision_warnings(
    format: SourceFormat,
    decision: &StructureDecision,
    no_headings: bool,
    warnings: &mut ImportWarningLog,
) {
    if decision.untitled_chapters > 0 || decision.untitled_parts > 0 {
        warnings.push_structured_summary(StructuredWarning::from(
            WarningDetail::ImportUntitledHeadings {
                untitled_chapters: decision.untitled_chapters,
                untitled_parts: decision.untitled_parts,
            },
        ));
    }
    warnings.push_structured_summary(StructuredWarning::from(
        WarningDetail::ImportStructureSummary {
            format,
            split_rule: decision.split_rule,
            part_count: decision.part_count,
            chapter_count: decision.chapter_count,
        },
    ));
    if let Some(notice) = policy_levels_notice(format, decision.policy, &decision.heading_counts) {
        warnings.push_structured_summary(notice);
    }
    if no_headings {
        warnings.push_structured_summary(StructuredWarning::from(
            WarningDetail::ImportNoHeadingsSingleChapter { format },
        ));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitMode {
    TwoTier,
    FlatH1,
    FlatH2,
    Single,
}

impl SplitMode {
    const fn levels(self) -> (Option<u8>, Option<u8>) {
        match self {
            Self::TwoTier => (Some(1), Some(2)),
            Self::FlatH1 => (None, Some(1)),
            Self::FlatH2 => (None, Some(2)),
            Self::Single => (None, None),
        }
    }

    const fn split_rule(self, format: SourceFormat) -> ImportSplitRule {
        match (format, self) {
            (_, Self::Single) => ImportSplitRule::SingleChapter,
            (SourceFormat::Docx, Self::TwoTier) => ImportSplitRule::DocxPartsAndChapters,
            (SourceFormat::Docx, Self::FlatH1) => ImportSplitRule::DocxH1Chapters,
            (SourceFormat::Docx, Self::FlatH2) => ImportSplitRule::DocxH2Chapters,
            (SourceFormat::PlainText, Self::TwoTier | Self::FlatH1 | Self::FlatH2) => {
                ImportSplitRule::PlainTextHashHeadings
            }
            (SourceFormat::Html, Self::TwoTier | Self::FlatH1 | Self::FlatH2) => {
                ImportSplitRule::HtmlHeadings
            }
            (_, Self::TwoTier) => ImportSplitRule::MarkdownPartsAndChapters,
            (_, Self::FlatH1) => ImportSplitRule::MarkdownH1Chapters,
            (_, Self::FlatH2) => ImportSplitRule::MarkdownH2Chapters,
        }
    }
}

struct OutlineCounts {
    heading_counts: [usize; 6],
    h1_positions: Vec<usize>,
    h2_count: usize,
    h1_with_h2_and_prose: usize,
    part_container_h1_count: usize,
    prose_only_chapter_h1_count: usize,
    h1_with_body: usize,
    h2_with_body: usize,
}

/// Whether an outline block is direct running body prose under an H1 before its first H2.
/// Mirrors the EPUB TOC model: images, scene breaks, headings, and epigraph blockquotes do not
/// count as direct body prose and therefore do not veto Parts for a document.
fn is_direct_body_prose_item(item: &OutlineItem) -> bool {
    matches!(
        item,
        OutlineItem::Block { block, .. }
            if !matches!(
                block,
                Block::Heading { .. }
                    | Block::Image { .. }
                    | Block::SceneBreak
                    | Block::BlockQuote(_)
            )
    )
}

fn analyze_outline(items: &[OutlineItem]) -> OutlineCounts {
    let mut heading_counts = [0usize; 6];
    let mut h1_positions = Vec::new();
    let (mut h2_count, mut h2_with_body, mut in_h2, mut h2_has_block) = (0, 0, false, false);

    for (idx, item) in items.iter().enumerate() {
        match item {
            OutlineItem::Heading { level, .. } => {
                let c = (*level).clamp(1, 6);
                heading_counts[(c - 1) as usize] += 1;
                if c <= 2 {
                    h2_with_body += usize::from(in_h2 && h2_has_block);
                    in_h2 = c == 2;
                    h2_has_block = false;
                }
                if c == 1 {
                    h1_positions.push(idx);
                } else if c == 2 {
                    h2_count += 1;
                }
            }
            OutlineItem::Block { .. } if in_h2 => h2_has_block = true,
            OutlineItem::Block { .. } => {}
        }
    }
    h2_with_body += usize::from(in_h2 && h2_has_block);

    let (
        mut h1_with_h2_and_prose,
        mut part_container_h1_count,
        mut prose_only_chapter_h1_count,
        mut h1_with_body,
    ) = (0, 0, 0, 0);
    for (k, &start) in h1_positions.iter().enumerate() {
        let end = h1_positions.get(k + 1).copied().unwrap_or(items.len());
        let slice = &items[start + 1..end];
        let has_any_body = slice
            .iter()
            .any(|it| matches!(it, OutlineItem::Block { .. }));
        h1_with_body += usize::from(has_any_body);
        let is_prose_chapter = has_any_body
            && matches!(
                &items[start],
                OutlineItem::Heading { title, .. }
                    if title.is_empty() || classify_node("", title, k == 0) == NodeKind::Chapter
            );

        if let Some(h2_rel) = slice
            .iter()
            .position(|it| matches!(it, OutlineItem::Heading { level: 2, .. }))
        {
            let has_direct_prose = slice[..h2_rel].iter().any(is_direct_body_prose_item);
            let (mut titled_h2s, mut sub_h2s, mut active, mut has_blk) = (0, 0, false, false);
            for it in &slice[h2_rel..] {
                match it {
                    OutlineItem::Heading {
                        level: 2, title, ..
                    } => {
                        sub_h2s += usize::from(active && has_blk);
                        titled_h2s += usize::from(!title.is_empty());
                        active = true;
                        has_blk = false;
                    }
                    OutlineItem::Block { .. } if active => has_blk = true,
                    _ => {}
                }
            }
            sub_h2s += usize::from(active && has_blk);
            if has_direct_prose {
                if is_prose_chapter {
                    h1_with_h2_and_prose += 1;
                }
            } else if titled_h2s >= 1 || sub_h2s >= 2 {
                part_container_h1_count += 1;
            } else if is_prose_chapter {
                prose_only_chapter_h1_count += 1;
            }
        } else if is_prose_chapter {
            prose_only_chapter_h1_count += 1;
        }
    }

    OutlineCounts {
        heading_counts,
        h1_positions,
        h2_count,
        h1_with_h2_and_prose,
        part_container_h1_count,
        prose_only_chapter_h1_count,
        h1_with_body,
        h2_with_body,
    }
}

#[derive(Clone, Default)]
struct NodeBlocks {
    blocks: Vec<Block>,
    explicit_align_indices: Vec<usize>,
}

impl NodeBlocks {
    fn push_block(&mut self, block: Block, align_explicit: bool) {
        if align_explicit {
            self.explicit_align_indices.push(self.blocks.len());
        }
        self.blocks.push(block);
    }

    fn push_footnotes(&mut self, footnotes: Vec<Inline>) {
        if !footnotes.is_empty() {
            self.blocks.push(Block::Paragraph {
                content: footnotes,
                align: None,
            });
        }
    }

    /// Returns `true` when an empty subheading was dropped.
    fn push_subheading(
        &mut self,
        source_level: u8,
        chapter_level: u8,
        title: &str,
        inlines: Vec<Inline>,
        align: Option<TextAlign>,
        footnotes: Vec<Inline>,
    ) -> bool {
        if title.is_empty() || inlines.is_empty() {
            self.push_footnotes(footnotes);
            return true;
        }
        self.blocks.push(Block::Heading {
            level: (source_level.saturating_sub(chapter_level) + 1).clamp(2, 6),
            content: inlines,
            align,
        });
        false
    }

    /// Peeks the heading that opens these blocks (same rule as [`Self::take_opening_title`])
    /// without mutating or cloning the block list.
    fn peek_opening_title(&self, book_title: &str) -> Option<(usize, String, Vec<Inline>)> {
        let at = self
            .blocks
            .iter()
            .position(|b| !matches!(b, Block::Image { .. }))?;
        if matches!(self.blocks.get(at + 1), None | Some(Block::Heading { .. })) {
            return None;
        }
        let Block::Heading { content, .. } = &self.blocks[at] else {
            return None;
        };
        let (title, footnotes) = split_heading_title_and_footnotes(content);
        if title.is_empty()
            || normalize_heading_compare(&title) == normalize_heading_compare(book_title)
        {
            return None;
        }
        Some((at, title, footnotes))
    }

    fn apply_opening_title(&mut self, at: usize, footnotes: Vec<Inline>) {
        if footnotes.is_empty() {
            self.blocks.remove(at);
            for index in &mut self.explicit_align_indices {
                *index -= usize::from(*index > at);
            }
        } else {
            self.blocks[at] = Block::Paragraph {
                content: footnotes,
                align: None,
            };
        }
    }

    fn finish(
        self,
        id: NodeId,
        explicit_align: &mut HashMap<NodeId, HashSet<usize>>,
    ) -> Vec<Block> {
        if !self.explicit_align_indices.is_empty() {
            explicit_align.insert(id, self.explicit_align_indices.into_iter().collect());
        }
        self.blocks
    }
}

struct OpenSection {
    title: String,
    explicit_kind: Option<NodeKind>,
    acc: NodeBlocks,
}

struct OpenPart {
    title: String,
    explicit_kind: Option<NodeKind>,
    direct: NodeBlocks,
    children: Vec<LiteraryNode>,
}

struct TreeBuilder<'a> {
    fallback_title: &'a str,
    budget: &'a mut ImportContentBudget,
    next_id: u32,
    tree: Vec<LiteraryNode>,
    preamble: NodeBlocks,
    cur_part: Option<OpenPart>,
    cur_ch: Option<OpenSection>,
    explicit_align: HashMap<NodeId, HashSet<usize>>,
    decision: StructureDecision,
    h1_leaf_chapters: usize,
    h2_leaf_chapters: usize,
}

impl<'a> TreeBuilder<'a> {
    fn new(
        fallback_title: &'a str,
        budget: &'a mut ImportContentBudget,
        policy: StructurePolicy,
        heading_counts: [usize; 6],
        dropped_empty_sections: usize,
    ) -> Self {
        Self {
            fallback_title,
            budget,
            next_id: 1,
            tree: Vec::new(),
            preamble: NodeBlocks::default(),
            cur_part: None,
            cur_ch: None,
            explicit_align: HashMap::new(),
            decision: StructureDecision {
                policy,
                split_rule: ImportSplitRule::SingleChapter,
                part_level: None,
                chapter_level: None,
                heading_counts,
                part_count: 0,
                chapter_count: 0,
                untitled_chapters: 0,
                untitled_parts: 0,
                dropped_empty_subheadings: 0,
                dropped_empty_sections,
                preamble: PreambleDecision::None,
                toc: None,
            },
            h1_leaf_chapters: 0,
            h2_leaf_chapters: 0,
        }
    }

    fn alloc_id(&mut self) -> Result<NodeId, ImportError> {
        self.budget.add_nodes(1)?;
        let id = NodeId(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or_else(|| {
            ImportError::invalid_structure(
                ImportStructureReason::NodeLimit,
                "document exceeds maximum node count",
            )
        })?;
        Ok(id)
    }

    /// Emits a leaf section; returns `true` if a node was emitted (not dropped as empty).
    fn emit_leaf(&mut self, sec: OpenSection, to_part: bool) -> Result<bool, ImportError> {
        if sec.title.is_empty() && sec.acc.blocks.is_empty() {
            self.decision.dropped_empty_sections =
                self.decision.dropped_empty_sections.saturating_add(1);
            return Ok(false);
        }
        let id = self.alloc_id()?;
        let blocks = sec.acc.finish(id, &mut self.explicit_align);
        let is_first = !to_part && self.tree.is_empty();
        let kind = if sec.title.is_empty() {
            self.decision.untitled_chapters = self.decision.untitled_chapters.saturating_add(1);
            sec.explicit_kind.unwrap_or(NodeKind::Chapter)
        } else {
            sec.explicit_kind
                .unwrap_or_else(|| classify_node("", &sec.title, is_first))
        };
        self.decision.chapter_count = self.decision.chapter_count.saturating_add(1);
        let node = LiteraryNode {
            id,
            kind,
            title: sec.title,
            blocks,
            children: Vec::new(),
        };
        if to_part && let Some(part) = self.cur_part.as_mut() {
            part.children.push(node);
        } else {
            self.tree.push(node);
        }
        Ok(true)
    }

    fn flush_chapter(&mut self) -> Result<(), ImportError> {
        if let Some(ch) = self.cur_ch.take() {
            let to_part = self.cur_part.is_some();
            if self.emit_leaf(ch, to_part)? && !to_part {
                self.h2_leaf_chapters = self.h2_leaf_chapters.saturating_add(1);
            }
        }
        Ok(())
    }

    fn flush_part(&mut self) -> Result<(), ImportError> {
        if let Some(part) = self.cur_part.take() {
            if part.children.is_empty() {
                if self.emit_leaf(
                    OpenSection {
                        title: part.title,
                        explicit_kind: part.explicit_kind,
                        acc: part.direct,
                    },
                    false,
                )? {
                    self.h1_leaf_chapters = self.h1_leaf_chapters.saturating_add(1);
                }
            } else {
                let id = self.alloc_id()?;
                let blocks = part.direct.finish(id, &mut self.explicit_align);
                self.decision.untitled_parts += usize::from(part.title.is_empty());
                self.decision.part_count = self.decision.part_count.saturating_add(1);
                self.tree.push(LiteraryNode {
                    id,
                    kind: NodeKind::Part,
                    title: part.title,
                    blocks,
                    children: part.children,
                });
            }
        }
        Ok(())
    }

    fn flush_preamble(&mut self, single_chapter: bool) -> Result<(), ImportError> {
        if self.preamble.blocks.is_empty() && !single_chapter {
            return Ok(());
        }
        let id = self.alloc_id()?;
        let mut preamble = std::mem::take(&mut self.preamble);
        self.decision.chapter_count = self.decision.chapter_count.saturating_add(1);
        // The opening holds whatever comes before the first chapter, so its first heading names
        // it only when the section still prints: a Preface may follow a contents list.
        if !single_chapter
            && let Some((at, title, footnotes)) = preamble.peek_opening_title(self.fallback_title)
        {
            let saved_heading = preamble.blocks[at].clone();
            let saved_align = preamble.explicit_align_indices.clone();
            let removed = footnotes.is_empty();
            preamble.apply_opening_title(at, footnotes);
            let (kind, decision) = classify_preamble_kind(&preamble.blocks, &title);
            let mut node = LiteraryNode {
                id,
                kind,
                title,
                blocks: std::mem::take(&mut preamble.blocks),
                children: Vec::new(),
            };
            if !is_auto_excluded_boilerplate(&node) {
                preamble.blocks = std::mem::take(&mut node.blocks);
                node.blocks = preamble.finish(id, &mut self.explicit_align);
                self.decision.preamble = decision;
                self.tree.push(node);
                return Ok(());
            }
            // Restore the single heading block if the named preamble turned out to be boilerplate.
            preamble.blocks = node.blocks;
            if removed {
                preamble.blocks.insert(at, saved_heading);
            } else {
                preamble.blocks[at] = saved_heading;
            }
            preamble.explicit_align_indices = saved_align;
        }
        let blocks = preamble.finish(id, &mut self.explicit_align);
        let kind = if single_chapter {
            NodeKind::Chapter
        } else {
            let (kind, decision) = classify_preamble_kind(&blocks, self.fallback_title);
            self.decision.preamble = decision;
            kind
        };
        self.tree.push(LiteraryNode {
            id,
            kind,
            title: self.fallback_title.to_string(),
            blocks,
            children: Vec::new(),
        });
        Ok(())
    }

    fn active_acc(&mut self) -> &mut NodeBlocks {
        if let Some(ch) = self.cur_ch.as_mut() {
            &mut ch.acc
        } else if let Some(part) = self.cur_part.as_mut() {
            &mut part.direct
        } else {
            &mut self.preamble
        }
    }

    fn run(
        &mut self,
        items: Vec<OutlineItem>,
        part_level: Option<u8>,
        chapter_level: Option<u8>,
    ) -> Result<(), ImportError> {
        let base_sub = chapter_level.unwrap_or(1);
        for item in items {
            match item {
                OutlineItem::Heading {
                    level,
                    title,
                    explicit_kind,
                    footnotes,
                    ..
                } if part_level == Some(level) => {
                    self.flush_chapter()?;
                    self.flush_part()?;
                    self.flush_preamble(false)?;
                    let mut direct = NodeBlocks::default();
                    direct.push_footnotes(footnotes);
                    self.cur_part = Some(OpenPart {
                        title,
                        explicit_kind,
                        direct,
                        children: Vec::new(),
                    });
                }
                OutlineItem::Heading {
                    level,
                    title,
                    explicit_kind,
                    footnotes,
                    ..
                } if chapter_level == Some(level) => {
                    self.flush_chapter()?;
                    self.flush_preamble(false)?;
                    let mut acc = NodeBlocks::default();
                    acc.push_footnotes(footnotes);
                    self.cur_ch = Some(OpenSection {
                        title,
                        explicit_kind,
                        acc,
                    });
                }
                OutlineItem::Heading {
                    level,
                    title,
                    inlines,
                    align,
                    footnotes,
                    ..
                } => {
                    if self
                        .active_acc()
                        .push_subheading(level, base_sub, &title, inlines, align, footnotes)
                    {
                        self.decision.dropped_empty_subheadings =
                            self.decision.dropped_empty_subheadings.saturating_add(1);
                    }
                }
                OutlineItem::Block {
                    block,
                    align_explicit,
                } => self.active_acc().push_block(block, align_explicit),
            }
        }
        self.flush_chapter()?;
        self.flush_part()?;
        self.flush_preamble(chapter_level.is_none())?;
        if part_level.is_some() {
            let mut seq = 1u32;
            let mut remapped = HashMap::new();
            reassign_preorder(
                &mut self.tree,
                &mut seq,
                &mut self.explicit_align,
                &mut remapped,
            )?;
            self.explicit_align = remapped;
        }
        Ok(())
    }
}

fn reassign_preorder(
    nodes: &mut [LiteraryNode],
    seq: &mut u32,
    old_align: &mut HashMap<NodeId, HashSet<usize>>,
    new_align: &mut HashMap<NodeId, HashSet<usize>>,
) -> Result<(), ImportError> {
    for node in nodes {
        let old_id = node.id;
        let new_id = NodeId(*seq);
        *seq = seq.checked_add(1).ok_or_else(|| {
            ImportError::invalid_structure(
                ImportStructureReason::NodeLimit,
                "document exceeds maximum node count",
            )
        })?;
        node.id = new_id;
        if let Some(set) = old_align.remove(&old_id) {
            new_align.insert(new_id, set);
        }
        reassign_preorder(&mut node.children, seq, old_align, new_align)?;
    }
    Ok(())
}

/// Builds a canonical [`LiteraryNode`] tree from a format-agnostic [`OutlineItem`] stream using
/// pure local rules (`DA-12`) and returns an observable [`StructureDecision`].
pub fn build_outline_tree(
    mut items: Vec<OutlineItem>,
    meta: OutlineMeta<'_>,
    policy: StructurePolicy,
    budget: &mut ImportContentBudget,
) -> Result<OutlineTreeResult, ImportError> {
    let counts = analyze_outline(&items);
    let effective_policy = if policy != StructurePolicy::Auto {
        policy
    } else {
        meta.format_policy_hint.unwrap_or(StructurePolicy::Auto)
    };

    let mut inferred_title: Option<String> = None;
    let mut dropped_empty_sections = 0usize;

    let (mode, explicit_single) = match effective_policy {
        StructurePolicy::SingleChapter => {
            (SplitMode::Single, policy == StructurePolicy::SingleChapter)
        }
        // A chosen policy keeps its own levels; a level the file lacks is reported, never
        // replaced by another (`policy_levels_notice`).
        StructurePolicy::H1PartsH2Chapters => (
            if counts.h1_positions.is_empty() && counts.h2_count == 0 {
                SplitMode::Single
            } else {
                SplitMode::TwoTier
            },
            false,
        ),
        StructurePolicy::H1Chapters => (
            if !counts.h1_positions.is_empty() {
                SplitMode::FlatH1
            } else {
                SplitMode::Single
            },
            false,
        ),
        StructurePolicy::H2Chapters => {
            if counts.h2_count > 0 {
                try_consume_leading_h1(
                    &mut items,
                    &counts,
                    meta.explicit_title,
                    &mut inferred_title,
                    &mut dropped_empty_sections,
                );
                (SplitMode::FlatH2, false)
            } else {
                (SplitMode::Single, false)
            }
        }
        StructurePolicy::Auto => {
            // Per-entry Parts rule: epigraphs, images, and scene breaks under an H1 do not
            // veto Parts, and a strict majority of pure Part-container H1s keeps TwoTier even
            // when a single H1 also carries direct prose before its H2 children.
            let two_tier = counts.part_container_h1_count >= 2
                && counts.part_container_h1_count
                    > counts.prose_only_chapter_h1_count + counts.h1_with_h2_and_prose;
            if two_tier {
                (SplitMode::TwoTier, false)
            } else if counts.h1_positions.len() == 1
                && counts.h2_count >= 2
                && counts.h2_with_body >= 2
                && leading_h1_allows_h2_split(
                    &items,
                    counts.h1_positions[0],
                    counts.h1_with_h2_and_prose,
                )
            {
                // Explicit metadata title never flips the split tier between `FlatH2` and
                // `TwoTier`: consume the leading H1 only when it matches or defines the title,
                // otherwise preserve it visibly ahead of the H2 chapters.
                try_consume_leading_h1(
                    &mut items,
                    &counts,
                    meta.explicit_title,
                    &mut inferred_title,
                    &mut dropped_empty_sections,
                );
                (SplitMode::FlatH2, false)
            } else if !counts.h1_positions.is_empty()
                && (counts.h1_with_body >= 1 || counts.h2_with_body < 2)
            {
                (SplitMode::FlatH1, false)
            } else if counts.h2_count >= 1 {
                (SplitMode::FlatH2, false)
            } else {
                (SplitMode::Single, false)
            }
        }
    };

    let (part_level, chapter_level) = mode.levels();
    let (tree, explicit_align, decision, no_headings) = {
        let effective_title = inferred_title
            .as_deref()
            .or(meta.explicit_title)
            .unwrap_or(meta.fallback_title);

        let mut builder = TreeBuilder::new(
            effective_title,
            budget,
            policy,
            counts.heading_counts,
            dropped_empty_sections,
        );
        builder.run(items, part_level, chapter_level)?;

        let any_headings = counts.heading_counts.iter().any(|&c| c > 0);
        let suppress_no_headings =
            explicit_single || (policy != StructurePolicy::Auto && any_headings);
        let (final_mode, no_headings) = if builder.tree.is_empty() {
            let id = builder.alloc_id()?;
            builder.decision.chapter_count = 1;
            builder.decision.part_count = 0;
            builder.tree.push(LiteraryNode {
                id,
                kind: NodeKind::Chapter,
                title: effective_title.to_string(),
                blocks: Vec::new(),
                children: Vec::new(),
            });
            (SplitMode::Single, !suppress_no_headings)
        } else if mode == SplitMode::TwoTier && builder.decision.part_count == 0 {
            // Only downgrade a zero-part TwoTier run to FlatH1 or FlatH2 when every emitted
            // top-level chapter came from that single heading level; a mixed H1+H2 top-level
            // run keeps TwoTier with cleared part_level so it does not misreport one flat level.
            let downgraded = match (builder.h1_leaf_chapters > 0, builder.h2_leaf_chapters > 0) {
                (true, false) => SplitMode::FlatH1,
                (false, true) => SplitMode::FlatH2,
                (true, true) => SplitMode::TwoTier,
                (false, false) => SplitMode::Single,
            };
            (downgraded, false)
        } else {
            (mode, mode == SplitMode::Single && !suppress_no_headings)
        };
        let (part_lvl, chap_lvl) =
            if final_mode == SplitMode::TwoTier && builder.decision.part_count == 0 {
                (None, None)
            } else {
                final_mode.levels()
            };
        builder.decision.split_rule = final_mode.split_rule(meta.source_format);
        builder.decision.part_level = part_lvl;
        builder.decision.chapter_level = chap_lvl;
        (
            builder.tree,
            builder.explicit_align,
            builder.decision,
            no_headings,
        )
    };

    Ok(OutlineTreeResult {
        tree,
        decision,
        no_headings,
        inferred_title,
        explicit_align,
    })
}

fn leading_h1_allows_h2_split(
    items: &[OutlineItem],
    h1_pos: usize,
    h1_with_h2_and_prose: usize,
) -> bool {
    let Some(h2_pos) = items
        .iter()
        .position(|it| matches!(it, OutlineItem::Heading { level: 2, .. }))
    else {
        return false;
    };
    h1_pos < h2_pos
        && (matches!(&items[h1_pos], OutlineItem::Heading { title, .. } if title.is_empty())
            || (h1_with_h2_and_prose == 0
                && !items[..h1_pos]
                    .iter()
                    .any(|it| matches!(it, OutlineItem::Block { .. }))))
}

fn leading_h1_is_book_title(item: &OutlineItem, explicit_title: Option<&str>) -> bool {
    matches!(
        item,
        OutlineItem::Heading { title, .. }
            if title.is_empty()
                || explicit_title.is_none()
                || explicit_title.is_some_and(|et| et.trim().eq_ignore_ascii_case(title.trim()))
    )
}

fn try_consume_leading_h1(
    items: &mut Vec<OutlineItem>,
    counts: &OutlineCounts,
    explicit_title: Option<&str>,
    inferred_title: &mut Option<String>,
    dropped_empty_sections: &mut usize,
) {
    if counts.h1_positions.len() != 1 {
        return;
    }
    let h1_pos = counts.h1_positions[0];
    if !leading_h1_allows_h2_split(items, h1_pos, counts.h1_with_h2_and_prose) {
        return;
    }
    if leading_h1_is_book_title(&items[h1_pos], explicit_title)
        && let OutlineItem::Heading {
            title, footnotes, ..
        } = items.remove(h1_pos)
    {
        if title.is_empty() {
            *dropped_empty_sections = dropped_empty_sections.saturating_add(1);
        } else if explicit_title.is_none() {
            *inferred_title = Some(title);
        }
        if !footnotes.is_empty() {
            items.insert(
                h1_pos,
                OutlineItem::Block {
                    block: Block::Paragraph {
                        content: footnotes,
                        align: None,
                    },
                    align_explicit: false,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AssetId;

    fn heading(level: u8, title: &str) -> OutlineItem {
        OutlineItem::Heading {
            level,
            title: title.to_string(),
            inlines: if title.is_empty() {
                Vec::new()
            } else {
                vec![Inline::Text(title.to_string())]
            },
            align: None,
            explicit_kind: None,
            footnotes: Vec::new(),
        }
    }

    fn para(text: &str) -> OutlineItem {
        OutlineItem::Block {
            block: Block::paragraph(vec![Inline::Text(text.to_string())]),
            align_explicit: false,
        }
    }

    #[test]
    fn part_epigraph_or_image_under_h1_does_not_veto_two_tier_parts() {
        let items = vec![
            heading(1, "Act I"),
            OutlineItem::Block {
                block: Block::Image {
                    asset_id: AssetId("act1.png".into()),
                    alt: "Act I plate".into(),
                    caption: None,
                },
                align_explicit: false,
            },
            OutlineItem::Block {
                block: Block::BlockQuote(vec![Block::paragraph(vec![Inline::Text(
                    "If music be the food of love, play on.".into(),
                )])]),
                align_explicit: false,
            },
            heading(2, "Scene I"),
            para("Orsino's palace."),
            heading(2, "Scene II"),
            para("The sea-coast."),
            heading(1, "Act II"),
            heading(2, "Scene I"),
            para("Another street."),
        ];
        let mut budget = ImportContentBudget::new();
        let res = build_outline_tree(
            items,
            OutlineMeta {
                source_format: SourceFormat::Docx,
                explicit_title: Some("Twelfth Night"),
                fallback_title: "Twelfth Night",
                format_policy_hint: None,
            },
            StructurePolicy::Auto,
            &mut budget,
        )
        .unwrap();
        assert_eq!(
            res.decision.split_rule,
            ImportSplitRule::DocxPartsAndChapters
        );
        assert_eq!(res.decision.part_count, 2);
        assert_eq!(res.decision.chapter_count, 3);
        assert_eq!(res.tree.len(), 2);
        assert_eq!(res.tree[0].kind, NodeKind::Part);
        assert_eq!(res.tree[0].blocks.len(), 2);
        assert_eq!(res.tree[0].children.len(), 2);
        assert_eq!(res.tree[1].kind, NodeKind::Part);
        assert_eq!(res.tree[1].children.len(), 1);
    }

    #[test]
    fn single_part_with_direct_prose_among_pure_parts_keeps_two_tier() {
        let items = vec![
            heading(1, "Act I"),
            para("Setting: Illyria."),
            heading(2, "Scene I"),
            para("Opening dialogue."),
            heading(1, "Act II"),
            heading(2, "Scene I"),
            para("Second act dialogue."),
            heading(1, "Act III"),
            heading(2, "Scene I"),
            para("Third act dialogue."),
        ];
        let mut budget = ImportContentBudget::new();
        let res = build_outline_tree(
            items,
            OutlineMeta {
                source_format: SourceFormat::Markdown,
                explicit_title: None,
                fallback_title: "Play",
                format_policy_hint: None,
            },
            StructurePolicy::Auto,
            &mut budget,
        )
        .unwrap();
        assert_eq!(
            res.decision.split_rule,
            ImportSplitRule::MarkdownPartsAndChapters
        );
        assert_eq!(res.decision.part_count, 3);
        assert_eq!(res.tree[0].blocks.len(), 1);
        assert_eq!(res.tree[0].children.len(), 1);
    }

    #[test]
    fn two_tier_downgrade_distinguishes_pure_h2_and_mixed_top_level_chapters() {
        // Pure H2 after empty dropped H1 downgrades to FlatH2 (not FlatH1).
        let pure_h2_items = vec![
            heading(2, "Chapter One"),
            para("First body."),
            heading(1, ""),
        ];
        let mut budget = ImportContentBudget::new();
        let pure_h2 = build_outline_tree(
            pure_h2_items,
            OutlineMeta {
                source_format: SourceFormat::Markdown,
                explicit_title: None,
                fallback_title: "Book",
                format_policy_hint: None,
            },
            StructurePolicy::H1PartsH2Chapters,
            &mut budget,
        )
        .unwrap();
        assert_eq!(pure_h2.decision.part_count, 0);
        assert_eq!(
            pure_h2.decision.split_rule,
            ImportSplitRule::MarkdownH2Chapters
        );
        assert_eq!(pure_h2.decision.chapter_level, Some(2));

        // Mixed H2-before-H1 + childless H1 does not falsely report FlatH1.
        let mixed_items = vec![
            heading(2, "Opening Note"),
            para("Before any part."),
            heading(1, "Standalone"),
            para("No H2 under this H1."),
        ];
        let mut budget2 = ImportContentBudget::new();
        let mixed = build_outline_tree(
            mixed_items,
            OutlineMeta {
                source_format: SourceFormat::Markdown,
                explicit_title: None,
                fallback_title: "Book",
                format_policy_hint: None,
            },
            StructurePolicy::H1PartsH2Chapters,
            &mut budget2,
        )
        .unwrap();
        assert_eq!(mixed.decision.part_count, 0);
        assert_eq!(mixed.decision.chapter_count, 2);
        assert_eq!(
            mixed.decision.split_rule,
            ImportSplitRule::MarkdownPartsAndChapters
        );
        assert_eq!(mixed.decision.part_level, None);
        assert_eq!(mixed.decision.chapter_level, None);
    }

    #[test]
    fn a_heading_over_the_opening_text_titles_that_section_unless_it_is_the_book_title() {
        let build = |opening: Vec<OutlineItem>| {
            let mut items = opening;
            for title in ["Chapter One", "Chapter Two"] {
                items.extend([heading(2, title), para("Body.")]);
            }
            build_outline_tree(
                items,
                OutlineMeta {
                    source_format: SourceFormat::Markdown,
                    explicit_title: Some("The Long Walk"),
                    fallback_title: "file",
                    format_policy_hint: None,
                },
                StructurePolicy::H2Chapters,
                &mut ImportContentBudget::new(),
            )
            .unwrap()
            .tree
        };
        let long: Vec<OutlineItem> = (0..30).map(|_| para("It was dark.")).collect();
        for level in [1, 3] {
            for body in [vec![para("It was dark.")], long.clone()] {
                let mut opening = vec![heading(level, "Prologue")];
                opening.extend(body.clone());
                let tree = build(opening);
                assert_eq!(tree.len(), 3);
                assert_eq!(tree[0].title, "Prologue");
                assert_eq!(tree[0].blocks.len(), body.len(), "the title prints once");
            }
        }
        // The book's own title, and a heading with nothing under it, stay in the text.
        let tree = build(vec![heading(1, "The Long Walk."), para("by A. Writer")]);
        assert_eq!(tree[0].title, "The Long Walk");
        let tree = build(vec![heading(1, "Another Title")]);
        assert_eq!(tree[0].title, "The Long Walk");
        assert_eq!(tree[0].blocks[0].plain_text(), "Another Title");
        let tree = build(vec![heading(3, "A"), heading(3, "B"), para("Text.")]);
        assert_eq!(tree[0].title, "The Long Walk");
        assert_eq!(tree[0].blocks.len(), 3);
    }

    #[test]
    fn a_heading_over_the_opening_text_never_leaves_that_text_out_of_print() {
        // One heading for each reason a title alone leaves a section out, and some that do not.
        const HEADINGS: [&str; 12] = [
            "Contents",
            "Table of Contents",
            "Sumário",
            "Transcriber's Note",
            "Project Gutenberg",
            "Information",
            "Cover",
            "Copyright",
            "Notes",
            "Preface",
            "Introduction",
            "Dedication",
        ];
        crate::testkit::run_seeded("outline_opening_prints", 512, |seed, rng| {
            let mut items = Vec::new();
            let mut words = Vec::new();
            for i in 0..1 + rng.range(8) {
                if rng.bool_pct(40) {
                    let title = *rng.choose(&HEADINGS);
                    items.push(heading(3, title));
                    words.extend(title.split(' ').map(str::to_string));
                } else {
                    let text = vec![format!("word{i}"); 1 + rng.range(40)].join(" ");
                    words.extend(text.split(' ').map(str::to_string));
                    items.push(para(&text));
                }
            }
            for title in ["One", "Two"] {
                items.extend([heading(2, title), para("Body.")]);
            }
            let tree = build_outline_tree(
                items,
                OutlineMeta {
                    source_format: SourceFormat::Markdown,
                    explicit_title: Some("The Long Walk"),
                    fallback_title: "file",
                    format_policy_hint: None,
                },
                StructurePolicy::Auto,
                &mut ImportContentBudget::new(),
            )
            .unwrap()
            .tree;
            let opening = &tree[0];
            // A tiny copyright or license shell is left out for its text, whatever its title.
            assert!(
                opening.title == "The Long Walk" || !is_auto_excluded_boilerplate(opening),
                "seed {seed:#x}: its heading leaves {opening:?} out of print"
            );
            let mut shown: Vec<String> = Vec::new();
            if opening.title != "The Long Walk" {
                shown.extend(opening.title.split(' ').map(str::to_string));
            }
            for block in &opening.blocks {
                shown.extend(block.plain_text().split_whitespace().map(str::to_string));
            }
            assert_eq!(shown, words, "seed {seed:#x}");
        });
    }
}
