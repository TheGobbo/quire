//! A chapter match can recover an override even after a rewrite. A range
//! or custom signature schedule belongs to the actual material in order.

use std::collections::{HashMap, HashSet};

use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::model::{AddedPagePosition, AssetId, Block, LiteraryNode, NodeId, PhysicalBook, Work};

use super::assets::AssetMigration;

fn has_selection(book: &PhysicalBook) -> bool {
    book.imposition.page_range.is_some() || book.imposition.custom_signatures.is_some()
}

enum BoundNode<'a> {
    Chapter(&'a LiteraryNode),
    Divider(NodeId, &'a str),
}

#[derive(Default)]
struct Material<'a> {
    nodes: Vec<BoundNode<'a>>,
    dividers: HashSet<NodeId>,
}

/// Compare borrowed content in binding order, including a divider only
/// where it first prints. Archived books can still name whole containers.
fn material<'a>(work: &'a Work, books: &[PhysicalBook]) -> Result<Vec<Material<'a>>, SessionError> {
    let nodes = work.node_map();
    let ancestors = work.ancestor_containers_map();
    let mut first_book = HashMap::new();
    books
        .iter()
        .map(|book| {
            let leaves = Work::expand_node_ids_with_map(&book.node_ids, &nodes)
                .map_err(SessionError::InvalidInput)?;
            let mut printed = Material::default();
            let selected = has_selection(book);
            for id in leaves {
                for &(parent, title) in ancestors[&id].iter().take(2) {
                    let owner = *first_book.entry(parent).or_insert(book.id);
                    if selected && owner == book.id && printed.dividers.insert(parent) {
                        printed.nodes.push(BoundNode::Divider(parent, title));
                    }
                }
                let node = nodes[&id];
                if !node.children.is_empty() {
                    // A bound introduction can precede a divider in this
                    // same book, or start a part continued by a later book.
                    first_book.entry(id).or_insert(book.id);
                }
                if selected {
                    printed.nodes.push(BoundNode::Chapter(node));
                }
            }
            Ok(printed)
        })
        .collect()
}

// The asset planner has already remapped renamed files with identical
// bytes. A reused path can still receive different bytes on commit.
fn same_blocks(old: &[Block], new: &[Block], changed: &HashSet<&AssetId>) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| match (a, b) {
            (Block::BlockQuote(x), Block::BlockQuote(y)) => same_blocks(x, y, changed),
            (
                Block::Image {
                    asset_id: x,
                    caption: cx,
                    ..
                },
                Block::Image {
                    asset_id: y,
                    caption: cy,
                    ..
                },
            ) => x == y && cx == cy && !changed.contains(y),
            (Block::Preformatted { content: x, .. }, Block::Preformatted { content: y, .. }) => {
                x == y
            }
            _ => a == b,
        })
}

// Only enabled inserts and artwork on pages actually bound into this book
// matter. A continued divider can leave its insert dormant in the layout.
fn extra_pages<'a>(
    book: &'a PhysicalBook,
    material: &Material<'_>,
) -> Vec<(Option<&'a str>, Option<&'a AssetId>)> {
    let layout = &book.layout;
    let mut pages = Vec::new();
    if layout.include_title_page {
        pages.push((None, layout.title_page_asset.as_ref()));
    }
    for node in &material.nodes {
        if let BoundNode::Divider(id, _) = node {
            pages.push((None, layout.divider_page_assets.get(id)));
        }
    }
    for page in &layout.added_pages {
        if page.enabled
            && !matches!(page.position, AddedPagePosition::AfterDivider { node_id } if !material.dividers.contains(&node_id))
        {
            pages.push((Some(page.id.as_str()), page.asset_id.as_ref()));
        }
    }
    if layout.include_end_page {
        pages.push((None, layout.end_page_asset.as_ref()));
    }
    pages
}

pub(super) fn reset_changed_selections(
    old_work: &Work,
    previous: &[PhysicalBook],
    incoming: &Work,
    planned: &mut [PhysicalBook],
    assets: &AssetMigration,
) -> Result<Vec<StructuredWarning>, SessionError> {
    if !planned.iter().any(has_selection) {
        return Ok(Vec::new());
    }
    // A collapsed job inherits the first book's layout. Pages from a
    // discarded book do not carry their old positions into that layout.
    let previous = &previous[..planned.len()];
    let old = material(old_work, previous)?;
    let new = material(incoming, planned)?;
    let changed: HashSet<_> = assets
        .overwrite_assets
        .iter()
        .chain(&assets.new_assets)
        .map(|(id, _)| id)
        .collect();
    let mut warnings = Vec::new();
    for (i, book) in planned.iter_mut().enumerate() {
        if !has_selection(book) {
            continue;
        }
        let same_nodes = old[i].nodes.len() == new[i].nodes.len()
            && old[i]
                .nodes
                .iter()
                .zip(&new[i].nodes)
                .all(|(a, b)| match (a, b) {
                    (BoundNode::Chapter(a), BoundNode::Chapter(b)) => {
                        a.kind == b.kind
                            && a.title == b.title
                            && same_blocks(&a.blocks, &b.blocks, &changed)
                    }
                    (BoundNode::Divider(_, a), BoundNode::Divider(_, b)) => a == b,
                    _ => false,
                });
        let after = extra_pages(book, &new[i]);
        let same_pages = after
            .iter()
            .all(|(_, id)| id.is_none_or(|id| !changed.contains(id)))
            && extra_pages(&previous[i], &old[i])
                .into_iter()
                .map(|(page, asset)| {
                    (
                        page,
                        asset.map(|id| assets.promoted_chrome_map.get(id).unwrap_or(id)),
                    )
                })
                .eq(after);
        if !same_nodes || !same_pages {
            warnings.extend(crate::impose::reset_book_selection(book));
        }
    }
    Ok(warnings)
}
