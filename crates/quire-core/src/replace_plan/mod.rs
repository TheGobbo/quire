//! Pure, session-independent planning pipeline for Staged Replace Manuscript Source.

mod assets;
mod nodes;
mod occurrences;
mod volumes;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::importer::StructurePolicy;
use crate::importer::postprocess::collapse_ws;
use crate::model::{Asset, AssetId, Block, ImageSpec, LiteraryNode, PhysicalBook, Project, Work};

pub(crate) const MAX_DISPLAY_ITEMS: usize = 50;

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

/// Explicit review decision for one uncorroborated Replace Source match candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReplaceMatchDecision {
    /// Do not transfer the old override onto the candidate (default).
    #[default]
    Drop,
    /// Carry the old override onto the reviewed candidate.
    Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReplaceMatchReviewKind {
    ChapterOverride,
    FigureCaptionOverride,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReplaceMatchEvidence {
    PositionalOnly,
    AmbiguousCandidate,
    /// Same unique title, but most of the prose differs.
    TitleOnly,
}

/// One uncorroborated positional or ambiguous candidate surfaced for explicit user review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceMatchReviewRow {
    pub row_id: String,
    pub kind: ReplaceMatchReviewKind,
    pub old_label: String,
    pub candidate_new_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub old_context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub candidate_new_context: Option<String>,
    pub evidence: ReplaceMatchEvidence,
    pub decision: ReplaceMatchDecision,
}

fn deserialize_null_default<'de, D, T>(de: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(de)?.unwrap_or_default())
}

/// Migration policy choices for `stage_replace_manuscript` (the dry-run report matches apply 1:1).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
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
    /// Per-row review decisions keyed by `ReplaceMatchReviewRow.row_id`.
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional, type = "Record<string, ReplaceMatchDecision>")
    )]
    pub match_overrides: BTreeMap<String, ReplaceMatchDecision>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SplitsMigrationStatus {
    #[default]
    Preserved,
    ResetToSingleVolume,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceImageConflict {
    pub asset_id: AssetId,
    pub incoming_asset_id: AssetId,
    pub resolution: ReplaceImageConflictPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChromeAssetAction {
    Preserved,
    PromotedToCustom,
    Cleared,
}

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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    pub review_rows: Vec<ReplaceMatchReviewRow>,
    pub review_rows_omitted: usize,
    pub undo_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub undo_warning: Option<StructuredWarning>,
    pub import_warnings: Vec<String>,
    pub structured_import_warnings: Vec<StructuredWarning>,
}

/// Committed delta held on [`crate::session::QuireSession`] between stage and apply.
pub(crate) struct StagedReplacePlan {
    pub(crate) stage_id: String,
    pub(crate) state_version: u64,
    pub(crate) source_digest: String,
    pub(crate) incoming_work: Work,
    pub(crate) planned_volumes: Vec<PhysicalBook>,
    pub(crate) planned_image_overrides: BTreeMap<AssetId, ImageSpec>,
    pub(crate) removed_old_asset_ids: Vec<AssetId>,
    pub(crate) overwrite_assets: Vec<(AssetId, Asset)>,
    pub(crate) new_assets: Vec<(AssetId, Asset)>,
    pub(crate) promoted_chrome: Vec<(AssetId, AssetId)>,
}

/// Shared per-work SHA-256 hex digest caches reused between node matching and asset matching.
#[derive(Default)]
pub(crate) struct AssetHashCaches {
    pub(crate) old: HashMap<AssetId, String>,
    pub(crate) new: HashMap<AssetId, String>,
}

/// Inputs to [`build_replace_plan`] bundled to keep the entry signature compact.
pub(crate) struct ReplacePlanRequest {
    pub(crate) stage_id: String,
    pub(crate) state_version: u64,
    pub(crate) source_digest: String,
    pub(crate) options: ReplaceManuscriptStageOptions,
    pub(crate) referenced_font_bytes: usize,
    pub(crate) max_undo_asset_bytes: usize,
}

/// Pure planning entry point: runs `nodes -> volumes -> assets -> occurrences -> validate`.
pub(crate) fn build_replace_plan(
    project: &Project,
    old_work: &Work,
    mut incoming: Work,
    req: ReplacePlanRequest,
) -> Result<(StagedReplacePlan, ReplaceManuscriptStageReport), SessionError> {
    let mut report = ReplaceManuscriptStageReport {
        stage_id: req.stage_id.clone(),
        state_version: req.state_version,
        source_digest: req.source_digest.clone(),
        options: req.options,
        undo_available: true,
        import_warnings: incoming.import_warnings.clone(),
        structured_import_warnings: incoming.structured_import_warnings.clone(),
        ..Default::default()
    };

    let old_resolved = old_work.resolved_titles();
    let mut hashes = AssetHashCaches::default();
    let node_map = nodes::plan_nodes(
        project,
        old_work,
        &old_resolved,
        &mut incoming,
        &mut hashes,
        &mut report,
    )?;
    let mut planned_volumes = volumes::plan_volumes(
        project,
        old_work,
        &old_resolved,
        &incoming,
        &node_map,
        &mut report,
    );
    let asset_mig = assets::plan_assets(
        project,
        old_work,
        &mut incoming,
        &mut planned_volumes,
        &mut hashes,
        (req.referenced_font_bytes, req.max_undo_asset_bytes),
        &mut report,
    )?;
    let planned_image_overrides = occurrences::plan_image_overrides(
        project,
        old_work,
        &old_resolved,
        &incoming,
        &node_map,
        &asset_mig,
        &mut report,
    );

    let valid_row_ids: HashSet<&str> = report
        .review_rows
        .iter()
        .map(|row| row.row_id.as_str())
        .collect();
    report
        .options
        .match_overrides
        .retain(|key, _| valid_row_ids.contains(key.as_str()));

    Project::validate_literary_plan(
        &project.version,
        &incoming,
        &planned_volumes,
        &planned_image_overrides,
        |aid| asset_mig.taken_work_ids.contains(aid) || asset_mig.planned_custom_ids.contains(aid),
    )
    .map_err(SessionError::from)?;

    Ok((
        StagedReplacePlan {
            stage_id: req.stage_id,
            state_version: req.state_version,
            source_digest: req.source_digest,
            incoming_work: incoming,
            planned_volumes,
            planned_image_overrides,
            removed_old_asset_ids: asset_mig.removed_old_asset_ids,
            overwrite_assets: asset_mig.overwrite_assets,
            new_assets: asset_mig.new_assets,
            promoted_chrome: asset_mig.promoted_chrome_list,
        },
        report,
    ))
}

/// Deterministic 1-to-1 exclusive bijection driven by an ordered evidence ladder.
pub(crate) struct Bijection {
    old_to_new: Vec<Option<usize>>,
    new_to_old: Vec<Option<usize>>,
}

impl Bijection {
    pub(crate) fn new(old_len: usize, new_len: usize) -> Self {
        Self {
            old_to_new: vec![None; old_len],
            new_to_old: vec![None; new_len],
        }
    }

    pub(crate) fn pair(&mut self, oi: usize, ni: usize) -> bool {
        if self.old_to_new[oi].is_some() || self.new_to_old[ni].is_some() {
            return false;
        }
        self.old_to_new[oi] = Some(ni);
        self.new_to_old[ni] = Some(oi);
        true
    }

    pub(crate) fn is_old_matched(&self, oi: usize) -> bool {
        self.old_to_new[oi].is_some()
    }
    pub(crate) fn is_new_matched(&self, ni: usize) -> bool {
        self.new_to_old[ni].is_some()
    }

    pub(crate) fn pairs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.old_to_new
            .iter()
            .enumerate()
            .filter_map(|(oi, ni)| ni.map(|ni| (oi, ni)))
    }

    fn pair_buckets<K: Ord>(
        &mut self,
        old_b: BTreeMap<K, Vec<usize>>,
        new_b: BTreeMap<K, Vec<usize>>,
        unique_only: bool,
        accept: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Vec<(usize, usize)> {
        let mut added = Vec::new();
        for (k, ois) in old_b {
            let Some(nis) = new_b.get(&k) else { continue };
            if (!unique_only && ois.len() == nis.len()) || (ois.len() == 1 && nis.len() == 1) {
                for (&oi, &ni) in ois.iter().zip(nis.iter()) {
                    if accept(oi, ni) && self.pair(oi, ni) {
                        added.push((oi, ni));
                    }
                }
            }
        }
        added
    }

    fn bucket_unmatched<'a, T, K: Ord>(
        items: &'a [T],
        sub: Option<&[usize]>,
        used: &[Option<usize>],
        key_fn: &dyn Fn(&'a T) -> Option<K>,
    ) -> BTreeMap<K, Vec<usize>> {
        let mut map: BTreeMap<K, Vec<usize>> = BTreeMap::new();
        let mut visit = |i: usize| {
            if used[i].is_none()
                && let Some(k) = key_fn(&items[i])
            {
                map.entry(k).or_default().push(i);
            }
        };
        match sub {
            Some(s) => s.iter().copied().for_each(&mut visit),
            None => (0..items.len()).for_each(&mut visit),
        }
        map
    }

    pub(crate) fn pair_by_key<'a, T, K: Ord>(
        &mut self,
        old: &'a [T],
        new: &'a [T],
        subsets: Option<(&[usize], &[usize])>,
        unique_only: bool,
        key_fn: &dyn Fn(&'a T) -> Option<K>,
        accept: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Vec<(usize, usize)> {
        let old_b = Self::bucket_unmatched(old, subsets.map(|s| s.0), &self.old_to_new, key_fn);
        if old_b.is_empty() {
            return Vec::new();
        }
        let new_b = Self::bucket_unmatched(new, subsets.map(|s| s.1), &self.new_to_old, key_fn);
        self.pair_buckets(old_b, new_b, unique_only, accept)
    }

    pub(crate) fn pair_unique<'a, T, K: Ord>(
        &mut self,
        old: &'a [T],
        new: &'a [T],
        key_fn: impl Fn(&'a T) -> Option<K>,
    ) -> Vec<(usize, usize)> {
        self.pair_by_key(old, new, None, true, &key_fn, &mut |_, _| true)
    }

    pub(crate) fn pair_equal_cardinality<'a, T, K: Ord>(
        &mut self,
        old: &'a [T],
        new: &'a [T],
        key_fn: impl Fn(&'a T) -> Option<K>,
    ) -> Vec<(usize, usize)> {
        self.pair_by_key(old, new, None, false, &key_fn, &mut |_, _| true)
    }

    /// Unmatched duplicate-key buckets (`N == N >= 2` or `N >= 2` to `1` with one stateful item).
    pub(crate) fn ambiguous_candidates<'a, T, K: Ord>(
        &self,
        old: &'a [T],
        new: &'a [T],
        key_fn: impl Fn(&'a T) -> Option<K>,
        is_stateful: impl Fn(usize) -> bool,
    ) -> Vec<(usize, usize)> {
        let old_b = Self::bucket_unmatched(old, None, &self.old_to_new, &key_fn);
        if old_b.is_empty() {
            return Vec::new();
        }
        let new_b = Self::bucket_unmatched(new, None, &self.new_to_old, &key_fn);
        let mut out = Vec::new();
        for (k, ois) in old_b {
            let Some(nis) = new_b.get(&k) else { continue };
            if ois.len() == nis.len() && ois.len() >= 2 {
                out.extend(
                    ois.into_iter()
                        .zip(nis.iter().copied())
                        .filter(|(oi, _)| is_stateful(*oi)),
                );
            } else if ois.len() >= 2 && nis.len() == 1 {
                let st: Vec<usize> = ois.into_iter().filter(|&oi| is_stateful(oi)).collect();
                if st.len() == 1 {
                    out.push((st[0], nis[0]));
                }
            }
        }
        out
    }
}

pub(crate) fn push_capped_limit<T>(list: &mut Vec<T>, omitted: &mut usize, limit: usize, value: T) {
    if list.len() < limit {
        list.push(value);
    } else {
        *omitted = omitted.saturating_add(1);
    }
}

pub(crate) fn push_capped<T>(list: &mut Vec<T>, omitted: &mut usize, value: T) {
    push_capped_limit(list, omitted, MAX_DISPLAY_ITEMS, value);
}

/// Content-binds a review row identifier so stale `Keep` overrides cannot match a different file.
pub(crate) fn row_digest8(parts: &[&str]) -> String {
    let mut buf = Vec::new();
    for part in parts {
        buf.extend_from_slice(&(part.len() as u64).to_le_bytes());
        buf.extend_from_slice(part.as_bytes());
    }
    crate::sha256::sha256_hex(&buf)[..8].to_string()
}

pub(crate) fn max_tree_node_id(nodes: &[LiteraryNode]) -> u32 {
    nodes
        .iter()
        .map(|n| n.id.0.max(max_tree_node_id(&n.children)))
        .max()
        .unwrap_or(0)
}

pub(crate) fn truncate_snippet(raw: &str, max_chars: usize) -> Option<String> {
    let collapsed = collapse_ws(raw);
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= max_chars {
        return Some(collapsed);
    }
    let prefix: String = collapsed
        .chars()
        .take(max_chars.saturating_sub(3))
        .collect();
    Some(format!("{}...", prefix.trim_end()))
}

pub(crate) fn display_basename(raw: &str) -> &str {
    raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim()
}

pub(crate) fn normalized_basename(raw: &str) -> String {
    display_basename(raw).to_ascii_lowercase()
}

/// Extracts prose text from `block` without leaking raw `AssetId` strings from `Block::Image`,
/// keeping chapter fingerprints and prose anchors invariant under asset-ID renames.
pub(crate) fn block_prose_text(block: &Block) -> String {
    match block {
        Block::Image { caption, .. } => caption.clone().unwrap_or_default(),
        Block::BlockQuote(inner) => inner
            .iter()
            .map(block_prose_text)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        _ => block.plain_text(),
    }
}
