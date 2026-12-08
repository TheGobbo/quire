//! Staged Replace Manuscript Source (`Wave 4F`, `OD-11`, `OD-12`).
//!
//! Replaces the active literary manuscript with an updated file (EPUB, DOCX, Markdown, TXT, or
//! HTML) while preserving typography, imposition, custom assets, fonts, front/back binder
//! inserts, and (by default) illustrations upgraded inside Quire. All policy choices live
//! strictly on `stage_replace_manuscript`; `apply_replace_manuscript` commits the exact staged
//! plan atomically in one undoable asset-delta step.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
use crate::importer::postprocess::normalize_heading_compare;
use crate::importer::zip_io::ZipBudget;
use crate::importer::{
    ImportContext, ImporterRegistry, SniffRejectionKind, SniffedSource, StructurePolicy,
};
use crate::model::{
    AddedPagePosition, Asset, AssetId, Block, DropCapStyle, ImageSpec, LiteraryNode, NodeId,
    PageArtworkFraming, PageDirection, PhysicalBook, Project, SourceFormat, SourceWritingMode,
    Work, WorkMetadata, image_source_caption, is_auto_excluded_boilerplate,
};
use crate::sha256::{sha256_bytes, sha256_hex};
use crate::trace::Stopwatch;

use super::{AssetDeltaSnapshot, ProjectSnapshot, QuireSession, StructureReport, TreeSnapshot};

const MAX_DISPLAY_ITEMS: usize = 50;

/// How staged Replace Manuscript Source resolves illustrations that were previously replaced in
/// Quire when the incoming manuscript carries different bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReplaceImageConflictPolicy {
    /// Keep the existing Quire-replaced high-res artwork bytes (0 undo bytes; default).
    #[default]
    PreserveQuireReplaced,
    /// Overwrite with the incoming manuscript's image bytes (old bytes move into undo delta).
    OverwriteWithIncoming,
}

/// How staged Replace Manuscript Source handles layout chrome slots referencing an old book asset
/// absent from the incoming manuscript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChromeAssetPolicy {
    /// Promote unmatched old book chrome assets into `project.custom_assets` under a collision-safe
    /// `promoted/<id>` key (falling back to clearing if archive headroom is exceeded).
    #[default]
    PromoteToCustom,
    /// Clear unmatched book chrome slots back to typographic fallback.
    ClearUnmatched,
}

/// All migration policy choices live strictly on `stage_replace_manuscript` so the dry-run report
/// always reflects 100% of what `apply_replace_manuscript` commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ReplaceManuscriptStageOptions {
    /// Keep per-chapter `leading_delta_pt` and `tracking_em` nudges on matched chapters
    /// (default `false`: reset nudges because edited prose changes line wraps).
    #[serde(default)]
    pub preserve_nudges: bool,
    /// Conflict policy for book illustrations previously replaced in Quire.
    #[serde(default)]
    pub image_conflict_policy: ReplaceImageConflictPolicy,
    /// Handling for layout chrome slots referencing unmatched old book assets.
    #[serde(default)]
    pub chrome_asset_policy: ChromeAssetPolicy,
    /// Optional explicit heading-splitting policy applied while parsing the incoming manuscript.
    #[serde(default)]
    pub structure_policy: StructurePolicy,
}

/// Exact arguments accepted by `apply_replace_manuscript` (zero divergent policy flags at apply).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ApplyReplaceManuscriptArgs {
    pub stage_id: String,
    pub expected_state_version: u64,
    pub source_digest: String,
}

/// Outcome of mapping multi-volume physical splits onto the incoming manuscript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SplitsMigrationStatus {
    Preserved,
    ResetToSingleVolume,
}

/// One illustration previously replaced in Quire whose incoming manuscript bytes differ (`OD-11`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceImageConflict {
    pub asset_id: AssetId,
    pub incoming_asset_id: AssetId,
    pub resolution: ReplaceImageConflictPolicy,
}

/// Action taken for a layout chrome slot that pointed to an old book asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChromeAssetAction {
    Preserved,
    PromotedToCustom,
    Cleared,
}

/// Per-asset summary of how a book-asset chrome binding migrates during Replace Source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChromeAssetMigrationItem {
    pub original_asset_id: AssetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub target_asset_id: Option<AssetId>,
    pub action: ChromeAssetAction,
}

/// Complete dry-run report returned by `stage_replace_manuscript`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceManuscriptStageReport {
    pub stage_id: String,
    pub state_version: u64,
    pub source_digest: String,
    pub options: ReplaceManuscriptStageOptions,
    pub before_chapters: usize,
    pub after_chapters: usize,
    pub matched_chapters: usize,
    pub matched_by_position_fallback: usize,
    pub added_chapters: Vec<String>,
    pub added_chapters_omitted: usize,
    pub removed_chapters: Vec<String>,
    pub removed_chapters_omitted: usize,
    pub splits_status: SplitsMigrationStatus,
    pub replaced_image_conflicts: Vec<ReplaceImageConflict>,
    pub replaced_image_conflicts_omitted: usize,
    pub lost_containers: Vec<String>,
    pub lost_containers_omitted: usize,
    pub lost_user_renames_or_exclusions: Vec<String>,
    pub lost_user_renames_or_exclusions_omitted: usize,
    pub chrome_assets: Vec<ChromeAssetMigrationItem>,
    pub chrome_assets_omitted: usize,
    pub images_preserved_overrides: usize,
    pub images_dropped_overrides: usize,
    pub chapter_overrides_migrated: usize,
    pub chapter_overrides_dropped: usize,
    pub divider_overrides_migrated: usize,
    pub divider_overrides_dropped: usize,
    pub added_pages_preserved: usize,
    pub added_pages_dropped: Vec<String>,
    pub added_pages_dropped_omitted: usize,
    pub keep_with_next_cleared: usize,
    pub undo_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub undo_warning: Option<StructuredWarning>,
    pub import_warnings: Vec<String>,
    pub structured_import_warnings: Vec<StructuredWarning>,
}

/// At most one active staged manuscript replacement held on [`QuireSession`].
/// Stores ZERO bytes for Tier 1 exact-content-matched or preserved Quire-replaced assets (`L8`).
pub(super) struct StagedReplaceManuscript {
    stage_id: String,
    state_version: u64,
    source_digest: String,
    incoming_tree: Vec<LiteraryNode>,
    next_node_id: u32,
    incoming_metadata: WorkMetadata,
    incoming_source_format: Option<SourceFormat>,
    incoming_source_page_direction: Option<PageDirection>,
    incoming_source_writing_mode: Option<SourceWritingMode>,
    incoming_detected_language: Option<String>,
    incoming_import_warnings: Vec<String>,
    incoming_structured_import_warnings: Vec<StructuredWarning>,
    incoming_structure_decision: Option<Box<crate::importer::StructureDecision>>,
    next_replaced_asset_ids: BTreeSet<AssetId>,
    next_replaced_asset_source_hashes: BTreeMap<AssetId, String>,
    planned_volumes: Vec<PhysicalBook>,
    planned_image_overrides: BTreeMap<AssetId, ImageSpec>,
    /// Old book assets to remove from `work.assets` (moved into undo `restore_assets`).
    removed_old_asset_ids: Vec<AssetId>,
    /// Strictly changed incoming assets overwriting an existing surviving `AssetId`.
    overwrite_assets: Vec<(AssetId, Asset)>,
    /// Brand-new unmatched incoming assets installed under collision-safe `AssetId`s.
    new_assets: Vec<(AssetId, Asset)>,
    /// `(old_book_asset_id, target_custom_asset_id)` entries promoted into `project.custom_assets`.
    promoted_chrome: Vec<(AssetId, AssetId)>,
}

enum IncomingAssetResolution {
    ReuseExistingUnchanged { surviving_id: AssetId },
    PreserveExistingConflict { surviving_id: AssetId },
    OverwriteExisting { surviving_id: AssetId },
    InstallNew { final_id: AssetId },
}

fn push_capped<T>(list: &mut Vec<T>, omitted: &mut usize, value: T) {
    if list.len() < MAX_DISPLAY_ITEMS {
        list.push(value);
    } else {
        *omitted = omitted.saturating_add(1);
    }
}

fn decode_sha256_hex(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.trim().as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let nibble = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let mut out = [0u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (dst, &[hi, lo]) in out.iter_mut().zip(pairs) {
        *dst = (nibble(hi)? << 4) | nibble(lo)?;
    }
    Some(out)
}

/// Rewrites every node ID in `nodes` so matched nodes keep their existing `old_id` and unmatched
/// newly added nodes receive strictly monotonic IDs starting at `*alloc_next_id` (`W4F-02`).
fn rewrite_tree_node_ids(
    nodes: &mut [LiteraryNode],
    incoming_to_final: &mut HashMap<NodeId, NodeId>,
    used_final: &mut HashSet<NodeId>,
    alloc_next_id: &mut u32,
) -> Result<(), SessionError> {
    for node in nodes {
        let final_id = if let Some(&mapped) = incoming_to_final.get(&node.id) {
            mapped
        } else {
            while used_final.contains(&NodeId(*alloc_next_id)) {
                *alloc_next_id = alloc_next_id.checked_add(1).ok_or_else(|| {
                    SessionError::InvalidInput("node identifier space exhausted".into())
                })?;
            }
            let fresh = NodeId(*alloc_next_id);
            *alloc_next_id = alloc_next_id.checked_add(1).ok_or_else(|| {
                SessionError::InvalidInput("node identifier space exhausted".into())
            })?;
            used_final.insert(fresh);
            incoming_to_final.insert(node.id, fresh);
            fresh
        };
        node.id = final_id;
        rewrite_tree_node_ids(
            &mut node.children,
            incoming_to_final,
            used_final,
            alloc_next_id,
        )?;
    }
    Ok(())
}

/// Order-independent 3-pass Tier 1 matching over SHA-256 hash buckets (`W4F-11`):
/// Pass 1 exact `AssetId` -> Pass 2a unique basename -> Pass 2b unique stem -> Pass 3 sorted order.
fn match_tier1_buckets(
    inc_by_hash: &BTreeMap<[u8; 32], Vec<AssetId>>,
    old_by_hash: &BTreeMap<[u8; 32], Vec<AssetId>>,
    claimed_existing_ids: &mut BTreeSet<AssetId>,
    already_resolved: &BTreeMap<AssetId, IncomingAssetResolution>,
    bytes_match: impl Fn(&AssetId, &AssetId) -> bool,
) -> Vec<(AssetId, AssetId)> {
    let mut matches: BTreeMap<AssetId, AssetId> = BTreeMap::new();

    for (digest, inc_ids) in inc_by_hash {
        let Some(old_cands) = old_by_hash.get(digest) else {
            continue;
        };
        let mut rem_inc: Vec<&AssetId> = inc_ids
            .iter()
            .filter(|id| !already_resolved.contains_key(*id))
            .collect();
        if rem_inc.is_empty() {
            continue;
        }
        let mut rem_old: Vec<&AssetId> = old_cands
            .iter()
            .filter(|id| !claimed_existing_ids.contains(*id))
            .collect();
        if rem_old.is_empty() {
            continue;
        }

        // Pass 1: Exact `AssetId` match.
        let old_set: HashSet<&AssetId> = rem_old.iter().copied().collect();
        let mut pass_matched: HashSet<&AssetId> = HashSet::new();
        for &inc_id in &rem_inc {
            if old_set.contains(inc_id)
                && !claimed_existing_ids.contains(inc_id)
                && bytes_match(inc_id, inc_id)
            {
                claimed_existing_ids.insert(inc_id.clone());
                matches.insert(inc_id.clone(), inc_id.clone());
                pass_matched.insert(inc_id);
            }
        }
        rem_inc.retain(|id| !pass_matched.contains(id));
        rem_old.retain(|id| !claimed_existing_ids.contains(*id));
        if rem_inc.is_empty() || rem_old.is_empty() {
            continue;
        }

        // Pass 2a: Unique case-insensitive basename match within this byte-identical group.
        {
            let mut inc_counts: HashMap<String, usize> = HashMap::new();
            for &id in &rem_inc {
                let bn = normalized_basename(&id.0);
                if !bn.is_empty() {
                    *inc_counts.entry(bn).or_insert(0) += 1;
                }
            }
            let mut old_by_key: HashMap<String, Vec<&AssetId>> = HashMap::new();
            for &id in &rem_old {
                let bn = normalized_basename(&id.0);
                if !bn.is_empty() {
                    old_by_key.entry(bn).or_default().push(id);
                }
            }
            pass_matched.clear();
            for &inc_id in &rem_inc {
                let bn = normalized_basename(&inc_id.0);
                if bn.is_empty() || inc_counts.get(&bn).copied().unwrap_or(0) != 1 {
                    continue;
                }
                let Some(cands) = old_by_key.get(&bn) else {
                    continue;
                };
                if cands.len() == 1
                    && !claimed_existing_ids.contains(cands[0])
                    && bytes_match(inc_id, cands[0])
                {
                    let old_id = cands[0];
                    claimed_existing_ids.insert(old_id.clone());
                    matches.insert(inc_id.clone(), old_id.clone());
                    pass_matched.insert(inc_id);
                }
            }
            rem_inc.retain(|id| !pass_matched.contains(id));
            rem_old.retain(|id| !claimed_existing_ids.contains(*id));
        }
        if rem_inc.is_empty() || rem_old.is_empty() {
            continue;
        }

        // Pass 2b: Unique case-insensitive stem match within this byte-identical group.
        {
            let mut inc_counts: HashMap<String, usize> = HashMap::new();
            for &id in &rem_inc {
                let st = normalized_stem(&id.0);
                if !st.is_empty() {
                    *inc_counts.entry(st).or_insert(0) += 1;
                }
            }
            let mut old_by_key: HashMap<String, Vec<&AssetId>> = HashMap::new();
            for &id in &rem_old {
                let st = normalized_stem(&id.0);
                if !st.is_empty() {
                    old_by_key.entry(st).or_default().push(id);
                }
            }
            pass_matched.clear();
            for &inc_id in &rem_inc {
                let st = normalized_stem(&inc_id.0);
                if st.is_empty() || inc_counts.get(&st).copied().unwrap_or(0) != 1 {
                    continue;
                }
                let Some(cands) = old_by_key.get(&st) else {
                    continue;
                };
                if cands.len() == 1
                    && !claimed_existing_ids.contains(cands[0])
                    && bytes_match(inc_id, cands[0])
                {
                    let old_id = cands[0];
                    claimed_existing_ids.insert(old_id.clone());
                    matches.insert(inc_id.clone(), old_id.clone());
                    pass_matched.insert(inc_id);
                }
            }
            rem_inc.retain(|id| !pass_matched.contains(id));
            rem_old.retain(|id| !claimed_existing_ids.contains(*id));
        }
        if rem_inc.is_empty() || rem_old.is_empty() {
            continue;
        }

        // Pass 3: Deterministic sorted order (`inc_ids` and `old_cands` come from `BTreeMap`s).
        for &inc_id in &rem_inc {
            if let Some(&old_id) = rem_old
                .iter()
                .find(|&&oid| !claimed_existing_ids.contains(oid) && bytes_match(inc_id, oid))
            {
                claimed_existing_ids.insert(old_id.clone());
                matches.insert(inc_id.clone(), old_id.clone());
            }
        }
    }

    matches.into_iter().collect()
}

fn normalized_basename(raw: &str) -> String {
    raw.rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase()
}

fn normalized_stem(raw: &str) -> String {
    let base = normalized_basename(raw);
    match base.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => base,
    }
}

fn rewrite_block_asset_ids(blocks: &mut [Block], remap: &HashMap<AssetId, AssetId>) {
    if remap.is_empty() {
        return;
    }
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                if let Some(new_id) = remap.get(asset_id) {
                    *asset_id = new_id.clone();
                }
            }
            Block::BlockQuote(inner) => rewrite_block_asset_ids(inner, remap),
            _ => {}
        }
    }
}

fn rewrite_tree_asset_ids(nodes: &mut [LiteraryNode], remap: &HashMap<AssetId, AssetId>) {
    if remap.is_empty() {
        return;
    }
    for node in nodes {
        rewrite_block_asset_ids(&mut node.blocks, remap);
        rewrite_tree_asset_ids(&mut node.children, remap);
    }
}

fn collect_containers<'a>(nodes: &'a [LiteraryNode], out: &mut Vec<&'a LiteraryNode>) {
    for node in nodes {
        if !node.children.is_empty() {
            out.push(node);
            collect_containers(&node.children, out);
        }
    }
}

fn first_matched_descendant_leaf(
    node: &LiteraryNode,
    old_to_new_leaf: &HashMap<NodeId, NodeId>,
) -> Option<NodeId> {
    if node.children.is_empty() {
        return old_to_new_leaf.get(&node.id).copied();
    }
    for child in &node.children {
        if let Some(new_leaf_id) = first_matched_descendant_leaf(child, old_to_new_leaf) {
            return Some(new_leaf_id);
        }
    }
    None
}

fn build_leaf_ancestor_containers(
    nodes: &[LiteraryNode],
    trail: &mut Vec<(NodeId, crate::model::NodeKind, bool)>,
    out: &mut HashMap<NodeId, Vec<(NodeId, crate::model::NodeKind, bool)>>,
) {
    for node in nodes {
        if node.children.is_empty() {
            out.insert(node.id, trail.clone());
        } else {
            trail.push((
                node.id,
                node.kind,
                normalize_heading_compare(&node.title).is_empty(),
            ));
            build_leaf_ancestor_containers(&node.children, trail, out);
            trail.pop();
        }
    }
}

fn max_tree_node_id(nodes: &[LiteraryNode]) -> u32 {
    nodes
        .iter()
        .map(|n| n.id.0.max(max_tree_node_id(&n.children)))
        .max()
        .unwrap_or(0)
}

fn allocate_collision_safe_id(
    orig: &AssetId,
    prefix: &str,
    taken: &BTreeSet<AssetId>,
    other_taken: &BTreeSet<AssetId>,
) -> Result<AssetId, SessionError> {
    let is_taken = |cand: &AssetId| taken.contains(cand) || other_taken.contains(cand);
    let first = AssetId(format!("{prefix}/{}", orig.0));
    if !is_taken(&first) {
        return Ok(first);
    }
    for n in 2..=100_000u32 {
        let cand = AssetId(format!("{prefix}-{n}/{}", orig.0));
        if !is_taken(&cand) {
            return Ok(cand);
        }
    }
    Err(SessionError::InvalidInput(
        "could not allocate a unique asset identifier during manuscript replacement".into(),
    ))
}

fn build_title_rank_keys(nodes: &[&LiteraryNode]) -> Vec<Option<(String, usize)>> {
    let mut counts: HashMap<String, usize> = HashMap::with_capacity(nodes.len());
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        let norm = normalize_heading_compare(&node.title);
        if norm.is_empty() {
            out.push(None);
            continue;
        }
        let rank = counts.entry(norm.clone()).or_insert(0);
        let cur = *rank;
        *rank += 1;
        out.push(Some((norm, cur)));
    }
    out
}

/// Opening prose fingerprint used to pair untitled chapters 1-to-1 across Replace Source even when
/// chapters are inserted, removed, or reordered.
fn untitled_content_fingerprint(node: &LiteraryNode) -> Option<String> {
    if !normalize_heading_compare(&node.title).is_empty() {
        return None;
    }
    // 240 chars covers the opening 1-2 sentences of a chapter (enough to distinguish untitled
    // chapters reliably while keeping fingerprint hashing strictly O(1)-bounded per leaf).
    const MAX_FINGERPRINT_CHARS: usize = 240;
    let mut out = String::new();
    let mut chars = 0usize;
    for block in &node.blocks {
        let piece = crate::importer::postprocess::collapse_ws(&block.plain_text());
        if piece.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
            chars += 1;
            if chars >= MAX_FINGERPRINT_CHARS {
                return Some(out);
            }
        }
        for ch in piece.chars().flat_map(char::to_lowercase) {
            out.push(ch);
            chars += 1;
            if chars >= MAX_FINGERPRINT_CHARS {
                return Some(out);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn build_untitled_content_rank_keys(
    nodes: &[&LiteraryNode],
    already_matched: &HashMap<NodeId, NodeId>,
) -> Vec<Option<(String, usize)>> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        if already_matched.contains_key(&node.id) {
            out.push(None);
            continue;
        }
        let Some(fp) = untitled_content_fingerprint(node) else {
            out.push(None);
            continue;
        };
        let rank = counts.entry(fp.clone()).or_insert(0);
        let cur = *rank;
        *rank += 1;
        out.push(Some((fp, cur)));
    }
    out
}

fn remap_chrome_slot(
    slot: &mut Option<AssetId>,
    promoted: &HashMap<AssetId, AssetId>,
    cleared: &HashSet<AssetId>,
) -> bool {
    let Some(id) = slot.as_ref() else {
        return false;
    };
    if let Some(target) = promoted.get(id) {
        *slot = Some(target.clone());
        false
    } else if cleared.contains(id) {
        *slot = None;
        true
    } else {
        false
    }
}

fn apply_chrome_remapping(
    vol: &mut PhysicalBook,
    promoted: &HashMap<AssetId, AssetId>,
    cleared: &HashSet<AssetId>,
) {
    if remap_chrome_slot(&mut vol.layout.title_page_asset, promoted, cleared) {
        vol.layout.title_page_framing = PageArtworkFraming::default();
    }
    if remap_chrome_slot(&mut vol.layout.end_page_asset, promoted, cleared) {
        vol.layout.end_page_framing = PageArtworkFraming::default();
    }
    remap_chrome_slot(&mut vol.layout.scene_break_asset, promoted, cleared);
    remap_chrome_slot(
        &mut vol.layout.chapter_heading_ornament_asset,
        promoted,
        cleared,
    );

    let mut removed_dividers = Vec::new();
    for (&nid, aid) in &mut vol.layout.divider_page_assets {
        if let Some(target) = promoted.get(aid) {
            *aid = target.clone();
        } else if cleared.contains(aid) {
            removed_dividers.push(nid);
        }
    }
    for nid in removed_dividers {
        vol.layout.divider_page_assets.remove(&nid);
        vol.layout.divider_page_framings.remove(&nid);
    }

    for page in &mut vol.layout.added_pages {
        if remap_chrome_slot(&mut page.asset_id, promoted, cleared) {
            page.framing = PageArtworkFraming::default();
        }
    }

    if let DropCapStyle::WoodcutImages {
        ref mut assets_by_letter,
        ..
    } = vol.layout.drop_cap
    {
        let had_entries = !assets_by_letter.is_empty();
        let mut to_remove = Vec::new();
        for (&ch, aid) in assets_by_letter.iter_mut() {
            if let Some(target) = promoted.get(aid) {
                *aid = target.clone();
            } else if cleared.contains(aid) {
                to_remove.push(ch);
            }
        }
        for ch in to_remove {
            assets_by_letter.remove(&ch);
        }
        if had_entries && assets_by_letter.is_empty() {
            vol.layout.drop_cap = DropCapStyle::None;
        }
    }

    let mut empty_overrides = Vec::new();
    for (&nid, ov) in &mut vol.layout.chapter_overrides {
        remap_chrome_slot(&mut ov.drop_cap_asset, promoted, cleared);
        if ov.leading_delta_pt.abs() < 1e-9
            && ov.tracking_em.abs() < 1e-9
            && ov.drop_cap_asset.is_none()
        {
            empty_overrides.push(nid);
        }
    }
    for nid in empty_overrides {
        vol.layout.chapter_overrides.remove(&nid);
    }
}

struct VolumeMigrationStats {
    chapter_overrides_migrated: usize,
    chapter_overrides_dropped: usize,
    divider_overrides_migrated: usize,
    divider_overrides_dropped: usize,
    added_pages_preserved: usize,
    added_pages_dropped: Vec<String>,
    added_pages_dropped_omitted: usize,
    keep_with_next_cleared: usize,
}

fn migrate_volume_bindings(
    vol: &mut PhysicalBook,
    old_to_new_leaf: &HashMap<NodeId, NodeId>,
    old_to_new_container: &HashMap<NodeId, NodeId>,
    preserve_nudges: bool,
    stats: &mut VolumeMigrationStats,
) {
    // 1. Per-chapter overrides (`drop_cap_asset` migrated; nudges reset unless `preserve_nudges`).
    let old_overrides = std::mem::take(&mut vol.layout.chapter_overrides);
    for (old_nid, mut ov) in old_overrides {
        let Some(&new_nid) = old_to_new_leaf.get(&old_nid) else {
            stats.chapter_overrides_dropped += 1;
            continue;
        };
        if !preserve_nudges {
            ov.leading_delta_pt = 0.0;
            ov.tracking_em = 0.0;
        }
        let is_noop = ov.leading_delta_pt.abs() < 1e-9
            && ov.tracking_em.abs() < 1e-9
            && ov.drop_cap_asset.is_none();
        if is_noop {
            stats.chapter_overrides_dropped += 1;
        } else {
            vol.layout.chapter_overrides.insert(new_nid, ov);
            stats.chapter_overrides_migrated += 1;
        }
    }

    // 2. Clear `keep_with_next_blocks` (block indices shift after text edits).
    for indices in vol.layout.keep_with_next_blocks.values() {
        stats.keep_with_next_cleared = stats.keep_with_next_cleared.saturating_add(indices.len());
    }
    vol.layout.keep_with_next_blocks.clear();

    // 3. Divider assets & framings migrated by container `(normalize_heading_compare, rank)`.
    let old_div_assets = std::mem::take(&mut vol.layout.divider_page_assets);
    let old_div_framings = std::mem::take(&mut vol.layout.divider_page_framings);
    let mut handled_containers = HashSet::new();
    for (old_cid, aid) in old_div_assets {
        if let Some(&new_cid) = old_to_new_container.get(&old_cid) {
            vol.layout.divider_page_assets.insert(new_cid, aid);
            if let Some(framing) = old_div_framings.get(&old_cid) {
                vol.layout
                    .divider_page_framings
                    .insert(new_cid, framing.clone());
            }
            handled_containers.insert(old_cid);
            stats.divider_overrides_migrated += 1;
        } else {
            handled_containers.insert(old_cid);
            stats.divider_overrides_dropped += 1;
        }
    }
    for (old_cid, framing) in old_div_framings {
        if handled_containers.contains(&old_cid) {
            continue;
        }
        if let Some(&new_cid) = old_to_new_container.get(&old_cid) {
            vol.layout.divider_page_framings.insert(new_cid, framing);
            stats.divider_overrides_migrated += 1;
        } else {
            stats.divider_overrides_dropped += 1;
        }
    }

    // 4. Added pages: preserve book-level inserts; migrate or drop `AfterDivider` inserts.
    let old_pages = std::mem::take(&mut vol.layout.added_pages);
    for mut page in old_pages {
        match page.position {
            AddedPagePosition::AfterDivider { node_id } => {
                if let Some(&new_cid) = old_to_new_container.get(&node_id) {
                    page.position = AddedPagePosition::AfterDivider { node_id: new_cid };
                    vol.layout.added_pages.push(page);
                    stats.added_pages_preserved += 1;
                } else {
                    push_capped(
                        &mut stats.added_pages_dropped,
                        &mut stats.added_pages_dropped_omitted,
                        page.name,
                    );
                }
            }
            _ => {
                vol.layout.added_pages.push(page);
                stats.added_pages_preserved += 1;
            }
        }
    }
}

fn count_dropped_volume_bindings(vol: &PhysicalBook, stats: &mut VolumeMigrationStats) {
    stats.chapter_overrides_dropped += vol.layout.chapter_overrides.len();
    let div_keys: HashSet<NodeId> = vol
        .layout
        .divider_page_assets
        .keys()
        .chain(vol.layout.divider_page_framings.keys())
        .copied()
        .collect();
    stats.divider_overrides_dropped += div_keys.len();
    for indices in vol.layout.keep_with_next_blocks.values() {
        stats.keep_with_next_cleared = stats.keep_with_next_cleared.saturating_add(indices.len());
    }
    for page in &vol.layout.added_pages {
        push_capped(
            &mut stats.added_pages_dropped,
            &mut stats.added_pages_dropped_omitted,
            page.name.clone(),
        );
    }
}

impl QuireSession {
    /// Stages a literary manuscript replacement against the active project (`Wave 4F`, `OD-11`,
    /// `OD-12`). Validates every [`Project::validate`] invariant without cloning existing book or
    /// custom asset buffers, evicts unchanged incoming asset bytes immediately, and returns an
    /// exact dry-run migration report keyed by `stage_id`, `state_version`, and `source_digest`.
    pub fn stage_replace_manuscript(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        bytes: Vec<u8>,
        options: ReplaceManuscriptStageOptions,
    ) -> Result<ReplaceManuscriptStageReport, SessionError> {
        // Drop any prior staged plan immediately so re-staging frees memory right away and a
        // failed re-stage can never leave an older plan appliable (`W4F-03`).
        self.staged_replace = None;
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            self.require_editable_work("replace_manuscript_source")?;
            if bytes.len() > MAX_ARCHIVE_TOTAL_BYTES {
                return Err(SessionError::InvalidInput(format!(
                    "replacement manuscript exceeds maximum {} MiB limit",
                    MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024)
                )));
            }
            let importer = match registry.sniff(filename, &bytes) {
                Ok(SniffedSource::Literary(imp)) => imp,
                Ok(SniffedSource::Pdf) => {
                    return Err(SessionError::InvalidInput(
                        "PDF and .quire files cannot replace a literary manuscript source".into(),
                    ));
                }
                Err(rej) => {
                    if rej.kind == SniffRejectionKind::QuireArchive {
                        return Err(SessionError::InvalidInput(
                            "PDF and .quire files cannot replace a literary manuscript source"
                                .into(),
                        ));
                    }
                    return Err(SessionError::InvalidInput(rej.user_message));
                }
            };

            let source_digest = sha256_hex(&bytes);

            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename,
                structure_policy: options.structure_policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let mut incoming = importer
                .import_with_context(&bytes, &mut ctx)
                .map_err(SessionError::Import)?;
            drop(bytes);
            incoming.attach_import_warnings(warnings);
            incoming.validate().map_err(SessionError::InvalidInput)?;

            let project = self.project()?;
            let old_work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("replace_manuscript_source"))?;

            // 1. Leaf matching: `(normalize_heading_compare(title), occurrence_rank)`, followed by
            //    1-to-1 opening-prose fingerprints for unmatched untitled leaves, plus positional
            //    fallback when leaf counts match.
            let old_leaves = old_work.reading_order_nodes();
            let old_resolved = old_work.resolved_titles();
            let (
                before_chapters,
                after_chapters,
                matched_chapters,
                matched_by_position_fallback,
                added_chapters,
                added_chapters_omitted,
                removed_chapters,
                removed_chapters_omitted,
                mut lost_user_renames_or_exclusions,
                mut lost_user_renames_or_exclusions_omitted,
                lost_containers,
                lost_containers_omitted,
                old_to_new_leaf,
                new_to_old_leaf,
                old_to_new_container,
                next_node_id,
            ) = {
                let new_leaves = incoming.reading_order_nodes();
                let new_resolved = incoming.resolved_titles();
                let label_of =
                    |resolved: &HashMap<NodeId, String>, node: &LiteraryNode| -> String {
                        resolved
                            .get(&node.id)
                            .cloned()
                            .unwrap_or_else(|| node.title.clone())
                    };
                let before_chapters = old_leaves.len();
                let after_chapters = new_leaves.len();

                let old_leaf_keys = build_title_rank_keys(&old_leaves);
                let new_leaf_keys = build_title_rank_keys(&new_leaves);
                let new_by_key: HashMap<(String, usize), usize> = new_leaf_keys
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, key)| key.clone().map(|k| (k, idx)))
                    .collect();

                let mut raw_old_to_new_leaf: HashMap<NodeId, NodeId> = HashMap::new();
                let mut raw_new_to_old_leaf: HashMap<NodeId, NodeId> = HashMap::new();
                for (old_idx, key_opt) in old_leaf_keys.iter().enumerate() {
                    if let Some(key) = key_opt
                        && let Some(&new_idx) = new_by_key.get(key)
                    {
                        let oid = old_leaves[old_idx].id;
                        let nid = new_leaves[new_idx].id;
                        raw_old_to_new_leaf.insert(oid, nid);
                        raw_new_to_old_leaf.insert(nid, oid);
                    }
                }

                let old_untitled_keys =
                    build_untitled_content_rank_keys(&old_leaves, &raw_old_to_new_leaf);
                let new_untitled_keys =
                    build_untitled_content_rank_keys(&new_leaves, &raw_new_to_old_leaf);
                let new_untitled_by_key: HashMap<(String, usize), usize> = new_untitled_keys
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, key)| key.clone().map(|k| (k, idx)))
                    .collect();
                for (old_idx, key_opt) in old_untitled_keys.iter().enumerate() {
                    if let Some(key) = key_opt
                        && let Some(&new_idx) = new_untitled_by_key.get(key)
                    {
                        let oid = old_leaves[old_idx].id;
                        let nid = new_leaves[new_idx].id;
                        if !raw_old_to_new_leaf.contains_key(&oid)
                            && !raw_new_to_old_leaf.contains_key(&nid)
                        {
                            raw_old_to_new_leaf.insert(oid, nid);
                            raw_new_to_old_leaf.insert(nid, oid);
                        }
                    }
                }

                let mut matched_by_position_fallback = 0usize;
                let mut lost_user_renames_or_exclusions = Vec::new();
                let mut lost_user_renames_or_exclusions_omitted = 0usize;
                if old_leaves.len() == new_leaves.len() {
                    for i in 0..old_leaves.len() {
                        let oid = old_leaves[i].id;
                        let nid = new_leaves[i].id;
                        if !raw_old_to_new_leaf.contains_key(&oid)
                            && !raw_new_to_old_leaf.contains_key(&nid)
                        {
                            raw_old_to_new_leaf.insert(oid, nid);
                            raw_new_to_old_leaf.insert(nid, oid);
                            matched_by_position_fallback += 1;
                            if normalize_heading_compare(&old_leaves[i].title)
                                != normalize_heading_compare(&new_leaves[i].title)
                            {
                                push_capped(
                                    &mut lost_user_renames_or_exclusions,
                                    &mut lost_user_renames_or_exclusions_omitted,
                                    format!(
                                        "{} -> {}",
                                        label_of(&old_resolved, old_leaves[i]),
                                        label_of(&new_resolved, new_leaves[i])
                                    ),
                                );
                            }
                        }
                    }
                }

                let matched_chapters = raw_old_to_new_leaf.len();
                let mut added_chapters = Vec::new();
                let mut added_chapters_omitted = 0usize;
                for node in &new_leaves {
                    if !raw_new_to_old_leaf.contains_key(&node.id) {
                        push_capped(
                            &mut added_chapters,
                            &mut added_chapters_omitted,
                            label_of(&new_resolved, node),
                        );
                    }
                }
                let mut removed_chapters = Vec::new();
                let mut removed_chapters_omitted = 0usize;
                for node in &old_leaves {
                    if !raw_old_to_new_leaf.contains_key(&node.id) {
                        push_capped(
                            &mut removed_chapters,
                            &mut removed_chapters_omitted,
                            label_of(&old_resolved, node),
                        );
                    }
                }

                // 2. Container matching for divider overrides & `AfterDivider` added pages.
                let mut old_containers = Vec::new();
                collect_containers(&old_work.tree, &mut old_containers);
                let mut new_containers = Vec::new();
                collect_containers(&incoming.tree, &mut new_containers);
                let old_cont_keys = build_title_rank_keys(&old_containers);
                let new_cont_keys = build_title_rank_keys(&new_containers);
                let new_cont_by_key: HashMap<(String, usize), usize> = new_cont_keys
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, key)| key.clone().map(|k| (k, idx)))
                    .collect();

                let mut raw_old_to_new_container: HashMap<NodeId, NodeId> = HashMap::new();
                let mut raw_new_to_old_container: HashMap<NodeId, NodeId> = HashMap::new();
                for (old_idx, key_opt) in old_cont_keys.iter().enumerate() {
                    if let Some(key) = key_opt
                        && let Some(&new_idx) = new_cont_by_key.get(key)
                    {
                        let oid = old_containers[old_idx].id;
                        let cid = new_containers[new_idx].id;
                        raw_old_to_new_container.insert(oid, cid);
                        raw_new_to_old_container.insert(cid, oid);
                    }
                }

                // Pair unmatched untitled containers 1-to-1 via evidence from their first matched
                // descendant leaf (`DA-13`), preserving divider overrides on untitled Parts across
                // identical or count-changing re-imports.
                let has_unmatched_untitled = old_containers.iter().any(|c| {
                    !raw_old_to_new_container.contains_key(&c.id)
                        && normalize_heading_compare(&c.title).is_empty()
                });
                if has_unmatched_untitled {
                    let mut new_leaf_ancestors = HashMap::new();
                    build_leaf_ancestor_containers(
                        &incoming.tree,
                        &mut Vec::new(),
                        &mut new_leaf_ancestors,
                    );
                    for old_cont in &old_containers {
                        if raw_old_to_new_container.contains_key(&old_cont.id)
                            || !normalize_heading_compare(&old_cont.title).is_empty()
                        {
                            continue;
                        }
                        let Some(new_leaf_id) =
                            first_matched_descendant_leaf(old_cont, &raw_old_to_new_leaf)
                        else {
                            continue;
                        };
                        let Some(ancestors) = new_leaf_ancestors.get(&new_leaf_id) else {
                            continue;
                        };
                        let chosen = ancestors
                            .iter()
                            .rev()
                            .find(|&&(cid, kind, is_untitled)| {
                                is_untitled
                                    && kind == old_cont.kind
                                    && !raw_new_to_old_container.contains_key(&cid)
                            })
                            .or_else(|| {
                                ancestors.iter().rev().find(|&&(cid, _, is_untitled)| {
                                    is_untitled && !raw_new_to_old_container.contains_key(&cid)
                                })
                            });
                        if let Some(&(cid, _, _)) = chosen {
                            raw_old_to_new_container.insert(old_cont.id, cid);
                            raw_new_to_old_container.insert(cid, old_cont.id);
                        }
                    }
                }

                let mut lost_containers = Vec::new();
                let mut lost_containers_omitted = 0usize;
                for old_cont in &old_containers {
                    if !raw_old_to_new_container.contains_key(&old_cont.id) {
                        push_capped(
                            &mut lost_containers,
                            &mut lost_containers_omitted,
                            label_of(&old_resolved, old_cont),
                        );
                    }
                }

                // 2b. Reassign incoming tree `NodeId`s monotonically (`W4F-02`):
                //     - matched leaves & containers keep their existing `old_id`;
                //     - newly added nodes allocate strictly from `old_next_node_id` so deleted
                //       chapter IDs are never reused.
                let new_leaf_raw_ids: Vec<NodeId> = new_leaves.iter().map(|n| n.id).collect();
                let new_cont_raw_ids: Vec<NodeId> = new_containers.iter().map(|n| n.id).collect();
                let live_max = max_tree_node_id(&old_work.tree);
                let mut alloc_next_id = old_work
                    .next_node_id
                    .unwrap_or(0)
                    .max(live_max.saturating_add(1))
                    .max(1);
                let mut incoming_to_final: HashMap<NodeId, NodeId> = HashMap::new();
                let mut used_final: HashSet<NodeId> = HashSet::new();
                for raw_nid in new_leaf_raw_ids {
                    if let Some(&oid) = raw_new_to_old_leaf.get(&raw_nid)
                        && !incoming_to_final.contains_key(&raw_nid)
                        && used_final.insert(oid)
                    {
                        incoming_to_final.insert(raw_nid, oid);
                    }
                }
                for raw_cid in new_cont_raw_ids {
                    if let Some(&oid) = raw_new_to_old_container.get(&raw_cid)
                        && !incoming_to_final.contains_key(&raw_cid)
                        && used_final.insert(oid)
                    {
                        incoming_to_final.insert(raw_cid, oid);
                    }
                }
                drop(new_leaves);
                drop(new_containers);

                rewrite_tree_node_ids(
                    &mut incoming.tree,
                    &mut incoming_to_final,
                    &mut used_final,
                    &mut alloc_next_id,
                )?;
                incoming.next_node_id = Some(alloc_next_id);

                let old_to_new_leaf: HashMap<NodeId, NodeId> = raw_old_to_new_leaf
                    .into_iter()
                    .map(|(oid, raw_nid)| (oid, incoming_to_final[&raw_nid]))
                    .collect();
                let new_to_old_leaf: HashMap<NodeId, NodeId> = old_to_new_leaf
                    .iter()
                    .map(|(&oid, &final_nid)| (final_nid, oid))
                    .collect();
                let old_to_new_container: HashMap<NodeId, NodeId> = raw_old_to_new_container
                    .into_iter()
                    .map(|(oid, raw_cid)| (oid, incoming_to_final[&raw_cid]))
                    .collect();

                (
                    before_chapters,
                    after_chapters,
                    matched_chapters,
                    matched_by_position_fallback,
                    added_chapters,
                    added_chapters_omitted,
                    removed_chapters,
                    removed_chapters_omitted,
                    lost_user_renames_or_exclusions,
                    lost_user_renames_or_exclusions_omitted,
                    lost_containers,
                    lost_containers_omitted,
                    old_to_new_leaf,
                    new_to_old_leaf,
                    old_to_new_container,
                    alloc_next_id,
                )
            };

            // 3. Multi-volume splits planning.
            let old_included: HashSet<NodeId> = project.included_leaf_set(old_work);
            let new_leaves = incoming.reading_order_nodes();
            let default_new_ids = incoming.default_book_node_ids();
            let default_new_set: HashSet<NodeId> = default_new_ids.iter().copied().collect();
            let new_pos_by_id: HashMap<NodeId, usize> = new_leaves
                .iter()
                .enumerate()
                .map(|(idx, node)| (node.id, idx))
                .collect();

            let (splits_status, mut planned_volumes, collapsed_extra_volumes) =
                if project.volumes.len() <= 1 {
                    let mut vol = project.volumes[0].clone();
                    // Preserve user inclusion/exclusion choices on matched leaves identically to
                    // the multi-volume path (`M1`), using `default_new_set` for unmapped new leaves.
                    let preserved_ids: Vec<NodeId> = new_leaves
                        .iter()
                        .filter(|leaf| match new_to_old_leaf.get(&leaf.id) {
                            Some(&old_id) => old_included.contains(&old_id),
                            None => default_new_set.contains(&leaf.id),
                        })
                        .map(|leaf| leaf.id)
                        .collect();
                    vol.node_ids = if preserved_ids.is_empty() {
                        default_new_ids.clone()
                    } else {
                        preserved_ids
                    };
                    (SplitsMigrationStatus::Preserved, vec![vol], false)
                } else {
                    let old_node_map = old_work.node_map();
                    let mut bounds: Vec<(usize, usize)> = Vec::with_capacity(project.volumes.len());
                    let mut valid = true;
                    for vol in &project.volumes {
                        let Ok(expanded) =
                            Work::expand_node_ids_with_map(&vol.node_ids, &old_node_map)
                        else {
                            valid = false;
                            break;
                        };
                        let mapped_positions: Vec<usize> = expanded
                            .iter()
                            .filter_map(|oid| {
                                old_to_new_leaf
                                    .get(oid)
                                    .and_then(|nid| new_pos_by_id.get(nid))
                                    .copied()
                            })
                            .collect();
                        let (Some(&first), Some(&last)) =
                            (mapped_positions.first(), mapped_positions.last())
                        else {
                            valid = false;
                            break;
                        };
                        let min_p = mapped_positions.iter().copied().min().unwrap_or(first);
                        let max_p = mapped_positions.iter().copied().max().unwrap_or(last);
                        if first > last || min_p < first || max_p > last {
                            valid = false;
                            break;
                        }
                        if let Some(&(_, prev_last)) = bounds.last()
                            && prev_last >= first
                        {
                            valid = false;
                            break;
                        }
                        bounds.push((first, last));
                    }

                    let mut candidate_vols = Vec::with_capacity(project.volumes.len());
                    if valid {
                        let total_new = new_leaves.len();
                        let mut prev_end_exclusive = 0usize;
                        for (v_idx, (vol, &(first, last))) in
                            project.volumes.iter().zip(bounds.iter()).enumerate()
                        {
                            let slice_start = if v_idx == 0 { 0 } else { prev_end_exclusive };
                            let slice_end = if v_idx + 1 == project.volumes.len() {
                                total_new.saturating_sub(1)
                            } else {
                                last
                            };
                            prev_end_exclusive = slice_end + 1;

                            let mut next_ids = Vec::new();
                            for (pos, leaf) in new_leaves
                                .iter()
                                .enumerate()
                                .take(slice_end + 1)
                                .skip(slice_start)
                            {
                                let in_core_span = pos >= first && pos <= last;
                                // Mapped leaves only enter this volume when they were included in
                                // the previous book (`W4F-01`); unmapped brand-new leaves follow
                                // `default_new_set` (auto-excluding boilerplate).
                                let include = match new_to_old_leaf.get(&leaf.id) {
                                    Some(&old_id) => in_core_span && old_included.contains(&old_id),
                                    None => default_new_set.contains(&leaf.id),
                                };
                                if include {
                                    next_ids.push(leaf.id);
                                }
                            }
                            if next_ids.is_empty() {
                                valid = false;
                                break;
                            }
                            let mut cloned = vol.clone();
                            cloned.node_ids = next_ids;
                            candidate_vols.push(cloned);
                        }
                    }

                    if valid {
                        (SplitsMigrationStatus::Preserved, candidate_vols, false)
                    } else {
                        let mut vol1 = project.volumes[0].clone();
                        vol1.id = 1;
                        let preserved_ids: Vec<NodeId> = new_leaves
                            .iter()
                            .filter(|leaf| match new_to_old_leaf.get(&leaf.id) {
                                Some(&old_id) => old_included.contains(&old_id),
                                None => default_new_set.contains(&leaf.id),
                            })
                            .map(|leaf| leaf.id)
                            .collect();
                        vol1.node_ids = if preserved_ids.is_empty() {
                            default_new_ids.clone()
                        } else {
                            preserved_ids
                        };
                        (SplitsMigrationStatus::ResetToSingleVolume, vec![vol1], true)
                    }
                };
            drop(new_leaves);

            // Report manually excluded chapters that were lost/re-included, and manually included
            // boilerplate leaves that were dropped (`M1`).
            let new_included: HashSet<NodeId> = planned_volumes
                .iter()
                .flat_map(|v| v.node_ids.iter().copied())
                .collect();
            for leaf in &old_leaves {
                let is_boilerplate = is_auto_excluded_boilerplate(leaf);
                if !old_included.contains(&leaf.id) && !is_boilerplate {
                    let re_included = old_to_new_leaf
                        .get(&leaf.id)
                        .is_some_and(|nid| new_included.contains(nid));
                    if re_included || !old_to_new_leaf.contains_key(&leaf.id) {
                        push_capped(
                            &mut lost_user_renames_or_exclusions,
                            &mut lost_user_renames_or_exclusions_omitted,
                            old_resolved
                                .get(&leaf.id)
                                .cloned()
                                .unwrap_or_else(|| leaf.title.clone()),
                        );
                    }
                } else if old_included.contains(&leaf.id) && is_boilerplate {
                    let still_included = old_to_new_leaf
                        .get(&leaf.id)
                        .is_some_and(|nid| new_included.contains(nid));
                    if !still_included {
                        push_capped(
                            &mut lost_user_renames_or_exclusions,
                            &mut lost_user_renames_or_exclusions_omitted,
                            old_resolved
                                .get(&leaf.id)
                                .cloned()
                                .unwrap_or_else(|| leaf.title.clone()),
                        );
                    }
                }
            }

            // 4. Content-first 1-to-1 exclusive 3-tier image matcher (`OD-11`, `W4F-04`, `W4F-11`, `W4F-14`).
            let old_assets = &old_work.assets.items;
            // Index persisted pre-replacement source hashes for Quire-replaced assets (`W4F-04`).
            let mut replaced_source_by_hash: BTreeMap<[u8; 32], Vec<AssetId>> = BTreeMap::new();
            for (old_id, hex_hash) in &old_work.replaced_asset_source_hashes {
                if old_work.replaced_asset_ids.contains(old_id)
                    && old_assets.contains_key(old_id)
                    && let Some(digest) = decode_sha256_hex(hex_hash)
                {
                    replaced_source_by_hash
                        .entry(digest)
                        .or_default()
                        .push(old_id.clone());
                }
            }

            // Bucket by byte length before hashing so unique-sized images never burn WASM CPU (`W4F-14`).
            let old_lens: HashSet<usize> = old_assets.values().map(|a| a.bytes.len()).collect();
            let inc_lens: HashSet<usize> = incoming
                .assets
                .items
                .values()
                .map(|a| a.bytes.len())
                .collect();
            let mut old_by_hash: BTreeMap<[u8; 32], Vec<AssetId>> = BTreeMap::new();
            for (old_id, old_asset) in old_assets {
                if inc_lens.contains(&old_asset.bytes.len()) {
                    let digest = sha256_bytes(&old_asset.bytes);
                    old_by_hash.entry(digest).or_default().push(old_id.clone());
                }
            }
            let has_replaced_source_hashes = !replaced_source_by_hash.is_empty();
            let mut inc_by_hash: BTreeMap<[u8; 32], Vec<AssetId>> = BTreeMap::new();
            for (inc_id, inc_asset) in &incoming.assets.items {
                if has_replaced_source_hashes || old_lens.contains(&inc_asset.bytes.len()) {
                    let digest = sha256_bytes(&inc_asset.bytes);
                    inc_by_hash.entry(digest).or_default().push(inc_id.clone());
                }
            }

            let mut claimed_existing_ids: BTreeSet<AssetId> = BTreeSet::new();
            let mut resolutions: BTreeMap<AssetId, IncomingAssetResolution> = BTreeMap::new();
            let mut replaced_image_conflicts: Vec<ReplaceImageConflict> = Vec::new();
            let mut replaced_image_conflicts_omitted = 0usize;

            // Tier 1a: Exact SHA-256 + byte equality against current `work.assets` (3-pass order-independent).
            let tier1a_matches = match_tier1_buckets(
                &inc_by_hash,
                &old_by_hash,
                &mut claimed_existing_ids,
                &resolutions,
                |inc_id, old_id| {
                    old_assets
                        .get(old_id)
                        .zip(incoming.assets.items.get(inc_id))
                        .is_some_and(|(o, i)| o.bytes == i.bytes)
                },
            );
            for (inc_id, surviving_id) in tier1a_matches {
                resolutions.insert(
                    inc_id,
                    IncomingAssetResolution::ReuseExistingUnchanged { surviving_id },
                );
            }

            // Tier 1b: Exact SHA-256 match against persisted original pre-replacement source hashes
            // so shifted DOCX/EPUB images still bind to their Quire-replaced high-res artwork (`W4F-04`).
            if has_replaced_source_hashes {
                let tier1b_matches = match_tier1_buckets(
                    &inc_by_hash,
                    &replaced_source_by_hash,
                    &mut claimed_existing_ids,
                    &resolutions,
                    |_, _| true,
                );
                for (inc_id, surviving_id) in tier1b_matches {
                    push_capped(
                        &mut replaced_image_conflicts,
                        &mut replaced_image_conflicts_omitted,
                        ReplaceImageConflict {
                            asset_id: surviving_id.clone(),
                            incoming_asset_id: inc_id.clone(),
                            resolution: options.image_conflict_policy,
                        },
                    );
                    let res = match options.image_conflict_policy {
                        ReplaceImageConflictPolicy::PreserveQuireReplaced => {
                            IncomingAssetResolution::PreserveExistingConflict { surviving_id }
                        }
                        ReplaceImageConflictPolicy::OverwriteWithIncoming => {
                            IncomingAssetResolution::OverwriteExisting { surviving_id }
                        }
                    };
                    resolutions.insert(inc_id, res);
                }
            }

            // Tier 2: Unclaimed exact `AssetId` with different bytes.
            for inc_id in incoming.assets.items.keys() {
                if resolutions.contains_key(inc_id) {
                    continue;
                }
                if old_assets.contains_key(inc_id) && !claimed_existing_ids.contains(inc_id) {
                    claimed_existing_ids.insert(inc_id.clone());
                    let res = if old_work.replaced_asset_ids.contains(inc_id) {
                        push_capped(
                            &mut replaced_image_conflicts,
                            &mut replaced_image_conflicts_omitted,
                            ReplaceImageConflict {
                                asset_id: inc_id.clone(),
                                incoming_asset_id: inc_id.clone(),
                                resolution: options.image_conflict_policy,
                            },
                        );
                        match options.image_conflict_policy {
                            ReplaceImageConflictPolicy::PreserveQuireReplaced => {
                                IncomingAssetResolution::PreserveExistingConflict {
                                    surviving_id: inc_id.clone(),
                                }
                            }
                            ReplaceImageConflictPolicy::OverwriteWithIncoming => {
                                IncomingAssetResolution::OverwriteExisting {
                                    surviving_id: inc_id.clone(),
                                }
                            }
                        }
                    } else {
                        IncomingAssetResolution::OverwriteExisting {
                            surviving_id: inc_id.clone(),
                        }
                    };
                    resolutions.insert(inc_id.clone(), res);
                }
            }

            // Tier 3a: Unclaimed unique case-insensitive basename match.
            {
                let mut old_by_base: HashMap<String, Vec<AssetId>> = HashMap::new();
                for old_id in old_assets.keys() {
                    if !claimed_existing_ids.contains(old_id) {
                        let bn = normalized_basename(&old_id.0);
                        if !bn.is_empty() {
                            old_by_base.entry(bn).or_default().push(old_id.clone());
                        }
                    }
                }
                let mut inc_base_counts: HashMap<String, usize> = HashMap::new();
                for inc_id in incoming.assets.items.keys() {
                    if !resolutions.contains_key(inc_id) {
                        let bn = normalized_basename(&inc_id.0);
                        if !bn.is_empty() {
                            *inc_base_counts.entry(bn).or_insert(0) += 1;
                        }
                    }
                }
                for inc_id in incoming.assets.items.keys() {
                    if resolutions.contains_key(inc_id) {
                        continue;
                    }
                    let bn = normalized_basename(&inc_id.0);
                    if bn.is_empty() || inc_base_counts.get(&bn).copied().unwrap_or(0) != 1 {
                        continue;
                    }
                    let Some(cands) = old_by_base.get(&bn) else {
                        continue;
                    };
                    if cands.len() != 1 || claimed_existing_ids.contains(&cands[0]) {
                        continue;
                    }
                    let surviving_id = cands[0].clone();
                    claimed_existing_ids.insert(surviving_id.clone());
                    let res = if old_work.replaced_asset_ids.contains(&surviving_id) {
                        push_capped(
                            &mut replaced_image_conflicts,
                            &mut replaced_image_conflicts_omitted,
                            ReplaceImageConflict {
                                asset_id: surviving_id.clone(),
                                incoming_asset_id: inc_id.clone(),
                                resolution: options.image_conflict_policy,
                            },
                        );
                        match options.image_conflict_policy {
                            ReplaceImageConflictPolicy::PreserveQuireReplaced => {
                                IncomingAssetResolution::PreserveExistingConflict { surviving_id }
                            }
                            ReplaceImageConflictPolicy::OverwriteWithIncoming => {
                                IncomingAssetResolution::OverwriteExisting { surviving_id }
                            }
                        }
                    } else {
                        IncomingAssetResolution::OverwriteExisting { surviving_id }
                    };
                    resolutions.insert(inc_id.clone(), res);
                }
            }

            // Tier 3b: Unclaimed unique case-insensitive stem match.
            {
                let mut old_by_stem: HashMap<String, Vec<AssetId>> = HashMap::new();
                for old_id in old_assets.keys() {
                    if !claimed_existing_ids.contains(old_id) {
                        let st = normalized_stem(&old_id.0);
                        if !st.is_empty() {
                            old_by_stem.entry(st).or_default().push(old_id.clone());
                        }
                    }
                }
                let mut inc_stem_counts: HashMap<String, usize> = HashMap::new();
                for inc_id in incoming.assets.items.keys() {
                    if !resolutions.contains_key(inc_id) {
                        let st = normalized_stem(&inc_id.0);
                        if !st.is_empty() {
                            *inc_stem_counts.entry(st).or_insert(0) += 1;
                        }
                    }
                }
                for inc_id in incoming.assets.items.keys() {
                    if resolutions.contains_key(inc_id) {
                        continue;
                    }
                    let st = normalized_stem(&inc_id.0);
                    if st.is_empty() || inc_stem_counts.get(&st).copied().unwrap_or(0) != 1 {
                        continue;
                    }
                    let Some(cands) = old_by_stem.get(&st) else {
                        continue;
                    };
                    if cands.len() != 1 || claimed_existing_ids.contains(&cands[0]) {
                        continue;
                    }
                    let surviving_id = cands[0].clone();
                    claimed_existing_ids.insert(surviving_id.clone());
                    let res = if old_work.replaced_asset_ids.contains(&surviving_id) {
                        push_capped(
                            &mut replaced_image_conflicts,
                            &mut replaced_image_conflicts_omitted,
                            ReplaceImageConflict {
                                asset_id: surviving_id.clone(),
                                incoming_asset_id: inc_id.clone(),
                                resolution: options.image_conflict_policy,
                            },
                        );
                        match options.image_conflict_policy {
                            ReplaceImageConflictPolicy::PreserveQuireReplaced => {
                                IncomingAssetResolution::PreserveExistingConflict { surviving_id }
                            }
                            ReplaceImageConflictPolicy::OverwriteWithIncoming => {
                                IncomingAssetResolution::OverwriteExisting { surviving_id }
                            }
                        }
                    } else {
                        IncomingAssetResolution::OverwriteExisting { surviving_id }
                    };
                    resolutions.insert(inc_id.clone(), res);
                }
            }

            // Tier 4: Unmatched incoming assets (collision-safe rename against surviving + custom).
            let existing_custom_ids: BTreeSet<AssetId> =
                project.custom_assets.items.keys().cloned().collect();
            let mut taken_work_ids: BTreeSet<AssetId> = claimed_existing_ids.clone();
            for inc_id in incoming.assets.items.keys() {
                if resolutions.contains_key(inc_id) {
                    continue;
                }
                let final_id =
                    if !taken_work_ids.contains(inc_id) && !existing_custom_ids.contains(inc_id) {
                        inc_id.clone()
                    } else {
                        allocate_collision_safe_id(
                            inc_id,
                            "replaced",
                            &taken_work_ids,
                            &existing_custom_ids,
                        )?
                    };
                taken_work_ids.insert(final_id.clone());
                resolutions.insert(
                    inc_id.clone(),
                    IncomingAssetResolution::InstallNew { final_id },
                );
            }

            // Build incoming Block::Image remap and rewrite `incoming.tree` references.
            let mut incoming_ref_remap: HashMap<AssetId, AssetId> = HashMap::new();
            for (inc_id, res) in &resolutions {
                let target = match res {
                    IncomingAssetResolution::ReuseExistingUnchanged { surviving_id }
                    | IncomingAssetResolution::PreserveExistingConflict { surviving_id }
                    | IncomingAssetResolution::OverwriteExisting { surviving_id } => surviving_id,
                    IncomingAssetResolution::InstallNew { final_id } => final_id,
                };
                if target != inc_id {
                    incoming_ref_remap.insert(inc_id.clone(), target.clone());
                }
            }
            rewrite_tree_asset_ids(&mut incoming.tree, &incoming_ref_remap);

            // 5. Migrate volume bindings (`chapter_overrides`, `divider_page_*`, `added_pages`,
            //    `keep_with_next_blocks`).
            let mut vol_stats = VolumeMigrationStats {
                chapter_overrides_migrated: 0,
                chapter_overrides_dropped: 0,
                divider_overrides_migrated: 0,
                divider_overrides_dropped: 0,
                added_pages_preserved: 0,
                added_pages_dropped: Vec::new(),
                added_pages_dropped_omitted: 0,
                keep_with_next_cleared: 0,
            };
            for vol in &mut planned_volumes {
                migrate_volume_bindings(
                    vol,
                    &old_to_new_leaf,
                    &old_to_new_container,
                    options.preserve_nudges,
                    &mut vol_stats,
                );
            }
            if collapsed_extra_volumes {
                for extra_vol in project.volumes.iter().skip(1) {
                    count_dropped_volume_bindings(extra_vol, &mut vol_stats);
                }
            }

            // 6. Compute planned work-asset bytes & headroom for chrome promotion.
            let mut planned_work_asset_bytes = 0usize;
            let mut preserved_or_reused_old_ids: HashSet<AssetId> = HashSet::new();
            for (inc_id, res) in &resolutions {
                match res {
                    IncomingAssetResolution::ReuseExistingUnchanged { surviving_id }
                    | IncomingAssetResolution::PreserveExistingConflict { surviving_id } => {
                        preserved_or_reused_old_ids.insert(surviving_id.clone());
                        if let Some(a) = old_assets.get(surviving_id) {
                            planned_work_asset_bytes =
                                planned_work_asset_bytes.saturating_add(a.bytes.len());
                        }
                    }
                    IncomingAssetResolution::OverwriteExisting { .. }
                    | IncomingAssetResolution::InstallNew { .. } => {
                        if let Some(a) = incoming.assets.items.get(inc_id) {
                            planned_work_asset_bytes =
                                planned_work_asset_bytes.saturating_add(a.bytes.len());
                        }
                    }
                }
            }

            let ref_families = project.referenced_font_families();
            let font_bytes: usize = self
                .user_fonts
                .values()
                .chain(self.archive_fonts.values())
                .filter(|e| {
                    (e.face_count == 0 && self.is_font_quarantined(&e.digest))
                        || e.families_lower.iter().any(|f| ref_families.contains(f))
                })
                .map(|e| e.bytes.len())
                .sum();
            let current_custom_ref = project.referenced_custom_asset_ids();
            let current_custom_bytes: usize = project
                .custom_assets
                .items
                .iter()
                .filter(|(id, _)| current_custom_ref.contains(*id))
                .map(|(_, a)| a.bytes.len())
                .sum();
            let manifest_headroom: usize = 4 * 1024 * 1024;
            let base_used_bytes = planned_work_asset_bytes
                .saturating_add(current_custom_bytes)
                .saturating_add(font_bytes)
                .saturating_add(manifest_headroom);
            if base_used_bytes > MAX_ARCHIVE_TOTAL_BYTES {
                return Err(SessionError::ProjectArchiveFull {
                    max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                });
            }
            let mut promo_headroom: i64 = MAX_ARCHIVE_TOTAL_BYTES as i64 - base_used_bytes as i64;

            // 7. Layout chrome book assets (`layout_artwork_assets()` referencing old `work.assets`).
            //    Match `typeset/markup/assets.rs` precedence (`work.assets` wins over `custom_assets`)
            //    so a book asset shadowing a same-ID custom asset is handled accurately (`W4F-08`).
            let chrome_book_ids: BTreeSet<AssetId> = planned_volumes
                .iter()
                .flat_map(|v| v.layout.layout_artwork_assets())
                .filter(|aid| old_assets.contains_key(*aid))
                .cloned()
                .collect();

            let mut chrome_assets: Vec<ChromeAssetMigrationItem> = Vec::new();
            let mut chrome_assets_omitted = 0usize;
            let mut promoted_chrome_map: HashMap<AssetId, AssetId> = HashMap::new();
            let mut promoted_chrome_list: Vec<(AssetId, AssetId)> = Vec::new();
            let mut cleared_chrome_ids: HashSet<AssetId> = HashSet::new();
            let mut planned_custom_ids: BTreeSet<AssetId> = existing_custom_ids.clone();

            for orig_id in chrome_book_ids {
                if claimed_existing_ids.contains(&orig_id) {
                    push_capped(
                        &mut chrome_assets,
                        &mut chrome_assets_omitted,
                        ChromeAssetMigrationItem {
                            original_asset_id: orig_id.clone(),
                            target_asset_id: Some(orig_id),
                            action: ChromeAssetAction::Preserved,
                        },
                    );
                } else {
                    match options.chrome_asset_policy {
                        ChromeAssetPolicy::PromoteToCustom => {
                            let sz = old_assets
                                .get(&orig_id)
                                .map_or(0i64, |a| a.bytes.len() as i64);
                            if sz <= promo_headroom {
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
                                push_capped(
                                    &mut chrome_assets,
                                    &mut chrome_assets_omitted,
                                    ChromeAssetMigrationItem {
                                        original_asset_id: orig_id,
                                        target_asset_id: Some(target_id),
                                        action: ChromeAssetAction::PromotedToCustom,
                                    },
                                );
                            } else {
                                cleared_chrome_ids.insert(orig_id.clone());
                                push_capped(
                                    &mut chrome_assets,
                                    &mut chrome_assets_omitted,
                                    ChromeAssetMigrationItem {
                                        original_asset_id: orig_id,
                                        target_asset_id: None,
                                        action: ChromeAssetAction::Cleared,
                                    },
                                );
                            }
                        }
                        ChromeAssetPolicy::ClearUnmatched => {
                            cleared_chrome_ids.insert(orig_id.clone());
                            push_capped(
                                &mut chrome_assets,
                                &mut chrome_assets_omitted,
                                ChromeAssetMigrationItem {
                                    original_asset_id: orig_id,
                                    target_asset_id: None,
                                    action: ChromeAssetAction::Cleared,
                                },
                            );
                        }
                    }
                }
            }

            for vol in &mut planned_volumes {
                apply_chrome_remapping(vol, &promoted_chrome_map, &cleared_chrome_ids);
            }

            // 8. Migrate `project.image_overrides` (matching `work.assets` > `custom_assets` precedence).
            // Remap per-occurrence caption overrides semantically by (matched node, asset, source
            // caption / occurrence rank) instead of raw `node:block_index` equality, which shifts
            // whenever paragraphs are added or removed before a figure (`R3-01`).
            type AnchorDigest = [u8; 32];
            type AnchorPair = (Option<AnchorDigest>, Option<AnchorDigest>);
            struct OccurrenceInfo {
                key: String,
                caption: Option<String>,
                prev_anchor: Option<AnchorDigest>,
                next_anchor: Option<AnchorDigest>,
            }
            type OccurrenceList = Vec<OccurrenceInfo>;
            fn block_anchor_digest(block: &Block) -> Option<AnchorDigest> {
                if matches!(block, Block::Image { .. } | Block::SceneBreak) {
                    return None;
                }
                let norm = normalize_heading_compare(&block.plain_text());
                if norm.is_empty() {
                    return None;
                }
                Some(sha256_bytes(norm.as_bytes()))
            }
            fn collect_node_occurrences(
                node_id: NodeId,
                path_prefix: &[usize],
                blocks: &[Block],
                out: &mut HashMap<(NodeId, AssetId), OccurrenceList>,
            ) {
                for (idx, block) in blocks.iter().enumerate() {
                    let mut path = Vec::with_capacity(path_prefix.len() + 1);
                    path.extend_from_slice(path_prefix);
                    path.push(idx);
                    match block {
                        Block::Image { asset_id, .. } => {
                            let norm_caption = image_source_caption(blocks, idx)
                                .map(|c| normalize_heading_compare(&c.plain_text()))
                                .filter(|s| !s.is_empty());
                            let prev_anchor = idx
                                .checked_sub(1)
                                .and_then(|p| blocks.get(p))
                                .and_then(block_anchor_digest);
                            let next_anchor = blocks.get(idx + 1).and_then(block_anchor_digest);
                            out.entry((node_id, asset_id.clone())).or_default().push(
                                OccurrenceInfo {
                                    key: ImageSpec::occurrence_key_path(node_id, &path),
                                    caption: norm_caption,
                                    prev_anchor,
                                    next_anchor,
                                },
                            );
                        }
                        Block::BlockQuote(inner) => {
                            collect_node_occurrences(node_id, &path, inner, out);
                        }
                        _ => {}
                    }
                }
            }
            fn collect_tree_occurrences(
                nodes: &[LiteraryNode],
                out: &mut HashMap<(NodeId, AssetId), OccurrenceList>,
            ) {
                for node in nodes {
                    if !node.blocks.is_empty() {
                        collect_node_occurrences(node.id, &[], &node.blocks, out);
                    }
                    if !node.children.is_empty() {
                        collect_tree_occurrences(&node.children, out);
                    }
                }
            }
            fn match_node_asset_occurrences(
                old_uses: &[OccurrenceInfo],
                new_uses: &[OccurrenceInfo],
            ) -> HashMap<String, String> {
                let mut matched_old: Vec<Option<usize>> = vec![None; old_uses.len()];
                let mut claimed_new: Vec<bool> = vec![false; new_uses.len()];

                let mut old_by_cap: HashMap<&str, Vec<usize>> = HashMap::new();
                for (i, occ) in old_uses.iter().enumerate() {
                    if let Some(c) = occ.caption.as_deref() {
                        old_by_cap.entry(c).or_default().push(i);
                    }
                }
                let mut new_by_cap: HashMap<&str, Vec<usize>> = HashMap::new();
                for (j, occ) in new_uses.iter().enumerate() {
                    if let Some(c) = occ.caption.as_deref() {
                        new_by_cap.entry(c).or_default().push(j);
                    }
                }

                // Pass 1: unique normalized source-caption matches, plus equal-cardinality
                // duplicate-caption buckets paired in reading order.
                for (cap, old_idxs) in &old_by_cap {
                    if let Some(new_idxs) = new_by_cap.get(cap)
                        && old_idxs.len() == new_idxs.len()
                    {
                        for (&oi, &ni) in old_idxs.iter().zip(new_idxs.iter()) {
                            matched_old[oi] = Some(ni);
                            claimed_new[ni] = true;
                        }
                    }
                }

                // Pass 2: pair remaining unmatched UNCAPTIONED old occurrences ONLY with
                // remaining unmatched UNCAPTIONED new occurrences (`R3A-05`, `R4-03`, `F3`).
                // Never shift a captioned figure's override onto a different captioned or
                // uncaptioned figure, or an uncaptioned figure's override onto a captioned one.
                let rem_old_none: Vec<usize> = (0..old_uses.len())
                    .filter(|&i| matched_old[i].is_none() && old_uses[i].caption.is_none())
                    .collect();
                let rem_new_none: Vec<usize> = (0..new_uses.len())
                    .filter(|&j| !claimed_new[j] && new_uses[j].caption.is_none())
                    .collect();
                if !rem_old_none.is_empty() && rem_old_none.len() == rem_new_none.len() {
                    // Equal uncaptioned counts pair unambiguously in reading order.
                    for (oi, ni) in rem_old_none.into_iter().zip(rem_new_none) {
                        matched_old[oi] = Some(ni);
                        claimed_new[ni] = true;
                    }
                } else if !rem_old_none.is_empty() && !rem_new_none.is_empty() {
                    // Counts differ (`F3`): do NOT guess positionally. Only pair uncaptioned
                    // occurrences anchored unambiguously by unique adjacent prose blocks in
                    // the same node (non-empty `(prev, next)` pair first, then unique `next`),
                    // leaving ambiguous figures unmatched so stale overrides drop cleanly.
                    let mut old_by_pair: HashMap<AnchorPair, Vec<usize>> = HashMap::new();
                    for &oi in &rem_old_none {
                        let pair = (old_uses[oi].prev_anchor, old_uses[oi].next_anchor);
                        if pair.0.is_some() && pair.1.is_some() {
                            old_by_pair.entry(pair).or_default().push(oi);
                        }
                    }
                    let mut new_by_pair: HashMap<AnchorPair, Vec<usize>> = HashMap::new();
                    for &ni in &rem_new_none {
                        let pair = (new_uses[ni].prev_anchor, new_uses[ni].next_anchor);
                        if pair.0.is_some() && pair.1.is_some() {
                            new_by_pair.entry(pair).or_default().push(ni);
                        }
                    }
                    for (pair, old_idxs) in &old_by_pair {
                        if old_idxs.len() == 1
                            && let Some(new_idxs) = new_by_pair.get(pair)
                            && new_idxs.len() == 1
                        {
                            let oi = old_idxs[0];
                            let ni = new_idxs[0];
                            matched_old[oi] = Some(ni);
                            claimed_new[ni] = true;
                        }
                    }

                    let mut old_by_next: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
                    for &oi in &rem_old_none {
                        if let Some(next) = old_uses[oi].next_anchor {
                            old_by_next.entry(next).or_default().push(oi);
                        }
                    }
                    let mut new_by_next: HashMap<[u8; 32], Vec<usize>> = HashMap::new();
                    for &ni in &rem_new_none {
                        if let Some(next) = new_uses[ni].next_anchor {
                            new_by_next.entry(next).or_default().push(ni);
                        }
                    }
                    for (next, old_idxs) in &old_by_next {
                        if old_idxs.len() == 1
                            && let Some(new_idxs) = new_by_next.get(next)
                            && new_idxs.len() == 1
                        {
                            let oi = old_idxs[0];
                            let ni = new_idxs[0];
                            if matched_old[oi].is_none() && !claimed_new[ni] {
                                matched_old[oi] = Some(ni);
                                claimed_new[ni] = true;
                            }
                        }
                    }
                }

                let mut out = HashMap::new();
                for (oi, maybe_ni) in matched_old.into_iter().enumerate() {
                    if let Some(ni) = maybe_ni {
                        out.insert(old_uses[oi].key.clone(), new_uses[ni].key.clone());
                    }
                }
                out
            }

            let mut old_occurrences: HashMap<(NodeId, AssetId), OccurrenceList> = HashMap::new();
            collect_tree_occurrences(&old_work.tree, &mut old_occurrences);
            let mut incoming_occurrences: HashMap<(NodeId, AssetId), OccurrenceList> =
                HashMap::new();
            collect_tree_occurrences(&incoming.tree, &mut incoming_occurrences);

            let migrate_spec = |old_id: &AssetId,
                                target_id: &AssetId,
                                spec: &ImageSpec|
             -> (ImageSpec, usize) {
                let mut cloned = spec.clone();
                if cloned.occurrence_caption_overrides.is_empty() {
                    return (cloned, 0);
                }
                let old_overrides = std::mem::take(&mut cloned.occurrence_caption_overrides);
                let mut by_node_pair: BTreeMap<(NodeId, NodeId), Vec<(String, String)>> =
                    BTreeMap::new();
                let mut dropped_occ = 0usize;
                for (old_key, caption) in old_overrides {
                    let Some((old_node_id, _)) = ImageSpec::parse_occurrence_key(&old_key) else {
                        dropped_occ += 1;
                        continue;
                    };
                    let Some(&new_node_id) = old_to_new_leaf
                        .get(&old_node_id)
                        .or_else(|| old_to_new_container.get(&old_node_id))
                    else {
                        dropped_occ += 1;
                        continue;
                    };
                    by_node_pair
                        .entry((old_node_id, new_node_id))
                        .or_default()
                        .push((old_key, caption));
                }
                for ((old_node_id, new_node_id), entries) in by_node_pair {
                    let Some(old_uses) = old_occurrences.get(&(old_node_id, old_id.clone())) else {
                        dropped_occ += entries.len();
                        continue;
                    };
                    let Some(new_uses) =
                        incoming_occurrences.get(&(new_node_id, target_id.clone()))
                    else {
                        dropped_occ += entries.len();
                        continue;
                    };
                    let key_map = match_node_asset_occurrences(old_uses, new_uses);
                    for (old_key, caption) in entries {
                        if let Some(new_key) = key_map.get(&old_key) {
                            cloned
                                .occurrence_caption_overrides
                                .insert(new_key.clone(), caption);
                        } else {
                            dropped_occ += 1;
                        }
                    }
                }
                (cloned, dropped_occ)
            };
            let mut planned_image_overrides: BTreeMap<AssetId, ImageSpec> = BTreeMap::new();
            let mut images_preserved_overrides = 0usize;
            let mut images_dropped_overrides = 0usize;
            for (aid, spec) in &project.image_overrides {
                let target_id = if claimed_existing_ids.contains(aid) {
                    Some(aid.clone())
                } else if let Some(promoted_id) = promoted_chrome_map.get(aid) {
                    Some(promoted_id.clone())
                } else if !old_assets.contains_key(aid) && project.custom_assets.get(aid).is_some()
                {
                    Some(aid.clone())
                } else {
                    None
                };
                if let Some(target_id) = target_id {
                    let had_occ = !spec.occurrence_caption_overrides.is_empty();
                    let (migrated, dropped_occ) = migrate_spec(aid, &target_id, spec);
                    images_dropped_overrides = images_dropped_overrides.saturating_add(dropped_occ);
                    if had_occ && dropped_occ > 0 && migrated == ImageSpec::default() {
                        continue;
                    }
                    planned_image_overrides.insert(target_id, migrated);
                    images_preserved_overrides += 1;
                } else {
                    images_dropped_overrides += 1;
                }
            }

            // 9. Zero-clone validation of EVERY `Project::validate()` invariant before staging.
            Project::validate_literary_plan(
                &project.version,
                &incoming,
                &planned_volumes,
                &planned_image_overrides,
                |aid| taken_work_ids.contains(aid) || planned_custom_ids.contains(aid),
            )
            .map_err(SessionError::InvalidInput)?;

            // 10. Compute exact undo delta byte footprint (`OD-12`) & evict unchanged incoming bytes.
            let mut removed_old_asset_ids: Vec<AssetId> = Vec::new();
            let mut projected_undo_asset_bytes = 0usize;
            for (old_id, old_asset) in old_assets {
                if !claimed_existing_ids.contains(old_id) {
                    removed_old_asset_ids.push(old_id.clone());
                    projected_undo_asset_bytes =
                        projected_undo_asset_bytes.saturating_add(old_asset.bytes.len());
                } else if !preserved_or_reused_old_ids.contains(old_id) {
                    // Overwritten existing asset: old bytes will move into `restore_assets`.
                    projected_undo_asset_bytes =
                        projected_undo_asset_bytes.saturating_add(old_asset.bytes.len());
                }
            }

            let undo_available = projected_undo_asset_bytes <= self.max_undo_asset_bytes;
            let undo_warning = (!undo_available).then(StructuredWarning::undo_budget_exceeded);

            // Compute surviving `replaced_asset_ids` set & persisted original source hashes (`W4F-04`, `M2`).
            let next_replaced_asset_ids: BTreeSet<AssetId> = old_work
                .replaced_asset_ids
                .iter()
                .filter(|oid| preserved_or_reused_old_ids.contains(*oid))
                .cloned()
                .collect();
            let mut next_replaced_asset_source_hashes: BTreeMap<AssetId, String> = old_work
                .replaced_asset_source_hashes
                .iter()
                .filter(|(oid, _)| next_replaced_asset_ids.contains(*oid))
                .map(|(oid, hash)| (oid.clone(), hash.clone()))
                .collect();

            // Retain ONLY strictly new or byte-changed incoming assets in `StagedReplaceManuscript`
            // (evicting Tier 1 exact-content matches & `PreserveQuireReplaced` immediately!).
            let mut overwrite_assets: Vec<(AssetId, Asset)> = Vec::new();
            let mut new_assets: Vec<(AssetId, Asset)> = Vec::new();
            let mut staged_bytes = 0usize;
            let mut incoming_asset_map = std::mem::take(&mut incoming.assets.items);
            for (inc_id, res) in resolutions {
                match res {
                    IncomingAssetResolution::ReuseExistingUnchanged { .. } => {
                        // Drop immediately: 0 staged bytes!
                        let _ = incoming_asset_map.remove(&inc_id);
                    }
                    IncomingAssetResolution::PreserveExistingConflict { surviving_id } => {
                        // Drop bytes immediately (0 staged bytes), but refresh the persisted
                        // source hash to the incoming manuscript image's digest (`M2`) so a future
                        // revision that shifts filenames still matches this exact counterpart!
                        if let Some(asset) = incoming_asset_map.remove(&inc_id)
                            && next_replaced_asset_ids.contains(&surviving_id)
                        {
                            next_replaced_asset_source_hashes
                                .insert(surviving_id, sha256_hex(&asset.bytes));
                        }
                    }
                    IncomingAssetResolution::OverwriteExisting { surviving_id } => {
                        if let Some(asset) = incoming_asset_map.remove(&inc_id) {
                            staged_bytes = staged_bytes.saturating_add(asset.bytes.len());
                            overwrite_assets.push((surviving_id, asset));
                        }
                    }
                    IncomingAssetResolution::InstallNew { final_id } => {
                        if let Some(asset) = incoming_asset_map.remove(&inc_id) {
                            staged_bytes = staged_bytes.saturating_add(asset.bytes.len());
                            new_assets.push((final_id, asset));
                        }
                    }
                }
            }
            if staged_bytes > MAX_ARCHIVE_TOTAL_BYTES {
                return Err(SessionError::InvalidInput(format!(
                    "staged replacement image payload exceeds maximum {} MiB limit",
                    MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024)
                )));
            }

            self.next_batch_seq = self.next_batch_seq.wrapping_add(1);
            let stage_id = format!("replace-{}", self.next_batch_seq);
            let state_version = self.state_version;
            let import_warnings = incoming.import_warnings.clone();
            let structured_import_warnings = incoming.structured_import_warnings.clone();

            self.staged_replace = Some(StagedReplaceManuscript {
                stage_id: stage_id.clone(),
                state_version,
                source_digest: source_digest.clone(),
                incoming_tree: incoming.tree,
                next_node_id,
                incoming_metadata: incoming.metadata,
                incoming_source_format: incoming.source_format,
                incoming_source_page_direction: incoming.source_page_direction,
                incoming_source_writing_mode: incoming.source_writing_mode,
                incoming_detected_language: incoming.detected_language,
                incoming_import_warnings: incoming.import_warnings,
                incoming_structured_import_warnings: incoming.structured_import_warnings,
                incoming_structure_decision: incoming.structure_decision,
                next_replaced_asset_ids,
                next_replaced_asset_source_hashes,
                planned_volumes,
                planned_image_overrides,
                removed_old_asset_ids,
                overwrite_assets,
                new_assets,
                promoted_chrome: promoted_chrome_list,
            });

            Ok(ReplaceManuscriptStageReport {
                stage_id,
                state_version,
                source_digest,
                options,
                before_chapters,
                after_chapters,
                matched_chapters,
                matched_by_position_fallback,
                added_chapters,
                added_chapters_omitted,
                removed_chapters,
                removed_chapters_omitted,
                splits_status,
                replaced_image_conflicts,
                replaced_image_conflicts_omitted,
                lost_containers,
                lost_containers_omitted,
                lost_user_renames_or_exclusions,
                lost_user_renames_or_exclusions_omitted,
                chrome_assets,
                chrome_assets_omitted,
                images_preserved_overrides,
                images_dropped_overrides,
                chapter_overrides_migrated: vol_stats.chapter_overrides_migrated,
                chapter_overrides_dropped: vol_stats.chapter_overrides_dropped,
                divider_overrides_migrated: vol_stats.divider_overrides_migrated,
                divider_overrides_dropped: vol_stats.divider_overrides_dropped,
                added_pages_preserved: vol_stats.added_pages_preserved,
                added_pages_dropped: vol_stats.added_pages_dropped,
                added_pages_dropped_omitted: vol_stats.added_pages_dropped_omitted,
                keep_with_next_cleared: vol_stats.keep_with_next_cleared,
                undo_available,
                undo_warning,
                import_warnings,
                structured_import_warnings,
            })
        })();
        self.record_result("stage_replace_manuscript", &sw, res, |r| {
            format!(
                "input={input_bytes}B chapters={}->{} matched={} fallback={} conflicts={}",
                r.before_chapters,
                r.after_chapters,
                r.matched_chapters,
                r.matched_by_position_fallback,
                r.replaced_image_conflicts
                    .len()
                    .saturating_add(r.replaced_image_conflicts_omitted)
            )
        })
    }

    /// Commits the currently staged manuscript replacement in-place with zero-duplication move for
    /// surviving assets, verifying `stage_id`, `expected_state_version`, `source_digest`, final
    /// `Project::validate()`, archive headroom, and `OD-12` undo memory limits.
    pub fn apply_replace_manuscript(
        &mut self,
        args: ApplyReplaceManuscriptArgs,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("replace_manuscript_source")?;
            if args.expected_state_version != self.state_version {
                return Err(SessionError::StalePreview {
                    expected: args.expected_state_version,
                    actual: self.state_version,
                });
            }
            {
                let staged = self.staged_replace.as_ref().ok_or_else(|| {
                    SessionError::InvalidInput(
                        "no staged manuscript replacement is active; stage a replacement first"
                            .into(),
                    )
                })?;
                if staged.stage_id != args.stage_id {
                    return Err(SessionError::InvalidInput(format!(
                        "staged manuscript replacement '{}' not found or superseded; stage again",
                        args.stage_id
                    )));
                }
                if staged.source_digest != args.source_digest {
                    return Err(SessionError::InvalidInput(
                        "staged manuscript source_digest mismatch; stage the replacement again"
                            .into(),
                    ));
                }
                if staged.state_version != self.state_version {
                    return Err(SessionError::StalePreview {
                        expected: staged.state_version,
                        actual: self.state_version,
                    });
                }
            }

            let staged = self
                .staged_replace
                .take()
                .expect("validated staged_replace");
            let old_work_meta = self
                .capture_work_meta_snapshot()
                .ok_or(SessionError::NoProject)?;

            // Pre-validate and materialize promoted chrome clones BEFORE mutating `project`
            // so any missing asset aborts cleanly before touching `project.custom_assets` (`W4F-13`).
            let promoted_pairs: Vec<(AssetId, Asset)> = {
                let project = self.project()?;
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("replace_manuscript_source"))?;
                let mut pairs = Vec::with_capacity(staged.promoted_chrome.len());
                for (orig_id, target_id) in staged.promoted_chrome {
                    let asset = work
                        .assets
                        .get(&orig_id)
                        .cloned()
                        .ok_or_else(|| SessionError::AssetNotFound(orig_id.0.clone()))?;
                    pairs.push((target_id, asset));
                }
                pairs
            };

            let mut before_snap = ProjectSnapshot {
                action: "replace_manuscript_source".into(),
                tree: TreeSnapshot::Unchanged,
                volumes: Vec::new(),
                image_overrides: BTreeMap::new(),
                work_meta: Some(old_work_meta),
                asset_delta: AssetDeltaSnapshot {
                    restore_assets: Vec::new(),
                    remove_asset_ids: Vec::with_capacity(staged.new_assets.len()),
                    custom_assets_added: Vec::with_capacity(promoted_pairs.len()),
                    restore_custom_assets: Vec::new(),
                },
                replaced_asset_ids_delta: Vec::new(),
            };

            // Infallible swap block: records every delta directly into `before_snap` so any
            // post-swap validation or headroom rejection rolls back 100% atomically (`W4F-13`).
            {
                let project = self.project.as_mut().expect("validated active project");
                // 1. Promote unmatched book chrome assets into `project.custom_assets`.
                for (target_id, asset_clone) in promoted_pairs {
                    match project
                        .custom_assets
                        .items
                        .insert(target_id.clone(), asset_clone)
                    {
                        Some(prev) => before_snap
                            .asset_delta
                            .restore_custom_assets
                            .push((target_id, prev)),
                        None => before_snap.asset_delta.custom_assets_added.push(target_id),
                    }
                }

                // 2. Apply zero-duplication book asset moves & tree/metadata swap.
                let old_tree = {
                    let work = project.work_mut().expect("validated editable work");
                    for old_id in staged.removed_old_asset_ids {
                        if let Some(removed) = work.assets.items.remove(&old_id) {
                            before_snap
                                .asset_delta
                                .restore_assets
                                .push((old_id, removed));
                        }
                    }
                    for (surviving_id, new_asset) in staged.overwrite_assets {
                        if let Some(prev) =
                            work.assets.items.insert(surviving_id.clone(), new_asset)
                        {
                            before_snap
                                .asset_delta
                                .restore_assets
                                .push((surviving_id, prev));
                        } else {
                            before_snap.asset_delta.remove_asset_ids.push(surviving_id);
                        }
                    }
                    for (final_id, new_asset) in staged.new_assets {
                        work.assets.items.insert(final_id.clone(), new_asset);
                        before_snap.asset_delta.remove_asset_ids.push(final_id);
                    }

                    let incoming_max = max_tree_node_id(&staged.incoming_tree);
                    let cur_next = work.next_node_id.unwrap_or(0);
                    let needed_next = staged
                        .next_node_id
                        .max(incoming_max.saturating_add(1))
                        .max(cur_next);
                    work.next_node_id = Some(needed_next);

                    work.metadata = staged.incoming_metadata;
                    work.source_format = staged.incoming_source_format;
                    work.source_page_direction = staged.incoming_source_page_direction;
                    work.source_writing_mode = staged.incoming_source_writing_mode;
                    work.detected_language = staged.incoming_detected_language;
                    work.import_warnings = staged.incoming_import_warnings;
                    work.structured_import_warnings = staged.incoming_structured_import_warnings;
                    work.structure_decision = staged.incoming_structure_decision;
                    work.replaced_asset_ids = staged.next_replaced_asset_ids;
                    work.replaced_asset_source_hashes = staged.next_replaced_asset_source_hashes;
                    std::mem::replace(&mut work.tree, staged.incoming_tree)
                };

                before_snap.tree = TreeSnapshot::Full(old_tree);
                before_snap.volumes =
                    std::mem::replace(&mut project.volumes, staged.planned_volumes);
                before_snap.image_overrides =
                    std::mem::replace(&mut project.image_overrides, staged.planned_image_overrides);
            }

            // Final commit-time invariants: validate full project & archive headroom BEFORE
            // bumping `state_version` or invalidating compiled caches; roll back atomically on error.
            if let Err(err) = self.project()?.validate() {
                let _ = self.apply_snapshot_to_project(before_snap);
                return Err(SessionError::InvalidInput(err));
            }
            match self.project_archive_headroom_bytes() {
                Ok(headroom) if headroom >= 0 => {}
                Ok(_) => {
                    let _ = self.apply_snapshot_to_project(before_snap);
                    return Err(SessionError::ProjectArchiveFull {
                        max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                    });
                }
                Err(err) => {
                    let _ = self.apply_snapshot_to_project(before_snap);
                    return Err(err);
                }
            }

            self.invalidate_compiled_all();
            let history_dropped = self.push_snapshot(before_snap);
            let project = self
                .project
                .as_ref()
                .expect("committed replace_manuscript_source project");
            let mut report = self.inspect_structure_for_project(project, 0, 40);
            if history_dropped {
                let warn = StructuredWarning::undo_budget_exceeded();
                report.warnings.push(warn.message.clone());
                report.structured_warnings.push(warn);
            }
            Ok(report)
        })();
        self.record_result("apply_replace_manuscript", &sw, res, |r| {
            format!(
                "chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Discards any currently staged manuscript replacement and frees its memory immediately.
    /// Returns `true` if a staged replacement was active.
    pub fn discard_replace_manuscript(&mut self) -> bool {
        self.discard_replace_manuscript_matching(None)
    }

    /// Discards the currently staged manuscript replacement when it matches `expected_stage_id`
    /// (or unconditionally when `expected_stage_id` is `None`) and frees its memory immediately.
    /// Leaving a newer staged plan intact prevents a late cancel from wiping a subsequent stage.
    pub fn discard_replace_manuscript_matching(&mut self, expected_stage_id: Option<&str>) -> bool {
        let matches = match (&self.staged_replace, expected_stage_id) {
            (Some(staged), Some(id)) => staged.stage_id == id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches {
            self.staged_replace = None;
        }
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::export_project_archive;
    use crate::importer::{ImportError, Importer};
    use crate::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetStore, Block,
        ChapterOverride, ImagePlacement, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind,
        Project, Work, WorkMetadata,
    };
    use crate::warning_classify::WarningDetail;

    const PNG_1: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    const SVG_ALPHA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='#111'/></svg>";
    const SVG_BETA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><circle cx='32' cy='32' r='24' fill='#222'/></svg>";
    const SVG_GAMMA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='96' height='96'><polygon points='48,4 92,92 4,92' fill='#333'/></svg>";
    const SVG_CHROME: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='120'><rect x='8' y='8' width='104' height='104' fill='none' stroke='#444'/></svg>";

    /// Test fixture serialized via `JsonWorkImporter` (`Work.assets` bytes are `#[serde(skip)]` in
    /// JSON, so binary asset payloads travel explicitly alongside the `Work` metadata/tree).
    #[derive(Serialize, Deserialize)]
    struct TestWorkFixture {
        work: Work,
        assets: Vec<(String, String, Vec<u8>)>,
    }

    fn encode_test_work(work: &Work) -> Vec<u8> {
        let assets = work
            .assets
            .items
            .iter()
            .map(|(id, a)| (id.0.clone(), a.mime.clone(), a.bytes.clone()))
            .collect();
        serde_json::to_vec(&TestWorkFixture {
            work: work.clone(),
            assets,
        })
        .unwrap()
    }

    /// Test importer that decodes a serialized `TestWorkFixture` under the `.md` format slot
    /// so unit tests can assert exact `AssetId` names (e.g. shifted Word `image1.png` -> `image2.png`).
    struct JsonWorkImporter;

    impl Importer for JsonWorkImporter {
        fn format_id(&self) -> &'static str {
            "md"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["md"]
        }

        fn can_import(&self, filename: &str, _head: &[u8]) -> bool {
            filename.to_ascii_lowercase().ends_with(".md")
        }

        fn import_with_context(
            &self,
            bytes: &[u8],
            _ctx: &mut ImportContext<'_>,
        ) -> Result<Work, ImportError> {
            let mut fixture: TestWorkFixture = serde_json::from_slice(bytes)
                .map_err(|e| ImportError::InvalidArchive(format!("test json work: {e}")))?;
            fixture.work.assets = AssetStore::default();
            for (id, mime, data) in fixture.assets {
                fixture.work.assets.insert(id, mime, data);
            }
            Ok(fixture.work)
        }
    }

    fn json_registry() -> ImporterRegistry {
        let mut reg = ImporterRegistry::new();
        reg.register(JsonWorkImporter);
        reg
    }

    fn text_registry() -> ImporterRegistry {
        ImporterRegistry::new().with_builtin_text_importers()
    }

    fn chapter(id: u32, title: &str, text: &str) -> LiteraryNode {
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(text.into())])],
            children: Vec::new(),
        }
    }

    fn image_chapter(id: u32, title: &str, asset_ids: &[&str]) -> LiteraryNode {
        let mut blocks = vec![Block::paragraph(vec![Inline::Text(format!(
            "Prose for {title}."
        ))])];
        for aid in asset_ids {
            blocks.push(Block::Image {
                asset_id: AssetId((*aid).into()),
                alt: format!("Alt {aid}"),
                caption: None,
            });
        }
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks,
            children: Vec::new(),
        }
    }

    fn make_two_volume_session() -> QuireSession {
        let work = Work {
            metadata: WorkMetadata {
                title: "Chronicles".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Chapter One", "Opening prose v1."),
                chapter(2, "Chapter Two", "Second prose v1."),
                chapter(3, "Chapter Three", "Third prose v1."),
                chapter(4, "Chapter Four", "Fourth prose v1."),
            ],
            next_node_id: Some(5),
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project
            .custom_assets
            .insert("initials/C.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let base = project.volumes[0].clone();
        let mut vol1 = base.clone();
        vol1.id = 1;
        vol1.title = "Chronicles".into();
        vol1.subtitle = Some("Book I".into());
        vol1.node_ids = vec![NodeId(1), NodeId(2)];
        vol1.layout.trim_width_mm = 138.0;
        vol1.layout.chapter_overrides.insert(
            NodeId(2),
            ChapterOverride {
                leading_delta_pt: -0.4,
                tracking_em: -0.015,
                drop_cap_asset: Some(AssetId("initials/C.svg".into())),
            },
        );
        vol1.layout
            .keep_with_next_blocks
            .insert(NodeId(1), BTreeSet::from([0]));
        vol1.layout.added_pages.push(AddedPage {
            id: "front-ded".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterTitle,
            starts_on: AddedPageStart::Recto,
            name: "Dedication".into(),
            heading: Some("Dedication".into()),
            text: Some("For readers.".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
            enabled: true,
        });
        let mut vol2 = base;
        vol2.id = 2;
        vol2.title = "Chronicles".into();
        vol2.subtitle = Some("Book II".into());
        vol2.node_ids = vec![NodeId(3), NodeId(4)];
        project.volumes = vec![vol1, vol2];

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());
        session
    }

    #[test]
    fn replace_source_preserves_multi_volume_splits_positional_fallback_and_nudge_policy() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        // Chapter Two is renamed with equal chapter count (4 -> 4) -> positional fallback
        // matches it to old NodeId(2), preserving chapter overrides & splits!
        let v2_renamed_md = b"# Chapter One\n\nRevised opening prose.\n\n# The Second Act\n\nRenamed second chapter.\n\n# Chapter Three\n\nRevised third prose.\n\n# Chapter Four\n\nRevised fourth prose.\n";

        // 1. Default options (`preserve_nudges: false`): resets leading/tracking nudges, keeps drop cap & splits.
        let stage_default = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2.md"),
                v2_renamed_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage replace default");
        assert_eq!(stage_default.before_chapters, 4);
        assert_eq!(stage_default.after_chapters, 4);
        assert_eq!(stage_default.matched_chapters, 4);
        assert_eq!(stage_default.matched_by_position_fallback, 1);
        assert!(stage_default.added_chapters.is_empty());
        assert!(stage_default.removed_chapters.is_empty());
        assert_eq!(
            stage_default.splits_status,
            SplitsMigrationStatus::Preserved
        );
        assert_eq!(stage_default.chapter_overrides_migrated, 1);
        assert_eq!(stage_default.keep_with_next_cleared, 1);
        assert_eq!(stage_default.added_pages_preserved, 1);
        assert!(stage_default.undo_available);

        // 2. Re-stage with `preserve_nudges: true`, apply, verify nudges kept, then Undo!
        let stage_keep = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2.md"),
                v2_renamed_md.to_vec(),
                ReplaceManuscriptStageOptions {
                    preserve_nudges: true,
                    ..Default::default()
                },
            )
            .expect("stage replace preserve nudges");
        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_keep.stage_id,
                expected_state_version: stage_keep.state_version,
                source_digest: stage_keep.source_digest,
            })
            .expect("apply replace");
        assert_eq!(applied.chapter_count, 4);
        assert_eq!(applied.volumes.len(), 2);
        let v1_after = session.get_volume_settings(1).unwrap();
        assert_eq!(v1_after.layout.trim_width_mm, 138.0);
        assert!(v1_after.layout.keep_with_next_blocks.is_empty());
        assert_eq!(v1_after.layout.added_pages.len(), 1);
        let ov = v1_after
            .layout
            .chapter_overrides
            .values()
            .next()
            .expect("migrated chapter override");
        assert!((ov.leading_delta_pt - (-0.4)).abs() < 1e-9);
        assert!((ov.tracking_em - (-0.015)).abs() < 1e-9);
        assert_eq!(ov.drop_cap_asset, Some(AssetId("initials/C.svg".into())));

        // Undo restores v1 cleanly.
        let undone = session.undo().expect("undo replace source");
        assert_eq!(undone.reverted_action, "replace_manuscript_source");
        let struct_v1 = session.inspect_structure(0, 20).unwrap();
        assert_eq!(struct_v1.chapter_count, 4);
        assert_eq!(struct_v1.tree[1].title, "Chapter Two");

        // 3. Apply with `preserve_nudges: false` + an added Epilogue (4 -> 5): nudges reset to 0.0
        //    while drop cap, splits, and newly added chapter all work together!
        let v2_plus_md = b"# Chapter One\n\nRevised opening prose.\n\n# Chapter Two\n\nRevised second chapter.\n\n# Chapter Three\n\nRevised third prose.\n\n# Chapter Four\n\nRevised fourth prose.\n\n# Epilogue\n\nAdded ending.\n";
        let stage_reset = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2-epilogue.md"),
                v2_plus_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage reset nudges");
        assert_eq!(stage_reset.before_chapters, 4);
        assert_eq!(stage_reset.after_chapters, 5);
        assert_eq!(stage_reset.matched_chapters, 4);
        assert_eq!(stage_reset.added_chapters, vec!["Epilogue"]);
        assert_eq!(stage_reset.splits_status, SplitsMigrationStatus::Preserved);
        let applied_plus = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_reset.stage_id,
                expected_state_version: stage_reset.state_version,
                source_digest: stage_reset.source_digest,
            })
            .expect("apply reset nudges");
        assert_eq!(applied_plus.chapter_count, 5);
        assert_eq!(applied_plus.volumes.len(), 2);
        let v1_reset = session.get_volume_settings(1).unwrap();
        let ov_reset = v1_reset
            .layout
            .chapter_overrides
            .values()
            .next()
            .expect("drop cap override survived");
        assert_eq!(ov_reset.leading_delta_pt, 0.0);
        assert_eq!(ov_reset.tracking_em, 0.0);
        assert_eq!(
            ov_reset.drop_cap_asset,
            Some(AssetId("initials/C.svg".into()))
        );
    }

    #[test]
    fn replace_source_resets_splits_when_volume_chapters_deleted_or_swapped() {
        let reg = text_registry();

        // Case A: Volume 2 chapters swapped before Volume 1 chapters -> non-monotonic -> reset.
        let mut session = make_two_volume_session();
        let swapped_md = b"# Chapter Three\n\nMoved early.\n\n# Chapter Four\n\nMoved early.\n\n# Chapter One\n\nMoved late.\n\n# Chapter Two\n\nMoved late.\n";
        let stage_swapped = session
            .stage_replace_manuscript(
                &reg,
                Some("swapped.md"),
                swapped_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage swapped");
        assert_eq!(
            stage_swapped.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );

        // Case B: All Volume 2 chapters deleted -> reset to 1 volume.
        let pruned_md = b"# Chapter One\n\nOnly one.\n\n# Chapter Two\n\nOnly two.\n";
        let stage_pruned = session
            .stage_replace_manuscript(
                &reg,
                Some("pruned.md"),
                pruned_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage pruned");
        assert_eq!(
            stage_pruned.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );
        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_pruned.stage_id,
                expected_state_version: stage_pruned.state_version,
                source_digest: stage_pruned.source_digest,
            })
            .expect("apply pruned");
        assert_eq!(applied.volumes.len(), 1);
    }

    #[test]
    fn replace_source_tier1_shifted_word_images_keep_surviving_id_with_zero_undo_bytes() {
        let reg = json_registry();

        // Old work has `word/media/image1.png` (SVG_ALPHA bytes) with an image override.
        let mut old_assets = AssetStore::default();
        old_assets.insert("word/media/image1.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Word Shifts".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Chapter 1", &["word/media/image1.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.image_overrides.insert(
            AssetId("word/media/image1.png".into()),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                caption_override: Some("Surviving Plate".into()),
                ..Default::default()
            },
        );
        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        // Incoming v2 inserts a brand-new image as `word/media/image1.png` (SVG_BETA bytes),
        // shifting the original SVG_ALPHA image to `word/media/image2.png`!
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("word/media/image1.png", "image/svg+xml", SVG_BETA.to_vec());
        inc_assets.insert("word/media/image2.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Word Shifts".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["word/media/image1.png", "word/media/image2.png"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("shifted.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage shifted word images");
        assert_eq!(stage.images_preserved_overrides, 1);
        assert_eq!(stage.images_dropped_overrides, 0);

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply shifted images");

        // Original SVG_ALPHA MUST retain `word/media/image1.png` + its override!
        let proj = session.project().unwrap();
        let w = proj.work().unwrap();
        assert_eq!(
            w.assets
                .get(&AssetId("word/media/image1.png".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );
        assert_eq!(
            proj.image_overrides
                .get(&AssetId("word/media/image1.png".into()))
                .and_then(|o| o.caption_override.as_deref()),
            Some("Surviving Plate")
        );
        // New SVG_BETA was assigned a collision-safe AssetId (not clobbering `image1.png`).
        assert_eq!(w.assets.len(), 2);
        let new_entry = w
            .assets
            .items
            .iter()
            .find(|(id, _)| id.0 != "word/media/image1.png")
            .expect("collision-safe renamed new image");
        assert_eq!(new_entry.1.bytes, SVG_BETA);
        // Undo delta holds 0 restore bytes because SVG_ALPHA was reused in-place and new asset is just removed on Undo!
        assert_eq!(session.total_history_asset_bytes(), 0);

        // Undo removes the newly added image and restores exact v1 block list.
        session.undo().expect("undo shifted images");
        let w_undo = session.project().unwrap().work().unwrap();
        assert_eq!(w_undo.assets.len(), 1);
        assert_eq!(
            w_undo
                .assets
                .get(&AssetId("word/media/image1.png".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );
    }

    #[test]
    fn replace_source_od11_replaced_asset_ids_persistence_undo_and_conflict_policies() {
        let reg = json_registry();

        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/plate.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let old_work = Work {
            metadata: WorkMetadata {
                title: "OD-11 Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Plate Chapter", &["OEBPS/plate.svg"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());

        // Replace book asset inside Quire -> marks `replaced_asset_ids`!
        session
            .replace_book_asset(
                &AssetId("OEBPS/plate.svg".into()),
                "image/svg+xml",
                SVG_GAMMA.to_vec(),
            )
            .expect("replace book asset");
        assert!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Undo MUST roll back `replaced_asset_ids` cleanly via `replaced_asset_ids_delta`,
        // and Redo MUST restore it!
        session.undo().expect("undo replace_book_asset");
        assert!(
            !session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );
        session.redo().expect("redo replace_book_asset");
        assert!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Save to `.quire` archive and reload -> `replaced_asset_ids` MUST persist!
        let archive = export_project_archive(session.project().unwrap()).unwrap();
        let mut reloaded = QuireSession::new();
        reloaded
            .load_project_archive(&archive)
            .expect("reload archive");
        assert!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Incoming manuscript carries DIFFERENT bytes (SVG_BETA) for `OEBPS/plate.svg`.
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("OEBPS/plate.svg", "image/svg+xml", SVG_BETA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "OD-11 Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Plate Chapter", &["OEBPS/plate.svg"])],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        // Policy 1: PreserveQuireReplaced (default) -> keeps SVG_GAMMA!
        let stage_preserve = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::PreserveQuireReplaced,
                    ..Default::default()
                },
            )
            .expect("stage preserve quire replaced");
        assert_eq!(stage_preserve.replaced_image_conflicts.len(), 1);
        assert_eq!(
            stage_preserve.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::PreserveQuireReplaced
        );
        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_preserve.stage_id,
                expected_state_version: stage_preserve.state_version,
                source_digest: stage_preserve.source_digest,
            })
            .expect("apply preserve");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_GAMMA
        );
        assert!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Policy 2: OverwriteWithIncoming -> replaces with SVG_BETA and clears `replaced_asset_ids`!
        let stage_overwrite = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::OverwriteWithIncoming,
                    ..Default::default()
                },
            )
            .expect("stage overwrite");
        assert_eq!(stage_overwrite.replaced_image_conflicts.len(), 1);
        assert_eq!(
            stage_overwrite.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::OverwriteWithIncoming
        );
        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_overwrite.stage_id,
                expected_state_version: stage_overwrite.state_version,
                source_digest: stage_overwrite.source_digest,
            })
            .expect("apply overwrite");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_BETA
        );
        assert!(
            !reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Undo restores SVG_GAMMA + `replaced_asset_ids`!
        reloaded.undo().expect("undo overwrite");
        let w_restored = reloaded.project().unwrap().work().unwrap();
        assert_eq!(
            w_restored
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_GAMMA
        );
        assert!(
            w_restored
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );
    }

    #[test]
    fn replace_source_chrome_book_assets_preserve_promote_clear_and_undo_custom_assets() {
        let reg = json_registry();

        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/kept-cover.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert(
            "OEBPS/old-ornament.svg",
            "image/svg+xml",
            SVG_CHROME.to_vec(),
        );
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Chrome Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Chapter 1", "Opening.")],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.volumes[0].layout.title_page_asset = Some(AssetId("OEBPS/kept-cover.svg".into()));
        project.volumes[0].layout.scene_break_asset =
            Some(AssetId("OEBPS/old-ornament.svg".into()));

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        // Incoming keeps `OEBPS/kept-cover.svg` (matched!) and drops `OEBPS/old-ornament.svg`.
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("OEBPS/kept-cover.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Chrome Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Chapter 1", "Revised opening.")],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        // 1. Default `PromoteToCustom`: kept-cover -> Preserved, old-ornament -> PromotedToCustom!
        let stage_promote = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    chrome_asset_policy: ChromeAssetPolicy::PromoteToCustom,
                    ..Default::default()
                },
            )
            .expect("stage promote chrome");
        assert!(stage_promote.chrome_assets.iter().any(|c| {
            c.original_asset_id.0 == "OEBPS/kept-cover.svg"
                && c.action == ChromeAssetAction::Preserved
        }));
        let promoted_item = stage_promote
            .chrome_assets
            .iter()
            .find(|c| c.original_asset_id.0 == "OEBPS/old-ornament.svg")
            .expect("promoted chrome item");
        assert_eq!(promoted_item.action, ChromeAssetAction::PromotedToCustom);
        let promoted_id = promoted_item
            .target_asset_id
            .clone()
            .expect("promoted target id");

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_promote.stage_id,
                expected_state_version: stage_promote.state_version,
                source_digest: stage_promote.source_digest,
            })
            .expect("apply promote chrome");

        let proj_after = session.project().unwrap();
        assert_eq!(
            proj_after.volumes[0].layout.title_page_asset,
            Some(AssetId("OEBPS/kept-cover.svg".into()))
        );
        assert_eq!(
            proj_after.volumes[0].layout.scene_break_asset.as_ref(),
            Some(&promoted_id)
        );
        assert_eq!(
            proj_after.custom_assets.get(&promoted_id).unwrap().bytes,
            SVG_CHROME
        );

        // Undo MUST remove the promoted custom asset (`custom_assets_added`) cleanly!
        session.undo().expect("undo promoted chrome");
        let proj_undone = session.project().unwrap();
        assert!(proj_undone.custom_assets.get(&promoted_id).is_none());
        assert_eq!(
            proj_undone.volumes[0].layout.scene_break_asset,
            Some(AssetId("OEBPS/old-ornament.svg".into()))
        );

        // 2. `ClearUnmatched`: old-ornament -> Cleared (`None`), custom_assets untouched!
        let stage_clear = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions {
                    chrome_asset_policy: ChromeAssetPolicy::ClearUnmatched,
                    ..Default::default()
                },
            )
            .expect("stage clear chrome");
        assert!(stage_clear.chrome_assets.iter().any(|c| {
            c.original_asset_id.0 == "OEBPS/old-ornament.svg"
                && c.action == ChromeAssetAction::Cleared
                && c.target_asset_id.is_none()
        }));
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_clear.stage_id,
                expected_state_version: stage_clear.state_version,
                source_digest: stage_clear.source_digest,
            })
            .expect("apply clear chrome");
        assert!(
            session.project().unwrap().volumes[0]
                .layout
                .scene_break_asset
                .is_none()
        );
        assert!(session.project().unwrap().custom_assets.is_empty());
    }

    #[test]
    fn replace_source_guards_stale_wrong_args_pdf_and_validation_rollback() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        let md = b"# Chapter One\n\nUpdated text.\n";
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("update.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage replace");

        // Wrong stage_id -> InvalidInput (and does not consume staged plan? Actually let's check).
        let wrong_id = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: "stage-wrong".into(),
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest.clone(),
            })
            .expect_err("wrong stage_id must fail");
        assert!(matches!(wrong_id, SessionError::InvalidInput(_)));

        // Wrong source_digest -> InvalidInput.
        let wrong_digest = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id.clone(),
                expected_state_version: stage.state_version,
                source_digest: "0000".into(),
            })
            .expect_err("wrong source_digest must fail");
        assert!(matches!(wrong_digest, SessionError::InvalidInput(_)));

        // Wrong expected_state_version -> StalePreview.
        let stale = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id.clone(),
                expected_state_version: stage.state_version + 99,
                source_digest: stage.source_digest.clone(),
            })
            .expect_err("stale expected_state_version must fail");
        assert!(matches!(stale, SessionError::StalePreview { .. }));

        // Stage-scoped discard ignores stale stage IDs and leaves the newer stage intact (P5-01).
        assert!(
            !session.discard_replace_manuscript_matching(Some("stale-stage-id")),
            "stale stage_id must not discard an active newer stage"
        );
        assert!(
            session.discard_replace_manuscript_matching(Some(&stage.stage_id)),
            "matching stage_id must discard the active stage"
        );
        assert!(!session.discard_replace_manuscript());

        // Reject PDF and `.quire` archive as incoming replacement source.
        let pdf_bytes = crate::impose::generate_calibration_sheet_pdf(
            &crate::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let err_pdf_in = session
            .stage_replace_manuscript(
                &reg,
                Some("wrong.pdf"),
                pdf_bytes.clone(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("incoming PDF must be rejected");
        assert!(matches!(err_pdf_in, SessionError::InvalidInput(_)));

        let archive_bytes = export_project_archive(session.project().unwrap()).unwrap();
        let err_quire_in = session
            .stage_replace_manuscript(
                &reg,
                Some("wrong.quire"),
                archive_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("incoming .quire must be rejected");
        assert!(matches!(err_quire_in, SessionError::InvalidInput(_)));

        // Validation failure before commit rolls back without bumping state_version!
        let mut bad_proj = make_two_volume_session().project().unwrap().clone();
        bad_proj.volumes[0].paper_caliper_mm = f64::NAN;
        let mut bad_session = QuireSession::new();
        bad_session.replace_project(bad_proj, AssetStore::default());
        let ver_before = bad_session.state_version();
        let val_err = bad_session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("invalid volume caliper must fail pre-stage validation");
        assert!(matches!(val_err, SessionError::InvalidInput(_)));
        assert_eq!(bad_session.state_version(), ver_before);
        assert!(bad_session.staged_replace.is_none());

        // Active PDF project rejects stage_replace_manuscript with UnsupportedForPdf.
        let mut pdf_session = QuireSession::new();
        pdf_session
            .import_pdf(Some("press.pdf"), pdf_bytes)
            .expect("import pdf");
        let pdf_err = pdf_session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("PDF project must reject replace manuscript");
        assert!(matches!(pdf_err, SessionError::UnsupportedForPdf(_)));
    }

    #[test]
    fn replace_source_and_append_enforce_od12_combined_undo_redo_budget() {
        let reg = json_registry();

        // 1. Replace exceeding `max_undo_asset_bytes` warns `undo_available: false` in dry-run
        //    and clears history + emits `UndoBudgetExceeded` on apply.
        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/big.png", "image/png", vec![0xAA; 256]);
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Heavy Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["OEBPS/big.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());
        session.set_max_undo_asset_bytes(100);

        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Heavy Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Ch 1", "Image removed in v2.")],
            ..Default::default()
        };
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage heavy replace");
        assert!(!stage.undo_available);
        assert!(matches!(
            stage.undo_warning.as_ref().and_then(|w| w.detail.as_ref()),
            Some(WarningDetail::UndoBudgetExceeded)
        ));

        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply heavy replace");
        assert_eq!(session.undo_depth(), 0);
        assert!(
            applied
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::UndoBudgetExceeded)))
        );

        // 2. Undoing a large `append_manuscript` drops the oversized redo snapshot with `UndoBudgetExceeded`!
        let mut base_session = QuireSession::new();
        base_session.replace_project(
            Project::from_work(Work {
                metadata: WorkMetadata {
                    title: "Base".into(),
                    ..Default::default()
                },
                tree: vec![chapter(1, "Base 1", "Small base.")],
                next_node_id: Some(2),
                ..Default::default()
            }),
            AssetStore::default(),
        );
        base_session.set_max_undo_asset_bytes(100);

        let mut appended_assets = AssetStore::default();
        appended_assets.insert("appended.png", "image/png", vec![0xBB; 256]);
        let appended_work = Work {
            metadata: WorkMetadata {
                title: "Extra".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Extra 1", &["appended.png"])],
            assets: appended_assets,
            ..Default::default()
        };
        // Appending holds only `remove_asset_ids` (0 bytes!) in undo_snap, so append stays undoable.
        base_session
            .append_manuscript_with_registry(
                &reg,
                Some("extra.md"),
                encode_test_work(&appended_work),
                crate::importer::AppendOptions::default(),
            )
            .expect("append large asset");
        assert_eq!(base_session.undo_depth(), 1);

        // Undoing moves the 256-byte removed asset into `redo_snap.restore_assets` (> 100 byte budget),
        // so `undo()` MUST drop redo cleanly and emit `UndoBudgetExceeded`!
        let undo_report = base_session.undo().expect("undo large append");
        assert_eq!(undo_report.redo_depth, 0);
        assert_eq!(base_session.total_history_asset_bytes(), 0);
        assert!(
            undo_report
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::UndoBudgetExceeded)))
        );

        // Sanity: PNG_1 used as valid raster fixture check.
        assert!(PNG_1.starts_with(b"\x89PNG"));
    }

    #[test]
    fn replace_source_multi_volume_preserves_auto_and_user_excluded_chapters() {
        let reg = text_registry();

        // W4F-01: 2-volume project where volume 1 spans Preface..=Ch2 containing BOTH an
        // auto-excluded `"Contents"` and a user-excluded `"Author Note"`.
        let work = Work {
            metadata: WorkMetadata {
                title: "Two Volume Excluded".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Preface", "Preface v1."),
                chapter(2, "Contents", "Table of contents v1."),
                chapter(3, "Chapter One", "Chapter 1 v1."),
                chapter(4, "Author Note", "User-excluded note v1."),
                chapter(5, "Chapter Two", "Chapter 2 v1."),
                chapter(6, "Chapter Three", "Chapter 3 v1."),
            ],
            next_node_id: Some(7),
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        let base = project.volumes[0].clone();
        let mut vol1 = base.clone();
        vol1.id = 1;
        vol1.subtitle = Some("Vol I".into());
        vol1.node_ids = vec![NodeId(1), NodeId(3), NodeId(5)]; // Contents (2) & Author Note (4) excluded!
        let mut vol2 = base;
        vol2.id = 2;
        vol2.subtitle = Some("Vol II".into());
        vol2.node_ids = vec![NodeId(6)];
        project.volumes = vec![vol1, vol2];

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let v2_md = b"# Preface\n\nPreface v2.\n\n# Contents\n\nTable of contents v2.\n\n# Chapter One\n\nChapter 1 v2.\n\n# Author Note\n\nUser-excluded note v2.\n\n# Chapter Two\n\nChapter 2 v2.\n\n# Chapter Three\n\nChapter 3 v2.\n\n# Chapter Four\n\nBrand new chapter.\n";
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                v2_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage multi-volume replace");
        assert_eq!(stage.splits_status, SplitsMigrationStatus::Preserved);
        assert!(
            stage.lost_user_renames_or_exclusions.is_empty(),
            "preserved exclusions must not be reported as lost: {:?}",
            stage.lost_user_renames_or_exclusions
        );

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply multi-volume replace");

        let proj_after = session.project().unwrap();
        let work_after = proj_after.work().unwrap();
        let vol1_titles: Vec<&str> = proj_after.volumes[0]
            .node_ids
            .iter()
            .map(|id| work_after.find_node(*id).unwrap().title.as_str())
            .collect();
        let vol2_titles: Vec<&str> = proj_after.volumes[1]
            .node_ids
            .iter()
            .map(|id| work_after.find_node(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(vol1_titles, vec!["Preface", "Chapter One", "Chapter Two"]);
        assert_eq!(vol2_titles, vec!["Chapter Three", "Chapter Four"]);
    }

    #[test]
    fn replace_source_preserves_matched_node_ids_and_never_reuses_deleted_ids() {
        let reg = json_registry();

        // W4F-02: Container Part I (id=10) with Ch1 (id=1), Ch2 (id=2), Ch3 (id=3), next_node_id=11.
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Monotonic IDs".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![
                    chapter(1, "Chapter One", "Ch 1 v1."),
                    chapter(2, "Chapter Two", "Ch 2 v1 (will be deleted)."),
                    chapter(3, "Chapter Three", "Ch 3 v1."),
                ],
            }],
            next_node_id: Some(11),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());

        // Incoming v2 deletes Chapter Two and adds Epilogue (with raw IDs 1..=4).
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Monotonic IDs".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![
                    chapter(2, "Chapter One", "Ch 1 v2."),
                    chapter(3, "Chapter Three", "Ch 3 v2."),
                    chapter(4, "Epilogue", "Brand new ending."),
                ],
            }],
            next_node_id: Some(5),
            ..Default::default()
        };

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage monotonic replace");
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply monotonic replace");

        let work_after = session.project().unwrap().work().unwrap();
        let part = &work_after.tree[0];
        assert_eq!(
            part.id,
            NodeId(10),
            "matched container must keep old NodeId"
        );
        assert_eq!(
            part.children[0].id,
            NodeId(1),
            "Chapter One must keep NodeId(1)"
        );
        assert_eq!(
            part.children[1].id,
            NodeId(3),
            "Chapter Three must keep NodeId(3)"
        );
        assert_eq!(
            part.children[2].id,
            NodeId(11),
            "newly added Epilogue must allocate from old_next_node_id (11)"
        );
        assert_eq!(work_after.next_node_id, Some(12));
        // Deleted Chapter Two's NodeId(2) must NEVER be reused!
        assert!(matches!(
            session.read_chapter(NodeId(2), 0, 10),
            Err(SessionError::NodeNotFound(2))
        ));
    }

    #[test]
    fn replace_source_failed_restage_clears_previous_staged_plan() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        let valid_md = b"# Chapter One\n\nUpdated.\n\n# Chapter Two\n\nUpdated.\n";
        let stage1 = session
            .stage_replace_manuscript(
                &reg,
                Some("valid.md"),
                valid_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("initial stage succeeds");

        // W4F-03: Failed re-stage (PDF rejected) must clear prior `staged_replace` immediately.
        let pdf_bytes = crate::impose::generate_calibration_sheet_pdf(
            &crate::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let err = session
            .stage_replace_manuscript(
                &reg,
                Some("bad.pdf"),
                pdf_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("re-stage with PDF must fail");
        assert!(matches!(err, SessionError::InvalidInput(_)));

        assert!(
            !session.discard_replace_manuscript(),
            "prior staged plan must already have been cleared"
        );
        let apply_err = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage1.stage_id,
                expected_state_version: stage1.state_version,
                source_digest: stage1.source_digest,
            })
            .expect_err("applying cleared prior stage must fail");
        assert!(matches!(apply_err, SessionError::InvalidInput(_)));
    }

    #[test]
    fn replace_source_w4f04_docx_shifted_quire_replaced_image_matches_source_hash() {
        let reg = json_registry();

        // Original DOCX has `word/media/image1.png` carrying SVG_ALPHA bytes + an override.
        let mut old_assets = AssetStore::default();
        old_assets.insert("word/media/image1.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Shifted Quire Replaced".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Chapter 1", &["word/media/image1.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.image_overrides.insert(
            AssetId("word/media/image1.png".into()),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                caption_override: Some("High-Res Plate".into()),
                ..Default::default()
            },
        );
        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let orig_hash = sha256_hex(SVG_ALPHA);
        let img1_id = AssetId("word/media/image1.png".into());

        // Upgrade 1 in Quire: SVG_ALPHA -> SVG_GAMMA records original SVG_ALPHA SHA-256!
        session
            .replace_book_asset(&img1_id, "image/svg+xml", SVG_GAMMA.to_vec())
            .expect("upgrade 1");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Undo & Redo roll back and restore `replaced_asset_source_hashes` symmetrically!
        session.undo().expect("undo upgrade 1");
        assert!(
            !session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .contains_key(&img1_id)
        );
        session.redo().expect("redo upgrade 1");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Upgrade 2 in Quire: SVG_GAMMA -> PNG_1 MUST STILL preserve original SVG_ALPHA SHA-256!
        session
            .replace_book_asset(&img1_id, "image/png", PNG_1.to_vec())
            .expect("upgrade 2");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Persist through `.quire` archive roundtrip.
        let archive = export_project_archive(session.project().unwrap()).unwrap();
        let mut reloaded = QuireSession::new();
        reloaded
            .load_project_archive(&archive)
            .expect("reload archive");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Incoming v2 DOCX inserts a brand-new image first (`SVG_BETA` at `word/media/image1.png`)
        // and Word shifts the original manuscript image (`SVG_ALPHA`) to `word/media/image2.png`!
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("word/media/image1.png", "image/svg+xml", SVG_BETA.to_vec());
        inc_assets.insert("word/media/image2.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Shifted Quire Replaced".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["word/media/image1.png", "word/media/image2.png"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::PreserveQuireReplaced,
                    ..Default::default()
                },
            )
            .expect("stage shifted v2");
        assert_eq!(stage.replaced_image_conflicts.len(), 1);
        assert_eq!(stage.replaced_image_conflicts[0].asset_id, img1_id);
        assert_eq!(
            stage.replaced_image_conflicts[0].incoming_asset_id,
            AssetId("word/media/image2.png".into())
        );
        assert_eq!(
            stage.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::PreserveQuireReplaced
        );

        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply shifted v2");

        let proj_after = reloaded.project().unwrap();
        let w_after = proj_after.work().unwrap();
        // Original `word/media/image1.png` MUST keep Quire's high-res PNG_1 + override + source hash!
        assert_eq!(w_after.assets.get(&img1_id).unwrap().bytes, PNG_1);
        assert_eq!(
            proj_after
                .image_overrides
                .get(&img1_id)
                .and_then(|o| o.caption_override.as_deref()),
            Some("High-Res Plate")
        );
        assert_eq!(
            w_after
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );
        // Verify block order: block 1 is the NEW image (`SVG_BETA` under collision-safe ID),
        // block 2 is the shifted original image bound to `word/media/image1.png` (`PNG_1`)!
        let blocks = &w_after.tree[0].blocks;
        let (first_img_id, second_img_id) = match (&blocks[1], &blocks[2]) {
            (Block::Image { asset_id: a, .. }, Block::Image { asset_id: b, .. }) => (a, b),
            other => panic!("expected two image blocks, got {other:?}"),
        };
        assert_ne!(
            first_img_id, &img1_id,
            "new v2 image must not hijack replaced art"
        );
        assert_eq!(w_after.assets.get(first_img_id).unwrap().bytes, SVG_BETA);
        assert_eq!(
            second_img_id, &img1_id,
            "shifted v2 image2.png must bind to replaced art"
        );

        // Also verify `apply_book_asset_batch` records & undoes `replaced_asset_source_hashes`.
        let mut batch_assets = AssetStore::default();
        batch_assets.insert("OEBPS/fig1.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let batch_work = Work {
            metadata: WorkMetadata {
                title: "Batch Source Hash".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["OEBPS/fig1.svg"])],
            assets: batch_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut batch_sess = QuireSession::new();
        batch_sess.replace_project(Project::from_work(batch_work), AssetStore::default());
        let batch_stage = batch_sess
            .stage_book_asset_batch(
                crate::images::AssetBatchPayload::Files(vec![
                    crate::images::StagedBatchFileInput {
                        filename: "fig1.svg".into(),
                        mime: Some("image/svg+xml".into()),
                        bytes: SVG_GAMMA.to_vec(),
                        declared_size_bytes: None,
                    },
                ]),
                Some(1),
            )
            .expect("stage batch");
        batch_sess
            .apply_book_asset_batch(&batch_stage.batch_id, None, Some(batch_stage.state_version))
            .expect("apply batch");
        let fig1 = AssetId("OEBPS/fig1.svg".into());
        assert_eq!(
            batch_sess
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&fig1)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );
        batch_sess.undo().expect("undo batch");
        assert!(
            !batch_sess
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .contains_key(&fig1)
        );
    }

    #[test]
    fn replace_source_tier1_order_independent_chrome_precedence_and_display_caps() {
        let reg = json_registry();

        // 1. W4F-11: Order-independent Tier 1 matching (exact ID & unique basename never stolen
        //    by an alphabetically-earlier unmatched duplicate with identical bytes).
        let mut old_assets = AssetStore::default();
        old_assets.insert("b.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert("z.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert("dir1/fig.svg", "image/svg+xml", SVG_BETA.to_vec());
        old_assets.insert("dir1/other.svg", "image/svg+xml", SVG_BETA.to_vec());
        // W4F-08b: Work asset shadowing a same-ID custom asset used in layout chrome.
        old_assets.insert("shared-chrome.svg", "image/svg+xml", SVG_CHROME.to_vec());

        let old_work = Work {
            metadata: WorkMetadata {
                title: "Order And Chrome".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["b.svg", "z.svg", "dir1/fig.svg", "dir1/other.svg"],
            )],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project
            .custom_assets
            .insert("shared-chrome.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        project.volumes[0].layout.title_page_asset = Some(AssetId("shared-chrome.svg".into()));

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let mut inc_assets = AssetStore::default();
        inc_assets.insert("a_new.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        inc_assets.insert("b.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        inc_assets.insert("a_extra.svg", "image/svg+xml", SVG_BETA.to_vec());
        inc_assets.insert("dir2/fig.svg", "image/svg+xml", SVG_BETA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Order And Chrome".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["a_new.svg", "b.svg", "a_extra.svg", "dir2/fig.svg"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage order-independent & chrome precedence");
        // W4F-08b: `shared-chrome.svg` resolved from `old_work.assets` (shadowing custom_assets),
        // so it MUST be promoted to `promoted/shared-chrome.svg`!
        assert_eq!(stage.chrome_assets.len(), 1);
        assert_eq!(
            stage.chrome_assets[0].original_asset_id.0,
            "shared-chrome.svg"
        );
        assert_eq!(
            stage.chrome_assets[0].action,
            ChromeAssetAction::PromotedToCustom
        );
        let promoted_target = stage.chrome_assets[0].target_asset_id.clone().unwrap();

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply");

        let proj_after = session.project().unwrap();
        let w_after = proj_after.work().unwrap();
        // Verify W4F-11 mapping on rewritten blocks:
        // a_new.svg -> z.svg, b.svg -> b.svg, a_extra.svg -> dir1/other.svg, dir2/fig.svg -> dir1/fig.svg
        let block_asset_ids: Vec<&str> = w_after.tree[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image { asset_id, .. } => Some(asset_id.0.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            block_asset_ids,
            vec!["z.svg", "b.svg", "dir1/other.svg", "dir1/fig.svg"]
        );
        // Verify W4F-08b: promoted asset has SVG_CHROME (book asset bytes), original custom asset untouched!
        assert_eq!(
            proj_after.volumes[0].layout.title_page_asset.as_ref(),
            Some(&promoted_target)
        );
        assert_eq!(
            proj_after
                .custom_assets
                .get(&promoted_target)
                .unwrap()
                .bytes,
            SVG_CHROME
        );
        assert_eq!(
            proj_after
                .custom_assets
                .get(&AssetId("shared-chrome.svg".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );

        // 2. W4F-10b: Display cap at MAX_DISPLAY_ITEMS (50) for `replaced_image_conflicts` & `chrome_assets`.
        let mut cap_old_assets = AssetStore::default();
        let mut cap_inc_assets = AssetStore::default();
        let mut cap_replaced_ids = BTreeSet::new();
        let mut cap_woodcut = BTreeMap::new();
        let mut cap_img_ids = Vec::new();
        for i in 0..55u32 {
            let cid = format!("img/c{i:02}.svg");
            let svg_old = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='10'/>",
                10 + i
            );
            let svg_new = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='20'/>",
                100 + i
            );
            cap_old_assets.insert(cid.clone(), "image/svg+xml", svg_old.into_bytes());
            cap_inc_assets.insert(cid.clone(), "image/svg+xml", svg_new.into_bytes());
            cap_replaced_ids.insert(AssetId(cid.clone()));
            cap_img_ids.push(cid);

            let ch = char::from_u32(0x0041 + i).unwrap();
            let chrome_id = format!("chrome/dc{i:02}.svg");
            cap_old_assets.insert(chrome_id.clone(), "image/svg+xml", SVG_CHROME.to_vec());
            cap_woodcut.insert(ch, AssetId(chrome_id));
        }
        let cap_img_refs: Vec<&str> = cap_img_ids.iter().map(String::as_str).collect();
        let cap_old_work = Work {
            metadata: WorkMetadata {
                title: "Cap Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &cap_img_refs)],
            assets: cap_old_assets,
            next_node_id: Some(2),
            replaced_asset_ids: cap_replaced_ids,
            ..Default::default()
        };
        let mut cap_proj = Project::from_work(cap_old_work);
        cap_proj.volumes[0].layout.drop_cap = DropCapStyle::WoodcutImages {
            assets_by_letter: cap_woodcut,
            lines: 3,
            gap_mm: 2.0,
        };
        let mut cap_sess = QuireSession::new();
        cap_sess.replace_project(cap_proj, AssetStore::default());

        let cap_inc_work = Work {
            metadata: WorkMetadata {
                title: "Cap Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &cap_img_refs)],
            assets: cap_inc_assets,
            ..Default::default()
        };
        let cap_stage = cap_sess
            .stage_replace_manuscript(
                &reg,
                Some("cap-v2.md"),
                encode_test_work(&cap_inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage capped report");
        assert_eq!(cap_stage.replaced_image_conflicts.len(), MAX_DISPLAY_ITEMS);
        assert_eq!(cap_stage.replaced_image_conflicts_omitted, 5);
        assert_eq!(cap_stage.chrome_assets.len(), MAX_DISPLAY_ITEMS);
        assert_eq!(cap_stage.chrome_assets_omitted, 5);
        // Apply must still promote ALL 55 chrome assets cleanly (cap is display-only)!
        cap_sess
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: cap_stage.stage_id,
                expected_state_version: cap_stage.state_version,
                source_digest: cap_stage.source_digest,
            })
            .expect("apply capped report");
        assert_eq!(cap_sess.project().unwrap().custom_assets.len(), 55);
    }

    #[test]
    fn replace_source_single_volume_preserves_exclusions_and_manual_boilerplate_inclusions() {
        let reg = json_registry();
        let mut copyright = chapter(1, "Copyright", "All rights reserved.");
        copyright.kind = NodeKind::FrontMatter;
        let ch1 = chapter(2, "Chapter 1", "Opening v1.");
        let ch2 = chapter(3, "Chapter 2", "Middle v1.");
        let work_v1 = Work {
            metadata: WorkMetadata {
                title: "Single Vol Inclusion Book".into(),
                ..Default::default()
            },
            tree: vec![copyright, ch1, ch2],
            next_node_id: Some(4),
            ..Default::default()
        };
        let mut proj = Project::from_work(work_v1);
        // Manually include boilerplate "Copyright" (1) and exclude ordinary "Chapter 2" (3).
        proj.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];

        let mut sess = QuireSession::new();
        sess.replace_project(proj, AssetStore::default());

        let mut copyright_v2 = chapter(1, "Copyright", "All rights reserved v2.");
        copyright_v2.kind = NodeKind::FrontMatter;
        let ch1_v2 = chapter(2, "Chapter 1", "Opening v2.");
        let ch2_v2 = chapter(3, "Chapter 2", "Middle v2.");
        let ch3_v2 = chapter(4, "Chapter 3", "Brand new v2.");
        let work_v2 = Work {
            metadata: WorkMetadata {
                title: "Single Vol Inclusion Book".into(),
                ..Default::default()
            },
            tree: vec![copyright_v2, ch1_v2, ch2_v2, ch3_v2],
            ..Default::default()
        };

        let stage = sess
            .stage_replace_manuscript(
                &reg,
                Some("single-v2.md"),
                encode_test_work(&work_v2),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage single-volume inclusion preserve");
        assert!(
            stage.lost_user_renames_or_exclusions.is_empty(),
            "preserved manual inclusion/exclusion must not report losses: {:?}",
            stage.lost_user_renames_or_exclusions
        );
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage.stage_id,
            expected_state_version: stage.state_version,
            source_digest: stage.source_digest,
        })
        .expect("apply single-volume inclusion preserve");

        let proj_after = sess.project().unwrap();
        let included_titles: Vec<&str> = proj_after.volumes[0]
            .node_ids
            .iter()
            .filter_map(|id| proj_after.work().unwrap().find_node(*id))
            .map(|n| n.title.as_str())
            .collect();
        assert_eq!(
            included_titles,
            vec!["Copyright", "Chapter 1", "Chapter 3"],
            "single-volume replace must keep manually included Copyright, keep Chapter 2 excluded, and include brand-new Chapter 3"
        );
    }

    #[test]
    fn replace_source_m2_preserves_refreshed_source_hash_across_v2_conflict_and_v3_shift() {
        let reg = json_registry();
        const FIG_V1: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='1'/></svg>";
        const FIG_HIRES: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='9'/></svg>";
        const FIG_V2: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='2'/></svg>";
        const NEW_FIRST: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='3' height='3'/></svg>";

        // v1: image1.svg imported, then upgraded in Quire to FIG_HIRES.
        let mut assets_v1 = AssetStore::default();
        assets_v1.insert("word/media/image1.svg", "image/svg+xml", FIG_V1.to_vec());
        let work_v1 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["word/media/image1.svg"])],
            assets: assets_v1,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut sess = QuireSession::new();
        sess.replace_project(Project::from_work(work_v1), AssetStore::default());
        sess.replace_book_asset(
            &AssetId("word/media/image1.svg".into()),
            "image/svg+xml",
            FIG_HIRES.to_vec(),
        )
        .expect("upgrade image1 in Quire");

        // v2: author edits image1.svg (FIG_V2); default PreserveQuireReplaced keeps FIG_HIRES
        // and refreshes source hash to sha256(FIG_V2).
        let mut assets_v2 = AssetStore::default();
        assets_v2.insert("word/media/image1.svg", "image/svg+xml", FIG_V2.to_vec());
        let work_v2 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["word/media/image1.svg"])],
            assets: assets_v2,
            ..Default::default()
        };
        let stage_v2 = sess
            .stage_replace_manuscript(
                &reg,
                Some("rev2.md"),
                encode_test_work(&work_v2),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage v2");
        assert_eq!(stage_v2.replaced_image_conflicts.len(), 1);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_v2.stage_id,
            expected_state_version: stage_v2.state_version,
            source_digest: stage_v2.source_digest,
        })
        .expect("apply v2");
        assert_eq!(
            sess.project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&AssetId("word/media/image1.svg".into()))
                .map(String::as_str),
            Some(crate::sha256::sha256_hex(FIG_V2).as_str()),
            "v2 preserved conflict must refresh stored source hash to FIG_V2"
        );

        // v3: author inserts NEW_FIRST before the figure so Word renumbers:
        // image1.svg = NEW_FIRST, image2.svg = FIG_V2.
        let mut assets_v3 = AssetStore::default();
        assets_v3.insert("word/media/image1.svg", "image/svg+xml", NEW_FIRST.to_vec());
        assets_v3.insert("word/media/image2.svg", "image/svg+xml", FIG_V2.to_vec());
        let work_v3 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Ch 1",
                &["word/media/image1.svg", "word/media/image2.svg"],
            )],
            assets: assets_v3,
            ..Default::default()
        };
        let stage_v3 = sess
            .stage_replace_manuscript(
                &reg,
                Some("rev3.md"),
                encode_test_work(&work_v3),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage v3");
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_v3.stage_id,
            expected_state_version: stage_v3.state_version,
            source_digest: stage_v3.source_digest,
        })
        .expect("apply v3");

        let final_work = sess.project().unwrap().work().unwrap();
        let final_blocks = &final_work.tree[0].blocks;
        let first_img_id = match &final_blocks[1] {
            Block::Image { asset_id, .. } => asset_id,
            other => panic!("expected first Block::Image, got {other:?}"),
        };
        let second_img_id = match &final_blocks[2] {
            Block::Image { asset_id, .. } => asset_id,
            other => panic!("expected second Block::Image, got {other:?}"),
        };
        assert_eq!(
            final_work.assets.get(first_img_id).unwrap().bytes,
            NEW_FIRST,
            "first block must render the newly inserted illustration"
        );
        assert_eq!(
            second_img_id.0, "word/media/image1.svg",
            "shifted second image must bind to surviving Quire-replaced AssetId via Tier 1b"
        );
        assert_eq!(
            final_work.assets.get(second_img_id).unwrap().bytes,
            FIG_HIRES,
            "shifted second block must preserve Quire-replaced high-res artwork"
        );
    }

    #[test]
    fn r3_01_replace_source_remaps_and_reports_occurrence_caption_overrides() {
        const RED_SVG: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='#c02020'/></svg>";

        fn make_two_plate_work(intro_paras: usize, include_east: bool) -> Work {
            let mut blocks = Vec::new();
            for i in 0..intro_paras {
                blocks.push(Block::paragraph(vec![Inline::Text(format!(
                    "Intro paragraph {i}."
                ))]));
            }
            if include_east {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: "red".into(),
                    caption: Some("Source caption East".into()),
                });
            }
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Middle paragraph.".into(),
            )]));
            blocks.push(Block::Image {
                asset_id: AssetId("OEBPS/red.svg".into()),
                alt: "red".into(),
                caption: Some("Source caption West".into()),
            });
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Closing paragraph.".into(),
            )]));

            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Two Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        let mut reg = ImporterRegistry::new();
        reg.register(JsonWorkImporter);
        let aid = AssetId("OEBPS/red.svg".into());

        // (a) Removing two intro paragraphs before East & West shifts East from 1:2 -> 1:0 and
        // West from 1:4 -> 1:2. East's edited caption must follow East to 1:0, not jump to West.
        let mut sess = QuireSession::new();
        sess.replace_project(
            Project::from_work(make_two_plate_work(2, true)),
            AssetStore::default(),
        );
        let mut spec = ImageSpec::default();
        spec.occurrence_caption_overrides
            .insert("1:2".into(), "EDITED East caption".into());
        sess.project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec);

        let stage_drop_intro = sess
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&make_two_plate_work(0, true)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage drop intro");
        assert_eq!(stage_drop_intro.images_preserved_overrides, 1);
        assert_eq!(stage_drop_intro.images_dropped_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_drop_intro.stage_id,
            expected_state_version: stage_drop_intro.state_version,
            source_digest: stage_drop_intro.source_digest,
        })
        .expect("apply drop intro");
        let after_drop =
            &sess.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(
            after_drop.get("1:0").map(String::as_str),
            Some("EDITED East caption")
        );
        assert!(
            !after_drop.contains_key("1:2"),
            "West must not inherit East's edited caption"
        );

        // (b) Adding a paragraph before East shifts East from 1:0 -> 1:1.
        let stage_add_intro = sess
            .stage_replace_manuscript(
                &reg,
                Some("v3.md"),
                encode_test_work(&make_two_plate_work(1, true)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage add intro");
        assert_eq!(stage_add_intro.images_preserved_overrides, 1);
        assert_eq!(stage_add_intro.images_dropped_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_add_intro.stage_id,
            expected_state_version: stage_add_intro.state_version,
            source_digest: stage_add_intro.source_digest,
        })
        .expect("apply add intro");
        let after_add = &sess.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(
            after_add.get("1:1").map(String::as_str),
            Some("EDITED East caption")
        );
        assert!(!after_add.contains_key("1:3"));

        // (c) Removing the East figure drops East's override and reports it in images_dropped_overrides.
        let stage_remove_east = sess
            .stage_replace_manuscript(
                &reg,
                Some("v4.md"),
                encode_test_work(&make_two_plate_work(1, false)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage remove east");
        assert_eq!(
            stage_remove_east.images_dropped_overrides, 1,
            "dropping East's edited caption must be reported honestly"
        );
        assert_eq!(stage_remove_east.images_preserved_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_remove_east.stage_id,
            expected_state_version: stage_remove_east.state_version,
            source_digest: stage_remove_east.source_digest,
        })
        .expect("apply remove east");
        assert!(
            !sess.project().unwrap().image_overrides.contains_key(&aid),
            "spec whose sole occurrence caption override was dropped should be removed cleanly"
        );

        fn make_custom_plate_work(captions: &[Option<&str>]) -> Work {
            let mut blocks = Vec::new();
            for (idx, cap) in captions.iter().enumerate() {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: format!("plate-{idx}"),
                    caption: cap.map(str::to_string),
                });
                blocks.push(Block::paragraph(vec![Inline::Text(format!(
                    "Spacer paragraph {idx}."
                ))]));
            }
            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Pass 2 and 3 Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        // (d) R3A-05 Pass 3: old `[C("a"), U1, U2]` (indices 0, 2, 4) -> new `[U1', U2']`
        // (indices 0, 2). Removing `C("a")` must zip remaining uncaptioned `U1 -> U1'` (1:2 -> 1:0)
        // and `U2 -> U2'` (1:4 -> 1:2) instead of zipping by absolute index.
        let mut sess_p3 = QuireSession::new();
        sess_p3.replace_project(
            Project::from_work(make_custom_plate_work(&[Some("a"), None, None])),
            AssetStore::default(),
        );
        let mut spec_p3 = ImageSpec::default();
        spec_p3
            .occurrence_caption_overrides
            .insert("1:0".into(), "Override C(a)".into());
        spec_p3
            .occurrence_caption_overrides
            .insert("1:2".into(), "Override U1".into());
        spec_p3
            .occurrence_caption_overrides
            .insert("1:4".into(), "Override U2".into());
        sess_p3
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_p3);
        let stage_p3 = sess_p3
            .stage_replace_manuscript(
                &reg,
                Some("p3.md"),
                encode_test_work(&make_custom_plate_work(&[None, None])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage Pass 3 remap");
        assert_eq!(stage_p3.images_preserved_overrides, 1);
        assert_eq!(stage_p3.images_dropped_overrides, 1);
        sess_p3
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_p3.stage_id,
                expected_state_version: stage_p3.state_version,
                source_digest: stage_p3.source_digest,
            })
            .expect("apply Pass 3 remap");
        let after_p3 =
            &sess_p3.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_p3.len(), 2);
        assert_eq!(after_p3.get("1:0").map(String::as_str), Some("Override U1"));
        assert_eq!(after_p3.get("1:2").map(String::as_str), Some("Override U2"));

        // (e) R3A-05 Pass 2: old `[U1, U2, C("a")]` (indices 0, 2, 4) -> new `[C("a"), U1', U2']`
        // (indices 0, 2, 4). Pass 1 claims `C("a")` (`1:4 -> 1:0`), and Pass 2 must zip remaining
        // `U1 -> U1'` (`1:0 -> 1:2`) and `U2 -> U2'` (`1:2 -> 1:4`).
        let mut sess_p2 = QuireSession::new();
        sess_p2.replace_project(
            Project::from_work(make_custom_plate_work(&[None, None, Some("a")])),
            AssetStore::default(),
        );
        let mut spec_p2 = ImageSpec::default();
        spec_p2
            .occurrence_caption_overrides
            .insert("1:0".into(), "Override U1".into());
        spec_p2
            .occurrence_caption_overrides
            .insert("1:2".into(), "Override U2".into());
        spec_p2
            .occurrence_caption_overrides
            .insert("1:4".into(), "Override C(a)".into());
        sess_p2
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_p2);
        let stage_p2 = sess_p2
            .stage_replace_manuscript(
                &reg,
                Some("p2.md"),
                encode_test_work(&make_custom_plate_work(&[Some("a"), None, None])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage Pass 2 remap");
        assert_eq!(stage_p2.images_preserved_overrides, 1);
        assert_eq!(stage_p2.images_dropped_overrides, 0);
        sess_p2
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_p2.stage_id,
                expected_state_version: stage_p2.state_version,
                source_digest: stage_p2.source_digest,
            })
            .expect("apply Pass 2 remap");
        let after_p2 =
            &sess_p2.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_p2.len(), 3);
        assert_eq!(
            after_p2.get("1:0").map(String::as_str),
            Some("Override C(a)")
        );
        assert_eq!(after_p2.get("1:2").map(String::as_str), Some("Override U1"));
        assert_eq!(after_p2.get("1:4").map(String::as_str), Some("Override U2"));

        fn make_labeled_plate_work(entries: &[(Option<&str>, Option<&str>)]) -> Work {
            let mut blocks = Vec::new();
            for (idx, (cap, spacer)) in entries.iter().enumerate() {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: format!("plate-{idx}"),
                    caption: cap.map(str::to_string),
                });
                if let Some(text) = spacer {
                    blocks.push(Block::paragraph(vec![Inline::Text((*text).to_string())]));
                }
            }
            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Labeled Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        // (f) R4-03 Case 1: old `[C("Source East") + Spacer A, U_B + Spacer B]` ->
        // new `[U_B + Spacer B, U_C + Spacer C]`.
        // Removing captioned `C("Source East")` and adding uncaptioned `U_C` keeps total count
        // equal (2 -> 2), so Pass 2 MUST NOT match removed `C("Source East")` onto `U_B` or `U_C`.
        // `U_B` keeps its override at `1:0` via its unique adjacent spacer, `C("Source East")` is
        // dropped, and `U_C` has no override.
        let mut sess_r4_c1 = QuireSession::new();
        sess_r4_c1.replace_project(
            Project::from_work(make_labeled_plate_work(&[
                (Some("Source East"), Some("Spacer A.")),
                (None, Some("Spacer B.")),
            ])),
            AssetStore::default(),
        );
        let mut spec_c1 = ImageSpec::default();
        spec_c1
            .occurrence_caption_overrides
            .insert("1:0".into(), "EDITED EAST".into());
        spec_c1
            .occurrence_caption_overrides
            .insert("1:2".into(), "EDITED UNCAP B".into());
        sess_r4_c1
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_c1);
        let stage_c1 = sess_r4_c1
            .stage_replace_manuscript(
                &reg,
                Some("r4_c1.md"),
                encode_test_work(&make_labeled_plate_work(&[
                    (None, Some("Spacer B.")),
                    (None, Some("Spacer C.")),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage R4-03 Case 1");
        assert_eq!(stage_c1.images_preserved_overrides, 1);
        assert_eq!(stage_c1.images_dropped_overrides, 1);
        sess_r4_c1
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_c1.stage_id,
                expected_state_version: stage_c1.state_version,
                source_digest: stage_c1.source_digest,
            })
            .expect("apply R4-03 Case 1");
        let after_c1 =
            &sess_r4_c1.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_c1.len(), 1);
        assert_eq!(
            after_c1.get("1:0").map(String::as_str),
            Some("EDITED UNCAP B")
        );
        assert!(!after_c1.contains_key("1:2"));

        // (g) R4-03 Case 2: old `[U_A, C("Source East")]` -> new `[C("Source East"), C("Source North")]`.
        // Removing uncaptioned `U_A` and adding captioned `C("Source North")` must drop `U_A`'s
        // override instead of shifting it onto `C("Source North")`.
        let mut sess_r4_c2 = QuireSession::new();
        sess_r4_c2.replace_project(
            Project::from_work(make_custom_plate_work(&[None, Some("Source East")])),
            AssetStore::default(),
        );
        let mut spec_c2 = ImageSpec::default();
        spec_c2
            .occurrence_caption_overrides
            .insert("1:0".into(), "EDITED UA".into());
        spec_c2
            .occurrence_caption_overrides
            .insert("1:2".into(), "EDITED EAST".into());
        sess_r4_c2
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_c2);
        let stage_c2 = sess_r4_c2
            .stage_replace_manuscript(
                &reg,
                Some("r4_c2.md"),
                encode_test_work(&make_custom_plate_work(&[
                    Some("Source East"),
                    Some("Source North"),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage R4-03 Case 2");
        assert_eq!(stage_c2.images_preserved_overrides, 1);
        assert_eq!(stage_c2.images_dropped_overrides, 1);
        sess_r4_c2
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_c2.stage_id,
                expected_state_version: stage_c2.state_version,
                source_digest: stage_c2.source_digest,
            })
            .expect("apply R4-03 Case 2");
        let after_c2 =
            &sess_r4_c2.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_c2.len(), 1);
        assert_eq!(after_c2.get("1:0").map(String::as_str), Some("EDITED EAST"));
        assert!(!after_c2.contains_key("1:2"));

        // (h) F3: old `[U_A (custom override), U_B]` -> new `[1 uncaptioned figure]`.
        // When uncaptioned counts differ (2 -> 1) and the survivor is not uniquely anchored to A,
        // Pass 2 MUST NOT zip positionally: A's custom override drops cleanly and the survivor has
        // no custom caption (both with identical/missing spacers and when B survives with its own
        // spacer).
        for (label, old_entries, new_entries) in [
            (
                "ambiguous uncaptioned survivor",
                vec![
                    (None, Some("Shared spacer.")),
                    (None, Some("Shared spacer.")),
                ],
                vec![(None, Some("Shared spacer."))],
            ),
            (
                "B survives after deleting A",
                vec![(None, Some("Spacer A.")), (None, Some("Spacer B."))],
                vec![(None, Some("Spacer B."))],
            ),
        ] {
            let mut sess_f3 = QuireSession::new();
            sess_f3.replace_project(
                Project::from_work(make_labeled_plate_work(&old_entries)),
                AssetStore::default(),
            );
            let mut spec_f3 = ImageSpec::default();
            spec_f3
                .occurrence_caption_overrides
                .insert("1:0".into(), "CUSTOM A".into());
            sess_f3
                .project_mut()
                .unwrap()
                .image_overrides
                .insert(aid.clone(), spec_f3);
            let stage_f3 = sess_f3
                .stage_replace_manuscript(
                    &reg,
                    Some("f3.md"),
                    encode_test_work(&make_labeled_plate_work(&new_entries)),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage F3");
            assert_eq!(
                stage_f3.images_preserved_overrides, 0,
                "F3 ({label}): must not preserve A's override"
            );
            assert_eq!(
                stage_f3.images_dropped_overrides, 1,
                "F3 ({label}): must report dropped override"
            );
            sess_f3
                .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                    stage_id: stage_f3.stage_id,
                    expected_state_version: stage_f3.state_version,
                    source_digest: stage_f3.source_digest,
                })
                .expect("apply F3");
            assert!(
                !sess_f3
                    .project()
                    .unwrap()
                    .image_overrides
                    .contains_key(&aid),
                "F3 ({label}): survivor must have NO custom caption override"
            );
        }
    }
}
