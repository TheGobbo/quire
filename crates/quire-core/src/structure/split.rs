//! Splitting chapters at chosen blocks (`DA-09`).
//!
//! One validator decides whether a block can start a chapter. `SplitAt`, the per-block
//! availability the Text view reads, and `FindChapterBreaks` candidates all ask it, so a block
//! the UI or an agent is offered always splits.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::{ErrorReason, RangeViolation};
use crate::importer::outline::split_heading_title_and_footnotes;
use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};
use crate::policy::{MAX_IMPORT_NODES, MAX_SPLIT_CANDIDATES, MAX_TITLE_CHARS};
use crate::structure::chapter_breaks::title_exceeds;
use crate::structure::relocation::BlockRelocation;
use crate::structure::seams::{HostSeams, Retitle, Seam, SeamDelta};

/// One block at which to start a chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SplitPoint {
    pub node_id: NodeId,
    pub block_index: usize,
    /// `false`: the block becomes the new chapter's title (a heading or short paragraph) or is
    /// dropped (a scene break, giving an untitled chapter). `true`: the block stays as the first
    /// block of an untitled chapter that starts there.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub keep_block: bool,
}

impl SplitPoint {
    /// A point that takes its block as the new chapter's title.
    pub fn title(node_id: NodeId, block_index: usize) -> Self {
        Self {
            node_id,
            block_index,
            keep_block: false,
        }
    }
}

/// Why a block cannot start a chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SplitChapterUnavailableReason {
    /// The block's text is longer than a chapter title may be.
    TitleTooLong,
    /// A chapter would be left with no blocks.
    EmptyChapter,
    /// The block opens its chapter, so nothing would come before the new one, and it holds no
    /// title to rename the chapter with.
    AtChapterStart,
}

/// What a split point does with its block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PointShape {
    /// The block becomes the title (possibly empty); its notes open the new chapter.
    Title {
        title: String,
        footnotes: Vec<Inline>,
    },
    /// A scene break is dropped; the new chapter is untitled.
    SceneBreak,
    /// The block opens an untitled chapter.
    Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointError {
    Container,
    OutOfRange { len: usize },
    NotABoundary,
    Unavailable(SplitChapterUnavailableReason),
}

/// Decides whether `block_index` of `node` can start a chapter whose text runs up to `end`
/// (the next split point in the node, or its length). No split leaves a chapter without blocks.
pub(crate) fn validate_point(
    node: &LiteraryNode,
    block_index: usize,
    keep_block: bool,
    end: usize,
) -> Result<PointShape, PointError> {
    use SplitChapterUnavailableReason as Reason;
    if !node.children.is_empty() {
        return Err(PointError::Container);
    }
    let block = node.blocks.get(block_index).ok_or(PointError::OutOfRange {
        len: node.blocks.len(),
    })?;
    let following = end.saturating_sub(block_index + 1);
    if keep_block {
        return if block_index == 0 {
            Err(PointError::Unavailable(Reason::AtChapterStart))
        } else {
            Ok(PointShape::Keep)
        };
    }
    match block {
        Block::Heading { content, .. } | Block::Paragraph { content, .. } => {
            if title_exceeds(content, MAX_TITLE_CHARS) {
                return Err(PointError::Unavailable(Reason::TitleTooLong));
            }
            let (title, footnotes) = split_heading_title_and_footnotes(content);
            if title.chars().count() > MAX_TITLE_CHARS {
                return Err(PointError::Unavailable(Reason::TitleTooLong));
            }
            // Renaming a chapter to nothing would only erase its title.
            if block_index == 0 && title.trim().is_empty() {
                return Err(PointError::Unavailable(Reason::AtChapterStart));
            }
            if following + usize::from(!footnotes.is_empty()) == 0 {
                return Err(PointError::Unavailable(Reason::EmptyChapter));
            }
            Ok(PointShape::Title { title, footnotes })
        }
        Block::SceneBreak if block_index == 0 => {
            Err(PointError::Unavailable(Reason::AtChapterStart))
        }
        Block::SceneBreak if following == 0 => Err(PointError::Unavailable(Reason::EmptyChapter)),
        Block::SceneBreak => Ok(PointShape::SceneBreak),
        _ => Err(PointError::NotABoundary),
    }
}

/// Whether a block can start a chapter as a title point on its own, as the Text view shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SplitAvailability {
    pub(crate) can_split: bool,
    /// Why not, when the block could otherwise start one. A paragraph too long to be a title is
    /// ordinary prose, so it carries no reason.
    pub(crate) reason: Option<SplitChapterUnavailableReason>,
    /// The split renames the chapter from its own first block.
    pub(crate) retitles: bool,
    /// The block can stay as the first block of an untitled chapter (`keep_block: true`).
    pub(crate) keeps: bool,
}

pub(crate) fn split_point_availability(
    node: &LiteraryNode,
    block_index: usize,
) -> SplitAvailability {
    let (can_split, reason) = match validate_point(node, block_index, false, node.blocks.len()) {
        Ok(_) => (true, None),
        Err(PointError::Unavailable(SplitChapterUnavailableReason::TitleTooLong))
            if matches!(node.blocks[block_index], Block::Paragraph { .. }) =>
        {
            (false, None)
        }
        Err(PointError::Unavailable(reason)) => (false, Some(reason)),
        Err(_) => (false, None),
    };
    SplitAvailability {
        can_split,
        reason,
        retitles: can_split && block_index == 0,
        keeps: validate_point(node, block_index, true, node.blocks.len()).is_ok(),
    }
}

pub(crate) fn default_split_kind(parent_kind: NodeKind) -> NodeKind {
    match parent_kind {
        NodeKind::FrontMatter | NodeKind::Chapter | NodeKind::BackMatter => parent_kind,
        NodeKind::Part | NodeKind::Volume | NodeKind::Book => NodeKind::Chapter,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SplitError {
    NodeNotFound(NodeId),
    Invalid(String),
    /// A pattern the regular expression engine refuses, with its one-line cause.
    InvalidPattern(String),
    /// A count or length outside its bounds.
    OutOfRange(RangeViolation),
    /// Invalid input with a typed cause adapters phrase on their own.
    Rejected {
        reason: ErrorReason,
        message: String,
    },
}

impl SplitError {
    pub(crate) fn out_of_range(field: &str, min: usize, max: usize, got: usize) -> Self {
        Self::OutOfRange(RangeViolation {
            field: field.into(),
            min: min as f64,
            max: max as f64,
            unit: None,
            got: got as f64,
        })
    }

    pub(crate) fn into_message(self) -> String {
        match self {
            Self::NodeNotFound(id) => format!("node {} not found", id.0),
            Self::Invalid(message) | Self::Rejected { message, .. } => message,
            Self::InvalidPattern(cause) => crate::error::format_error_chain(
                &crate::error::SessionError::InvalidPattern(crate::error::PatternFault(cause)),
            ),
            Self::OutOfRange(range) => range.to_string(),
        }
    }
}

/// Refuses the point at `index` of the request. The point's position names it; its node and
/// block are the caller's own input.
fn point_error(index: usize, error: PointError) -> SplitError {
    use SplitChapterUnavailableReason as Unavailable;
    let (reason, cause) = match error {
        PointError::Container => (
            ErrorReason::SplitNotChapter,
            "names a part, volume, or book, not a chapter".to_owned(),
        ),
        PointError::OutOfRange { len } => (
            ErrorReason::SplitBlockOutOfRange,
            format!("the block index is past its chapter's {len} block(s)"),
        ),
        PointError::NotABoundary => (
            ErrorReason::SplitNotBoundary,
            "only a heading, paragraph, or scene break can start a chapter unless keep_block is true"
                .to_owned(),
        ),
        PointError::Unavailable(Unavailable::TitleTooLong) => (
            ErrorReason::SplitTitleTooLong,
            format!("block text exceeds the {MAX_TITLE_CHARS}-character chapter title limit"),
        ),
        PointError::Unavailable(Unavailable::EmptyChapter) => (
            ErrorReason::SplitEmptyChapter,
            "the split would leave a chapter with no blocks".to_owned(),
        ),
        PointError::Unavailable(Unavailable::AtChapterStart) => (
            ErrorReason::SplitAtChapterStart,
            "the block already opens its chapter".to_owned(),
        ),
    };
    SplitError::Rejected {
        reason,
        message: format!("split point {index}: {cause}"),
    }
}

/// Outcome of a split at one or more points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitLiteraryDelta {
    /// New chapters in reading order.
    pub created_node_ids: Vec<NodeId>,
    /// Chapters that took a new title from their own first block.
    pub retitled_node_ids: Vec<NodeId>,
    /// Each split chapter in reading order with the chapters cut from it, in order.
    pub hosts: Vec<(NodeId, Vec<NodeId>)>,
    /// The new boundaries; merging them restores the split chapters exactly.
    pub(crate) seams: SeamDelta,
    /// Where each block of the split chapters now lives.
    pub(crate) relocation: BlockRelocation,
}

/// Validates every point before anything changes, then describes the whole split. New node IDs
/// start at or above `min_next_id`, the work's high-water mark, and one past its largest ID.
pub(crate) fn plan_split(
    work: &Work,
    points: &[SplitPoint],
    min_next_id: u32,
) -> Result<SplitLiteraryDelta, SplitError> {
    if points.is_empty() || points.len() > MAX_SPLIT_CANDIDATES {
        return Err(SplitError::out_of_range(
            "points",
            1,
            MAX_SPLIT_CANDIDATES,
            points.len(),
        ));
    }
    let mut seen = HashSet::with_capacity(points.len());
    let mut by_node: HashMap<NodeId, Vec<usize>> = HashMap::new();
    for (i, point) in points.iter().enumerate() {
        if !seen.insert((point.node_id, point.block_index)) {
            return Err(SplitError::Rejected {
                reason: ErrorReason::SplitPointRepeated,
                message: format!("split point {i} repeats an earlier point's block"),
            });
        }
        by_node.entry(point.node_id).or_default().push(i);
    }

    // One walk in reading order finds every host and counts the live nodes.
    let mut hosts: Vec<(&LiteraryNode, Vec<usize>)> = Vec::with_capacity(by_node.len());
    let mut live_nodes = 0usize;
    let mut live_max = 0u32;
    visit_preorder(&work.tree, &mut |node| {
        live_nodes += 1;
        live_max = live_max.max(node.id.0);
        if let Some(indices) = by_node.remove(&node.id) {
            hosts.push((node, indices));
        }
    });
    if let Some(&missing) = by_node.keys().min_by_key(|id| id.0) {
        return Err(SplitError::NodeNotFound(missing));
    }

    let mut shapes = Vec::with_capacity(hosts.len());
    let mut created = 0usize;
    for (node, indices) in &mut hosts {
        indices.sort_unstable_by_key(|&i| points[i].block_index);
        let mut planned = Vec::with_capacity(indices.len());
        for (j, &i) in indices.iter().enumerate() {
            let point = &points[i];
            let end = indices
                .get(j + 1)
                .map_or(node.blocks.len(), |&next| points[next].block_index);
            let shape = validate_point(node, point.block_index, point.keep_block, end)
                .map_err(|e| point_error(i, e))?;
            let retitles = point.block_index == 0 && matches!(shape, PointShape::Title { .. });
            created += usize::from(!retitles);
            planned.push((point.block_index, shape));
        }
        shapes.push(planned);
    }
    if live_nodes.saturating_add(created) > MAX_IMPORT_NODES {
        return Err(SplitError::Invalid(format!(
            "split would raise the book to {} sections/chapters (maximum {MAX_IMPORT_NODES})",
            live_nodes + created
        )));
    }
    let first_id = work
        .next_node_id
        .unwrap_or(0)
        .max(live_max.saturating_add(1))
        .max(min_next_id);
    if u64::from(first_id) + created as u64 >= u64::from(u32::MAX) {
        return Err(SplitError::Invalid("node ID space exhausted".into()));
    }

    let mut next_id = first_id;
    let mut delta = SplitLiteraryDelta {
        created_node_ids: Vec::with_capacity(created),
        retitled_node_ids: Vec::new(),
        hosts: Vec::with_capacity(hosts.len()),
        seams: SeamDelta {
            hosts: Vec::with_capacity(hosts.len()),
        },
        relocation: BlockRelocation::default(),
    };
    for ((node, _), planned) in hosts.iter().zip(shapes) {
        let host = node.id;
        let guest_kind = default_split_kind(node.kind);
        let mut retitle = None;
        let mut seams = Vec::with_capacity(planned.len());
        let mut guests = Vec::with_capacity(planned.len());
        for (block_index, shape) in planned {
            let block = &node.blocks[block_index];
            let (title, separator, prefix) = match shape {
                PointShape::Title { title, footnotes } => {
                    let notes = (!footnotes.is_empty()).then_some(Block::Paragraph {
                        content: footnotes,
                        align: None,
                    });
                    if block_index == 0 {
                        delta.relocation.push_run(host, 0, None);
                        delta.relocation.push_run(
                            host,
                            1,
                            Some((host, usize::from(notes.is_some()))),
                        );
                        retitle = Some(Retitle {
                            joined_title: node.title.clone(),
                            separated_title: title,
                            joined_head: block.clone(),
                            separated_head: notes,
                        });
                        delta.retitled_node_ids.push(host);
                        continue;
                    }
                    (title, vec![block.clone()], notes.into_iter().collect())
                }
                PointShape::SceneBreak => (String::new(), vec![Block::SceneBreak], Vec::new()),
                PointShape::Keep => (String::new(), Vec::new(), Vec::new()),
            };
            let guest = NodeId(next_id);
            next_id += 1;
            if seams.is_empty() && retitle.is_none() {
                delta.relocation.push_run(host, 0, Some((host, 0)));
            }
            delta.relocation.push_run(host, block_index, None);
            delta.relocation.push_run(
                host,
                block_index + separator.len(),
                Some((guest, prefix.len())),
            );
            seams.push(Seam {
                at: block_index,
                separator,
                guest,
                guest_kind,
                guest_title: title,
                prefix,
            });
            guests.push(guest);
        }
        delta.created_node_ids.extend(&guests);
        delta.hosts.push((host, guests));
        delta.seams.hosts.push(HostSeams {
            host,
            retitle,
            seams,
        });
    }
    Ok(delta)
}

/// Splits chapters at `points` in one pass (`DA-09`): validates every point first, then cuts
/// each chapter once. A title point at a chapter's first block renames that chapter instead of
/// creating an empty one. New chapters take their source's leaf `NodeKind`.
pub fn split_literary_at(
    work: &mut Work,
    points: &[SplitPoint],
) -> Result<SplitLiteraryDelta, String> {
    let delta = plan_split(work, points, 0).map_err(SplitError::into_message)?;
    apply_split(work, &delta);
    Ok(delta)
}

/// Cutting the seams also raises `next_node_id` past every new chapter.
pub(crate) fn apply_split(work: &mut Work, delta: &SplitLiteraryDelta) {
    delta.seams.split(work);
}

/// Words in each block, as prefix sums, so any run of blocks counts in O(1).
pub(crate) fn block_word_prefix(blocks: &[Block]) -> Vec<usize> {
    let mut sums = Vec::with_capacity(blocks.len() + 1);
    sums.push(0);
    let mut total = 0;
    for block in blocks {
        total += block.word_count();
        sums.push(total);
    }
    sums
}

fn visit_preorder<'a>(nodes: &'a [LiteraryNode], f: &mut impl FnMut(&'a LiteraryNode)) {
    for node in nodes {
        f(node);
        visit_preorder(&node.children, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<Inline> {
        vec![Inline::Text(s.into())]
    }

    fn chapter(id: u32, title: &str, blocks: Vec<Block>) -> LiteraryNode {
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks,
            children: Vec::new(),
        }
    }

    #[test]
    fn availability_reports_typed_reasons_for_headings_and_scene_breaks_but_not_prose() {
        use SplitChapterUnavailableReason as Reason;
        let long_title = "T".repeat(MAX_TITLE_CHARS + 1);
        let node = chapter(
            1,
            "",
            vec![
                // An empty opening block has no title to rename the chapter with.
                Block::heading(2, vec![]),
                Block::paragraph(text("Body")),
                Block::heading(2, text(&long_title)),
                Block::heading(2, text("Valid Heading")),
                Block::SceneBreak,
                Block::paragraph(text("After")),
                Block::paragraph(text(&long_title)),
                Block::list(false, vec![text("item")]),
                Block::heading(2, text("Trailing")),
            ],
        );
        let got: Vec<_> = (0..node.blocks.len())
            .map(|i| {
                let a = split_point_availability(&node, i);
                (a.can_split, a.reason, a.retitles)
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (false, Some(Reason::AtChapterStart), false),
                (true, None, false),
                (false, Some(Reason::TitleTooLong), false),
                (true, None, false),
                (true, None, false),
                (true, None, false),
                // Prose too long to be a title is not a split candidate worth explaining.
                (false, None, false),
                (false, None, false),
                (false, Some(Reason::EmptyChapter), false),
            ]
        );
        // Any block after the first, of any kind, can stay to open an untitled chapter, exactly
        // when a split that keeps it succeeds.
        let work = Work {
            tree: vec![node.clone()],
            ..Work::default()
        };
        for i in 0..node.blocks.len() {
            let keeps = split_point_availability(&node, i).keeps;
            let point = SplitPoint {
                keep_block: true,
                ..SplitPoint::title(node.id, i)
            };
            assert_eq!(keeps, i > 0, "block {i}");
            assert_eq!(keeps, plan_split(&work, &[point], 0).is_ok(), "block {i}");
        }
        let opens = chapter(2, "", vec![Block::SceneBreak, Block::paragraph(text("x"))]);
        let at_start = split_point_availability(&opens, 0);
        assert_eq!(
            (at_start.can_split, at_start.reason),
            (false, Some(Reason::AtChapterStart))
        );
        let titled = chapter(
            3,
            "",
            vec![
                Block::heading(1, text("Chapter One")),
                Block::paragraph(text("x")),
            ],
        );
        let renames = split_point_availability(&titled, 0);
        assert!(renames.can_split && renames.retitles);
    }

    #[test]
    fn a_title_point_at_the_first_block_renames_the_chapter_and_keeps_its_notes() {
        let mut work = Work {
            tree: vec![chapter(
                1,
                "Untitled scan",
                vec![
                    Block::heading(
                        1,
                        vec![
                            Inline::Text("Chapter One".into()),
                            Inline::Footnote(text("A note.")),
                        ],
                    ),
                    Block::paragraph(text("Body.")),
                ],
            )],
            ..Work::default()
        };
        let delta = split_literary_at(&mut work, &[SplitPoint::title(NodeId(1), 0)]).unwrap();
        assert!(delta.created_node_ids.is_empty());
        assert_eq!(delta.retitled_node_ids, vec![NodeId(1)]);
        assert_eq!(work.tree.len(), 1);
        assert_eq!(work.tree[0].title, "Chapter One");
        assert_eq!(work.tree[0].blocks.len(), 2);
        assert!(matches!(
            &work.tree[0].blocks[0],
            Block::Paragraph { content, .. } if matches!(content[0], Inline::Footnote(_))
        ));
    }

    #[test]
    fn a_split_takes_the_split_nodes_leaf_kind_and_keep_points_start_untitled_chapters() {
        let mut fm = Work {
            tree: vec![LiteraryNode {
                kind: NodeKind::FrontMatter,
                ..chapter(
                    1,
                    "Foreword",
                    vec![
                        Block::paragraph(text("First.")),
                        Block::heading(2, text("Acknowledgments")),
                        Block::paragraph(text("Thanks.")),
                        Block::paragraph(text("More thanks.")),
                    ],
                )
            }],
            ..Work::default()
        };
        let delta = split_literary_at(
            &mut fm,
            &[
                SplitPoint::title(NodeId(1), 1),
                SplitPoint {
                    keep_block: true,
                    ..SplitPoint::title(NodeId(1), 3)
                },
            ],
        )
        .unwrap();
        assert_eq!(delta.created_node_ids, vec![NodeId(2), NodeId(3)]);
        let titles: Vec<_> = fm
            .tree
            .iter()
            .map(|n| (n.kind, n.title.as_str(), n.blocks.len()))
            .collect();
        assert_eq!(
            titles,
            vec![
                (NodeKind::FrontMatter, "Foreword", 1),
                (NodeKind::FrontMatter, "Acknowledgments", 1),
                (NodeKind::FrontMatter, "", 1),
            ]
        );
    }

    #[test]
    fn every_point_is_validated_before_the_tree_changes() {
        let work = Work {
            tree: vec![chapter(
                1,
                "One",
                vec![
                    Block::paragraph(text("a")),
                    Block::heading(2, text("Two")),
                    Block::heading(2, text("Three")),
                    Block::paragraph(text("b")),
                ],
            )],
            ..Work::default()
        };
        let cases: [(&[SplitPoint], &str); 5] = [
            (&[], "between 1 and"),
            (
                &[
                    SplitPoint::title(NodeId(1), 1),
                    SplitPoint::title(NodeId(1), 1),
                ],
                "repeats",
            ),
            (
                &[
                    SplitPoint::title(NodeId(1), 1),
                    SplitPoint::title(NodeId(1), 2),
                ],
                "no blocks",
            ),
            (
                &[SplitPoint::title(NodeId(1), 9)],
                "past its chapter's 4 block(s)",
            ),
            (
                &[SplitPoint {
                    keep_block: true,
                    ..SplitPoint::title(NodeId(1), 0)
                }],
                "already opens",
            ),
        ];
        for (points, expected) in cases {
            let mut copy = work.clone();
            let err = split_literary_at(&mut copy, points).unwrap_err();
            assert!(err.contains(expected), "{points:?}: {err}");
            assert_eq!(copy.tree[0].blocks.len(), 4);
            assert_eq!(copy.tree.len(), 1);
        }
        assert_eq!(
            plan_split(&work, &[SplitPoint::title(NodeId(7), 0)], 0).unwrap_err(),
            SplitError::NodeNotFound(NodeId(7))
        );
    }
}
