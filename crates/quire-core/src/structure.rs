pub(crate) mod subtitles;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::{BookDiagnostics, SpecialPageKind, StructuredWarning};
use crate::edit::EditError;
use crate::error::SpecError;
use crate::impose::{SignaturePlan, plan_signatures_for_document};
use crate::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetId, Block, ChapterNumbers,
    ChapterStart, ContractBounds, DEFAULT_PAPER_CALIPER_MM, Inline, LayoutSpec, LiteraryNode,
    MM_TO_PT, NodeId, NodeKind, PhysicalBook, Project, TocConfig, TocStyle, Work,
    bounds::{
        MAX_PAGE_SUBTITLE_CHARS, MAX_PAGE_TITLE_CHARS, SPLIT_TARGET_PAGES_MAX,
        SPLIT_TARGET_PAGES_MIN,
    },
    layout::TocPatch,
    plain_lines, validate_text_field,
};
use crate::policy::MAX_TITLE_CHARS;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct PhysicalSplitSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author_line: Option<String>,
    pub node_ids: Vec<NodeId>,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "= toc.enabled"))]
    pub include_toc: Option<bool>,
    #[serde(default)]
    pub toc: Option<TocPatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct VolumeEstimate {
    pub volume_id: u32,
    pub title: String,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
    /// Pattern producing the printed subtitle. Absent for literal text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub author_line: Option<String>,
    /// Number of `NodeKind::Chapter` nodes assigned to this volume (matches `StructureReport.chapter_count` sums).
    pub chapter_count: usize,
    /// Total assigned reading-order nodes (including any FrontMatter / BackMatter).
    pub node_count: usize,
    /// Exact assigned content node IDs in reading order (preserves gapped/explicit splits).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub node_ids: Vec<NodeId>,
    pub word_count: usize,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub first_node: Option<NodeId>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub last_node: Option<NodeId>,
    /// Literary containers spanned (e.g. `["Volume 1: Clown"]`, showing mid-volume splits clearly).
    pub literary_containers: Vec<String>,
    /// Layout-aware page estimate computed from actual trim, margins, font size, leading, and paragraph density.
    pub estimated_pages: usize,
    pub estimated_spine_mm: f64,
    /// Pre-compile signature estimate from `estimated_pages` and this volume's imposition settings
    /// so binders can inspect signature count and blank padding before running a full compile.
    pub estimated_signature_plan: SignaturePlan,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Machine-readable counterpart to `warnings`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Cached per-leaf estimate row so split previews and added-page estimates do arithmetic
/// over leaves without re-walking blocks.
#[derive(Debug, Clone)]
pub struct LeafEstimateRow {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub word_count: usize,
    pub raw_pages_with_sink: f64,
    pub raw_pages_no_sink: f64,
    pub weight_pages: f64,
    pub boilerplate: bool,
    pub group_id: Option<NodeId>,
    pub group_title: Option<String>,
    pub ancestor_trail: Vec<(NodeId, String)>,
}

/// Layout fields that affect `estimate_node_raw_pages_with_sink`.
#[derive(Debug, Clone, PartialEq)]
struct LeafMetricsLayoutKey {
    trim_width_mm: f64,
    trim_height_mm: f64,
    margin_inner_mm: f64,
    margin_outer_mm: f64,
    margin_top_mm: f64,
    margin_bottom_mm: f64,
    font_size_pt: f64,
    leading_pt: f64,
    chapter_top_space_mm: f64,
}

impl LeafMetricsLayoutKey {
    fn from_layout(layout: &LayoutSpec) -> Self {
        Self {
            trim_width_mm: layout.trim_width_mm,
            trim_height_mm: layout.trim_height_mm,
            margin_inner_mm: layout.margin_inner_mm,
            margin_outer_mm: layout.margin_outer_mm,
            margin_top_mm: layout.margin_top_mm,
            margin_bottom_mm: layout.margin_bottom_mm,
            font_size_pt: layout.font_size_pt,
            leading_pt: layout.leading_pt,
            chapter_top_space_mm: layout.chapter_top_space_mm,
        }
    }
}

/// Precomputed per-leaf table built once per `(state_version, base_layout)`.
#[derive(Debug, Clone)]
pub struct LeafEstimateTable {
    pub rows: Vec<LeafEstimateRow>,
    pub by_id: HashMap<NodeId, usize>,
    layout_key: LeafMetricsLayoutKey,
}

impl LeafEstimateTable {
    pub fn build(work: &Work, layout: &LayoutSpec, chapter_numbers: &ChapterNumbers) -> Self {
        let reading = work.reading_order_nodes();
        let resolved_titles = work.resolved_titles_for(layout, chapter_numbers);
        let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
        let mut rows = Vec::with_capacity(reading.len());
        let mut by_id = HashMap::with_capacity(reading.len());
        let metrics = BodyMetrics::new(layout);
        for node in reading {
            let trail: Vec<(NodeId, String)> = ancestors_map
                .get(&node.id)
                .map(|v| v.iter().map(|&(id, t)| (id, t.to_string())).collect())
                .unwrap_or_default();
            let (group_id, group_title) = trail
                .first()
                .map(|(id, t)| (Some(*id), Some(t.clone())))
                .unwrap_or((None, None));
            let (raw_with, raw_no) = metrics.node_raw_pages_pair(node, layout);
            let weight_pages = weight_pages_for_raw(raw_with, layout.chapter_start);
            let idx = rows.len();
            by_id.insert(node.id, idx);
            rows.push(LeafEstimateRow {
                node_id: node.id,
                kind: node.kind,
                word_count: node.own_word_count(),
                raw_pages_with_sink: raw_with,
                raw_pages_no_sink: raw_no,
                weight_pages,
                boilerplate: crate::model::is_auto_excluded_boilerplate(node),
                group_id,
                group_title,
                ancestor_trail: trail,
            });
        }
        Self {
            rows,
            by_id,
            layout_key: LeafMetricsLayoutKey::from_layout(layout),
        }
    }

    pub fn get(&self, id: NodeId) -> Option<&LeafEstimateRow> {
        self.by_id.get(&id).map(|&idx| &self.rows[idx])
    }

    fn matches_raw_pages_layout(&self, layout: &LayoutSpec) -> bool {
        self.layout_key == LeafMetricsLayoutKey::from_layout(layout)
    }
}

/// Per-leaf page and container grouping metadata returned by a split dry run.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct LeafSplitEstimate {
    pub node_id: NodeId,
    /// Partition-independent estimated pages for proportional bar widths.
    pub weight_pages: f64,
    /// Estimated pages this leaf occupies inside its draft physical book (`0` if unassigned).
    pub pages: usize,
    /// Outermost literary container ID, keyed by `NodeId` rather than title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub group_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub group_title: Option<String>,
}

/// One suggested physical book boundary returned by dry-run auto-split.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SplitSuggestionVolume {
    pub first_node: NodeId,
    pub node_ids: Vec<NodeId>,
    pub estimated_pages: usize,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
}

/// Suggested auto-split plan computed without mutating project state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SplitSuggestion {
    pub target_pages: usize,
    pub respect_containers: bool,
    pub volumes: Vec<SplitSuggestionVolume>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Dry-run response for `set_physical_splits`, carrying per-book estimates,
/// per-leaf weights/groups, unassigned IDs, bounds, optional auto suggestion, and `state_version`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SplitPreviewReport {
    pub dry_run: bool,
    pub state_version: u64,
    pub volumes: Vec<VolumeEstimate>,
    pub leaves: Vec<LeafSplitEstimate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unassigned_node_ids: Vec<NodeId>,
    pub bounds: ContractBounds,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub suggestion: Option<SplitSuggestion>,
}

/// Groups a contiguous set of sibling literary nodes (at top-level or inside an existing
/// container) under a new container (`Volume`, `Part`, or `Book`).
/// Rejects unknown IDs, duplicates, and non-contiguous selections so grouping never silently reorders the book.
pub fn group_literary_nodes(
    work: &mut Work,
    kind: NodeKind,
    title: String,
    member_ids: &[NodeId],
) -> Result<NodeId, String> {
    group_literary_nodes_with_detail(work, kind, title, member_ids).map_err(EditError::into_message)
}

pub(crate) fn group_literary_nodes_with_detail(
    work: &mut Work,
    kind: NodeKind,
    title: String,
    member_ids: &[NodeId],
) -> Result<NodeId, EditError> {
    if !kind.is_container() {
        return Err(EditError::InvalidInput(
            "container kind must be part, volume, or book".into(),
        ));
    }
    if title.trim().is_empty() {
        return Err(EditError::InvalidInput(
            "container title must not be empty".into(),
        ));
    }
    validate_text_field(&title, "title", MAX_TITLE_CHARS)?;
    if member_ids.is_empty() {
        return Err(EditError::InvalidInput(
            "member_ids must not be empty".into(),
        ));
    }

    let new_id = {
        let node_map = work.node_map();
        let mut unique_check = HashSet::with_capacity(member_ids.len());
        for &id in member_ids {
            if !unique_check.insert(id) {
                return Err(format!("duplicate node_id {} in member_ids", id.0).into());
            }
            if !node_map.contains_key(&id) {
                return Err(format!("unknown node_id {}", id.0).into());
            }
        }
        let live_max = node_map.keys().map(|id| id.0).max().unwrap_or(0);
        let candidate = work
            .next_node_id
            .unwrap_or(0)
            .max(live_max.saturating_add(1));
        if candidate == u32::MAX || node_map.contains_key(&NodeId(candidate)) {
            return Err(EditError::InvalidInput("node ID space exhausted".into()));
        }
        NodeId(candidate)
    };
    let unique: HashSet<NodeId> = member_ids.iter().copied().collect();
    let mut title_opt = Some(title);

    fn subtree_depth(node: &LiteraryNode) -> usize {
        1 + node.children.iter().map(subtree_depth).max().unwrap_or(0)
    }

    fn try_group_in(
        siblings: &mut Vec<LiteraryNode>,
        parent_depth: usize,
        kind: NodeKind,
        title_opt: &mut Option<String>,
        new_id: NodeId,
        target: &HashSet<NodeId>,
    ) -> Result<bool, String> {
        let positions: Vec<usize> = siblings
            .iter()
            .enumerate()
            .filter_map(|(idx, n)| target.contains(&n.id).then_some(idx))
            .collect();

        if !positions.is_empty() {
            if positions.len() != target.len() {
                return Err(
                    "member_ids must all share the same parent container (cannot group across levels)"
                        .into(),
                );
            }
            let min_pos = positions[0];
            let max_pos = *positions.last().unwrap();
            if max_pos - min_pos + 1 != positions.len() {
                return Err(
                    "member_ids must be contiguous in reading order (non-contiguous grouping would reorder the book)"
                        .into(),
                );
            }
            let max_member_depth = siblings[min_pos..=max_pos]
                .iter()
                .map(subtree_depth)
                .max()
                .unwrap_or(0);
            if parent_depth
                .saturating_add(1)
                .saturating_add(max_member_depth)
                > crate::model::MAX_TREE_DEPTH
            {
                return Err(format!(
                    "grouping would exceed maximum tree depth of {}",
                    crate::model::MAX_TREE_DEPTH
                ));
            }

            let children: Vec<LiteraryNode> = siblings.drain(min_pos..=max_pos).collect();
            let container = LiteraryNode {
                id: new_id,
                kind,
                title: title_opt.take().unwrap_or_default(),
                blocks: Vec::new(),
                children,
            };
            siblings.insert(min_pos, container);
            return Ok(true);
        }

        for node in siblings.iter_mut() {
            if try_group_in(
                &mut node.children,
                parent_depth.saturating_add(1),
                kind,
                title_opt,
                new_id,
                target,
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    let grouped = try_group_in(&mut work.tree, 0, kind, &mut title_opt, new_id, &unique)?;
    if !grouped {
        return Err(EditError::InvalidInput(
            "member_ids must all share the same parent container".into(),
        ));
    }
    work.next_node_id = Some(new_id.0.saturating_add(1));
    Ok(new_id)
}

/// Dissolves a pure literary container (`Volume`, `Part`, or `Book`), restoring its children
/// in exact reading order at the container's position. Refuses containers that carry direct
/// content blocks or have no child nodes so ungrouping never drops text or leaves an empty tree.
pub fn ungroup_literary_node(work: &mut Work, container_id: NodeId) -> Result<usize, String> {
    fn try_ungroup(
        siblings: &mut Vec<LiteraryNode>,
        target: NodeId,
    ) -> Result<Option<usize>, String> {
        if let Some(pos) = siblings.iter().position(|n| n.id == target) {
            if !siblings[pos].kind.is_container() {
                return Err(format!(
                    "node {} is not a container (part, volume, or book)",
                    target.0
                ));
            }
            if !siblings[pos].blocks.is_empty() {
                return Err(format!(
                    "cannot ungroup node {} because it contains direct content blocks",
                    target.0
                ));
            }
            if siblings[pos].children.is_empty() {
                return Err(format!(
                    "cannot ungroup node {} because it has no child nodes to restore",
                    target.0
                ));
            }
            let removed = siblings.remove(pos);
            let restored = removed.children.len();
            siblings.splice(pos..pos, removed.children);
            return Ok(Some(restored));
        }
        for node in siblings.iter_mut() {
            if let Some(n) = try_ungroup(&mut node.children, target)? {
                return Ok(Some(n));
            }
        }
        Ok(None)
    }

    let live_max = work.node_map().keys().map(|id| id.0).max().unwrap_or(0);
    let restored = try_ungroup(&mut work.tree, container_id)?
        .ok_or_else(|| format!("node {} not found", container_id.0))?;
    work.next_node_id = Some(
        work.next_node_id
            .unwrap_or(0)
            .max(live_max.saturating_add(1))
            .max(container_id.0.saturating_add(1)),
    );
    Ok(restored)
}

/// Renames and/or reclassifies a literary node (e.g. marking scraper notes as `BackMatter`).
/// Rejects turning a container that still has children into a non-container kind,
/// and returns `Ok(true)` only when metadata actually changed.
pub fn update_node_metadata(
    work: &mut Work,
    node_id: NodeId,
    title: Option<String>,
    kind: Option<NodeKind>,
) -> Result<bool, String> {
    update_node_metadata_with_detail(work, node_id, title, kind).map_err(EditError::into_message)
}

pub(crate) fn update_node_metadata_with_detail(
    work: &mut Work,
    node_id: NodeId,
    title: Option<String>,
    kind: Option<NodeKind>,
) -> Result<bool, EditError> {
    if let Some(ref t) = title {
        if t.trim().is_empty() {
            return Err(EditError::InvalidInput(
                "node title must not be empty".into(),
            ));
        }
        validate_text_field(t, "title", MAX_TITLE_CHARS)?;
    }
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if let Some(k) = kind
        && !node.children.is_empty()
        && !k.is_container()
    {
        return Err(format!(
            "cannot change node {} to non-container kind while it has {} child node(s); ungroup it first",
            node_id.0,
            node.children.len()
        ).into());
    }
    let mut changed = false;
    if let Some(t) = title
        && node.title != t
    {
        node.title = t;
        changed = true;
    }
    if let Some(k) = kind
        && node.kind != k
    {
        node.kind = k;
        changed = true;
    }
    Ok(changed)
}

/// Outcome of [`merge_literary_with_previous`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeLiteraryDelta {
    pub target_node_id: NodeId,
    /// Index in `target.blocks` where the merged chapter's original blocks now start.
    pub block_shift: usize,
    /// Original `NodeKind` of the merged node so a later split can restore it.
    pub merged_kind: NodeKind,
    /// Index in `target.blocks` of the inserted split-boundary heading, if any.
    pub heading_block_index: Option<usize>,
}

/// Why a top-level heading block cannot start a new chapter via [`split_literary_at_heading`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SplitChapterUnavailableReason {
    TitleTooLong,
    LeadingUntitledHeading,
    EmptyTrailingHeading,
}

/// Outcome of [`split_literary_at_heading`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitLiteraryDelta {
    pub created_node_id: NodeId,
    pub title: String,
    /// Number of leading footnote blocks prepended ahead of the split tail blocks (usually `0`).
    pub footnote_prefix_blocks: usize,
}

/// Returns the immediately preceding leaf sibling of `node_id` within its sibling slice, if both
/// `node_id` and that preceding sibling are leaves.
pub fn preceding_leaf_sibling_id(work: &Work, node_id: NodeId) -> Option<NodeId> {
    fn walk(siblings: &[LiteraryNode], target: NodeId) -> Option<NodeId> {
        if let Some(pos) = siblings.iter().position(|n| n.id == target) {
            return (pos > 0
                && siblings[pos].children.is_empty()
                && siblings[pos - 1].children.is_empty())
            .then(|| siblings[pos - 1].id);
        }
        siblings.iter().find_map(|n| walk(&n.children, target))
    }
    walk(&work.tree, node_id)
}

/// Merges leaf chapter `node_id` onto the end of its immediately preceding leaf sibling (`DA-09`).
///
/// If the merged node carried a non-empty title, it is preserved as a level-2 `Block::Heading`
/// ahead of its blocks so heading text and blocks are preserved (Undo is the lossless inverse).
/// When an untitled chapter with blocks merges onto a preceding chapter that already has blocks,
/// an empty level-2 `Block::Heading` marker is emitted so the merged boundary stays splittable
/// without printing any visible heading ink.
pub fn merge_literary_with_previous(
    work: &mut Work,
    node_id: NodeId,
) -> Result<MergeLiteraryDelta, String> {
    fn try_merge(
        siblings: &mut Vec<LiteraryNode>,
        target: NodeId,
    ) -> Result<Option<MergeLiteraryDelta>, String> {
        if let Some(pos) = siblings.iter().position(|n| n.id == target) {
            if !siblings[pos].children.is_empty() {
                return Err(format!(
                    "cannot merge container node {} with previous chapter",
                    target.0
                ));
            }
            if pos == 0 {
                return Err(format!(
                    "cannot merge node {}: it has no preceding sibling in this section",
                    target.0
                ));
            }
            if !siblings[pos - 1].children.is_empty() {
                return Err(format!(
                    "cannot merge node {}: preceding sibling {} is a container",
                    target.0,
                    siblings[pos - 1].id.0
                ));
            }
            let merged = siblings.remove(pos);
            let merged_kind = merged.kind;
            let prev = &mut siblings[pos - 1];
            let heading_block_index = if !merged.title.trim().is_empty() {
                let idx = prev.blocks.len();
                prev.blocks.push(Block::heading(
                    2,
                    vec![crate::model::Inline::Text(merged.title)],
                ));
                Some(idx)
            } else if !prev.blocks.is_empty() && !merged.blocks.is_empty() {
                let idx = prev.blocks.len();
                prev.blocks.push(Block::heading(2, Vec::new()));
                Some(idx)
            } else {
                None
            };
            let block_shift = prev.blocks.len();
            prev.blocks.extend(merged.blocks);
            return Ok(Some(MergeLiteraryDelta {
                target_node_id: prev.id,
                block_shift,
                merged_kind,
                heading_block_index,
            }));
        }
        for node in siblings.iter_mut() {
            if let Some(delta) = try_merge(&mut node.children, target)? {
                return Ok(Some(delta));
            }
        }
        Ok(None)
    }

    let live_max = work.node_map().keys().map(|id| id.0).max().unwrap_or(0);
    let delta = try_merge(&mut work.tree, node_id)?
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    work.next_node_id = Some(
        work.next_node_id
            .unwrap_or(0)
            .max(live_max.saturating_add(1))
            .max(node_id.0.saturating_add(1)),
    );
    Ok(delta)
}

enum SplitValidationError {
    Container {
        node_id: NodeId,
    },
    OutOfRange {
        node_id: NodeId,
        block_index: usize,
        len: usize,
    },
    NotAHeading {
        node_id: NodeId,
        block_index: usize,
    },
    TitleTooLong {
        node_id: NodeId,
        block_index: usize,
        title_chars: usize,
    },
    LeadingUntitledHeading {
        node_id: NodeId,
    },
    EmptyTrailingHeading {
        node_id: NodeId,
        block_index: usize,
    },
}

impl SplitValidationError {
    fn unavailable_reason(&self) -> Option<SplitChapterUnavailableReason> {
        match self {
            Self::TitleTooLong { .. } => Some(SplitChapterUnavailableReason::TitleTooLong),
            Self::LeadingUntitledHeading { .. } => {
                Some(SplitChapterUnavailableReason::LeadingUntitledHeading)
            }
            Self::EmptyTrailingHeading { .. } => {
                Some(SplitChapterUnavailableReason::EmptyTrailingHeading)
            }
            Self::Container { .. } | Self::OutOfRange { .. } | Self::NotAHeading { .. } => None,
        }
    }

    fn into_message(self) -> String {
        match self {
            Self::Container { node_id } => {
                format!("cannot split container node {} at heading", node_id.0)
            }
            Self::OutOfRange {
                node_id,
                block_index,
                len,
            } => format!(
                "block_index {block_index} out of range for node {} (len {len})",
                node_id.0
            ),
            Self::NotAHeading {
                node_id,
                block_index,
            } => format!(
                "block {block_index} in node {} is not a heading; chapters can only be split at an existing heading block",
                node_id.0
            ),
            Self::TitleTooLong {
                node_id,
                block_index,
                title_chars,
            } => format!(
                "heading at block {block_index} in node {} exceeds maximum chapter title length ({title_chars} > {})",
                node_id.0,
                crate::policy::MAX_TITLE_CHARS
            ),
            Self::LeadingUntitledHeading { node_id } => format!(
                "cannot split untitled node {} at block 0: no preceding content would remain",
                node_id.0
            ),
            Self::EmptyTrailingHeading {
                node_id,
                block_index,
            } => format!(
                "cannot split node {} at empty trailing heading block {block_index}",
                node_id.0
            ),
        }
    }
}

/// Validates whether `node` can split into a new sibling chapter at `block_index`, returning the
/// extracted chapter title and any heading footnotes on success.
fn validate_split_at_heading(
    node: &LiteraryNode,
    block_index: usize,
) -> Result<(String, Vec<crate::model::Inline>), SplitValidationError> {
    if !node.children.is_empty() {
        return Err(SplitValidationError::Container { node_id: node.id });
    }
    let block = node
        .blocks
        .get(block_index)
        .ok_or(SplitValidationError::OutOfRange {
            node_id: node.id,
            block_index,
            len: node.blocks.len(),
        })?;
    let Block::Heading { content, .. } = block else {
        return Err(SplitValidationError::NotAHeading {
            node_id: node.id,
            block_index,
        });
    };
    let (title, footnotes) = crate::importer::outline::split_heading_title_and_footnotes(content);
    let title_chars = title.chars().count();
    if title_chars > crate::policy::MAX_TITLE_CHARS {
        return Err(SplitValidationError::TitleTooLong {
            node_id: node.id,
            block_index,
            title_chars,
        });
    }
    if block_index == 0 && node.title.trim().is_empty() {
        return Err(SplitValidationError::LeadingUntitledHeading { node_id: node.id });
    }
    let has_tail_blocks = block_index + 1 < node.blocks.len() || !footnotes.is_empty();
    if title.is_empty() && !has_tail_blocks {
        return Err(SplitValidationError::EmptyTrailingHeading {
            node_id: node.id,
            block_index,
        });
    }
    Ok((title, footnotes))
}

/// Returns `(can_split, unavailable_reason)` for `(node, block_index)` from the single source of
/// truth used by [`split_literary_at_heading`]. Non-heading blocks return `(false, None)`.
pub(crate) fn split_node_at_heading_availability(
    node: &LiteraryNode,
    block_index: usize,
) -> (bool, Option<SplitChapterUnavailableReason>) {
    match validate_split_at_heading(node, block_index) {
        Ok(_) => (true, None),
        Err(err) => (false, err.unavailable_reason()),
    }
}

fn default_split_kind(parent_kind: NodeKind) -> NodeKind {
    match parent_kind {
        NodeKind::FrontMatter | NodeKind::Chapter | NodeKind::BackMatter => parent_kind,
        NodeKind::Part | NodeKind::Volume | NodeKind::Book => NodeKind::Chapter,
    }
}

/// Splits leaf chapter `node_id` at an existing `Block::Heading` (`block_index`) into two sibling
/// chapters (`DA-09`), using the heading's plain text as the new chapter's title and refusing
/// non-heading blocks cleanly.
pub fn split_literary_at_heading(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
) -> Result<SplitLiteraryDelta, String> {
    split_literary_at_heading_with_kind(work, node_id, block_index, None)
}

/// Splits leaf node `node_id` at `block_index`, assigning `kind_override` when supplied (for
/// example restoring a merged node's original `NodeKind`), or inheriting the split node's leaf
/// `NodeKind` otherwise.
pub(crate) fn split_literary_at_heading_with_kind(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    kind_override: Option<NodeKind>,
) -> Result<SplitLiteraryDelta, String> {
    let new_id = {
        let node_map = work.node_map();
        if !node_map.contains_key(&node_id) {
            return Err(format!("node {} not found", node_id.0));
        }
        let live_max = node_map.keys().map(|id| id.0).max().unwrap_or(0);
        let candidate = work
            .next_node_id
            .unwrap_or(0)
            .max(live_max.saturating_add(1));
        if candidate == u32::MAX || node_map.contains_key(&NodeId(candidate)) {
            return Err("node ID space exhausted".into());
        }
        NodeId(candidate)
    };

    fn try_split(
        siblings: &mut Vec<LiteraryNode>,
        target: NodeId,
        block_index: usize,
        new_id: NodeId,
        kind_override: Option<NodeKind>,
    ) -> Result<Option<SplitLiteraryDelta>, String> {
        if let Some(pos) = siblings.iter().position(|n| n.id == target) {
            let (title, footnotes) = validate_split_at_heading(&siblings[pos], block_index)
                .map_err(SplitValidationError::into_message)?;
            let new_kind = kind_override.unwrap_or_else(|| default_split_kind(siblings[pos].kind));
            let mut tail = siblings[pos].blocks.split_off(block_index);
            tail.remove(0);
            let footnote_prefix_blocks = if footnotes.is_empty() {
                0
            } else {
                tail.insert(
                    0,
                    Block::Paragraph {
                        content: footnotes,
                        align: None,
                    },
                );
                1
            };
            siblings.insert(
                pos + 1,
                LiteraryNode {
                    id: new_id,
                    kind: new_kind,
                    title: title.clone(),
                    blocks: tail,
                    children: Vec::new(),
                },
            );
            return Ok(Some(SplitLiteraryDelta {
                created_node_id: new_id,
                title,
                footnote_prefix_blocks,
            }));
        }
        for node in siblings.iter_mut() {
            if let Some(delta) = try_split(
                &mut node.children,
                target,
                block_index,
                new_id,
                kind_override,
            )? {
                return Ok(Some(delta));
            }
        }
        Ok(None)
    }

    let delta = try_split(&mut work.tree, node_id, block_index, new_id, kind_override)?
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    work.next_node_id = Some(new_id.0.saturating_add(1));
    Ok(delta)
}

/// A true split can pass settings to both halves. Prefer the most shared chapters,
/// then the closest name, then the nearer position. With no shared chapters, try
/// the same position.
fn overlapping_volume_index(
    prev_volumes: &[PhysicalBook],
    shared: &BTreeMap<usize, usize>,
    new_idx: usize,
    spec: &PhysicalSplitSpec,
) -> Option<usize> {
    shared
        .iter()
        .max_by_key(|&(&i, &count)| {
            let prev = &prev_volumes[i];
            let title_eq = prev.title == spec.title;
            let subtitle_eq = title_eq && prev.subtitle == spec.subtitle;
            (
                count,
                title_eq,
                subtitle_eq,
                std::cmp::Reverse(i.abs_diff(new_idx)),
            )
        })
        .map(|(&i, _)| i)
        .or_else(|| (new_idx < prev_volumes.len()).then_some(new_idx))
}

/// A boundary move can give a short book more chapters from its neighbour than
/// it kept. Match the surviving books in order so each keeps its own inserts.
fn inherited_volume_indices(
    prev_volumes: &[PhysicalBook],
    specs: &[PhysicalSplitSpec],
    previous_leaves: &[Vec<NodeId>],
) -> Vec<Option<usize>> {
    let mut owner = HashMap::new();
    for (i, leaves) in previous_leaves.iter().enumerate() {
        owner.extend(leaves.iter().map(|&id| (id, i)));
    }

    let mut shared = vec![BTreeMap::new(); specs.len()];
    let mut last_draft = vec![0; prev_volumes.len()];
    for (i, spec) in specs.iter().enumerate() {
        for id in &spec.node_ids {
            if let Some(&prior) = owner.get(id) {
                *shared[i].entry(prior).or_insert(0) += 1;
                last_draft[prior] = i;
            }
        }
    }

    let mut donors: Vec<_> = shared
        .iter()
        .enumerate()
        .map(|(i, counts)| overlapping_volume_index(prev_volumes, counts, i, &specs[i]))
        .collect();

    // Edits are independent wherever no previous book crosses a new boundary.
    // A split elsewhere must not change which books survive a boundary move.
    let mut prior_books = BTreeSet::new();
    let mut named = HashMap::new();
    let mut start = 0;
    let mut end = 0;
    for (i, counts) in shared.iter().enumerate() {
        for &prior in counts.keys() {
            prior_books.insert(prior);
            end = end.max(last_draft[prior]);
            let book = &prev_volumes[prior];
            if book.title == specs[i].title && book.subtitle == specs[i].subtitle {
                named
                    .entry((&book.title, &book.subtitle))
                    .and_modify(|pair| *pair = None)
                    .or_insert(Some((i, prior)));
            }
        }
        if i < end {
            continue;
        }

        let run = start..i + 1;
        if prior_books.len() == run.len()
            && run
                .clone()
                .zip(&prior_books)
                .all(|(idx, prior)| shared[idx].contains_key(prior))
        {
            for (idx, &prior) in run.zip(&prior_books) {
                donors[idx] = Some(prior);
            }
        } else if named.values().flatten().count() >= 2 {
            // A split and a move can leave distinct named books. A single
            // matching label could simply be the name chosen for a merger.
            for &(idx, prior) in named.values().flatten() {
                donors[idx] = Some(prior);
            }
        }
        start = i + 1;
        prior_books.clear();
        named.clear();
    }
    donors
}

struct BuiltDraftVolumes {
    volumes: Vec<PhysicalBook>,
    seen_across_books: HashSet<NodeId>,
    partition_warnings: Vec<StructuredWarning>,
}

// IDs are local to a book. A split can copy one ID into several books whose
// inserts are then edited independently. Count what prints, not the stored IDs.
#[derive(PartialEq, Eq, Hash)]
enum PrintedInsert<'a> {
    BlankLeaf,
    Artwork(&'a AssetId),
    HalfTitle(Option<&'a str>),
    Dedication(Option<&'a str>, Option<&'a str>),
    Epigraph(Option<&'a str>, Option<&'a str>),
    Credits(Option<&'a str>, Option<&'a str>),
}

impl<'a> From<&'a AddedPage> for PrintedInsert<'a> {
    fn from(page: &'a AddedPage) -> Self {
        let heading = page.heading.as_deref();
        let text = page.text.as_deref();
        match (page.kind, &page.asset_id) {
            (AddedPageKind::BlankLeaf, _) => Self::BlankLeaf,
            (_, Some(asset)) => Self::Artwork(asset),
            (AddedPageKind::HalfTitle, _) => Self::HalfTitle(heading.or(text)),
            (AddedPageKind::Dedication, _) => Self::Dedication(heading, text),
            (AddedPageKind::Epigraph, _) => {
                Self::Epigraph(text.or(heading), page.source.as_deref())
            }
            (AddedPageKind::Credits, _) => Self::Credits(heading, text),
        }
    }
}

fn split_added_pages_warning(
    work: &Work,
    node_map: &HashMap<NodeId, &LiteraryNode>,
    before: &[PhysicalBook],
    after: &[PhysicalBook],
) -> Option<StructuredWarning> {
    let mut pages = before
        .iter()
        .flat_map(|book| &book.layout.added_pages)
        .filter(|p| p.enabled)
        .peekable();
    pages.peek()?;
    let ancestors = pages
        .any(|p| matches!(p.position, AddedPagePosition::AfterDivider { .. }))
        .then(|| work.ancestor_containers_map());
    let mut copies = HashMap::<PrintedInsert, [usize; 2]>::new();
    for (side, books) in [before, after].into_iter().enumerate() {
        let mut seen = HashSet::new();
        for book in books {
            // Only the first book containing a divider prints its inserts.
            let mut printing = ancestors
                .as_ref()
                .map(|trails| volume_dividers(book, node_map, trails))
                .unwrap_or_default();
            printing.retain(|id| seen.insert(*id));
            for page in &book.layout.added_pages {
                if !page.enabled
                    || matches!(page.position, AddedPagePosition::AfterDivider { node_id } if !printing.contains(&node_id))
                {
                    continue;
                }
                copies.entry(page.into()).or_default()[side] += 1;
            }
        }
    }
    let (mut removed, mut added) = (0, 0);
    for [old, new] in copies.into_values() {
        removed += old.saturating_sub(new);
        added += new.saturating_sub(old);
    }
    (removed > 0 || added > 0).then(|| StructuredWarning::split_added_pages_changed(removed, added))
}

/// Validates and constructs draft physical volumes from explicit split specs.
/// Shared by both `set_physical_splits_with_pattern` and `preview_explicit_splits_from_table`
/// so dry-run preview and apply cannot drift on validation, subtitle interpolation, or inheritance.
fn build_draft_volumes(
    work: &Work,
    prev_volumes: &[PhysicalBook],
    mut specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<&str>,
    node_map: &HashMap<NodeId, &LiteraryNode>,
    reading_pos: &HashMap<NodeId, usize>,
) -> Result<BuiltDraftVolumes, SpecError> {
    if specs.is_empty() {
        return Err(SpecError::Structure(
            "at least one physical volume split is required".into(),
        ));
    }

    let fallback_layout = prev_volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let fallback_imposition = prev_volumes
        .first()
        .map(|v| v.imposition.clone())
        .unwrap_or_default();
    let fallback_caliper = prev_volumes
        .first()
        .map(|v| v.paper_caliper_mm)
        .unwrap_or(DEFAULT_PAPER_CALIPER_MM);

    let total_books = specs.len();
    let mut pattern = subtitle_pattern
        .map(|text| {
            let printed = specs
                .iter()
                .filter_map(|spec| Work::expand_node_ids_with_map(&spec.node_ids, node_map).ok())
                .flatten()
                .collect();
            subtitles::Pattern::new(work, text, total_books, work.chapter_numbers(&printed))
        })
        .transpose()?;
    let mut generated = Vec::with_capacity(total_books);
    let mut seen_across_books: HashSet<NodeId> = HashSet::new();
    let mut prev_book_last_pos: Option<usize> = None;

    for (idx, spec) in specs.iter_mut().enumerate() {
        if spec.title.trim().is_empty() {
            if subtitle_pattern.is_none() || work.metadata.title.trim().is_empty() {
                return Err(SpecError::MissingBookTitle(idx as u32 + 1));
            }
            spec.title.clone_from(&work.metadata.title);
        }
        validate_text_field(&spec.title, "split.title", MAX_TITLE_CHARS)?;
        if let Some(ref auth) = spec.author_line {
            validate_text_field(auth, "split.author_line", MAX_PAGE_TITLE_CHARS)?;
        }
        if spec.node_ids.is_empty() {
            return Err(SpecError::Structure(format!(
                "physical book {} has empty node_ids",
                idx + 1
            )));
        }
        let expanded_ids = Work::expand_node_ids_with_map(&spec.node_ids, node_map)?;
        if expanded_ids.is_empty() {
            return Err(SpecError::Structure(format!(
                "physical book {} resolved to zero content nodes",
                idx + 1
            )));
        }
        let mut seen_in_book: HashSet<NodeId> = HashSet::with_capacity(expanded_ids.len());
        let mut prev_pos: Option<(NodeId, usize)> = None;
        for &nid in &expanded_ids {
            if !seen_in_book.insert(nid) {
                return Err(SpecError::Structure(format!(
                    "physical book {} contains duplicate node_id {}",
                    idx + 1,
                    nid.0
                )));
            }
            if !seen_across_books.insert(nid) {
                return Err(SpecError::Structure(format!(
                    "node_id {} appears in more than one physical book (overlapping splits)",
                    nid.0
                )));
            }
            if let Some(&pos) = reading_pos.get(&nid) {
                if let Some((prev_id, pp)) = prev_pos
                    && pos < pp
                {
                    return Err(SpecError::Structure(format!(
                        "physical book {} node_ids must be in reading order (node {} precedes node {})",
                        idx + 1,
                        nid.0,
                        prev_id.0
                    )));
                }
                if prev_pos.is_none()
                    && let Some(prev_max) = prev_book_last_pos
                    && pos < prev_max
                {
                    return Err(SpecError::Structure(format!(
                        "physical book {} must follow physical book {} in reading order",
                        idx + 1,
                        idx
                    )));
                }
                prev_pos = Some((nid, pos));
            }
        }
        if let Some((_, last_p)) = prev_pos {
            prev_book_last_pos = Some(last_p);
        }

        spec.node_ids = expanded_ids;
        generated.push(spec.subtitle.is_none());
        if let Some(ref sub) = spec.subtitle {
            validate_text_field(sub, "split.subtitle", MAX_PAGE_SUBTITLE_CHARS)?;
        } else if let Some(pattern) = &mut pattern {
            // A previous book with this name may donate its settings below.
            let layout = prev_volumes
                .get(idx)
                .map_or(&fallback_layout, |v| &v.layout);
            spec.subtitle = pattern.render(idx, &spec.node_ids, layout)?;
        }
    }

    let previous_leaves: Vec<_> = prev_volumes
        .iter()
        .map(|book| {
            Work::expand_node_ids_with_map(&book.node_ids, node_map)
                .unwrap_or_else(|_| book.node_ids.clone())
        })
        .collect();
    let donors = inherited_volume_indices(prev_volumes, &specs, &previous_leaves);
    let mut retained = vec![false; prev_volumes.len()];
    let mut volumes = Vec::with_capacity(total_books);
    for (idx, (spec, donor)) in specs.into_iter().zip(donors).enumerate() {
        let prev = donor.map(|i| &prev_volumes[i]);
        let toc = prev
            .map(|v| v.toc.clone())
            .unwrap_or_default()
            .with_patch(spec.include_toc, spec.toc)?;
        let layout = prev
            .map(|v| v.layout.clone())
            .unwrap_or_else(|| fallback_layout.clone());
        let subtitle = match &mut pattern {
            Some(pattern) if generated[idx] => pattern.render(idx, &spec.node_ids, &layout)?,
            _ => spec.subtitle,
        };
        let mut imposition = prev
            .map(|v| v.imposition.clone())
            .unwrap_or_else(|| fallback_imposition.clone());
        if let Some(i) = donor
            && previous_leaves[i] == spec.node_ids
        {
            retained[i] = true;
        } else {
            imposition.clear_book_selection();
        }

        volumes.push(PhysicalBook {
            id: (idx + 1) as u32,
            title: spec.title,
            subtitle,
            subtitle_pattern: subtitle_pattern
                .filter(|_| generated[idx])
                .map(str::to_owned),
            author_line: spec
                .author_line
                .or_else(|| prev.and_then(|v| v.author_line.clone()))
                .or_else(|| work.metadata.authors.first().cloned()),
            node_ids: spec.node_ids,
            toc,
            layout,
            imposition,
            paper_caliper_mm: prev.map(|v| v.paper_caliper_mm).unwrap_or(fallback_caliper),
        });
    }

    // Name each affected source book once, even when it was split into
    // many pieces or merged into a book with a different settings donor.
    let mut partition_warnings = Vec::new();
    partition_warnings.extend(split_added_pages_warning(
        work,
        node_map,
        prev_volumes,
        &volumes,
    ));
    for (book, kept) in prev_volumes.iter().zip(retained) {
        if !kept {
            partition_warnings.extend(StructuredWarning::book_print_selection_reset(book));
        }
    }
    Ok(BuiltDraftVolumes {
        partition_warnings,
        volumes,
        seen_across_books,
    })
}

/// Partition-wide warnings belong on the first estimate in both preview and apply.
fn append_partition_warnings(
    estimates: &mut [VolumeEstimate],
    changes: Vec<StructuredWarning>,
    omitted: &[u32],
) {
    let Some(first) = estimates.first_mut() else {
        return;
    };
    let unassigned = (!omitted.is_empty())
        .then(|| StructuredWarning::unassigned_chapters(omitted.len(), omitted));
    for sw in unassigned.into_iter().chain(changes) {
        first.warnings.push(sw.message.clone());
        first.structured_warnings.push(sw);
    }
}

/// Appends span-skip warnings to each volume estimate when non-boilerplate nodes were skipped
/// within a volume's `[first, last]` reading-order span, keeping `warnings` and
/// `structured_warnings` in parity across both dry-run preview and apply.
fn append_skipped_span_warnings(
    volumes: &[PhysicalBook],
    estimates: &mut [VolumeEstimate],
    reading_pos: &HashMap<NodeId, usize>,
    reading_order_flags: &[(NodeId, bool)],
    excluded: &BTreeSet<NodeId>,
) {
    for (v_idx, vol) in volumes.iter().enumerate() {
        let positions: Vec<usize> = vol
            .node_ids
            .iter()
            .filter_map(|id| reading_pos.get(id).copied())
            .collect();
        if let (Some(&min_p), Some(&max_p)) = (positions.first(), positions.last())
            && max_p > min_p + 1
        {
            let in_vol: HashSet<NodeId> = vol.node_ids.iter().copied().collect();
            let skipped: Vec<u32> = reading_order_flags[min_p + 1..max_p]
                .iter()
                .filter(|(id, is_bp)| !in_vol.contains(id) && !*is_bp && !excluded.contains(id))
                .map(|(id, _)| id.0)
                .collect();
            if !skipped.is_empty()
                && let Some(est) = estimates.get_mut(v_idx)
            {
                let sample: Vec<String> = skipped.iter().take(5).map(u32::to_string).collect();
                let sw = crate::diagnostics::StructuredWarning::general(format!(
                    "volume {} skips {} non-boilerplate node(s) within its span (node_id: {})",
                    vol.id,
                    skipped.len(),
                    sample.join(", ")
                ));
                est.warnings.push(sw.message.clone());
                est.structured_warnings.push(sw);
            }
        }
    }
}

/// Replaces the project's physical book partition while:
/// - expanding any container (`Volume`/`Part`/`Book`) IDs into their constituent content nodes,
/// - rejecting empty titles, duplicate/overlapping node IDs, and out-of-reading-order splits,
/// - warning when non-boilerplate chapters are omitted from all physical books,
/// - keeping each book's settings and inserts when moving boundaries between surviving books,
///   falling back to shared chapters for additions and deletions (see `inherited_volume_indices`).
pub fn set_physical_splits(
    project: &mut Project,
    specs: Vec<PhysicalSplitSpec>,
) -> Result<Vec<VolumeEstimate>, String> {
    set_physical_splits_with_pattern(project, specs, None)
}

/// Explicit split variant that also accepts an optional `subtitle_pattern`:
/// any split whose `subtitle` is `None` receives the rendered `{n}`/`{total}`/`{volume}` pattern
/// when `subtitle_pattern` is provided, and omitted `author_line` inherits from the matched
/// previous volume before falling back to work metadata.
pub fn set_physical_splits_with_pattern(
    project: &mut Project,
    specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<&str>,
) -> Result<Vec<VolumeEstimate>, String> {
    set_physical_splits_with_pattern_and_exclusions(
        project,
        specs,
        subtitle_pattern,
        &BTreeSet::new(),
    )
    .map_err(String::from)
}

pub(crate) fn set_physical_splits_with_pattern_and_exclusions(
    project: &mut Project,
    specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<&str>,
    excluded: &BTreeSet<NodeId>,
) -> Result<Vec<VolumeEstimate>, SpecError> {
    let Some(work) = project.work() else {
        return Err(SpecError::Structure(
            "physical volume splits are only available for literary projects".into(),
        ));
    };

    let node_map = work.node_map();
    let reading_order = work.reading_order_nodes();
    let reading_pos: HashMap<NodeId, usize> = reading_order
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();
    let reading_flags: Vec<(NodeId, bool)> = reading_order
        .iter()
        .map(|n| (n.id, crate::model::is_auto_excluded_boilerplate(n)))
        .collect();

    let built = build_draft_volumes(
        work,
        &project.volumes,
        specs,
        subtitle_pattern,
        &node_map,
        &reading_pos,
    )?;

    project.volumes = built.volumes;
    let mut estimates = summarize_volumes(project);

    // Surface an explicit warning when non-boilerplate nodes were skipped inside a volume's span
    // or left out of every physical book, so gaps like `[17, 19]` never drop chapters silently.
    append_skipped_span_warnings(
        &project.volumes,
        &mut estimates,
        &reading_pos,
        &reading_flags,
        excluded,
    );

    let omitted_chapters = unassigned_non_boilerplate_nodes_excluding(project, excluded);
    append_partition_warnings(&mut estimates, built.partition_warnings, &omitted_chapters);

    Ok(estimates)
}

/// Returns IDs of non-boilerplate default-book nodes that are not assigned to any physical volume.
pub fn unassigned_non_boilerplate_nodes(project: &Project) -> Vec<u32> {
    unassigned_non_boilerplate_nodes_excluding(project, &BTreeSet::new())
}

/// Returns IDs of non-boilerplate default-book nodes that are neither assigned to any physical
/// volume nor deliberately excluded by the user.
pub fn unassigned_non_boilerplate_nodes_excluding(
    project: &Project,
    excluded: &BTreeSet<NodeId>,
) -> Vec<u32> {
    let Some(work) = project.work() else {
        return Vec::new();
    };
    let node_map = work.node_map();
    let mut assigned: HashSet<NodeId> = HashSet::new();
    for vol in &project.volumes {
        if let Ok(expanded) = Work::expand_node_ids_with_map(&vol.node_ids, &node_map) {
            assigned.extend(expanded);
        } else {
            assigned.extend(vol.node_ids.iter().copied());
        }
    }
    work.default_book_node_ids()
        .into_iter()
        .filter(|id| !assigned.contains(id) && !excluded.contains(id))
        .map(|id| id.0)
        .collect()
}

/// Counts Latin-equivalent character units in `text`, weighting wide CJK / fullwidth
/// ideographs at ~2.2x average proportional serif width (~1.0em vs 0.44em) so CJK books
/// do not systematically underestimate page counts.
pub(crate) fn visual_char_units(text: &str) -> f64 {
    if text.is_ascii() {
        return text.len() as f64;
    }
    let mut units = 0.0f64;
    for ch in text.chars() {
        units += if is_wide_cjk_char(ch) { 2.2 } else { 1.0 };
    }
    units
}

/// Streaming zero-allocation equivalent of `visual_char_units(&inlines_plain_text)` matching
/// `Inline::plain_text` character-for-character (`Inline::Footnote` adds `" ["` + children + `"]"`,
/// `Inline::LineBreak` emits `' '` = 1.0 unit, and `Inline::Ruby` emits `base`).
fn inlines_visual_char_units(inlines: &[Inline]) -> f64 {
    let mut units = 0.0f64;
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => {
                units += visual_char_units(t);
            }
            Inline::Ruby { base, .. } => {
                units += visual_char_units(base);
            }
            Inline::Emphasis(ch) | Inline::Strong(ch) => {
                units += inlines_visual_char_units(ch);
            }
            Inline::Footnote(ch) => {
                units += 3.0 + inlines_visual_char_units(ch);
            }
            Inline::LineBreak => {
                units += 1.0;
            }
        }
    }
    units
}

fn block_plain_visual_char_units(block: &Block) -> f64 {
    match block {
        Block::Paragraph { content, .. }
        | Block::Heading { content, .. }
        | Block::Preformatted { content, .. } => inlines_visual_char_units(content),
        Block::SceneBreak => 5.0,
        Block::BlockQuote(children) => {
            let mut units = 0.0f64;
            for (idx, child) in children.iter().enumerate() {
                if idx > 0 {
                    units += 1.0;
                }
                units += block_plain_visual_char_units(child);
            }
            units
        }
        Block::List { .. } | Block::Table { .. } | Block::Image { .. } => {
            visual_char_units(&block.plain_text())
        }
    }
}

fn is_wide_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0x20000..=0x2FA1F
    )
}

/// Streaming zero-allocation line estimator for an inline sequence that splits wrapped lines
/// at every explicit `Inline::LineBreak` (`<br>`) so line-broken prose and verse do not
/// underestimate page counts.
fn inlines_wrapped_lines(
    inlines: &[Inline],
    chars_per_line: f64,
    first_line_indent_units: f64,
) -> f64 {
    fn walk(
        inlines: &[Inline],
        cpl: f64,
        total_lines: &mut f64,
        cur_units: &mut f64,
        saw_break: &mut bool,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => {
                    *cur_units += visual_char_units(t);
                }
                Inline::Ruby { base, .. } => {
                    *cur_units += visual_char_units(base);
                }
                Inline::Emphasis(ch) | Inline::Strong(ch) => {
                    walk(ch, cpl, total_lines, cur_units, saw_break);
                }
                Inline::Footnote(ch) => {
                    // Footnotes set at the bottom of the page rather than breaking the host line,
                    // while their own text (and any internal `<br>`) still takes page height.
                    let mut fn_lines = 0.0f64;
                    let mut fn_units = 3.0f64;
                    let mut fn_saw_break = false;
                    walk(ch, cpl, &mut fn_lines, &mut fn_units, &mut fn_saw_break);
                    if fn_saw_break {
                        *total_lines += fn_lines + (fn_units / cpl).ceil().max(1.0);
                    } else {
                        *cur_units += fn_units;
                    }
                }
                Inline::LineBreak => {
                    *total_lines += (*cur_units / cpl).ceil().max(1.0);
                    *cur_units = 0.0;
                    *saw_break = true;
                }
            }
        }
    }

    let mut total_lines = 0.0f64;
    let mut cur_units = first_line_indent_units;
    let mut saw_break = false;
    walk(
        inlines,
        chars_per_line,
        &mut total_lines,
        &mut cur_units,
        &mut saw_break,
    );
    if saw_break {
        if cur_units > 0.0 {
            total_lines += (cur_units / chars_per_line).ceil().max(1.0);
        }
        total_lines.max(1.0)
    } else {
        (cur_units / chars_per_line).ceil().max(1.0)
    }
}

/// Body text-block geometry that every pre-compile page estimate shares.
struct BodyMetrics {
    body_h_pt: f64,
    chars_per_line: f64,
    line_step_pt: f64,
    lines_per_page: f64,
}

impl BodyMetrics {
    fn new(layout: &LayoutSpec) -> Self {
        let body_w_pt = ((layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm)
            * MM_TO_PT)
            .max(12.0);
        let body_h_pt = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
            * MM_TO_PT)
            .max(12.0);
        // Proportional serif average advance is ~0.44 * font_size_pt (no artificial floor that
        // would hide extreme valid trim/font combinations such as 70×70 mm at 72 pt).
        let chars_per_line = (body_w_pt / (layout.font_size_pt * 0.44)).max(1.0);
        let line_step_pt = layout.leading_pt.max(layout.font_size_pt).max(4.0);
        Self {
            body_h_pt,
            chars_per_line,
            line_step_pt,
            lines_per_page: (body_h_pt / line_step_pt).max(1.0),
        }
    }

    fn blockquote_child_lines(&self, block: &Block, cpl: f64) -> f64 {
        match block {
            Block::Paragraph {
                content: inlines, ..
            }
            | Block::Heading {
                content: inlines, ..
            } => inlines_wrapped_lines(inlines, cpl, 0.0),
            Block::Preformatted { content, .. } => self.preformatted_lines(content),
            Block::BlockQuote(nested) => {
                let inner_cpl = (cpl * 0.85).max(1.0);
                nested
                    .iter()
                    .map(|b| self.blockquote_child_lines(b, inner_cpl))
                    .sum()
            }
            Block::List { items, .. } => {
                let l_cpl = (cpl * 0.90).max(1.0);
                items
                    .iter()
                    .map(|item| inlines_wrapped_lines(item, l_cpl, 0.0))
                    .sum()
            }
            _ => (block_plain_visual_char_units(block) / cpl).ceil().max(1.0),
        }
    }

    fn block_lines(&self, block: &Block) -> f64 {
        match block {
            Block::Paragraph {
                content: inlines, ..
            } => inlines_wrapped_lines(inlines, self.chars_per_line, 3.0),
            Block::Heading { .. } => 3.0,
            Block::SceneBreak => 2.0,
            Block::BlockQuote(inner) => {
                let q_cpl = (self.chars_per_line * 0.85).max(1.0);
                inner
                    .iter()
                    .map(|b| self.blockquote_child_lines(b, q_cpl))
                    .sum()
            }
            Block::Preformatted { content, .. } => self.preformatted_lines(content),
            Block::List { items, .. } => {
                let l_cpl = (self.chars_per_line * 0.90).max(1.0);
                items
                    .iter()
                    .map(|item| inlines_wrapped_lines(item, l_cpl, 0.0))
                    .sum()
            }
            Block::Table { headers, rows } => {
                let row_count = rows.len() + usize::from(!headers.is_empty());
                let max_cols = rows
                    .iter()
                    .map(Vec::len)
                    .max()
                    .unwrap_or(0)
                    .max(headers.len())
                    .max(1);
                // Narrow columns in wide tables wrap each cell across more lines and incur
                // disproportionate Typst table layout cost.
                let col_factor = if max_cols > 6 {
                    1.0 + (max_cols - 6) as f64 * 0.25
                } else {
                    1.0
                };
                (row_count as f64 * 1.4 * col_factor).max(2.0)
            }
            Block::Image { .. } => self.lines_per_page * 0.45,
        }
    }

    /// At least one line per source line (blank lines included), plus about one line for the
    /// separation above and below. The 0.85 factor covers a smaller but wider code face.
    fn preformatted_lines(&self, content: &[Inline]) -> f64 {
        let cpl = (self.chars_per_line * 0.85).max(1.0);
        let body: f64 = plain_lines(content)
            .iter()
            .map(|line| (visual_char_units(line) / cpl).ceil().max(1.0))
            .sum();
        body + 1.0
    }

    /// Computes `(raw_pages_with_sink, raw_pages_no_sink)` in a single pass over `node.blocks`.
    fn node_raw_pages_pair(&self, node: &LiteraryNode, layout: &LayoutSpec) -> (f64, f64) {
        let body_lines: f64 = node.blocks.iter().map(|b| self.block_lines(b)).sum();
        let top_space_mm = layout.chapter_top_space_mm.max(0.0);
        // The 16 mm covers the chapter heading block itself.
        let sink_with = ((top_space_mm + 16.0) * MM_TO_PT) / self.line_step_pt;
        let sink_no = (16.0 * MM_TO_PT) / self.line_step_pt;
        let with_sink = ((sink_with + body_lines) / self.lines_per_page).max(0.25);
        let no_sink = ((sink_no + body_lines) / self.lines_per_page).max(0.25);
        (with_sink, no_sink)
    }
}

/// Counts total table cells (`headers.len() + sum(row.len())`) in `block`, recursing into
/// `Block::BlockQuote`.
pub(crate) fn count_block_table_cells(block: &Block) -> usize {
    count_block_table_cells_and_max(block).0
}

fn count_block_table_cells_and_max(block: &Block) -> (usize, usize) {
    match block {
        Block::Table { headers, rows } => {
            let hdr_cells = headers.len();
            let row_cells = rows
                .iter()
                .map(Vec::len)
                .fold(0usize, usize::saturating_add);
            let total = hdr_cells.saturating_add(row_cells);
            (total, total)
        }
        Block::BlockQuote(inner) => inner
            .iter()
            .map(count_block_table_cells_and_max)
            .fold((0usize, 0usize), |(tot, max_s), (t, m)| {
                (tot.saturating_add(t), max_s.max(m))
            }),
        _ => (0, 0),
    }
}

/// Counts `(total_table_cells, max_single_table_cells)` across all included nodes of `vol`.
pub fn count_volume_table_cells(work: &Work, vol: &PhysicalBook) -> (usize, usize) {
    let node_map = work.node_map();
    let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
        .unwrap_or_else(|_| vol.node_ids.clone());
    expanded
        .iter()
        .filter_map(|id| node_map.get(id))
        .flat_map(|node| node.blocks.iter())
        .map(count_block_table_cells_and_max)
        .fold((0usize, 0usize), |(tot, max_s), (t, m)| {
            (tot.saturating_add(t), max_s.max(m))
        })
}

/// Estimates how many body lines a single block occupies under `layout`.
pub(crate) fn estimate_block_lines(block: &Block, layout: &LayoutSpec) -> f64 {
    BodyMetrics::new(layout).block_lines(block)
}

/// `include_top_space` is false for a `SamePage` continuation chapter: its heading flows on the
/// current page without `chapter_top_space_mm`, as `typeset::markup::build_heading_rules` sets it.
fn estimate_node_raw_pages_with_sink(
    node: &LiteraryNode,
    layout: &LayoutSpec,
    include_top_space: bool,
) -> f64 {
    let metrics = BodyMetrics::new(layout);
    let top_space_mm = if include_top_space {
        layout.chapter_top_space_mm.max(0.0)
    } else {
        0.0
    };
    // The 16 mm covers the chapter heading block itself.
    let sink_lines = ((top_space_mm + 16.0) * MM_TO_PT) / metrics.line_step_pt;
    let body_lines: f64 = node.blocks.iter().map(|b| metrics.block_lines(b)).sum();
    ((sink_lines + body_lines) / metrics.lines_per_page).max(0.25)
}

/// Fractional pages a chapter opening on a fresh page occupies under `layout` (trim, margins, font
/// size, baseline-to-baseline leading, CJK wide characters, line-wrap waste, and the chapter
/// opening sink). Excludes any blank page a recto start adds after it.
pub fn estimate_node_raw_pages(node: &LiteraryNode, layout: &LayoutSpec) -> f64 {
    estimate_node_raw_pages_with_sink(node, layout, true)
}

fn weight_pages_for_raw(raw_pages: f64, chapter_start: ChapterStart) -> f64 {
    match chapter_start {
        ChapterStart::Recto => {
            let ceil_p = raw_pages.ceil();
            if (ceil_p as usize) % 2 == 1 {
                ceil_p + 1.0
            } else {
                ceil_p
            }
        }
        ChapterStart::NextPage => raw_pages.ceil(),
        ChapterStart::SamePage => raw_pages,
    }
}

/// Page cost of a chapter that another chapter follows: its raw pages rounded up to the break
/// that `chapter_start` puts after it. Auto-split balances volumes with this cost. Volume totals
/// come from `estimate_volume_pagination`, because the last chapter of a book has no such break.
pub fn estimate_node_pages(node: &LiteraryNode, layout: &LayoutSpec) -> f64 {
    weight_pages_for_raw(estimate_node_raw_pages(node, layout), layout.chapter_start)
}

/// What sits on the facing side of a book page in a two-page spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BookPageFacing {
    None,
    Blank,
    Text,
}

/// Stable identifier of one row in `VolumeSettingsView.book_pages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BookPageKey {
    FrontBlanks,
    TitlePage,
    ContentsPage,
    DividerPage { node_id: NodeId },
    AddedPage { id: String },
    EndPage,
    TrailingBlanks,
}

/// Reason a configured `BookPageEntry` cannot print in this volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BookPageInactiveReason {
    /// The target container opened in an earlier physical volume, so no divider prints here.
    DividerContinued,
    /// The target container has no printing divider in this volume.
    DividerNotInVolume,
}

/// One ordered book-page row exposed on `VolumeSettingsView.book_pages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BookPageEntry {
    pub key: BookPageKey,
    pub title: String,
    /// For `DividerPage`: container `NodeKind` (`volume`/`part`/`book`); for `AddedPage`: `AddedPageKind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subkind: Option<String>,
    /// Indentation level (`0` for front/end/blanks, `1..=2` for dividers and after-divider inserts).
    pub level: u8,
    pub enabled: bool,
    pub has_artwork: bool,
    /// 1-based page number when printed (`None` when disabled or blank-count row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page: Option<usize>,
    /// For `FrontBlanks` / `TrailingBlanks`: blank pages from the active `SignaturePlan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub blank_pages: Option<usize>,
    /// For `FrontBlanks` / `TrailingBlanks`: configured flyleaves (`front_flyleaves`/`back_flyleaves`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub flyleaves: Option<usize>,
    pub exact: bool,
    pub facing: BookPageFacing,
    /// Count of imported chapters running immediately after this row before the next book-page row.
    #[serde(default)]
    pub chapters_after: usize,
    /// Present when a configured row cannot print in this volume (for example an `after_divider`
    /// insert whose container divider is continued from an earlier book or absent here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub inactive_reason: Option<BookPageInactiveReason>,
}

/// One entry in the volume's Table of Contents preview (divider, chapter, or listed added page).
/// `exact` is `true` when page numbers come from a compiled book and `false` for pre-compile estimates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TocPreviewEntry {
    pub node_id: NodeId,
    /// Present when this TOC entry represents a user-added page (`list_in_contents: true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub added_page_id: Option<String>,
    pub title: String,
    /// Outline level (1..=3), the same level the compiled TOC indents the entry at.
    pub level: u8,
    /// 1-based page number in the physical volume.
    pub page: usize,
    pub is_divider: bool,
    pub exact: bool,
}

/// Pre-compile pagination of one physical volume.
#[derive(Debug, Clone)]
pub struct VolumePaginationEstimate {
    pub words: usize,
    pub estimated_pages: usize,
    /// Literary container titles the volume spans, in reading order.
    pub containers: Vec<String>,
    /// Assigned leaf node IDs in reading order.
    pub expanded_ids: Vec<NodeId>,
    /// Entries the volume's TOC lists at `toc.depth`, with estimated pages.
    pub toc_preview: Vec<TocPreviewEntry>,
    /// Estimated page positions for the book-pages sequence.
    pub estimated_page_positions: EstimatedBookPagePositions,
}

/// Pre-compile page positions recorded during `walk_volume_pagination` so `book_pages` reuses
/// the exact same walk without a second pass.
#[derive(Debug, Clone, Default)]
pub struct EstimatedBookPagePositions {
    pub title_page: Option<usize>,
    pub contents_page: Option<usize>,
    pub divider_pages: HashMap<NodeId, usize>,
    pub added_pages: HashMap<String, usize>,
    pub end_page: Option<usize>,
    pub blank_pages: HashSet<usize>,
}

/// Page start the typeset book gives a divider or chapter.
enum TocAnchor<'a> {
    Divider(NodeId),
    Chapter(&'a LiteraryNode),
}

/// A leaf node with its ancestor containers, outermost first (`Work::ancestor_containers`).
type NodeWithTrail<'a> = (&'a LiteraryNode, &'a [(NodeId, &'a str)]);

/// Collects a volume's leaf nodes with their pre-indexed ancestor trails in `O(|expanded|)`.
fn volume_nodes_with_index<'a>(
    expanded: &[NodeId],
    node_map: &HashMap<NodeId, &'a LiteraryNode>,
    ancestors_map: &'a HashMap<NodeId, Vec<(NodeId, &'a str)>>,
) -> Vec<NodeWithTrail<'a>> {
    expanded
        .iter()
        .filter_map(|id| {
            let node = *node_map.get(id)?;
            let trail = ancestors_map.get(id).map(Vec::as_slice).unwrap_or(&[]);
            Some((node, trail))
        })
        .collect()
}

/// Returns the set of literary container IDs that actually print a divider page in `vol`
/// (depth <= 2 ancestors of `vol`'s chapters that are not continued from an earlier volume).
pub(crate) fn volume_printing_dividers(
    work: &Work,
    vol: &PhysicalBook,
    continued_containers: &BTreeSet<NodeId>,
) -> HashSet<NodeId> {
    let mut printing = volume_dividers(vol, &work.node_map(), &work.ancestor_containers_map());
    printing.retain(|id| !continued_containers.contains(id));
    printing
}

fn volume_dividers(
    vol: &PhysicalBook,
    node_map: &HashMap<NodeId, &LiteraryNode>,
    ancestors_map: &HashMap<NodeId, Vec<(NodeId, &str)>>,
) -> HashSet<NodeId> {
    let expanded = Work::expand_node_ids_with_map(&vol.node_ids, node_map)
        .unwrap_or_else(|_| vol.node_ids.clone());
    expanded
        .iter()
        .filter_map(|id| ancestors_map.get(id))
        .flat_map(|trail| trail.iter().take(2).map(|(id, _)| *id))
        .collect()
}

/// Walks a volume's divider pages, listed added pages, and chapters with the ancestor, depth, and
/// continuation rules of `typeset::markup::generate_typst_source`, asks `place` for the page each
/// anchor starts on, and returns the entries the TOC outline lists at `toc_depth`. A container
/// continued from an earlier physical book gets no divider page; its hidden outline heading, and
/// so its entry, lands on the next page this walk opens. `place` sees every anchor in order,
/// including the ones the TOC depth hides, so it can advance a page cursor.
fn walk_toc_anchors<'a>(
    nodes: &[NodeWithTrail<'a>],
    resolved_titles: &HashMap<NodeId, String>,
    vol: &PhysicalBook,
    continued_containers: &BTreeSet<NodeId>,
    added_page_pages: &HashMap<&str, usize>,
    exact: bool,
    mut place: impl FnMut(TocAnchor<'a>) -> Option<usize>,
) -> Vec<TocPreviewEntry> {
    let toc_depth = vol.toc.depth.clamp(1, 3);
    let added_pages = &vol.layout.added_pages;
    let max_container_depth = nodes
        .iter()
        .map(|(_, trail)| trail.len())
        .max()
        .unwrap_or(0)
        .min(2);
    let mut entries = Vec::new();
    let push = |entries: &mut Vec<TocPreviewEntry>,
                node_id: NodeId,
                title: &str,
                level: u8,
                page: usize,
                is_divider: bool| {
        if level <= toc_depth {
            entries.push(TocPreviewEntry {
                node_id,
                added_page_id: None,
                title: title.to_string(),
                level,
                page,
                is_divider,
                exact,
            });
        }
    };
    let push_added_toc = |entries: &mut Vec<TocPreviewEntry>, pos: AddedPagePosition| {
        for page in added_pages {
            if page.enabled
                && page.list_in_contents
                && page.kind != AddedPageKind::BlankLeaf
                && page.position == pos
                && let Some(&page_num) = added_page_pages.get(page.id.as_str())
            {
                entries.push(TocPreviewEntry {
                    node_id: NodeId(0),
                    added_page_id: Some(page.id.clone()),
                    title: page.name.clone(),
                    level: 1,
                    page: page_num,
                    is_divider: false,
                    exact,
                });
            }
        }
    };

    push_added_toc(&mut entries, AddedPagePosition::BeforeTitle);
    push_added_toc(&mut entries, AddedPagePosition::AfterTitle);
    push_added_toc(&mut entries, AddedPagePosition::BeforeContents);
    push_added_toc(&mut entries, AddedPagePosition::AfterContents);

    let mut active: &[(NodeId, &str)] = &[];
    for (node, trail) in nodes {
        let ancestors = &trail[..trail.len().min(max_container_depth)];
        let common = active
            .iter()
            .zip(ancestors)
            .take_while(|(a, b)| a.0 == b.0)
            .count();
        let mut pending: Vec<(NodeId, &str, u8)> = Vec::new();
        for (lvl_idx, (anc_id, title)) in ancestors.iter().enumerate().skip(common) {
            let level = (lvl_idx + 1) as u8;
            if continued_containers.contains(anc_id) {
                pending.push((*anc_id, title, level));
                continue;
            }
            if let Some(page) = place(TocAnchor::Divider(*anc_id)) {
                for (id, t, lvl) in pending.drain(..) {
                    push(&mut entries, id, t, lvl, page, true);
                }
                push(&mut entries, *anc_id, title, level, page, true);
            }
            push_added_toc(
                &mut entries,
                AddedPagePosition::AfterDivider { node_id: *anc_id },
            );
        }
        let chapter_level = (ancestors.len() + 1).min(3) as u8;
        active = ancestors;
        if let Some(page) = place(TocAnchor::Chapter(node)) {
            for (id, t, lvl) in pending.drain(..) {
                push(&mut entries, id, t, lvl, page, true);
            }
            let chapter_title = resolved_titles
                .get(&node.id)
                .map(String::as_str)
                .unwrap_or(node.title.as_str());
            push(
                &mut entries,
                node.id,
                chapter_title,
                chapter_level,
                page,
                false,
            );
        }
    }
    push_added_toc(&mut entries, AddedPagePosition::BeforeEnd);
    entries
}

/// Cursor (pages filled so far) after `#pagebreak(to: "odd", weak: true)`, optionally recording
/// any skipped even blank verso page in `blanks`.
fn advance_to_recto_recording(cursor: f64, emitted_any: bool, blanks: &mut HashSet<usize>) -> f64 {
    if !emitted_any {
        return 0.0;
    }
    let end_page = cursor.ceil() as usize;
    let next_start = if end_page % 2 == 1 {
        blanks.insert(end_page + 1);
        end_page + 2
    } else {
        end_page + 1
    };
    (next_start - 1) as f64
}

/// Cursor (pages filled so far) after `#pagebreak(weak: true)`.
fn advance_to_next_page(cursor: f64, emitted_any: bool) -> f64 {
    if !emitted_any { 0.0 } else { cursor.ceil() }
}

fn place_added_pages_at(
    added_pages: &[AddedPage],
    pos: AddedPagePosition,
    cursor: &mut f64,
    emitted_any: &mut bool,
    positions: &mut EstimatedBookPagePositions,
    mut toc_preview: Option<&mut Vec<TocPreviewEntry>>,
) {
    for page in added_pages {
        if !page.enabled || page.position != pos {
            continue;
        }
        *cursor = match page.starts_on {
            AddedPageStart::Recto => {
                advance_to_recto_recording(*cursor, *emitted_any, &mut positions.blank_pages)
            }
            AddedPageStart::NextPage => advance_to_next_page(*cursor, *emitted_any),
        };
        let start_page = *cursor as usize + 1;
        positions.added_pages.insert(page.id.clone(), start_page);
        if page.list_in_contents
            && page.kind != AddedPageKind::BlankLeaf
            && let Some(ref mut toc) = toc_preview
        {
            toc.push(TocPreviewEntry {
                node_id: NodeId(0),
                added_page_id: Some(page.id.clone()),
                title: page.name.clone(),
                level: 1,
                page: start_page,
                is_divider: false,
                exact: false,
            });
        }
        if page.kind == AddedPageKind::BlankLeaf {
            positions.blank_pages.insert(start_page);
            positions.blank_pages.insert(start_page + 1);
            *cursor += 2.0;
        } else {
            *cursor += 1.0;
        }
        *emitted_any = true;
    }
}

/// Lines of the body text block one TOC entry takes, by style (`typeset::markup::emit_toc`).
fn toc_lines_per_entry(style: TocStyle) -> f64 {
    match style {
        TocStyle::Compact => 1.05,
        TocStyle::Classic | TocStyle::Clean => 1.30,
    }
}

/// Estimates a physical volume's pages, words, spanned containers, and TOC page numbers before a
/// compile. It follows the page-break rules of `typeset::markup::generate_typst_source`: title
/// page, recto TOC, divider pages for containers the volume opens, each chapter's
/// `chapter_start` break, and a recto end page with no blank after it. `continued_containers`
/// are the containers an earlier volume opened (`Project::containers_continued_in`).
pub fn estimate_volume_pagination(
    work: &Work,
    vol: &PhysicalBook,
    scale: f64,
    continued_containers: &BTreeSet<NodeId>,
) -> VolumePaginationEstimate {
    estimate_volume_pagination_numbered(
        work,
        vol,
        scale,
        continued_containers,
        &work.whole_work_chapter_numbers(),
    )
}

/// [`estimate_volume_pagination`] with the project's chapter numbers
/// (`Project::chapter_numbers`), so untitled chapters read as the compiled book prints them.
pub fn estimate_volume_pagination_numbered(
    work: &Work,
    vol: &PhysicalBook,
    scale: f64,
    continued_containers: &BTreeSet<NodeId>,
    chapter_numbers: &ChapterNumbers,
) -> VolumePaginationEstimate {
    let node_map = work.node_map();
    let resolved_titles = work.resolved_titles_for(&vol.layout, chapter_numbers);
    let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
    estimate_volume_pagination_indexed(
        vol,
        scale,
        continued_containers,
        &node_map,
        &resolved_titles,
        &ancestors_map,
        LiteraryNode::own_word_count,
    )
}

trait AncestorEntry {
    fn id(&self) -> NodeId;
    fn title(&self) -> &str;
}

impl AncestorEntry for (NodeId, &str) {
    fn id(&self) -> NodeId {
        self.0
    }
    fn title(&self) -> &str {
        self.1
    }
}

impl AncestorEntry for (NodeId, String) {
    fn id(&self) -> NodeId {
        self.0
    }
    fn title(&self) -> &str {
        &self.1
    }
}

/// One leaf fed to the shared volume pagination walker (either a live `LiteraryNode` or a cached
/// `LeafEstimateRow`).
struct PaginationLeaf<'a, A: AncestorEntry> {
    node_id: NodeId,
    title: &'a str,
    ancestors: &'a [A],
    raw_pages_with_sink: f64,
    raw_pages_no_sink: f64,
}

struct PaginationWalkResult {
    estimated_pages: usize,
    toc_preview: Vec<TocPreviewEntry>,
    leaf_pages: Vec<(NodeId, usize)>,
    positions: EstimatedBookPagePositions,
}

/// Shared pagination walker used by both block-based (`estimate_volume_pagination_indexed`) and
/// table-based (`estimate_volume_from_table`) volume estimation so preview and apply cannot drift.
fn walk_volume_pagination<A: AncestorEntry>(
    leaves: &[PaginationLeaf<'_, A>],
    layout: &LayoutSpec,
    toc: &TocConfig,
    scale: f64,
    continued_containers: &BTreeSet<NodeId>,
    collect_toc: bool,
    collect_leaf_pages: bool,
) -> PaginationWalkResult {
    let metrics = BodyMetrics::new(layout);
    let max_container_depth = leaves
        .iter()
        .map(|l| l.ancestors.len())
        .max()
        .unwrap_or(0)
        .min(2);
    let toc_depth = toc.depth.clamp(1, 3);

    let mut printing_dividers: HashSet<NodeId> = HashSet::new();
    for leaf in leaves {
        for anc_entry in &leaf.ancestors[..leaf.ancestors.len().min(max_container_depth)] {
            let anc_id = anc_entry.id();
            if !continued_containers.contains(&anc_id) {
                printing_dividers.insert(anc_id);
            }
        }
    }

    let mut cursor = 0.0f64;
    let mut emitted_any = false;
    let mut positions = EstimatedBookPagePositions::default();
    let mut toc_preview = Vec::new();

    place_added_pages_at(
        &layout.added_pages,
        AddedPagePosition::BeforeTitle,
        &mut cursor,
        &mut emitted_any,
        &mut positions,
        collect_toc.then_some(&mut toc_preview),
    );

    if layout.include_title_page {
        cursor = advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages);
        positions.title_page = Some(cursor as usize + 1);
        cursor += 1.0;
        emitted_any = true;
    }

    place_added_pages_at(
        &layout.added_pages,
        AddedPagePosition::AfterTitle,
        &mut cursor,
        &mut emitted_any,
        &mut positions,
        collect_toc.then_some(&mut toc_preview),
    );
    place_added_pages_at(
        &layout.added_pages,
        AddedPagePosition::BeforeContents,
        &mut cursor,
        &mut emitted_any,
        &mut positions,
        collect_toc.then_some(&mut toc_preview),
    );

    if toc.enabled {
        let mut active: &[A] = &[];
        let mut entry_count: usize = layout
            .added_pages
            .iter()
            .filter(|p| {
                p.enabled
                    && p.list_in_contents
                    && p.kind != AddedPageKind::BlankLeaf
                    && match p.position {
                        AddedPagePosition::AfterDivider { node_id } => {
                            printing_dividers.contains(&node_id)
                        }
                        _ => true,
                    }
            })
            .count();
        for leaf in leaves {
            let anc = &leaf.ancestors[..leaf.ancestors.len().min(max_container_depth)];
            let common = active
                .iter()
                .zip(anc)
                .take_while(|(a, b)| a.id() == b.id())
                .count();
            for lvl_idx in common..anc.len() {
                if ((lvl_idx + 1) as u8) <= toc_depth {
                    entry_count += 1;
                }
            }
            if ((anc.len() + 1).min(3) as u8) <= toc_depth {
                entry_count += 1;
            }
            active = anc;
        }
        let toc_lines = 4.0 + entry_count as f64 * toc_lines_per_entry(toc.style);
        let toc_pages = (toc_lines / metrics.lines_per_page).ceil().max(1.0);
        cursor = advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages);
        positions.contents_page = Some(cursor as usize + 1);
        cursor += toc_pages;
        emitted_any = true;
    }

    place_added_pages_at(
        &layout.added_pages,
        AddedPagePosition::AfterContents,
        &mut cursor,
        &mut emitted_any,
        &mut positions,
        collect_toc.then_some(&mut toc_preview),
    );

    let flow_gap_pages =
        (crate::typeset::effective_chapter_break_space_mm(layout) * MM_TO_PT) / metrics.body_h_pt;
    let mut leaf_pages = if collect_leaf_pages {
        Vec::with_capacity(leaves.len())
    } else {
        Vec::new()
    };

    let mut active: &[A] = &[];
    for (idx, leaf) in leaves.iter().enumerate() {
        let anc = &leaf.ancestors[..leaf.ancestors.len().min(max_container_depth)];
        let common = active
            .iter()
            .zip(anc)
            .take_while(|(a, b)| a.id() == b.id())
            .count();
        let mut pending: Vec<(NodeId, &str, u8)> = Vec::new();
        let mut just_emitted_divider = false;
        for (lvl_idx, anc_entry) in anc.iter().enumerate().skip(common) {
            let anc_id = anc_entry.id();
            let level = (lvl_idx + 1) as u8;
            if continued_containers.contains(&anc_id) {
                if collect_toc {
                    pending.push((anc_id, anc_entry.title(), level));
                }
                continue;
            }
            cursor = advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages);
            let page = cursor as usize + 1;
            positions.divider_pages.insert(anc_id, page);
            cursor += 1.0;
            emitted_any = true;
            just_emitted_divider = true;
            if collect_toc {
                for (id, t, lvl) in pending.drain(..) {
                    if lvl <= toc_depth {
                        toc_preview.push(TocPreviewEntry {
                            node_id: id,
                            added_page_id: None,
                            title: t.to_string(),
                            level: lvl,
                            page,
                            is_divider: true,
                            exact: false,
                        });
                    }
                }
                if level <= toc_depth {
                    toc_preview.push(TocPreviewEntry {
                        node_id: anc_id,
                        added_page_id: None,
                        title: anc_entry.title().to_string(),
                        level,
                        page,
                        is_divider: true,
                        exact: false,
                    });
                }
            }
            place_added_pages_at(
                &layout.added_pages,
                AddedPagePosition::AfterDivider { node_id: anc_id },
                &mut cursor,
                &mut emitted_any,
                &mut positions,
                collect_toc.then_some(&mut toc_preview),
            );
        }
        let chapter_level = (anc.len() + 1).min(3) as u8;
        active = anc;
        let same_page_continuation = idx > 0 && !just_emitted_divider;
        let flows_on = layout.chapter_start == ChapterStart::SamePage && same_page_continuation;
        cursor = match layout.chapter_start {
            ChapterStart::Recto => {
                advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages)
            }
            ChapterStart::NextPage => advance_to_next_page(cursor, emitted_any),
            ChapterStart::SamePage if flows_on => cursor + flow_gap_pages,
            ChapterStart::SamePage => {
                advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages)
            }
        };
        let start_cursor = cursor;
        let start_page = start_cursor.floor() as usize + 1;
        let raw_pages = if flows_on {
            leaf.raw_pages_no_sink
        } else {
            leaf.raw_pages_with_sink
        } * scale;
        cursor += raw_pages;
        emitted_any = true;
        if collect_toc {
            for (id, t, lvl) in pending.drain(..) {
                if lvl <= toc_depth {
                    toc_preview.push(TocPreviewEntry {
                        node_id: id,
                        added_page_id: None,
                        title: t.to_string(),
                        level: lvl,
                        page: start_page,
                        is_divider: true,
                        exact: false,
                    });
                }
            }
            if chapter_level <= toc_depth {
                toc_preview.push(TocPreviewEntry {
                    node_id: leaf.node_id,
                    added_page_id: None,
                    title: leaf.title.to_string(),
                    level: chapter_level,
                    page: start_page,
                    is_divider: false,
                    exact: false,
                });
            }
        }
        if collect_leaf_pages {
            let span =
                ((cursor.ceil() as usize).saturating_sub(start_cursor.floor() as usize)).max(1);
            leaf_pages.push((leaf.node_id, span));
        }
    }

    place_added_pages_at(
        &layout.added_pages,
        AddedPagePosition::BeforeEnd,
        &mut cursor,
        &mut emitted_any,
        &mut positions,
        collect_toc.then_some(&mut toc_preview),
    );

    if layout.include_end_page {
        cursor = advance_to_recto_recording(cursor, emitted_any, &mut positions.blank_pages);
        positions.end_page = Some(cursor as usize + 1);
        cursor += 1.0;
    }

    PaginationWalkResult {
        estimated_pages: (cursor.ceil() as usize).max(1),
        toc_preview,
        leaf_pages,
        positions,
    }
}

fn estimate_volume_pagination_indexed<'a>(
    vol: &PhysicalBook,
    scale: f64,
    continued_containers: &BTreeSet<NodeId>,
    node_map: &HashMap<NodeId, &'a LiteraryNode>,
    resolved_titles: &'a HashMap<NodeId, String>,
    ancestors_map: &'a HashMap<NodeId, Vec<(NodeId, &'a str)>>,
    own_words: impl Fn(&LiteraryNode) -> usize,
) -> VolumePaginationEstimate {
    let layout = &vol.layout;
    let expanded = Work::expand_node_ids_with_map(&vol.node_ids, node_map)
        .unwrap_or_else(|_| vol.node_ids.clone());
    let nodes = volume_nodes_with_index(&expanded, node_map, ancestors_map);

    let metrics = BodyMetrics::new(layout);
    let mut words = 0usize;
    let mut containers: Vec<String> = Vec::new();
    let mut seen_containers: HashSet<&str> = HashSet::new();
    let mut leaves = Vec::with_capacity(nodes.len());
    for (node, trail) in &nodes {
        words = words.saturating_add(own_words(node));
        for (_, title) in *trail {
            if seen_containers.insert(*title) {
                containers.push((*title).to_string());
            }
        }
        let leaf_title = resolved_titles
            .get(&node.id)
            .map(String::as_str)
            .unwrap_or(node.title.as_str());
        let (raw_pages_with_sink, raw_pages_no_sink) = metrics.node_raw_pages_pair(node, layout);
        leaves.push(PaginationLeaf {
            node_id: node.id,
            title: leaf_title,
            ancestors: trail,
            raw_pages_with_sink,
            raw_pages_no_sink,
        });
    }

    let walk = walk_volume_pagination(
        &leaves,
        layout,
        &vol.toc,
        scale,
        continued_containers,
        true,
        false,
    );

    VolumePaginationEstimate {
        words,
        estimated_pages: walk.estimated_pages,
        containers,
        expanded_ids: expanded,
        toc_preview: walk.toc_preview,
        estimated_page_positions: walk.positions,
    }
}

fn facing_for_page(
    page: Option<usize>,
    total_pages: usize,
    blank_pages: &HashSet<usize>,
) -> BookPageFacing {
    let Some(p) = page else {
        return BookPageFacing::None;
    };
    if p <= 1 {
        return BookPageFacing::None;
    }
    if p % 2 == 1 {
        if blank_pages.contains(&(p - 1)) {
            BookPageFacing::Blank
        } else {
            BookPageFacing::Text
        }
    } else if p + 1 > total_pages {
        BookPageFacing::None
    } else if blank_pages.contains(&(p + 1)) {
        BookPageFacing::Blank
    } else {
        BookPageFacing::Text
    }
}

fn node_kind_str(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::FrontMatter => "front_matter",
        NodeKind::Part => "part",
        NodeKind::Volume => "volume",
        NodeKind::Book => "book",
        NodeKind::Chapter => "chapter",
        NodeKind::BackMatter => "back_matter",
    }
}

/// Builds the ordered `book_pages` sequence exposed on `VolumeSettingsView`:
/// front blanks, `BeforeTitle` added pages, Title page, `AfterTitle` / `BeforeContents` added pages,
/// read-only Contents row, `AfterContents` added pages, each printing container divider in book
/// order (plus `AfterDivider` added pages), `BeforeEnd` added pages, End page, and trailing blanks.
#[allow(clippy::too_many_arguments)]
pub fn build_book_pages_sequence(
    work: &Work,
    vol: &PhysicalBook,
    continued_containers: &BTreeSet<NodeId>,
    chapter_numbers: &ChapterNumbers,
    active_plan: &SignaturePlan,
    compiled: Option<&BookDiagnostics>,
    estimated_positions: Option<&EstimatedBookPagePositions>,
    total_pages: usize,
) -> Vec<BookPageEntry> {
    let exact = compiled.is_some();
    let blank_pages: HashSet<usize> = match compiled {
        Some(diag) => diag.blank_verso_pages.iter().copied().collect(),
        None => estimated_positions
            .map(|p| p.blank_pages.clone())
            .unwrap_or_default(),
    };
    let title_page_num = match compiled {
        Some(diag) => diag
            .special_pages
            .iter()
            .find(|m| m.kind == SpecialPageKind::TitlePage)
            .map(|m| m.page),
        None => estimated_positions.and_then(|p| p.title_page),
    };
    let contents_page_num = match compiled {
        Some(diag) => diag
            .special_pages
            .iter()
            .find(|m| m.kind == SpecialPageKind::ContentsPage)
            .map(|m| m.page),
        None => estimated_positions.and_then(|p| p.contents_page),
    };
    let end_page_num = match compiled {
        Some(diag) => diag
            .special_pages
            .iter()
            .find(|m| m.kind == SpecialPageKind::EndPage)
            .map(|m| m.page),
        None => estimated_positions.and_then(|p| p.end_page),
    };
    let divider_page_nums: HashMap<NodeId, usize> = match compiled {
        Some(diag) => diag
            .special_pages
            .iter()
            .filter(|m| m.kind == SpecialPageKind::DividerPage)
            .filter_map(|m| m.node_id.map(|id| (id, m.page)))
            .collect(),
        None => estimated_positions
            .map(|p| p.divider_pages.clone())
            .unwrap_or_default(),
    };
    let added_page_nums: HashMap<String, usize> = match compiled {
        Some(diag) => diag
            .special_pages
            .iter()
            .filter(|m| m.kind == SpecialPageKind::AddedPage)
            .filter_map(|m| m.added_page_id.as_ref().map(|id| (id.clone(), m.page)))
            .collect(),
        None => estimated_positions
            .map(|p| p.added_pages.clone())
            .unwrap_or_default(),
    };

    let layout = &vol.layout;
    let mut out: Vec<BookPageEntry> = Vec::new();

    out.push(BookPageEntry {
        key: BookPageKey::FrontBlanks,
        title: String::new(),
        subkind: None,
        level: 0,
        enabled: true,
        has_artwork: false,
        page: None,
        blank_pages: Some(active_plan.leading_blank_pages),
        flyleaves: Some(vol.imposition.front_flyleaves),
        exact,
        facing: BookPageFacing::None,
        chapters_after: 0,
        inactive_reason: None,
    });

    let push_added_slot = |out: &mut Vec<BookPageEntry>, pos: AddedPagePosition, level: u8| {
        for page in &layout.added_pages {
            if page.position != pos {
                continue;
            }
            let page_num = page
                .enabled
                .then(|| added_page_nums.get(&page.id).copied())
                .flatten();
            out.push(BookPageEntry {
                key: BookPageKey::AddedPage {
                    id: page.id.clone(),
                },
                title: page.name.clone(),
                subkind: Some(page.kind.as_str().to_string()),
                level,
                enabled: page.enabled,
                has_artwork: page.asset_id.is_some(),
                page: page_num,
                blank_pages: None,
                flyleaves: None,
                exact,
                facing: facing_for_page(page_num, total_pages, &blank_pages),
                chapters_after: 0,
                inactive_reason: None,
            });
        }
    };

    push_added_slot(&mut out, AddedPagePosition::BeforeTitle, 0);

    let tp = layout
        .include_title_page
        .then_some(title_page_num)
        .flatten();
    out.push(BookPageEntry {
        key: BookPageKey::TitlePage,
        title: vol.title.clone(),
        subkind: None,
        level: 0,
        enabled: layout.include_title_page,
        has_artwork: layout.title_page_asset.is_some(),
        page: tp,
        blank_pages: None,
        flyleaves: None,
        exact,
        facing: facing_for_page(tp, total_pages, &blank_pages),
        chapters_after: 0,
        inactive_reason: None,
    });

    push_added_slot(&mut out, AddedPagePosition::AfterTitle, 0);
    push_added_slot(&mut out, AddedPagePosition::BeforeContents, 0);

    let cp = vol.toc.enabled.then_some(contents_page_num).flatten();
    out.push(BookPageEntry {
        key: BookPageKey::ContentsPage,
        title: vol.toc.title.clone(),
        subkind: None,
        level: 0,
        enabled: vol.toc.enabled,
        has_artwork: false,
        page: cp,
        blank_pages: None,
        flyleaves: None,
        exact,
        facing: facing_for_page(cp, total_pages, &blank_pages),
        chapters_after: 0,
        inactive_reason: None,
    });

    push_added_slot(&mut out, AddedPagePosition::AfterContents, 0);

    // Walk the volume's chapters in reading order to emit printing container dividers (depth <= 2,
    // skipping continued containers), their `AfterDivider` inserts, and chapter-gap counts.
    let node_map = work.node_map();
    let resolved_titles = work.resolved_titles_for(&vol.layout, chapter_numbers);
    let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
    let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
        .unwrap_or_else(|_| vol.node_ids.clone());
    let nodes = volume_nodes_with_index(&expanded, &node_map, &ancestors_map);
    let max_container_depth = nodes
        .iter()
        .map(|(_, trail)| trail.len())
        .max()
        .unwrap_or(0)
        .min(2);

    let mut active: &[(NodeId, &str)] = &[];
    let mut emitted_dividers: HashSet<NodeId> = HashSet::new();
    for (_node, trail) in &nodes {
        let anc = &trail[..trail.len().min(max_container_depth)];
        let common = active
            .iter()
            .zip(anc)
            .take_while(|(a, b)| a.0 == b.0)
            .count();
        for (lvl_idx, (anc_id, title)) in anc.iter().enumerate().skip(common) {
            if continued_containers.contains(anc_id) {
                continue;
            }
            emitted_dividers.insert(*anc_id);
            let level = (lvl_idx + 1) as u8;
            let div_page = divider_page_nums.get(anc_id).copied();
            let subkind = node_map
                .get(anc_id)
                .map(|n| node_kind_str(n.kind).to_string());
            out.push(BookPageEntry {
                key: BookPageKey::DividerPage { node_id: *anc_id },
                title: (*title).to_string(),
                subkind,
                level,
                enabled: true,
                has_artwork: layout.divider_page_assets.contains_key(anc_id),
                page: div_page,
                blank_pages: None,
                flyleaves: None,
                exact,
                facing: facing_for_page(div_page, total_pages, &blank_pages),
                chapters_after: 0,
                inactive_reason: None,
            });
            push_added_slot(
                &mut out,
                AddedPagePosition::AfterDivider { node_id: *anc_id },
                level,
            );
        }
        active = anc;
        if let Some(last) = out.last_mut() {
            last.chapters_after = last.chapters_after.saturating_add(1);
        }
    }

    // Keep any `AfterDivider` inserts whose target divider does not print in this volume
    // visible as explicitly inactive entries so they are never silently hidden from callers.
    for page in &layout.added_pages {
        if let AddedPagePosition::AfterDivider { node_id } = page.position
            && !emitted_dividers.contains(&node_id)
        {
            let reason = if continued_containers.contains(&node_id) {
                BookPageInactiveReason::DividerContinued
            } else {
                BookPageInactiveReason::DividerNotInVolume
            };
            out.push(BookPageEntry {
                key: BookPageKey::AddedPage {
                    id: page.id.clone(),
                },
                title: page.name.clone(),
                subkind: Some(page.kind.as_str().to_string()),
                level: 1,
                enabled: false,
                has_artwork: page.asset_id.is_some(),
                page: None,
                blank_pages: None,
                flyleaves: None,
                exact,
                facing: BookPageFacing::None,
                chapters_after: 0,
                inactive_reason: Some(reason),
            });
        }
    }

    push_added_slot(&mut out, AddedPagePosition::BeforeEnd, 0);

    let end_lines = crate::typeset::resolve_end_page_lines_for_work(work, vol);
    let ep = layout.include_end_page.then_some(end_page_num).flatten();
    out.push(BookPageEntry {
        key: BookPageKey::EndPage,
        title: end_lines.title,
        subkind: None,
        level: 0,
        enabled: layout.include_end_page,
        has_artwork: layout.end_page_asset.is_some(),
        page: ep,
        blank_pages: None,
        flyleaves: None,
        exact,
        facing: facing_for_page(ep, total_pages, &blank_pages),
        chapters_after: 0,
        inactive_reason: None,
    });

    out.push(BookPageEntry {
        key: BookPageKey::TrailingBlanks,
        title: String::new(),
        subkind: None,
        level: 0,
        enabled: true,
        has_artwork: false,
        page: None,
        blank_pages: Some(active_plan.trailing_blank_pages),
        flyleaves: Some(vol.imposition.back_flyleaves),
        exact,
        facing: BookPageFacing::None,
        chapters_after: 0,
        inactive_reason: None,
    });

    out
}

/// TOC entries of a compiled volume with the exact page each divider, listed added page, and
/// chapter starts on, from the same walk `estimate_volume_pagination` uses, so both previews
/// list identical entries.
pub fn build_compiled_toc_preview(
    work: &Work,
    vol: &PhysicalBook,
    diagnostics: &BookDiagnostics,
    continued_containers: &BTreeSet<NodeId>,
    chapter_numbers: &ChapterNumbers,
) -> Vec<TocPreviewEntry> {
    let node_map = work.node_map();
    let resolved_titles = work.resolved_titles_for(&vol.layout, chapter_numbers);
    let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
    let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
        .unwrap_or_else(|_| vol.node_ids.clone());
    let nodes = volume_nodes_with_index(&expanded, &node_map, &ancestors_map);
    let divider_pages: HashMap<NodeId, usize> = diagnostics
        .special_pages
        .iter()
        .filter(|p| p.kind == SpecialPageKind::DividerPage)
        .filter_map(|p| p.node_id.map(|id| (id, p.page)))
        .collect();
    let added_page_pages: HashMap<&str, usize> = diagnostics
        .special_pages
        .iter()
        .filter(|p| p.kind == SpecialPageKind::AddedPage)
        .filter_map(|p| p.added_page_id.as_deref().map(|id| (id, p.page)))
        .collect();
    let chapter_pages: HashMap<NodeId, usize> = diagnostics
        .chapters
        .iter()
        .map(|c| (c.node_id, c.start_page))
        .collect();
    walk_toc_anchors(
        &nodes,
        &resolved_titles,
        vol,
        continued_containers,
        &added_page_pages,
        true,
        |anchor| match anchor {
            TocAnchor::Divider(id) => divider_pages.get(&id).copied(),
            TocAnchor::Chapter(node) => chapter_pages.get(&node.id).copied(),
        },
    )
}

struct PlannedAutoSplits {
    specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<String>,
    container_warnings: Vec<StructuredWarning>,
}

fn split_segment_balanced(seg_nodes: &[(NodeId, f64)], usable_target: f64) -> Vec<Vec<NodeId>> {
    let seg_total: f64 = seg_nodes.iter().map(|(_, p)| *p).sum();
    let raw_books = (seg_total / usable_target).max(1.0);
    // Prefer ceiling whenever rounding down would push books >18% over `target_pages`.
    let rounded = raw_books.round() as usize;
    let num_books = if rounded > 0 && (seg_total / rounded as f64) > usable_target * 1.18 {
        raw_books.ceil() as usize
    } else {
        rounded.max(1)
    }
    .min(seg_nodes.len());

    let mut seg_chunks: Vec<Vec<NodeId>> = Vec::with_capacity(num_books);
    let mut cur = Vec::new();
    let mut cur_pages = 0.0f64;
    let mut remaining_pages = seg_total;

    let seg_len = seg_nodes.len();
    for (i, &(id, p)) in seg_nodes.iter().enumerate() {
        let remaining_nodes = seg_len - i;
        let remaining_books = num_books.saturating_sub(seg_chunks.len()).max(1);
        // Recompute running ideal from remaining pages so rounding drift never piles onto the final volume.
        let dynamic_ideal = (remaining_pages / remaining_books as f64).max(1.0);
        if !cur.is_empty()
            && seg_chunks.len() + 1 < num_books
            && (cur_pages + p * 0.5 >= dynamic_ideal || remaining_nodes == remaining_books)
        {
            seg_chunks.push(std::mem::take(&mut cur));
            remaining_pages = (remaining_pages - cur_pages).max(0.0);
            cur_pages = 0.0;
        }
        cur.push(id);
        cur_pages += p;
    }
    if !cur.is_empty() {
        seg_chunks.push(cur);
    }
    seg_chunks
}

#[allow(clippy::too_many_arguments)]
fn plan_auto_splits_from_table(
    work: &Work,
    previous: &[PhysicalBook],
    layout: &LayoutSpec,
    table: &LeafEstimateTable,
    expanded: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    scale: f64,
    respect_containers: bool,
) -> Result<PlannedAutoSplits, String> {
    if !(SPLIT_TARGET_PAGES_MIN..=SPLIT_TARGET_PAGES_MAX).contains(&target_pages) {
        return Err(format!(
            "target_pages must be between {SPLIT_TARGET_PAGES_MIN} and {SPLIT_TARGET_PAGES_MAX} (got {target_pages})"
        ));
    }
    if expanded.is_empty() {
        return Err("node_ids resolved to zero content nodes".into());
    }
    let target = target_pages as f64;
    let front_pages = if layout.include_title_page { 2.0 } else { 0.0 };
    let usable_target = (target - front_pages).max(16.0);

    let mut chunks: Vec<Vec<NodeId>> = Vec::new();
    let mut container_warnings: Vec<StructuredWarning> = Vec::new();

    if respect_containers {
        // Key groups by outermost container NodeId (not title) and pack whole groups
        // up to usable_target so short prefaces or small parts do not become tiny standalone books.
        // Contiguous ungrouped leaves coalesce into one run so flat books route through
        // `split_segment_balanced` and honor the 18% tolerance without creating runt tails.
        type GroupUnit = (Option<(NodeId, String)>, Vec<(NodeId, f64)>, f64);
        let mut units: Vec<GroupUnit> = Vec::new();
        for &id in expanded {
            let row = table
                .get(id)
                .ok_or_else(|| format!("unknown node_id {}", id.0))?;
            let p = row.weight_pages * scale;
            let key = row
                .group_id
                .map(|gid| (gid, row.group_title.clone().unwrap_or_default()));
            match (&key, units.last_mut()) {
                (Some((gid, _)), Some((Some((last_gid, _)), vec, total))) if last_gid == gid => {
                    vec.push((id, p));
                    *total += p;
                }
                (None, Some((None, vec, total))) => {
                    vec.push((id, p));
                    *total += p;
                }
                _ => {
                    units.push((key, vec![(id, p)], p));
                }
            }
        }

        let mut cur_ids: Vec<NodeId> = Vec::new();
        let mut cur_pages = 0.0f64;
        let unit_count = units.len();

        for (unit_idx, (unit_key, unit_nodes, unit_pages)) in units.into_iter().enumerate() {
            if unit_nodes.len() > 1 && unit_pages > usable_target * 1.18 {
                if !cur_ids.is_empty() {
                    chunks.push(std::mem::take(&mut cur_ids));
                    cur_pages = 0.0;
                }
                let split = split_segment_balanced(&unit_nodes, usable_target);
                if split.len() > 1
                    && let Some((_, cname)) = unit_key
                {
                    container_warnings.push(StructuredWarning::split_container_exceeded(
                        cname,
                        unit_pages.round() as usize,
                        target_pages,
                        split.len(),
                    ));
                }
                chunks.extend(split);
                continue;
            }

            let is_last = unit_idx + 1 == unit_count;
            let limit = if is_last {
                usable_target * 1.18
            } else {
                usable_target
            };
            if !cur_ids.is_empty() && cur_pages + unit_pages > limit {
                chunks.push(std::mem::take(&mut cur_ids));
                cur_pages = 0.0;
            }
            cur_ids.extend(unit_nodes.into_iter().map(|(id, _)| id));
            cur_pages += unit_pages;
        }
        if !cur_ids.is_empty() {
            chunks.push(cur_ids);
        }
    } else {
        let mut all_nodes = Vec::with_capacity(expanded.len());
        for &id in expanded {
            let row = table
                .get(id)
                .ok_or_else(|| format!("unknown node_id {}", id.0))?;
            all_nodes.push((id, row.weight_pages * scale));
        }
        chunks = split_segment_balanced(&all_nodes, usable_target);
    }

    let base_title = title_prefix
        .filter(|s| !s.is_empty())
        .unwrap_or(&work.metadata.title);
    let subtitle_pattern = subtitle_pattern.or_else(|| {
        (chunks.len() > 1).then(|| subtitles::active_pattern(previous).unwrap_or("Book {n}"))
    });
    let specs = chunks
        .into_iter()
        .enumerate()
        .map(|(i, node_ids)| PhysicalSplitSpec {
            title: base_title.to_string(),
            subtitle: previous
                .get(i)
                .filter(|book| book.subtitle_pattern.is_none())
                .and_then(|book| book.subtitle.clone()),
            author_line: work.metadata.authors.first().cloned(),
            node_ids,
            include_toc: None,
            toc: None,
        })
        .collect();

    Ok(PlannedAutoSplits {
        specs,
        subtitle_pattern: subtitle_pattern.map(str::to_owned),
        container_warnings,
    })
}

/// Estimates one draft physical volume using the cached [`LeafEstimateTable`] when `vol.layout`
/// matches the table's layout metrics, or re-computing per-leaf raw pages directly from
/// `node_map` when a draft volume carries a distinct layout from Volume 1.
#[allow(clippy::too_many_arguments)]
fn estimate_volume_from_table(
    vol: &PhysicalBook,
    table: &LeafEstimateTable,
    node_map: &HashMap<NodeId, &LiteraryNode>,
    scale: f64,
    continued_containers: &BTreeSet<NodeId>,
    compile_limits: Option<(usize, usize)>,
) -> (VolumeEstimate, Vec<(NodeId, usize)>) {
    let layout = &vol.layout;
    let use_cached_raw = table.matches_raw_pages_layout(layout);
    let mut words = 0usize;
    let mut chapter_count = 0usize;
    let mut containers: Vec<String> = Vec::new();
    let mut seen_containers: HashSet<&str> = HashSet::new();

    let rows: Vec<&LeafEstimateRow> = vol
        .node_ids
        .iter()
        .filter_map(|id| table.get(*id))
        .collect();
    let mut leaves = Vec::with_capacity(rows.len());

    for r in &rows {
        words = words.saturating_add(r.word_count);
        if r.kind == NodeKind::Chapter {
            chapter_count += 1;
        }
        for (_, title) in &r.ancestor_trail {
            if seen_containers.insert(title.as_str()) {
                containers.push(title.clone());
            }
        }
        let (raw_with_sink, raw_no_sink) = if use_cached_raw {
            (r.raw_pages_with_sink, r.raw_pages_no_sink)
        } else if let Some(&node) = node_map.get(&r.node_id) {
            (
                estimate_node_raw_pages_with_sink(node, layout, true),
                estimate_node_raw_pages_with_sink(node, layout, false),
            )
        } else {
            (r.raw_pages_with_sink, r.raw_pages_no_sink)
        };
        leaves.push(PaginationLeaf {
            node_id: r.node_id,
            title: "",
            ancestors: &r.ancestor_trail,
            raw_pages_with_sink: raw_with_sink,
            raw_pages_no_sink: raw_no_sink,
        });
    }

    let walk = walk_volume_pagination(
        &leaves,
        layout,
        &vol.toc,
        scale,
        continued_containers,
        false,
        true,
    );
    let est_pages = walk.estimated_pages;
    let est_sig_plan = plan_signatures_for_document(est_pages, &vol.imposition);
    let spine_mm = estimate_spine_thickness_mm(est_sig_plan.padded_pages, vol.paper_caliper_mm);

    let mut structured_warnings = Vec::new();
    if spine_mm > crate::policy::SPINE_THICKNESS_WARNING_MM {
        structured_warnings.push(StructuredWarning::printed_spine_thick(
            spine_mm,
            crate::policy::SPINE_THICKNESS_WARNING_MM,
            false,
        ));
    }
    if let Some((max_words, max_pages)) = compile_limits
        && (words > max_words || est_pages > max_pages)
    {
        structured_warnings.push(StructuredWarning::split_compile_limit_exceeded(
            vol.id, est_pages, words, max_pages, max_words,
        ));
    }
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    let est = VolumeEstimate {
        volume_id: vol.id,
        title: vol.title.clone(),
        subtitle: vol.subtitle.clone(),
        subtitle_pattern: vol.subtitle_pattern.clone(),
        author_line: vol.author_line.clone(),
        chapter_count,
        node_count: vol.node_ids.len(),
        node_ids: vol.node_ids.clone(),
        word_count: words,
        first_node: vol.node_ids.first().copied(),
        last_node: vol.node_ids.last().copied(),
        literary_containers: containers,
        estimated_pages: est_pages,
        estimated_spine_mm: spine_mm,
        estimated_signature_plan: est_sig_plan,
        warnings,
        structured_warnings,
    };
    (est, walk.leaf_pages)
}

/// Evaluates an explicit split draft without mutating `project`, using the cached per-leaf table.
#[allow(clippy::too_many_arguments)]
pub fn preview_explicit_splits_from_table(
    project: &Project,
    table: &LeafEstimateTable,
    specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<&str>,
    scale: f64,
    state_version: u64,
    compile_limits: Option<(usize, usize)>,
) -> Result<SplitPreviewReport, String> {
    preview_explicit_splits_from_table_with_exclusions(
        project,
        table,
        specs,
        subtitle_pattern,
        scale,
        state_version,
        compile_limits,
        &BTreeSet::new(),
    )
    .map(|(report, _)| report)
    .map_err(String::from)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_explicit_splits_from_table_with_exclusions(
    project: &Project,
    table: &LeafEstimateTable,
    specs: Vec<PhysicalSplitSpec>,
    subtitle_pattern: Option<&str>,
    scale: f64,
    state_version: u64,
    compile_limits: Option<(usize, usize)>,
    excluded: &BTreeSet<NodeId>,
) -> Result<(SplitPreviewReport, Vec<PhysicalBook>), SpecError> {
    let Some(work) = project.work() else {
        return Err(SpecError::Structure(
            "physical volume splits are only available for literary projects".into(),
        ));
    };
    let node_map = work.node_map();
    let reading_pos: HashMap<NodeId, usize> = table
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.node_id, i))
        .collect();
    let reading_flags: Vec<(NodeId, bool)> = table
        .rows
        .iter()
        .map(|r| (r.node_id, r.boilerplate))
        .collect();

    let built = build_draft_volumes(
        work,
        &project.volumes,
        specs,
        subtitle_pattern,
        &node_map,
        &reading_pos,
    )?;

    let continued = Project::containers_continued_for(work, &built.volumes, &node_map);
    let empty_continued = BTreeSet::new();
    let mut estimates = Vec::with_capacity(built.volumes.len());
    let mut leaf_page_map: HashMap<NodeId, usize> = HashMap::new();

    for vol in &built.volumes {
        let (est, per_leaf) = estimate_volume_from_table(
            vol,
            table,
            &node_map,
            scale,
            continued.get(&vol.id).unwrap_or(&empty_continued),
            compile_limits,
        );
        for (nid, pages) in per_leaf {
            leaf_page_map.insert(nid, pages);
        }
        estimates.push(est);
    }

    append_skipped_span_warnings(
        &built.volumes,
        &mut estimates,
        &reading_pos,
        &reading_flags,
        excluded,
    );

    let mut unassigned_node_ids = Vec::new();
    let mut unassigned_non_boilerplate: Vec<u32> = Vec::new();
    let leaves: Vec<LeafSplitEstimate> = table
        .rows
        .iter()
        .map(|row| {
            let pages = leaf_page_map.get(&row.node_id).copied().unwrap_or(0);
            if !built.seen_across_books.contains(&row.node_id) {
                unassigned_node_ids.push(row.node_id);
                if !row.boilerplate && !excluded.contains(&row.node_id) {
                    unassigned_non_boilerplate.push(row.node_id.0);
                }
            }
            LeafSplitEstimate {
                node_id: row.node_id,
                weight_pages: (row.weight_pages * scale * 100.0).round() / 100.0,
                pages,
                group_id: row.group_id,
                group_title: row.group_title.clone(),
            }
        })
        .collect();

    append_partition_warnings(
        &mut estimates,
        built.partition_warnings,
        &unassigned_non_boilerplate,
    );

    let report = SplitPreviewReport {
        dry_run: true,
        state_version,
        volumes: estimates,
        leaves,
        unassigned_node_ids,
        bounds: ContractBounds::current(),
        suggestion: None,
    };
    Ok((report, built.volumes))
}

/// Evaluates an auto-split suggestion without mutating `project`, using the cached per-leaf table.
#[allow(clippy::too_many_arguments)]
pub fn preview_auto_splits_from_table(
    project: &Project,
    table: &LeafEstimateTable,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    scale: f64,
    respect_containers: bool,
    state_version: u64,
    compile_limits: Option<(usize, usize)>,
) -> Result<SplitPreviewReport, String> {
    preview_auto_splits_from_table_with_exclusions(
        project,
        table,
        node_ids,
        target_pages,
        title_prefix,
        subtitle_pattern,
        scale,
        respect_containers,
        state_version,
        compile_limits,
        &BTreeSet::new(),
    )
    .map(|(report, _)| report)
    .map_err(String::from)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn preview_auto_splits_from_table_with_exclusions(
    project: &Project,
    table: &LeafEstimateTable,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    scale: f64,
    respect_containers: bool,
    state_version: u64,
    compile_limits: Option<(usize, usize)>,
    excluded: &BTreeSet<NodeId>,
) -> Result<(SplitPreviewReport, Vec<PhysicalBook>), SpecError> {
    let Some(work) = project.work() else {
        return Err(SpecError::Structure(
            "auto-splitting is only available for literary projects".into(),
        ));
    };
    if node_ids.is_empty() {
        return Err(SpecError::Structure("node_ids must not be empty".into()));
    }
    let expanded = work.expand_node_ids(node_ids)?;
    let layout = project
        .volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let planned = plan_auto_splits_from_table(
        work,
        &project.volumes,
        &layout,
        table,
        &expanded,
        target_pages,
        title_prefix,
        subtitle_pattern,
        scale,
        respect_containers,
    )?;

    let (mut report, volumes) = preview_explicit_splits_from_table_with_exclusions(
        project,
        table,
        planned.specs,
        planned.subtitle_pattern.as_deref(),
        scale,
        state_version,
        compile_limits,
        excluded,
    )?;

    let mut suggestion_structured_warnings = planned.container_warnings;
    let overshoot_limit = ((target_pages as f64) * 1.35).ceil() as usize;
    for est in &mut report.volumes {
        if est.estimated_pages > overshoot_limit {
            let sw = StructuredWarning::split_volume_overshoot(
                est.volume_id,
                est.estimated_pages,
                target_pages,
            );
            est.warnings.push(sw.message.clone());
            est.structured_warnings.push(sw.clone());
            suggestion_structured_warnings.push(sw);
        }
    }
    if !suggestion_structured_warnings.is_empty()
        && let Some(first) = report.volumes.first_mut()
    {
        for sw in &suggestion_structured_warnings {
            if matches!(
                sw.detail,
                Some(crate::diagnostics::WarningDetail::SplitContainerExceeded { .. })
            ) {
                first.warnings.push(sw.message.clone());
                first.structured_warnings.push(sw.clone());
            }
        }
    }

    let suggestion_warnings = suggestion_structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();
    let suggestion_volumes = report
        .volumes
        .iter()
        .filter_map(|v| {
            Some(SplitSuggestionVolume {
                first_node: v.first_node?,
                node_ids: v.node_ids.clone(),
                estimated_pages: v.estimated_pages,
                title: v.title.clone(),
                subtitle: v.subtitle.clone(),
            })
        })
        .collect();

    report.suggestion = Some(SplitSuggestion {
        target_pages,
        respect_containers,
        volumes: suggestion_volumes,
        warnings: suggestion_warnings,
        structured_warnings: suggestion_structured_warnings,
    });
    Ok((report, volumes))
}

/// Automatically partitions `node_ids` into balanced physical books targeting `target_pages` each.
/// Supports `{n}`, `{total}`, and `{volume}` placeholders in `subtitle_pattern`, expands container
/// IDs cleanly, and optionally respects literary container boundaries (`respect_containers`,
/// packing whole groups up to `target_pages`).
#[allow(clippy::too_many_arguments)]
pub fn auto_split_physical_books(
    project: &mut Project,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    calibration_scale: Option<f64>,
    respect_containers: bool,
) -> Result<Vec<VolumeEstimate>, String> {
    auto_split_physical_books_with_exclusions(
        project,
        node_ids,
        target_pages,
        title_prefix,
        subtitle_pattern,
        calibration_scale,
        respect_containers,
        &BTreeSet::new(),
    )
    .map_err(String::from)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn auto_split_physical_books_with_exclusions(
    project: &mut Project,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    calibration_scale: Option<f64>,
    respect_containers: bool,
    excluded: &BTreeSet<NodeId>,
) -> Result<Vec<VolumeEstimate>, SpecError> {
    if !(SPLIT_TARGET_PAGES_MIN..=SPLIT_TARGET_PAGES_MAX).contains(&target_pages) {
        return Err(SpecError::Structure(format!(
            "target_pages must be between {SPLIT_TARGET_PAGES_MIN} and {SPLIT_TARGET_PAGES_MAX} (got {target_pages})"
        )));
    }
    if node_ids.is_empty() {
        return Err(SpecError::Structure("node_ids must not be empty".into()));
    }
    let Some(work) = project.work() else {
        return Err(SpecError::Structure(
            "auto-splitting is only available for literary projects".into(),
        ));
    };

    let expanded = work.expand_node_ids(node_ids)?;
    if expanded.is_empty() {
        return Err(SpecError::Structure(
            "node_ids resolved to zero content nodes".into(),
        ));
    }

    let layout = project
        .volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let scale = calibration_scale.unwrap_or(1.0).clamp(0.5, 2.0);
    let table = LeafEstimateTable::build(work, &layout, &project.chapter_numbers());
    let planned = plan_auto_splits_from_table(
        work,
        &project.volumes,
        &layout,
        &table,
        &expanded,
        target_pages,
        title_prefix,
        subtitle_pattern,
        scale,
        respect_containers,
    )?;

    let mut estimates = set_physical_splits_with_pattern_and_exclusions(
        project,
        planned.specs,
        planned.subtitle_pattern.as_deref(),
        excluded,
    )?;
    if (scale - 1.0).abs() > 1e-6 {
        let scaled = summarize_volumes_with_scale(project, scale);
        for (est, sc) in estimates.iter_mut().zip(scaled) {
            est.estimated_pages = sc.estimated_pages;
            est.estimated_spine_mm = sc.estimated_spine_mm;
            est.estimated_signature_plan = sc.estimated_signature_plan;
        }
    }
    if let Some(first) = estimates.first_mut() {
        for sw in planned.container_warnings {
            first.warnings.push(sw.message.clone());
            first.structured_warnings.push(sw);
        }
    }
    let overshoot_limit = ((target_pages as f64) * 1.35).ceil() as usize;
    for est in &mut estimates {
        if est.estimated_pages > overshoot_limit {
            let sw = StructuredWarning::split_volume_overshoot(
                est.volume_id,
                est.estimated_pages,
                target_pages,
            );
            est.warnings.push(sw.message.clone());
            est.structured_warnings.push(sw);
        }
    }
    Ok(estimates)
}

pub fn summarize_volumes(project: &Project) -> Vec<VolumeEstimate> {
    summarize_volumes_with_scale(project, 1.0)
}

pub fn summarize_volumes_with_scale(project: &Project, scale: f64) -> Vec<VolumeEstimate> {
    let own_words = project
        .work()
        .map(Work::own_word_counts)
        .unwrap_or_default();
    summarize_volumes_counted(project, scale, &own_words)
}

/// [`summarize_volumes_with_scale`] for a caller that already holds [`Work::own_word_counts`].
pub(crate) fn summarize_volumes_counted(
    project: &Project,
    scale: f64,
    own_words: &HashMap<NodeId, usize>,
) -> Vec<VolumeEstimate> {
    match &project.source {
        crate::model::ProjectSource::PreTypesetPdf(pdf) => project
            .volumes
            .iter()
            .map(|vol| {
                let exact_pages = pdf.info.page_count;
                let est_sig_plan = plan_signatures_for_document(exact_pages, &vol.imposition);
                let spine_mm =
                    estimate_spine_thickness_mm(est_sig_plan.padded_pages, vol.paper_caliper_mm);
                let mut warnings = Vec::new();
                let mut structured_warnings = Vec::new();
                if spine_mm > crate::policy::SPINE_THICKNESS_WARNING_MM {
                    let sw = StructuredWarning::printed_spine_thick(
                        spine_mm,
                        crate::policy::SPINE_THICKNESS_WARNING_MM,
                        true,
                    );
                    warnings.push(sw.message.clone());
                    structured_warnings.push(sw);
                }
                VolumeEstimate {
                    volume_id: vol.id,
                    title: vol.title.clone(),
                    subtitle: vol.subtitle.clone(),
                    subtitle_pattern: vol.subtitle_pattern.clone(),
                    author_line: vol.author_line.clone(),
                    chapter_count: 0,
                    node_count: 0,
                    word_count: 0,
                    first_node: None,
                    last_node: None,
                    node_ids: Vec::new(),
                    literary_containers: Vec::new(),
                    estimated_pages: exact_pages,
                    estimated_spine_mm: spine_mm,
                    estimated_signature_plan: est_sig_plan,
                    warnings,
                    structured_warnings,
                }
            })
            .collect(),
        crate::model::ProjectSource::Literary(work) => {
            let node_map = work.node_map();
            let resolved_titles = work.resolved_titles_across(&project.volumes);
            let ancestors_map = work.resolved_ancestor_containers_map(&resolved_titles);
            let continued_all = project.containers_continued_all_with_map(work, &node_map);
            let empty_continued = BTreeSet::new();
            project
                .volumes
                .iter()
                .map(|vol| {
                    let continued = continued_all.get(&vol.id).unwrap_or(&empty_continued);
                    let VolumePaginationEstimate {
                        words,
                        estimated_pages: est_pages,
                        containers,
                        expanded_ids: expanded,
                        ..
                    } = estimate_volume_pagination_indexed(
                        vol,
                        scale,
                        continued,
                        &node_map,
                        &resolved_titles,
                        &ancestors_map,
                        |node| own_words.get(&node.id).copied().unwrap_or(0),
                    );
                    let est_sig_plan = plan_signatures_for_document(est_pages, &vol.imposition);
                    let spine_mm = estimate_spine_thickness_mm(
                        est_sig_plan.padded_pages,
                        vol.paper_caliper_mm,
                    );
                    let mut warnings = Vec::new();
                    let mut structured_warnings = Vec::new();
                    if spine_mm > crate::policy::SPINE_THICKNESS_WARNING_MM {
                        let sw = StructuredWarning::printed_spine_thick(
                            spine_mm,
                            crate::policy::SPINE_THICKNESS_WARNING_MM,
                            false,
                        );
                        warnings.push(sw.message.clone());
                        structured_warnings.push(sw);
                    }
                    let chapter_count = expanded
                        .iter()
                        .filter(|id| {
                            node_map
                                .get(id)
                                .is_some_and(|n| n.kind == NodeKind::Chapter)
                        })
                        .count();
                    VolumeEstimate {
                        volume_id: vol.id,
                        title: vol.title.clone(),
                        subtitle: vol.subtitle.clone(),
                        subtitle_pattern: vol.subtitle_pattern.clone(),
                        author_line: vol.author_line.clone(),
                        chapter_count,
                        node_count: expanded.len(),
                        word_count: words,
                        first_node: expanded.first().copied(),
                        last_node: expanded.last().copied(),
                        node_ids: expanded,
                        literary_containers: containers,
                        estimated_pages: est_pages,
                        estimated_spine_mm: spine_mm,
                        estimated_signature_plan: est_sig_plan,
                        warnings,
                        structured_warnings,
                    }
                })
                .collect()
        }
    }
}

/// Computes estimated text-block spine thickness (mm) from padded page count and leaf caliper.
pub fn estimate_spine_thickness_mm(padded_pages: usize, paper_caliper_mm: f64) -> f64 {
    let leaves = padded_pages.div_ceil(2) as f64;
    ((leaves * paper_caliper_mm) * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AssetId, OrderedListStyle};

    #[test]
    fn streaming_visual_char_units_matches_plain_text_for_all_inline_and_block_variants() {
        let rich_inlines = vec![
            Inline::Text("Hello 世界 ".into()),
            Inline::Emphasis(vec![Inline::Text("italic".into())]),
            Inline::Strong(vec![
                Inline::Superscript("2".into()),
                Inline::Subscript("x".into()),
            ]),
            Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            },
            Inline::Footnote(vec![Inline::Text("note 註".into())]),
            Inline::LineBreak,
            Inline::Text("end".into()),
        ];
        let mut plain = String::new();
        for i in &rich_inlines {
            i.plain_text(&mut plain);
        }
        assert!(
            (inlines_visual_char_units(&rich_inlines) - visual_char_units(&plain)).abs() < 1e-9
        );

        let blocks = vec![
            Block::paragraph(rich_inlines.clone()),
            Block::heading(2, rich_inlines.clone()),
            Block::SceneBreak,
            Block::BlockQuote(vec![
                Block::paragraph(rich_inlines.clone()),
                Block::SceneBreak,
                Block::List {
                    ordered: true,
                    start: Some(3),
                    list_style: Some(OrderedListStyle::Decimal),
                    items: vec![rich_inlines.clone(), vec![Inline::Text("second".into())]],
                },
            ]),
            Block::Table {
                headers: vec![vec![Inline::Text("H1".into())]],
                rows: vec![vec![vec![Inline::Text("C1".into())]]],
            },
            Block::Image {
                asset_id: AssetId("fig1.png".into()),
                alt: "Alt text".into(),
                caption: Some("Caption text".into()),
            },
        ];
        for b in &blocks {
            let expected = visual_char_units(&b.plain_text());
            let actual = block_plain_visual_char_units(b);
            assert!(
                (actual - expected).abs() < 1e-9,
                "mismatch for {b:?}: {actual} vs {expected}"
            );
        }
    }

    #[test]
    fn body_metrics_counts_explicit_line_breaks_in_paragraph_blockquote_and_list() {
        let layout = LayoutSpec::default();
        let metrics = BodyMetrics::new(&layout);

        // 1. Four short lines separated by `<br>` must take 4 lines (plus paragraph gap),
        //    strictly more than the same characters joined on a single wrapped line.
        let flat_para = Block::paragraph(vec![Inline::Text("One Two Three Four".into())]);
        let broken_para = Block::paragraph(vec![
            Inline::Text("One".into()),
            Inline::LineBreak,
            Inline::Text("Two".into()),
            Inline::LineBreak,
            Inline::Text("Three".into()),
            Inline::LineBreak,
            Inline::Text("Four".into()),
        ]);
        let flat_lines = metrics.block_lines(&flat_para);
        let broken_lines = metrics.block_lines(&broken_para);
        assert!(
            (broken_lines - flat_lines - 3.0).abs() < 1e-9,
            "3 explicit <br> breaks should add 3 lines: flat={flat_lines}, broken={broken_lines}"
        );

        // 2. Line breaks inside Emphasis/Strong are counted too.
        let nested_inline_para = Block::paragraph(vec![Inline::Emphasis(vec![
            Inline::Text("Line A".into()),
            Inline::LineBreak,
            Inline::Strong(vec![
                Inline::Text("Line B".into()),
                Inline::LineBreak,
                Inline::Text("Line C".into()),
            ]),
        ])]);
        assert!(
            (metrics.block_lines(&nested_inline_para) - flat_lines - 2.0).abs() < 1e-9,
            "nested inline <br> must add 2 lines"
        );

        // 3. BlockQuote (including nested BlockQuote) counts `<br>` in child paragraphs and lists.
        let flat_bq = Block::BlockQuote(vec![flat_para.clone()]);
        let broken_bq = Block::BlockQuote(vec![broken_para.clone()]);
        assert!(
            (metrics.block_lines(&broken_bq) - metrics.block_lines(&flat_bq) - 3.0).abs() < 1e-9,
            "BlockQuote paragraph <br> must add 3 lines"
        );
        let nested_bq_flat = Block::BlockQuote(vec![Block::BlockQuote(vec![flat_para.clone()])]);
        let nested_bq_broken =
            Block::BlockQuote(vec![Block::BlockQuote(vec![broken_para.clone()])]);
        assert!(
            metrics.block_lines(&nested_bq_broken) > metrics.block_lines(&nested_bq_flat) + 2.5,
            "nested BlockQuote <br> must increase line estimate"
        );

        // 4. List items count `<br>` within each item.
        let flat_list = Block::List {
            ordered: false,
            start: None,
            list_style: None,
            items: vec![vec![Inline::Text("Alpha Beta".into())]],
        };
        let broken_list = Block::List {
            ordered: false,
            start: None,
            list_style: None,
            items: vec![vec![
                Inline::Text("Alpha".into()),
                Inline::LineBreak,
                Inline::Text("Beta".into()),
                Inline::LineBreak,
                Inline::Text("Gamma".into()),
            ]],
        };
        assert!(
            (metrics.block_lines(&broken_list) - metrics.block_lines(&flat_list) - 2.0).abs()
                < 1e-9,
            "List item <br> breaks must add 2 lines"
        );
    }

    #[test]
    fn merge_and_split_untitled_chapters_and_preserve_leaf_node_kind() {
        // 1. Merging an untitled chapter onto a populated chapter inserts a recoverable empty
        //    heading boundary so splitting at that heading recovers the untitled chapter.
        let mut work = Work {
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::FrontMatter,
                    title: "Preface".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Preface text.".into())])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::BackMatter,
                    title: String::new(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Untitled appendix body.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
            ..Work::default()
        };

        let delta = merge_literary_with_previous(&mut work, NodeId(2)).expect("merge succeeds");
        assert_eq!(delta.target_node_id, NodeId(1));
        assert_eq!(delta.merged_kind, NodeKind::BackMatter);
        assert_eq!(delta.heading_block_index, Some(1));
        assert_eq!(work.tree.len(), 1);
        assert!(matches!(
            work.tree[0].blocks[1],
            Block::Heading { ref content, .. } if content.is_empty()
        ));
        assert_eq!(
            split_node_at_heading_availability(&work.tree[0], 1),
            (true, None)
        );

        let split =
            split_literary_at_heading_with_kind(&mut work, NodeId(1), 1, Some(delta.merged_kind))
                .expect("split back untitled chapter");
        assert_eq!(split.title, "");
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.tree[1].kind, NodeKind::BackMatter);
        assert_eq!(work.tree[1].title, "");
        assert_eq!(
            work.tree[1].blocks[0].plain_text(),
            "Untitled appendix body."
        );

        // 2. Merging an untitled chapter into an empty preceding chapter inserts no extra heading.
        let mut empty_prev = Work {
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter One".into(),
                    blocks: Vec::new(),
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: String::new(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Opening.".into())])],
                    children: Vec::new(),
                },
            ],
            ..Work::default()
        };
        let empty_delta =
            merge_literary_with_previous(&mut empty_prev, NodeId(2)).expect("merge into empty");
        assert_eq!(empty_delta.heading_block_index, None);
        assert_eq!(empty_prev.tree[0].blocks.len(), 1);

        // 3. Same-kind split without kind_override inherits parent leaf NodeKind (FrontMatter).
        let mut fm = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Foreword".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("First.".into())]),
                    Block::heading(2, vec![Inline::Text("Acknowledgments".into())]),
                    Block::paragraph(vec![Inline::Text("Thanks.".into())]),
                ],
                children: Vec::new(),
            }],
            ..Work::default()
        };
        let fm_split =
            split_literary_at_heading(&mut fm, NodeId(1), 1).expect("split front matter");
        assert_eq!(fm_split.title, "Acknowledgments");
        assert_eq!(fm.tree[1].kind, NodeKind::FrontMatter);
    }

    #[test]
    fn split_node_at_heading_availability_reports_typed_unavailable_reasons() {
        let long_title = "T".repeat(MAX_TITLE_CHARS + 1);
        let node = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: String::new(),
            blocks: vec![
                Block::heading(2, vec![]),
                Block::paragraph(vec![Inline::Text("Body".into())]),
                Block::heading(2, vec![Inline::Text(long_title)]),
                Block::heading(2, vec![Inline::Text("Valid Heading".into())]),
                Block::paragraph(vec![Inline::Text("After".into())]),
                Block::heading(2, vec![]),
            ],
            children: Vec::new(),
        };
        assert_eq!(
            split_node_at_heading_availability(&node, 0),
            (
                false,
                Some(SplitChapterUnavailableReason::LeadingUntitledHeading)
            )
        );
        assert_eq!(
            split_node_at_heading_availability(&node, 2),
            (false, Some(SplitChapterUnavailableReason::TitleTooLong))
        );
        assert_eq!(split_node_at_heading_availability(&node, 3), (true, None));
        assert_eq!(
            split_node_at_heading_availability(&node, 5),
            (
                false,
                Some(SplitChapterUnavailableReason::EmptyTrailingHeading)
            )
        );
    }
}
