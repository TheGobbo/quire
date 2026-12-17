use std::collections::{BTreeMap, HashMap};

use crate::importer::postprocess::normalize_heading_compare;
use crate::model::{
    AssetId, Block, ImageSpec, LiteraryNode, NodeId, Project, Work, image_source_caption,
};
use crate::policy::MAX_REPLACE_REVIEW_ROWS;
use crate::sha256::sha256_bytes;

use super::assets::AssetMigration;
use super::nodes::NodeMap;
use super::{
    Bijection, ReplaceManuscriptStageReport, ReplaceMatchDecision, ReplaceMatchEvidence,
    ReplaceMatchReviewKind, ReplaceMatchReviewRow, block_prose_text, display_basename,
    push_capped_limit, row_digest8, truncate_snippet,
};

type AnchorDigest = [u8; 32];

struct OccurrenceInfo {
    key: String,
    ordinal: usize,
    caption: Option<String>,
    prev_anchor: Option<AnchorDigest>,
    next_anchor: Option<AnchorDigest>,
    context: Option<String>,
}

fn block_anchor(block: &Block) -> (Option<AnchorDigest>, Option<String>) {
    if matches!(block, Block::Image { .. } | Block::SceneBreak) {
        return (None, None);
    }
    let plain = block_prose_text(block);
    let norm = normalize_heading_compare(&plain);
    if norm.is_empty() {
        (None, None)
    } else {
        (
            Some(sha256_bytes(norm.as_bytes())),
            truncate_snippet(&plain, 78),
        )
    }
}

fn collect_occurrences(
    nodes: &[LiteraryNode],
    out: &mut HashMap<(NodeId, AssetId), Vec<OccurrenceInfo>>,
) {
    fn walk(
        nid: NodeId,
        path: &mut Vec<usize>,
        blocks: &[Block],
        out: &mut HashMap<(NodeId, AssetId), Vec<OccurrenceInfo>>,
    ) {
        for (idx, block) in blocks.iter().enumerate() {
            path.push(idx);
            match block {
                Block::Image { asset_id, .. } => {
                    let caption = image_source_caption(blocks, idx)
                        .map(|c| normalize_heading_compare(&c.plain_text()))
                        .filter(|s| !s.is_empty());
                    let (prev_anchor, prev_s) = idx
                        .checked_sub(1)
                        .and_then(|p| blocks.get(p))
                        .map(block_anchor)
                        .unwrap_or((None, None));
                    let (next_anchor, next_s) = blocks
                        .get(idx + 1)
                        .map(block_anchor)
                        .unwrap_or((None, None));
                    let context = match (prev_s, next_s) {
                        (Some(p), Some(n)) => Some(format!(
                            "{} / {}",
                            truncate_snippet(&p, 40).unwrap_or_default(),
                            truncate_snippet(&n, 40).unwrap_or_default()
                        )),
                        (Some(s), None) | (None, Some(s)) => Some(s),
                        (None, None) => None,
                    };
                    let list = out.entry((nid, asset_id.clone())).or_default();
                    let ordinal = list.len() + 1;
                    list.push(OccurrenceInfo {
                        key: ImageSpec::occurrence_key_path(nid, path),
                        ordinal,
                        caption,
                        prev_anchor,
                        next_anchor,
                        context,
                    });
                }
                Block::BlockQuote(inner) => walk(nid, path, inner, out),
                _ => {}
            }
            path.pop();
        }
    }
    let mut path = Vec::new();
    for node in nodes {
        if !node.blocks.is_empty() {
            path.clear();
            walk(node.id, &mut path, &node.blocks, out);
        }
        if !node.children.is_empty() {
            collect_occurrences(&node.children, out);
        }
    }
}

fn blocks_structurally_equal(a: &[Block], b: &[Block]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(ba, bb)| match (ba, bb) {
            (
                Block::Image {
                    asset_id: aa,
                    caption: ca,
                    ..
                },
                Block::Image {
                    asset_id: ab,
                    caption: cb,
                    ..
                },
            ) => {
                aa == ab
                    && ca.as_deref().map(normalize_heading_compare)
                        == cb.as_deref().map(normalize_heading_compare)
            }
            (Block::BlockQuote(ia), Block::BlockQuote(ib)) => blocks_structurally_equal(ia, ib),
            (Block::SceneBreak, Block::SceneBreak) => true,
            (Block::Image { .. } | Block::BlockQuote(_) | Block::SceneBreak, _)
            | (_, Block::Image { .. } | Block::BlockQuote(_) | Block::SceneBreak) => false,
            _ => {
                normalize_heading_compare(&ba.plain_text())
                    == normalize_heading_compare(&bb.plain_text())
            }
        })
}

struct OccMatchCtx<'a> {
    target_id: &'a AssetId,
    old_ch: &'a str,
    new_ch: &'a str,
    unchanged_blocks: bool,
    overrides: &'a HashMap<String, String>,
}

fn match_occurrences(
    old_uses: &[OccurrenceInfo],
    new_uses: &[OccurrenceInfo],
    ctx: &OccMatchCtx<'_>,
    report: &mut ReplaceManuscriptStageReport,
) -> HashMap<String, String> {
    let mut bij = Bijection::new(old_uses.len(), new_uses.len());
    if ctx.unchanged_blocks && old_uses.len() == new_uses.len() {
        (0..old_uses.len()).for_each(|i| {
            bij.pair(i, i);
        });
    } else {
        // Unified evidence ladder: unique caption -> (caption?, prev+next) -> (caption?, next) ->
        // (caption?, prev). Including `o.caption` keeps captioned and uncaptioned buckets disjoint.
        bij.pair_unique(old_uses, new_uses, |o| o.caption.as_deref());
        bij.pair_unique(old_uses, new_uses, |o| {
            Some((o.caption.as_deref(), o.prev_anchor?, o.next_anchor?))
        });
        bij.pair_unique(old_uses, new_uses, |o| {
            Some((o.caption.as_deref(), o.next_anchor?))
        });
        bij.pair_unique(old_uses, new_uses, |o| {
            Some((o.caption.as_deref(), o.prev_anchor?))
        });

        // Fallback review pass: uncorroborated duplicate-caption and uncaptioned candidates never
        // apply silently; surface candidates with caption overrides as review rows defaulting to Drop.
        let mut candidates: Vec<(usize, usize, ReplaceMatchEvidence)> = bij
            .ambiguous_candidates(
                old_uses,
                new_uses,
                |o| o.caption.as_deref(),
                |oi| ctx.overrides.contains_key(&old_uses[oi].key),
            )
            .into_iter()
            .map(|(oi, ni)| (oi, ni, ReplaceMatchEvidence::AmbiguousCandidate))
            .collect();

        // Also surface leftover unmatched duplicate-caption figures (for example 1 old + 1 new
        // remaining after a sibling with the same caption matched via prose anchors, or mismatched
        // duplicate bucket sizes) when the leftover old figure carries a caption override.
        let mut covered_old: std::collections::HashSet<usize> =
            candidates.iter().map(|&(oi, _, _)| oi).collect();
        let mut covered_new: std::collections::HashSet<usize> =
            candidates.iter().map(|&(_, ni, _)| ni).collect();
        let mut old_cap_buckets: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut new_cap_buckets: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, occ) in old_uses.iter().enumerate() {
            if !bij.is_old_matched(i)
                && !covered_old.contains(&i)
                && let Some(cap) = occ.caption.as_deref()
            {
                old_cap_buckets.entry(cap).or_default().push(i);
            }
        }
        for (j, occ) in new_uses.iter().enumerate() {
            if !bij.is_new_matched(j)
                && !covered_new.contains(&j)
                && let Some(cap) = occ.caption.as_deref()
            {
                new_cap_buckets.entry(cap).or_default().push(j);
            }
        }
        for (cap, ois) in old_cap_buckets {
            let Some(nis) = new_cap_buckets.get(cap) else {
                continue;
            };
            let overridden: Vec<usize> = ois
                .into_iter()
                .filter(|&oi| ctx.overrides.contains_key(&old_uses[oi].key))
                .collect();
            for (oi, &ni) in overridden.into_iter().zip(nis.iter()) {
                if covered_old.insert(oi) && covered_new.insert(ni) {
                    candidates.push((oi, ni, ReplaceMatchEvidence::AmbiguousCandidate));
                }
            }
        }

        let still_old: Vec<usize> = (0..old_uses.len())
            .filter(|&i| !bij.is_old_matched(i) && old_uses[i].caption.is_none())
            .collect();
        let still_new: Vec<usize> = (0..new_uses.len())
            .filter(|&j| !bij.is_new_matched(j) && new_uses[j].caption.is_none())
            .collect();
        let overridden_old: Vec<usize> = still_old
            .iter()
            .copied()
            .filter(|&i| ctx.overrides.contains_key(&old_uses[i].key))
            .collect();
        if !still_old.is_empty() && still_old.len() == still_new.len() {
            candidates.extend(
                still_old
                    .into_iter()
                    .zip(still_new)
                    .filter(|(oi, _)| ctx.overrides.contains_key(&old_uses[*oi].key))
                    .map(|(oi, ni)| (oi, ni, ReplaceMatchEvidence::PositionalOnly)),
            );
        } else if still_new.len() == 1 && overridden_old.len() == 1 {
            candidates.push((
                overridden_old[0],
                still_new[0],
                ReplaceMatchEvidence::AmbiguousCandidate,
            ));
        }

        let asset_name = display_basename(&ctx.target_id.0);
        for (oi, ni, evidence) in candidates {
            let (old_occ, new_occ) = (&old_uses[oi], &new_uses[ni]);
            let tag = row_digest8(&[
                &old_occ.key,
                &new_occ.key,
                &ctx.target_id.0,
                old_occ.context.as_deref().unwrap_or(""),
                new_occ.context.as_deref().unwrap_or(""),
            ]);
            let row_id = format!(
                "figure:{}->{}@{}:{tag}",
                old_occ.key, new_occ.key, ctx.target_id.0
            );
            // Rows past MAX_REPLACE_REVIEW_ROWS are omitted from the report and stay Drop.
            let decision = if report.review_rows.len() < MAX_REPLACE_REVIEW_ROWS {
                report
                    .options
                    .match_overrides
                    .get(&row_id)
                    .copied()
                    .unwrap_or(ReplaceMatchDecision::Drop)
            } else {
                ReplaceMatchDecision::Drop
            };
            let cap_suffix = ctx
                .overrides
                .get(&old_occ.key)
                .and_then(|c| truncate_snippet(c, 36))
                .map(|s| format!(" (\"{s}\")"))
                .unwrap_or_default();
            push_capped_limit(
                &mut report.review_rows,
                &mut report.review_rows_omitted,
                MAX_REPLACE_REVIEW_ROWS,
                ReplaceMatchReviewRow {
                    row_id,
                    kind: ReplaceMatchReviewKind::FigureCaptionOverride,
                    old_label: format!(
                        "{} / {asset_name} #{}{cap_suffix}",
                        ctx.old_ch, old_occ.ordinal
                    ),
                    candidate_new_label: format!(
                        "{} / {asset_name} #{}",
                        ctx.new_ch, new_occ.ordinal
                    ),
                    old_context: old_occ.context.clone(),
                    candidate_new_context: new_occ.context.clone(),
                    evidence,
                    decision,
                },
            );
            if decision == ReplaceMatchDecision::Keep {
                bij.pair(oi, ni);
            }
        }
    }

    bij.pairs()
        .map(|(oi, ni)| (old_uses[oi].key.clone(), new_uses[ni].key.clone()))
        .collect()
}

pub(crate) fn plan_image_overrides(
    project: &Project,
    old_work: &Work,
    old_res: &HashMap<NodeId, String>,
    incoming: &Work,
    node_map: &NodeMap,
    asset_mig: &AssetMigration,
    report: &mut ReplaceManuscriptStageReport,
) -> BTreeMap<AssetId, ImageSpec> {
    let any_occ = project
        .image_overrides
        .values()
        .any(|s| !s.occurrence_caption_overrides.is_empty());
    let (mut old_occ, mut new_occ) = (HashMap::new(), HashMap::new());
    let (old_nodes, new_nodes, new_res) = if any_occ {
        collect_occurrences(&old_work.tree, &mut old_occ);
        collect_occurrences(&incoming.tree, &mut new_occ);
        (
            old_work.node_map(),
            incoming.node_map(),
            super::incoming_titles(project, incoming),
        )
    } else {
        (HashMap::new(), HashMap::new(), HashMap::new())
    };
    let mut planned = BTreeMap::new();

    for (aid, spec) in &project.image_overrides {
        let target_id = if asset_mig.claimed_existing_ids.contains(aid) {
            Some(aid.clone())
        } else if let Some(promoted) = asset_mig.promoted_chrome_map.get(aid) {
            Some(promoted.clone())
        } else if !old_work.assets.items.contains_key(aid)
            && project.custom_assets.get(aid).is_some()
        {
            Some(aid.clone())
        } else {
            None
        };
        let Some(target_id) = target_id else {
            report.images_dropped_overrides += 1;
            continue;
        };

        let had_occ = !spec.occurrence_caption_overrides.is_empty();
        let mut migrated = spec.clone();
        let mut dropped_occ = 0usize;
        if had_occ {
            let mut by_node: BTreeMap<NodeId, Vec<(String, String)>> = BTreeMap::new();
            for (k, cap) in std::mem::take(&mut migrated.occurrence_caption_overrides) {
                if let Some((nid, _)) = ImageSpec::parse_occurrence_key(&k)
                    && (node_map.matched_leaves.contains(&nid)
                        || node_map.matched_containers.contains(&nid))
                {
                    by_node.entry(nid).or_default().push((k, cap));
                } else {
                    dropped_occ += 1;
                }
            }
            for (nid, entries) in by_node {
                let (Some(old_u), Some(new_u)) = (
                    old_occ.get(&(nid, aid.clone())),
                    new_occ.get(&(nid, target_id.clone())),
                ) else {
                    dropped_occ += entries.len();
                    continue;
                };
                let unchanged = old_nodes
                    .get(&nid)
                    .zip(new_nodes.get(&nid))
                    .is_some_and(|(o, n)| blocks_structurally_equal(&o.blocks, &n.blocks));
                let overrides: HashMap<String, String> = entries.iter().cloned().collect();
                let ctx = OccMatchCtx {
                    target_id: &target_id,
                    old_ch: old_res.get(&nid).map(String::as_str).unwrap_or(""),
                    new_ch: new_res.get(&nid).map(String::as_str).unwrap_or(""),
                    unchanged_blocks: unchanged,
                    overrides: &overrides,
                };
                let key_map = match_occurrences(old_u, new_u, &ctx, report);
                for (old_k, cap) in entries {
                    if let Some(new_k) = key_map.get(&old_k) {
                        migrated
                            .occurrence_caption_overrides
                            .insert(new_k.clone(), cap);
                    } else {
                        dropped_occ += 1;
                    }
                }
            }
        }
        report.images_dropped_overrides =
            report.images_dropped_overrides.saturating_add(dropped_occ);
        if had_occ && dropped_occ > 0 && migrated == ImageSpec::default() {
            continue;
        }
        planned.insert(target_id, migrated);
        report.images_preserved_overrides += 1;
    }
    planned
}
