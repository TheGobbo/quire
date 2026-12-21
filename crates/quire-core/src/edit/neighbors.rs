//! The chapters on either side of a shown chapter, and the seams between them.

use std::collections::{BTreeMap, HashMap};

use super::{ChapterNeighbor, ChapterSeamKind, ChapterView};
use crate::model::{
    AssetId, Block, Caption, ImageSpec, LiteraryNode, NodeId, PhysicalBook, Work,
    image_source_caption,
};
use crate::structure::can_merge_with_previous;
use unicode_normalization::char::is_combining_mark;

/// Two or three lines of fringe text at reading width: enough to carry the sentence that
/// crosses the seam, short enough that a chapter read never ships a neighbor's whole paragraph.
const NEIGHBOR_EXCERPT_CHARS: usize = 220;

/// A word-boundary cut that would keep fewer characters than this cuts on a character instead,
/// so a long run without spaces (CJK) is not shrunk to the one word beside it.
const MIN_WORD_CUT_CHARS: usize = NEIGHBOR_EXCERPT_CHARS / 2;

struct Entry<'a> {
    node: &'a LiteraryNode,
    parent: Option<NodeId>,
}

#[derive(Default)]
struct Walk<'a> {
    total: usize,
    position: usize,
    prev: Option<Entry<'a>>,
    current: Option<Entry<'a>>,
    prev_sibling: Option<&'a LiteraryNode>,
    next: Option<Entry<'a>>,
}

/// Count in Work::reading_order_nodes order. A group can have its own introduction.
fn visit<'a>(
    nodes: &'a [LiteraryNode],
    parent: Option<NodeId>,
    target: NodeId,
    walk: &mut Walk<'a>,
) {
    for (idx, node) in nodes.iter().enumerate() {
        if !node.blocks.is_empty() || node.children.is_empty() {
            walk.total += 1;
            let entry = Entry { node, parent };
            if node.id == target {
                walk.current = Some(entry);
                walk.position = walk.total;
                walk.prev_sibling = idx.checked_sub(1).map(|i| &nodes[i]);
            } else if walk.current.is_none() {
                walk.prev = Some(entry);
            } else if walk.next.is_none() {
                walk.next = Some(entry);
            }
        }
        visit(&node.children, Some(node.id), target, walk);
    }
}

pub(crate) fn chapter_neighbors(
    work: &Work,
    volumes: &[PhysicalBook],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    view: &mut ChapterView,
) {
    let mut walk = Walk::default();
    visit(&work.tree, None, view.node_id, &mut walk);
    let Some(current) = walk.current else { return };
    view.chapter_position = Some(walk.position);
    view.total_chapters = Some(walk.total);
    if walk.total == 1 {
        return;
    }
    let owners = work.owner_volume_indices(volumes);
    view.prev_neighbor = walk.prev.map(|prev| ChapterNeighbor {
        node_id: prev.node.id,
        title: prev.node.title.clone(),
        display_title: None,
        excerpt: seam_text(prev.node, image_overrides, true).map(|t| tail_excerpt(&t)),
        seam_kind: seam_kind(&prev, &current, &owners),
        can_merge_up: can_merge_with_previous(current.node, walk.prev_sibling, &owners),
    });
    view.next_neighbor = walk.next.map(|next| ChapterNeighbor {
        node_id: next.node.id,
        title: next.node.title.clone(),
        display_title: None,
        excerpt: seam_text(next.node, image_overrides, false).map(|t| head_excerpt(&t)),
        seam_kind: seam_kind(&current, &next, &owners),
        can_merge_up: false,
    });
}

fn seam_kind(before: &Entry, after: &Entry, owners: &HashMap<NodeId, usize>) -> ChapterSeamKind {
    match (owners.get(&before.node.id), owners.get(&after.node.id)) {
        (Some(a), Some(b)) if a != b => ChapterSeamKind::Book,
        _ if before.parent != after.parent => ChapterSeamKind::Part,
        _ => ChapterSeamKind::Chapter,
    }
}

/// The collapsed text of the block nearest the seam that has any: the last such block when
/// `from_end`, else the first.
fn seam_text(
    node: &LiteraryNode,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    from_end: bool,
) -> Option<String> {
    let text_at = |idx: usize| {
        let mut path = vec![idx];
        let text = block_text(node.id, &mut path, &node.blocks, overrides);
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!collapsed.is_empty()).then_some(collapsed)
    };
    if from_end {
        (0..node.blocks.len()).rev().find_map(text_at)
    } else {
        (0..node.blocks.len()).find_map(text_at)
    }
}

/// The reader-visible text of the block at the end of `path` within `siblings`. Scene breaks
/// carry none, and an image only its resolved text caption.
fn block_text(
    node_id: NodeId,
    path: &mut Vec<usize>,
    siblings: &[Block],
    overrides: &BTreeMap<AssetId, ImageSpec>,
) -> String {
    let idx = *path.last().expect("block path is never empty");
    match &siblings[idx] {
        Block::SceneBreak => String::new(),
        Block::Image { asset_id, .. } => {
            let spec = overrides.get(asset_id).unwrap_or(ImageSpec::default_ref());
            let key = ImageSpec::occurrence_key_path(node_id, path);
            match spec.resolve_caption_for_key(&key, image_source_caption(siblings, idx)) {
                Some(Caption::Text(text)) => text.to_string(),
                _ => String::new(),
            }
        }
        Block::BlockQuote(children) => {
            let mut text = String::new();
            for child in 0..children.len() {
                path.push(child);
                text.push(' ');
                text.push_str(&block_text(node_id, path, children, overrides));
                path.pop();
            }
            text
        }
        block => block.plain_text(),
    }
}

/// The first `NEIGHBOR_EXCERPT_CHARS` characters of `text`, cut back to a word boundary and
/// closed with an ellipsis. Shorter text comes back whole.
fn head_excerpt(text: &str) -> String {
    let Some((cut, _)) = text.char_indices().nth(NEIGHBOR_EXCERPT_CHARS) else {
        return text.to_string();
    };
    // Drop the incomplete base and its marks when the cut falls inside a cluster.
    let mut head = &text[..cut];
    if text[cut..].starts_with(is_combining_mark) {
        head = head.trim_end_matches(is_combining_mark);
        head = &head[..head.char_indices().next_back().map_or(0, |(i, _)| i)];
    }
    let head = if text[cut..].starts_with(' ') {
        head
    } else {
        match head.rfind(' ') {
            Some(space) if head[..space].chars().count() >= MIN_WORD_CUT_CHARS => &head[..space],
            _ => head,
        }
    };
    format!("{}…", head.trim_end())
}

/// The last `NEIGHBOR_EXCERPT_CHARS` characters of `text`, cut forward to a word boundary and
/// opened with an ellipsis. Shorter text comes back whole.
fn tail_excerpt(text: &str) -> String {
    let count = text.chars().count();
    if count <= NEIGHBOR_EXCERPT_CHARS {
        return text.to_string();
    }
    let (start, _) = text
        .char_indices()
        .nth(count - NEIGHBOR_EXCERPT_CHARS)
        .expect("text is longer than the limit");
    let tail = text[start..].trim_start_matches(is_combining_mark);
    let tail = if text[..start].ends_with(' ') {
        tail
    } else {
        match tail.find(' ') {
            Some(space) if tail[space + 1..].chars().count() >= MIN_WORD_CUT_CHARS => {
                &tail[space + 1..]
            }
            _ => tail,
        }
    };
    format!("…{}", tail.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: usize = NEIGHBOR_EXCERPT_CHARS;

    #[test]
    fn cuts_keep_combining_marks_with_their_base() {
        let cluster = "a\u{301}\u{327}";
        let run = cluster.repeat(LIMIT);
        let whole = cluster.repeat(LIMIT / 3);
        assert_eq!(head_excerpt(&run), format!("{whole}…"));
        assert_eq!(tail_excerpt(&run), format!("…{whole}"));
    }

    fn long_prose() -> String {
        (1..=80)
            .map(|i| format!("word{i}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn text_within_the_limit_is_returned_whole() {
        let exact = "a".repeat(LIMIT);
        for text in ["A short closing line.", exact.as_str()] {
            assert_eq!(head_excerpt(text), text);
            assert_eq!(tail_excerpt(text), text);
        }
    }

    #[test]
    fn head_excerpt_keeps_whole_leading_words_and_closes_with_an_ellipsis() {
        let text = long_prose();
        let excerpt = head_excerpt(&text);
        let body = excerpt.strip_suffix('…').expect("ends with an ellipsis");
        assert!(excerpt.chars().count() <= LIMIT + 1);
        assert!(text.starts_with(body));
        assert!(
            text[body.len()..].starts_with(' '),
            "cut on a word boundary: {body:?}"
        );
    }

    #[test]
    fn tail_excerpt_keeps_whole_trailing_words_and_opens_with_an_ellipsis() {
        let text = long_prose();
        let excerpt = tail_excerpt(&text);
        let body = excerpt.strip_prefix('…').expect("starts with an ellipsis");
        assert!(excerpt.chars().count() <= LIMIT + 1);
        assert!(text.ends_with(body));
        assert!(
            text[..text.len() - body.len()].ends_with(' '),
            "cut on a word boundary: {body:?}"
        );
    }

    #[test]
    fn multibyte_text_is_cut_on_char_boundaries_within_the_bound() {
        let accented = "ação não é só coração ".repeat(30);
        let accented = accented.trim_end();
        let cjk = "漢字かな交じり文".repeat(60);
        let mixed = format!("{} {cjk}", "palavra");
        for text in [accented, cjk.as_str(), mixed.as_str()] {
            let head = head_excerpt(text);
            let tail = tail_excerpt(text);
            for excerpt in [&head, &tail] {
                assert!(excerpt.chars().count() <= LIMIT + 1, "{excerpt}");
            }
            assert!(text.starts_with(head.strip_suffix('…').unwrap()));
            assert!(text.ends_with(tail.strip_prefix('…').unwrap()));
        }
        // A run without spaces keeps the full limit instead of shrinking to the word beside it.
        assert_eq!(head_excerpt(&cjk).chars().count(), LIMIT + 1);
        assert_eq!(tail_excerpt(&mixed).chars().count(), LIMIT + 1);
        assert!(head_excerpt(&mixed).chars().count() > MIN_WORD_CUT_CHARS);
    }
}
