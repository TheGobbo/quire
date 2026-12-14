use std::collections::{HashMap, HashSet};

use quire_core::diagnostics::ImportSplitRule;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::outline::{
    OutlineItem, OutlineMeta, OutlineTreeResult, PreambleDecision, StructureDecision,
    StructurePolicy, build_outline_tree, classify_preamble_kind, extract_footnotes,
};
use quire_core::importer::postprocess::classify_node;
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::{
    Block, LiteraryNode, NodeId, NodeKind, OrderedListStyle, SourceFormat, TextAlign,
};

use crate::parser::{ParsedItem, ParsedParagraph};
use crate::styles::QuireStyle;

/// Converts a flat stream of [`ParsedItem`]s into a canonical [`LiteraryNode`] tree.
/// `Quire*` styled documents use depth-based stack nesting; standard OOXML heading documents
/// delegate directly to `quire_core::importer::outline::build_outline_tree` (`DA-12`).
pub(crate) fn build_tree_from_items(
    items: Vec<ParsedItem>,
    core_title: Option<&str>,
    fallback_title: &str,
    is_rtl: bool,
    policy: StructurePolicy,
    content_budget: &mut ImportContentBudget,
) -> Result<OutlineTreeResult, ImportError> {
    let has_quire_structural = items.iter().any(|it| {
        matches!(
            it,
            ParsedItem::Paragraph(p)
                if matches!(p.quire_style, Some(QuireStyle::Container(_) | QuireStyle::Leaf(_)))
        )
    });

    let mut built = if has_quire_structural && policy == StructurePolicy::Auto {
        let mut res = build_quire_style_tree(items, fallback_title);
        suppress_dominant_start_edge_alignment(&mut res.tree, &res.explicit_align, is_rtl);
        let mut next_id = 1u32;
        let nodes = assign_ids(&mut res.tree, &mut next_id)?;
        content_budget.add_nodes(nodes)?;
        res
    } else {
        let mut res =
            build_standard_heading_tree(items, core_title, fallback_title, policy, content_budget)?;
        suppress_dominant_start_edge_alignment(&mut res.tree, &res.explicit_align, is_rtl);
        res
    };
    built.explicit_align.clear();
    Ok(built)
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

/// Consecutive code paragraphs, one line each, that become one preformatted block.
struct ActiveCode {
    content: Vec<quire_core::model::Inline>,
    lines: usize,
    /// The paragraphs read as quoted, so the block goes into the blockquote.
    in_quote: bool,
}

/// Groups consecutive `Block::List` items, consecutive `Block::BlockQuote` paragraphs, and
/// consecutive code paragraphs cleanly while preserving per-block explicit alignment flags.
#[derive(Default)]
struct BlockAccumulator {
    blocks: Vec<Block>,
    explicit_align_indices: Vec<usize>,
    active_list: Option<ActiveDocxList>,
    active_quote: Vec<Block>,
    active_code: Option<ActiveCode>,
}

impl BlockAccumulator {
    fn flush_list(&mut self) {
        if let Some(list) = self.active_list.take()
            && !list.items.is_empty()
        {
            self.blocks.push(if list.ordered {
                Block::ordered_list(list.items, list.start, list.list_style)
            } else {
                Block::list(false, list.items)
            });
        }
    }

    /// Ends the open code block in the stored shape of preformatted text: tabs expanded, blank
    /// lines at its edges gone.
    fn flush_code(&mut self) {
        let Some(code) = self.active_code.take() else {
            return;
        };
        let content = quire_core::model::normalize_preformatted(code.content);
        if content.is_empty() {
            return;
        }
        let block = Block::Preformatted {
            content,
            language: None,
        };
        if code.in_quote {
            self.active_quote.push(block);
        } else {
            self.blocks.push(block);
        }
    }

    /// Adds a code paragraph as the next line of the open code block.
    fn push_code(&mut self, p: ParsedParagraph) {
        use quire_core::model::Inline;
        self.flush_list();
        if self
            .active_code
            .as_ref()
            .is_some_and(|c| c.in_quote != p.is_quote)
        {
            self.flush_code();
        }
        if !p.is_quote && self.active_code.is_none() {
            self.flush_quote();
        }
        let code = self.active_code.get_or_insert_with(|| ActiveCode {
            content: Vec::new(),
            lines: 0,
            in_quote: p.is_quote,
        });
        if code.lines > 0 {
            code.content.push(Inline::LineBreak);
        }
        code.content.extend(p.inlines);
        code.lines += 1;
    }

    fn flush_quote(&mut self) {
        self.flush_code();
        if !self.active_quote.is_empty() {
            self.blocks
                .push(Block::BlockQuote(std::mem::take(&mut self.active_quote)));
        }
    }

    fn push_paragraph(
        &mut self,
        p: ParsedParagraph,
        subheading_level: Option<u8>,
        list_counters: &mut HashMap<(String, u8), TrackedListCounter>,
    ) {
        if p.is_code && subheading_level.is_none() && p.list_info.is_none() {
            self.push_code(p);
            return;
        }
        self.flush_code();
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
                let start = info.ordered.then(|| {
                    list_counters
                        .get(&(info.num_id.clone(), info.ilvl))
                        .map_or(info.initial_start, |prev| prev.value.saturating_add(1))
                });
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

    fn finish(
        mut self,
        next_temp_id: &mut u32,
        reg: &mut HashMap<NodeId, HashSet<usize>>,
    ) -> (NodeId, Vec<Block>) {
        self.flush_list();
        self.flush_quote();
        let id = if self.explicit_align_indices.is_empty() {
            NodeId(0)
        } else {
            *next_temp_id = next_temp_id.saturating_add(1);
            let id = NodeId(*next_temp_id);
            reg.insert(id, self.explicit_align_indices.into_iter().collect());
            id
        };
        (id, self.blocks)
    }

    fn drain_into_outline(&mut self, out: &mut Vec<OutlineItem>) {
        self.flush_list();
        self.flush_quote();
        if self.blocks.is_empty() {
            return;
        }
        let explicit_set: HashSet<usize> = self.explicit_align_indices.drain(..).collect();
        for (idx, block) in self.blocks.drain(..).enumerate() {
            out.push(OutlineItem::Block {
                block,
                align_explicit: explicit_set.contains(&idx),
            });
        }
    }
}

fn default_quire_leaf_level(has_containers: bool) -> u8 {
    if has_containers { 2 } else { 1 }
}

fn effective_docx_heading_level(p: &ParsedParagraph, has_containers: bool) -> Option<u8> {
    p.heading_level.or_else(|| match p.quire_style {
        Some(QuireStyle::Container(_)) => {
            Some(p.direct_outline_lvl.map_or(1, |o| o.saturating_add(1)))
        }
        Some(QuireStyle::Leaf(_)) => Some(p.direct_outline_lvl.map_or_else(
            || default_quire_leaf_level(has_containers),
            |o| o.saturating_add(1),
        )),
        Some(QuireStyle::Subheading(lvl)) => Some(lvl),
        _ => None,
    })
}

/// Converts standard OOXML items into [`OutlineItem`]s and delegates to `build_outline_tree`.
fn build_standard_heading_tree(
    mut items: Vec<ParsedItem>,
    core_title: Option<&str>,
    fallback_title: &str,
    policy: StructurePolicy,
    content_budget: &mut ImportContentBudget,
) -> Result<quire_core::importer::outline::OutlineTreeResult, ImportError> {
    let mut title_style_inferred: Option<String> = None;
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
            title_style_inferred = Some(p.plain);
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
                    is_code: false,
                    list_info: None,
                }),
            );
        }
    }

    let has_containers = items.iter().any(|it| {
        matches!(
            it,
            ParsedItem::Paragraph(p) if matches!(p.quire_style, Some(QuireStyle::Container(_)))
        )
    });
    let mut outline = Vec::with_capacity(items.len());
    let mut acc = BlockAccumulator::default();
    let mut list_counters = HashMap::new();

    for item in items {
        match item {
            ParsedItem::Paragraph(p) => {
                if let Some(level) = effective_docx_heading_level(&p, has_containers) {
                    acc.drain_into_outline(&mut outline);
                    let footnotes = extract_footnotes(&p.inlines);
                    outline.push(OutlineItem::Heading {
                        level: level.clamp(1, 6),
                        title: p.plain,
                        inlines: p.inlines,
                        align: p.align,
                        explicit_kind: None,
                        footnotes,
                    });
                } else {
                    acc.push_paragraph(p, None, &mut list_counters);
                }
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => acc.push_non_paragraph(b),
            ParsedItem::SceneBreak => acc.push_non_paragraph(Block::SceneBreak),
        }
    }
    acc.drain_into_outline(&mut outline);

    let mut built = build_outline_tree(
        outline,
        OutlineMeta {
            source_format: SourceFormat::Docx,
            explicit_title: core_title.or(title_style_inferred.as_deref()),
            fallback_title,
            format_policy_hint: None,
        },
        policy,
        content_budget,
    )?;
    if built.inferred_title.is_none() {
        built.inferred_title = title_style_inferred;
    }
    Ok(built)
}

/// Depth-based stack nesting for `Quire*` local-evidence styles.
fn build_quire_style_tree(items: Vec<ParsedItem>, fallback_title: &str) -> OutlineTreeResult {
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
    struct State<'a> {
        fallback_title: &'a str,
        roots: Vec<LiteraryNode>,
        stack: Vec<OpenContainer>,
        active_leaf: Option<ActiveLeaf>,
        preamble_acc: BlockAccumulator,
        next_temp_id: u32,
        explicit_align: HashMap<NodeId, HashSet<usize>>,
        decision: StructureDecision,
    }

    impl State<'_> {
        fn attach(&mut self, node: LiteraryNode) {
            if let Some(parent) = self.stack.last_mut() {
                parent.node.children.push(node);
            } else {
                self.roots.push(node);
            }
        }

        fn flush_leaf(&mut self) {
            if let Some(leaf) = self.active_leaf.take() {
                let (id, blocks) = leaf
                    .acc
                    .finish(&mut self.next_temp_id, &mut self.explicit_align);
                if leaf.title.is_empty() && blocks.is_empty() {
                    self.decision.dropped_empty_sections =
                        self.decision.dropped_empty_sections.saturating_add(1);
                    return;
                }
                self.decision.chapter_count = self.decision.chapter_count.saturating_add(1);
                self.decision.untitled_chapters += usize::from(leaf.title.is_empty());
                self.attach(LiteraryNode {
                    id,
                    kind: leaf.kind,
                    title: leaf.title,
                    blocks,
                    children: Vec::new(),
                });
            }
        }

        fn flush_pending_prose(&mut self) {
            let (id, blocks) = std::mem::take(&mut self.preamble_acc)
                .finish(&mut self.next_temp_id, &mut self.explicit_align);
            if blocks.is_empty() {
                return;
            }
            if let Some(parent) = self.stack.last_mut() {
                if parent.node.blocks.is_empty() {
                    parent.node.id = id;
                    parent.node.blocks = blocks;
                } else {
                    parent.node.blocks.extend(blocks);
                }
            } else {
                let (kind, dec) = classify_preamble_kind(&blocks, self.fallback_title);
                self.decision.preamble = dec;
                self.decision.chapter_count = self.decision.chapter_count.saturating_add(1);
                self.roots.push(LiteraryNode {
                    id,
                    kind,
                    title: self.fallback_title.to_string(),
                    blocks,
                    children: Vec::new(),
                });
            }
        }

        fn pop_to_depth(&mut self, target_depth: u8) {
            while self.stack.last().is_some_and(|c| c.depth >= target_depth) {
                if let Some(popped) = self.stack.pop() {
                    self.attach(popped.node);
                }
            }
        }

        fn target_acc(&mut self) -> &mut BlockAccumulator {
            self.active_leaf
                .as_mut()
                .map_or(&mut self.preamble_acc, |l| &mut l.acc)
        }

        fn open_leaf(
            &mut self,
            kind: NodeKind,
            title: String,
            chapter_heading_level: u8,
            inlines: &[quire_core::model::Inline],
        ) {
            let notes = extract_footnotes(inlines);
            let mut acc = BlockAccumulator::default();
            if !notes.is_empty() {
                acc.push_non_paragraph(Block::Paragraph {
                    content: notes,
                    align: None,
                });
            }
            self.active_leaf = Some(ActiveLeaf {
                kind,
                title,
                chapter_heading_level,
                acc,
            });
        }
    }

    let mut st = State {
        fallback_title,
        roots: Vec::new(),
        stack: Vec::new(),
        active_leaf: None,
        preamble_acc: BlockAccumulator::default(),
        next_temp_id: 0,
        explicit_align: HashMap::new(),
        decision: StructureDecision {
            policy: StructurePolicy::Auto,
            split_rule: ImportSplitRule::DocxQuireStyles,
            part_level: None,
            chapter_level: None,
            heading_counts: [0; 6],
            part_count: 0,
            chapter_count: 0,
            untitled_chapters: 0,
            untitled_parts: 0,
            dropped_empty_subheadings: 0,
            dropped_empty_sections: 0,
            preamble: PreambleDecision::None,
            toc: None,
        },
    };
    let has_containers = items.iter().any(|it| {
        matches!(
            it,
            ParsedItem::Paragraph(p) if matches!(p.quire_style, Some(QuireStyle::Container(_)))
        )
    });
    let mut list_counters = HashMap::new();

    for item in items {
        match item {
            ParsedItem::Paragraph(p) => {
                if let Some(lvl) = effective_docx_heading_level(&p, has_containers) {
                    let idx = (lvl.clamp(1, 6) - 1) as usize;
                    st.decision.heading_counts[idx] =
                        st.decision.heading_counts[idx].saturating_add(1);
                }
                match p.quire_style {
                    Some(QuireStyle::Container(kind)) => {
                        st.flush_leaf();
                        st.flush_pending_prose();
                        let depth = p.direct_outline_lvl.unwrap_or_else(|| rank_depth(kind));
                        st.pop_to_depth(depth);
                        let notes = extract_footnotes(&p.inlines);
                        st.decision.part_count = st.decision.part_count.saturating_add(1);
                        st.decision.untitled_parts += usize::from(p.plain.is_empty());
                        st.stack.push(OpenContainer {
                            depth,
                            node: LiteraryNode {
                                id: NodeId(0),
                                kind,
                                title: p.plain,
                                blocks: Vec::new(),
                                children: Vec::new(),
                            },
                        });
                        if !notes.is_empty() {
                            st.preamble_acc.push_non_paragraph(Block::Paragraph {
                                content: notes,
                                align: None,
                            });
                        }
                    }
                    Some(QuireStyle::Leaf(kind)) => {
                        st.flush_leaf();
                        st.flush_pending_prose();
                        let depth = p.direct_outline_lvl.unwrap_or_else(|| rank_depth(kind));
                        st.pop_to_depth(depth);
                        let ch_lvl = p.direct_outline_lvl.map_or_else(
                            || default_quire_leaf_level(has_containers),
                            |o| o.saturating_add(1),
                        );
                        st.open_leaf(kind, p.plain, ch_lvl, &p.inlines);
                    }
                    Some(QuireStyle::Subheading(lvl)) => {
                        st.target_acc()
                            .push_paragraph(p, Some(lvl), &mut list_counters);
                    }
                    None
                    | Some(
                        QuireStyle::SceneBreak
                        | QuireStyle::LiteralParagraph
                        | QuireStyle::LiteralListItem
                        | QuireStyle::Align(_),
                    ) => {
                        if let Some(hlvl) = p.heading_level
                            && hlvl <= 2
                            && !p.plain.is_empty()
                            && st.active_leaf.is_some()
                        {
                            let d = p
                                .direct_outline_lvl
                                .unwrap_or_else(|| hlvl.saturating_sub(1));
                            let cur_leaf_depth =
                                st.stack.last().map_or(0, |c| c.depth.saturating_add(1));
                            if d <= cur_leaf_depth {
                                st.flush_leaf();
                                st.pop_to_depth(d);
                                let kind = classify_node("", &p.plain, false);
                                st.open_leaf(kind, p.plain, hlvl, &p.inlines);
                                continue;
                            }
                        }
                        let base = st
                            .active_leaf
                            .as_ref()
                            .map_or(1, |l| l.chapter_heading_level);
                        let sub = p
                            .heading_level
                            .map(|lvl| (lvl.saturating_sub(base) + 1).clamp(2, 6));
                        st.target_acc().push_paragraph(p, sub, &mut list_counters);
                    }
                }
            }
            ParsedItem::Table(b) | ParsedItem::Image(b) => st.target_acc().push_non_paragraph(b),
            ParsedItem::SceneBreak => st.target_acc().push_non_paragraph(Block::SceneBreak),
        }
    }

    st.flush_leaf();
    st.flush_pending_prose();
    while let Some(popped) = st.stack.pop() {
        st.attach(popped.node);
    }

    OutlineTreeResult {
        tree: st.roots,
        decision: st.decision,
        no_headings: false,
        inferred_title: None,
        explicit_align: st.explicit_align,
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

fn suppress_dominant_start_edge_alignment(
    nodes: &mut [LiteraryNode],
    explicit_align: &HashMap<NodeId, HashSet<usize>>,
    is_rtl: bool,
) {
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let is_explicit = |id: NodeId, idx: usize| {
        id.0 != 0 && explicit_align.get(&id).is_some_and(|s| s.contains(&idx))
    };
    fn count(
        nodes: &[LiteraryNode],
        edge: TextAlign,
        is_exp: &impl Fn(NodeId, usize) -> bool,
        tot: &mut usize,
        matched: &mut usize,
    ) {
        for n in nodes {
            for (idx, b) in n.blocks.iter().enumerate() {
                if let Block::Paragraph { align, .. } = b {
                    *tot = tot.saturating_add(1);
                    if *align == Some(edge) && !is_exp(n.id, idx) {
                        *matched = matched.saturating_add(1);
                    }
                }
            }
            count(&n.children, edge, is_exp, tot, matched);
        }
    }
    let (mut total, mut matched) = (0, 0);
    count(nodes, start_edge, &is_explicit, &mut total, &mut matched);
    if total == 0 || matched * 2 <= total {
        return;
    }
    fn clear(nodes: &mut [LiteraryNode], edge: TextAlign, is_exp: &impl Fn(NodeId, usize) -> bool) {
        for n in nodes {
            for (idx, b) in n.blocks.iter_mut().enumerate() {
                if let Block::Paragraph { align, .. } = b
                    && *align == Some(edge)
                    && !is_exp(n.id, idx)
                {
                    *align = None;
                }
            }
            clear(&mut n.children, edge, is_exp);
        }
    }
    clear(nodes, start_edge, &is_explicit);
}

fn assign_ids(nodes: &mut [LiteraryNode], next: &mut u32) -> Result<usize, ImportError> {
    let mut count = 0usize;
    for n in nodes {
        n.id = NodeId(*next);
        *next = next.checked_add(1).ok_or_else(|| {
            ImportError::invalid_structure(
                ImportStructureReason::NodeLimit,
                "document exceeds maximum node count",
            )
        })?;
        count = count
            .saturating_add(1)
            .saturating_add(assign_ids(&mut n.children, next)?);
    }
    Ok(count)
}
