//! Chapter boundaries as reversible records.
//!
//! A merge and a split are inverses: both move one boundary between a host chapter and the
//! sibling that follows it. A [`SeamDelta`] lists those boundaries with only the blocks and
//! titles that differ between the joined and the separated tree, so the same record splits the
//! seams (a split, or undoing a merge) and joins them (a merge, or undoing a split). Undo then
//! keeps a few headings per boundary instead of a copy of the book.

use std::collections::HashMap;

use crate::model::{Block, LiteraryNode, NodeId, NodeKind, Work};

/// One boundary between `host` and the guest chapter that follows it once separated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seam {
    /// Index in the joined host where the separator starts.
    pub(crate) at: usize,
    /// Blocks only the joined host holds at the boundary: a heading consumed as the guest's
    /// title, a scene break, or a merge's synthesized heading.
    pub(crate) separator: Vec<Block>,
    pub(crate) guest: NodeId,
    pub(crate) guest_kind: NodeKind,
    pub(crate) guest_title: String,
    /// Blocks only the separated guest opens with: footnotes lifted out of a consumed heading.
    pub(crate) prefix: Vec<Block>,
}

/// A host's own title taken from its first block, with no guest created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Retitle {
    pub(crate) joined_title: String,
    pub(crate) separated_title: String,
    pub(crate) joined_head: Block,
    /// What replaces the consumed first block once separated (its footnotes), if anything.
    pub(crate) separated_head: Option<Block>,
}

/// Every boundary of one host chapter, seams in ascending `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostSeams {
    pub(crate) host: NodeId,
    pub(crate) retitle: Option<Retitle>,
    pub(crate) seams: Vec<Seam>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SeamDelta {
    pub(crate) hosts: Vec<HostSeams>,
}

impl SeamDelta {
    pub(crate) fn guest_count(&self) -> usize {
        self.hosts.iter().map(|h| h.seams.len()).sum()
    }

    /// Every block the record keeps outside the tree, for asset reference and memory checks.
    pub(crate) fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.hosts.iter().flat_map(|h| {
            h.retitle
                .iter()
                .flat_map(|r| std::iter::once(&r.joined_head).chain(&r.separated_head))
                .chain(
                    h.seams
                        .iter()
                        .flat_map(|s| s.separator.iter().chain(&s.prefix)),
                )
        })
    }

    pub(crate) fn title_bytes(&self) -> usize {
        self.hosts
            .iter()
            .map(|h| {
                h.retitle
                    .as_ref()
                    .map_or(0, |r| r.joined_title.len() + r.separated_title.len())
                    + h.seams.iter().map(|s| s.guest_title.len()).sum::<usize>()
            })
            .sum()
    }

    /// Joined tree to separated tree: cuts every host at its seams and inserts each guest
    /// right after its host, in one pass over the tree.
    pub(crate) fn split(&self, work: &mut Work) {
        let hosts: HashMap<NodeId, &HostSeams> = self.hosts.iter().map(|h| (h.host, h)).collect();
        let mut remaining = hosts.len();
        split_in(&mut work.tree, &hosts, &mut remaining);
        debug_assert_eq!(remaining, 0, "every seam host must be a live node");
        if let Some(max) = self
            .hosts
            .iter()
            .flat_map(|h| &h.seams)
            .map(|s| s.guest.0)
            .max()
        {
            let needed = max.saturating_add(1);
            if needed > work.next_node_id.unwrap_or(0) {
                work.next_node_id = Some(needed);
            }
        }
    }

    /// Separated tree to joined tree: folds every guest back into its host, in one pass.
    pub(crate) fn merge(&self, work: &mut Work) {
        let hosts: HashMap<NodeId, &HostSeams> = self.hosts.iter().map(|h| (h.host, h)).collect();
        let mut remaining = hosts.len();
        merge_in(&mut work.tree, &hosts, &mut remaining);
        debug_assert_eq!(remaining, 0, "every seam host must be a live node");
    }
}

fn split_in(
    siblings: &mut Vec<LiteraryNode>,
    hosts: &HashMap<NodeId, &HostSeams>,
    remaining: &mut usize,
) {
    if *remaining == 0 {
        return;
    }
    if siblings.iter().any(|n| hosts.contains_key(&n.id)) {
        let added: usize = siblings
            .iter()
            .filter_map(|n| hosts.get(&n.id))
            .map(|h| h.seams.len())
            .sum();
        let old = std::mem::take(siblings);
        siblings.reserve_exact(old.len() + added);
        for mut node in old {
            match hosts.get(&node.id) {
                Some(seams) => {
                    *remaining -= 1;
                    let guests = split_host(&mut node, seams);
                    siblings.push(node);
                    siblings.extend(guests);
                }
                None => siblings.push(node),
            }
        }
    }
    for node in siblings.iter_mut() {
        if !node.children.is_empty() {
            split_in(&mut node.children, hosts, remaining);
        }
    }
}

fn split_host(node: &mut LiteraryNode, host: &HostSeams) -> Vec<LiteraryNode> {
    let mut guests = Vec::with_capacity(host.seams.len());
    for seam in host.seams.iter().rev() {
        let mut tail = node.blocks.split_off(seam.at);
        debug_assert_eq!(tail.get(..seam.separator.len()), Some(&seam.separator[..]));
        tail.splice(..seam.separator.len(), seam.prefix.iter().cloned());
        guests.push(LiteraryNode {
            id: seam.guest,
            kind: seam.guest_kind,
            title: seam.guest_title.clone(),
            blocks: tail,
            children: Vec::new(),
        });
    }
    guests.reverse();
    if let Some(retitle) = &host.retitle {
        debug_assert_eq!(node.blocks.first(), Some(&retitle.joined_head));
        node.title.clone_from(&retitle.separated_title);
        match &retitle.separated_head {
            Some(head) => node.blocks[0] = head.clone(),
            None => {
                node.blocks.remove(0);
            }
        }
    }
    guests
}

fn merge_in(
    siblings: &mut Vec<LiteraryNode>,
    hosts: &HashMap<NodeId, &HostSeams>,
    remaining: &mut usize,
) {
    if *remaining == 0 {
        return;
    }
    if siblings.iter().any(|n| hosts.contains_key(&n.id)) {
        let old = std::mem::take(siblings);
        let mut iter = old.into_iter();
        while let Some(mut node) = iter.next() {
            if let Some(host) = hosts.get(&node.id) {
                *remaining -= 1;
                merge_host(&mut node, host, &mut iter);
            }
            siblings.push(node);
        }
    }
    for node in siblings.iter_mut() {
        if !node.children.is_empty() {
            merge_in(&mut node.children, hosts, remaining);
        }
    }
}

fn merge_host(
    node: &mut LiteraryNode,
    host: &HostSeams,
    following: &mut impl Iterator<Item = LiteraryNode>,
) {
    if let Some(retitle) = &host.retitle {
        node.title.clone_from(&retitle.joined_title);
        match retitle.separated_head {
            Some(_) => node.blocks[0] = retitle.joined_head.clone(),
            None => node.blocks.insert(0, retitle.joined_head.clone()),
        }
    }
    let extra: usize = host.seams.iter().map(|s| s.separator.len()).sum();
    node.blocks.reserve(extra);
    for seam in &host.seams {
        let guest = following.next().expect("a seam guest follows its host");
        debug_assert_eq!(guest.id, seam.guest);
        debug_assert_eq!(node.blocks.len(), seam.at);
        node.blocks.extend(seam.separator.iter().cloned());
        let mut blocks = guest.blocks;
        debug_assert_eq!(blocks.get(..seam.prefix.len()), Some(&seam.prefix[..]));
        node.blocks.extend(blocks.drain(seam.prefix.len()..));
    }
}
