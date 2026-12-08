use std::collections::{HashMap, HashSet};

use quire_core::diagnostics::ImportSplitRule;
use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::postprocess::classify_node;
use quire_core::model::{Block, LiteraryNode, NodeId, NodeKind, OrderedListStyle, TextAlign};

use crate::parser::{ParsedItem, ParsedParagraph, extract_footnotes};
use crate::styles::QuireStyle;

pub(crate) struct BuiltTree {
    pub(crate) tree: Vec<LiteraryNode>,
    pub(crate) split_rule: ImportSplitRule,
    pub(crate) part_count: usize,
    pub(crate) chapter_count: usize,
    pub(crate) untitled_chapter_count: usize,
    pub(crate) no_headings: bool,
    pub(crate) inferred_title: Option<String>,
}

/// Converts a flat stream of [`ParsedItem`]s into a canonical [`LiteraryNode`] tree with exact
/// `Block::Heading.level` (`2..=6`), `Quire*` depth-based nesting, prose-guarded Case A/B/C
/// splitting, list/blockquote grouping, and dominant start-edge alignment suppression.
pub(crate) fn build_tree_from_items(
    items: Vec<ParsedItem>,
    core_title: Option<&str>,
    fallback_title: &str,
    is_rtl: bool,
    content_budget: &mut ImportContentBudget,
) -> Result<BuiltTree, ImportError> {
    let has_quire_structural = items.iter().any(|it| {
        matches!(
            it,
            ParsedItem::Paragraph(p)
                if matches!(
                    p.quire_style,
                    Some(QuireStyle::Container(_) | QuireStyle::Leaf(_))
                )
        )
    });

    let mut explicit_align = ExplicitAlignRegistry::default();
    let mut built = if has_quire_structural {
        build_quire_style_tree(items, fallback_title, &mut explicit_align)
    } else {
        build_standard_heading_tree(items, core_title, fallback_title, &mut explicit_align)
    };

    // Suppress dominant (> 50%) non-explicit start-edge paragraph alignment so Quire's justify
    // governs body text while preserving explicit `QuireAlign*` author overrides (`OD-5`).
    suppress_dominant_start_edge_alignment(&mut built.tree, &explicit_align, is_rtl);

    // Assign sequential NodeId(1..=N).
    let mut next_id = 1u32;
    assign_ids(&mut built.tree, &mut next_id)?;
    let total_nodes = count_nodes(&built.tree);
    content_budget.add_nodes(total_nodes)?;

    Ok(built)
}

#[derive(Default)]
struct ExplicitAlignRegistry {
    next_temp_id: u32,
    by_node: HashMap<u32, HashSet<usize>>,
}

impl ExplicitAlignRegistry {
    fn register(&mut self, indices: Vec<usize>) -> NodeId {
        if indices.is_empty() {
            return NodeId(0);
        }
        self.next_temp_id = self.next_temp_id.saturating_add(1);
        let id = self.next_temp_id;
        self.by_node.insert(id, indices.into_iter().collect());
        NodeId(id)
    }

    fn is_explicit(&self, node_id: NodeId, block_idx: usize) -> bool {
        node_id.0 != 0
            && self
                .by_node
                .get(&node_id.0)
                .is_some_and(|set| set.contains(&block_idx))
    }
}

const MAX_TRACKED_LIST_COUNTERS: usize = 4_096;

#[derive(Debug, Clone, Copy)]
struct TrackedListCounter {
    value: u32,
    restart_threshold: u8,
}

struct ActiveDocxList {
    num_id: String,
    ilvl: u8,
    ordered: bool,
    start: Option<u32>,
    list_style: Option<OrderedListStyle>,
    items: Vec<Vec<quire_core::model::Inline>>,
}

/// Groups consecutive `Block::List` items and consecutive `Block::BlockQuote` paragraphs cleanly
/// while emitting body blocks into `dst`.
struct BlockAccumulator {
    blocks: Vec<Block>,
    explicit_align_indices: Vec<usize>,
    active_list: Option<ActiveDocxList>,
    active_quote: Vec<Block>,
}

impl BlockAccumulator {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            explicit_align_indices: Vec::new(),
            active_list: None,
            active_quote: Vec::new(),
        }
    }

    fn flush_list(&mut self) {
        if let Some(list) = self.active_list.take()
            && !list.items.is_empty()
        {
            let blk = if list.ordered {
                Block::ordered_list(list.items, list.start, list.list_style)
            } else {
                Block::list(false, list.items)
            };
            self.blocks.push(blk);
        }
    }

    fn flush_quote(&mut self) {
        if !self.active_quote.is_empty() {
            let inner = std::mem::take(&mut self.active_quote);
            self.blocks.push(Block::BlockQuote(inner));
        }
    }

    fn push_paragraph(
        &mut self,
        p: ParsedParagraph,
        subheading_level: Option<u8>,
        list_counters: &mut HashMap<(String, u8), TrackedListCounter>,
    ) {
        if let Some(level) = subheading_level {
            if p.inlines.is_empty() {
                return;
            }
            self.flush_list();
            self.flush_quote();
            self.blocks.push(Block::Heading {
                level: level.clamp(2, 6),
                content: p.inlines,
                align: p.align,
            });
            return;
        }
        if let Some(info) = p.list_info {
            self.flush_quote();
            let matches_active = self.active_list.as_ref().is_some_and(|cur| {
                cur.num_id == info.num_id
                    && cur.ilvl == info.ilvl
                    && cur.ordered == info.ordered
                    && cur.list_style == info.list_style
            });
            if !matches_active {
                self.flush_list();
                let start = if info.ordered {
                    let key = (info.num_id.clone(), info.ilvl);
                    let next_val = list_counters
                        .get(&key)
                        .map_or(info.initial_start, |prev| prev.value.saturating_add(1));
                    Some(next_val)
                } else {
                    None
                };
                self.active_list = Some(ActiveDocxList {
                    num_id: info.num_id.clone(),
                    ilvl: info.ilvl,
                    ordered: info.ordered,
                    start,
                    list_style: info.list_style,
                    items: Vec::new(),
                });
            }
            if let Some(ref mut cur) = self.active_list
                && !p.inlines.is_empty()
            {
                // F4: advancing a parent level restarts deeper levels under the same `numId`
                // unless those deeper levels opt out via `<w:lvlRestart w:val="0"/>`.
                let mut probe = (info.num_id.clone(), 0u8);
                for deeper in (info.ilvl + 1)..=crate::numbering::MAX_ILVL {
                    probe.1 = deeper;
                    if list_counters
                        .get(&probe)
                        .is_some_and(|c| info.ilvl < c.restart_threshold)
                    {
                        list_counters.remove(&probe);
                    }
                }
                if cur.ordered {
                    let key = (info.num_id, info.ilvl);
                    if let Some(prev) = list_counters.get_mut(&key) {
                        prev.value = prev.value.saturating_add(1);
                        prev.restart_threshold = info.restart_threshold;
                    } else if list_counters.len() < MAX_TRACKED_LIST_COUNTERS {
                        list_counters.insert(
                            key,
                            TrackedListCounter {
                                value: cur.start.unwrap_or(info.initial_start),
                                restart_threshold: info.restart_threshold,
                            },
                        );
                    }
                }
                cur.items.push(p.inlines);
            }
            return;
        }
        if p.inlines.is_empty() {
            return;
        }
        self.flush_list();
        if p.is_quote {
            self.active_quote.push(Block::Paragraph {
                content: p.inlines,
                align: p.align,
            });
            return;
        }
        self.flush_quote();
        let align = if p.is_subtitle && p.align.is_none() {
            Some(TextAlign::Center)
        } else {
            p.align
        };
        if p.align_explicit {
            self.explicit_align_indices.push(self.blocks.len());
        }
        self.blocks.push(Block::Paragraph {
            content: p.inlines,
            align,
        });
    }

    fn push_non_paragraph(&mut self, block: Block) {
        self.flush_list();
        self.flush_quote();
        self.blocks.push(block);
    }

    fn finish(mut self, reg: &mut ExplicitAlignRegistry) -> (NodeId, Vec<Block>) {
        self.flush_list();
        self.flush_quote();
        let temp_id = reg.register(self.explicit_align_indices);
        (temp_id, self.blocks)
    }
}

/// Depth-based stack nesting for `Quire*` local-evidence styles (`RFC §1.1 #2`).
fn build_quire_style_tree(
    items: Vec<ParsedItem>,
    fallback_title: &str,
    reg: &mut ExplicitAlignRegistry,
) -> BuiltTree {
    struct OpenContainer {
        depth: u8,
        node: LiteraryNode,
    }
    struct ActiveLeaf {
        kind: NodeKind,
        title: String,
        chapter_heading_level: u8,
        acc: BlockAccumulator,
    }

    let mut root_nodes: Vec<LiteraryNode> = Vec::new();
    let mut stack: Vec<OpenContainer> = Vec::new();
    let mut active_leaf: Option<ActiveLeaf> = None;
    let mut preamble_acc = BlockAccumulator::new();
    let mut list_counters: HashMap<(String, u8), TrackedListCounter> = HashMap::new();
    let mut part_count = 0usize;
    let mut chapter_count = 0usize;

    let attach_node =
        |node: LiteraryNode, stack: &mut Vec<OpenContainer>, root_nodes: &mut Vec<LiteraryNode>| {
            if let Some(parent) = stack.last_mut() {
                parent.node.children.push(node);
            } else {
                root_nodes.push(node);
            }
        };

    let flush_leaf = |active_leaf: &mut Option<ActiveLeaf>,
                      stack: &mut Vec<OpenContainer>,
                      root_nodes: &mut Vec<LiteraryNode>,
                      reg: &mut ExplicitAlignRegistry| {
        if let Some(leaf) = active_leaf.take() {
            let (temp_id, blocks) = leaf.acc.finish(reg);
            attach_node(
                LiteraryNode {
                    id: temp_id,
                    kind: leaf.kind,
                    title: leaf.title,
                    blocks,
                    children: Vec::new(),
                },
                stack,
                root_nodes,
            );
        }
    };

    // Flush prose accumulated while no leaf is active: if a container (`Book`/`Volume`/`Part`) is
    // currently open on `stack`, attach it directly onto the container node's own `blocks` so
    // DOCX round-trip matches EPUB and Markdown container intro prose semantics (`R2-20`).
    let flush_pending_prose = |preamble_acc: &mut BlockAccumulator,
                               fallback_title: &str,
                               stack: &mut Vec<OpenContainer>,
                               root_nodes: &mut Vec<LiteraryNode>,
                               chapter_count: &mut usize,
                               reg: &mut ExplicitAlignRegistry| {
        if let Some(parent) = stack.last_mut() {
            let (temp_id, blocks) =
                std::mem::replace(preamble_acc, BlockAccumulator::new()).finish(reg);
            if !blocks.is_empty() {
                if parent.node.blocks.is_empty() {
                    parent.node.id = temp_id;
                    parent.node.blocks = blocks;
                } else {
                    parent.node.blocks.extend(blocks);
                }
            }
        } else {
            flush_preamble(preamble_acc, fallback_title, root_nodes, chapter_count, reg);
        }
    };

    let pop_to_depth =
        |target_depth: u8, stack: &mut Vec<OpenContainer>, root_nodes: &mut Vec<LiteraryNode>| {
            while stack.last().is_some_and(|c| c.depth >= target_depth) {
                if let Some(popped) = stack.pop() {
                    attach_node(popped.node, stack, root_nodes);
                }
            }
        };

    for item in items {
        match item {
            ParsedItem::Paragraph(p) => {
                match p.quire_style {
                    Some(QuireStyle::Container(kind)) => {
                        flush_leaf(&mut active_leaf, &mut stack, &mut root_nodes, reg);
                        flush_pending_prose(
                            &mut preamble_acc,
                            fallback_title,
                            &mut stack,
                            &mut root_nodes,
                            &mut chapter_count,
                            reg,
                        );
                        let depth = p.direct_outline_lvl.unwrap_or_else(|| rank_depth(kind));
                        pop_to_depth(depth, &mut stack, &mut root_nodes);
                        let heading_notes = extract_footnotes(&p.inlines);
                        part_count = part_count.saturating_add(1);
                        stack.push(OpenContainer {
                            depth,
                            node: LiteraryNode {
                                id: NodeId(0),
                                kind,
                                title: if p.plain.is_empty() {
                                    "Untitled".to_string()
                                } else {
                                    p.plain
                                },
                                blocks: Vec::new(),
                                children: Vec::new(),
                            },
                        });
                        if !heading_notes.is_empty() {
                            preamble_acc.push_non_paragraph(Block::Paragraph {
                                content: heading_notes,
                                align: None,
                            });
                        }
                    }
                    Some(QuireStyle::Leaf(kind)) => {
                        flush_leaf(&mut active_leaf, &mut stack, &mut root_nodes, reg);
                        flush_pending_prose(
                            &mut preamble_acc,
                            fallback_title,
                            &mut stack,
                            &mut root_nodes,
                            &mut chapter_count,
                            reg,
                        );
                        let depth = p.direct_outline_lvl.unwrap_or_else(|| rank_depth(kind));
                        pop_to_depth(depth, &mut stack, &mut root_nodes);
                        let chapter_heading_level =
                            p.direct_outline_lvl.map_or(1, |ol| ol.saturating_add(1));
                        let heading_notes = extract_footnotes(&p.inlines);
                        chapter_count = chapter_count.saturating_add(1);
                        let mut acc = BlockAccumulator::new();
                        if !heading_notes.is_empty() {
                            acc.push_non_paragraph(Block::Paragraph {
                                content: heading_notes,
                                align: None,
                            });
                        }
                        active_leaf = Some(ActiveLeaf {
                            kind,
                            title: if p.plain.is_empty() {
                                "Untitled".to_string()
                            } else {
                                p.plain
                            },
                            chapter_heading_level,
                            acc,
                        });
                    }
                    Some(QuireStyle::Subheading(lvl)) => {
                        if let Some(ref mut leaf) = active_leaf {
                            leaf.acc.push_paragraph(p, Some(lvl), &mut list_counters);
                        } else {
                            preamble_acc.push_paragraph(p, Some(lvl), &mut list_counters);
                        }
                    }
                    None
                    | Some(
                        QuireStyle::SceneBreak
                        | QuireStyle::LiteralParagraph
                        | QuireStyle::LiteralListItem
                        | QuireStyle::Align(_),
                    ) => {
                        // Author-added standard Heading1/Heading2 inside an edited Quire DOCX.
                        if let Some(hlvl) = p.heading_level
                            && hlvl <= 2
                            && !p.plain.is_empty()
                            && active_leaf.is_some()
                        {
                            let d = p
                                .direct_outline_lvl
                                .unwrap_or_else(|| hlvl.saturating_sub(1));
                            // Only start a new chapter if at or shallower than current container+1.
                            let cur_leaf_depth =
                                stack.last().map_or(0, |c| c.depth.saturating_add(1));
                            if d <= cur_leaf_depth {
                                flush_leaf(&mut active_leaf, &mut stack, &mut root_nodes, reg);
                                pop_to_depth(d, &mut stack, &mut root_nodes);
                                let heading_notes = extract_footnotes(&p.inlines);
                                let kind = classify_node("", &p.plain, false);
                                chapter_count = chapter_count.saturating_add(1);
                                let mut acc = BlockAccumulator::new();
                                if !heading_notes.is_empty() {
                                    acc.push_non_paragraph(Block::Paragraph {
                                        content: heading_notes,
                                        align: None,
                                    });
                                }
                                active_leaf = Some(ActiveLeaf {
                                    kind,
                                    title: p.plain,
                                    chapter_heading_level: hlvl,
                                    acc,
                                });
                                continue;
                            }
                        }
                        let sub = p.heading_level.map(|lvl| {
                            let base = active_leaf.as_ref().map_or(1, |l| l.chapter_heading_level);
                            (lvl.saturating_sub(base) + 1).clamp(2, 6)
                        });
                        if let Some(ref mut leaf) = active_leaf {
                            leaf.acc.push_paragraph(p, sub, &mut list_counters);
                        } else {
                            preamble_acc.push_paragraph(p, sub, &mut list_counters);
                        }
                    }
                }
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => {
                if let Some(ref mut leaf) = active_leaf {
                    leaf.acc.push_non_paragraph(b);
                } else {
                    preamble_acc.push_non_paragraph(b);
                }
            }
            ParsedItem::SceneBreak => {
                if let Some(ref mut leaf) = active_leaf {
                    leaf.acc.push_non_paragraph(Block::SceneBreak);
                } else {
                    preamble_acc.push_non_paragraph(Block::SceneBreak);
                }
            }
        }
    }

    flush_leaf(&mut active_leaf, &mut stack, &mut root_nodes, reg);
    flush_pending_prose(
        &mut preamble_acc,
        fallback_title,
        &mut stack,
        &mut root_nodes,
        &mut chapter_count,
        reg,
    );
    while let Some(popped) = stack.pop() {
        attach_node(popped.node, &mut stack, &mut root_nodes);
    }

    BuiltTree {
        tree: root_nodes,
        split_rule: ImportSplitRule::DocxQuireStyles,
        part_count,
        chapter_count,
        untitled_chapter_count: 0,
        no_headings: false,
        inferred_title: None,
    }
}

fn rank_depth(kind: NodeKind) -> u8 {
    match kind {
        NodeKind::Book => 0,
        NodeKind::Volume => 1,
        NodeKind::Part => 2,
        NodeKind::FrontMatter | NodeKind::Chapter | NodeKind::BackMatter => 3,
    }
}

fn flush_preamble(
    preamble_acc: &mut BlockAccumulator,
    fallback_title: &str,
    root_nodes: &mut Vec<LiteraryNode>,
    chapter_count: &mut usize,
    reg: &mut ExplicitAlignRegistry,
) {
    let (temp_id, blocks) = std::mem::replace(preamble_acc, BlockAccumulator::new()).finish(reg);
    if blocks.is_empty() {
        return;
    }
    let words: usize = blocks.iter().map(Block::word_count).sum();
    let kind = if blocks.len() <= 4 && words <= 120 {
        NodeKind::FrontMatter
    } else {
        classify_node("", fallback_title, true)
    };
    *chapter_count = chapter_count.saturating_add(1);
    root_nodes.push(LiteraryNode {
        id: temp_id,
        kind,
        title: fallback_title.to_string(),
        blocks,
        children: Vec::new(),
    });
}

/// Deterministic Case A / Case B / Case C splitting for standard OOXML headings (`RFC §1.1 #2`).
fn build_standard_heading_tree(
    mut items: Vec<ParsedItem>,
    core_title: Option<&str>,
    fallback_title: &str,
    reg: &mut ExplicitAlignRegistry,
) -> BuiltTree {
    // Only consume a leading `Title`-styled paragraph when it populates a missing title or matches
    // `core_title` case-insensitively (never silently discard differing `Title` text, `W4D-12`).
    let mut inferred_title: Option<String> = None;
    let should_consume_title = matches!(
        items.first(),
        Some(ParsedItem::Paragraph(p))
            if p.is_title
                && p.heading_level.is_none()
                && !p.plain.is_empty()
                && (core_title.is_none()
                    || core_title.is_some_and(|ct| ct.trim().eq_ignore_ascii_case(p.plain.trim())))
    );
    if should_consume_title && let ParsedItem::Paragraph(p) = items.remove(0) {
        if core_title.is_none() {
            inferred_title = Some(p.plain);
        }
        let title_notes = extract_footnotes(&p.inlines);
        if !title_notes.is_empty() {
            items.insert(
                0,
                ParsedItem::Paragraph(ParsedParagraph {
                    inlines: title_notes,
                    plain: String::new(),
                    align: None,
                    align_explicit: false,
                    quire_style: None,
                    direct_outline_lvl: None,
                    heading_level: None,
                    is_title: false,
                    is_subtitle: false,
                    is_quote: false,
                    list_info: None,
                }),
            );
        }
    }

    let effective_title = inferred_title.as_deref().unwrap_or(fallback_title);

    // F2: retain empty H1/H2 headings as numbered chapter boundaries ONLY when that heading level
    // has >= 2 substantive empty sections and no titled Chapter headings (e.g. Pandoc `\chapter{}`
    // Emma/Dracula with optional BackMatter like Colophon). Prune stray empty headings otherwise so
    // normal titled books and H2-chaptered books never gain phantom chapters or collapse.
    prune_stray_empty_headings(&mut items);

    // Analyze heading distribution with strict prose guard (`h1_with_h2_and_prose == 0`).
    let mut h1_count = 0usize;
    let mut h2_count = 0usize;
    let mut h1_with_h2 = 0usize;
    let mut h1_with_h2_and_prose = 0usize;
    let mut h1_with_body = 0usize;
    let mut h2_with_body = 0usize;

    let mut cur_h1_active = false;
    let mut cur_h1_saw_h2 = false;
    let mut cur_h1_prose_before_h2 = false;
    let mut cur_h1_has_any_body = false;
    let mut cur_h2_active = false;
    let mut cur_h2_has_body = false;

    for item in &items {
        match item {
            ParsedItem::Paragraph(p) if p.heading_level == Some(1) => {
                if cur_h1_active {
                    if cur_h1_saw_h2 {
                        h1_with_h2 += 1;
                        if cur_h1_prose_before_h2 {
                            h1_with_h2_and_prose += 1;
                        }
                    }
                    if cur_h1_has_any_body {
                        h1_with_body += 1;
                    }
                }
                if cur_h2_active && cur_h2_has_body {
                    h2_with_body += 1;
                }
                h1_count += 1;
                cur_h1_active = true;
                cur_h1_saw_h2 = false;
                cur_h1_prose_before_h2 = false;
                cur_h1_has_any_body = false;
                cur_h2_active = false;
                cur_h2_has_body = false;
            }
            ParsedItem::Paragraph(p) if p.heading_level == Some(2) => {
                if cur_h2_active && cur_h2_has_body {
                    h2_with_body += 1;
                }
                h2_count += 1;
                if cur_h1_active {
                    cur_h1_saw_h2 = true;
                }
                cur_h2_active = true;
                cur_h2_has_body = false;
            }
            ParsedItem::Paragraph(p) if p.heading_level.is_some() => {}
            _ => {
                if cur_h1_active {
                    cur_h1_has_any_body = true;
                    if !cur_h1_saw_h2 {
                        cur_h1_prose_before_h2 = true;
                    }
                }
                if cur_h2_active {
                    cur_h2_has_body = true;
                }
            }
        }
    }
    if cur_h1_active {
        if cur_h1_saw_h2 {
            h1_with_h2 += 1;
            if cur_h1_prose_before_h2 {
                h1_with_h2_and_prose += 1;
            }
        }
        if cur_h1_has_any_body {
            h1_with_body += 1;
        }
    }
    if cur_h2_active && cur_h2_has_body {
        h2_with_body += 1;
    }

    // Case A: Two-tier H1 Parts + H2 Chapters (strict prose guard: `h1_with_h2_and_prose == 0`).
    if h1_count >= 2 && h2_count >= 2 && h1_with_h2 >= 2 && h1_with_h2_and_prose == 0 {
        let (tree, part_count, chapter_count, untitled_chapter_count) =
            split_parts_and_chapters(items, effective_title, reg);
        return BuiltTree {
            tree,
            split_rule: ImportSplitRule::DocxPartsAndChapters,
            part_count,
            chapter_count,
            untitled_chapter_count,
            no_headings: false,
            inferred_title,
        };
    }

    // Single leading H1 book title (no direct prose before >= 2 H2s) -> split on H2 regardless
    // of invisible `docProps/core.xml` metadata (Zero Invisible Magic, `W4D-12`).
    // Mirror the `Title`-style guard above: only consume the leading H1 when no title is set yet
    // or when it matches the existing title case-insensitively; when `core.xml` (or a prior
    // `Title`) carries a different title, preserve the visible H1 as a leading front-matter
    // heading so manuscript text is never silently discarded (`M-1`).
    if h1_count == 1
        && h2_count >= 2
        && h2_with_body >= 2
        && h1_with_h2 == 1
        && h1_with_h2_and_prose == 0
        && matches!(
            items.first(),
            Some(ParsedItem::Paragraph(p)) if p.heading_level == Some(1) && !p.plain.is_empty()
        )
    {
        let existing_title = core_title.or(inferred_title.as_deref());
        let should_consume_h1 = matches!(
            items.first(),
            Some(ParsedItem::Paragraph(p))
                if existing_title.is_none()
                    || existing_title
                        .is_some_and(|et| et.trim().eq_ignore_ascii_case(p.plain.trim()))
        );
        if should_consume_h1 && let ParsedItem::Paragraph(h1) = items.remove(0) {
            if existing_title.is_none() {
                inferred_title = Some(h1.plain);
            }
            let h1_notes = extract_footnotes(&h1.inlines);
            if !h1_notes.is_empty() {
                items.insert(
                    0,
                    ParsedItem::Paragraph(ParsedParagraph {
                        inlines: h1_notes,
                        plain: String::new(),
                        align: None,
                        align_explicit: false,
                        quire_style: None,
                        direct_outline_lvl: None,
                        heading_level: None,
                        is_title: false,
                        is_subtitle: false,
                        is_quote: false,
                        list_info: None,
                    }),
                );
            }
        }
        let title_now = inferred_title.as_deref().unwrap_or(fallback_title);
        let (tree, chapter_count, untitled_chapter_count) =
            split_flat_level(items, 2, title_now, reg);
        return BuiltTree {
            tree,
            split_rule: ImportSplitRule::DocxH2Chapters,
            part_count: 0,
            chapter_count,
            untitled_chapter_count,
            no_headings: false,
            inferred_title,
        };
    }

    // Case B1: Split on H1 when >= 1 substantive H1 section exists.
    if h1_with_body >= 1 || (h1_count >= 1 && h2_with_body < 2) {
        let (tree, chapter_count, untitled_chapter_count) =
            split_flat_level(items, 1, effective_title, reg);
        if !tree.is_empty() {
            return BuiltTree {
                tree,
                split_rule: ImportSplitRule::DocxH1Chapters,
                part_count: 0,
                chapter_count,
                untitled_chapter_count,
                no_headings: false,
                inferred_title,
            };
        }
        return BuiltTree {
            tree: vec![LiteraryNode {
                id: NodeId(0),
                kind: NodeKind::Chapter,
                title: effective_title.to_string(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            split_rule: ImportSplitRule::SingleChapter,
            part_count: 0,
            chapter_count: 1,
            untitled_chapter_count: 0,
            no_headings: true,
            inferred_title,
        };
    }

    // Case B2: Split on H2 when >= 2 substantive H2 sections exist.
    if h2_with_body >= 2 {
        let (tree, chapter_count, untitled_chapter_count) =
            split_flat_level(items, 2, effective_title, reg);
        return BuiltTree {
            tree,
            split_rule: ImportSplitRule::DocxH2Chapters,
            part_count: 0,
            chapter_count,
            untitled_chapter_count,
            no_headings: false,
            inferred_title,
        };
    }

    // Case C: No split headings -> single chapter + actionable `ImportNoHeadingsSingleChapter`.
    let mut acc = BlockAccumulator::new();
    let mut list_counters: HashMap<(String, u8), TrackedListCounter> = HashMap::new();
    for item in items {
        match item {
            ParsedItem::Paragraph(p) => {
                let sub = p.heading_level.map(|lvl| lvl.clamp(2, 6));
                acc.push_paragraph(p, sub, &mut list_counters);
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => acc.push_non_paragraph(b),
            ParsedItem::SceneBreak => acc.push_non_paragraph(Block::SceneBreak),
        }
    }
    let (temp_id, blocks) = acc.finish(reg);
    let tree = vec![LiteraryNode {
        id: temp_id,
        kind: NodeKind::Chapter,
        title: effective_title.to_string(),
        blocks,
        children: Vec::new(),
    }];
    BuiltTree {
        tree,
        split_rule: ImportSplitRule::SingleChapter,
        part_count: 0,
        chapter_count: 1,
        untitled_chapter_count: 0,
        no_headings: true,
        inferred_title,
    }
}

fn prune_stray_empty_headings(items: &mut Vec<ParsedItem>) {
    for level in [1u8, 2u8] {
        let mut titled_chapters = 0usize;
        let mut empty_with_body = 0usize;
        let mut in_empty_section = false;
        let mut empty_section_has_body = false;

        for item in items.iter() {
            match item {
                ParsedItem::Paragraph(p) if p.heading_level.is_some_and(|l| l <= level) => {
                    if in_empty_section && empty_section_has_body {
                        empty_with_body += 1;
                    }
                    in_empty_section = false;
                    empty_section_has_body = false;
                    if p.heading_level == Some(level) {
                        if p.plain.is_empty() && p.inlines.is_empty() {
                            in_empty_section = true;
                        } else if classify_node("", &p.plain, false) == NodeKind::Chapter {
                            titled_chapters += 1;
                        }
                    }
                }
                ParsedItem::Paragraph(p) if p.heading_level.is_some() => {}
                _ => {
                    if in_empty_section {
                        empty_section_has_body = true;
                    }
                }
            }
        }
        if in_empty_section && empty_section_has_body {
            empty_with_body += 1;
        }

        let keep_empty = empty_with_body >= 2 && titled_chapters == 0;
        if !keep_empty {
            items.retain(|item| {
                !matches!(
                    item,
                    ParsedItem::Paragraph(p)
                        if p.heading_level == Some(level)
                            && p.plain.is_empty()
                            && p.inlines.is_empty()
                )
            });
        }
    }
}

fn split_parts_and_chapters(
    items: Vec<ParsedItem>,
    fallback_title: &str,
    reg: &mut ExplicitAlignRegistry,
) -> (Vec<LiteraryNode>, usize, usize, usize) {
    let mut root: Vec<LiteraryNode> = Vec::new();
    let mut cur_part: Option<LiteraryNode> = None;
    let mut cur_chapter: Option<(NodeKind, String, BlockAccumulator)> = None;
    let mut preamble_acc = BlockAccumulator::new();
    let mut part_direct_acc = BlockAccumulator::new();
    let mut list_counters: HashMap<(String, u8), TrackedListCounter> = HashMap::new();
    let mut part_count = 0usize;
    let mut chapter_count = 0usize;
    let mut untitled_chapter_count = 0usize;
    let mut untitled_part_count = 0usize;

    let flush_chapter = |cur_chapter: &mut Option<(NodeKind, String, BlockAccumulator)>,
                         cur_part: &mut Option<LiteraryNode>,
                         root: &mut Vec<LiteraryNode>,
                         chapter_count: &mut usize,
                         untitled_chapter_count: &mut usize,
                         reg: &mut ExplicitAlignRegistry| {
        if let Some((kind, title, acc)) = cur_chapter.take() {
            let (temp_id, blocks) = acc.finish(reg);
            if title.is_empty() && blocks.is_empty() {
                return;
            }
            let (final_kind, final_title) = if title.is_empty() {
                *untitled_chapter_count = untitled_chapter_count.saturating_add(1);
                (
                    NodeKind::Chapter,
                    format!("Chapter {}", *untitled_chapter_count),
                )
            } else {
                (kind, title)
            };
            *chapter_count = chapter_count.saturating_add(1);
            let node = LiteraryNode {
                id: temp_id,
                kind: final_kind,
                title: final_title,
                blocks,
                children: Vec::new(),
            };
            if let Some(part) = cur_part.as_mut() {
                part.children.push(node);
            } else {
                root.push(node);
            }
        }
    };

    let flush_part = |cur_part: &mut Option<LiteraryNode>,
                      part_direct_acc: &mut BlockAccumulator,
                      root: &mut Vec<LiteraryNode>,
                      part_count: &mut usize,
                      chapter_count: &mut usize,
                      untitled_chapter_count: &mut usize,
                      untitled_part_count: &mut usize,
                      reg: &mut ExplicitAlignRegistry| {
        if let Some(mut part) = cur_part.take() {
            let (temp_id, direct) =
                std::mem::replace(part_direct_acc, BlockAccumulator::new()).finish(reg);
            if part.children.is_empty() {
                if part.title.is_empty() && direct.is_empty() {
                    return;
                }
                if part.title.is_empty() {
                    *untitled_chapter_count = untitled_chapter_count.saturating_add(1);
                    part.title = format!("Chapter {}", *untitled_chapter_count);
                    part.kind = NodeKind::Chapter;
                } else {
                    part.kind = classify_node("", &part.title, false);
                }
                // H1 with no H2 children (e.g. trailing Epilogue/Appendix) stays a root leaf.
                part.id = temp_id;
                part.blocks = direct;
                *chapter_count = chapter_count.saturating_add(1);
                root.push(part);
            } else {
                if part.title.is_empty() {
                    *untitled_part_count = untitled_part_count.saturating_add(1);
                    part.title = format!("Part {}", *untitled_part_count);
                }
                if !direct.is_empty() {
                    part.id = temp_id;
                    part.blocks = direct;
                }
                *part_count = part_count.saturating_add(1);
                root.push(part);
            }
        }
    };

    for item in items {
        match item {
            ParsedItem::Paragraph(p) if p.heading_level == Some(1) => {
                flush_chapter(
                    &mut cur_chapter,
                    &mut cur_part,
                    &mut root,
                    &mut chapter_count,
                    &mut untitled_chapter_count,
                    reg,
                );
                flush_part(
                    &mut cur_part,
                    &mut part_direct_acc,
                    &mut root,
                    &mut part_count,
                    &mut chapter_count,
                    &mut untitled_chapter_count,
                    &mut untitled_part_count,
                    reg,
                );
                flush_preamble(
                    &mut preamble_acc,
                    fallback_title,
                    &mut root,
                    &mut chapter_count,
                    reg,
                );
                let heading_notes = extract_footnotes(&p.inlines);
                cur_part = Some(LiteraryNode {
                    id: NodeId(0),
                    kind: NodeKind::Part,
                    title: p.plain,
                    blocks: Vec::new(),
                    children: Vec::new(),
                });
                if !heading_notes.is_empty() {
                    part_direct_acc.push_non_paragraph(Block::Paragraph {
                        content: heading_notes,
                        align: None,
                    });
                }
            }
            ParsedItem::Paragraph(p) if p.heading_level == Some(2) => {
                flush_chapter(
                    &mut cur_chapter,
                    &mut cur_part,
                    &mut root,
                    &mut chapter_count,
                    &mut untitled_chapter_count,
                    reg,
                );
                flush_preamble(
                    &mut preamble_acc,
                    fallback_title,
                    &mut root,
                    &mut chapter_count,
                    reg,
                );
                let heading_notes = extract_footnotes(&p.inlines);
                let mut acc = BlockAccumulator::new();
                if !heading_notes.is_empty() {
                    acc.push_non_paragraph(Block::Paragraph {
                        content: heading_notes,
                        align: None,
                    });
                }
                cur_chapter = Some((classify_node("", &p.plain, false), p.plain, acc));
            }
            ParsedItem::Paragraph(p) => {
                // Canonical formula: chapter_heading_level = 2 -> (source - 2 + 1).clamp(2, 6)
                let sub = p
                    .heading_level
                    .map(|lvl| (lvl.saturating_sub(2) + 1).clamp(2, 6));
                if let Some((_, _, ref mut acc)) = cur_chapter {
                    acc.push_paragraph(p, sub, &mut list_counters);
                } else if cur_part.is_some() {
                    part_direct_acc.push_paragraph(p, sub, &mut list_counters);
                } else {
                    preamble_acc.push_paragraph(p, sub, &mut list_counters);
                }
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => {
                if let Some((_, _, ref mut acc)) = cur_chapter {
                    acc.push_non_paragraph(b);
                } else if cur_part.is_some() {
                    part_direct_acc.push_non_paragraph(b);
                } else {
                    preamble_acc.push_non_paragraph(b);
                }
            }
            ParsedItem::SceneBreak => {
                if let Some((_, _, ref mut acc)) = cur_chapter {
                    acc.push_non_paragraph(Block::SceneBreak);
                } else if cur_part.is_some() {
                    part_direct_acc.push_non_paragraph(Block::SceneBreak);
                } else {
                    preamble_acc.push_non_paragraph(Block::SceneBreak);
                }
            }
        }
    }

    flush_chapter(
        &mut cur_chapter,
        &mut cur_part,
        &mut root,
        &mut chapter_count,
        &mut untitled_chapter_count,
        reg,
    );
    flush_part(
        &mut cur_part,
        &mut part_direct_acc,
        &mut root,
        &mut part_count,
        &mut chapter_count,
        &mut untitled_chapter_count,
        &mut untitled_part_count,
        reg,
    );
    flush_preamble(
        &mut preamble_acc,
        fallback_title,
        &mut root,
        &mut chapter_count,
        reg,
    );

    (root, part_count, chapter_count, untitled_chapter_count)
}

fn split_flat_level(
    items: Vec<ParsedItem>,
    chapter_level: u8,
    fallback_title: &str,
    reg: &mut ExplicitAlignRegistry,
) -> (Vec<LiteraryNode>, usize, usize) {
    let mut nodes: Vec<LiteraryNode> = Vec::new();
    let mut cur: Option<(NodeKind, String, BlockAccumulator)> = None;
    let mut preamble_acc = BlockAccumulator::new();
    let mut list_counters: HashMap<(String, u8), TrackedListCounter> = HashMap::new();
    let mut chapter_count = 0usize;
    let mut untitled_chapter_count = 0usize;

    let flush_cur = |cur: &mut Option<(NodeKind, String, BlockAccumulator)>,
                     nodes: &mut Vec<LiteraryNode>,
                     chapter_count: &mut usize,
                     untitled_chapter_count: &mut usize,
                     reg: &mut ExplicitAlignRegistry| {
        if let Some((kind, title, acc)) = cur.take() {
            let (temp_id, blocks) = acc.finish(reg);
            if title.is_empty() && blocks.is_empty() {
                return;
            }
            let (final_kind, final_title) = if title.is_empty() {
                *untitled_chapter_count = untitled_chapter_count.saturating_add(1);
                (
                    NodeKind::Chapter,
                    format!("Chapter {}", *untitled_chapter_count),
                )
            } else {
                (kind, title)
            };
            *chapter_count = chapter_count.saturating_add(1);
            nodes.push(LiteraryNode {
                id: temp_id,
                kind: final_kind,
                title: final_title,
                blocks,
                children: Vec::new(),
            });
        }
    };

    for item in items {
        match item {
            ParsedItem::Paragraph(p) if p.heading_level == Some(chapter_level) => {
                flush_cur(
                    &mut cur,
                    &mut nodes,
                    &mut chapter_count,
                    &mut untitled_chapter_count,
                    reg,
                );
                flush_preamble(
                    &mut preamble_acc,
                    fallback_title,
                    &mut nodes,
                    &mut chapter_count,
                    reg,
                );
                let is_first = nodes.is_empty();
                let heading_notes = extract_footnotes(&p.inlines);
                let mut acc = BlockAccumulator::new();
                if !heading_notes.is_empty() {
                    acc.push_non_paragraph(Block::Paragraph {
                        content: heading_notes,
                        align: None,
                    });
                }
                cur = Some((classify_node("", &p.plain, is_first), p.plain, acc));
            }
            ParsedItem::Paragraph(p) => {
                let sub = p
                    .heading_level
                    .map(|lvl| (lvl.saturating_sub(chapter_level) + 1).clamp(2, 6));
                if let Some((_, _, ref mut acc)) = cur {
                    acc.push_paragraph(p, sub, &mut list_counters);
                } else {
                    preamble_acc.push_paragraph(p, sub, &mut list_counters);
                }
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => {
                if let Some((_, _, ref mut acc)) = cur {
                    acc.push_non_paragraph(b);
                } else {
                    preamble_acc.push_non_paragraph(b);
                }
            }
            ParsedItem::SceneBreak => {
                if let Some((_, _, ref mut acc)) = cur {
                    acc.push_non_paragraph(Block::SceneBreak);
                } else {
                    preamble_acc.push_non_paragraph(Block::SceneBreak);
                }
            }
        }
    }

    flush_cur(
        &mut cur,
        &mut nodes,
        &mut chapter_count,
        &mut untitled_chapter_count,
        reg,
    );
    flush_preamble(
        &mut preamble_acc,
        fallback_title,
        &mut nodes,
        &mut chapter_count,
        reg,
    );

    (nodes, chapter_count, untitled_chapter_count)
}

fn suppress_dominant_start_edge_alignment(
    nodes: &mut [LiteraryNode],
    explicit_align: &ExplicitAlignRegistry,
    is_rtl: bool,
) {
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let mut total_para = 0usize;
    let mut start_para = 0usize;
    fn count_walk(
        nodes: &[LiteraryNode],
        explicit_align: &ExplicitAlignRegistry,
        start_edge: TextAlign,
        total: &mut usize,
        start: &mut usize,
    ) {
        for n in nodes {
            for (idx, b) in n.blocks.iter().enumerate() {
                if let Block::Paragraph { align, .. } = b {
                    *total = total.saturating_add(1);
                    if *align == Some(start_edge) && !explicit_align.is_explicit(n.id, idx) {
                        *start = start.saturating_add(1);
                    }
                }
            }
            count_walk(&n.children, explicit_align, start_edge, total, start);
        }
    }
    count_walk(
        nodes,
        explicit_align,
        start_edge,
        &mut total_para,
        &mut start_para,
    );
    if total_para == 0 || start_para * 2 <= total_para {
        return;
    }
    fn clear_walk(
        nodes: &mut [LiteraryNode],
        explicit_align: &ExplicitAlignRegistry,
        start_edge: TextAlign,
    ) {
        for n in nodes {
            for (idx, b) in n.blocks.iter_mut().enumerate() {
                if let Block::Paragraph { align, .. } = b
                    && *align == Some(start_edge)
                    && !explicit_align.is_explicit(n.id, idx)
                {
                    *align = None;
                }
            }
            clear_walk(&mut n.children, explicit_align, start_edge);
        }
    }
    clear_walk(nodes, explicit_align, start_edge);
}

fn assign_ids(nodes: &mut [LiteraryNode], next: &mut u32) -> Result<(), ImportError> {
    for n in nodes {
        n.id = NodeId(*next);
        *next = next.checked_add(1).ok_or_else(|| {
            ImportError::InvalidStructure("document exceeds maximum node count".into())
        })?;
        assign_ids(&mut n.children, next)?;
    }
    Ok(())
}

fn count_nodes(nodes: &[LiteraryNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1usize.saturating_add(count_nodes(&n.children)))
        .sum()
}
