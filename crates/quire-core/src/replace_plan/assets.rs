use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::SessionError;
use crate::images::{ImageIntrinsicDims, probe_image_intrinsic_dims};
use crate::model::{
    Asset, AssetId, Block, DropCapStyle, LiteraryNode, PageArtworkFraming, PhysicalBook, Project,
    SourceFormat, Work,
};
use crate::policy::MAX_REPLACE_REVIEW_ROWS;
use crate::sha256::{Sha256Hasher, sha256_hex};

use super::nodes::KeptAssets;
use super::{
    AssetHashCaches, Bijection, ChromeAssetAction, ChromeAssetMigrationItem, ChromeAssetPolicy,
    ReplaceImageConflict, ReplaceImageConflictPolicy, ReplaceManuscriptStageReport,
    ReplaceMatchDecision, ReplaceMatchEvidence, ReplaceMatchReviewKind, ReplaceMatchReviewRow,
    display_basename, normalized_basename, push_capped, push_capped_limit, row_digest8,
};

pub(crate) struct AssetMigration {
    pub(crate) claimed_existing_ids: BTreeSet<AssetId>,
    pub(crate) taken_work_ids: BTreeSet<AssetId>,
    pub(crate) planned_custom_ids: BTreeSet<AssetId>,
    pub(crate) promoted_chrome_map: HashMap<AssetId, AssetId>,
    pub(crate) promoted_chrome_list: Vec<(AssetId, AssetId)>,
    pub(crate) removed_old_asset_ids: Vec<AssetId>,
    pub(crate) overwrite_assets: Vec<(AssetId, Asset)>,
    pub(crate) new_assets: Vec<(AssetId, Asset)>,
}

const KEY_LADDER: [fn(&AssetId) -> Option<String>; 3] = [
    |id| Some(id.0.clone()),
    |id| {
        let bn = normalized_basename(&id.0);
        (!bn.is_empty()).then_some(bn)
    },
    |id| {
        let base = normalized_basename(&id.0);
        let stem = base
            .rsplit_once('.')
            .filter(|(s, _)| !s.is_empty())
            .map_or(base.as_str(), |(s, _)| s);
        (!stem.is_empty()).then(|| stem.to_string())
    },
];

/// Whether `id` is an auto-numbered Word media path (`word/media/imageN.ext`), which Word and
/// LibreOffice renumber freely when images are inserted or removed.
fn is_docx_auto_media_id(id: &AssetId) -> bool {
    let low = id.0.to_ascii_lowercase();
    let Some(rest) = low.strip_prefix("word/media/image") else {
        return false;
    };
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    digits > 0 && matches!(rest.as_bytes().get(digits), None | Some(b'.'))
}

fn allocate_collision_safe_id(
    orig: &AssetId,
    prefix: &str,
    taken: &BTreeSet<AssetId>,
    other: &BTreeSet<AssetId>,
) -> Result<AssetId, SessionError> {
    let free = |c: &AssetId| !taken.contains(c) && !other.contains(c);
    let first = AssetId(format!("{prefix}/{}", orig.0));
    if free(&first) {
        return Ok(first);
    }
    for n in 2..=100_000u32 {
        let cand = AssetId(format!("{prefix}-{n}/{}", orig.0));
        if free(&cand) {
            return Ok(cand);
        }
    }
    Err(SessionError::InvalidInput(
        "could not allocate a unique asset identifier during manuscript replacement".into(),
    ))
}

fn pair_hash_buckets(
    bij: &mut Bijection,
    old_by_hash: &BTreeMap<String, Vec<usize>>,
    inc_by_hash: &BTreeMap<String, Vec<usize>>,
    old_ids: &[AssetId],
    inc_ids: &[AssetId],
    mut accept: impl FnMut(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let mut matched = Vec::new();
    for (digest, inc_b) in inc_by_hash {
        let Some(old_b) = old_by_hash.get(digest) else {
            continue;
        };
        for key_fn in KEY_LADDER {
            matched.extend(bij.pair_by_key(
                old_ids,
                inc_ids,
                Some((old_b, inc_b)),
                true,
                &key_fn,
                &mut accept,
            ));
        }
        for &ni in inc_b {
            if !bij.is_new_matched(ni)
                && let Some(&oi) = old_b
                    .iter()
                    .find(|&&oi| !bij.is_old_matched(oi) && accept(oi, ni))
                && bij.pair(oi, ni)
            {
                matched.push((oi, ni));
            }
        }
    }
    matched
}

/// A digest of a raster picture's decoded RGBA pixels and size, when its header fits the print
/// pixel limit; two pictures with the same digest show the same thing in any file format.
pub(super) fn pixels_digest(asset: &Asset) -> Option<[u8; 32]> {
    let Ok(
        dims @ ImageIntrinsicDims::Raster {
            width_px,
            height_px,
        },
    ) = probe_image_intrinsic_dims(&asset.mime, &asset.bytes)
    else {
        return None;
    };
    dims.check_pixels().ok()?;
    let img = image::load_from_memory(&asset.bytes).ok()?;
    if (img.width(), img.height()) != (width_px, height_px) {
        return None;
    }
    // Hashed where the pixels lie: a copy for the hash would hold a third picture in memory.
    let mut hasher = Sha256Hasher::new();
    hasher.update(&width_px.to_le_bytes());
    hasher.update(&height_px.to_le_bytes());
    hasher.update(img.into_rgba8().as_raw());
    Some(hasher.finalize())
}

/// Pairs a still-unmatched WebP picture with an incoming PNG of the same decoded pixels: the Word
/// export writes WebP as a lossless PNG, the only format change an export makes. Other pairs are
/// never decoded, since no export changes them without changing the bytes or the name. Headers
/// come first, so a picture decodes only when a picture of the same size waits on the other side
/// and it fits the print pixel limit. Each decode is reduced to a digest of its RGBA pixels before
/// the next one starts.
fn pair_identical_pixels(
    bij: &mut Bijection,
    old_ids: &[AssetId],
    inc_ids: &[AssetId],
    old_assets: &BTreeMap<AssetId, Asset>,
    inc_assets: &BTreeMap<AssetId, Asset>,
    claimable: &dyn Fn(usize) -> bool,
) -> Vec<(usize, usize)> {
    fn by_size(
        ids: &[AssetId],
        assets: &BTreeMap<AssetId, Asset>,
        mime: &str,
        matched: impl Fn(usize) -> bool,
    ) -> BTreeMap<(u32, u32), Vec<usize>> {
        let mut out: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
        for (i, id) in ids.iter().enumerate() {
            let asset = &assets[id];
            if !matched(i)
                && asset.mime.trim().eq_ignore_ascii_case(mime)
                && let Ok(
                    dims @ ImageIntrinsicDims::Raster {
                        width_px,
                        height_px,
                    },
                ) = probe_image_intrinsic_dims(&asset.mime, &asset.bytes)
                && dims.check_pixels().is_ok()
            {
                out.entry((width_px, height_px)).or_default().push(i);
            }
        }
        out
    }

    let old_sizes = by_size(old_ids, old_assets, "image/webp", |i| {
        bij.is_old_matched(i) || !claimable(i)
    });
    if old_sizes.is_empty() {
        return Vec::new();
    }
    let inc_sizes = by_size(inc_ids, inc_assets, "image/png", |i| bij.is_new_matched(i));
    let mut matched = Vec::new();
    for (size, ois) in old_sizes {
        let Some(nis) = inc_sizes.get(&size) else {
            continue;
        };
        let mut inc_by_pixels: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
        for &ni in nis {
            if let Some(d) = pixels_digest(&inc_assets[&inc_ids[ni]]) {
                inc_by_pixels.entry(d).or_default().push(ni);
            }
        }
        for oi in ois {
            if let Some(d) = pixels_digest(&old_assets[&old_ids[oi]])
                && let Some(&ni) = inc_by_pixels
                    .get(&d)
                    .and_then(|nis| nis.iter().find(|&&ni| !bij.is_new_matched(ni)))
                && bij.pair(oi, ni)
            {
                matched.push((oi, ni));
            }
        }
    }
    matched
}

fn rewrite_tree_asset_ids(nodes: &mut [LiteraryNode], remap: &HashMap<AssetId, AssetId>) {
    fn walk(blocks: &mut [Block], remap: &HashMap<AssetId, AssetId>) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    if let Some(new_id) = remap.get(asset_id) {
                        *asset_id = new_id.clone();
                    }
                }
                Block::BlockQuote(inner) => walk(inner, remap),
                _ => {}
            }
        }
    }
    if remap.is_empty() {
        return;
    }
    for node in nodes {
        walk(&mut node.blocks, remap);
        rewrite_tree_asset_ids(&mut node.children, remap);
    }
}

fn remap_asset(
    aid: &mut AssetId,
    promoted: &HashMap<AssetId, AssetId>,
    cleared: &HashSet<AssetId>,
) -> bool {
    if let Some(t) = promoted.get(aid) {
        *aid = t.clone();
        true
    } else {
        !cleared.contains(aid)
    }
}

fn remap_opt_slot(
    slot: &mut Option<AssetId>,
    framing: Option<&mut PageArtworkFraming>,
    promoted: &HashMap<AssetId, AssetId>,
    cleared: &HashSet<AssetId>,
) {
    if let Some(id) = slot.as_mut()
        && !remap_asset(id, promoted, cleared)
    {
        *slot = None;
        if let Some(f) = framing {
            *f = PageArtworkFraming::default();
        }
    }
}

fn shift_count(migrated: &mut usize, dropped: &mut usize, n: usize) {
    *migrated = migrated.saturating_sub(n);
    *dropped = dropped.saturating_add(n);
}

fn apply_chrome_remapping(
    vol: &mut PhysicalBook,
    promoted: &HashMap<AssetId, AssetId>,
    cleared: &HashSet<AssetId>,
    report: &mut ReplaceManuscriptStageReport,
) {
    let l = &mut vol.layout;
    let remap_slot = |slot: &mut Option<AssetId>, framing: Option<&mut PageArtworkFraming>| {
        remap_opt_slot(slot, framing, promoted, cleared);
    };
    remap_slot(&mut l.title_page_asset, Some(&mut l.title_page_framing));
    remap_slot(&mut l.end_page_asset, Some(&mut l.end_page_framing));
    remap_slot(&mut l.scene_break_asset, None);
    remap_slot(&mut l.chapter_heading_ornament_asset, None);
    remap_slot(&mut l.title_page_ornament.asset, None);
    remap_slot(&mut l.divider_ornament.asset, None);
    remap_slot(&mut l.end_page_ornament.asset, None);
    for page in &mut l.added_pages {
        remap_slot(&mut page.asset_id, Some(&mut page.framing));
    }

    let mut removed_divs = Vec::new();
    l.divider_page_assets.retain(|&nid, aid| {
        let keep = remap_asset(aid, promoted, cleared);
        if !keep {
            removed_divs.push(nid);
        }
        keep
    });
    for nid in &removed_divs {
        l.divider_page_framings.remove(nid);
    }
    shift_count(
        &mut report.divider_overrides_migrated,
        &mut report.divider_overrides_dropped,
        removed_divs.len(),
    );

    if let DropCapStyle::WoodcutImages {
        ref mut assets_by_letter,
        ..
    } = l.drop_cap
    {
        let had = !assets_by_letter.is_empty();
        assets_by_letter.retain(|_, aid| remap_asset(aid, promoted, cleared));
        if had && assets_by_letter.is_empty() {
            l.drop_cap = DropCapStyle::None;
        }
    }

    let mut cleared_ch = 0usize;
    l.chapter_overrides.retain(|_, ov| {
        remap_opt_slot(&mut ov.drop_cap_asset, None, promoted, cleared);
        if ov.drop_cap_asset.is_none() {
            ov.drop_cap_letter = None;
        }
        let empty = ov.leading_delta_pt.abs() < 1e-9
            && ov.tracking_em.abs() < 1e-9
            && ov.drop_cap_asset.is_none();
        cleared_ch += usize::from(empty);
        !empty
    });
    shift_count(
        &mut report.chapter_overrides_migrated,
        &mut report.chapter_overrides_dropped,
        cleared_ch,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_assets(
    project: &Project,
    old_work: &Work,
    incoming: &mut Work,
    planned_volumes: &mut [PhysicalBook],
    hashes: &mut AssetHashCaches,
    kept: &KeptAssets,
    (referenced_font_bytes, max_undo_asset_bytes, max_archive_total_bytes): (usize, usize, usize),
    report: &mut ReplaceManuscriptStageReport,
) -> Result<AssetMigration, SessionError> {
    let old_assets = &old_work.assets.items;
    let old_ids: Vec<AssetId> = old_assets.keys().cloned().collect();
    let inc_ids: Vec<AssetId> = incoming.assets.items.keys().cloned().collect();
    let old_idx: HashMap<&AssetId, usize> =
        old_ids.iter().enumerate().map(|(i, id)| (id, i)).collect();
    // A picture only kept left-out chapters show is never a candidate: the file cannot carry it,
    // so a match by bytes, pixels or name would hand its ID to another picture.
    let claimable = |oi: usize| !kept.only.contains(&old_ids[oi]);

    let mut replaced_source_by_hash: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (old_id, hex) in &old_work.replaced_asset_source_hashes {
        let norm = hex.trim().to_ascii_lowercase();
        if norm.len() == 64
            && norm.bytes().all(|b| b.is_ascii_hexdigit())
            && old_work.replaced_asset_ids.contains(old_id)
            && let Some(&oi) = old_idx.get(old_id)
        {
            replaced_source_by_hash.entry(norm).or_default().push(oi);
        }
    }

    // Bucket by byte length before hashing so unique-sized images skip SHA-256 hashing.
    let old_lens: HashSet<usize> = old_assets.values().map(|a| a.bytes.len()).collect();
    let inc_lens: HashSet<usize> = incoming
        .assets
        .items
        .values()
        .map(|a| a.bytes.len())
        .collect();
    let hash_index = |ids: &[AssetId],
                      map: &BTreeMap<AssetId, Asset>,
                      cache: &mut HashMap<AssetId, String>,
                      pred: &dyn Fn(usize) -> bool| {
        let mut out: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, id) in ids.iter().enumerate() {
            if pred(map[id].bytes.len()) {
                let hex = cache
                    .entry(id.clone())
                    .or_insert_with(|| sha256_hex(&map[id].bytes))
                    .clone();
                out.entry(hex).or_default().push(i);
            }
        }
        out
    };
    let old_by_hash = hash_index(&old_ids, old_assets, &mut hashes.old, &|n| {
        inc_lens.contains(&n)
    });
    let has_replaced = !replaced_source_by_hash.is_empty();
    let inc_by_hash = hash_index(&inc_ids, &incoming.assets.items, &mut hashes.new, &|n| {
        has_replaced || old_lens.contains(&n)
    });

    let mut bij = Bijection::new(old_ids.len(), inc_ids.len());
    let mut preserved = HashSet::new();
    let mut preserved_conflicts = HashSet::new();
    let policy = report.options.image_conflict_policy;

    // Tier 1a: Exact SHA-256 + byte equality against current `work.assets`.
    for (oi, _) in pair_hash_buckets(
        &mut bij,
        &old_by_hash,
        &inc_by_hash,
        &old_ids,
        &inc_ids,
        |oi, ni| {
            claimable(oi)
                && old_assets[&old_ids[oi]].bytes == incoming.assets.items[&inc_ids[ni]].bytes
        },
    ) {
        preserved.insert(old_ids[oi].clone());
    }

    let mut note_conflicts = |pairs: Vec<(usize, usize)>, force: bool| {
        for (oi, ni) in pairs {
            let surv = &old_ids[oi];
            if force || old_work.replaced_asset_ids.contains(surv) {
                push_capped(
                    &mut report.replaced_image_conflicts,
                    &mut report.replaced_image_conflicts_omitted,
                    ReplaceImageConflict {
                        asset_id: surv.clone(),
                        incoming_asset_id: inc_ids[ni].clone(),
                        resolution: policy,
                    },
                );
                if policy == ReplaceImageConflictPolicy::PreserveQuireReplaced {
                    preserved.insert(surv.clone());
                    preserved_conflicts.insert(surv.clone());
                }
            }
        }
    };

    // Precompute layout chrome asset IDs so DOCX ID-only review gating knows which assets hold
    // user state (image overrides, Quire-replaced artwork, or layout chrome bindings).
    let chrome_book_ids: BTreeSet<AssetId> = planned_volumes
        .iter()
        .flat_map(|v| v.layout.layout_artwork_assets())
        .filter(|aid| old_assets.contains_key(*aid))
        .cloned()
        .collect();
    let is_docx_source = old_work.source_format == Some(SourceFormat::Docx)
        || incoming.source_format == Some(SourceFormat::Docx);

    // Tier 1b (persisted pre-replacement hashes) + Tiers 2, 3a, 3b (ID, basename, stem).
    if has_replaced {
        let pairs = pair_hash_buckets(
            &mut bij,
            &replaced_source_by_hash,
            &inc_by_hash,
            &old_ids,
            &inc_ids,
            |oi, _| claimable(oi),
        );
        note_conflicts(pairs, true);
    }

    // Same pixels in another file format are the same picture: the old bytes stay, as for
    // identical bytes. Pictures are matched by what they show before their names are compared,
    // since the Word export renames every picture by order of appearance; this also runs before
    // DOCX review rows, so a pixel match needs no question.
    let pixel_pairs = pair_identical_pixels(
        &mut bij,
        &old_ids,
        &inc_ids,
        old_assets,
        &incoming.assets.items,
        &claimable,
    );
    let mut deferred_docx_pairs: Vec<(usize, usize)> = Vec::new();
    let mut deferred_old: HashSet<usize> = HashSet::new();
    let mut deferred_new: HashSet<usize> = HashSet::new();
    for key_fn in KEY_LADDER {
        let pairs = bij.pair_by_key(&old_ids, &inc_ids, None, true, &key_fn, &mut |oi, ni| {
            if !claimable(oi) {
                return false;
            }
            if is_docx_source
                && is_docx_auto_media_id(&old_ids[oi])
                && is_docx_auto_media_id(&inc_ids[ni])
            {
                let old_id = &old_ids[oi];
                let stateful = project.image_overrides.contains_key(old_id)
                    || old_work.replaced_asset_ids.contains(old_id)
                    || chrome_book_ids.contains(old_id);
                if stateful && deferred_old.insert(oi) && deferred_new.insert(ni) {
                    deferred_docx_pairs.push((oi, ni));
                }
                return false;
            }
            true
        });
        note_conflicts(pairs, false);
    }

    // For DOCX sources, auto-numbered `word/media/imageN` pairs whose bytes differ never pair
    // silently: surface stateful candidates as content-bound review rows defaulting to Drop.
    let mut kept_docx_pairs = Vec::new();
    for (oi, ni) in deferred_docx_pairs {
        if bij.is_old_matched(oi) || bij.is_new_matched(ni) {
            continue;
        }
        let (old_id, inc_id) = (&old_ids[oi], &inc_ids[ni]);
        let old_asset = &old_assets[old_id];
        let inc_asset = &incoming.assets.items[inc_id];
        let old_hex = hashes
            .old
            .entry(old_id.clone())
            .or_insert_with(|| sha256_hex(&old_asset.bytes))
            .clone();
        let inc_hex = hashes
            .new
            .entry(inc_id.clone())
            .or_insert_with(|| sha256_hex(&inc_asset.bytes))
            .clone();
        let tag = row_digest8(&[&old_id.0, &inc_id.0, &old_hex, &inc_hex]);
        let row_id = format!("asset:{}->{}:{tag}", old_id.0, inc_id.0);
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
        push_capped_limit(
            &mut report.review_rows,
            &mut report.review_rows_omitted,
            MAX_REPLACE_REVIEW_ROWS,
            ReplaceMatchReviewRow {
                row_id,
                kind: ReplaceMatchReviewKind::FigureCaptionOverride,
                old_label: display_basename(&old_id.0).to_string(),
                candidate_new_label: display_basename(&inc_id.0).to_string(),
                old_context: Some(format!("{} ({} bytes)", old_id.0, old_asset.bytes.len())),
                candidate_new_context: Some(format!(
                    "{} ({} bytes)",
                    inc_id.0,
                    inc_asset.bytes.len()
                )),
                evidence: ReplaceMatchEvidence::AmbiguousCandidate,
                decision,
            },
        );
        if decision == ReplaceMatchDecision::Keep && bij.pair(oi, ni) {
            kept_docx_pairs.push((oi, ni));
        }
    }
    note_conflicts(kept_docx_pairs, false);
    for (oi, _) in pixel_pairs {
        preserved.insert(old_ids[oi].clone());
    }

    // Chapters kept left out of print still show their pictures, so an old picture only they
    // use stays as it is even though the incoming file does not carry it, and counts toward the
    // archive size like every other picture the book keeps.
    let mut claimed_existing_ids = BTreeSet::new();
    let mut kept_only_bytes = 0usize;
    for (oi, id) in old_ids.iter().enumerate() {
        if bij.is_old_matched(oi) {
            claimed_existing_ids.insert(id.clone());
        } else if kept.shown.contains(id) {
            claimed_existing_ids.insert(id.clone());
            preserved.insert(id.clone());
            kept_only_bytes =
                kept_only_bytes.saturating_add(old_assets.get(id).map_or(0, |a| a.bytes.len()));
        }
    }
    let existing_custom_ids: BTreeSet<AssetId> =
        project.custom_assets.items.keys().cloned().collect();
    let mut taken_work_ids = claimed_existing_ids.clone();
    let new_to_old: HashMap<usize, usize> = bij.pairs().map(|(oi, ni)| (ni, oi)).collect();

    // Single pass over incoming assets: resolve Tier 4 IDs, build ref remap, compute planned work
    // & staged bytes, evict unchanged bytes, and refresh source hashes on preserved conflicts.
    let (mut ref_remap, mut refreshed_hashes) = (HashMap::new(), BTreeMap::new());
    let (mut overwrite_assets, mut new_assets, mut planned_work_bytes, mut staged_bytes) =
        (Vec::new(), Vec::new(), kept_only_bytes, 0usize);
    let mut inc_map = std::mem::take(&mut incoming.assets.items);
    for (ni, inc_id) in inc_ids.into_iter().enumerate() {
        let Some(asset) = inc_map.remove(&inc_id) else {
            continue;
        };
        let (target, work_len) = if let Some(&oi) = new_to_old.get(&ni) {
            let surv = old_ids[oi].clone();
            if preserved.contains(&surv) {
                let len = old_assets.get(&surv).map_or(0, |a| a.bytes.len());
                if preserved_conflicts.contains(&surv)
                    && old_work.replaced_asset_ids.contains(&surv)
                {
                    refreshed_hashes.insert(surv.clone(), sha256_hex(&asset.bytes));
                }
                (surv, len)
            } else {
                let len = asset.bytes.len();
                staged_bytes = staged_bytes.saturating_add(len);
                overwrite_assets.push((surv.clone(), asset));
                (surv, len)
            }
        } else {
            let final_id =
                if !taken_work_ids.contains(&inc_id) && !existing_custom_ids.contains(&inc_id) {
                    inc_id.clone()
                } else {
                    allocate_collision_safe_id(
                        &inc_id,
                        "replaced",
                        &taken_work_ids,
                        &existing_custom_ids,
                    )?
                };
            taken_work_ids.insert(final_id.clone());
            let len = asset.bytes.len();
            staged_bytes = staged_bytes.saturating_add(len);
            new_assets.push((final_id.clone(), asset));
            (final_id, len)
        };
        if target != inc_id {
            ref_remap.insert(inc_id, target);
        }
        planned_work_bytes = planned_work_bytes.saturating_add(work_len);
    }
    if staged_bytes > max_archive_total_bytes {
        return Err(SessionError::InvalidInput(format!(
            "staged replacement image payload exceeds maximum {} MiB limit",
            max_archive_total_bytes / (1024 * 1024)
        )));
    }
    rewrite_tree_asset_ids(&mut incoming.tree, &ref_remap);
    if let Some(id) = &mut incoming.assets.cover
        && let Some(target) = ref_remap.get(id)
    {
        *id = target.clone();
    }

    let custom_ref = project.referenced_custom_asset_ids();
    let custom_bytes: usize = project
        .custom_assets
        .items
        .iter()
        .filter(|(id, _)| custom_ref.contains(*id))
        .map(|(_, a)| a.bytes.len())
        .sum();
    let base_used = planned_work_bytes
        .saturating_add(custom_bytes)
        .saturating_add(referenced_font_bytes)
        .saturating_add(4 * 1024 * 1024);
    if base_used > max_archive_total_bytes {
        return Err(SessionError::ProjectArchiveFull {
            max_mib: max_archive_total_bytes / (1024 * 1024),
        });
    }
    let mut promo_headroom = max_archive_total_bytes as i64 - base_used as i64;

    // Layout chrome book assets (`work.assets` shadows `custom_assets` identically to typesetting).
    let max_media_bytes = crate::policy::runtime_max_media_entry_bytes() as i64;
    let (mut promoted_chrome_map, mut promoted_chrome_list, mut cleared_chrome_ids) =
        (HashMap::new(), Vec::new(), HashSet::new());
    let mut planned_custom_ids = existing_custom_ids;
    for orig_id in chrome_book_ids {
        let sz = old_assets
            .get(&orig_id)
            .map_or(0i64, |a| a.bytes.len() as i64);
        let (target_asset_id, action) = if claimed_existing_ids.contains(&orig_id) {
            (Some(orig_id.clone()), ChromeAssetAction::Preserved)
        } else if report.options.chrome_asset_policy == ChromeAssetPolicy::PromoteToCustom
            && sz <= max_media_bytes
            && sz <= promo_headroom
        {
            let target_id = allocate_collision_safe_id(
                &orig_id,
                "promoted",
                &planned_custom_ids,
                &taken_work_ids,
            )?;
            promo_headroom -= sz;
            planned_custom_ids.insert(target_id.clone());
            promoted_chrome_map.insert(orig_id.clone(), target_id.clone());
            promoted_chrome_list.push((orig_id.clone(), target_id.clone()));
            (Some(target_id), ChromeAssetAction::PromotedToCustom)
        } else {
            cleared_chrome_ids.insert(orig_id.clone());
            (None, ChromeAssetAction::Cleared)
        };
        push_capped(
            &mut report.chrome_assets,
            &mut report.chrome_assets_omitted,
            ChromeAssetMigrationItem {
                original_asset_id: orig_id,
                target_asset_id,
                action,
            },
        );
    }
    for vol in planned_volumes {
        apply_chrome_remapping(vol, &promoted_chrome_map, &cleared_chrome_ids, report);
    }

    let (mut removed_old_asset_ids, mut undo_bytes) = (Vec::new(), 0usize);
    for (old_id, asset) in old_assets {
        if !claimed_existing_ids.contains(old_id) {
            removed_old_asset_ids.push(old_id.clone());
            undo_bytes = undo_bytes.saturating_add(asset.bytes.len());
        } else if !preserved.contains(old_id) {
            undo_bytes = undo_bytes.saturating_add(asset.bytes.len());
        }
    }
    report.undo_available = undo_bytes <= max_undo_asset_bytes;
    report.undo_warning = (!report.undo_available)
        .then(|| StructuredWarning::from(WarningDetail::UndoBudgetExceeded));

    incoming.replaced_asset_ids = old_work
        .replaced_asset_ids
        .iter()
        .filter(|id| preserved.contains(*id))
        .cloned()
        .collect();
    incoming.replaced_asset_source_hashes = old_work
        .replaced_asset_source_hashes
        .iter()
        .filter(|(id, _)| incoming.replaced_asset_ids.contains(*id))
        .map(|(id, h)| (id.clone(), h.clone()))
        .collect();
    incoming
        .replaced_asset_source_hashes
        .extend(refreshed_hashes);

    Ok(AssetMigration {
        claimed_existing_ids,
        taken_work_ids,
        planned_custom_ids,
        promoted_chrome_map,
        promoted_chrome_list,
        removed_old_asset_ids,
        overwrite_assets,
        new_assets,
    })
}
