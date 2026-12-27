//! Pure, session-independent planning pipeline for Staged Replace Manuscript Source.

mod assets;
mod nodes;
mod occurrences;
mod selection;
mod volumes;

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::importer::StructurePolicy;
use crate::importer::postprocess::collapse_ws;
use crate::model::{
    Asset, AssetId, Block, ImageSpec, LiteraryNode, NodeId, PhysicalBook, Project, Work,
};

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
    /// Chapters left out of print that the incoming file does not carry. They stay in the book,
    /// still left out, with no question asked.
    pub excluded_chapters_kept: usize,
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
    pub(crate) selection_warnings: Vec<StructuredWarning>,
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
    pub(crate) max_archive_total_bytes: usize,
}

/// Titles of the incoming manuscript, numbered as a fresh import of it prints.
pub(crate) fn incoming_titles(project: &Project, incoming: &Work) -> HashMap<NodeId, String> {
    let printed = incoming.default_book_node_ids().into_iter().collect();
    let numbers = incoming.chapter_numbers(&printed);
    match project.volumes.first() {
        Some(vol) => incoming.resolved_titles_for(&vol.layout, &numbers),
        None => incoming.resolved_titles_for(&Default::default(), &numbers),
    }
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

    // The old side reads as the Studio tree names it. The incoming side is numbered as a fresh
    // import of it prints, which no match decision changes, so review row ids stay stable.
    let old_resolved = old_work.resolved_titles_across(&project.volumes);
    let mut hashes = AssetHashCaches::default();
    let node_map = nodes::plan_nodes(
        project,
        old_work,
        &old_resolved,
        &mut incoming,
        &mut hashes,
        &mut report,
    )?;
    let (mut planned_volumes, migration_warnings) = volumes::plan_volumes(
        project,
        old_work,
        &old_resolved,
        &incoming,
        &node_map,
        &mut report,
    );
    // Added chapters read as the tree will name them once the plan applies.
    let planned_titles = incoming.resolved_titles_across(&planned_volumes);
    for leaf in incoming.reading_order_nodes() {
        if !node_map.matched_leaves.contains(&leaf.id) {
            push_capped(
                &mut report.added_chapters,
                &mut report.added_chapters_omitted,
                planned_titles[&leaf.id].clone(),
            );
        }
    }
    let asset_mig = assets::plan_assets(
        project,
        old_work,
        &mut incoming,
        &mut planned_volumes,
        &mut hashes,
        &nodes::kept_leaf_assets(old_work, &node_map.kept_left_out, &node_map.kept_prose),
        (
            req.referenced_font_bytes,
            req.max_undo_asset_bytes,
            req.max_archive_total_bytes,
        ),
        &mut report,
    )?;
    // Kept nodes and prose go back after the asset plan, so its renames of incoming pictures
    // never touch the old pictures they show.
    nodes::restore_kept_leaves(old_work, &mut incoming, &node_map.kept_left_out);
    nodes::restore_kept_prose(old_work, &mut incoming, &node_map.kept_prose);
    let mut selection_warnings = selection::reset_changed_selections(
        old_work,
        &project.volumes,
        &incoming,
        &mut planned_volumes,
        &asset_mig,
    )?;
    selection_warnings.extend(migration_warnings);
    if report.splits_status == SplitsMigrationStatus::ResetToSingleVolume {
        selection_warnings.extend(
            project
                .volumes
                .iter()
                .skip(1)
                .filter_map(StructuredWarning::book_print_selection_reset),
        );
        // Selection notices identify the previous owners, before renumbering.
        let first = &mut planned_volumes[0];
        first.id = 1;
        if first.subtitle_pattern.take().is_some() {
            first.subtitle = None;
        }
    } else {
        crate::structure::subtitles::refresh(&incoming, &mut planned_volumes)?;
    }
    for warning in &selection_warnings {
        report.import_warnings.push(warning.message.clone());
        report.structured_import_warnings.push(warning.clone());
    }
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
            selection_warnings,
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

#[cfg(test)]
mod tests {
    mod selection;

    use super::*;
    use crate::model::{
        AssetStore, ChapterOverride, Inline, NodeId, NodeKind, SourceFormat, WorkMetadata,
    };

    fn para(text: &str) -> Block {
        Block::paragraph(vec![Inline::Text(text.to_string())])
    }

    fn leaf(id: u32, title: &str, blocks: Vec<Block>) -> LiteraryNode {
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.to_string(),
            blocks,
            children: Vec::new(),
        }
    }

    fn plan(
        project: &Project,
        incoming: Work,
        options: ReplaceManuscriptStageOptions,
    ) -> (StagedReplacePlan, ReplaceManuscriptStageReport) {
        let old_work = project.work().expect("literary work");
        build_replace_plan(
            project,
            old_work,
            incoming,
            ReplacePlanRequest {
                stage_id: "stage-test".into(),
                state_version: 1,
                source_digest: "deadbeef".into(),
                options,
                referenced_font_bytes: 0,
                max_undo_asset_bytes: 64 * 1024 * 1024,
                max_archive_total_bytes: crate::policy::MAX_ARCHIVE_TOTAL_BYTES,
            },
        )
        .expect("build replace plan")
    }

    #[test]
    fn title_only_prose_similarity_handles_unspaced_thai_and_short_chapters_with_shared_footer() {
        const FOOTER: &str = "Published under serial rights notice copyright twenty twenty six all editions reserved by the press house.";

        // 1. Short chapter rewritten under the same title with a long shared footer must go to TitleOnly review.
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Footer Test".into(),
                ..Default::default()
            },
            tree: vec![
                leaf(
                    1,
                    "Alpha",
                    vec![para("Short opening scene at the harbor."), para(FOOTER)],
                ),
                leaf(
                    2,
                    "Beta",
                    vec![
                        para("Second chapter walks inland through cedar trees."),
                        para(FOOTER),
                    ],
                ),
            ],
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.custom_assets.insert(
            "initials/A.svg",
            "image/svg+xml",
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10'/></svg>".to_vec(),
        );
        proj.volumes[0].layout.chapter_overrides.insert(
            NodeId(1),
            ChapterOverride {
                drop_cap_asset: Some(AssetId("initials/A.svg".into())),
                ..Default::default()
            },
        );
        let inc_rewritten = Work {
            metadata: WorkMetadata {
                title: "Footer Test".into(),
                ..Default::default()
            },
            tree: vec![
                leaf(
                    10,
                    "Alpha",
                    vec![
                        para("Completely different winter cabin dialogue."),
                        para(FOOTER),
                    ],
                ),
                leaf(
                    11,
                    "Beta",
                    vec![
                        para("Second chapter walks inland through cedar trees."),
                        para(FOOTER),
                    ],
                ),
            ],
            ..Default::default()
        };
        let (_, report) = plan(
            &proj,
            inc_rewritten,
            ReplaceManuscriptStageOptions::default(),
        );
        assert_eq!(report.review_rows.len(), 1, "{:?}", report.review_rows);
        assert_eq!(
            report.review_rows[0].evidence,
            ReplaceMatchEvidence::TitleOnly
        );
        assert_eq!(report.chapter_overrides_migrated, 0);

        // 2. Unspaced Thai script: light edit auto-matches; full rewrite goes to TitleOnly review.
        let thai_orig = "การเดินทางในยามเช้าผ่านป่าสนและลำธารใสเย็นอย่างสงบเงียบในฤดูหนาวของภาคเหนือ";
        let thai_edit = "การเดินทางในยามเช้าผ่านป่าสนและลำธารใสเย็นอย่างสงบเงียบในฤดูฝนของภาคเหนือ";
        let thai_rewritten = "เรือสำเภาแล่นออกจากท่าเรือใหญ่กลางพายุฝนฟ้าคะนองมุ่งสู่เกาะห่างไกลโพ้นทะเล";
        let old_thai = Work {
            metadata: WorkMetadata {
                title: "Thai Book".into(),
                ..Default::default()
            },
            tree: vec![
                leaf(1, "บทที่ ๑", vec![para(thai_orig)]),
                leaf(2, "บทที่ ๒", vec![para("เนื้อหาบทที่สองไม่เปลี่ยนแปลงเพื่อยึดตำแหน่ง")]),
            ],
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut proj_thai = Project::from_work(old_thai);
        proj_thai.custom_assets.insert(
            "initials/T.svg",
            "image/svg+xml",
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10'/></svg>".to_vec(),
        );
        proj_thai.volumes[0].layout.chapter_overrides.insert(
            NodeId(1),
            ChapterOverride {
                drop_cap_asset: Some(AssetId("initials/T.svg".into())),
                ..Default::default()
            },
        );
        let inc_thai_edit = Work {
            tree: vec![
                leaf(10, "บทที่ ๑", vec![para(thai_edit)]),
                leaf(11, "บทที่ ๒", vec![para("เนื้อหาบทที่สองไม่เปลี่ยนแปลงเพื่อยึดตำแหน่ง")]),
            ],
            ..Default::default()
        };
        let (_, edit_rep) = plan(
            &proj_thai,
            inc_thai_edit,
            ReplaceManuscriptStageOptions::default(),
        );
        assert!(
            edit_rep.review_rows.is_empty(),
            "lightly edited unspaced Thai chapter must auto-match: {:?}",
            edit_rep.review_rows
        );
        assert_eq!(edit_rep.chapter_overrides_migrated, 1);

        let inc_thai_rewritten = Work {
            tree: vec![
                leaf(10, "บทที่ ๑", vec![para(thai_rewritten)]),
                leaf(11, "บทที่ ๒", vec![para("เนื้อหาบทที่สองไม่เปลี่ยนแปลงเพื่อยึดตำแหน่ง")]),
            ],
            ..Default::default()
        };
        let (_, rew_rep) = plan(
            &proj_thai,
            inc_thai_rewritten,
            ReplaceManuscriptStageOptions::default(),
        );
        assert_eq!(rew_rep.review_rows.len(), 1);
        assert_eq!(
            rew_rep.review_rows[0].evidence,
            ReplaceMatchEvidence::TitleOnly
        );
    }

    #[test]
    fn a_chapter_is_known_by_its_prose_whatever_its_picture_captions_say() {
        let mut old_assets = AssetStore::default();
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'/>".to_vec();
        old_assets.insert("map.svg", "image/svg+xml", svg.clone());
        let blocks = |caption: Option<&str>| {
            vec![
                para("Before the map."),
                Block::Image {
                    asset_id: AssetId("map.svg".into()),
                    alt: String::new(),
                    caption: caption.map(str::to_string),
                },
                para("After the map."),
            ]
        };
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter.")]),
                leaf(2, "Maps", blocks(None)),
            ],
            assets: old_assets,
            next_node_id: Some(3),
            ..Default::default()
        };
        let proj = Project::from_work(old_work);
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("map.svg", "image/svg+xml", svg);
        // The export wrote a caption set in Quire, and the title came back changed.
        let incoming = Work {
            tree: vec![
                leaf(10, "Opening", vec![para("The first chapter.")]),
                leaf(11, "Part One / Maps", blocks(Some("A map drawn in Quire"))),
            ],
            assets: inc_assets,
            ..Default::default()
        };
        let (_, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.added_chapters.is_empty(), "{report:?}");
        assert_eq!(report.matched_chapters, 2);
    }

    #[test]
    fn a_chapter_is_known_by_its_prose_when_an_override_replaced_its_caption_paragraph() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'/>".to_vec();
        let picture = |caption: Option<&str>| Block::Image {
            asset_id: AssetId("harbour.svg".into()),
            alt: String::new(),
            caption: caption.map(str::to_string),
        };
        let mut old_assets = AssetStore::default();
        old_assets.insert("harbour.svg", "image/svg+xml", svg.clone());
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter.")]),
                leaf(
                    2,
                    "Harbour",
                    vec![
                        para("Before the harbour."),
                        picture(None),
                        para("Fig. 2. The harbour."),
                        para("After the harbour."),
                    ],
                ),
            ],
            assets: old_assets,
            next_node_id: Some(3),
            ..Default::default()
        };
        let proj = Project::from_work(old_work);
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("harbour.svg", "image/svg+xml", svg);
        // The export wrote the caption override in place of the caption paragraph, and the title
        // came back changed.
        let incoming = Work {
            tree: vec![
                leaf(10, "Opening", vec![para("The first chapter.")]),
                leaf(
                    11,
                    "Part One / Harbour",
                    vec![
                        para("Before the harbour."),
                        picture(Some("The harbour at dawn")),
                        para("After the harbour."),
                    ],
                ),
            ],
            assets: inc_assets,
            ..Default::default()
        };
        let (_, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.added_chapters.is_empty(), "{report:?}");
        assert_eq!(report.matched_chapters, 2);
    }

    #[test]
    fn an_untitled_plate_with_a_caption_paragraph_is_known_by_its_picture() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'/>".to_vec();
        let picture = |caption: Option<&str>| Block::Image {
            asset_id: AssetId("plate.svg".into()),
            alt: String::new(),
            caption: caption.map(str::to_string),
        };
        let mut old_assets = AssetStore::default();
        old_assets.insert("plate.svg", "image/svg+xml", svg.clone());
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter.")]),
                leaf(2, "", vec![picture(None), para("Fig. 2. The harbour.")]),
                leaf(3, "Closing", vec![para("The last chapter.")]),
            ],
            assets: old_assets,
            next_node_id: Some(4),
            ..Default::default()
        };
        let proj = Project::from_work(old_work);
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("plate.svg", "image/svg+xml", svg);
        // A caption override took the place of the caption paragraph in the export.
        let incoming = Work {
            tree: vec![
                leaf(10, "Opening", vec![para("The first chapter.")]),
                leaf(11, "", vec![picture(Some("The harbour at dawn"))]),
                leaf(12, "Closing", vec![para("The last chapter.")]),
            ],
            assets: inc_assets,
            ..Default::default()
        };
        let (_, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.added_chapters.is_empty(), "{report:?}");
        assert_eq!(report.matched_chapters, 3);
    }

    #[test]
    fn a_printed_part_whose_chapters_are_all_left_out_keeps_one_copy() {
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter of the book.")]),
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Part,
                    title: "Letters".into(),
                    blocks: vec![para("An introduction to the letters, printed.")],
                    children: vec![
                        leaf(3, "First Letter", vec![para("Dear reader, left out.")]),
                        leaf(4, "Second Letter", vec![para("Dear editor, left out.")]),
                    ],
                },
            ],
            next_node_id: Some(5),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];
        // The default export keeps the part's own prose and drops its chapters, so the part
        // comes back as a plain chapter.
        let incoming = Work {
            tree: vec![
                leaf(10, "Opening", vec![para("The first chapter of the book.")]),
                leaf(
                    11,
                    "Letters",
                    vec![para("An introduction to the letters, printed.")],
                ),
            ],
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        fn ids(nodes: &[LiteraryNode], out: &mut Vec<u32>) {
            for n in nodes {
                out.push(n.id.0);
                ids(&n.children, out);
            }
        }
        let mut all = Vec::new();
        ids(&staged.incoming_work.tree, &mut all);
        all.sort_unstable();
        assert_eq!(all, [1, 2, 3, 4], "{:?}", staged.incoming_work.tree);
        assert_eq!(report.excluded_chapters_kept, 2);
    }

    #[test]
    fn a_part_left_out_whole_comes_back_with_its_own_prose() {
        let part = |id: u32, title: &str, prose: &str, children| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Part,
            title: title.into(),
            blocks: vec![para(prose)],
            children,
        };
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter of the book.")]),
                part(
                    2,
                    "Letters",
                    "An introduction to the letters, left out.",
                    vec![
                        leaf(3, "First Letter", vec![para("Dear reader, left out.")]),
                        part(
                            4,
                            "Replies",
                            "A note on the replies, left out.",
                            vec![leaf(5, "First Reply", vec![para("Dear writer, left out.")])],
                        ),
                    ],
                ),
            ],
            next_node_id: Some(6),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work.clone());
        proj.volumes[0].node_ids = vec![NodeId(1)];
        let incoming = Work {
            tree: vec![leaf(
                10,
                "Opening",
                vec![para("The first chapter of the book.")],
            )],
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        let tree = |t: &[LiteraryNode]| serde_json::to_value(t).expect("tree as json");
        assert_eq!(tree(&staged.incoming_work.tree), tree(&old_work.tree));
        assert_eq!(report.excluded_chapters_kept, 4, "{report:?}");
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.lost_containers.is_empty(), "{report:?}");
    }

    #[test]
    fn a_part_intro_left_out_of_print_stays_when_its_chapters_come_back() {
        let old_work = Work {
            tree: vec![
                leaf(1, "Opening", vec![para("The first chapter of the book.")]),
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Part,
                    title: "Letters".into(),
                    blocks: vec![para("An introduction to the letters, left out.")],
                    children: vec![leaf(3, "First Letter", vec![para("Dear reader, printed.")])],
                },
            ],
            next_node_id: Some(4),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work.clone());
        proj.volumes[0].node_ids = vec![NodeId(1), NodeId(3)];
        // The default export writes the part without its intro, around its printed chapter.
        let incoming = Work {
            tree: vec![
                leaf(10, "Opening", vec![para("The first chapter of the book.")]),
                LiteraryNode {
                    id: NodeId(11),
                    kind: NodeKind::Part,
                    title: "Letters".into(),
                    blocks: Vec::new(),
                    children: vec![leaf(
                        12,
                        "First Letter",
                        vec![para("Dear reader, printed.")],
                    )],
                },
            ],
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        let tree = |t: &[LiteraryNode]| serde_json::to_value(t).expect("tree as json");
        assert_eq!(tree(&staged.incoming_work.tree), tree(&old_work.tree));
        assert_eq!(report.excluded_chapters_kept, 1, "{report:?}");
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert_eq!(staged.planned_volumes[0].node_ids, [NodeId(1), NodeId(3)]);
    }

    #[test]
    fn pictures_kept_for_left_out_chapters_count_toward_the_archive_size() {
        let mut svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'>".to_vec();
        svg.extend(std::iter::repeat_n(b' ', 4096));
        svg.extend(b"<rect width='4' height='4'/></svg>");
        let mut old_assets = AssetStore::default();
        old_assets.insert("plate.svg", "image/svg+xml", svg);
        let old_work = Work {
            tree: vec![
                leaf(1, "One", vec![para("First chapter prose.")]),
                leaf(
                    2,
                    "Plate",
                    vec![Block::Image {
                        asset_id: AssetId("plate.svg".into()),
                        alt: String::new(),
                        caption: None,
                    }],
                ),
            ],
            assets: old_assets,
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.volumes[0].node_ids = vec![NodeId(1)];
        let incoming = || Work {
            tree: vec![leaf(10, "One", vec![para("First chapter prose.")])],
            ..Default::default()
        };
        // Fonts fill the archive up to just below the kept picture's size.
        let fonts =
            |headroom: usize| crate::policy::MAX_ARCHIVE_TOTAL_BYTES - 4 * 1024 * 1024 - headroom;
        let build = |headroom: usize| {
            build_replace_plan(
                &proj,
                proj.work().expect("literary work"),
                incoming(),
                ReplacePlanRequest {
                    stage_id: "stage-test".into(),
                    state_version: 1,
                    source_digest: "deadbeef".into(),
                    options: ReplaceManuscriptStageOptions::default(),
                    referenced_font_bytes: fonts(headroom),
                    max_undo_asset_bytes: 64 * 1024 * 1024,
                    max_archive_total_bytes: crate::policy::MAX_ARCHIVE_TOTAL_BYTES,
                },
            )
        };
        let (_, report) = build(64 * 1024).expect("room for the kept picture");
        assert_eq!(report.excluded_chapters_kept, 1);
        assert!(matches!(
            build(1024),
            Err(SessionError::ProjectArchiveFull { .. })
        ));
    }

    #[test]
    fn chapters_left_out_of_print_and_missing_from_the_file_stay_in_place_and_left_out() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'><rect width='4' height='4'/></svg>".to_vec();
        let mut old_assets = AssetStore::default();
        old_assets.insert("cover.svg", "image/svg+xml", svg);
        let part = |id: u32, children: Vec<LiteraryNode>| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Part,
            title: "Part".into(),
            blocks: Vec::new(),
            children,
        };
        let old_work = Work {
            tree: vec![
                leaf(
                    1,
                    "",
                    vec![Block::Image {
                        asset_id: AssetId("cover.svg".into()),
                        alt: String::new(),
                        caption: None,
                    }],
                ),
                part(
                    2,
                    vec![
                        leaf(3, "One", vec![para("First chapter prose.")]),
                        leaf(4, "Notes", vec![para("Left out by hand.")]),
                        leaf(5, "Two", vec![para("Second chapter prose.")]),
                    ],
                ),
                leaf(6, "End", vec![para("Closing prose.")]),
            ],
            assets: old_assets,
            next_node_id: Some(7),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.volumes[0].node_ids = vec![NodeId(3), NodeId(5), NodeId(6)];
        proj.image_overrides.insert(
            AssetId("cover.svg".into()),
            ImageSpec {
                grayscale: true,
                ..Default::default()
            },
        );
        let incoming = Work {
            tree: vec![
                part(
                    20,
                    vec![
                        leaf(21, "One", vec![para("First chapter prose.")]),
                        leaf(22, "Two", vec![para("Second chapter prose.")]),
                    ],
                ),
                leaf(23, "End", vec![para("Closing prose.")]),
            ],
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        let ids = |nodes: &[LiteraryNode]| nodes.iter().map(|n| n.id.0).collect::<Vec<_>>();
        let tree = &staged.incoming_work.tree;
        assert_eq!(ids(tree), [1, 2, 6]);
        assert_eq!(ids(&tree[1].children), [3, 4, 5]);
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.added_chapters.is_empty(), "{report:?}");
        assert!(
            report.lost_user_renames_or_exclusions.is_empty(),
            "{report:?}"
        );
        assert_eq!(report.after_chapters, report.before_chapters);
        assert_eq!(report.excluded_chapters_kept, 2);
        assert_eq!(
            staged.planned_volumes[0].node_ids,
            [NodeId(3), NodeId(5), NodeId(6)]
        );
        assert!(staged.removed_old_asset_ids.is_empty());
        assert!(staged.planned_image_overrides[&AssetId("cover.svg".into())].grayscale);
    }

    #[test]
    fn picture_only_chapters_match_by_the_picture_their_source_carries_whatever_the_caption() {
        const SOURCE: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 4'><rect width='4' height='4'/></svg>";
        const REPLACED: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8'/></svg>";
        let plate = |id: u32, caption: Option<&str>| {
            leaf(
                id,
                "",
                vec![Block::Image {
                    asset_id: AssetId("plate.svg".into()),
                    alt: String::new(),
                    caption: caption.map(str::to_string),
                }],
            )
        };
        let book = |old_bytes: &[u8], replaced: bool| {
            let mut assets = AssetStore::default();
            assets.insert("plate.svg", "image/svg+xml", old_bytes.to_vec());
            let mut work = Work {
                tree: vec![
                    leaf(1, "Opening", vec![para("Before the plate.")]),
                    plate(2, None),
                    leaf(3, "Closing", vec![para("After the plate.")]),
                ],
                assets,
                next_node_id: Some(4),
                ..Default::default()
            };
            if replaced {
                let id = AssetId("plate.svg".into());
                work.replaced_asset_ids.insert(id.clone());
                work.replaced_asset_source_hashes
                    .insert(id, crate::sha256::sha256_hex(SOURCE));
            }
            let mut proj = Project::from_work(work);
            proj.image_overrides.insert(
                AssetId("plate.svg".into()),
                ImageSpec {
                    caption_override: Some("Captioned in Quire".into()),
                    ..Default::default()
                },
            );
            proj
        };
        let incoming = || {
            let mut assets = AssetStore::default();
            assets.insert("plate.svg", "image/svg+xml", SOURCE.to_vec());
            Work {
                tree: vec![
                    leaf(10, "Opening", vec![para("Before the plate.")]),
                    plate(11, Some("Captioned in Quire")),
                    leaf(12, "Closing", vec![para("After the plate.")]),
                ],
                assets,
                ..Default::default()
            }
        };
        for (old_bytes, replaced) in [(SOURCE, false), (REPLACED, true)] {
            let (staged, report) = plan(
                &book(old_bytes, replaced),
                incoming(),
                ReplaceManuscriptStageOptions::default(),
            );
            let case = format!("replaced in Quire: {replaced}");
            assert_eq!(report.matched_chapters, 3, "{case}: {report:?}");
            assert!(report.removed_chapters.is_empty(), "{case}");
            assert!(report.added_chapters.is_empty(), "{case}");
            assert!(report.review_rows.is_empty(), "{case}");
            assert_eq!(staged.incoming_work.tree[1].id, NodeId(2), "{case}");
        }
    }

    fn encode(img: &image::RgbaImage, format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img.clone())
            .write_to(&mut out, format)
            .expect("encode");
        out.into_inner()
    }

    fn picture(id: &str) -> Block {
        Block::Image {
            asset_id: AssetId(id.into()),
            alt: String::new(),
            caption: None,
        }
    }

    #[test]
    fn a_picture_named_like_another_in_the_file_keeps_its_own_pixels_and_framing() {
        // The Word export numbers pictures by order of appearance, so leaving out the chapter
        // that showed `img-0001` gives the printed chapter's picture that name.
        let plate = image::RgbaImage::from_pixel(6, 4, image::Rgba([200, 30, 30, 255]));
        let sketch = image::RgbaImage::from_pixel(6, 4, image::Rgba([30, 30, 200, 255]));
        let mut old_assets = AssetStore::default();
        old_assets.insert(
            "images/img-0001.webp",
            "image/webp",
            encode(&plate, image::ImageFormat::WebP),
        );
        old_assets.insert(
            "images/img-0002.webp",
            "image/webp",
            encode(&sketch, image::ImageFormat::WebP),
        );
        let old_work = Work {
            tree: vec![
                leaf(
                    1,
                    "Plates",
                    vec![para("A plate, left out."), picture("images/img-0001.webp")],
                ),
                leaf(
                    2,
                    "Sketches",
                    vec![para("A sketch, printed."), picture("images/img-0002.webp")],
                ),
            ],
            assets: old_assets.clone(),
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.volumes[0].node_ids = vec![NodeId(2)];
        let plate_spec = ImageSpec {
            grayscale: true,
            ..Default::default()
        };
        let sketch_spec = ImageSpec {
            width_percent: 40.0,
            ..Default::default()
        };
        proj.image_overrides
            .insert(AssetId("images/img-0001.webp".into()), plate_spec.clone());
        proj.image_overrides
            .insert(AssetId("images/img-0002.webp".into()), sketch_spec.clone());
        let mut inc_assets = AssetStore::default();
        inc_assets.insert(
            "word/media/img-0001.png",
            "image/png",
            encode(&sketch, image::ImageFormat::Png),
        );
        let incoming = Work {
            tree: vec![leaf(
                10,
                "Sketches",
                vec![
                    para("A sketch, printed."),
                    picture("word/media/img-0001.png"),
                ],
            )],
            assets: inc_assets,
            source_format: Some(SourceFormat::Docx),
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        assert!(
            staged.overwrite_assets.is_empty(),
            "{:?}",
            staged.overwrite_assets
        );
        assert!(staged.new_assets.is_empty(), "{:?}", staged.new_assets);
        assert_eq!(report.images_dropped_overrides, 0, "{report:?}");
        let spec = |id: &str| staged.planned_image_overrides.get(&AssetId(id.into()));
        assert_eq!(spec("images/img-0001.webp"), Some(&plate_spec));
        assert_eq!(spec("images/img-0002.webp"), Some(&sketch_spec));
        let shown: Vec<(u32, &str)> = staged
            .incoming_work
            .tree
            .iter()
            .flat_map(|n| {
                n.blocks.iter().filter_map(move |b| match b {
                    Block::Image { asset_id, .. } => Some((n.id.0, asset_id.0.as_str())),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(
            shown,
            [(1, "images/img-0001.webp"), (2, "images/img-0002.webp")]
        );
    }

    #[test]
    fn a_picture_only_chapter_is_known_by_its_pixels_after_the_word_export() {
        let plate = image::RgbaImage::from_pixel(6, 4, image::Rgba([200, 30, 30, 255]));
        let mut old_assets = AssetStore::default();
        old_assets.insert(
            "images/plate.webp",
            "image/webp",
            encode(&plate, image::ImageFormat::WebP),
        );
        let chapters = |plate_id: &str, first: u32| {
            vec![
                leaf(
                    first,
                    "Opening",
                    vec![para("The first chapter of the book.")],
                ),
                leaf(first + 1, "", vec![picture(plate_id)]),
                leaf(
                    first + 2,
                    "Closing",
                    vec![para("The last chapter of the book.")],
                ),
            ]
        };
        let proj = Project::from_work(Work {
            tree: chapters("images/plate.webp", 1),
            assets: old_assets,
            next_node_id: Some(4),
            ..Default::default()
        });
        let mut inc_assets = AssetStore::default();
        inc_assets.insert(
            "word/media/img-0001.png",
            "image/png",
            encode(&plate, image::ImageFormat::Png),
        );
        let incoming = Work {
            tree: chapters("word/media/img-0001.png", 10),
            assets: inc_assets,
            source_format: Some(SourceFormat::Docx),
            ..Default::default()
        };
        let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
        assert_eq!(report.matched_chapters, 3, "{report:?}");
        assert!(report.review_rows.is_empty(), "{report:?}");
        assert!(report.removed_chapters.is_empty(), "{report:?}");
        assert!(report.added_chapters.is_empty(), "{report:?}");
        assert_eq!(staged.incoming_work.tree[1].id, NodeId(2));
    }

    /// Every arrangement of three pictures, each stored as WebP or PNG in a chapter that prints
    /// or is left out, replaced by the file the Word export writes: printed chapters only, each
    /// picture renamed `img-NNNN` by order of appearance and WebP written as PNG.
    #[test]
    fn every_picture_keeps_its_own_bytes_and_framing_whatever_the_word_export_names_it() {
        let colours = [[200, 30, 30, 255], [30, 200, 30, 255], [30, 30, 200, 255]];
        for left_out in 0u8..7 {
            for webp in 0u8..8 {
                let case = format!("left out {left_out:03b}, webp {webp:03b}");
                let format = |i: usize| {
                    if webp & (1 << i) != 0 {
                        (image::ImageFormat::WebP, "webp", "image/webp")
                    } else {
                        (image::ImageFormat::Png, "png", "image/png")
                    }
                };
                let pixels = |i: usize| image::RgbaImage::from_pixel(6, 4, image::Rgba(colours[i]));
                let old_id = |i: usize| format!("images/img-{:04}.{}", i + 1, format(i).1);
                let mut old_assets = AssetStore::default();
                let mut tree = Vec::new();
                for i in 0..3 {
                    let (fmt, _, mime) = format(i);
                    old_assets.insert(old_id(i), mime, encode(&pixels(i), fmt));
                    tree.push(leaf(
                        i as u32 + 1,
                        &format!("Chapter {}", i + 1),
                        vec![
                            para(&format!("Plate {} follows.", i + 1)),
                            picture(&old_id(i)),
                        ],
                    ));
                }
                let mut proj = Project::from_work(Work {
                    tree,
                    assets: old_assets,
                    next_node_id: Some(4),
                    ..Default::default()
                });
                proj.volumes[0].node_ids = (0..3)
                    .filter(|i| left_out & (1 << i) == 0)
                    .map(|i| NodeId(i as u32 + 1))
                    .collect();
                for i in 0..3 {
                    let spec = ImageSpec {
                        width_percent: 30.0 + 10.0 * i as f64,
                        ..Default::default()
                    };
                    proj.image_overrides.insert(AssetId(old_id(i)), spec);
                }
                let mut inc_assets = AssetStore::default();
                let mut inc_tree = Vec::new();
                for i in (0..3).filter(|i| left_out & (1 << i) == 0) {
                    let name = format!("word/media/img-{:04}.png", inc_tree.len() + 1);
                    let bytes = match format(i).0 {
                        image::ImageFormat::WebP => encode(&pixels(i), image::ImageFormat::Png),
                        _ => proj.work().unwrap().assets.items[&AssetId(old_id(i))]
                            .bytes
                            .to_vec(),
                    };
                    inc_assets.insert(name.as_str(), "image/png", bytes);
                    inc_tree.push(leaf(
                        i as u32 + 10,
                        &format!("Chapter {}", i + 1),
                        vec![para(&format!("Plate {} follows.", i + 1)), picture(&name)],
                    ));
                }
                let incoming = Work {
                    tree: inc_tree,
                    assets: inc_assets,
                    source_format: Some(SourceFormat::Docx),
                    ..Default::default()
                };
                let (staged, report) =
                    plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
                assert!(staged.overwrite_assets.is_empty(), "{case}");
                assert!(staged.new_assets.is_empty(), "{case}");
                assert_eq!(report.images_dropped_overrides, 0, "{case}");
                assert_eq!(
                    staged.planned_image_overrides, proj.image_overrides,
                    "{case}"
                );
                let shown: Vec<(u32, String)> = staged
                    .incoming_work
                    .tree
                    .iter()
                    .flat_map(|n| {
                        n.blocks.iter().filter_map(move |b| match b {
                            Block::Image { asset_id, .. } => Some((n.id.0, asset_id.0.clone())),
                            _ => None,
                        })
                    })
                    .collect();
                let expected: Vec<(u32, String)> =
                    (0..3).map(|i| (i as u32 + 1, old_id(i))).collect();
                assert_eq!(shown, expected, "{case}");
            }
        }
    }

    #[test]
    fn a_picture_in_another_format_keeps_its_framing_only_when_every_pixel_is_the_same() {
        let sketch = image::RgbaImage::from_pixel(6, 4, image::Rgba([120, 60, 30, 200]));
        let mut touched = sketch.clone();
        touched.put_pixel(5, 3, image::Rgba([120, 60, 31, 200]));
        let mut old_assets = AssetStore::default();
        let webp = encode(&sketch, image::ImageFormat::WebP);
        old_assets.insert("sketch.webp", "image/webp", webp.clone());
        let old_work = Work {
            tree: vec![leaf(
                1,
                "Sketches",
                vec![para("A sketch follows."), picture("sketch.webp")],
            )],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.image_overrides.insert(
            AssetId("sketch.webp".into()),
            ImageSpec {
                grayscale: true,
                ..Default::default()
            },
        );
        for (img, same) in [(&sketch, true), (&touched, false)] {
            let mut inc_assets = AssetStore::default();
            inc_assets.insert(
                "img-0001.png",
                "image/png",
                encode(img, image::ImageFormat::Png),
            );
            let incoming = Work {
                tree: vec![leaf(
                    10,
                    "Sketches",
                    vec![para("A sketch follows."), picture("img-0001.png")],
                )],
                assets: inc_assets,
                ..Default::default()
            };
            let (staged, report) = plan(&proj, incoming, ReplaceManuscriptStageOptions::default());
            assert_eq!(
                staged
                    .planned_image_overrides
                    .contains_key(&AssetId("sketch.webp".into())),
                same,
                "same pixels: {same}"
            );
            assert_eq!(report.images_dropped_overrides, usize::from(!same));
            assert_eq!(staged.new_assets.is_empty(), same);
            assert!(staged.overwrite_assets.is_empty());
        }
    }

    #[test]
    fn lost_user_chapter_and_part_renames_are_reported_on_reimport() {
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Renamed Book".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "User Renamed Part".into(),
                blocks: Vec::new(),
                children: vec![leaf(
                    2,
                    "User Renamed Chapter",
                    vec![para("Stable body prose.")],
                )],
            }],
            next_node_id: Some(3),
            ..Default::default()
        };
        let proj = Project::from_work(old_work);
        let inc_same = Work {
            metadata: WorkMetadata {
                title: "Renamed Book".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "Original Part".into(),
                blocks: Vec::new(),
                children: vec![leaf(
                    11,
                    "Original Chapter",
                    vec![para("Stable body prose.")],
                )],
            }],
            ..Default::default()
        };
        let (_, report) = plan(&proj, inc_same, ReplaceManuscriptStageOptions::default());
        assert!(
            report
                .lost_user_renames_or_exclusions
                .contains(&"User Renamed Part".to_string()),
            "expected lost Part rename in {:?}",
            report.lost_user_renames_or_exclusions
        );
        assert!(
            report
                .lost_user_renames_or_exclusions
                .contains(&"User Renamed Chapter".to_string()),
            "expected lost Chapter rename in {:?}",
            report.lost_user_renames_or_exclusions
        );
    }

    #[test]
    fn leftover_duplicate_caption_figure_with_override_surfaces_as_review_row() {
        let img_bytes =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='4'/></svg>"
                .to_vec();
        let mut old_assets = AssetStore::default();
        old_assets.insert("fig.svg", "image/svg+xml", img_bytes.clone());
        let old_work = Work {
            tree: vec![leaf(
                1,
                "Maps",
                vec![
                    para("Anchor paragraph one."),
                    Block::Image {
                        asset_id: AssetId("fig.svg".into()),
                        alt: String::new(),
                        caption: Some("Map".into()),
                    },
                    para("Old prose around second map."),
                    Block::Image {
                        asset_id: AssetId("fig.svg".into()),
                        alt: String::new(),
                        caption: Some("Map".into()),
                    },
                ],
            )],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        let mut spec = ImageSpec::default();
        spec.occurrence_caption_overrides
            .insert("1:3".into(), "Edited second map caption".into());
        proj.image_overrides.insert(AssetId("fig.svg".into()), spec);

        // First "Map" matches by prev_anchor ("Anchor paragraph one."); second "Map" has edited
        // surrounding prose, leaving 1 old + 1 new duplicate-caption figure.
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("fig.svg", "image/svg+xml", img_bytes);
        let inc_work = Work {
            tree: vec![leaf(
                10,
                "Maps",
                vec![
                    para("Anchor paragraph one."),
                    Block::Image {
                        asset_id: AssetId("fig.svg".into()),
                        alt: String::new(),
                        caption: Some("Map".into()),
                    },
                    para("Rewritten prose before second map."),
                    Block::Image {
                        asset_id: AssetId("fig.svg".into()),
                        alt: String::new(),
                        caption: Some("Map".into()),
                    },
                ],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let (_, report) = plan(
            &proj,
            inc_work.clone(),
            ReplaceManuscriptStageOptions::default(),
        );
        let fig_rows: Vec<_> = report
            .review_rows
            .iter()
            .filter(|r| r.kind == ReplaceMatchReviewKind::FigureCaptionOverride)
            .collect();
        assert_eq!(fig_rows.len(), 1, "{:?}", report.review_rows);
        assert_eq!(
            fig_rows[0].evidence,
            ReplaceMatchEvidence::AmbiguousCandidate
        );
        assert_eq!(fig_rows[0].decision, ReplaceMatchDecision::Drop);

        let mut keep_opts = ReplaceManuscriptStageOptions::default();
        keep_opts
            .match_overrides
            .insert(fig_rows[0].row_id.clone(), ReplaceMatchDecision::Keep);
        let (kept_plan, _) = plan(&proj, inc_work, keep_opts);
        assert_eq!(
            kept_plan.planned_image_overrides[&AssetId("fig.svg".into())]
                .occurrence_caption_overrides
                .get("1:3")
                .map(String::as_str),
            Some("Edited second map caption")
        );
    }

    #[test]
    fn regrouped_part_divider_art_follows_majority_of_matched_chapters() {
        let old_work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: String::new(),
                blocks: Vec::new(),
                children: vec![
                    leaf(2, "Ch 1", vec![para("Unique chapter one prose.")]),
                    leaf(3, "Ch 2", vec![para("Unique chapter two prose.")]),
                    leaf(4, "Ch 3", vec![para("Unique chapter three prose.")]),
                    leaf(5, "Ch 4", vec![para("Unique chapter four prose.")]),
                ],
            }],
            next_node_id: Some(6),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.custom_assets.insert(
            "dividers/p.svg",
            "image/svg+xml",
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='10' height='10'/></svg>".to_vec(),
        );
        proj.volumes[0]
            .layout
            .divider_page_assets
            .insert(NodeId(1), AssetId("dividers/p.svg".into()));

        // Ch 1 moves to the first untitled Part; Ch 2, 3, 4 (3 of 4!) move to the second untitled Part.
        let inc_work = Work {
            tree: vec![
                LiteraryNode {
                    id: NodeId(10),
                    kind: NodeKind::Part,
                    title: String::new(),
                    blocks: Vec::new(),
                    children: vec![leaf(11, "Ch 1", vec![para("Unique chapter one prose.")])],
                },
                LiteraryNode {
                    id: NodeId(20),
                    kind: NodeKind::Part,
                    title: String::new(),
                    blocks: Vec::new(),
                    children: vec![
                        leaf(21, "Ch 2", vec![para("Unique chapter two prose.")]),
                        leaf(22, "Ch 3", vec![para("Unique chapter three prose.")]),
                        leaf(23, "Ch 4", vec![para("Unique chapter four prose.")]),
                    ],
                },
            ],
            ..Default::default()
        };
        let (staged, report) = plan(&proj, inc_work, ReplaceManuscriptStageOptions::default());
        assert_eq!(report.divider_overrides_migrated, 1);
        assert_eq!(
            staged.incoming_work.tree[1].id,
            NodeId(1),
            "majority part (3 chapters) must inherit original Part NodeId(1) and its divider art"
        );
        assert_ne!(staged.incoming_work.tree[0].id, NodeId(1));
    }

    #[test]
    fn docx_auto_numbered_media_with_differing_bytes_surfaces_review_row_instead_of_silent_pair() {
        const IMG_A: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='1'/></svg>";
        const IMG_B: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='8' height='8'/></svg>";

        let mut old_assets = AssetStore::default();
        old_assets.insert("word/media/image1.svg", "image/svg+xml", IMG_A.to_vec());
        let old_work = Work {
            tree: vec![leaf(
                1,
                "Chapter 1",
                vec![Block::Image {
                    asset_id: AssetId("word/media/image1.svg".into()),
                    alt: String::new(),
                    caption: None,
                }],
            )],
            assets: old_assets,
            source_format: Some(SourceFormat::Docx),
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut proj = Project::from_work(old_work);
        proj.image_overrides.insert(
            AssetId("word/media/image1.svg".into()),
            ImageSpec {
                grayscale: true,
                ..Default::default()
            },
        );

        let mut inc_assets = AssetStore::default();
        inc_assets.insert("word/media/image1.svg", "image/svg+xml", IMG_B.to_vec());
        let inc_work = Work {
            tree: vec![leaf(
                10,
                "Chapter 1",
                vec![Block::Image {
                    asset_id: AssetId("word/media/image1.svg".into()),
                    alt: String::new(),
                    caption: None,
                }],
            )],
            assets: inc_assets,
            source_format: Some(SourceFormat::Docx),
            ..Default::default()
        };
        let (drop_plan, drop_rep) = plan(
            &proj,
            inc_work.clone(),
            ReplaceManuscriptStageOptions::default(),
        );
        assert_eq!(drop_rep.review_rows.len(), 1, "{:?}", drop_rep.review_rows);
        assert!(drop_rep.review_rows[0].row_id.starts_with("asset:"));
        assert_eq!(drop_rep.review_rows[0].decision, ReplaceMatchDecision::Drop);
        assert!(drop_plan.planned_image_overrides.is_empty());

        let mut keep_opts = ReplaceManuscriptStageOptions::default();
        keep_opts.match_overrides.insert(
            drop_rep.review_rows[0].row_id.clone(),
            ReplaceMatchDecision::Keep,
        );
        let (keep_plan, keep_rep) = plan(&proj, inc_work, keep_opts);
        assert_eq!(keep_rep.images_preserved_overrides, 1);
        assert!(
            keep_plan.planned_image_overrides[&AssetId("word/media/image1.svg".into())].grayscale
        );
    }

    /// A picture's pixel digest is the hash of its size and RGBA pixels, whatever the file
    /// format and channel layout: WebP and PNG of one picture, RGB or RGBA, digest alike. The
    /// digest hashes the pixels where they lie; a copy for the hash would hold a third picture in
    /// memory (measured on 12 MP: peak 8.09 bytes a pixel with the copy, 7.07 without).
    #[test]
    fn a_pixel_digest_is_the_hash_of_size_and_rgba_pixels_in_any_format() {
        let (w, h) = (97_u32, 61_u32);
        let rgb = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([
                (x * 7 % 251) as u8,
                (y * 5 % 241) as u8,
                ((x ^ y) % 7) as u8,
            ])
        });
        let rgba = image::DynamicImage::ImageRgb8(rgb.clone()).into_rgba8();
        let mut whole = Vec::new();
        whole.extend_from_slice(&w.to_le_bytes());
        whole.extend_from_slice(&h.to_le_bytes());
        whole.extend_from_slice(rgba.as_raw());
        let want = Some(crate::sha256::sha256_bytes(&whole));
        for (img, format, mime) in [
            (
                image::DynamicImage::ImageRgb8(rgb.clone()),
                image::ImageFormat::WebP,
                "image/webp",
            ),
            (
                image::DynamicImage::ImageRgba8(rgba.clone()),
                image::ImageFormat::WebP,
                "image/webp",
            ),
            (
                image::DynamicImage::ImageRgb8(rgb.clone()),
                image::ImageFormat::Png,
                "image/png",
            ),
            (
                image::DynamicImage::ImageRgba8(rgba.clone()),
                image::ImageFormat::Png,
                "image/png",
            ),
        ] {
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, format).expect("encode");
            let asset = crate::model::Asset::new(mime, out.into_inner());
            assert_eq!(
                assets::pixels_digest(&asset),
                want,
                "{mime} {:?}",
                img.color()
            );
        }
    }

    /// Restoring left-out chapters puts them back in one pass. It must place every leaf
    /// where inserting them one at a time did, for any sibling order, with siblings the old
    /// book never had, and with leaves handed over in any order.
    #[test]
    fn putting_left_out_chapters_back_in_one_pass_matches_one_at_a_time() {
        fn one_at_a_time(siblings: &mut Vec<Option<usize>>, leaves: &[usize]) {
            for &r in leaves {
                let at = siblings
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.filter(|&sr| sr < r).map(|sr| (sr, i)))
                    .max()
                    .map_or(0, |(_, i)| i + 1);
                siblings.insert(at, Some(r));
            }
        }
        let mut seed = 0x9e37_79b9_u32;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % n
        };
        const RANKS: u32 = 7;
        let mut cases = 0;
        // Each rank is a sibling, a leaf to put back, or absent: every split, four shuffles.
        for split in 0..3_usize.pow(RANKS) {
            let (mut first, mut leaves) = (Vec::new(), Vec::new());
            for r in 0..RANKS as usize {
                match split / 3_usize.pow(r as u32) % 3 {
                    0 => first.push(Some(r)),
                    1 => leaves.push(r),
                    _ => {}
                }
            }
            for _ in 0..4 {
                let mut siblings = first.clone();
                for _ in 0..next(3) {
                    siblings.insert(next(siblings.len() + 1), None);
                }
                for i in (1..siblings.len()).rev() {
                    siblings.swap(i, next(i + 1));
                }
                let mut handed = leaves.clone();
                for i in (1..handed.len()).rev() {
                    handed.swap(i, next(i + 1));
                }
                let mut want = siblings.clone();
                one_at_a_time(&mut want, &handed);
                let mut got = siblings.clone();
                nodes::insert_ranked(
                    &mut got,
                    handed.iter().map(|&r| (r, Some(r))).collect(),
                    |s| *s,
                );
                assert_eq!(got, want, "siblings {siblings:?}, leaves {handed:?}");
                cases += 1;
            }
        }
        assert!(cases > 8000);
    }
}
