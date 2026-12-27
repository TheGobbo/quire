use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::archive::json_bytes;
use crate::batch_zip::{
    MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES, MAX_BATCH_UNMATCHED_ROWS, basename_from_raw,
    charge_batch_bytes, extract_asset_batch_zip, extract_asset_batch_zip_with_limits,
    is_ignored_os_metadata, is_safe_cross_os_basename, looks_like_zip_signature,
    sanitize_display_filename,
};
use crate::command::BlockRepairResult;
use crate::diagnostics::{StructuredWarning, WarningDetail, analyze_pdf_document};
use crate::edit::repair::BlockRepair;
use crate::edit::{
    BlockAlignPatch, BoilerplateCandidate, ChangeOccurrence, ChapterNeighbor, ChapterView,
    EditBlockResult, EditBudget, EditError, ReadChapterOptions, ReplaceOptions, ReplaceReport,
    SampleWindow, SmartTypographyOptions, TextFormat, TypographyCleanReport, delete_blocks,
    edit_block_text_with_detail, read_chapter_with, replace_text_with_budget, search_text,
    smarten::apply_smart_typography_with_budget,
};
use crate::error::{ErrorReason, RangeUnit, SessionError, SpecError};
use crate::images::{
    AssetBatchPayload, AssetBatchRow, AssetBatchRowStatus, AssetBatchStageReport, BatchTarget,
    ImageDiagnostic, ImageIntrinsicDims, MAX_IMAGE_ASSET_BYTES, batch_export_names,
    collect_image_occurrences_with_title, collect_image_usages, collect_source_captions,
    compute_book_asset_export_names, inspect_image_with_occurrences_for_volume,
    inspect_layout_artwork, measure_batch_dpi, resolve_asset, validate_and_decode_image_asset,
};
use crate::impose::{
    PageSource, book_print_preflight, page_fit_fixes, plan_signatures_for_document,
    upright_page_scale,
};
use crate::model::{
    AddedPagePosition, Asset, AssetId, BookLanguage, ChapterLabelWord, ChapterNumbers,
    ContractBounds, ImageSpec, LayoutSpec, LiteraryNode, NodeId, NodeKind, PageDirection,
    PhysicalBook, ProjectSource, QUIRE_VERSION, SourceKind, SourceWritingMode, TextDirection,
    TrimPreset, Work,
    bounds::{BOUNDS, TEXT_BLOCK_MIN_MM},
    is_cjk_traditionally_vertical_language,
    layout::default_toc_title_for_language,
};
use crate::policy::SINGLE_CHAPTER_SPLIT_HINT_MIN_WORDS;
use crate::structure::{
    ChapterBreakReport, FindChapterBreaksArgs, PhysicalSplitSpec, SplitError, SplitLiteraryDelta,
    SplitPoint, SplitPreviewReport, VolumeEstimate, apply_split,
    auto_split_physical_books_with_table, build_book_pages_sequence, build_compiled_toc_preview,
    estimate_volume_pagination_with_images, find_chapter_breaks, group_literary_nodes_with_detail,
    holds_labelled_chapters, merge_literary_with_previous, plan_split, preceding_leaf_sibling_id,
    preview_auto_splits_from_table_with_exclusions,
    preview_explicit_splits_from_table_with_exclusions, relocation::BlockRelocation,
    set_physical_splits_with_table, summarize_volumes, summarize_volumes_with_metrics,
    ungroup_literary_node, update_node_metadata_with_detail,
};
use crate::trace::Stopwatch;
use crate::typeset::{
    effective_chapter_break_space_mm, resolve_end_page_lines_for_work, resolve_title_page_lines,
};

use super::{
    HistoryScope, LiteraryMergeReport, MAX_READ_CHAPTER_BLOCKS, MarginsHeld, QuireSession,
    SplitChapterFact, SplitLiteraryResult, StructureReport, TreeSnapshot, TrimPresetFit,
    VolumeChapterRef, VolumeSettingsView, prune_occurrence_caption_overrides_for_node,
    summarize_siblings,
};

impl From<EditError> for SessionError {
    fn from(error: EditError) -> Self {
        match error {
            EditError::PlainNewlineUnsupported => Self::PlainNewlineUnsupported,
            EditError::Markup(err) => Self::InvalidMarkup(err),
            EditError::InvalidInput(msg) => Self::InvalidInput(msg),
            EditError::Spec(err) => err.into(),
            EditError::Pattern(err) => err.into(),
            EditError::ArchiveFull(_) => Self::Rejected {
                reason: ErrorReason::ArchiveSizeLimit,
                message: error.into_message(),
            },
        }
    }
}

// A single selected occurrence rewrites just its block, even for a shared caption.
// Ancestor totals in a typography report do not identify other changed nodes.
fn text_edit_scope(nodes: Vec<NodeId>, only: Option<&[ChangeOccurrence]>) -> HistoryScope {
    if let Some([target]) = only
        && let Some(block) = target.block_index
    {
        return HistoryScope::nodes(vec![target.node_id]).in_place(vec![block]);
    }
    HistoryScope::nodes(nodes)
}

/// Cache effects are deferred until the full node edit, including its printed lines, validates.
enum ExclusionChange {
    AllBooks,
    Book {
        id: u32,
        continuations: Vec<(u32, BTreeSet<NodeId>)>,
        numbers: ChapterNumbers,
    },
}

// A split can move the anchor past a neighbouring book. Keep the preceding book
// fallback for gaps without a surviving anchor in range.
fn restoration_book(before: usize, after: usize, anchor: Option<usize>) -> usize {
    anchor
        .filter(|id| (before..=after).contains(id))
        .unwrap_or(before)
}

fn excluded_openers(
    leaves: &[&LiteraryNode],
    volumes: &[PhysicalBook],
    owners: &HashMap<NodeId, usize>,
    anchors: &BTreeMap<NodeId, NodeId>,
) -> BTreeMap<u32, NodeId> {
    let mut starts = BTreeMap::new();
    if anchors.is_empty() {
        return starts;
    }
    // Only a gap between two different books can change a split point. Inspect
    // each gap once in reading order, independent of the requested tree window.
    let mut previous = None;
    for (at, node) in leaves.iter().enumerate() {
        let Some(&after) = owners.get(&node.id) else {
            continue;
        };
        if let Some((last, before)) = previous
            && before < after
            && let Some(opener) = leaves[last + 1..at].iter().find(|leaf| {
                let anchor = anchors.get(&leaf.id).and_then(|id| owners.get(id)).copied();
                restoration_book(before, after, anchor) == after
            })
        {
            starts.insert(volumes[after].id, opener.id);
        }
        previous = Some((at, after));
    }
    starts
}

impl QuireSession {
    pub fn inspect_structure(
        &self,
        tree_offset: usize,
        tree_limit: usize,
    ) -> Result<StructureReport, SessionError> {
        let project = self.project()?;
        Ok(self.inspect_structure_for_project(project, tree_offset, tree_limit))
    }

    pub(super) fn inspect_structure_for_project(
        &self,
        project: &crate::model::Project,
        tree_offset: usize,
        tree_limit: usize,
    ) -> StructureReport {
        let mut structured_warnings: Vec<StructuredWarning> = Vec::new();
        match &project.source {
            ProjectSource::PreTypesetPdf(pdf) => {
                let warnings = structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();
                StructureReport {
                    quire_version: QUIRE_VERSION,
                    source_kind: SourceKind::Pdf,
                    source_format: None,
                    capabilities: project.capabilities(),
                    pdf_source: Some(pdf.info.clone()),
                    title: pdf.title.clone(),
                    authors: pdf.authors.clone(),
                    language: None,
                    detected_language: None,
                    source_page_direction: pdf.source_page_direction,
                    source_writing_mode: None,
                    total_nodes: 0,
                    chapter_count: 0,
                    single_chapter_split_hint: false,
                    excluded_node_count: 0,
                    total_words: 0,
                    asset_count: 0,
                    asset_bytes: pdf.bytes.len(),
                    loaded_font_families: self.fonts.families(),
                    undo_depth: self.undo_stack.len(),
                    redo_depth: self.redo_stack.len(),
                    undo_scope: self.undo_stack.back().map(|e| e.snap.scope.clone()),
                    redo_scope: self.redo_stack.back().map(|e| e.snap.scope.clone()),
                    volumes: summarize_volumes(project),
                    excluded_openers: BTreeMap::new(),
                    boilerplate_candidates: Vec::new(),
                    import_warnings: pdf
                        .import_warnings
                        .iter()
                        .map(|w| w.message.clone())
                        .collect(),
                    structured_import_warnings: pdf.import_warnings.clone(),
                    warnings,
                    structured_warnings,
                    tree_truncated: false,
                    tree: Vec::new(),
                    structure_decision: None,
                    state_version: self.state_version,
                    review_version: self.review_version,
                    bounds: ContractBounds::current(),
                }
            }
            ProjectSource::Literary(work) => {
                let total_top = work.tree.len();
                let slice_end = tree_offset.saturating_add(tree_limit).min(total_top);
                let slice = if tree_offset >= total_top {
                    &[][..]
                } else {
                    &work.tree[tree_offset..slice_end]
                };

                let mut metrics_guard = self
                    .work_metrics_cache
                    .lock()
                    .expect("work_metrics_cache mutex");
                metrics_guard.sync_gen(self.work_gen);
                metrics_guard.populate_missing(work);

                let resolved_titles = work.resolved_titles_across(&project.volumes);
                let own_words: HashMap<NodeId, usize> = metrics_guard
                    .nodes
                    .iter()
                    .map(|(&id, m)| (id, m.own_word_count))
                    .collect();
                let owner_volumes = work.owner_volume_indices(&project.volumes);
                let leaves = work.reading_order_nodes();

                let unassigned: Vec<u32> = leaves
                    .iter()
                    .filter(|node| {
                        let is_bp = metrics_guard
                            .nodes
                            .get(&node.id)
                            .is_some_and(|m| m.auto_exclusion_reason.is_some());
                        !is_bp
                            && !owner_volumes.contains_key(&node.id)
                            && !self.exclusions.ids.contains(&node.id)
                    })
                    .map(|node| node.id.0)
                    .collect();
                if !unassigned.is_empty() {
                    structured_warnings.push(StructuredWarning::unassigned_chapters(
                        unassigned.len(),
                        &unassigned,
                    ));
                }

                let volume_lang = |vol| work.language_for(vol).unwrap_or("");
                structured_warnings.extend(project.volumes.iter().filter_map(|vol| {
                    StructuredWarning::book_rtl_direction_mismatch(volume_lang(&vol.layout), vol)
                }));
                let ltr_cjk_lang = project
                    .volumes
                    .iter()
                    .map(|vol| &vol.layout)
                    .filter(|layout| {
                        layout.page_direction == PageDirection::Ltr
                            && layout.text_direction == TextDirection::Ltr
                    })
                    .map(volume_lang)
                    .find(|lang| is_cjk_traditionally_vertical_language(lang));
                if let Some(lang) = ltr_cjk_lang
                    && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
                    && work.source_page_direction.is_none()
                {
                    structured_warnings.push(StructuredWarning::from(
                        WarningDetail::BookCjkDefaultLtr {
                            lang: lang.to_string(),
                        },
                    ));
                }
                let every_language_chosen = project
                    .volumes
                    .iter()
                    .all(|vol| vol.layout.language().is_some());

                let structured_import_warnings: Vec<StructuredWarning> = work
                    .structured_import_warnings
                    .iter()
                    .filter(|w| match w.detail {
                        Some(WarningDetail::BookCjkDefaultLtr { .. }) => ltr_cjk_lang.is_some(),
                        Some(
                            WarningDetail::EpubLanguageMismatch { .. }
                            | WarningDetail::CombineLanguageMismatch { .. },
                        ) => !every_language_chosen,
                        _ => true,
                    })
                    .cloned()
                    .collect();
                let import_warnings: Vec<String> = structured_import_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();
                let warnings = structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();

                let volumes =
                    summarize_volumes_with_metrics(project, 1.0, &own_words, |node, l| {
                        metrics_guard.raw_pages_for(node, l)
                    });
                let boilerplate_candidates: Vec<BoilerplateCandidate> = leaves
                    .iter()
                    .filter_map(|node| {
                        let m = metrics_guard.nodes.get(&node.id)?;
                        let reason = m.auto_exclusion_reason.or(m.suspected_boilerplate_reason)?;
                        if m.skip_in_bulk_exclusion && owner_volumes.contains_key(&node.id) {
                            return None;
                        }
                        let word_count = if node.children.is_empty() {
                            m.own_word_count
                        } else {
                            fn subtree_words(
                                n: &LiteraryNode,
                                own: &HashMap<NodeId, usize>,
                            ) -> usize {
                                own.get(&n.id).copied().unwrap_or(0)
                                    + n.children
                                        .iter()
                                        .map(|c| subtree_words(c, own))
                                        .sum::<usize>()
                            }
                            subtree_words(node, &own_words)
                        };
                        Some(BoilerplateCandidate {
                            node_id: node.id,
                            title: node.title.clone(),
                            kind: node.kind,
                            word_count,
                            reason: reason.to_string(),
                            skip_in_bulk_exclusion: m.skip_in_bulk_exclusion,
                        })
                    })
                    .collect();
                drop(metrics_guard);

                let preceding_top = if tree_offset > 0 && tree_offset <= total_top {
                    work.tree.get(tree_offset - 1)
                } else {
                    None
                };
                StructureReport {
                    quire_version: QUIRE_VERSION,
                    source_kind: SourceKind::Epub,
                    source_format: work.source_format,
                    capabilities: project.capabilities(),
                    pdf_source: None,
                    title: work.metadata.title.clone(),
                    authors: work.metadata.authors.clone(),
                    language: work.metadata.language.clone(),
                    detected_language: work.detected_language.clone(),
                    source_page_direction: work.source_page_direction,
                    source_writing_mode: work.source_writing_mode,
                    total_nodes: work.total_nodes(),
                    chapter_count: leaves
                        .iter()
                        .filter(|node| node.kind == NodeKind::Chapter)
                        .count(),
                    single_chapter_split_hint: project.capabilities().can_typeset
                        && single_chapter_split_hint(&leaves, &own_words),
                    excluded_node_count: leaves
                        .iter()
                        .filter(|node| !owner_volumes.contains_key(&node.id))
                        .count(),
                    total_words: own_words.values().sum(),
                    asset_count: work.assets.len(),
                    asset_bytes: {
                        let ref_custom = project.referenced_custom_asset_ids();
                        let custom_bytes: usize = project
                            .custom_assets
                            .items
                            .iter()
                            .filter(|(id, _)| ref_custom.contains(*id))
                            .map(|(_, a)| a.bytes.len())
                            .sum();
                        work.assets
                            .total_bytes()
                            .saturating_add(custom_bytes)
                            .saturating_add(self.referenced_custom_font_bytes(project))
                    },
                    loaded_font_families: self.fonts.families(),
                    undo_depth: self.undo_stack.len(),
                    redo_depth: self.redo_stack.len(),
                    undo_scope: self.undo_stack.back().map(|e| e.snap.scope.clone()),
                    redo_scope: self.redo_stack.back().map(|e| e.snap.scope.clone()),
                    volumes,
                    excluded_openers: excluded_openers(
                        &leaves,
                        &project.volumes,
                        &owner_volumes,
                        &self.exclusions.anchors,
                    ),
                    // A title page the user put back is printed, so it is not listed as left out.
                    boilerplate_candidates,
                    import_warnings,
                    structured_import_warnings,
                    warnings,
                    structured_warnings,
                    tree_truncated: slice_end < total_top,
                    tree: summarize_siblings(
                        slice,
                        preceding_top,
                        &owner_volumes,
                        &resolved_titles,
                        &own_words,
                        &project.image_overrides,
                    ),
                    structure_decision: work.structure_decision.as_deref().cloned(),
                    state_version: self.state_version,
                    review_version: self.review_version,
                    bounds: ContractBounds::current(),
                }
            }
        }
    }

    pub fn get_volume_settings(&self, volume_id: u32) -> Result<VolumeSettingsView, SessionError> {
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        let compiled = self.compiled_cache.get(&volume_id);
        let (
            chapter_count,
            node_count,
            page_basis,
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
            print_source,
            artwork_diagnostics,
            toc_preview,
            page_number_chapters,
            est_positions,
            continued_containers,
        ) = match &project.source {
            ProjectSource::PreTypesetPdf(pdf) => {
                let page_basis = pdf.info.page_count;
                // A PDF source is its own compiled book: its page count is exact, so its diagnostics are
                // known without a compile (the same ones `compile_and_inspect` reports for it).
                let diag =
                    analyze_pdf_document(&pdf.info, vol, &vol.imposition, &pdf.import_warnings);
                (
                    0,
                    0,
                    page_basis,
                    Some(diag.signature_plan),
                    Some(diag.estimated_spine_mm),
                    Some(diag.warnings),
                    Some(diag.structured_warnings),
                    PageSource::for_pdf(&pdf.info),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    None,
                    std::collections::BTreeSet::new(),
                )
            }
            ProjectSource::Literary(work) => {
                let node_map = work.node_map();
                let expanded =
                    crate::model::Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                        .unwrap_or_else(|_| vol.node_ids.clone());
                let nodes: Vec<_> = expanded
                    .iter()
                    .filter_map(|id| node_map.get(id).copied())
                    .collect();
                let chapter_count = nodes.iter().filter(|n| n.kind == NodeKind::Chapter).count();
                let continued = project.containers_continued_in(volume_id);
                let numbers = project.chapter_numbers();
                let resolved_titles = work.resolved_titles_for(&vol.layout, &numbers);
                let mut seen_chapter_ids = std::collections::HashSet::with_capacity(nodes.len());
                let page_number_chapters: Vec<VolumeChapterRef> = nodes
                    .iter()
                    .filter(|n| seen_chapter_ids.insert(n.id))
                    .map(|n| {
                        let label = resolved_titles
                            .get(&n.id)
                            .map(String::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                let raw = n.title.trim();
                                (!raw.is_empty()).then_some(raw)
                            })
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("#{}", n.id.0));
                        VolumeChapterRef {
                            id: n.id,
                            kind: n.kind,
                            label,
                        }
                    })
                    .collect();
                let artwork_diagnostics =
                    inspect_layout_artwork(work, &project.custom_assets, vol, &nodes, &continued);
                let (page_basis, toc_preview, est_positions) = match compiled {
                    Some(c) => (
                        c.diagnostics.total_pages,
                        build_compiled_toc_preview(work, vol, &c.diagnostics, &continued, &numbers),
                        None,
                    ),
                    None => {
                        let est = estimate_volume_pagination_with_images(
                            work,
                            vol,
                            1.0,
                            &continued,
                            &numbers,
                            &project.image_overrides,
                        );
                        (
                            est.estimated_pages,
                            est.toc_preview,
                            Some(est.estimated_page_positions),
                        )
                    }
                };
                (
                    chapter_count,
                    expanded.len(),
                    page_basis,
                    compiled.map(|c| c.diagnostics.signature_plan.clone()),
                    compiled.map(|c| c.diagnostics.estimated_spine_mm),
                    compiled.map(|c| c.diagnostics.warnings.clone()),
                    compiled.map(|c| c.diagnostics.structured_warnings.clone()),
                    PageSource::for_manuscript(
                        &vol.layout,
                        compiled.map_or(&[][..], |c| &c.diagnostics.blank_verso_pages),
                        compiled.map(|c| &c.diagnostics.edge_art_pages[..]),
                    ),
                    artwork_diagnostics,
                    toc_preview,
                    page_number_chapters,
                    est_positions,
                    continued,
                )
            }
        };
        let estimate;
        let active_plan = if let Some(plan) = &compiled_signature_plan {
            plan
        } else {
            estimate = plan_signatures_for_document(page_basis, &vol.imposition);
            &estimate
        };
        let (imposition_summary, mut structured_warnings) = book_print_preflight(
            page_basis,
            &vol.imposition,
            vol.paper_caliper_mm,
            active_plan,
            print_source,
        );
        // A direction conflict follows from the settings alone, so it shows before any compile.
        if let Some(work) = project.work() {
            let lang = work.language_for(&vol.layout).unwrap_or("");
            structured_warnings.extend(StructuredWarning::volume_direction_mismatch(lang, vol));
        }
        let warnings = structured_warnings
            .iter()
            .map(|w| w.message.clone())
            .collect();
        let trim_presets = if project.work().is_some() {
            TrimPreset::ALL
                .map(|preset| {
                    let (width_mm, height_mm) = preset.size_mm();
                    TrimPresetFit {
                        preset,
                        width_mm,
                        height_mm,
                        page_scale: upright_page_scale(&vol.imposition, width_mm, height_mm),
                    }
                })
                .to_vec()
        } else {
            Vec::new()
        };
        let page_fit_fixes = project.work().and_then(|_| {
            page_fit_fixes(
                &vol.imposition,
                vol.layout.trim_width_mm,
                vol.layout.trim_height_mm,
            )
        });
        let title_page_lines = project
            .work()
            .map(|work| resolve_title_page_lines(work, vol));
        let end_page_lines = project
            .work()
            .map(|work| resolve_end_page_lines_for_work(work, vol));
        let book_language = project
            .work()
            .and_then(|work| work.language_for(&vol.layout));
        let language = project
            .work()
            .map(|work| BookLanguage::new(work.effective_language(), book_language));
        let book_pages = project.work().map_or_else(Vec::new, |work| {
            build_book_pages_sequence(
                work,
                &project.custom_assets,
                vol,
                &continued_containers,
                &project.chapter_numbers(),
                active_plan,
                compiled.map(|c| &c.diagnostics),
                est_positions.as_ref(),
                page_basis,
            )
        });
        let mut unprinted_page_svg_viewports = BTreeMap::new();
        if let Some(work) = project.work()
            && book_pages
                .iter()
                .any(|row| row.has_artwork && (!row.enabled || row.inactive_reason.is_some()))
        {
            // Reuse a printed occurrence of the same image and never decode raster previews here.
            let mut ids: BTreeSet<_> = vol.layout.page_artwork_assets().collect();
            for image in &artwork_diagnostics {
                if image
                    .limits
                    .as_ref()
                    .is_some_and(|limits| limits.svg_viewport.is_some())
                {
                    ids.remove(&image.asset_id);
                }
            }
            for id in ids {
                if let Some(asset) = resolve_asset(id, &work.assets, &project.custom_assets)
                    && asset.mime.eq_ignore_ascii_case("image/svg+xml")
                    && let Ok(dims @ ImageIntrinsicDims::Svg { .. }) = asset.cached_intrinsic_dims()
                {
                    unprinted_page_svg_viewports.insert(id.clone(), dims.aspect_dims());
                }
            }
        }
        let (page_floor_width_mm, page_floor_height_mm) = vol.layout.page_floor_mm();
        let mut layout = vol.layout.clone();
        // Show the same assignment as the typesetter without rewriting an older project.
        for item in layout.chapter_overrides.values_mut() {
            item.drop_cap_letter = item.expected_initial();
        }
        Ok(VolumeSettingsView {
            volume_id: vol.id,
            title: vol.title.clone(),
            subtitle: vol.subtitle.clone(),
            author_line: vol.author_line.clone(),
            chapter_count,
            node_count,
            toc: vol.toc.clone(),
            layout,
            imposition: vol.imposition.clone(),
            paper_caliper_mm: vol.paper_caliper_mm,
            warnings,
            structured_warnings,
            imposition_summary,
            trim_presets,
            page_fit_fixes,
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
            unprinted_page_svg_viewports,
            artwork_diagnostics,
            toc_preview,
            page_number_chapters,
            bounds: ContractBounds::current(),
            non_default: super::defaults::non_default(project, vol),
            page_floor_width_mm,
            page_floor_height_mm,
            margins_held: vol
                .layout
                .margins_held_for_text()
                .filter(|&(h, v)| h || v)
                .map(|(horizontal, vertical)| MarginsHeld {
                    horizontal,
                    vertical,
                    text_mm: TEXT_BLOCK_MIN_MM,
                }),
            effective_chapter_break_space_mm: effective_chapter_break_space_mm(&vol.layout),
            title_page_lines,
            end_page_lines,
            language,
            default_chapter_label: ChapterLabelWord::for_language(book_language),
            default_toc_title: default_toc_title_for_language(book_language).to_string(),
            book_pages,
            state_version: self.state_version,
        })
    }

    pub fn group_literary(
        &mut self,
        kind: NodeKind,
        title: String,
        member_ids: &[NodeId],
    ) -> Result<NodeId, SessionError> {
        let sw = Stopwatch::start();
        let count = member_ids.len();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work("group_literary")?;
            if member_ids.is_empty() {
                return Err(SessionError::InvalidInput(
                    "member_ids must not be empty".into(),
                ));
            }
            pending = Some(self.begin_edit(self.capture_full_snapshot("group_literary"))?);
            let project = self.project_mut()?;
            let max_vol_ref = project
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
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("group_literary"))?;
            if max_vol_ref > 0 {
                work.next_node_id = Some(
                    work.next_node_id
                        .unwrap_or(0)
                        .max(max_vol_ref.saturating_add(1)),
                );
            }
            let id = group_literary_nodes_with_detail(work, kind, title, member_ids)?;
            self.project_mut()?.refresh_book_subtitles()?;
            Ok(id)
        })();
        if let (Ok(id), Some(edit)) = (&res, &mut pending) {
            edit.history.snap.scope = HistoryScope::nodes(vec![*id]);
        }
        let res = self.finish_structure_edit(pending, res);
        self.record_result("group_literary", &sw, res, |id| {
            format!("grouped {count} nodes into node {}", id.0)
        })
    }

    /// Ungroups a blockless container node, restoring its children to its parent. Prefer
    /// [`Self::ungroup_literary_with_warnings`] when inspecting structured numbering-anchor reset
    /// warnings.
    pub fn ungroup_literary(&mut self, container_id: NodeId) -> Result<usize, SessionError> {
        self.ungroup_literary_with_warnings(container_id)
            .map(|(n, _)| n)
    }

    /// Ungroups a blockless container node and returns `(restored_children, structured_warnings)`
    /// (such as [`WarningDetail::PageNumberAnchorRemoved`] when a volume's numbering anchor resets).
    pub fn ungroup_literary_with_warnings(
        &mut self,
        container_id: NodeId,
    ) -> Result<(usize, Vec<StructuredWarning>), SessionError> {
        let sw = Stopwatch::start();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work("ungroup_literary")?;
            let removed_title = {
                let node = self
                    .project()?
                    .work()
                    .and_then(|w| w.find_node(container_id))
                    .ok_or(SessionError::NodeNotFound(container_id.0))?;
                let raw = node.title.trim();
                if raw.is_empty() {
                    format!("#{}", container_id.0)
                } else {
                    raw.to_string()
                }
            };
            pending = Some(self.begin_edit(self.capture_full_snapshot("ungroup_literary"))?);
            let project = self.project_mut()?;
            let expanded_if_referenced: Vec<NodeId> = project
                .work()
                .and_then(|w| w.expand_node_ids(&[container_id]).ok())
                .unwrap_or_default();
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("ungroup_literary"))?;
            let restored =
                ungroup_literary_node(work, container_id).map_err(SessionError::InvalidInput)?;
            let mut warnings = Vec::new();
            for vol in &mut project.volumes {
                if vol.node_ids.contains(&container_id) {
                    let mut next_ids =
                        Vec::with_capacity(vol.node_ids.len() + expanded_if_referenced.len());
                    let mut seen = std::collections::HashSet::new();
                    for &nid in &vol.node_ids {
                        if nid == container_id {
                            for &leaf in &expanded_if_referenced {
                                if seen.insert(leaf) {
                                    next_ids.push(leaf);
                                }
                            }
                        } else if seen.insert(nid) {
                            next_ids.push(nid);
                        }
                    }
                    vol.node_ids = next_ids;
                }
                vol.layout.divider_page_assets.remove(&container_id);
                vol.layout.divider_page_framings.remove(&container_id);
                vol.layout.chapter_overrides.remove(&container_id);
                vol.layout.keep_with_next_blocks.remove(&container_id);
                vol.layout.added_pages.retain(|p| {
                    !matches!(
                        p.position,
                        AddedPagePosition::AfterDivider { node_id } if node_id == container_id
                    )
                });
                if vol.layout.page_number_start.node_id() == Some(container_id) {
                    vol.layout.page_number_start = crate::model::PageNumberStart::FirstChapter;
                    warnings.push(StructuredWarning::from(
                        WarningDetail::PageNumberAnchorRemoved {
                            volume_id: vol.id,
                            chapter_title: removed_title.clone(),
                        },
                    ));
                }
            }
            prune_occurrence_caption_overrides_for_node(&mut project.image_overrides, container_id);
            self.project_mut()?.refresh_book_subtitles()?;
            Ok((restored, warnings))
        })();
        if let (Ok(_), Some(edit)) = (&res, &mut pending) {
            edit.history.snap.scope = HistoryScope::nodes(vec![container_id]);
        }
        let res = self.finish_structure_edit(pending, res);
        self.record_result("ungroup_literary", &sw, res, |(n, ws)| {
            if ws.is_empty() {
                format!("ungrouped node {} ({n} children restored)", container_id.0)
            } else {
                format!(
                    "ungrouped node {} ({n} children restored, warnings={})",
                    container_id.0,
                    ws.len()
                )
            }
        })
    }

    /// Updates a literary node's title, kind, and print exclusion as one undo step. Every
    /// supplied field sets its state idempotently: a value the node already has is left as it is
    /// and records no history. A call that supplies no field is refused.
    pub fn update_node(
        &mut self,
        node_id: NodeId,
        title: Option<String>,
        kind: Option<NodeKind>,
        excluded: Option<bool>,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let mut metadata_changed = false;
        let mut exclusion_change = None;
        let exclusion_only = title.is_none() && kind.is_none();
        let res = (|| {
            self.require_editable_work("update_node")?;
            if exclusion_only && excluded.is_none() {
                return Err(SessionError::InvalidInput(
                    "update_node requires at least one of 'title', 'kind', or 'excluded'".into(),
                ));
            }
            // Exclusion lives in `volumes` alone, so an exclusion-only step keeps no node text.
            let snap = if exclusion_only {
                self.capture_meta_snapshot("set_node_excluded")
            } else {
                self.capture_node_snapshot("update_node", node_id)
            };
            let mut pending = self.begin_edit(snap)?;
            let result = (|| {
                let work = self
                    .project_mut()?
                    .work_mut()
                    .ok_or(SessionError::UnsupportedForPdf("update_node"))?;
                metadata_changed = update_node_metadata_with_detail(work, node_id, title, kind)?;
                if let Some(excluded) = excluded {
                    exclusion_change = self.set_exclusions_in_place(&[node_id], excluded)?.1;
                }
                if !metadata_changed && exclusion_change.is_none() {
                    return Ok(());
                }
                self.project_mut()?.refresh_book_subtitles()?;
                if metadata_changed
                    && let Some(k) = kind
                    && !k.is_container()
                {
                    for vol in &mut self.project_mut()?.volumes {
                        vol.layout.divider_page_assets.remove(&node_id);
                        vol.layout.divider_page_framings.remove(&node_id);
                        vol.layout.added_pages.retain(|p| {
                            !matches!(
                                p.position,
                                AddedPagePosition::AfterDivider { node_id: nid } if nid == node_id
                            )
                        });
                    }
                }
                Ok(())
            })();
            if result.is_ok() {
                if !metadata_changed && exclusion_change.is_none() {
                    return Ok(());
                }
                let s = &mut pending.history.snap;
                if metadata_changed {
                    s.scope = std::mem::take(&mut s.scope).in_place(Vec::new());
                } else if !exclusion_only {
                    // Title and kind matched the node already, so only the exclusion changed.
                    s.action = "set_node_excluded".into();
                    s.scope = HistoryScope::default();
                    s.tree = TreeSnapshot::Unchanged;
                }
            }
            self.finish_edit(pending, result)?;
            if !metadata_changed
                && let Some(ExclusionChange::Book {
                    id,
                    continuations,
                    numbers,
                }) = &exclusion_change
            {
                self.invalidate_compiled_volume(*id);
                // A neighbour can now open a group that used to start in the edited book.
                self.evict_changed_continuations(continuations);
                // Every later chapter moves up or down one number, in any book.
                self.evict_renumbered_volumes(numbers);
                self.review_version = self.state_version;
            } else {
                self.invalidate_compiled_all();
            }
            Ok(())
        })();
        self.record_result("update_node", &sw, res, |()| match excluded {
            Some(true) => format!("updated node {} (excluded)", node_id.0),
            Some(false) => format!("updated node {} (included)", node_id.0),
            None => format!("updated node {}", node_id.0),
        })
    }

    /// One history entry for the entire selection, including changes to book anchors.
    pub fn set_nodes_excluded(
        &mut self,
        node_ids: Vec<NodeId>,
        excluded: bool,
        expected_state_version: Option<u64>,
    ) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("set_nodes_excluded")?;
            self.check_expected_state_version(expected_state_version)?;
            let pending = self.begin_edit(self.capture_meta_snapshot("set_node_excluded"))?;
            let result =
                self.set_exclusions_in_place(&node_ids, excluded)
                    .and_then(|(count, _)| {
                        if count > 0 {
                            self.project_mut()?.refresh_book_subtitles()?;
                        }
                        Ok(count)
                    });
            if matches!(result, Ok(0)) {
                return result;
            }
            self.finish_structure_edit(Some(pending), result)
        })();
        self.record_result("set_nodes_excluded", &sw, res, |count| {
            format!("updated {count} nodes")
        })
    }

    /// Resolve the whole selection against one partition. Earlier changes in the selection
    /// must not move a later chapter's restoration anchor or discard a book's settings.
    fn set_exclusions_in_place(
        &mut self,
        ids: &[NodeId],
        excluded: bool,
    ) -> Result<(usize, Option<ExclusionChange>), SessionError> {
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("update_node"))?;
        let nodes = work.node_map();
        let mut books = Vec::new();
        let mut owners = HashMap::new();
        for (idx, vol) in project.volumes.iter().enumerate() {
            let leaves = Work::expand_node_ids_with_map(&vol.node_ids, &nodes)
                .map_err(SessionError::InvalidInput)?;
            for &id in &leaves {
                owners.entry(id).or_insert(idx);
            }
            books.push(leaves);
        }
        let mut targets = BTreeSet::new();
        for &id in ids {
            let node = nodes.get(&id).ok_or(SessionError::NodeNotFound(id.0))?;
            if node.blocks.is_empty() && !node.children.is_empty() {
                return Err(SessionError::InvalidInput(format!(
                    "node {} is an empty container; set exclusion on individual content nodes",
                    id.0
                )));
            }
            // An intentional omission also resolves a previously unassigned split gap.
            if owners.contains_key(&id) == excluded
                || (excluded && !self.exclusions.ids.contains(&id))
            {
                targets.insert(id);
            }
        }
        if targets.is_empty() {
            return Ok((0, None));
        }
        let mut changed = BTreeSet::new();
        let mut anchors = BTreeMap::new();
        if excluded {
            for (idx, book) in books.iter_mut().enumerate() {
                let Some(last) = book.iter().rev().find(|id| !targets.contains(id)).copied() else {
                    if book.is_empty() {
                        continue;
                    }
                    return Err(SessionError::Rejected {
                        reason: ErrorReason::WouldEmptyBook,
                        message: format!(
                            "cannot exclude the only printed chapter in book {}. Include another chapter or revise the book splits first.",
                            project.volumes[idx].id
                        ),
                    });
                };
                let mut next = last;
                for &id in book.iter().rev() {
                    if targets.contains(&id) {
                        changed.insert(idx);
                        anchors.insert(id, next);
                    } else {
                        next = id;
                    }
                }
                book.retain(|id| !targets.contains(id));
            }
        } else {
            if books.is_empty() {
                return Err(SessionError::InvalidInput(
                    "no physical volumes available to include chapter".into(),
                ));
            }
            // Bound each gap by the last book before it and the first book after it,
            // even when physical books interleave in manuscript order.
            let order = work.reading_order_nodes();
            let mut after = books.len() - 1;
            let mut following = HashMap::new();
            for node in order.iter().rev() {
                if let Some(&idx) = owners.get(&node.id) {
                    after = after.min(idx);
                } else if targets.contains(&node.id) {
                    following.insert(node.id, after);
                }
            }
            let mut before = 0;
            let mut restored = vec![Vec::new(); books.len()];
            for node in order {
                let id = node.id;
                if let Some(&idx) = owners.get(&id) {
                    before = before.max(idx);
                    restored[idx].push(id);
                } else if let Some(&after) = following.get(&id) {
                    let anchor = self
                        .exclusions
                        .anchors
                        .get(&id)
                        .and_then(|a| owners.get(a))
                        .copied();
                    let dest = restoration_book(before, after, anchor);
                    changed.insert(dest);
                    restored[dest].push(id);
                }
            }
            books = restored;
        }
        let effect = if ids.len() == 1
            && changed.len() == 1
            && (excluded || self.exclusions.ids.contains(&ids[0]))
        {
            ExclusionChange::Book {
                id: project.volumes[*changed.first().expect("one changed book")].id,
                continuations: Self::continuation_snapshot(project),
                numbers: project.chapter_numbers(),
            }
        } else {
            ExclusionChange::AllBooks
        };
        let project = self.project_mut()?;
        for idx in changed {
            project.volumes[idx].node_ids = std::mem::take(&mut books[idx]);
        }
        if excluded {
            self.exclusions.anchors.retain(|_, anchor| {
                if let Some(new) = anchors.get(anchor) {
                    *anchor = *new;
                }
                !targets.contains(anchor)
            });
            self.exclusions.anchors.extend(anchors);
            self.exclusions.ids.extend(&targets);
        } else {
            for id in &targets {
                self.exclusions.remove(id);
            }
        }
        Ok((targets.len(), Some(effect)))
    }

    /// Merges a leaf chapter onto the end of its immediately preceding leaf sibling (`DA-09`),
    /// keeping physical book split ranges, `keep_with_next_blocks`, and per-occurrence image
    /// caption overrides valid with single-step Undo/Redo.
    pub fn merge_literary_with_previous(
        &mut self,
        node_id: NodeId,
    ) -> Result<LiteraryMergeReport, SessionError> {
        let sw = Stopwatch::start();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work("merge_literary_with_previous")?;
            {
                let project = self.project()?;
                let work = project.work().ok_or(SessionError::UnsupportedForPdf(
                    "merge_literary_with_previous",
                ))?;
                if work.find_node(node_id).is_none() {
                    return Err(SessionError::NodeNotFound(node_id.0));
                }
                if let Some(prev_id) = preceding_leaf_sibling_id(work, node_id) {
                    let owners = work.owner_volume_indices(&project.volumes);
                    let owner = |id| owners.get(&id).map(|&idx| project.volumes[idx].id);
                    let node_vol = owner(node_id);
                    let prev_vol = owner(prev_id);
                    match (prev_vol, node_vol) {
                        (Some(pv), Some(nv)) if pv != nv => {
                            return Err(SessionError::InvalidInput(format!(
                                "cannot merge node {} across physical book boundaries (belongs to volume {nv}, preceding chapter belongs to volume {pv}); adjust physical book splits first",
                                node_id.0
                            )));
                        }
                        (Some(_), None) | (None, Some(_)) => {
                            return Err(SessionError::InvalidInput(
                                "cannot merge an included chapter with an excluded chapter; include or exclude both chapters first"
                                    .into(),
                            ));
                        }
                        _ => {}
                    }
                }
            }
            pending =
                Some(self.begin_edit(self.capture_meta_snapshot("merge_literary_with_previous"))?);
            let project = self.project_mut()?;
            let work = project.work_mut().ok_or(SessionError::UnsupportedForPdf(
                "merge_literary_with_previous",
            ))?;
            let delta =
                merge_literary_with_previous(work, node_id).map_err(SessionError::InvalidInput)?;
            let target_id = delta.target_node_id;
            if let Some(edit) = pending.as_mut() {
                edit.history.snap.tree = TreeSnapshot::Split(delta.seams);
            }

            BlockRelocation::merge(node_id, target_id, delta.block_shift)
                .apply(&mut project.volumes, &mut project.image_overrides);
            for vol in &mut project.volumes {
                vol.node_ids.retain(|&id| id != node_id);
                vol.layout.chapter_overrides.remove(&node_id);
                vol.layout.divider_page_assets.remove(&node_id);
                vol.layout.divider_page_framings.remove(&node_id);
                vol.layout.added_pages.retain(|p| {
                    !matches!(
                        p.position,
                        AddedPagePosition::AfterDivider { node_id: nid } if nid == node_id
                    )
                });
                if vol.layout.page_number_start.node_id() == Some(node_id) {
                    vol.layout.page_number_start =
                        crate::model::PageNumberStart::Chapter { node_id: target_id };
                }
            }

            // Drop any volume emptied by removing `node_id` (only possible when another volume
            // holds `target_id`), and renumber surviving physical volume IDs sequentially.
            let mut removed_volume_id = None;
            if project.volumes.len() > 1 {
                removed_volume_id = project
                    .volumes
                    .iter()
                    .find(|v| v.node_ids.is_empty())
                    .map(|v| v.id);
                if removed_volume_id.is_some() {
                    project.volumes.retain(|v| !v.node_ids.is_empty());
                    for (idx, vol) in project.volumes.iter_mut().enumerate() {
                        vol.id = (idx + 1) as u32;
                    }
                }
            }

            self.project_mut()?.refresh_book_subtitles()?;
            self.exclusions.remove(&node_id);
            self.exclusions.redirect_anchor(node_id, Some(target_id));

            Ok(LiteraryMergeReport {
                merged_node_id: node_id,
                target_node_id: target_id,
                removed_volume_id,
            })
        })();
        if let (Ok(rep), Some(edit)) = (&res, &mut pending) {
            edit.history.snap.scope =
                HistoryScope::nodes(vec![rep.target_node_id, rep.merged_node_id]);
        }
        let res = self.finish_structure_edit(pending, res);
        self.record_result("merge_literary_with_previous", &sw, res, |rep| {
            format!(
                "merged node {} into node {}",
                rep.merged_node_id.0, rep.target_node_id.0
            )
        })
    }

    /// Splits chapters at chosen blocks in one undo step (`DA-09`). Every point is validated
    /// before anything changes; each chapter is cut once, physical books list the new chapters
    /// after their source, and keep-with-next tags, image captions, and exclusions follow their
    /// blocks. More than one point requires `expected_state_version`.
    pub fn split_literary_at(
        &mut self,
        points: &[SplitPoint],
        expected_state_version: Option<u64>,
    ) -> Result<SplitLiteraryResult, SessionError> {
        let sw = Stopwatch::start();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work("split_at")?;
            self.check_split_state_version(points, expected_state_version)?;
            let project = self.project()?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("split_at"))?;
            // Settings may still name a node ID no chapter holds; a new chapter never reuses it.
            let min_next_id = max_volume_node_ref(&project.volumes).saturating_add(1);
            let delta = plan_split(work, points, min_next_id).map_err(split_error)?;
            let growth = split_archive_growth(&delta, &project.volumes);
            self.edit_archive_capacity()?
                .after(growth)
                .map_err(EditError::ArchiveFull)?;

            pending = Some(self.begin_edit(self.capture_meta_snapshot("split_chapter"))?);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("split_at"))?;
            apply_split(work, &delta);
            let SplitLiteraryDelta {
                created_node_ids,
                retitled_node_ids,
                hosts,
                seams,
                relocation,
            } = delta;
            if let Some(edit) = pending.as_mut() {
                edit.history.snap.tree = TreeSnapshot::Merge(seams);
            }

            let guests_of: HashMap<NodeId, &[NodeId]> = hosts
                .iter()
                .filter(|(_, guests)| !guests.is_empty())
                .map(|(host, guests)| (*host, guests.as_slice()))
                .collect();
            for vol in &mut project.volumes {
                if !vol.node_ids.iter().any(|id| guests_of.contains_key(id)) {
                    continue;
                }
                let mut ids = Vec::with_capacity(vol.node_ids.len() + created_node_ids.len());
                for &id in &vol.node_ids {
                    ids.push(id);
                    if let Some(guests) = guests_of.get(&id) {
                        ids.extend_from_slice(guests);
                    }
                }
                vol.node_ids = ids;
            }
            relocation.apply(&mut project.volumes, &mut project.image_overrides);
            project.refresh_book_subtitles()?;
            for (host, guests) in &hosts {
                if self.exclusions.ids.contains(host) {
                    let anchor = self.exclusions.anchors.get(host).copied();
                    for &guest in guests {
                        self.exclusions.exclude(guest, anchor);
                    }
                }
            }

            let work = self.project()?.work().expect("editable work checked");
            let chapters = split_facts(&hosts, &work.node_map());
            Ok(SplitLiteraryResult {
                state_version: 0,
                nodes_created: created_node_ids.len(),
                nodes_retitled: retitled_node_ids.len(),
                first_affected_node_id: hosts[0].0,
                created_node_ids,
                retitled_node_ids,
                chapters,
            })
        })();
        if let (Ok(rep), Some(edit)) = (&res, &mut pending) {
            edit.history.snap.scope =
                HistoryScope::nodes(rep.chapters.iter().map(|c| c.node_id).collect());
        }
        let mut res = self.finish_structure_edit(pending, res);
        if let Ok(rep) = &mut res {
            rep.state_version = self.state_version;
        }
        self.record_result("split_at", &sw, res, |rep| {
            format!(
                "split at {} point(s): {} chapter(s) created, {} retitled",
                points.len(),
                rep.nodes_created,
                rep.nodes_retitled
            )
        })
    }

    /// Points beyond the first were chosen from a reading of the book, so that reading must
    /// still be current.
    fn check_split_state_version(
        &self,
        points: &[SplitPoint],
        expected_state_version: Option<u64>,
    ) -> Result<(), SessionError> {
        if points.len() > 1 && expected_state_version.is_none() {
            return Err(SessionError::InvalidInput(
                "expected_state_version is required to split at more than one point".into(),
            ));
        }
        self.check_expected_state_version(expected_state_version)
    }

    /// What [`split_literary_at`](Self::split_literary_at) would make of `points`, without
    /// changing anything: the same checks and errors, and the chapters it would leave, counted
    /// exactly. Only the chapters being split are copied.
    pub fn preview_split_literary_at(
        &self,
        points: &[SplitPoint],
        expected_state_version: Option<u64>,
    ) -> Result<SplitLiteraryResult, SessionError> {
        self.require_editable_work("split_at")?;
        self.check_split_state_version(points, expected_state_version)?;
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("split_at"))?;
        let min_next_id = max_volume_node_ref(&project.volumes).saturating_add(1);
        let delta = plan_split(work, points, min_next_id).map_err(split_error)?;
        self.edit_archive_capacity()?
            .after(split_archive_growth(&delta, &project.volumes))
            .map_err(EditError::ArchiveFull)?;
        let live = work.node_map();
        let mut cut = Work {
            tree: delta
                .hosts
                .iter()
                .map(|(host, _)| live[host].clone())
                .collect(),
            ..Work::default()
        };
        delta.seams.split(&mut cut);
        Ok(SplitLiteraryResult {
            state_version: self.state_version,
            nodes_created: delta.created_node_ids.len(),
            nodes_retitled: delta.retitled_node_ids.len(),
            first_affected_node_id: delta.hosts[0].0,
            chapters: split_facts(&delta.hosts, &cut.node_map()),
            created_node_ids: delta.created_node_ids,
            retitled_node_ids: delta.retitled_node_ids,
        })
    }

    /// Lists the blocks that could open a chapter under `args.rule` (`DA-09`), each judged by
    /// the validator `split_literary_at` runs. Read-only.
    pub fn find_chapter_breaks(
        &self,
        args: &FindChapterBreaksArgs,
    ) -> Result<ChapterBreakReport, SessionError> {
        let work = self
            .project()?
            .work()
            .ok_or(SessionError::UnsupportedForPdf("find_chapter_breaks"))?;
        let mut report = find_chapter_breaks(work, args).map_err(split_error)?;
        report.state_version = self.state_version;
        Ok(report)
    }

    pub fn set_physical_splits(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        self.set_physical_splits_with_options(specs, None, None)
    }

    fn partition_exclusions(&self, volumes: &[PhysicalBook]) -> super::ChapterExclusions {
        let mut exclusions = self.exclusions.clone();
        if !exclusions.ids.is_empty() {
            let assigned = volumes
                .iter()
                .flat_map(|v| v.node_ids.iter().copied())
                .collect();
            exclusions.retain_unassigned(&assigned);
        }
        exclusions
    }

    fn change_partition(
        &mut self,
        action: &'static str,
        apply: impl FnOnce(
            &mut super::Project,
            Option<&crate::structure::LeafEstimateTable>,
            &BTreeSet<NodeId>,
        ) -> Result<Vec<VolumeEstimate>, SpecError>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let _ = self.ensure_leaf_estimate_table()?;
        let edit = self.begin_edit(self.capture_meta_snapshot(action))?;
        let table = self.leaf_estimate_cache.take();
        let result = apply(
            self.project_mut_preserving_work()?,
            table.as_ref().map(|(_, tbl)| tbl),
            &edit.history.exclusions.ids,
        )
        .map_err(SessionError::from);
        if result.is_ok() {
            let volumes = &self.project()?.volumes;
            let exclusions = self.partition_exclusions(volumes);
            if volumes == &edit.history.snap.volumes && self.exclusions == exclusions {
                self.leaf_estimate_cache = table;
                return result;
            }
            self.exclusions = exclusions;
        }
        let finished = self.finish_structure_edit(Some(edit), result);
        if finished.is_err() {
            self.leaf_estimate_cache = table;
        }
        finished
    }

    pub fn set_physical_splits_with_options(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
        subtitle_pattern: Option<&str>,
        expected_state_version: Option<u64>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            self.check_expected_state_version(expected_state_version)?;

            self.change_partition("set_physical_splits", |project, table, excluded| {
                set_physical_splits_with_table(project, table, specs, subtitle_pattern, excluded)
            })
        })();
        self.record_result("set_physical_splits", &sw, res, |vols| {
            format!("configured {} physical volume(s)", vols.len())
        })
    }

    /// Dry-run explicit split evaluation using the cached per-leaf table.
    /// Never mutates project state, never pushes an undo snapshot, and never invalidates caches.
    pub fn preview_physical_splits(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
        subtitle_pattern: Option<&str>,
    ) -> Result<SplitPreviewReport, SessionError> {
        self.preview_physical_splits_with_version(specs, subtitle_pattern, None)
    }

    /// Dry-run explicit split evaluation with optional stale-preview `expected_state_version` guard.
    pub fn preview_physical_splits_with_version(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
        subtitle_pattern: Option<&str>,
        expected_state_version: Option<u64>,
    ) -> Result<SplitPreviewReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            self.check_expected_state_version(expected_state_version)?;
            let state_version = self.state_version;
            let (max_words, max_pages) = self.effective_compile_limits_info();
            let compile_limits = (max_words != usize::MAX && max_pages != usize::MAX)
                .then_some((max_words, max_pages));
            let _ = self.ensure_leaf_estimate_table()?;
            let project = self.project()?;
            let table = &self
                .leaf_estimate_cache
                .as_ref()
                .expect("populated leaf_estimate_cache")
                .1;
            let (report, volumes) = preview_explicit_splits_from_table_with_exclusions(
                project,
                table,
                specs,
                subtitle_pattern,
                1.0,
                state_version,
                compile_limits,
                &self.exclusions.ids,
            )?;
            self.books_edit_capacity(&volumes, &self.partition_exclusions(&volumes))?;
            Ok(report)
        })();
        self.record_result("preview_physical_splits", &sw, res, |r| {
            format!("dry_run explicit -> {} volume(s)", r.volumes.len())
        })
    }

    /// Dry-run auto-split suggestion using the cached per-leaf table.
    /// Never mutates project state, never pushes an undo snapshot, and never invalidates caches.
    pub fn preview_auto_splits(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
        respect_containers: bool,
    ) -> Result<SplitPreviewReport, SessionError> {
        self.preview_auto_splits_with_version(
            node_ids,
            target_pages,
            title_prefix,
            subtitle_pattern,
            respect_containers,
            None,
        )
    }

    /// Dry-run auto-split suggestion with optional stale-preview `expected_state_version` guard.
    pub fn preview_auto_splits_with_version(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
        respect_containers: bool,
        expected_state_version: Option<u64>,
    ) -> Result<SplitPreviewReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            self.check_expected_state_version(expected_state_version)?;
            BOUNDS.split_target_pages.check(
                "target_pages",
                target_pages,
                Some(RangeUnit::Pages),
            )?;
            let state_version = self.state_version;
            let (max_words, max_pages) = self.effective_compile_limits_info();
            let compile_limits = (max_words != usize::MAX && max_pages != usize::MAX)
                .then_some((max_words, max_pages));
            let _ = self.ensure_leaf_estimate_table()?;
            let project = self.project()?;
            let raw_ids = node_ids.unwrap_or_else(|| {
                let included = project.included_leaf_ids();
                if included.is_empty() {
                    project
                        .work()
                        .map(|w| w.default_book_node_ids())
                        .unwrap_or_default()
                } else {
                    included
                }
            });
            let table = &self
                .leaf_estimate_cache
                .as_ref()
                .expect("populated leaf_estimate_cache")
                .1;
            let (report, volumes) = preview_auto_splits_from_table_with_exclusions(
                project,
                table,
                &raw_ids,
                target_pages,
                title_prefix,
                subtitle_pattern,
                1.0,
                respect_containers,
                state_version,
                compile_limits,
                &self.exclusions.ids,
            )?;
            self.books_edit_capacity(&volumes, &self.partition_exclusions(&volumes))?;
            Ok(report)
        })();
        self.record_result("preview_auto_splits", &sw, res, |r| {
            format!(
                "dry_run auto target={target_pages}pp respect_containers={respect_containers} -> {} volume(s)",
                r.volumes.len()
            )
        })
    }

    /// Auto-splits into balanced physical books targeting `target_pages` each using
    /// the layout-aware page estimator (zero sample-compile overhead or giant-chapter OOM risk).
    /// With `node_ids: None`, splits the chapters the volumes print now, so manual exclusions and
    /// re-inclusions survive a re-split; the default chapter set is used only when none are.
    pub fn auto_split_volumes(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
        respect_containers: bool,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        self.auto_split_volumes_with_version(
            node_ids,
            target_pages,
            title_prefix,
            subtitle_pattern,
            respect_containers,
            None,
        )
    }

    pub fn auto_split_volumes_with_version(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
        respect_containers: bool,
        expected_state_version: Option<u64>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("auto_split_volumes")?;
            self.check_expected_state_version(expected_state_version)?;
            BOUNDS.split_target_pages.check(
                "target_pages",
                target_pages,
                Some(RangeUnit::Pages),
            )?;
            let project = self.project()?;
            let raw_ids = node_ids.unwrap_or_else(|| {
                let included = project.included_leaf_ids();
                if included.is_empty() {
                    project
                        .work()
                        .map(|w| w.default_book_node_ids())
                        .unwrap_or_default()
                } else {
                    included
                }
            });
            let ids = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("auto_split_volumes"))?
                .expand_node_ids(&raw_ids)
                .map_err(SessionError::InvalidInput)?;
            self.change_partition("auto_split_volumes", |project, table, excluded| {
                auto_split_physical_books_with_table(
                    project,
                    table,
                    &ids,
                    target_pages,
                    title_prefix,
                    subtitle_pattern,
                    None,
                    respect_containers,
                    excluded,
                )
            })
        })();
        self.record_result("auto_split_volumes", &sw, res, |vols| {
            format!(
                "target={target_pages}pp respect_containers={respect_containers} -> {} physical volume(s)",
                vols.len()
            )
        })
    }

    pub fn read_chapter(
        &self,
        node_id: NodeId,
        offset: usize,
        limit: usize,
    ) -> Result<ChapterView, SessionError> {
        self.read_chapter_with(
            node_id,
            offset,
            limit,
            ReadChapterOptions {
                include_neighbors: true,
                ..Default::default()
            },
        )
    }

    pub fn read_chapter_with(
        &self,
        node_id: NodeId,
        offset: usize,
        limit: usize,
        options: ReadChapterOptions,
    ) -> Result<ChapterView, SessionError> {
        self.require_editable_work("read_chapter")?;
        if limit > MAX_READ_CHAPTER_BLOCKS {
            return Err(SessionError::InvalidInput(format!(
                "chapter read limit must be <= {MAX_READ_CHAPTER_BLOCKS} blocks per call (got {limit}; paginate with offset)"
            )));
        }
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("read_chapter"))?;
        let mut view = read_chapter_with(
            work,
            &project.image_overrides,
            node_id,
            offset,
            limit,
            options,
        )
        .ok_or(SessionError::NodeNotFound(node_id.0))?;
        if options.include_neighbors {
            crate::edit::chapter_neighbors(
                work,
                &project.volumes,
                &project.image_overrides,
                &mut view,
            );
        }
        let (prev, next) = (&mut view.prev_neighbor, &mut view.next_neighbor);
        // An untitled chapter is named in the language of the book that prints it.
        let untitled =
            |n: &Option<ChapterNeighbor>| n.as_ref().is_some_and(|n| n.title.trim().is_empty());
        if view.display_title.is_some() || untitled(prev) || untitled(next) {
            let mut titles = work.resolved_titles_across(&project.volumes);
            if view.display_title.is_some() {
                view.display_title = titles.remove(&node_id);
            }
            for neighbor in [prev, next].into_iter().flatten() {
                if neighbor.title.trim().is_empty() {
                    neighbor.display_title = titles.remove(&neighbor.node_id);
                }
            }
        }
        view.state_version = Some(self.state_version);
        Ok(view)
    }

    pub fn edit_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
        new_text: String,
    ) -> Result<EditBlockResult, SessionError> {
        self.edit_block_with(
            node_id,
            block_index,
            Some(new_text),
            TextFormat::Plain,
            None,
        )
    }

    pub fn edit_block_with(
        &mut self,
        node_id: NodeId,
        block_index: usize,
        new_text: Option<String>,
        format: TextFormat,
        align: Option<BlockAlignPatch>,
    ) -> Result<EditBlockResult, SessionError> {
        self.edit_block_with_version(node_id, block_index, new_text, format, align, None)
    }

    pub fn edit_block_with_version(
        &mut self,
        node_id: NodeId,
        block_index: usize,
        new_text: Option<String>,
        format: TextFormat,
        align: Option<BlockAlignPatch>,
        expected_state_version: Option<u64>,
    ) -> Result<EditBlockResult, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut text_changed = false;
        let res = (|| {
            self.require_editable_work("edit_block")?;
            self.check_expected_state_version(expected_state_version)?;
            let mut new_text = new_text;
            let mut retry_possible = !self.archive_fonts.is_empty()
                && new_text
                    .as_ref()
                    .is_some_and(|s| s.len() <= crate::edit::MAX_MARKUP_BYTES);
            let ((mut edit_res, did_text_change, capacity, block_json_delta), verified) = self
                .checked_text_edit_with_cache_mode(
                    false,
                    true,
                    &mut snap,
                    |s| s.capture_node_snapshot("edit_block", node_id),
                    |project, _, mut capacity| {
                        let ProjectSource::Literary(work) = &mut project.source else {
                            unreachable!("editable work checked")
                        };
                        let value = if std::mem::take(&mut retry_possible) {
                            new_text.clone()
                        } else {
                            new_text.take()
                        };
                        let (report, changed, growth) = edit_block_text_with_detail(
                            work,
                            &project.image_overrides,
                            node_id,
                            block_index,
                            value,
                            format,
                            align,
                            &mut capacity,
                        )?;
                        Ok(((report, changed, capacity, Some(growth)), false))
                    },
                )?;
            text_changed = did_text_change;
            if edit_res.changed {
                self.invalidate_node_metrics(node_id, block_json_delta, verified);
                self.invalidate_compiled_all();
                // Only previously embedded fallback families can change the required files.
                if self.archive_fonts.is_empty() {
                    self.edit_capacity = capacity.into();
                }
            }
            edit_res.state_version = Some(self.state_version);
            Ok(edit_res)
        })();
        if let Ok(ref edit_res) = res
            && edit_res.changed
            && let Some(mut s) = snap
        {
            let blocks = if text_changed {
                vec![block_index]
            } else {
                s.action = "edit_block_align".into();
                Vec::new()
            };
            s.scope = s.scope.in_place(blocks);
            self.push_snapshot(s);
        }
        self.record_result("edit_block", &sw, res, |r| {
            format!(
                "edited node {} block {block_index} (changed={})",
                node_id.0, r.changed
            )
        })
    }

    pub(crate) fn repair_block(
        &mut self,
        node_id: NodeId,
        index: usize,
        repair: BlockRepair,
        expected_state_version: Option<u64>,
    ) -> Result<BlockRepairResult, SessionError> {
        let action = repair.action();
        let sw = Stopwatch::start();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work(action)?;
            self.check_expected_state_version(expected_state_version)?;
            pending = Some(self.begin_edit(self.capture_node_snapshot(action, node_id))?);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf(action))?;
            let (target, relocation) = repair.apply(work, node_id, index)?;
            relocation.apply(&mut project.volumes, &mut project.image_overrides);
            Ok(target)
        })();
        let res = self
            .finish_structure_edit(pending, res)
            .map(|block_index| BlockRepairResult {
                block_index,
                state_version: self.state_version(),
            });
        self.record_result(action, &sw, res, |_| {
            format!("node {} block {index}", node_id.0)
        })
    }

    pub fn delete_blocks(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
    ) -> Result<usize, SessionError> {
        self.delete_blocks_with_version(node_id, block_indices, None)
    }

    /// Deletes blocks from `node_id` at an optional `expected_state_version`. Prefer
    /// [`Self::delete_blocks_with_warnings`] when inspecting structured numbering-anchor reset
    /// warnings.
    pub fn delete_blocks_with_version(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
        expected_state_version: Option<u64>,
    ) -> Result<usize, SessionError> {
        self.delete_blocks_with_warnings(node_id, block_indices, expected_state_version)
            .map(|(n, _)| n)
    }

    /// Deletes blocks from `node_id` and returns `(deleted, structured_warnings)` (including
    /// [`WarningDetail::PageNumberAnchorRemoved`] when emptying a Part introduction resets a
    /// volume's numbering anchor).
    pub fn delete_blocks_with_warnings(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
        expected_state_version: Option<u64>,
    ) -> Result<(usize, Vec<StructuredWarning>), SessionError> {
        let sw = Stopwatch::start();
        let mut pending = None;
        let res = (|| {
            self.require_editable_work("delete_blocks")?;
            self.check_expected_state_version(expected_state_version)?;
            if block_indices.is_empty() {
                return Err(SessionError::InvalidInput(
                    "block_indices must not be empty".into(),
                ));
            }
            // If deleting every introductory block of a container that has children turns it into
            // a pure empty container, it can no longer stand as a content leaf in `vol.node_ids`
            // (where empty containers expand into all descendants). Check in O(|indices|) only on
            // containers, rejecting before mutating if removal would empty a volume, and capture a
            // surviving sibling anchor in the same volume so excluded chapters restore accurately.
            let emptied_container: Option<(Option<NodeId>, String)> = {
                let project = self.project()?;
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("delete_blocks"))?;
                let node = work
                    .find_node(node_id)
                    .ok_or(SessionError::NodeNotFound(node_id.0))?;
                if node.children.is_empty() || node.blocks.is_empty() {
                    None
                } else {
                    let mut unique = std::collections::HashSet::with_capacity(block_indices.len());
                    let all_in_bounds = block_indices.iter().all(|&i| {
                        unique.insert(i);
                        i < node.blocks.len()
                    });
                    if all_in_bounds && unique.len() == node.blocks.len() {
                        let node_map = work.node_map();
                        let mut anchor = None;
                        for vol in &project.volumes {
                            if !vol.node_ids.contains(&node_id) {
                                continue;
                            }
                            let other_ids: Vec<NodeId> = vol
                                .node_ids
                                .iter()
                                .copied()
                                .filter(|&id| id != node_id)
                                .collect();
                            let other_leaves =
                                Work::expand_node_ids_with_map(&other_ids, &node_map)
                                    .map_err(SessionError::InvalidInput)?;
                            let Some(&fallback) = other_leaves.first() else {
                                return Err(SessionError::Rejected {
                                    reason: ErrorReason::WouldEmptyBook,
                                    message: format!(
                                        "cannot delete the last introductory block of container {} while it is the only printed item in book {}",
                                        node_id.0, vol.id
                                    ),
                                });
                            };
                            anchor = Some(fallback);
                        }
                        let raw = node.title.trim();
                        let title = if raw.is_empty() {
                            format!("#{}", node_id.0)
                        } else {
                            raw.to_string()
                        };
                        Some((anchor, title))
                    } else {
                        None
                    }
                }
            };
            pending = Some(self.begin_edit(self.capture_node_snapshot("delete_blocks", node_id))?);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("delete_blocks"))?;
            let n =
                delete_blocks(work, node_id, block_indices).map_err(SessionError::InvalidInput)?;
            BlockRelocation::delete(node_id, block_indices)
                .apply(&mut project.volumes, &mut project.image_overrides);
            let mut warnings = Vec::new();
            if let Some((replacement_anchor, removed_title)) = emptied_container {
                for vol in &mut project.volumes {
                    vol.node_ids.retain(|&id| id != node_id);
                    vol.layout.chapter_overrides.remove(&node_id);
                    if vol.layout.page_number_start.node_id() == Some(node_id) {
                        vol.layout.page_number_start = crate::model::PageNumberStart::FirstChapter;
                        warnings.push(StructuredWarning::from(
                            WarningDetail::PageNumberAnchorRemoved {
                                volume_id: vol.id,
                                chapter_title: removed_title.clone(),
                            },
                        ));
                    }
                }
                self.project_mut()?.refresh_book_subtitles()?;
                self.exclusions.remove(&node_id);
                self.exclusions.redirect_anchor(node_id, replacement_anchor);
            }
            Ok((n, warnings))
        })();
        if let (Ok((1, _)), Some(edit)) = (&res, &mut pending) {
            edit.history.snap.action = "delete_block".into();
        }
        let res = self.finish_structure_edit(pending, res);
        self.record_result("delete_blocks", &sw, res, |(n, ws)| {
            if ws.is_empty() {
                format!("deleted {n} block(s) from node {}", node_id.0)
            } else {
                format!(
                    "deleted {n} block(s) from node {} (warnings={})",
                    node_id.0,
                    ws.len()
                )
            }
        })
    }

    pub fn replace_text(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
        dry_run: bool,
        include_titles: bool,
    ) -> Result<ReplaceReport, SessionError> {
        let opts = ReplaceOptions {
            caption_placements: false,
            own_only: false,
            case_sensitive,
            include_titles,
            whole_word: false,
            regex: false,
            samples: SampleWindow::default(),
            skip: None,
            only: None,
        };
        self.replace_text_with(scope, find, replace, &opts, dry_run)
    }

    /// Find & Replace with every option: whole-word matching and a sample window.
    pub fn replace_text_with(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        dry_run: bool,
    ) -> Result<ReplaceReport, SessionError> {
        self.replace_text_with_version(scope, find, replace, opts, dry_run, None)
    }

    /// Every match of `find` in scope, in the shape of a replacement preview. It reads the
    /// manuscript and leaves everything else alone.
    pub fn search_text(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        opts: &ReplaceOptions,
        expected_state_version: Option<u64>,
    ) -> Result<ReplaceReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("search_text")?;
            self.check_expected_state_version(expected_state_version)?;
            let project = self.project()?;
            let work = project.work().expect("editable work checked");
            let mut report = search_text(work, &project.image_overrides, scope, find, opts)?;
            report.state_version = self.state_version;
            Ok(report)
        })();
        self.record_result("search_text", &sw, res, |r| {
            format!("matches={} nodes={}", r.matches, r.affected_nodes.len())
        })
    }

    /// Find & Replace with optional stale-preview `expected_state_version` guard. An edit that
    /// leaves the manuscript as it was keeps the compiled pages, the state version and Redo.
    pub fn replace_text_with_version(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        opts: &ReplaceOptions,
        dry_run: bool,
        expected_state_version: Option<u64>,
    ) -> Result<ReplaceReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("replace_text")?;
            self.check_expected_state_version(expected_state_version)?;
            if find.is_empty() {
                return Err(SessionError::InvalidInput(
                    "find text must not be empty".into(),
                ));
            }
            let mut report = self.checked_text_edit(
                dry_run,
                &mut snap,
                |s| {
                    s.capture_scoped_text_snapshot(
                        "replace_text",
                        scope,
                        opts.own_only,
                        opts.only.as_deref(),
                    )
                },
                |project, preview, capacity| {
                    let ProjectSource::Literary(work) = &mut project.source else {
                        unreachable!("editable work checked")
                    };
                    let report = replace_text_with_budget(
                        work,
                        &mut project.image_overrides,
                        scope,
                        find,
                        replace,
                        opts,
                        preview,
                        EditBudget {
                            capacity,
                            books: &project.volumes,
                        },
                    )?;
                    let refresh = opts.include_titles && report.replacements > 0;
                    Ok((report, refresh))
                },
            )?;
            report.dry_run = dry_run;
            if !dry_run && report.replacements > 0 {
                self.invalidate_compiled_all();
            }
            report.state_version = self.state_version;
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && r.replacements > 0
            && let Some(mut s) = snap
        {
            s.scope = text_edit_scope(r.affected_nodes.clone(), opts.only.as_deref());
            self.push_snapshot(s);
        }
        self.record_result("replace_text", &sw, res, |r| {
            format!(
                "dry_run={dry_run} matches={} replacements={} affected_nodes={}",
                r.matches,
                r.replacements,
                r.affected_nodes.len()
            )
        })
    }

    pub fn apply_smart_typography(
        &mut self,
        scope: Option<&[NodeId]>,
        dry_run: bool,
    ) -> Result<TypographyCleanReport, SessionError> {
        self.apply_smart_typography_with(scope, dry_run, &SmartTypographyOptions::default())
    }

    /// Smart Typography with every option: a rules filter and a sample window.
    pub fn apply_smart_typography_with(
        &mut self,
        scope: Option<&[NodeId]>,
        dry_run: bool,
        opts: &SmartTypographyOptions,
    ) -> Result<TypographyCleanReport, SessionError> {
        self.apply_smart_typography_with_version(scope, dry_run, opts, None)
    }

    /// Smart Typography with optional stale-preview `expected_state_version` guard.
    pub fn apply_smart_typography_with_version(
        &mut self,
        scope: Option<&[NodeId]>,
        dry_run: bool,
        opts: &SmartTypographyOptions,
        expected_state_version: Option<u64>,
    ) -> Result<TypographyCleanReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("apply_smart_typography")?;
            self.check_expected_state_version(expected_state_version)?;
            let mut report = self.checked_text_edit(
                dry_run,
                &mut snap,
                |s| {
                    s.capture_scoped_text_snapshot(
                        "apply_smart_typography",
                        scope,
                        opts.own_only,
                        opts.only.as_deref(),
                    )
                },
                |project, preview, capacity| {
                    let ProjectSource::Literary(work) = &mut project.source else {
                        unreachable!("editable work checked")
                    };
                    let report = apply_smart_typography_with_budget(
                        work,
                        &mut project.image_overrides,
                        scope,
                        preview,
                        opts,
                        EditBudget {
                            capacity,
                            books: &project.volumes,
                        },
                    )?;
                    let refresh = report.titles_modified > 0;
                    Ok((report, refresh))
                },
            )?;
            report.dry_run = dry_run;
            if !dry_run && (report.blocks_modified > 0 || report.titles_modified > 0) {
                self.invalidate_compiled_all();
            }
            report.state_version = self.state_version;
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && (r.blocks_modified > 0 || r.titles_modified > 0)
            && let Some(mut s) = snap
        {
            s.scope = text_edit_scope(
                r.by_node.iter().map(|n| n.node_id).collect(),
                opts.only.as_deref(),
            );
            self.push_snapshot(s);
        }
        self.record_result("apply_smart_typography", &sw, res, |r| {
            format!(
                "dry_run={dry_run} titles={} blocks={} substitutions={}",
                r.titles_modified, r.blocks_modified, r.substitutions
            )
        })
    }

    pub fn inspect_images(&self, volume_id: u32) -> Result<Vec<ImageDiagnostic>, SessionError> {
        self.inspect_book_assets(Some(volume_id), None)
    }

    /// A replacement report uses fresh bytes and staged order, including an
    /// unprinted cover if requested. The gallery uses the current page map.
    pub(super) fn inspect_book_assets(
        &self,
        volume_id: Option<u32>,
        replacements: Option<&[AssetId]>,
    ) -> Result<Vec<ImageDiagnostic>, SessionError> {
        let project = self.project()?;
        let mut target_vol = volume_id
            .map(|id| project.volume(id).ok_or(SessionError::VolumeNotFound(id)))
            .transpose()?;
        let Some(work) = project.work() else {
            return Ok(Vec::new());
        };
        let node_map = work.node_map();
        let resolved_titles = work.resolved_titles_across(&project.volumes);
        let mut image_usages = BTreeMap::new();
        let mut image_occurrences = BTreeMap::new();
        for node in work.reading_order_nodes() {
            let title = resolved_titles
                .get(&node.id)
                .map(String::as_str)
                .unwrap_or(&node.title);
            collect_image_usages(node.id, &node.blocks, &mut image_usages);
            collect_image_occurrences_with_title(
                node,
                title,
                &project.image_overrides,
                &mut image_occurrences,
            );
        }

        // A direct replacement without a volume uses the first book printing this image.
        if let (None, Some([id])) = (target_vol, replacements) {
            let used: std::collections::HashSet<_> = image_usages
                .get(id)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            target_vol = project
                .volumes
                .iter()
                .find(|book| {
                    Work::expand_node_ids_with_map(&book.node_ids, &node_map)
                        .unwrap_or_else(|_| book.node_ids.clone())
                        .iter()
                        .any(|nid| used.contains(nid))
                })
                .or_else(|| project.volumes.first());
        }
        let vol_node_order: Option<HashMap<NodeId, usize>> = target_vol.map(|v| {
            Work::expand_node_ids_with_map(&v.node_ids, &node_map)
                .unwrap_or_else(|_| v.node_ids.clone())
                .into_iter()
                .enumerate()
                .map(|(idx, nid)| (nid, idx))
                .collect()
        });
        let mut source_captions = collect_volume_source_captions(work, target_vol, &node_map);
        let mut export_names: HashMap<AssetId, String> =
            compute_book_asset_export_names(work).into_iter().collect();
        let included = project.included_leaf_set_with_map(&node_map);
        let compiled = target_vol
            .filter(|_| replacements.is_none())
            .and_then(|vol| self.compiled_diagnostics(vol.id));
        let unprinted_cover = work
            .assets
            .cover
            .as_ref()
            .filter(|id| !image_usages.contains_key(*id));
        let default_layout = LayoutSpec::default();
        let layout = target_vol.map_or(&default_layout, |v| &v.layout);
        let mut inspect = |id: &AssetId, asset: &Asset| {
            let spec = project
                .image_overrides
                .get(id)
                .unwrap_or(ImageSpec::default_ref());
            let mut diag = inspect_image_with_occurrences_for_volume(
                id,
                asset,
                spec,
                layout,
                source_captions.remove(id).flatten(),
                image_occurrences.remove(id).unwrap_or_default(),
                vol_node_order.as_ref(),
            );
            diag.used_in_node_ids = image_usages.remove(id).unwrap_or_default();
            diag.dpi_cap_eligible = super::image_specs::dpi_cap_eligible(
                &included,
                &diag.used_in_node_ids,
                asset,
                spec,
            );
            diag.export_name = export_names.remove(id);
            if let Some(compiled) = compiled {
                diag.locate_illustration(&compiled.image_pages);
            }
            diag
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let uncached: Vec<&Asset> = if let Some(ids) = replacements {
                ids.iter()
                    .filter_map(|id| work.assets.get(id))
                    .filter(|asset| !asset.has_cached_intrinsic_dims())
                    .collect()
            } else {
                work.assets
                    .items
                    .iter()
                    .filter(|(id, asset)| {
                        Some(*id) != unprinted_cover && !asset.has_cached_intrinsic_dims()
                    })
                    .map(|(_, asset)| asset)
                    .collect()
            };
            if uncached.len() > 1 {
                let parallel = self.memory_profile != crate::typeset::MemoryProfile::LowMemory;
                let _ = crate::images::par_map_rgba_budgeted(
                    uncached,
                    parallel,
                    |asset| crate::images::estimate_decoded_rgba_bytes(asset),
                    |asset| {
                        let _ = asset.cached_intrinsic_dims();
                    },
                );
            }
        }
        if let Some(ids) = replacements {
            return ids
                .iter()
                .map(|id| {
                    work.assets
                        .get(id)
                        .map(|asset| inspect(id, asset))
                        .ok_or_else(|| SessionError::AssetNotFound(id.0.clone()))
                })
                .collect();
        }
        Ok(work
            .assets
            .items
            .iter()
            .filter(|(id, _)| Some(*id) != unprinted_cover)
            .map(|(id, asset)| inspect(id, asset))
            .collect())
    }

    /// Stages a bulk illustration replacement batch from either one unopened ZIP archive or loose
    /// named files. Each row compares the lowest printed DPI across all books before and after
    /// replacement. The requested volume selects the gallery diagnostics returned on apply.
    pub fn stage_book_asset_batch(
        &mut self,
        payload: AssetBatchPayload,
        volume_id: Option<u32>,
    ) -> Result<AssetBatchStageReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("replace_book_asset")?;
            let project = self.project()?;
            let resolved_vol_id = volume_id
                .or_else(|| project.volumes.first().map(|v| v.id))
                .unwrap_or(1);
            if project.volume(resolved_vol_id).is_none() {
                return Err(SessionError::VolumeNotFound(resolved_vol_id));
            }

            struct CandidateInput {
                display_name: String,
                raw_basename: String,
                mime_hint: String,
                bytes: Vec<u8>,
                size_bytes: usize,
                too_large: bool,
                force_unreadable: bool,
                unsafe_basename: bool,
            }

            let mut source_zip_name: Option<String> = None;
            let mut candidates: Vec<CandidateInput> = Vec::new();

            match payload {
                AssetBatchPayload::Zip { filename, bytes } => {
                    source_zip_name = filename.map(|f| sanitize_display_filename(&f));
                    let extracted =
                        extract_asset_batch_zip(&bytes).map_err(SessionError::InvalidInput)?;
                    for entry in extracted {
                        candidates.push(CandidateInput {
                            display_name: entry.display_name,
                            raw_basename: entry.raw_basename,
                            mime_hint: String::new(),
                            bytes: entry.bytes,
                            size_bytes: entry.size_bytes,
                            too_large: entry.too_large,
                            force_unreadable: false,
                            unsafe_basename: entry.unsafe_basename,
                        });
                    }
                }
                AssetBatchPayload::Files(files) => {
                    let mut saw_zip = false;
                    let mut remaining = MAX_BATCH_INPUT_BYTES;
                    for file in files {
                        if is_ignored_os_metadata(&file.filename) {
                            continue;
                        }
                        let raw_base = basename_from_raw(&file.filename).to_string();
                        let display_name = sanitize_display_filename(&raw_base);
                        let observed_size = file.declared_size_bytes.unwrap_or(file.bytes.len());
                        if !file.bytes.is_empty() && looks_like_zip_signature(&file.bytes) {
                            if saw_zip {
                                // Second ZIP in a mixed pick becomes an Unreadable row.
                                candidates.push(CandidateInput {
                                    display_name,
                                    raw_basename: raw_base,
                                    mime_hint: String::new(),
                                    bytes: Vec::new(),
                                    size_bytes: observed_size,
                                    too_large: false,
                                    force_unreadable: true,
                                    unsafe_basename: false,
                                });
                                continue;
                            }
                            saw_zip = true;
                            source_zip_name = Some(display_name);
                            let extracted = extract_asset_batch_zip_with_limits(
                                &file.bytes,
                                MAX_IMAGE_ASSET_BYTES,
                                &mut remaining,
                            )
                            .map_err(SessionError::InvalidInput)?;
                            for entry in extracted {
                                candidates.push(CandidateInput {
                                    display_name: entry.display_name,
                                    raw_basename: entry.raw_basename,
                                    mime_hint: String::new(),
                                    bytes: entry.bytes,
                                    size_bytes: entry.size_bytes,
                                    too_large: entry.too_large,
                                    force_unreadable: false,
                                    unsafe_basename: entry.unsafe_basename,
                                });
                            }
                            continue;
                        }
                        let too_large = observed_size > MAX_IMAGE_ASSET_BYTES
                            || file.bytes.len() > MAX_IMAGE_ASSET_BYTES;
                        if !too_large {
                            charge_batch_bytes(&mut remaining, file.bytes.len())
                                .map_err(SessionError::InvalidInput)?;
                        }
                        let unsafe_basename = !is_safe_cross_os_basename(&raw_base);
                        candidates.push(CandidateInput {
                            display_name,
                            raw_basename: raw_base,
                            mime_hint: file.mime.unwrap_or_default(),
                            bytes: if too_large { Vec::new() } else { file.bytes },
                            size_bytes: observed_size,
                            too_large,
                            force_unreadable: false,
                            unsafe_basename,
                        });
                    }
                    if candidates.len() > MAX_BATCH_FILES {
                        return Err(SessionError::InvalidInput(format!(
                            "too many files in batch: {} files exceed the maximum of {MAX_BATCH_FILES} files",
                            candidates.len()
                        )));
                    }
                }
            }

            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;

            let (export_list, review_targets) = batch_export_names(work);
            let mut rank_by_id: HashMap<AssetId, usize> = HashMap::with_capacity(export_list.len());
            let mut export_by_id: HashMap<AssetId, String> =
                HashMap::with_capacity(export_list.len());
            let mut exact_lookup: HashMap<String, AssetId> =
                HashMap::with_capacity(export_list.len());
            let mut stem_lookup: HashMap<String, Vec<AssetId>> =
                HashMap::with_capacity(export_list.len());

            for (rank, (aid, export_name)) in export_list.into_iter().enumerate() {
                let lower = export_name.to_ascii_lowercase();
                let stem = lower
                    .rsplit_once('.')
                    .map(|(s, _)| s)
                    .unwrap_or(&lower)
                    .to_string();
                rank_by_id.insert(aid.clone(), rank);
                export_by_id.insert(aid.clone(), export_name);
                exact_lookup.insert(lower, aid.clone());
                stem_lookup.entry(stem).or_default().push(aid);
            }

            // Step 1: Resolve candidate matches by ASCII name / stem alone.
            enum NameMatch {
                Matched(AssetId),
                Ambiguous,
                Unmatched,
            }

            let mut name_matches: Vec<NameMatch> = Vec::with_capacity(candidates.len());
            let mut target_counts: HashMap<AssetId, usize> = HashMap::new();

            for cand in &candidates {
                if cand.force_unreadable {
                    name_matches.push(NameMatch::Unmatched);
                    continue;
                }
                if cand.unsafe_basename || !cand.raw_basename.is_ascii() {
                    name_matches.push(NameMatch::Unmatched);
                    continue;
                }
                let lower = cand.raw_basename.to_ascii_lowercase();
                if let Some(aid) = exact_lookup.get(&lower) {
                    *target_counts.entry(aid.clone()).or_default() += 1;
                    name_matches.push(NameMatch::Matched(aid.clone()));
                } else {
                    let stem = lower.rsplit_once('.').map(|(s, _)| s).unwrap_or(&lower);
                    match stem_lookup.get(stem) {
                        Some(ids) if ids.len() == 1 => {
                            let aid = &ids[0];
                            *target_counts.entry(aid.clone()).or_default() += 1;
                            name_matches.push(NameMatch::Matched(aid.clone()));
                        }
                        Some(ids) if ids.len() > 1 => {
                            name_matches.push(NameMatch::Ambiguous);
                        }
                        _ => name_matches.push(NameMatch::Unmatched),
                    }
                }
            }

            // Step 2: Evaluate each candidate in spec priority order (no decode for unmatched/ambiguous/too_large).
            struct PendingRow {
                sort_key: (u8, usize, usize),
                row: AssetBatchRow,
            }

            let mut pending_rows: Vec<PendingRow> = Vec::with_capacity(candidates.len());
            let mut staged_replacements: Vec<(usize, super::StagedBatchReplacement)> = Vec::new();
            let mut matched_count = 0usize;
            let mut unchanged_count = 0usize;
            let mut too_large_count = 0usize;
            let mut unreadable_count = 0usize;
            let mut ambiguous_count = 0usize;
            let mut unmatched_count = 0usize;

            for (orig_idx, (cand, name_match)) in
                candidates.into_iter().zip(name_matches).enumerate()
            {
                let make_row =
                    |status: AssetBatchRowStatus,
                     matched_asset_id: Option<AssetId>,
                     matched_export_name: Option<String>,
                     size_bytes: usize,
                     size_delta_bytes: i64| AssetBatchRow {
                        index: 0,
                        filename: cand.display_name.clone(),
                        raster_overflow: None,
                        status,
                        matched_asset_id,
                        matched_export_name,
                        review_target: false,
                        size_bytes,
                        size_delta_bytes,
                        width_px: None,
                        height_px: None,
                        dpi_before: None,
                        severity_before: None,
                        dpi_after: None,
                        severity_after: None,
                        mime: None,
                    };

                if cand.force_unreadable {
                    unreadable_count += 1;
                    pending_rows.push(PendingRow {
                        sort_key: (3, orig_idx, orig_idx),
                        row: make_row(
                            AssetBatchRowStatus::Unreadable,
                            None,
                            None,
                            cand.size_bytes,
                            0,
                        ),
                    });
                    continue;
                }

                let aid = match name_match {
                    NameMatch::Unmatched => {
                        unmatched_count += 1;
                        pending_rows.push(PendingRow {
                            sort_key: (5, orig_idx, orig_idx),
                            row: make_row(
                                AssetBatchRowStatus::Unmatched,
                                None,
                                None,
                                cand.size_bytes,
                                0,
                            ),
                        });
                        continue;
                    }
                    NameMatch::Ambiguous => {
                        ambiguous_count += 1;
                        pending_rows.push(PendingRow {
                            sort_key: (4, orig_idx, orig_idx),
                            row: make_row(
                                AssetBatchRowStatus::Ambiguous,
                                None,
                                None,
                                cand.size_bytes,
                                0,
                            ),
                        });
                        continue;
                    }
                    NameMatch::Matched(id) => {
                        if target_counts.get(&id).copied().unwrap_or(0) > 1 {
                            ambiguous_count += 1;
                            pending_rows.push(PendingRow {
                                sort_key: (4, orig_idx, orig_idx),
                                row: make_row(
                                    AssetBatchRowStatus::Ambiguous,
                                    Some(id.clone()),
                                    export_by_id.get(&id).cloned(),
                                    cand.size_bytes,
                                    0,
                                ),
                            });
                            continue;
                        }
                        id
                    }
                };

                let rank = rank_by_id.get(&aid).copied().unwrap_or(usize::MAX);
                let export_name = export_by_id.get(&aid).cloned();

                let admitted = if cand.too_large {
                    Err(crate::images::ImageRejection::TooLarge)
                } else {
                    validate_and_decode_image_asset(&cand.mime_hint, &cand.bytes)
                };
                let (canonical_mime, dims) = match admitted {
                    Ok(image) => image,
                    Err(error) => {
                        use crate::images::ImageRejection;
                        let (status, order) = match error {
                            ImageRejection::TooLarge | ImageRejection::PixelLimit(_) => {
                                too_large_count += 1;
                                (AssetBatchRowStatus::TooLarge, 2)
                            }
                            _ => {
                                unreadable_count += 1;
                                (AssetBatchRowStatus::Unreadable, 3)
                            }
                        };
                        let mut row = make_row(status, Some(aid), export_name, cand.size_bytes, 0);
                        if let ImageRejection::PixelLimit(limit) = error {
                            row.raster_overflow = Some(limit);
                        }
                        pending_rows.push(PendingRow {
                            sort_key: (order, rank, orig_idx),
                            row,
                        });
                        continue;
                    }
                };

                let Some(existing) = work.assets.get(&aid) else {
                    unmatched_count += 1;
                    pending_rows.push(PendingRow {
                        sort_key: (5, orig_idx, orig_idx),
                        row: make_row(
                            AssetBatchRowStatus::Unmatched,
                            None,
                            None,
                            cand.size_bytes,
                            0,
                        ),
                    });
                    continue;
                };

                if existing.mime == canonical_mime && existing.bytes == cand.bytes {
                    unchanged_count += 1;
                    let mut row = make_row(
                        AssetBatchRowStatus::Unchanged,
                        Some(aid),
                        export_name,
                        cand.bytes.len(),
                        0,
                    );
                    let px = dims.raster_px();
                    row.width_px = px.map(|(w, _)| w);
                    row.height_px = px.map(|(_, h)| h);
                    row.mime = Some(canonical_mime.to_string());
                    pending_rows.push(PendingRow {
                        sort_key: (1, rank, orig_idx),
                        row,
                    });
                    continue;
                }

                let new_len = cand.bytes.len();
                let size_delta = new_len as i64 - existing.bytes.len() as i64;
                let candidate_asset =
                    Asset::with_intrinsic_dims(canonical_mime.to_string(), cand.bytes, Ok(dims));
                matched_count += 1;

                let mut row = make_row(
                    AssetBatchRowStatus::Matched,
                    Some(aid.clone()),
                    export_name,
                    new_len,
                    size_delta,
                );
                row.review_target = review_targets.contains(&aid);
                let px = dims.raster_px();
                row.width_px = px.map(|(w, _)| w);
                row.height_px = px.map(|(_, h)| h);
                row.mime = Some(canonical_mime.to_string());

                staged_replacements.push((
                    rank,
                    super::StagedBatchReplacement::new(work, aid, candidate_asset, existing),
                ));
                pending_rows.push(PendingRow {
                    sort_key: (0, rank, orig_idx),
                    row,
                });
            }

            pending_rows.sort_by_key(|p| p.sort_key);
            staged_replacements.sort_by_key(|(rank, _)| *rank);

            let total_files = pending_rows.len();
            let mut unmatched_kept = 0usize;
            let mut rows = Vec::with_capacity(pending_rows.len());
            for item in pending_rows {
                if item.row.status == AssetBatchRowStatus::Unmatched {
                    if unmatched_kept >= MAX_BATCH_UNMATCHED_ROWS {
                        continue;
                    }
                    unmatched_kept += 1;
                }
                let mut row = item.row;
                row.index = rows.len();
                rows.push(row);
            }
            let staged: HashMap<&AssetId, &Asset> = (staged_replacements.iter())
                .map(|(_, r)| (&r.asset_id, &r.asset))
                .collect();
            let mut matches: Vec<&mut AssetBatchRow> = (rows.iter_mut())
                .filter(|row| {
                    matches!(
                        row.status,
                        AssetBatchRowStatus::Matched | AssetBatchRowStatus::Unchanged
                    )
                })
                .collect();
            let targets = matches.iter().map(|row| {
                let id = row.matched_asset_id.as_ref().expect("a match has one");
                BatchTarget {
                    id,
                    replacement: staged.get(id).copied(),
                    selected: true,
                }
            });
            let measured = measure_batch_dpi(project, work, targets)?;
            for (row, dpi) in matches.iter_mut().zip(measured) {
                (row.dpi_before, row.severity_before) = (dpi.dpi_before, dpi.severity_before);
                (row.dpi_after, row.severity_after) = (dpi.dpi_after, dpi.severity_after);
            }
            let unmatched_omitted = unmatched_count.saturating_sub(unmatched_kept);
            let state_version = self.state_version;
            self.next_batch_seq = self.next_batch_seq.wrapping_add(1).max(1);
            let batch_id = format!("batch-{}", self.next_batch_seq);

            // Enforce staged batch memory cap (MAX_BATCH_INPUT_BYTES) before storing.
            let staged_bytes: usize = staged_replacements
                .iter()
                .map(|(_, r)| r.asset.bytes.len())
                .sum();
            if staged_bytes > MAX_BATCH_INPUT_BYTES {
                return Err(SessionError::InvalidInput(format!(
                    "staged illustration batch exceeds maximum size limit of {} MiB",
                    MAX_BATCH_INPUT_BYTES / (1024 * 1024)
                )));
            }

            let impact = self.replacement_impact(staged_replacements.iter().map(|(_, r)| r))?;
            // Replace any prior staged batch so at most one lives in session memory (L8).
            self.staged_asset_batch = Some(super::StagedAssetBatch {
                batch_id: batch_id.clone(),
                volume_id: resolved_vol_id,
                state_version,
                replacements: staged_replacements.into_iter().map(|(_, r)| r).collect(),
            });

            Ok(AssetBatchStageReport {
                batch_id,
                volume_id: resolved_vol_id,
                state_version,
                source_zip_name,
                total_files,
                matched_count,
                unchanged_count,
                too_large_count,
                unreadable_count,
                ambiguous_count,
                unmatched_count,
                unmatched_omitted,
                project_headroom_bytes: impact.before.archive_left,
                projected_delta_bytes: impact.projected_delta_bytes(),
                over_limit_bytes: impact.over_limit_bytes(),
                rows,
            })
        })();
        self.record_result("stage_book_asset_batch", &sw, res, |r| {
            format!(
                "batch={} total={} matched={} unchanged={} unmatched={}",
                r.batch_id, r.total_files, r.matched_count, r.unchanged_count, r.unmatched_count
            )
        })
    }

    /// Discards the currently staged bulk illustration replacement batch (if any), freeing its
    /// memory immediately (`L8`). Returns `true` if a staged batch was dropped.
    pub fn discard_book_asset_batch(&mut self, batch_id: Option<&str>) -> bool {
        let matches = match (&self.staged_asset_batch, batch_id) {
            (Some(b), Some(id)) => b.batch_id == id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches {
            self.staged_asset_batch = None;
            true
        } else {
            false
        }
    }
}

/// Collects each image's source caption for `target_vol`, preferring occurrences inside
/// `target_vol` (including explicit `None` when the image appears uncaptioned there so inspection
/// agrees with compiled `image_warnings`) and falling back to other volumes only for images that
/// do not appear in `target_vol` at all.
fn collect_volume_source_captions(
    work: &crate::model::Work,
    target_vol: Option<&crate::model::PhysicalBook>,
    node_map: &std::collections::HashMap<NodeId, &crate::model::LiteraryNode>,
) -> BTreeMap<AssetId, Option<String>> {
    let mut source_captions = BTreeMap::new();
    if let Some(vol) = target_vol {
        let expanded = crate::model::Work::expand_node_ids_with_map(&vol.node_ids, node_map)
            .unwrap_or_else(|_| vol.node_ids.clone());
        for nid in expanded {
            if let Some(&node) = node_map.get(&nid) {
                collect_source_captions(&node.blocks, &mut source_captions);
            }
        }
    }
    let mut fallback_captions = BTreeMap::new();
    for node in work.reading_order_nodes() {
        collect_source_captions(&node.blocks, &mut fallback_captions);
    }
    for (asset_id, caption) in fallback_captions {
        source_captions.entry(asset_id).or_insert(caption);
    }
    source_captions
}

/// Whether the book's body is one chapter that is long or reads as several labelled chapters.
fn single_chapter_split_hint(leaves: &[&LiteraryNode], own_words: &HashMap<NodeId, usize>) -> bool {
    let mut chapters = leaves.iter().filter(|node| node.kind == NodeKind::Chapter);
    let (Some(chapter), None) = (chapters.next(), chapters.next()) else {
        return false;
    };
    own_words.get(&chapter.id).copied().unwrap_or(0) >= SINGLE_CHAPTER_SPLIT_HINT_MIN_WORDS
        || holds_labelled_chapters(chapter)
}

/// Each split chapter followed by the chapters cut from it, as they stand in `nodes`.
fn split_facts(
    hosts: &[(NodeId, Vec<NodeId>)],
    nodes: &HashMap<NodeId, &LiteraryNode>,
) -> Vec<SplitChapterFact> {
    let fact = |id: NodeId, created: bool| {
        let node = nodes[&id];
        SplitChapterFact {
            node_id: id,
            title: node.title.clone(),
            words: node.own_word_count(),
            blocks: node.blocks.len(),
            created,
        }
    };
    hosts
        .iter()
        .flat_map(|(host, guests)| {
            std::iter::once(fact(*host, false)).chain(guests.iter().map(|&guest| fact(guest, true)))
        })
        .collect()
}

fn split_error(error: SplitError) -> SessionError {
    match error {
        SplitError::NodeNotFound(id) => SessionError::NodeNotFound(id.0),
        SplitError::Invalid(message) => SessionError::InvalidInput(message),
        SplitError::Pattern(error) => error.into(),
        SplitError::OutOfRange(range) => SessionError::OutOfRange(range),
        SplitError::Rejected { reason, message } => SessionError::Rejected { reason, message },
    }
}

/// The largest node ID any physical book's settings name, live or not.
fn max_volume_node_ref(volumes: &[PhysicalBook]) -> u32 {
    volumes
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
        .unwrap_or(0)
}

/// Archive bytes a split adds: each new chapter's shell and listing in the books that hold its
/// source, the notes lifted out of consumed titles, and renamed titles, less the consumed blocks.
fn split_archive_growth(delta: &SplitLiteraryDelta, volumes: &[PhysicalBook]) -> i64 {
    let mut listed: HashMap<NodeId, i64> = HashMap::new();
    for id in volumes.iter().flat_map(|v| &v.node_ids) {
        *listed.entry(*id).or_default() += 1;
    }
    let mut growth = 0i64;
    for host in &delta.seams.hosts {
        let listings = listed.get(&host.host).copied().unwrap_or(0);
        if let Some(retitle) = &host.retitle {
            growth += json_bytes(&retitle.separated_title) - json_bytes(&retitle.joined_title)
                + retitle
                    .separated_head
                    .as_ref()
                    .map_or(0, |b| json_bytes(b) + 1)
                - json_bytes(&retitle.joined_head)
                - 1;
        }
        for seam in &host.seams {
            let shell = LiteraryNode {
                id: seam.guest,
                kind: seam.guest_kind,
                title: seam.guest_title.clone(),
                blocks: Vec::new(),
                children: Vec::new(),
            };
            // The guest's blocks leave the host's list and lose the comma that joined them to it.
            growth += json_bytes(&shell) + 1 + listings * (json_bytes(&seam.guest) + 1) - 1;
            growth += seam.prefix.iter().map(|b| json_bytes(b) + 1).sum::<i64>();
            growth -= seam
                .separator
                .iter()
                .map(|b| json_bytes(b) + 1)
                .sum::<i64>();
        }
    }
    growth
}
