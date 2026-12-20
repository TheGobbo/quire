//! Literary tree surgery: grouping, ungrouping, renaming, and chapter-boundary merge and split
//! (`DA-09`). These edits change `Work.tree` only; the session keeps physical books and
//! position-keyed settings in step.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::model::{Block, LiteraryNode, NodeId, NodeKind, Work, validate_text_field};
use crate::policy::MAX_TITLE_CHARS;
use crate::structure::seams::{HostSeams, Seam, SeamDelta};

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeLiteraryDelta {
    pub target_node_id: NodeId,
    /// Index in `target.blocks` where the merged chapter's original blocks now start.
    pub block_shift: usize,
    /// The merged boundary; splitting it restores the merged chapter exactly.
    pub(crate) seams: SeamDelta,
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
    /// The new boundary; merging it restores the split chapter exactly.
    pub(crate) seams: SeamDelta,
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
    let (siblings, pos) = sibling_position(&work.tree, node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if !siblings[pos].children.is_empty() {
        return Err(format!(
            "cannot merge container node {} with previous chapter",
            node_id.0
        ));
    }
    if pos == 0 {
        return Err(format!(
            "cannot merge node {}: it has no preceding sibling in this section",
            node_id.0
        ));
    }
    let prev = &siblings[pos - 1];
    if !prev.children.is_empty() {
        return Err(format!(
            "cannot merge node {}: preceding sibling {} is a container",
            node_id.0, prev.id.0
        ));
    }
    let merged = &siblings[pos];
    let separator = if !merged.title.trim().is_empty() {
        vec![Block::heading(
            2,
            vec![crate::model::Inline::Text(merged.title.clone())],
        )]
    } else if !prev.blocks.is_empty() && !merged.blocks.is_empty() {
        vec![Block::heading(2, Vec::new())]
    } else {
        Vec::new()
    };
    let target_node_id = prev.id;
    let at = prev.blocks.len();
    let block_shift = at + separator.len();
    let seams = SeamDelta {
        hosts: vec![HostSeams {
            host: target_node_id,
            retitle: None,
            seams: vec![Seam {
                at,
                separator,
                guest: node_id,
                guest_kind: merged.kind,
                guest_title: merged.title.clone(),
                prefix: Vec::new(),
            }],
        }],
    };

    let live_max = work.node_map().keys().map(|id| id.0).max().unwrap_or(0);
    seams.merge(work);
    work.next_node_id = Some(
        work.next_node_id
            .unwrap_or(0)
            .max(live_max.saturating_add(1))
            .max(node_id.0.saturating_add(1)),
    );
    Ok(MergeLiteraryDelta {
        target_node_id,
        block_shift,
        seams,
    })
}

/// The sibling slice holding `id` and its position there.
fn sibling_position(siblings: &[LiteraryNode], id: NodeId) -> Option<(&[LiteraryNode], usize)> {
    if let Some(pos) = siblings.iter().position(|n| n.id == id) {
        return Some((siblings, pos));
    }
    siblings
        .iter()
        .find_map(|n| sibling_position(&n.children, id))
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
/// non-heading blocks cleanly. The new chapter inherits the split node's leaf `NodeKind`.
pub fn split_literary_at_heading(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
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
    let node = work.find_node(node_id).expect("node checked");
    let (title, footnotes) =
        validate_split_at_heading(node, block_index).map_err(SplitValidationError::into_message)?;
    let footnote_prefix_blocks = usize::from(!footnotes.is_empty());
    let prefix = if footnotes.is_empty() {
        Vec::new()
    } else {
        vec![Block::Paragraph {
            content: footnotes,
            align: None,
        }]
    };
    let seams = SeamDelta {
        hosts: vec![HostSeams {
            host: node_id,
            retitle: None,
            seams: vec![Seam {
                at: block_index,
                separator: vec![node.blocks[block_index].clone()],
                guest: new_id,
                guest_kind: default_split_kind(node.kind),
                guest_title: title.clone(),
                prefix,
            }],
        }],
    };
    seams.split(work);
    work.next_node_id = Some(new_id.0.saturating_add(1));
    Ok(SplitLiteraryDelta {
        created_node_id: new_id,
        title,
        footnote_prefix_blocks,
        seams,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Inline;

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
        assert_eq!(delta.block_shift, 2);
        assert_eq!(work.tree.len(), 1);
        assert!(matches!(
            work.tree[0].blocks[1],
            Block::Heading { ref content, .. } if content.is_empty()
        ));
        assert_eq!(
            split_node_at_heading_availability(&work.tree[0], 1),
            (true, None)
        );

        // Splitting the merged seam restores the merged chapter with its own kind.
        let mut unmerged = work.clone();
        delta.seams.split(&mut unmerged);
        assert_eq!(unmerged.tree[1].kind, NodeKind::BackMatter);
        assert_eq!(unmerged.tree[1].title, "");
        assert_eq!(unmerged.tree[0].blocks.len(), 1);

        let split = split_literary_at_heading(&mut work, NodeId(1), 1)
            .expect("split back untitled chapter");
        assert_eq!(split.title, "");
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.tree[1].kind, NodeKind::FrontMatter);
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
        assert_eq!(empty_delta.block_shift, 0);
        assert_eq!(empty_prev.tree[0].blocks.len(), 1);

        // 3. A split inherits the split node's leaf NodeKind (FrontMatter).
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
