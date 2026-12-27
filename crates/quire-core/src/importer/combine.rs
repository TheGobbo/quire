use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use zip::ZipArchive;

use serde::{Deserialize, Serialize};

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::batch_zip::sanitize_display_filename;
use crate::error::{ErrorReason, SessionError};
use crate::importer::budget::{ImportContentBudget, ImportWarningLog, MAX_IMPORT_NODES};
use crate::importer::zip_io::{
    ZipBudget, ZipSniffError, has_zip_magic, sanitized_filename_stem, sniff_zip_container,
};
use crate::importer::{
    ImportContext, ImporterRegistry, PreambleDecision, SniffedSource, StructureDecision,
    StructurePolicy, TocResolution,
};
use crate::model::bounds::{MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES, MAX_PAGE_TITLE_CHARS};
use crate::model::{
    AddedPagePosition, AssetId, AssetStore, Block, LiteraryNode, NodeId, NodeKind, PageDirection,
    PhysicalBook, Project, SourceFormat, SourceWritingMode, Work, WorkMetadata,
    is_auto_excluded_boilerplate, is_rtl_language, primary_lang_subtag, validate_text_field,
};
use crate::policy::{MAX_TITLE_CHARS, truncate_title};
use crate::warning_classify::{ImportSplitRule, StructuredWarning, WarningDetail};

pub fn combine_too_many_files() -> SessionError {
    SessionError::Rejected {
        reason: ErrorReason::CombineTooManyFiles,
        message: format!("cannot combine more than {MAX_COMBINE_FILES} manuscript files at once"),
    }
}

pub fn combine_too_large() -> SessionError {
    SessionError::Rejected {
        reason: ErrorReason::CombineTooLarge,
        message: format!(
            "combined input exceeds maximum {} MiB limit",
            MAX_COMBINE_INPUT_BYTES / (1024 * 1024)
        ),
    }
}

fn combine_rejected() -> SessionError {
    SessionError::Rejected {
        reason: ErrorReason::CombinePdfOrQuire,
        message: "PDF and .quire files cannot be combined with literary manuscripts".into(),
    }
}

const MAX_BUNDLE_MANIFEST_BYTES: usize = 1024 * 1024;
/// Maximum byte length of a manifest `filename` inside a combine batch `.zip`.
const MAX_BUNDLE_FILENAME_BYTES: usize = 256;
/// Extra framing allowance on top of `MAX_COMBINE_INPUT_BYTES` for Stored ZIP headers when packing
/// up to `MAX_COMBINE_FILES` loose files into one batch archive over HTTP.
const MAX_BUNDLE_ZIP_OVERHEAD_BYTES: usize = 4 * 1024 * 1024;

/// Controls how multiple literary source files are arranged in the merged or appended literary tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CombineMode {
    /// Automatic: wrap files with >1 chapter (or multi-section works) as Parts, and keep
    /// single-chapter files (.md/.txt) as flat chapters.
    #[default]
    Auto,
    /// Wrap every input file inside a top-level `NodeKind::Part` container.
    WrapAsParts,
    /// Wrap every input file inside a top-level `NodeKind::Book` container.
    WrapAsBooks,
    /// Wrap every input file inside a top-level `NodeKind::Volume` container.
    WrapAsVolumes,
    /// Concatenate all files' chapters flat in order (preserving any existing internal containers).
    Flat,
}

/// Options for fresh multi-file series combine (`merge_works`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CombineOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub authors: Option<Vec<String>>,
    #[serde(default)]
    pub mode: CombineMode,
    #[serde(default)]
    pub structure_policy: StructurePolicy,
}

/// Options for non-renumbering append into an already-open literary project (`append_into`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AppendOptions {
    #[serde(default)]
    pub mode: CombineMode,
    #[serde(default)]
    pub structure_policy: StructurePolicy,
    /// Existing 1-based physical volume ID to receive appended chapters.
    /// Defaults to the last physical volume when omitted and `new_volume_title` is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub target_volume_id: Option<u32>,
    /// Optional title for a newly created physical volume receiving appended chapters.
    /// Mutually exclusive with `target_volume_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub new_volume_title: Option<String>,
}

/// Exact structural and asset delta produced by [`append_into`].
#[derive(Debug, Clone)]
pub struct AppendDelta {
    pub added_node_ids: Vec<NodeId>,
    pub added_leaf_ids: Vec<NodeId>,
    pub added_asset_ids: Vec<AssetId>,
    pub target_volume_id: u32,
    pub created_new_volume: bool,
    pub warnings: Vec<StructuredWarning>,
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

fn count_combined_tree_structure(
    nodes: &[LiteraryNode],
    part_count: &mut usize,
    chapter_count: &mut usize,
    untitled_parts: &mut usize,
    untitled_chapters: &mut usize,
) {
    for node in nodes {
        match node.kind {
            NodeKind::Part | NodeKind::Book | NodeKind::Volume => {
                *part_count = part_count.saturating_add(1);
                if node.title.trim().is_empty() {
                    *untitled_parts = untitled_parts.saturating_add(1);
                }
            }
            NodeKind::Chapter => {
                *chapter_count = chapter_count.saturating_add(1);
                if node.title.trim().is_empty() {
                    *untitled_chapters = untitled_chapters.saturating_add(1);
                }
            }
            NodeKind::FrontMatter | NodeKind::BackMatter => {}
        }
        count_combined_tree_structure(
            &node.children,
            part_count,
            chapter_count,
            untitled_parts,
            untitled_chapters,
        );
    }
}

fn build_combined_structure_decision(
    policy: StructurePolicy,
    combined_tree: &[LiteraryNode],
    file_decisions: &[StructureDecision],
) -> StructureDecision {
    let mut part_count = 0usize;
    let mut chapter_count = 0usize;
    let mut untitled_parts = 0usize;
    let mut untitled_chapters = 0usize;
    count_combined_tree_structure(
        combined_tree,
        &mut part_count,
        &mut chapter_count,
        &mut untitled_parts,
        &mut untitled_chapters,
    );

    let mut heading_counts = [0usize; 6];
    let mut dropped_empty_subheadings = 0usize;
    let mut dropped_empty_sections = 0usize;
    let mut toc_acc: Option<TocResolution> = None;

    for dec in file_decisions {
        for (dst, src) in heading_counts.iter_mut().zip(dec.heading_counts) {
            *dst = dst.saturating_add(src);
        }
        dropped_empty_subheadings =
            dropped_empty_subheadings.saturating_add(dec.dropped_empty_subheadings);
        dropped_empty_sections = dropped_empty_sections.saturating_add(dec.dropped_empty_sections);
        if let Some(t) = dec.toc {
            let acc = toc_acc.get_or_insert_with(TocResolution::default);
            acc.in_text_entries = acc.in_text_entries.saturating_add(t.in_text_entries);
            acc.alias_entries = acc.alias_entries.saturating_add(t.alias_entries);
            acc.dangling_entries = acc.dangling_entries.saturating_add(t.dangling_entries);
            acc.nav_lists_skipped = acc.nav_lists_skipped.saturating_add(t.nav_lists_skipped);
            acc.non_linear_items = acc.non_linear_items.saturating_add(t.non_linear_items);
            acc.entries_over_limit = acc.entries_over_limit.saturating_add(t.entries_over_limit);
            acc.lone_chapter_unwrapped |= t.lone_chapter_unwrapped;
            acc.joined_spine_files = acc.joined_spine_files.saturating_add(t.joined_spine_files);
        }
    }

    let split_rule = file_decisions
        .iter()
        .find(|d| d.split_rule != ImportSplitRule::SingleChapter)
        .or_else(|| file_decisions.first())
        .map_or(ImportSplitRule::SingleChapter, |d| d.split_rule);
    let unanimous_part_level = file_decisions
        .first()
        .and_then(|first| {
            file_decisions
                .iter()
                .all(|d| d.part_level == first.part_level)
                .then_some(first.part_level)
        })
        .flatten();
    let unanimous_chapter_level = file_decisions
        .first()
        .and_then(|first| {
            file_decisions
                .iter()
                .all(|d| d.chapter_level == first.chapter_level)
                .then_some(first.chapter_level)
        })
        .flatten();
    let preamble = file_decisions
        .first()
        .map_or(PreambleDecision::None, |d| d.preamble);

    StructureDecision {
        policy,
        split_rule,
        part_level: unanimous_part_level,
        chapter_level: unanimous_chapter_level,
        heading_counts,
        part_count,
        chapter_count,
        untitled_chapters,
        untitled_parts,
        dropped_empty_subheadings,
        dropped_empty_sections,
        preamble,
        toc: toc_acc,
    }
}

fn count_tree_nodes(nodes: &[LiteraryNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1usize.saturating_add(count_tree_nodes(&n.children)))
        .sum()
}

fn count_reading_order_leaves(nodes: &[LiteraryNode]) -> usize {
    let mut count = 0usize;
    for n in nodes {
        if !n.blocks.is_empty() || n.children.is_empty() {
            count = count.saturating_add(1);
        }
        count = count.saturating_add(count_reading_order_leaves(&n.children));
    }
    count
}

fn collect_tree_ids_and_default_leaves(
    nodes: &[LiteraryNode],
    all_ids: &mut Vec<NodeId>,
    all_leaf_ids: &mut Vec<NodeId>,
    non_boilerplate_leaf_ids: &mut Vec<NodeId>,
) {
    for n in nodes {
        all_ids.push(n.id);
        if !n.blocks.is_empty() || n.children.is_empty() {
            all_leaf_ids.push(n.id);
            if !is_auto_excluded_boilerplate(n) {
                non_boilerplate_leaf_ids.push(n.id);
            }
        }
        collect_tree_ids_and_default_leaves(
            &n.children,
            all_ids,
            all_leaf_ids,
            non_boilerplate_leaf_ids,
        );
    }
}

fn assign_sequential_ids(
    nodes: &mut [LiteraryNode],
    next_id: &mut u32,
) -> Result<(), SessionError> {
    for node in nodes {
        if *next_id == 0 || *next_id > u32::MAX - 1024 {
            return Err(SessionError::InvalidInput(
                "document exceeds maximum node identifier capacity".into(),
            ));
        }
        node.id = NodeId(*next_id);
        *next_id = next_id.checked_add(1).ok_or_else(|| {
            SessionError::InvalidInput("document exceeds maximum node identifier capacity".into())
        })?;
        assign_sequential_ids(&mut node.children, next_id)?;
    }
    Ok(())
}

fn max_tree_node_id(nodes: &[LiteraryNode]) -> u32 {
    let mut max_id = 0u32;
    for n in nodes {
        max_id = max_id.max(n.id.0).max(max_tree_node_id(&n.children));
    }
    max_id
}

fn live_max_node_id(project: &Project) -> u32 {
    let tree_max = project.work().map_or(0, |w| max_tree_node_id(&w.tree));
    let vol_max = project
        .volumes
        .iter()
        .flat_map(|v| {
            v.node_ids
                .iter()
                .chain(v.layout.divider_page_assets.keys())
                .chain(v.layout.divider_page_framings.keys())
                .chain(v.layout.chapter_overrides.keys())
                .chain(v.layout.keep_with_next_blocks.keys())
                .copied()
                .chain(v.layout.page_number_start.node_id())
                .chain(
                    v.layout
                        .added_pages
                        .iter()
                        .filter_map(|p| match p.position {
                            AddedPagePosition::AfterDivider { node_id } => Some(node_id),
                            _ => None,
                        }),
                )
        })
        .map(|id| id.0)
        .max()
        .unwrap_or(0);
    tree_max.max(vol_max)
}

fn wrap_subtree(
    tree: Vec<LiteraryNode>,
    wrapper_title: String,
    mode: CombineMode,
    content_budget: Option<&mut ImportContentBudget>,
) -> Result<Vec<LiteraryNode>, SessionError> {
    if tree.is_empty() {
        return Ok(tree);
    }
    let wrap_kind = match mode {
        CombineMode::Flat => None,
        CombineMode::WrapAsParts => Some(NodeKind::Part),
        CombineMode::WrapAsBooks => Some(NodeKind::Book),
        CombineMode::WrapAsVolumes => Some(NodeKind::Volume),
        CombineMode::Auto => {
            let leaves = count_reading_order_leaves(&tree);
            let has_top_book_or_vol = tree
                .iter()
                .any(|n| matches!(n.kind, NodeKind::Book | NodeKind::Volume));
            let has_top_part = tree.iter().any(|n| n.kind == NodeKind::Part);
            let single_container = tree.len() == 1
                && !tree[0].children.is_empty()
                && matches!(
                    tree[0].kind,
                    NodeKind::Part | NodeKind::Book | NodeKind::Volume
                );
            if single_container || has_top_book_or_vol {
                // Already carries top-level Book/Volume containers or a single container:
                // keep directly without inverting hierarchy or wrapping inside an extra Part.
                None
            } else if has_top_part {
                // Multi-part input file (e.g. `[Part I, Part II]`): promote wrapper to `Book`
                // instead of nesting `Part` inside `Part`.
                Some(NodeKind::Book)
            } else if leaves > 1 || tree.len() > 1 || !tree[0].children.is_empty() {
                Some(NodeKind::Part)
            } else {
                None
            }
        }
    };
    let Some(kind) = wrap_kind else {
        return Ok(tree);
    };
    if let Some(budget) = content_budget {
        budget.add_nodes(1).map_err(SessionError::Import)?;
    }
    Ok(vec![LiteraryNode {
        id: NodeId(0),
        kind,
        title: wrapper_title,
        blocks: Vec::new(),
        children: tree,
    }])
}

fn work_is_rtl(work: &Work) -> bool {
    work.source_page_direction == Some(PageDirection::Rtl)
        || work.source_writing_mode == Some(SourceWritingMode::HorizontalRtl)
        || work.effective_language().is_some_and(is_rtl_language)
}

fn find_duplicate_asset_id(
    existing: &AssetStore,
    index: &HashMap<(usize, u64), Vec<AssetId>>,
    key: (usize, u64),
    bytes: &[u8],
) -> Option<AssetId> {
    let candidates = index.get(&key)?;
    for aid in candidates {
        if existing
            .get(aid)
            .is_some_and(|asset| asset.bytes.as_slice() == bytes)
        {
            return Some(aid.clone());
        }
    }
    None
}

fn allocate_unique_asset_id(
    orig: &AssetId,
    prefix: &str,
    stores: &[&AssetStore],
) -> Result<AssetId, SessionError> {
    let is_taken = |candidate: &AssetId| stores.iter().any(|s| s.get(candidate).is_some());
    if !is_taken(orig) {
        return Ok(orig.clone());
    }
    let namespaced = AssetId(format!("{prefix}/{}", orig.0));
    if !is_taken(&namespaced) {
        return Ok(namespaced);
    }
    for n in 2..=100_000u32 {
        let candidate = AssetId(format!("{prefix}-{n}/{}", orig.0));
        if !is_taken(&candidate) {
            return Ok(candidate);
        }
    }
    Err(SessionError::InvalidInput(
        "could not allocate a unique asset identifier while combining assets".into(),
    ))
}

/// Parses, merges, and drops multiple literary manuscript files one at a time under ONE shared
/// [`ImportContentBudget`] and ONE shared [`ZipBudget`], enforcing `MAX_COMBINE_FILES = 200`,
/// `MAX_COMBINE_INPUT_BYTES = 256 MiB`, and `MAX_ARCHIVE_TOTAL_BYTES = 256 MiB`.
pub fn merge_works(
    registry: &ImporterRegistry,
    files: impl IntoIterator<Item = (String, Vec<u8>)>,
    options: CombineOptions,
) -> Result<Work, SessionError> {
    merge_works_fallible(registry, files.into_iter().map(Ok), options)
}

/// Fallible streaming variant of [`merge_works`] so a Stored batch ZIP can extract, parse, merge,
/// and drop each member file one at a time without materializing all uncompressed files in RAM.
pub fn merge_works_fallible(
    registry: &ImporterRegistry,
    files: impl IntoIterator<Item = Result<(String, Vec<u8>), SessionError>>,
    options: CombineOptions,
) -> Result<Work, SessionError> {
    let mut content_budget = ImportContentBudget::new();
    let mut zip_budget = ZipBudget::new();
    let mut combined_warnings = ImportWarningLog::new();

    let mut combined_tree: Vec<LiteraryNode> = Vec::new();
    let mut combined_assets = AssetStore::default();
    let mut asset_dedupe: HashMap<(usize, u64), Vec<AssetId>> = HashMap::new();
    let mut total_asset_bytes = 0usize;

    let mut file_count = 0usize;
    let mut total_input_bytes = 0usize;
    let mut first_title: Option<String> = None;
    let mut authors: Vec<String> = Vec::new();
    let mut authors_seen: HashSet<String> = HashSet::new();
    let mut primary_lang: Option<String> = None;
    let mut warned_langs: HashSet<String> = HashSet::new();
    let mut rtl_words = 0usize;
    let mut ltr_words = 0usize;
    let mut has_rtl = false;
    let mut has_ltr = false;
    let mut any_explicit_ltr_dir = false;
    let mut any_explicit_ltr_mode = false;
    let mut file_decisions: Vec<StructureDecision> = Vec::new();

    for item in files {
        let (filename, bytes) = item?;
        file_count = file_count.checked_add(1).ok_or_else(|| {
            SessionError::InvalidInput(format!(
                "too many files to combine (maximum {MAX_COMBINE_FILES})"
            ))
        })?;
        if file_count > MAX_COMBINE_FILES {
            return Err(combine_too_many_files());
        }
        total_input_bytes = total_input_bytes
            .checked_add(bytes.len())
            .ok_or_else(combine_too_large)?;
        if total_input_bytes > MAX_COMBINE_INPUT_BYTES {
            return Err(combine_too_large());
        }

        let importer = match registry.sniff(Some(&filename), &bytes) {
            Ok(SniffedSource::Literary(imp)) => imp,
            Ok(SniffedSource::Pdf) => return Err(combine_rejected()),
            Err(rej) if rej.is_quire_archive() => return Err(combine_rejected()),
            Err(rej) => return Err(rej.into_session_error()),
        };

        let mut file_warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename: Some(filename.as_str()),
            structure_policy: options.structure_policy,
            content_budget: &mut content_budget,
            zip_budget: &mut zip_budget,
            warnings: &mut file_warnings,
        };
        let mut file_work = importer
            .import_with_context(&bytes, &mut ctx)
            .map_err(SessionError::Import)?;
        // Drop raw compressed/source input bytes before merging and before reading the next file.
        drop(bytes);
        if let Some(dec) = file_work.structure_decision.take() {
            file_decisions.push(*dec);
        }

        let display_name = {
            let clean = sanitize_display_filename(&filename);
            if clean.is_empty() {
                format!("file-{file_count:02}")
            } else {
                clean
            }
        };
        // Merge per-file warnings preserving summary notices via `push_structured_summary`.
        combined_warnings.merge_from(file_warnings, Some(&display_name));

        // Deduplicate & namespace incoming assets.
        let mut id_remap: HashMap<AssetId, AssetId> = HashMap::new();
        let part_prefix = format!("part-{file_count:02}");
        for (orig_id, asset) in std::mem::take(&mut file_work.assets.items) {
            let hash_key = (asset.bytes.len(), asset.fast_hash());
            if let Some(existing_id) =
                find_duplicate_asset_id(&combined_assets, &asset_dedupe, hash_key, &asset.bytes)
            {
                if existing_id != orig_id {
                    id_remap.insert(orig_id, existing_id);
                }
                continue;
            }
            let next_total = total_asset_bytes.checked_add(asset.bytes.len()).ok_or(
                SessionError::ProjectArchiveFull {
                    max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                },
            )?;
            if next_total > MAX_ARCHIVE_TOTAL_BYTES {
                return Err(SessionError::ProjectArchiveFull {
                    max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                });
            }
            let target_id = allocate_unique_asset_id(&orig_id, &part_prefix, &[&combined_assets])?;
            if target_id != orig_id {
                id_remap.insert(orig_id, target_id.clone());
            }
            total_asset_bytes = next_total;
            combined_assets.items.insert(target_id.clone(), asset);
            asset_dedupe.entry(hash_key).or_default().push(target_id);
        }
        rewrite_tree_asset_ids(&mut file_work.tree, &id_remap);
        if file_count == 1 {
            combined_assets.cover = file_work
                .assets
                .cover
                .take()
                .map(|id| id_remap.remove(&id).unwrap_or(id));
        }

        // Reconcile metadata & direction.
        let file_title_clean = file_work.metadata.title.trim();
        let derived_title = if !file_title_clean.is_empty() && file_title_clean != "Untitled" {
            file_title_clean.to_string()
        } else {
            sanitized_filename_stem(Some(&filename)).unwrap_or_else(|| format!("Part {file_count}"))
        };
        if first_title.is_none() {
            first_title = Some(derived_title.clone());
        }

        for author in &file_work.metadata.authors {
            let trimmed = author.trim();
            if trimmed.is_empty() {
                continue;
            }
            if authors_seen.insert(trimmed.to_lowercase()) {
                authors.push(trimmed.to_string());
            }
        }

        if let Some(lang) = file_work
            .effective_language()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match primary_lang.as_deref() {
                None => {
                    primary_lang = Some(lang.to_string());
                }
                Some(primary) => {
                    let p_sub = primary_lang_subtag(primary);
                    let o_sub = primary_lang_subtag(lang);
                    if !p_sub.is_empty()
                        && !o_sub.is_empty()
                        && p_sub != o_sub
                        && warned_langs.insert(o_sub)
                    {
                        combined_warnings.push_structured_summary(
                            StructuredWarning::from(WarningDetail::CombineLanguageMismatch {
                                primary_lang: primary.to_string(),
                                other_lang: lang.to_string(),
                            })
                            .with_source_file(Some(display_name.clone())),
                        );
                    }
                }
            }
        }

        let words = file_work.total_words().max(1);
        if work_is_rtl(&file_work) {
            has_rtl = true;
            rtl_words = rtl_words.saturating_add(words);
        } else {
            has_ltr = true;
            ltr_words = ltr_words.saturating_add(words);
            if file_work.source_page_direction == Some(PageDirection::Ltr) {
                any_explicit_ltr_dir = true;
            }
            if file_work.source_writing_mode == Some(SourceWritingMode::HorizontalLtr) {
                any_explicit_ltr_mode = true;
            }
        }

        let wrapped = wrap_subtree(
            std::mem::take(&mut file_work.tree),
            derived_title,
            options.mode,
            Some(&mut content_budget),
        )?;
        combined_tree.extend(wrapped);
        // `file_work` drops here before the next file is read.
    }

    if file_count == 0 {
        return Err(SessionError::InvalidInput(
            "at least one manuscript file is required".into(),
        ));
    }
    if combined_tree.is_empty() {
        return Err(SessionError::Rejected {
            reason: ErrorReason::NoContent,
            message: "combined manuscripts contain no readable chapters".into(),
        });
    }
    if count_tree_nodes(&combined_tree) > MAX_IMPORT_NODES {
        return Err(SessionError::Import(
            crate::importer::ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_NODES} sections/chapters); split the source into smaller files first"
            )),
        ));
    }

    let mut next_id = 1u32;
    assign_sequential_ids(&mut combined_tree, &mut next_id)?;

    let mut title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or(first_title)
        .unwrap_or_else(|| "Combined Series".to_string());
    if let Some((truncated, orig_len)) = truncate_title(&title) {
        title = truncated;
        combined_warnings.push_structured_summary(StructuredWarning::from(
            WarningDetail::EpubTitleTruncated {
                original_len: orig_len,
                max_len: MAX_TITLE_CHARS,
            },
        ));
    }

    let final_authors = match options.authors {
        Some(custom) if !custom.is_empty() => custom,
        _ => authors,
    };

    if has_rtl && has_ltr {
        combined_warnings.push_structured_summary(StructuredWarning::from(
            WarningDetail::CombineDirectionMismatch,
        ));
    }
    let (source_page_direction, source_writing_mode) =
        if has_rtl && (rtl_words > ltr_words || !has_ltr) {
            (
                Some(PageDirection::Rtl),
                Some(SourceWritingMode::HorizontalRtl),
            )
        } else {
            (
                any_explicit_ltr_dir.then_some(PageDirection::Ltr),
                any_explicit_ltr_mode.then_some(SourceWritingMode::HorizontalLtr),
            )
        };

    let combined_decision = build_combined_structure_decision(
        options.structure_policy,
        &combined_tree,
        &file_decisions,
    );

    let mut work = Work {
        metadata: WorkMetadata {
            title,
            authors: final_authors,
            language: primary_lang,
            identifier: None,
        },
        tree: combined_tree,
        assets: combined_assets,
        source_format: Some(SourceFormat::Combined),
        source_page_direction,
        source_writing_mode,
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: Some(next_id),
        replaced_asset_ids: std::collections::BTreeSet::new(),
        replaced_asset_source_hashes: std::collections::BTreeMap::new(),
        structure_decision: Some(Box::new(combined_decision)),
    };
    work.attach_import_warnings(combined_warnings);
    Ok(work)
}

/// The shallowest sibling gap between the target book and its successor. A cut
/// inside a part stays inside it, but a cut between parts remains at their level.
fn append_position(
    work: &Work,
    volumes: &[PhysicalBook],
    target: Option<u32>,
) -> Result<(Vec<usize>, usize), SessionError> {
    let end = (Vec::new(), work.tree.len());
    let Some(id) = target else {
        return Ok(end);
    };
    let mut books = volumes.iter();
    let current = books
        .find(|book| book.id == id)
        .ok_or(SessionError::VolumeNotFound(id))?;
    let Some(next) = books.next() else {
        return Ok(end);
    };
    let Some((&last, &first)) = current.node_ids.last().zip(next.node_ids.first()) else {
        return Err(SessionError::InvalidInput(
            "cannot append at an empty physical book boundary".into(),
        ));
    };

    fn find_path(nodes: &[LiteraryNode], id: NodeId, path: &mut Vec<usize>) -> bool {
        for (index, node) in nodes.iter().enumerate() {
            path.push(index);
            if node.id == id || find_path(&node.children, id, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let path_to = |id: NodeId| {
        let mut path = Vec::new();
        find_path(&work.tree, id, &mut path)
            .then_some(path)
            .ok_or(SessionError::NodeNotFound(id.0))
    };
    let mut left = path_to(last)?;
    let right = path_to(first)?;
    if left >= right {
        return Err(SessionError::InvalidInput(
            "physical books must follow reading order".into(),
        ));
    }
    let shared = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    // A container with its own introduction can end a book before its first child.
    let offset = left.get(shared).map_or(0, |index| index + 1);
    left.truncate(shared);
    Ok((left, offset))
}

fn siblings_at<'a>(work: &'a mut Work, parent: &[usize]) -> &'a mut Vec<LiteraryNode> {
    parent
        .iter()
        .fold(&mut work.tree, |nodes, &index| &mut nodes[index].children)
}

/// Appends an imported [`Work`] onto an open literary [`Project`] WITHOUT renumbering or mutating
/// any pre-existing `NodeId` or `NodeId`-keyed layout/volume binding.
pub fn append_into(
    project: &mut Project,
    incoming: Work,
    options: AppendOptions,
    source_file: Option<&str>,
) -> Result<AppendDelta, SessionError> {
    append_into_with_limit(
        project,
        incoming,
        options,
        source_file,
        crate::policy::runtime_max_archive_total_bytes(),
    )
}

/// Runtime-limit-aware implementation of [`append_into`] so native sessions respect
/// `QuireSession::archive_total_limit_bytes` (`2,112 MiB` on 64-bit native, `256 MiB` on WASM).
pub fn append_into_with_limit(
    project: &mut Project,
    mut incoming: Work,
    options: AppendOptions,
    source_file: Option<&str>,
    max_archive_total_bytes: usize,
) -> Result<AppendDelta, SessionError> {
    let existing_work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("append_manuscript"))?;
    if options.target_volume_id.is_some() && options.new_volume_title.is_some() {
        return Err(SessionError::InvalidInput(
            "cannot specify both target_volume_id and new_volume_title".into(),
        ));
    }
    let (parent, offset) =
        append_position(existing_work, &project.volumes, options.target_volume_id)?;
    let validated_new_vol_title = if let Some(ref raw) = options.new_volume_title {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(SessionError::InvalidInput(
                "new_volume_title must not be empty".into(),
            ));
        }
        validate_text_field(trimmed, "new_volume_title", MAX_PAGE_TITLE_CHARS)
            .map_err(SessionError::from)?;
        if trimmed.chars().any(char::is_control) {
            return Err(SessionError::InvalidInput(
                "new_volume_title must not contain control characters".into(),
            ));
        }
        Some(trimmed.to_string())
    } else {
        None
    };

    if incoming.tree.is_empty() {
        return Err(SessionError::InvalidInput(
            "appended manuscript contains no readable chapters".into(),
        ));
    }

    let live_max = live_max_node_id(project);
    let mut next_id = existing_work
        .next_node_id
        .unwrap_or(0)
        .max(live_max.saturating_add(1))
        .max(1);

    let wrapper_title = {
        let clean = incoming.metadata.title.trim();
        if !clean.is_empty() && clean != "Untitled" {
            clean.to_string()
        } else {
            sanitized_filename_stem(source_file).unwrap_or_else(|| "Appended Section".to_string())
        }
    };
    let mut incoming_tree = wrap_subtree(
        std::mem::take(&mut incoming.tree),
        wrapper_title,
        options.mode,
        None,
    )?;

    let incoming_node_count = count_tree_nodes(&incoming_tree);
    if existing_work
        .total_nodes()
        .saturating_add(incoming_node_count)
        > MAX_IMPORT_NODES
    {
        return Err(SessionError::Import(
            crate::importer::ImportError::ContentLimit(format!(
                "source exceeds import content limit (maximum {MAX_IMPORT_NODES} sections/chapters); split the source into smaller files first"
            )),
        ));
    }
    assign_sequential_ids(&mut incoming_tree, &mut next_id)?;

    let mut added_node_ids = Vec::with_capacity(incoming_node_count);
    let mut all_leaf_ids = Vec::new();
    let mut non_boilerplate_leaf_ids = Vec::new();
    collect_tree_ids_and_default_leaves(
        &incoming_tree,
        &mut added_node_ids,
        &mut all_leaf_ids,
        &mut non_boilerplate_leaf_ids,
    );
    if all_leaf_ids.is_empty() {
        return Err(SessionError::InvalidInput(
            "appended manuscript contains no readable chapters".into(),
        ));
    }
    // Mirror `Work::default_book_node_ids()`: exclude unambiguous source boilerplate (covers,
    // copyright shells, source HTML TOCs) unless filtering empties the appended leaves.
    let added_leaf_ids = if non_boilerplate_leaf_ids.is_empty() {
        all_leaf_ids
    } else {
        non_boilerplate_leaf_ids
    };

    // Pre-check volume target/ID creation before mutating `project`.
    let planned_new_vol_id = if validated_new_vol_title.is_some() {
        Some(
            project
                .volumes
                .iter()
                .map(|v| v.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| SessionError::InvalidInput("physical volume ID overflow".into()))?,
        )
    } else {
        if options.target_volume_id.is_none() && project.volumes.is_empty() {
            return Err(SessionError::InvalidInput(
                "project has no physical volumes".into(),
            ));
        }
        None
    };

    // Build exact-byte deduplication index over existing `work.assets`.
    let mut dedupe_index: HashMap<(usize, u64), Vec<AssetId>> =
        HashMap::with_capacity(existing_work.assets.len());
    for (aid, asset) in &existing_work.assets.items {
        let key = (asset.bytes.len(), asset.fast_hash());
        dedupe_index.entry(key).or_default().push(aid.clone());
    }

    // Choose a deterministic, unused `appended-{seq:02}` prefix for colliding asset IDs.
    let mut append_seq = 1u32;
    while existing_work
        .assets
        .items
        .keys()
        .any(|k| k.0.starts_with(&format!("appended-{append_seq:02}/")))
    {
        append_seq = append_seq.saturating_add(1);
    }
    let append_prefix = format!("appended-{append_seq:02}");

    let mut id_remap: HashMap<AssetId, AssetId> = HashMap::new();
    let mut staged_store = AssetStore::default();
    let mut added_asset_ids: Vec<AssetId> = Vec::new();
    let mut incoming_asset_bytes = 0usize;

    for (orig_id, asset) in std::mem::take(&mut incoming.assets.items) {
        let hash_key = (asset.bytes.len(), asset.fast_hash());
        if let Some(existing_id) =
            find_duplicate_asset_id(&existing_work.assets, &dedupe_index, hash_key, &asset.bytes)
        {
            if existing_id != orig_id {
                id_remap.insert(orig_id, existing_id);
            }
            continue;
        }
        if let Some(staged_id) =
            find_duplicate_asset_id(&staged_store, &dedupe_index, hash_key, &asset.bytes)
        {
            if staged_id != orig_id {
                id_remap.insert(orig_id, staged_id);
            }
            continue;
        }
        let target_id = allocate_unique_asset_id(
            &orig_id,
            &append_prefix,
            &[&existing_work.assets, &project.custom_assets, &staged_store],
        )?;
        if target_id != orig_id {
            id_remap.insert(orig_id, target_id.clone());
        }
        incoming_asset_bytes = incoming_asset_bytes.checked_add(asset.bytes.len()).ok_or(
            SessionError::ProjectArchiveFull {
                max_mib: max_archive_total_bytes / (1024 * 1024),
            },
        )?;
        // Move asset once into `staged_store` without cloning.
        staged_store.items.insert(target_id.clone(), asset);
        dedupe_index
            .entry(hash_key)
            .or_default()
            .push(target_id.clone());
        added_asset_ids.push(target_id);
    }

    // Verify book asset bytes stay within the active archive byte limit (session layer also
    // verifies full archive headroom including custom assets, fonts, and manifest reserve).
    if existing_work
        .assets
        .total_bytes()
        .saturating_add(incoming_asset_bytes)
        > max_archive_total_bytes
    {
        return Err(SessionError::ProjectArchiveFull {
            max_mib: max_archive_total_bytes / (1024 * 1024),
        });
    }

    rewrite_tree_asset_ids(&mut incoming_tree, &id_remap);

    let source_attr = source_file
        .map(sanitize_display_filename)
        .filter(|s| !s.is_empty());

    // Collect warnings from the appended work + reconciliation notices.
    let mut delta_warnings: Vec<StructuredWarning> = Vec::new();
    let existing_rtl = work_is_rtl(existing_work);
    let incoming_rtl = work_is_rtl(&incoming);
    if existing_rtl != incoming_rtl {
        delta_warnings.push(
            StructuredWarning::from(WarningDetail::CombineDirectionMismatch)
                .with_source_file(source_attr.clone()),
        );
    }
    if let (Some(primary), Some(other)) = (
        existing_work
            .effective_language()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        incoming
            .effective_language()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let p_sub = primary_lang_subtag(primary);
        let o_sub = primary_lang_subtag(other);
        if !p_sub.is_empty() && !o_sub.is_empty() && p_sub != o_sub {
            delta_warnings.push(
                StructuredWarning::from(WarningDetail::CombineLanguageMismatch {
                    primary_lang: primary.to_string(),
                    other_lang: other.to_string(),
                })
                .with_source_file(source_attr.clone()),
            );
        }
    }
    for warn in incoming.structured_import_warnings {
        let attributed = if warn.source_file.is_some() {
            warn
        } else {
            warn.with_source_file(source_attr.clone())
        };
        delta_warnings.push(attributed);
    }

    // Record rollback watermarks so `project.validate()` failure never leaves `project` half-mutated.
    let inserted = offset..offset + incoming_tree.len();
    let (
        prev_next_node_id,
        prev_authors_len,
        prev_warn_len,
        prev_struct_warn_len,
        prev_structure_decision,
    ) = {
        let work = project
            .work_mut()
            .ok_or(SessionError::UnsupportedForPdf("append_manuscript"))?;
        let state = (
            work.next_node_id,
            work.metadata.authors.len(),
            work.import_warnings.len(),
            work.structured_import_warnings.len(),
            work.structure_decision.take(),
        );
        for (aid, asset) in staged_store.items {
            work.assets.items.insert(aid, asset);
        }
        siblings_at(work, &parent).splice(offset..offset, incoming_tree);
        work.next_node_id = Some(next_id);

        // Append authors that aren't already listed on the work.
        let mut existing_authors: HashSet<String> = work
            .metadata
            .authors
            .iter()
            .map(|a| a.trim().to_lowercase())
            .collect();
        for author in incoming.metadata.authors {
            let trimmed = author.trim();
            if !trimmed.is_empty() && existing_authors.insert(trimmed.to_lowercase()) {
                work.metadata.authors.push(trimmed.to_string());
            }
        }

        // Merge incoming warnings onto work (bounded to keep project.json lean).
        const MAX_WORK_WARNINGS: usize = 512;
        let mut existing_warn_keys: HashSet<(Option<String>, String)> = work
            .structured_import_warnings
            .iter()
            .map(|w| (w.source_file.clone(), w.message.clone()))
            .collect();
        for w in &delta_warnings {
            if work.structured_import_warnings.len() >= MAX_WORK_WARNINGS {
                break;
            }
            if existing_warn_keys.insert((w.source_file.clone(), w.message.clone())) {
                work.import_warnings.push(w.message.clone());
                work.structured_import_warnings.push(w.clone());
            }
        }
        state
    };

    let mut prev_vol_nodes_len: Option<(u32, usize)> = None;
    let (target_volume_id, created_new_volume) = if let (Some(new_title), Some(next_vol_id)) =
        (validated_new_vol_title, planned_new_vol_id)
    {
        let template = project.volumes.last().cloned();
        let (mut layout, imposition, toc, paper_caliper_mm, author_line) = match template {
            Some(v) => (
                v.layout,
                v.imposition,
                v.toc,
                v.paper_caliper_mm,
                v.author_line,
            ),
            None => (
                Default::default(),
                Default::default(),
                Default::default(),
                crate::model::DEFAULT_PAPER_CALIPER_MM,
                None,
            ),
        };
        // Clear per-node maps and added pages that belonged to the previous volume's nodes, and the
        // language chosen for its text.
        layout.language = None;
        layout.chapter_overrides.clear();
        layout.divider_page_assets.clear();
        layout.divider_page_framings.clear();
        layout.keep_with_next_blocks.clear();
        layout.added_pages.clear();
        if matches!(
            layout.page_number_start,
            crate::model::PageNumberStart::Chapter { .. }
        ) {
            layout.page_number_start = crate::model::PageNumberStart::FirstChapter;
        }
        project.volumes.push(PhysicalBook {
            id: next_vol_id,
            title: new_title,
            subtitle: None,
            subtitle_pattern: crate::structure::subtitles::active_pattern(&project.volumes)
                .map(str::to_owned),
            author_line,
            node_ids: added_leaf_ids.clone(),
            toc,
            layout,
            imposition,
            paper_caliper_mm,
        });
        (next_vol_id, true)
    } else {
        let vol = if let Some(vid) = options.target_volume_id {
            project
                .volume_mut(vid)
                .ok_or(SessionError::VolumeNotFound(vid))?
        } else {
            project.volumes.last_mut().ok_or_else(|| {
                SessionError::InvalidInput("project has no physical volumes".into())
            })?
        };
        prev_vol_nodes_len = Some((vol.id, vol.node_ids.len()));
        vol.node_ids.extend(added_leaf_ids.iter().copied());
        (vol.id, false)
    };

    if let Err(err) = project
        .validate()
        .and_then(|()| project.refresh_book_subtitles())
    {
        // Roll back every mutation cleanly so `project` is never left half-mutated.
        if created_new_volume {
            project.volumes.pop();
        } else if let Some((vid, prev_len)) = prev_vol_nodes_len
            && let Some(vol) = project.volume_mut(vid)
        {
            vol.node_ids.truncate(prev_len);
        }
        if let Some(work) = project.work_mut() {
            for aid in &added_asset_ids {
                work.assets.items.remove(aid);
            }
            siblings_at(work, &parent).drain(inserted);
            work.next_node_id = prev_next_node_id;
            work.metadata.authors.truncate(prev_authors_len);
            work.import_warnings.truncate(prev_warn_len);
            work.structured_import_warnings
                .truncate(prev_struct_warn_len);
            work.structure_decision = prev_structure_decision;
        }
        return Err(err.into());
    }

    // Clear source-bound choices only on the receiving book, after the
    // fallible merge. This is an operation notice, not a source defect.
    if !added_leaf_ids.is_empty()
        && let Some(target) = project.volume_mut(target_volume_id)
        && let Some(warning) = crate::impose::reset_book_selection(target)
    {
        delta_warnings.push(warning);
    }
    Ok(AppendDelta {
        added_node_ids,
        added_leaf_ids,
        added_asset_ids,
        target_volume_id,
        created_new_volume,
        warnings: delta_warnings,
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CombineBundleManifest {
    files: Vec<CombineBundleManifestEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CombineBundleManifestEntry {
    entry: String,
    filename: String,
}

fn validate_bundle_entry_path(raw: &str) -> Result<(), SessionError> {
    if raw.is_empty()
        || raw.len() > 256
        || raw == "0000-manifest.json"
        || raw.contains('\0')
        || raw.starts_with('/')
        || raw.starts_with('\\')
    {
        return Err(SessionError::InvalidInput(
            "invalid combine batch ZIP manifest entry path".into(),
        ));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(SessionError::InvalidInput(
            "invalid combine batch ZIP manifest entry path".into(),
        ));
    }
    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." || seg == ".." || seg.chars().any(char::is_control) {
            return Err(SessionError::InvalidInput(
                "invalid combine batch ZIP manifest entry path".into(),
            ));
        }
    }
    Ok(())
}

/// Streaming reader over a Stored batch `.zip` containing `0000-manifest.json` + ordered member
/// files (used by Local Native HTTP when combining `> 8` loose files through a single upload slot).
pub struct CombineBundleStream {
    archive: ZipArchive<Cursor<Vec<u8>>>,
    entries: std::vec::IntoIter<CombineBundleManifestEntry>,
    remaining_bytes: usize,
}

impl Iterator for CombineBundleStream {
    type Item = Result<(String, Vec<u8>), SessionError>;

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.entries.next()?;
        let res = (|| {
            let file = self.archive.by_name(&item.entry).map_err(|e| {
                SessionError::InvalidInput(format!(
                    "combine batch ZIP missing entry '{}': {e}",
                    sanitize_display_filename(&item.entry)
                ))
            })?;
            let allowed = self.remaining_bytes;
            let mut out = Vec::new();
            let mut limited = file.take(allowed.saturating_add(1) as u64);
            limited.read_to_end(&mut out).map_err(|e| {
                SessionError::InvalidInput(format!(
                    "failed to read combine batch ZIP entry '{}': {e}",
                    sanitize_display_filename(&item.filename)
                ))
            })?;
            if out.len() > allowed {
                return Err(combine_too_large());
            }
            self.remaining_bytes = self.remaining_bytes.saturating_sub(out.len());
            Ok((item.filename, out))
        })();
        Some(res)
    }
}

/// Validates and opens a Stored combine batch `.zip` (`0000-manifest.json` + up to
/// `MAX_COMBINE_FILES` ordered entries) for one-file-at-a-time streaming into
/// [`merge_works_fallible`].
pub fn open_combine_bundle_zip(bundle_bytes: Vec<u8>) -> Result<CombineBundleStream, SessionError> {
    if bundle_bytes.is_empty() {
        return Err(SessionError::InvalidInput(
            "combine batch ZIP is empty (0 bytes)".into(),
        ));
    }
    let max_zip_bytes = MAX_COMBINE_INPUT_BYTES.saturating_add(MAX_BUNDLE_ZIP_OVERHEAD_BYTES);
    if bundle_bytes.len() > max_zip_bytes {
        return Err(SessionError::InvalidInput(format!(
            "combine batch ZIP exceeds maximum {} MiB limit",
            MAX_COMBINE_INPUT_BYTES / (1024 * 1024)
        )));
    }
    if !has_zip_magic(&bundle_bytes) {
        return Err(SessionError::InvalidInput(
            "combine batch archive is not a valid ZIP file".into(),
        ));
    }
    match sniff_zip_container(&bundle_bytes) {
        Ok(_) => {}
        Err(ZipSniffError::TooManyEntries(count)) => {
            return Err(SessionError::InvalidInput(format!(
                "combine batch ZIP declares too many entries ({count})"
            )));
        }
        Err(_) => {
            return Err(SessionError::InvalidInput(
                "combine batch archive is malformed or truncated".into(),
            ));
        }
    }

    let mut archive = crate::importer::zip_io::open_zip_archive(Cursor::new(bundle_bytes))
        .map_err(|e| SessionError::InvalidInput(format!("invalid combine batch ZIP: {e}")))?;
    if archive.len() > MAX_COMBINE_FILES + 2 {
        return Err(SessionError::InvalidInput(format!(
            "combine batch ZIP contains too many entries (maximum {MAX_COMBINE_FILES} files)"
        )));
    }

    let manifest_bytes = {
        let mf = archive.by_name("0000-manifest.json").map_err(|_| {
            SessionError::InvalidInput("combine batch ZIP is missing 0000-manifest.json".into())
        })?;
        let mut buf = Vec::new();
        mf.take(MAX_BUNDLE_MANIFEST_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|e| {
                SessionError::InvalidInput(format!("failed to read 0000-manifest.json: {e}"))
            })?;
        if buf.len() > MAX_BUNDLE_MANIFEST_BYTES {
            return Err(SessionError::InvalidInput(
                "combine batch ZIP manifest exceeds 1 MiB limit".into(),
            ));
        }
        buf
    };

    let manifest: CombineBundleManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| {
        SessionError::InvalidInput(format!(
            "invalid 0000-manifest.json in combine batch ZIP: {e}"
        ))
    })?;
    if manifest.files.is_empty() {
        return Err(SessionError::InvalidInput(
            "combine batch ZIP manifest lists no files".into(),
        ));
    }
    if manifest.files.len() > MAX_COMBINE_FILES {
        return Err(combine_too_many_files());
    }

    let mut seen_entries = HashSet::with_capacity(manifest.files.len());
    for item in &manifest.files {
        validate_bundle_entry_path(&item.entry)?;
        if item.filename.trim().is_empty() {
            return Err(SessionError::InvalidInput(
                "combine batch ZIP manifest contains an empty filename".into(),
            ));
        }
        if item.filename.len() > MAX_BUNDLE_FILENAME_BYTES {
            return Err(SessionError::InvalidInput(format!(
                "combine batch ZIP manifest filename exceeds {MAX_BUNDLE_FILENAME_BYTES} bytes"
            )));
        }
        if !seen_entries.insert(item.entry.as_str()) {
            return Err(SessionError::InvalidInput(
                "combine batch ZIP manifest contains duplicate entry paths".into(),
            ));
        }
    }

    Ok(CombineBundleStream {
        archive,
        entries: manifest.files.into_iter(),
        remaining_bytes: MAX_COMBINE_INPUT_BYTES,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, Block, ChapterOverride,
        Inline, NodeKind, PageArtworkFraming,
    };
    use std::collections::BTreeSet;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_png_bytes(tag: u8) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 1];
        out.push(tag);
        out
    }

    fn make_stored_batch_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for (name, data) in entries {
                zw.start_file(*name, opts).expect("start_file");
                zw.write_all(data).expect("write");
            }
            zw.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn merge_seven_part_mixed_series_modes_and_provenance() {
        let registry = ImporterRegistry::new().with_builtin_text_importers();
        let files: Vec<(String, Vec<u8>)> = vec![
            (
                "01-prologue.md".into(),
                b"---\nlang: en\n---\n\n# Prologue\n\nOpening snow falls quietly.\n".to_vec(),
            ),
            (
                "02-act-one.md".into(),
                b"---\ntitle: Act One\nauthor: Ada\nlang: en\n---\n\n# Dawn\n\nFirst morning.\n\n# Noon\n\nSecond hour.\n".to_vec(),
            ),
            (
                "03-interlude.txt".into(),
                b"A short untitled plain text interlude.\n".to_vec(),
            ),
            (
                "04-act-two.md".into(),
                b"# Crossing\n\nOver the river.\n\n# Harbor\n\nAnchors down.\n".to_vec(),
            ),
            (
                "05-french.md".into(),
                b"---\ntitle: Lettre\nlang: fr\n---\n\n# Lettre\n\nBonjour le monde.\n".to_vec(),
            ),
            (
                "06-rtl.md".into(),
                b"---\ntitle: East\nlang: ar\n---\n\n# East\n\nRight to left note.\n".to_vec(),
            ),
            (
                "07-epilogue.md".into(),
                b"# Epilogue\n\nThe road ends.\n".to_vec(),
            ),
        ];

        let work = merge_works(
            &registry,
            files.clone(),
            CombineOptions {
                mode: CombineMode::Auto,
                title: Some("Seven Part Chronicle".into()),
                authors: None,
                ..Default::default()
            },
        )
        .expect("merge 7 mixed files");

        assert_eq!(work.metadata.title, "Seven Part Chronicle");
        assert_eq!(work.source_format, Some(SourceFormat::Combined));
        assert_eq!(work.metadata.authors, vec!["Ada".to_string()]);
        assert_eq!(work.default_book_node_ids().len(), 9);
        // Language & direction mismatch warnings emitted cleanly without [filename] prefix.
        assert!(
            work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(crate::warning_classify::WarningDetail::CombineLanguageMismatch { .. })
            )),
            "expected CombineLanguageMismatch warning"
        );
        assert!(
            work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(crate::warning_classify::WarningDetail::CombineDirectionMismatch)
            )),
            "expected CombineDirectionMismatch warning"
        );
        assert!(
            work.structured_import_warnings
                .iter()
                .all(|w| !w.message.starts_with('[')),
            "source_file must use structured field, never [filename] prefix"
        );
        // File 3 (`03-interlude.txt`) emits `ImportNoHeadingsSingleChapter` tagged with source_file.
        assert!(work.structured_import_warnings.iter().any(|w| {
            w.source_file.as_deref() == Some("03-interlude.txt")
                && matches!(
                    w.detail,
                    Some(
                        crate::warning_classify::WarningDetail::ImportNoHeadingsSingleChapter { .. }
                    )
                )
        }));

        // Verify explicit wrapping modes.
        for (mode, expected_kind) in [
            (CombineMode::WrapAsParts, NodeKind::Part),
            (CombineMode::WrapAsBooks, NodeKind::Book),
            (CombineMode::WrapAsVolumes, NodeKind::Volume),
        ] {
            let w = merge_works(
                &registry,
                files[..2].to_vec(),
                CombineOptions {
                    mode,
                    title: None,
                    authors: None,
                    ..Default::default()
                },
            )
            .expect("explicit wrap mode");
            assert_eq!(w.tree.len(), 2);
            assert!(w.tree.iter().all(|n| n.kind == expected_kind));
        }

        // Flat mode emits leaf chapters directly without wrapper containers.
        let flat = merge_works(
            &registry,
            files[..2].to_vec(),
            CombineOptions {
                mode: CombineMode::Flat,
                title: None,
                authors: None,
                ..Default::default()
            },
        )
        .expect("flat combine");
        let kinds: Vec<NodeKind> = flat.tree.iter().map(|n| n.kind).collect();
        assert_eq!(
            kinds,
            [NodeKind::FrontMatter, NodeKind::Chapter, NodeKind::Chapter],
            "the Prologue is front matter"
        );
    }

    #[test]
    fn merge_works_dedupes_identical_assets_and_namespaces_collisions() {
        struct MockAssetImporter;
        impl crate::importer::Importer for MockAssetImporter {
            fn format_id(&self) -> &'static str {
                "mock"
            }
            fn extensions(&self) -> &'static [&'static str] {
                &["mock"]
            }
            fn can_import(&self, filename: &str, _bytes: &[u8]) -> bool {
                filename.ends_with(".mock")
            }
            fn import_with_context(
                &self,
                bytes: &[u8],
                _ctx: &mut crate::importer::ImportContext<'_>,
            ) -> Result<Work, crate::importer::ImportError> {
                let tag = bytes.first().copied().unwrap_or(1);
                let mut w = Work {
                    metadata: WorkMetadata {
                        title: format!("Part {tag}"),
                        ..Default::default()
                    },
                    tree: vec![LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: format!("Ch {tag}"),
                        blocks: vec![
                            Block::Image {
                                asset_id: AssetId("img1".into()),
                                alt: "a".into(),
                                caption: None,
                            },
                            Block::Image {
                                asset_id: AssetId(if tag == 1 {
                                    "shared".into()
                                } else {
                                    "duplicate_logo".into()
                                }),
                                alt: "s".into(),
                                caption: None,
                            },
                        ],
                        children: Vec::new(),
                    }],
                    ..Default::default()
                };
                w.assets.insert("img1", "image/png", make_png_bytes(tag));
                w.assets.insert(
                    if tag == 1 { "shared" } else { "duplicate_logo" },
                    "image/png",
                    make_png_bytes(9),
                );
                Ok(w)
            }
        }

        let mut registry = ImporterRegistry::new();
        registry.register(MockAssetImporter);
        let work = merge_works(
            &registry,
            vec![
                ("p1.mock".to_string(), vec![1]),
                ("p2.mock".to_string(), vec![2]),
            ],
            CombineOptions {
                mode: CombineMode::Flat,
                title: Some("Asset Combine".into()),
                authors: None,
                ..Default::default()
            },
        )
        .expect("merge works with assets");

        assert_eq!(work.assets.len(), 3);
        assert!(work.assets.get(&AssetId("img1".into())).is_some());
        assert!(work.assets.get(&AssetId("shared".into())).is_some());
        assert!(work.assets.get(&AssetId("part-02/img1".into())).is_some());
        match &work.tree[1].blocks[0] {
            Block::Image { asset_id, .. } => assert_eq!(asset_id.0, "part-02/img1"),
            other => panic!("unexpected block {other:?}"),
        }
        match &work.tree[1].blocks[1] {
            Block::Image { asset_id, .. } => assert_eq!(asset_id.0, "shared"),
            other => panic!("unexpected block {other:?}"),
        }
    }

    #[test]
    fn merge_works_rejects_pdf_and_file_count_over_limit() {
        let registry = ImporterRegistry::new().with_builtin_text_importers();
        let err = merge_works(
            &registry,
            vec![
                ("a.md".to_string(), b"# One\n\nHi".to_vec()),
                ("b.pdf".to_string(), b"%PDF-1.4\n".to_vec()),
            ],
            CombineOptions::default(),
        )
        .unwrap_err();
        assert!(
            err.to_string().to_ascii_lowercase().contains("pdf"),
            "unexpected error: {err}"
        );

        let too_many: Vec<(String, Vec<u8>)> = (0..=MAX_COMBINE_FILES)
            .map(|i| (format!("f{i:03}.txt"), b"hi".to_vec()))
            .collect();
        let count_err = merge_works(&registry, too_many, CombineOptions::default()).unwrap_err();
        assert!(count_err.to_string().contains("200"), "got {count_err}");
    }

    #[test]
    fn append_into_preserves_non_contiguous_node_ids_and_all_bindings() {
        // Build a multi-volume project with non-contiguous NodeIds (10, 20, 50) and all
        // NodeId-keyed layout bindings populated.
        let mut work = Work {
            metadata: WorkMetadata {
                title: "Existing Saga".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![
                    LiteraryNode {
                        id: NodeId(20),
                        kind: NodeKind::Chapter,
                        title: "Alpha".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("First.".into())])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(50),
                        kind: NodeKind::Chapter,
                        title: "Beta".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("Second.".into())])],
                        children: Vec::new(),
                    },
                ],
            }],
            next_node_id: Some(75),
            ..Default::default()
        };
        work.assets.insert("fig1", "image/png", make_png_bytes(5));
        work.assets
            .insert("custom/p1", "image/png", make_png_bytes(7));
        let mut project = Project::from_work(work);
        project.volumes[0].layout.chapter_overrides.insert(
            NodeId(50),
            ChapterOverride {
                leading_delta_pt: 0.5,
                ..Default::default()
            },
        );
        project.volumes[0]
            .layout
            .divider_page_assets
            .insert(NodeId(10), AssetId("custom/p1".into()));
        project.volumes[0]
            .layout
            .divider_page_framings
            .insert(NodeId(10), PageArtworkFraming::default());
        project.volumes[0]
            .layout
            .keep_with_next_blocks
            .insert(NodeId(20), BTreeSet::from([0]));
        project.volumes[0].layout.added_pages.push(AddedPage {
            id: "ap1".into(),
            kind: AddedPageKind::BlankLeaf,
            position: AddedPagePosition::AfterDivider {
                node_id: NodeId(10),
            },
            starts_on: AddedPageStart::Recto,
            name: "Blank".into(),
            heading: None,
            text: None,
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        });

        let mut incoming = Work {
            metadata: WorkMetadata {
                title: "Side Story".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Gamma".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("fig1".into()),
                    alt: "new".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        incoming
            .assets
            .insert("fig1", "image/png", make_png_bytes(6));

        let delta = append_into(
            &mut project,
            incoming,
            AppendOptions {
                mode: CombineMode::Auto,
                target_volume_id: None,
                new_volume_title: Some("Volume II: Side Story".into()),
                ..Default::default()
            },
            Some("side-story.md"),
        )
        .expect("append into new volume");

        project.validate().expect("project remains valid");
        assert_eq!(project.volumes.len(), 2);
        assert_eq!(delta.target_volume_id, 2);
        assert_eq!(project.volumes[1].title, "Volume II: Side Story");
        assert!(delta.added_node_ids.iter().all(|id| id.0 >= 75));
        assert_eq!(
            delta.added_asset_ids,
            vec![AssetId("appended-01/fig1".to_string())]
        );

        // Every pre-existing NodeId and layout binding is byte-identical.
        let v1 = &project.volumes[0];
        assert_eq!(v1.node_ids, vec![NodeId(20), NodeId(50)]);
        assert!(v1.layout.chapter_overrides.contains_key(&NodeId(50)));
        assert_eq!(
            v1.layout.divider_page_assets.get(&NodeId(10)),
            Some(&AssetId("custom/p1".into()))
        );
        assert!(v1.layout.divider_page_framings.contains_key(&NodeId(10)));
        assert_eq!(
            v1.layout.keep_with_next_blocks.get(&NodeId(20)),
            Some(&BTreeSet::from([0]))
        );
        assert_eq!(
            v1.layout.added_pages[0].position,
            AddedPagePosition::AfterDivider {
                node_id: NodeId(10)
            }
        );
    }

    #[test]
    fn open_combine_bundle_zip_streams_ordered_files_and_rejects_traversal() {
        let manifest = br#"{"files":[{"entry":"f000.bin","filename":"01-first.md"},{"entry":"f001.bin","filename":"02-second.md"}]}"#;
        let zip_bytes = make_stored_batch_zip(&[
            ("0000-manifest.json", manifest),
            ("f000.bin", b"# First\n\nAlpha.\n"),
            ("f001.bin", b"# Second\n\nBeta.\n"),
        ]);
        let stream = open_combine_bundle_zip(zip_bytes).expect("open valid bundle");
        let registry = ImporterRegistry::new().with_builtin_text_importers();
        let work = merge_works_fallible(
            &registry,
            stream,
            CombineOptions {
                mode: CombineMode::WrapAsParts,
                title: Some("Bundle Series".into()),
                authors: None,
                ..Default::default()
            },
        )
        .expect("merge bundle stream");
        assert_eq!(work.metadata.title, "Bundle Series");
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.default_book_node_ids().len(), 2);

        // Path traversal in manifest must be rejected cleanly.
        let bad_manifest = br#"{"files":[{"entry":"../etc/passwd","filename":"evil.txt"}]}"#;
        let bad_zip = make_stored_batch_zip(&[("0000-manifest.json", bad_manifest)]);
        assert!(open_combine_bundle_zip(bad_zip).is_err());

        // Overlong filename (> 256 bytes) in manifest must be rejected.
        let long_name = "a".repeat(300);
        let long_manifest =
            format!(r#"{{"files":[{{"entry":"f000.bin","filename":"{long_name}.md"}}]}}"#);
        let long_zip = make_stored_batch_zip(&[("0000-manifest.json", long_manifest.as_bytes())]);
        assert!(open_combine_bundle_zip(long_zip).is_err());
    }

    #[test]
    fn append_into_excludes_boilerplate_by_default_and_keeps_only_boilerplate() {
        let base_work = Work {
            metadata: WorkMetadata {
                title: "Base".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Existing".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
                children: Vec::new(),
            }],
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(base_work);

        // Appended work has an unmistakable Cover boilerplate shell + a real chapter.
        let incoming = Work {
            metadata: WorkMetadata {
                title: "Book Two".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::FrontMatter,
                    title: "Cover".into(),
                    blocks: vec![Block::Image {
                        asset_id: AssetId("cover.jpg".into()),
                        alt: "Cover".into(),
                        caption: None,
                    }],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Real Chapter".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Real prose.".into())])],
                    children: Vec::new(),
                },
            ],
            ..Default::default()
        };

        let delta = append_into(
            &mut project,
            incoming,
            AppendOptions::default(),
            Some("book2.epub"),
        )
        .expect("append work with boilerplate");

        assert_eq!(
            delta.added_leaf_ids.len(),
            1,
            "Cover shell must stay excluded by default on append"
        );
        let work = project.work().unwrap();
        let bound_node = work.find_node(delta.added_leaf_ids[0]).unwrap();
        assert_eq!(bound_node.title, "Real Chapter");
        assert!(!project.volumes[0].node_ids.contains(&NodeId(3))); // Part wrapper or Cover excluded
        assert!(
            project.volumes[0]
                .node_ids
                .contains(&delta.added_leaf_ids[0])
        );

        // When an appended work contains ONLY boilerplate, fallback keeps it so volume isn't empty.
        let only_bp = Work {
            metadata: WorkMetadata {
                title: "Cover Only".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Cover".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("cover2.jpg".into()),
                    alt: "Cover".into(),
                    caption: None,
                }],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let bp_delta = append_into(
            &mut project,
            only_bp,
            AppendOptions::default(),
            Some("cover-only.epub"),
        )
        .expect("append boilerplate-only work");
        assert_eq!(bp_delta.added_leaf_ids.len(), 1);
    }

    #[test]
    fn auto_mode_avoids_part_in_part_and_preserves_summary_warnings() {
        // Multi-Part input promotes to Book rather than wrapping Part inside Part,
        // while top-level Book/Volume inputs stay unwrapped.
        let two_parts = vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("One.".into())])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Part,
                title: "Part II".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(4),
                    kind: NodeKind::Chapter,
                    title: "Ch 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Two.".into())])],
                    children: Vec::new(),
                }],
            },
        ];
        let wrapped_parts =
            wrap_subtree(two_parts, "Novel One".into(), CombineMode::Auto, None).unwrap();
        assert_eq!(wrapped_parts.len(), 1);
        assert_eq!(
            wrapped_parts[0].kind,
            NodeKind::Book,
            "multi-Part file must promote to Book, never Part-inside-Part"
        );
        assert_eq!(wrapped_parts[0].children.len(), 2);

        let two_books = vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Book,
                title: "Book I".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("One.".into())])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Book,
                title: "Book II".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(4),
                    kind: NodeKind::Chapter,
                    title: "Ch 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Two.".into())])],
                    children: Vec::new(),
                }],
            },
        ];
        let wrapped_books =
            wrap_subtree(two_books, "Omnibus".into(), CombineMode::Auto, None).unwrap();
        assert_eq!(wrapped_books.len(), 2);
        assert!(wrapped_books.iter().all(|n| n.kind == NodeKind::Book));

        // Summary warnings from file 2 survive even after 300 per-item warnings in file 1.
        let mut combined = ImportWarningLog::new();
        let mut log1 = ImportWarningLog::new();
        for i in 0..300 {
            log1.push_structured_with(|| {
                StructuredWarning::from(WarningDetail::MarkdownLocalImageOmitted {
                    path: format!("img-{i}.png"),
                })
            });
        }
        combined.merge_from(log1, Some("file1.md"));

        let mut log2 = ImportWarningLog::new();
        log2.push_structured_summary(StructuredWarning::from(
            WarningDetail::ImportNoHeadingsSingleChapter {
                format: SourceFormat::PlainText,
            },
        ));
        combined.merge_from(log2, Some("file2.txt"));

        let all = combined.into_structured_vec();
        assert!(
            all.iter().any(|w| {
                w.source_file.as_deref() == Some("file2.txt")
                    && matches!(
                        w.detail,
                        Some(crate::warning_classify::WarningDetail::ImportNoHeadingsSingleChapter { .. })
                    )
            }),
            "summary warning from later file must survive 256 per-item cap"
        );
    }

    #[test]
    fn append_into_rejects_control_characters_in_new_volume_title() {
        use crate::importer::{Importer, MarkdownImporter};
        let initial = MarkdownImporter
            .import(b"# One\n\nOpening paragraph.\n")
            .expect("import a.md");
        let mut project = Project::from_work(initial);
        for bad_title in ["Vol\0Two", "Vol\x1b[31mTwo", "Vol\nTwo"] {
            let incoming = MarkdownImporter
                .import(b"# Two\n\nSecond paragraph.\n")
                .expect("import b.md");
            let err = append_into(
                &mut project,
                incoming,
                AppendOptions {
                    mode: CombineMode::Auto,
                    target_volume_id: None,
                    new_volume_title: Some(bad_title.to_string()),
                    ..Default::default()
                },
                Some("b.md"),
            )
            .expect_err("control characters in new_volume_title must be rejected");
            assert_eq!(
                err.code(),
                crate::error::ErrorCode::InvalidInput,
                "expected InvalidInput for {bad_title:?}, got {err:?}"
            );
        }
        assert_eq!(project.volumes.len(), 1);
    }

    fn split_append_case() -> (Project, Work) {
        let chapter = |id| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: format!("Chapter {id}"),
            blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
            children: Vec::new(),
        };
        let part = LiteraryNode {
            kind: NodeKind::Part,
            blocks: Vec::new(),
            children: vec![chapter(1), chapter(2), chapter(3)],
            ..chapter(10)
        };
        let book = LiteraryNode {
            kind: NodeKind::Book,
            children: vec![part, chapter(4)],
            ..chapter(20)
        };
        let mut project = Project::from_work(Work {
            metadata: WorkMetadata {
                title: "Series".into(),
                ..Default::default()
            },
            tree: vec![book, chapter(5), chapter(6)],
            ..Default::default()
        });
        // One physical book per leaf, with the last chapter of the part omitted.
        let template = project.volumes.pop().unwrap();
        project.volumes = [20, 1, 2, 4, 5, 6]
            .into_iter()
            .map(|id| PhysicalBook {
                id,
                node_ids: vec![NodeId(id)],
                ..template.clone()
            })
            .collect();
        let incoming = Work {
            tree: vec![chapter(1), chapter(2)],
            ..Default::default()
        };
        (project, incoming)
    }

    #[test]
    fn append_at_each_book_boundary_preserves_reading_order_across_save_and_resplit() {
        use crate::archive::export_project_archive;
        use crate::session::QuireSession;
        use crate::structure::PhysicalSplitSpec;

        let (base, incoming) = split_append_case();
        let parents = [Some(20), Some(10), Some(20), None, None, None];
        for (index, parent) in parents.into_iter().enumerate() {
            for mode in [CombineMode::Flat, CombineMode::WrapAsParts] {
                let mut project = base.clone();
                let options = AppendOptions {
                    target_volume_id: Some(base.volumes[index].id),
                    mode,
                    ..Default::default()
                };
                let delta = append_into(&mut project, incoming.clone(), options, None).unwrap();
                let mut membership: Vec<_> =
                    base.volumes.iter().map(|b| b.node_ids.clone()).collect();
                membership[index].extend(delta.added_leaf_ids);
                let mut session = QuireSession::new();
                session
                    .load_project_archive(&export_project_archive(&project).unwrap())
                    .unwrap();
                let reopened = session.project().unwrap();
                assert!(reopened.volumes.iter().map(|b| &b.node_ids).eq(&membership));
                let expected = membership.concat();
                assert_eq!(reopened.included_leaf_ids(), expected);
                let ancestors = reopened
                    .work()
                    .unwrap()
                    .ancestor_containers(delta.added_node_ids[0]);
                assert_eq!(ancestors.last().map(|(id, _)| id.0), parent);
                let specs = reopened
                    .volumes
                    .iter()
                    .map(|book| PhysicalSplitSpec {
                        title: book.title.clone(),
                        node_ids: book.node_ids.clone(),
                        subtitle: None,
                        author_line: None,
                        include_toc: None,
                        toc: None,
                    })
                    .collect();
                session.set_physical_splits(specs).unwrap();
                let automatic = session
                    .auto_split_volumes(None, 24, None, None, false)
                    .unwrap();
                assert_eq!(
                    automatic
                        .into_iter()
                        .flat_map(|v| v.node_ids)
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }

    #[test]
    fn append_that_exceeds_depth_inside_a_part_restores_the_original_tree_and_books() {
        let (mut project, mut incoming) = split_append_case();
        for id in 3..=crate::model::MAX_TREE_DEPTH as u32 {
            incoming.tree = vec![LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Part,
                title: format!("Part {id}"),
                blocks: Vec::new(),
                children: incoming.tree,
            }];
        }
        incoming.validate().unwrap();
        let original = serde_json::to_value(project.work().unwrap()).unwrap();
        let books = project.volumes.clone();
        let options = AppendOptions {
            target_volume_id: Some(1),
            mode: CombineMode::Flat,
            ..Default::default()
        };
        append_into(&mut project, incoming, options, None).unwrap_err();
        assert_eq!(
            serde_json::to_value(project.work().unwrap()).unwrap(),
            original
        );
        assert_eq!(project.volumes, books);
        project.validate().unwrap();
    }

    #[test]
    fn merge_works_records_structure_decision_matching_policy_and_combined_tree() {
        let registry = ImporterRegistry::new().with_builtin_text_importers();
        let files = vec![
            (
                "part-one.md".to_string(),
                b"# Opening\n\n## Alpha\n\nFirst body.\n\n## Beta\n\nSecond body.\n".to_vec(),
            ),
            (
                "part-two.md".to_string(),
                b"# Closing\n\n## Gamma\n\nThird body.\n".to_vec(),
            ),
        ];
        let work = merge_works(
            &registry,
            files,
            CombineOptions {
                title: Some("Combined Anthology".into()),
                authors: None,
                mode: CombineMode::WrapAsParts,
                structure_policy: StructurePolicy::H2Chapters,
            },
        )
        .expect("merge works");
        let decision = work
            .structure_decision
            .as_ref()
            .expect("combined work must record a StructureDecision");
        assert_eq!(decision.policy, StructurePolicy::H2Chapters);
        assert_eq!(decision.split_rule, ImportSplitRule::MarkdownH2Chapters);
        assert_eq!(decision.chapter_level, Some(2));
        assert_eq!(decision.part_count, 2);
        assert_eq!(decision.chapter_count, 3);
        assert_eq!(decision.heading_counts[0], 2);
        assert_eq!(decision.heading_counts[1], 3);
    }

    #[test]
    fn a_combined_book_counts_every_spine_file_its_sources_joined() {
        let decision = |joined| StructureDecision {
            policy: StructurePolicy::Auto,
            split_rule: ImportSplitRule::SingleChapter,
            part_level: None,
            chapter_level: None,
            heading_counts: [0; 6],
            part_count: 0,
            chapter_count: 1,
            untitled_chapters: 0,
            untitled_parts: 0,
            dropped_empty_subheadings: 0,
            dropped_empty_sections: 0,
            preamble: PreambleDecision::default(),
            toc: Some(TocResolution {
                joined_spine_files: joined,
                ..TocResolution::default()
            }),
        };
        let combined = build_combined_structure_decision(
            StructurePolicy::Auto,
            &[],
            &[decision(2), decision(3)],
        );
        assert_eq!(combined.toc.map(|t| t.joined_spine_files), Some(5));
    }
}
