use std::collections::{HashMap, HashSet};

use crate::model::{
    AddedPagePosition, LiteraryNode, NodeId, PhysicalBook, Project, Work,
    is_auto_excluded_boilerplate,
};
use crate::warning_classify::{StructuredWarning, WarningDetail};

use super::nodes::NodeMap;
use super::{ReplaceManuscriptStageReport, SplitsMigrationStatus, push_capped};

fn migrate_volume_bindings(
    vol: &mut PhysicalBook,
    old_resolved: &HashMap<NodeId, String>,
    node_map: &NodeMap,
    drop_all: bool,
    report: &mut ReplaceManuscriptStageReport,
    migration_warnings: &mut Vec<StructuredWarning>,
) {
    let preserve_nudges = report.options.preserve_nudges;
    vol.layout.chapter_overrides.retain(|nid, ov| {
        if drop_all || !node_map.matched_leaves.contains(nid) {
            report.chapter_overrides_dropped += 1;
            return false;
        }
        if !preserve_nudges {
            ov.leading_delta_pt = 0.0;
            ov.tracking_em = 0.0;
        }
        let keep = ov.leading_delta_pt.abs() >= 1e-9
            || ov.tracking_em.abs() >= 1e-9
            || ov.drop_cap_asset.is_some();
        if keep {
            report.chapter_overrides_migrated += 1;
        } else {
            report.chapter_overrides_dropped += 1;
        }
        keep
    });

    for indices in vol.layout.keep_with_next_blocks.values() {
        report.keep_with_next_cleared = report.keep_with_next_cleared.saturating_add(indices.len());
    }
    vol.layout.keep_with_next_blocks.clear();

    let div_keys: HashSet<NodeId> = vol
        .layout
        .divider_page_assets
        .keys()
        .chain(vol.layout.divider_page_framings.keys())
        .copied()
        .collect();
    for cid in div_keys {
        if !drop_all && node_map.matched_containers.contains(&cid) {
            report.divider_overrides_migrated += 1;
        } else {
            vol.layout.divider_page_assets.remove(&cid);
            vol.layout.divider_page_framings.remove(&cid);
            report.divider_overrides_dropped += 1;
        }
    }

    vol.layout.added_pages.retain(|page| {
        let drop_page = drop_all
            || matches!(page.position, AddedPagePosition::AfterDivider { node_id } if !node_map.matched_containers.contains(&node_id));
        if drop_page {
            push_capped(&mut report.added_pages_dropped, &mut report.added_pages_dropped_omitted, page.name.clone());
            false
        } else {
            report.added_pages_preserved += 1;
            true
        }
    });

    if let crate::model::PageNumberStart::Chapter { node_id } = vol.layout.page_number_start
        && (drop_all || !node_map.matched_leaves.contains(&node_id))
    {
        vol.layout.page_number_start = crate::model::PageNumberStart::FirstChapter;
        if !drop_all {
            let chapter_title = old_resolved
                .get(&node_id)
                .cloned()
                .unwrap_or_else(|| format!("Chapter {}", node_id.0));
            migration_warnings.push(
                WarningDetail::PageNumberStartReset {
                    volume_id: vol.id,
                    chapter_title,
                }
                .into(),
            );
        }
    }
}

fn try_preserve_multi_volume(
    project: &Project,
    old_work: &Work,
    new_leaves: &[&LiteraryNode],
    node_map: &NodeMap,
    old_inc: &HashSet<NodeId>,
    default_set: &HashSet<NodeId>,
) -> Option<Vec<PhysicalBook>> {
    let old_nodes = old_work.node_map();
    let new_pos: HashMap<NodeId, usize> = new_leaves
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();
    let mut bounds: Vec<(usize, usize)> = Vec::with_capacity(project.volumes.len());
    for vol in &project.volumes {
        let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &old_nodes).ok()?;
        let pos: Vec<usize> = expanded
            .iter()
            .filter_map(|id| {
                let target = if node_map.matched_leaves.contains(id) {
                    Some(id)
                } else {
                    node_map.positional_boundary_anchors.get(id)
                }?;
                new_pos.get(target).copied()
            })
            .collect();
        let (&first, &last) = (pos.first()?, pos.last()?);
        if first > last
            || pos.iter().any(|&p| p < first || p > last)
            || bounds.last().is_some_and(|&(_, prev)| prev >= first)
        {
            return None;
        }
        bounds.push((first, last));
    }

    let mut cands = Vec::with_capacity(project.volumes.len());
    let mut prev_end = 0usize;
    for (v_idx, (vol, &(first, last))) in project.volumes.iter().zip(&bounds).enumerate() {
        let start = if v_idx == 0 { 0 } else { prev_end };
        let end = if v_idx + 1 == project.volumes.len() {
            new_leaves.len().saturating_sub(1)
        } else {
            last
        };
        prev_end = end + 1;
        let next_ids: Vec<NodeId> = new_leaves
            .iter()
            .enumerate()
            .take(end + 1)
            .skip(start)
            .filter(|&(p, leaf)| {
                if node_map.matched_leaves.contains(&leaf.id) {
                    p >= first && p <= last && old_inc.contains(&leaf.id)
                } else {
                    default_set.contains(&leaf.id)
                }
            })
            .map(|(_, leaf)| leaf.id)
            .collect();
        if next_ids.is_empty() {
            return None;
        }
        let mut cloned = vol.clone();
        cloned.node_ids = next_ids;
        cands.push(cloned);
    }
    Some(cands)
}

pub(crate) fn plan_volumes(
    project: &Project,
    old_work: &Work,
    old_resolved: &HashMap<NodeId, String>,
    incoming: &Work,
    node_map: &NodeMap,
    report: &mut ReplaceManuscriptStageReport,
) -> (Vec<PhysicalBook>, Vec<StructuredWarning>) {
    let old_inc = project.included_leaf_set(old_work);
    let new_leaves = incoming.reading_order_nodes();
    let default_ids = incoming.default_book_node_ids();
    let default_set: HashSet<NodeId> = default_ids.iter().copied().collect();

    let (splits_status, mut planned, collapsed) = if project.volumes.len() > 1 {
        if let Some(vols) = try_preserve_multi_volume(
            project,
            old_work,
            &new_leaves,
            node_map,
            &old_inc,
            &default_set,
        ) {
            (SplitsMigrationStatus::Preserved, vols, false)
        } else {
            let vol1 = project.volumes[0].clone();
            (SplitsMigrationStatus::ResetToSingleVolume, vec![vol1], true)
        }
    } else {
        (
            SplitsMigrationStatus::Preserved,
            vec![project.volumes[0].clone()],
            false,
        )
    };

    if project.volumes.len() <= 1 || collapsed {
        let preserved: Vec<NodeId> = new_leaves
            .iter()
            .filter(|leaf| {
                if node_map.matched_leaves.contains(&leaf.id) {
                    old_inc.contains(&leaf.id)
                } else {
                    default_set.contains(&leaf.id)
                }
            })
            .map(|leaf| leaf.id)
            .collect();
        planned[0].node_ids = if preserved.is_empty() {
            default_ids
        } else {
            preserved
        };
    }

    report.splits_status = splits_status;
    let mut migration_warnings = Vec::new();
    for vol in &mut planned {
        migrate_volume_bindings(
            vol,
            old_resolved,
            node_map,
            false,
            report,
            &mut migration_warnings,
        );
    }
    if collapsed {
        for extra in project.volumes.iter().skip(1) {
            migrate_volume_bindings(
                &mut extra.clone(),
                old_resolved,
                node_map,
                true,
                report,
                &mut migration_warnings,
            );
        }
    }

    let new_inc: HashSet<NodeId> = planned
        .iter()
        .flat_map(|v| v.node_ids.iter().copied())
        .collect();
    let mut reported_lost: HashSet<NodeId> = HashSet::new();
    for leaf in old_work.reading_order_nodes() {
        let boiler = is_auto_excluded_boilerplate(leaf);
        let mapped_in = node_map.matched_leaves.contains(&leaf.id) && new_inc.contains(&leaf.id);
        let lost = if !old_inc.contains(&leaf.id) && !boiler {
            mapped_in || !node_map.matched_leaves.contains(&leaf.id)
        } else {
            old_inc.contains(&leaf.id) && boiler && !mapped_in
        };
        if lost && reported_lost.insert(leaf.id) {
            push_capped(
                &mut report.lost_user_renames_or_exclusions,
                &mut report.lost_user_renames_or_exclusions_omitted,
                old_resolved
                    .get(&leaf.id)
                    .cloned()
                    .unwrap_or_else(|| leaf.title.clone()),
            );
        }
    }

    // Report matched chapters and containers whose titles differ from the incoming source
    // (for example user renames reverted when re-importing the same or updated manuscript).
    let new_nodes = incoming.node_map();
    fn record_lost_renames(
        nodes: &[LiteraryNode],
        new_nodes: &HashMap<NodeId, &LiteraryNode>,
        old_resolved: &HashMap<NodeId, String>,
        node_map: &NodeMap,
        reported_lost: &mut HashSet<NodeId>,
        report: &mut ReplaceManuscriptStageReport,
    ) {
        for node in nodes {
            let matched = (node_map.matched_leaves.contains(&node.id)
                && !node_map.positional_review_kept.contains(&node.id))
                || node_map.matched_containers.contains(&node.id);
            if matched
                && let Some(new_node) = new_nodes.get(&node.id)
                && !node.title.trim().is_empty()
                && !same_words(&node.title, &new_node.title)
                && reported_lost.insert(node.id)
            {
                push_capped(
                    &mut report.lost_user_renames_or_exclusions,
                    &mut report.lost_user_renames_or_exclusions_omitted,
                    old_resolved
                        .get(&node.id)
                        .cloned()
                        .unwrap_or_else(|| node.title.clone()),
                );
            }
            record_lost_renames(
                &node.children,
                new_nodes,
                old_resolved,
                node_map,
                reported_lost,
                report,
            );
        }
    }
    record_lost_renames(
        &old_work.tree,
        &new_nodes,
        old_resolved,
        node_map,
        &mut reported_lost,
        report,
    );
    (planned, migration_warnings)
}

/// Whether two titles hold the same words: a no-break space where the other title has a plain one
/// is not a rename. Punctuation still counts.
fn same_words(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}
