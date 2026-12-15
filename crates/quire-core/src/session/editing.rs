use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::batch_zip::{
    MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES, MAX_BATCH_UNMATCHED_ROWS, basename_from_raw,
    extract_asset_batch_zip, is_ignored_os_metadata, is_safe_cross_os_basename,
    looks_like_zip_signature, sanitize_display_filename,
};
use crate::diagnostics::{StructuredWarning, WarningDetail, analyze_pdf_document};
use crate::edit::{
    BlockAlignPatch, ChapterView, EditBlockError, EditBlockResult, ReadChapterOptions,
    ReplaceOptions, ReplaceReport, SampleWindow, SmartTypographyOptions, TextFormat,
    TypographyCleanReport, apply_smart_typography, delete_blocks, detect_boilerplate,
    edit_block_text_with_detail, read_chapter_with, replace_text_with_archive_overhead,
};
use crate::error::{ErrorReason, RangeUnit, SessionError};
use crate::images::{
    AssetBatchApplyReport, AssetBatchPayload, AssetBatchRow, AssetBatchRowStatus,
    AssetBatchStageReport, ImageDiagnostic, MAX_IMAGE_ASSET_BYTES,
    collect_image_occurrences_with_title, collect_image_usages, collect_source_captions,
    compute_book_asset_export_names, inspect_image_with_occurrences,
    inspect_image_with_occurrences_for_volume, inspect_layout_artwork,
    validate_and_decode_image_asset,
};
use crate::impose::{PageSource, book_print_preflight, plan_signatures_for_document};
use crate::model::{
    AddedPagePosition, Asset, AssetId, ContractBounds, ImageSpec, ImageSpecPatch, LayoutSpec,
    MAX_OCCURRENCE_CAPTION_OVERRIDES, NodeId, NodeKind, PageDirection, ProjectSource,
    QUIRE_VERSION, SourceKind, SourceWritingMode, TextDirection, Work, bounds::BOUNDS,
    is_cjk_traditionally_vertical_language, is_rtl_language,
};
use crate::structure::{
    PhysicalSplitSpec, SplitPreviewReport, VolumeEstimate,
    auto_split_physical_books_with_exclusions, build_book_pages_sequence,
    build_compiled_toc_preview, estimate_volume_pagination, group_literary_nodes,
    merge_literary_with_previous, preceding_leaf_sibling_id,
    preview_auto_splits_from_table_with_exclusions,
    preview_explicit_splits_from_table_with_exclusions,
    set_physical_splits_with_pattern_and_exclusions, split_literary_at_heading_with_kind,
    summarize_volumes, unassigned_non_boilerplate_nodes_excluding, ungroup_literary_node,
    update_node_metadata,
};
use crate::trace::Stopwatch;
use crate::typeset::{
    effective_chapter_break_space_mm, resolve_end_page_lines_for_work, resolve_title_page_lines,
};

use super::{
    HistoryScope, LiteraryMergeReport, LiterarySplitReport, MAX_READ_CHAPTER_BLOCKS, QuireSession,
    StructureReport, TreeSnapshot, VolumeSettingsView, prune_occurrence_caption_overrides_for_node,
    remap_keep_with_next_after_delete, remap_occurrence_caption_overrides_after_delete,
    summarize_siblings,
};

/// Cache effects are deferred until the full node edit, including its printed lines, validates.
enum ExclusionChange {
    AllBooks,
    Book {
        id: u32,
        continuations: Vec<(u32, BTreeSet<NodeId>)>,
    },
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
        let any_vol_is_ltr_cjk = project.volumes.iter().any(|v| {
            v.layout.page_direction == PageDirection::Ltr
                && v.layout.text_direction == TextDirection::Ltr
        });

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
                    total_words: 0,
                    asset_count: 0,
                    asset_bytes: pdf.bytes.len(),
                    loaded_font_families: self.fonts.families(),
                    undo_depth: self.undo_stack.len(),
                    redo_depth: self.redo_stack.len(),
                    undo_scope: self.undo_stack.back().map(|e| e.snap.scope.clone()),
                    redo_scope: self.redo_stack.back().map(|e| e.snap.scope.clone()),
                    volumes: summarize_volumes(project),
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

                let unassigned =
                    unassigned_non_boilerplate_nodes_excluding(project, &self.exclusions.ids);
                if !unassigned.is_empty() {
                    structured_warnings.push(StructuredWarning::unassigned_chapters(
                        unassigned.len(),
                        &unassigned,
                    ));
                }

                let eff_lang = work.effective_language().unwrap_or("");
                if is_rtl_language(eff_lang) {
                    for vol in &project.volumes {
                        if vol.layout.text_direction == TextDirection::Ltr
                            || vol.layout.page_direction == PageDirection::Ltr
                        {
                            structured_warnings.push(
                                StructuredWarning::book_rtl_direction_mismatch(
                                    eff_lang.to_string(),
                                    vol.id,
                                    vol.layout.text_direction == TextDirection::Rtl,
                                    vol.layout.page_direction == PageDirection::Rtl,
                                ),
                            );
                        }
                    }
                }
                if is_cjk_traditionally_vertical_language(eff_lang)
                    && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
                    && work.source_page_direction.is_none()
                    && any_vol_is_ltr_cjk
                {
                    structured_warnings.push(StructuredWarning::book_cjk_default_ltr(
                        eff_lang.to_string(),
                    ));
                }

                let structured_import_warnings: Vec<StructuredWarning> = work
                    .structured_import_warnings
                    .iter()
                    .filter(|w| {
                        !(matches!(w.detail, Some(WarningDetail::BookCjkDefaultLtr { .. }))
                            && !any_vol_is_ltr_cjk)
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

                let resolved_titles = work.resolved_titles();
                let node_map = work.node_map();
                let mut owner_volumes: HashMap<NodeId, u32> = HashMap::new();
                for v in &project.volumes {
                    let expanded = Work::expand_node_ids_with_map(&v.node_ids, &node_map)
                        .unwrap_or_else(|_| v.node_ids.clone());
                    for id in expanded {
                        owner_volumes.entry(id).or_insert(v.id);
                    }
                }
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
                    chapter_count: work.chapter_nodes().len(),
                    total_words: work.total_words(),
                    asset_count: work.assets.len(),
                    asset_bytes: work.assets.total_bytes(),
                    loaded_font_families: self.fonts.families(),
                    undo_depth: self.undo_stack.len(),
                    redo_depth: self.redo_stack.len(),
                    undo_scope: self.undo_stack.back().map(|e| e.snap.scope.clone()),
                    redo_scope: self.redo_stack.back().map(|e| e.snap.scope.clone()),
                    volumes: summarize_volumes(project),
                    boilerplate_candidates: detect_boilerplate(work),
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
                        &project.image_overrides,
                    ),
                    structure_decision: work.structure_decision.as_deref().cloned(),
                    state_version: self.state_version,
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
                let artwork_diagnostics =
                    inspect_layout_artwork(work, &project.custom_assets, vol, &nodes, &continued);
                let (page_basis, toc_preview, est_positions) = match compiled {
                    Some(c) => (
                        c.diagnostics.total_pages,
                        build_compiled_toc_preview(work, vol, &c.diagnostics, &continued),
                        None,
                    ),
                    None => {
                        let est = estimate_volume_pagination(work, vol, 1.0, &continued);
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
                    ),
                    artwork_diagnostics,
                    toc_preview,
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
        let (imposition_summary, structured_warnings) = book_print_preflight(
            page_basis,
            &vol.imposition,
            vol.paper_caliper_mm,
            active_plan,
            print_source,
        );
        let warnings = structured_warnings
            .iter()
            .map(|w| w.message.clone())
            .collect();
        let title_page_lines = project
            .work()
            .map(|work| resolve_title_page_lines(work, vol));
        let end_page_lines = project
            .work()
            .map(|work| resolve_end_page_lines_for_work(work, vol));
        let default_chapter_label = crate::model::ChapterLabelWord::for_language(
            project.work().and_then(|work| work.effective_language()),
        );
        let book_pages = project.work().map_or_else(Vec::new, |work| {
            build_book_pages_sequence(
                work,
                vol,
                &continued_containers,
                active_plan,
                compiled.map(|c| &c.diagnostics),
                est_positions.as_ref(),
                page_basis,
            )
        });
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
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
            artwork_diagnostics,
            toc_preview,
            bounds: ContractBounds::current(),
            effective_chapter_break_space_mm: effective_chapter_break_space_mm(&vol.layout),
            title_page_lines,
            end_page_lines,
            default_chapter_label,
            book_pages,
            state_version: self.state_version,
        })
    }

    /// A group edit can make a generated line too long. Restore the same snapshot
    /// as Undo before exposing a failed edit to history or the compiled cache.
    fn refresh_group_subtitles(
        &mut self,
        snapshot: &mut Option<super::ProjectSnapshot>,
    ) -> Result<(), SessionError> {
        if let Err(error) = self.project_mut()?.refresh_book_subtitles() {
            if let Some(previous) = snapshot.take() {
                self.apply_snapshot_to_project(previous)?;
            }
            return Err(error.into());
        }
        Ok(())
    }

    pub fn group_literary(
        &mut self,
        kind: NodeKind,
        title: String,
        member_ids: &[NodeId],
    ) -> Result<NodeId, SessionError> {
        let sw = Stopwatch::start();
        let count = member_ids.len();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("group_literary")?;
            if member_ids.is_empty() {
                return Err(SessionError::InvalidInput(
                    "member_ids must not be empty".into(),
                ));
            }
            snap = self.capture_full_snapshot("group_literary");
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
            let id = group_literary_nodes(work, kind, title, member_ids)
                .map_err(SessionError::InvalidInput)?;
            self.refresh_group_subtitles(&mut snap)?;
            self.invalidate_compiled_all();
            Ok(id)
        })();
        if let Ok(id) = &res
            && let Some(mut s) = snap
        {
            s.scope = HistoryScope::nodes(vec![*id]);
            self.push_snapshot(s);
        }
        self.record_result("group_literary", &sw, res, |id| {
            format!("grouped {count} nodes into node {}", id.0)
        })
    }

    pub fn ungroup_literary(&mut self, container_id: NodeId) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("ungroup_literary")?;
            if self
                .project()?
                .work()
                .and_then(|w| w.find_node(container_id))
                .is_none()
            {
                return Err(SessionError::NodeNotFound(container_id.0));
            }
            snap = self.capture_full_snapshot("ungroup_literary");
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
            }
            prune_occurrence_caption_overrides_for_node(&mut project.image_overrides, container_id);
            self.refresh_group_subtitles(&mut snap)?;
            self.invalidate_compiled_all();
            Ok(restored)
        })();
        if res.is_ok()
            && let Some(mut s) = snap
        {
            s.scope = HistoryScope::nodes(vec![container_id]);
            self.push_snapshot(s);
        }
        self.record_result("ungroup_literary", &sw, res, |n| {
            format!("ungrouped node {} ({n} children restored)", container_id.0)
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
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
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
            snap = if exclusion_only {
                self.capture_meta_snapshot("set_node_excluded")
            } else {
                self.capture_node_snapshot("update_node", node_id)
            };
            let work = self
                .project_mut()?
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("update_node"))?;
            metadata_changed = update_node_metadata(work, node_id, title, kind)
                .map_err(SessionError::InvalidInput)?;
            if let Some(excluded) = excluded {
                exclusion_change = self.set_exclusion_in_place(node_id, excluded)?;
            }
            if !metadata_changed && exclusion_change.is_none() {
                return Ok(());
            }
            self.project_mut()?.refresh_book_subtitles()?;
            if metadata_changed
                && let Some(k) = kind
                && !matches!(k, NodeKind::Part | NodeKind::Volume | NodeKind::Book)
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
            if !metadata_changed
                && let Some(ExclusionChange::Book { id, continuations }) = &exclusion_change
            {
                self.invalidate_compiled_volume(*id);
                // A neighbour can now open a group that used to start in the edited book.
                self.evict_changed_continuations(continuations);
            } else {
                self.invalidate_compiled_all();
            }
            Ok(())
        })();
        if let Some(mut s) = snap {
            if res.is_ok() && (metadata_changed || exclusion_change.is_some()) {
                if metadata_changed {
                    s.scope = s.scope.in_place(Vec::new());
                } else if !exclusion_only {
                    // Title and kind matched the node already, so only the exclusion changed.
                    s.action = "set_node_excluded".into();
                    s.scope = HistoryScope::default();
                    s.tree = TreeSnapshot::Unchanged;
                }
                self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
            } else if res.is_err() {
                // New membership can change a generated subtitle as well as the node itself.
                self.exclusions = prev_excluded;
                self.merged_heading_kinds = prev_merged_kinds;
                let _ = self.apply_snapshot_to_project(s);
            }
        }
        self.record_result("update_node", &sw, res, |()| match excluded {
            Some(true) => format!("updated node {} (excluded)", node_id.0),
            Some(false) => format!("updated node {} (included)", node_id.0),
            None => format!("updated node {}", node_id.0),
        })
    }

    /// Sets the print exclusion of node `node_id` within the caller's undo transaction.
    /// Uses the canonical document reading order in `project.work`, preserves every
    /// physical volume's settings, and refuses to empty a book by excluding its last chapter.
    /// Returns the affected books, or None when the requested state is already set.
    fn set_exclusion_in_place(
        &mut self,
        node_id: NodeId,
        excluded: bool,
    ) -> Result<Option<ExclusionChange>, SessionError> {
        let anchor = self.exclusions.anchors.get(&node_id).copied();
        let was_excluded = self.exclusions.ids.contains(&node_id);
        let project = self.project_mut()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("update_node"))?;
        let node_map = work.node_map();
        let Some(&target) = node_map.get(&node_id) else {
            return Err(SessionError::NodeNotFound(node_id.0));
        };
        if target.blocks.is_empty() && !target.children.is_empty() {
            return Err(SessionError::InvalidInput(format!(
                "node {} is an empty container; set exclusion on individual content nodes",
                node_id.0
            )));
        }

        let all_leaves: Vec<NodeId> = work
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .collect();
        let order_pos: HashMap<NodeId, usize> = all_leaves
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        let Some(&target_pos) = order_pos.get(&node_id) else {
            return Err(SessionError::NodeNotFound(node_id.0));
        };

        // Expand every volume's node_ids to canonical leaf lists in O(N) total using `node_map`.
        let mut vol_leaves: Vec<Vec<NodeId>> = Vec::with_capacity(project.volumes.len());
        for vol in &project.volumes {
            let expanded = crate::model::Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                .map_err(SessionError::InvalidInput)?;
            vol_leaves.push(expanded);
        }
        let owner = vol_leaves.iter().enumerate().find_map(|(book, ids)| {
            ids.iter()
                .position(|&id| id == node_id)
                .map(|at| (book, at))
        });
        if owner.is_none() && excluded && !was_excluded {
            // Marking a split gap as intentional clears a project-wide
            // omission warning even though no book's page list changes.
            self.exclusions.exclude(node_id, None);
            return Ok(Some(ExclusionChange::AllBooks));
        }
        if owner.is_some() != excluded {
            return Ok(None);
        }
        let continuations = Self::continuation_snapshot(project);

        let id = if let Some((v_idx, at)) = owner {
            let siblings = &mut vol_leaves[v_idx];
            let vol = &mut project.volumes[v_idx];
            // Removing a book also discards its inserts and settings. Only
            // an explicit change to the physical splits should do that.
            if siblings.len() == 1 {
                return Err(SessionError::Rejected {
                    reason: ErrorReason::WouldEmptyBook,
                    message: format!(
                        "cannot exclude the only printed chapter in book {}. Include another chapter or revise the book splits first.",
                        vol.id
                    ),
                });
            }
            siblings.remove(at);
            let anchor = siblings.get(at).or_else(|| siblings.last()).copied();
            vol.node_ids = std::mem::take(siblings);
            let id = vol.id;
            self.exclusions.exclude(node_id, anchor);
            id
        } else {
            if project.volumes.is_empty() {
                return Err(SessionError::InvalidInput(
                    "no physical volumes available to include chapter".into(),
                ));
            }
            // A later split may have moved the anchor beyond the two books bordering
            // this gap. Without a usable anchor keep the original preceding-book rule.
            let before = vol_leaves
                .iter()
                .rposition(|ids| {
                    ids.iter()
                        .any(|id| order_pos.get(id).is_some_and(|&pos| pos < target_pos))
                })
                .unwrap_or(0);
            let after = vol_leaves
                .iter()
                .position(|ids| {
                    ids.iter()
                        .any(|id| order_pos.get(id).is_some_and(|&pos| pos > target_pos))
                })
                .unwrap_or(vol_leaves.len() - 1);
            let dest_idx = anchor
                .and_then(|id| vol_leaves.iter().position(|ids| ids.contains(&id)))
                .filter(|idx| (before..=after).contains(idx))
                .unwrap_or(before);
            let mut next_ids = std::mem::take(&mut vol_leaves[dest_idx]);
            next_ids.push(node_id);
            next_ids.sort_by_key(|id| order_pos.get(id).copied().unwrap_or(usize::MAX));
            next_ids.dedup();
            let vol = &mut project.volumes[dest_idx];
            vol.node_ids = next_ids;
            let id = vol.id;
            self.exclusions.remove(&node_id);
            if !was_excluded {
                // Assigning a previously unclaimed chapter resolves the
                // omission in the diagnostics of every book.
                return Ok(Some(ExclusionChange::AllBooks));
            }
            id
        };
        Ok(Some(ExclusionChange::Book { id, continuations }))
    }

    /// Merges a leaf chapter onto the end of its immediately preceding leaf sibling (`DA-09`),
    /// keeping physical book split ranges, `keep_with_next_blocks`, and per-occurrence image
    /// caption overrides valid with single-step Undo/Redo.
    pub fn merge_literary_with_previous(
        &mut self,
        node_id: NodeId,
    ) -> Result<LiteraryMergeReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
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
                    let node_map = work.node_map();
                    let mut owner_volumes: HashMap<NodeId, u32> = HashMap::new();
                    for v in &project.volumes {
                        let expanded = Work::expand_node_ids_with_map(&v.node_ids, &node_map)
                            .unwrap_or_else(|_| v.node_ids.clone());
                        for id in expanded {
                            owner_volumes.entry(id).or_insert(v.id);
                        }
                    }
                    let node_vol = owner_volumes.get(&node_id).copied();
                    let prev_vol = owner_volumes.get(&prev_id).copied();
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
            snap = self.capture_full_snapshot("merge_literary_with_previous");
            let project = self.project_mut()?;
            let work = project.work_mut().ok_or(SessionError::UnsupportedForPdf(
                "merge_literary_with_previous",
            ))?;
            let delta =
                merge_literary_with_previous(work, node_id).map_err(SessionError::InvalidInput)?;
            let target_id = delta.target_node_id;

            for vol in &mut project.volumes {
                vol.node_ids.retain(|&id| id != node_id);
                if let Some(moved_kwn) = vol.layout.keep_with_next_blocks.remove(&node_id) {
                    let target_set = vol
                        .layout
                        .keep_with_next_blocks
                        .entry(target_id)
                        .or_default();
                    for idx in moved_kwn {
                        target_set.insert(idx.saturating_add(delta.block_shift));
                    }
                }
                vol.layout.chapter_overrides.remove(&node_id);
                vol.layout.divider_page_assets.remove(&node_id);
                vol.layout.divider_page_framings.remove(&node_id);
                vol.layout.added_pages.retain(|p| {
                    !matches!(
                        p.position,
                        AddedPagePosition::AfterDivider { node_id: nid } if nid == node_id
                    )
                });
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

            // Shift per-occurrence image caption override keys from `node_id` onto `target_id`.
            for spec in project.image_overrides.values_mut() {
                if spec.occurrence_caption_overrides.is_empty() {
                    continue;
                }
                let mut next = BTreeMap::new();
                for (key, val) in std::mem::take(&mut spec.occurrence_caption_overrides) {
                    if let Some((nid, mut path)) = ImageSpec::parse_occurrence_key(&key)
                        && nid == node_id
                    {
                        if let Some(first) = path.first_mut() {
                            *first = first.saturating_add(delta.block_shift);
                        }
                        next.insert(ImageSpec::occurrence_key_path(target_id, &path), val);
                    } else {
                        next.insert(key, val);
                    }
                }
                spec.occurrence_caption_overrides = next;
            }

            self.refresh_group_subtitles(&mut snap)?;
            self.exclusions.remove(&node_id);
            self.exclusions.redirect_anchor(node_id, Some(target_id));
            if !self.merged_heading_kinds.is_empty() || delta.heading_block_index.is_some() {
                let mut next_kinds = BTreeMap::new();
                for ((nid, idx), kind) in std::mem::take(&mut self.merged_heading_kinds) {
                    if nid == node_id {
                        next_kinds.insert((target_id, idx.saturating_add(delta.block_shift)), kind);
                    } else {
                        next_kinds.insert((nid, idx), kind);
                    }
                }
                if let Some(heading_idx) = delta.heading_block_index {
                    next_kinds.insert((target_id, heading_idx), delta.merged_kind);
                }
                self.merged_heading_kinds = next_kinds;
            }

            self.invalidate_compiled_all();
            Ok(LiteraryMergeReport {
                merged_node_id: node_id,
                target_node_id: target_id,
                removed_volume_id,
            })
        })();
        if let Ok(rep) = &res
            && let Some(mut s) = snap
        {
            s.scope = HistoryScope::nodes(vec![rep.target_node_id, rep.merged_node_id]);
            self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
        }
        self.record_result("merge_literary_with_previous", &sw, res, |rep| {
            format!(
                "merged node {} into node {}",
                rep.merged_node_id.0, rep.target_node_id.0
            )
        })
    }

    /// Splits a leaf chapter at an existing `Block::Heading` (`block_index`) into two sibling
    /// chapters (`DA-09`), updating physical book membership, `keep_with_next_blocks`, and
    /// per-occurrence image caption overrides with single-step Undo/Redo.
    pub fn split_literary_at_heading(
        &mut self,
        node_id: NodeId,
        block_index: usize,
    ) -> Result<LiterarySplitReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
        let recorded_kind = self
            .merged_heading_kinds
            .get(&(node_id, block_index))
            .copied();
        let res = (|| {
            self.require_editable_work("split_literary_at_heading")?;
            if self
                .project()?
                .work()
                .and_then(|w| w.find_node(node_id))
                .is_none()
            {
                return Err(SessionError::NodeNotFound(node_id.0));
            }
            snap = self.capture_full_snapshot("split_literary_at_heading");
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
                .ok_or(SessionError::UnsupportedForPdf("split_literary_at_heading"))?;
            let prev_next_node_id = work.next_node_id;
            if max_vol_ref > 0 {
                work.next_node_id = Some(
                    work.next_node_id
                        .unwrap_or(0)
                        .max(max_vol_ref.saturating_add(1)),
                );
            }
            let delta = match split_literary_at_heading_with_kind(
                work,
                node_id,
                block_index,
                recorded_kind,
            ) {
                Ok(d) => d,
                Err(msg) => {
                    work.next_node_id = prev_next_node_id;
                    return Err(SessionError::InvalidInput(msg));
                }
            };
            let new_id = delta.created_node_id;

            for vol in &mut project.volumes {
                if let Some(pos) = vol.node_ids.iter().position(|&id| id == node_id) {
                    vol.node_ids.insert(pos + 1, new_id);
                }
                if let Some(existing) = vol.layout.keep_with_next_blocks.remove(&node_id) {
                    let mut left = std::collections::BTreeSet::new();
                    let mut right = std::collections::BTreeSet::new();
                    for idx in existing {
                        if idx < block_index {
                            left.insert(idx);
                        } else if idx > block_index {
                            right.insert(idx - block_index - 1 + delta.footnote_prefix_blocks);
                        }
                    }
                    if !left.is_empty() {
                        vol.layout.keep_with_next_blocks.insert(node_id, left);
                    }
                    if !right.is_empty() {
                        vol.layout.keep_with_next_blocks.insert(new_id, right);
                    }
                }
            }

            for spec in project.image_overrides.values_mut() {
                if spec.occurrence_caption_overrides.is_empty() {
                    continue;
                }
                let mut next = BTreeMap::new();
                for (key, val) in std::mem::take(&mut spec.occurrence_caption_overrides) {
                    if let Some((nid, mut path)) = ImageSpec::parse_occurrence_key(&key)
                        && nid == node_id
                        && let Some(first) = path.first_mut()
                    {
                        if *first < block_index {
                            next.insert(key, val);
                        } else if *first > block_index {
                            *first = *first - block_index - 1 + delta.footnote_prefix_blocks;
                            next.insert(ImageSpec::occurrence_key_path(new_id, &path), val);
                        }
                    } else {
                        next.insert(key, val);
                    }
                }
                spec.occurrence_caption_overrides = next;
            }

            self.refresh_group_subtitles(&mut snap)?;
            if self.exclusions.ids.contains(&node_id) {
                let anchor = self.exclusions.anchors.get(&node_id).copied();
                self.exclusions.exclude(new_id, anchor);
            }
            if !self.merged_heading_kinds.is_empty() {
                let mut next_kinds = BTreeMap::new();
                for ((nid, idx), kind) in std::mem::take(&mut self.merged_heading_kinds) {
                    if nid != node_id || idx < block_index {
                        next_kinds.insert((nid, idx), kind);
                    } else if idx > block_index {
                        next_kinds.insert(
                            (new_id, idx - block_index - 1 + delta.footnote_prefix_blocks),
                            kind,
                        );
                    }
                }
                self.merged_heading_kinds = next_kinds;
            }

            self.invalidate_compiled_all();
            Ok(LiterarySplitReport {
                original_node_id: node_id,
                created_node_id: new_id,
                title: delta.title,
            })
        })();
        if let Ok(rep) = &res
            && let Some(mut s) = snap
        {
            s.scope = HistoryScope::nodes(vec![rep.original_node_id, rep.created_node_id]);
            self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
        }
        self.record_result("split_literary_at_heading", &sw, res, |rep| {
            format!(
                "split node {} at block {} into node {}",
                rep.original_node_id.0, block_index, rep.created_node_id.0
            )
        })
    }

    pub fn set_physical_splits(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        self.set_physical_splits_with_options(specs, None, None)
    }

    pub fn set_physical_splits_with_options(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
        subtitle_pattern: Option<&str>,
        expected_state_version: Option<u64>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            self.check_expected_state_version(expected_state_version)?;
            let project = self.project_mut()?;
            let before_vols = project.volumes.clone();
            let before_images = project.image_overrides.clone();
            let out = set_physical_splits_with_pattern_and_exclusions(
                project,
                specs,
                subtitle_pattern,
                &prev_excluded.ids,
            )
            .map_err(SessionError::InvalidInput)?;
            if !prev_excluded.ids.is_empty() {
                let assigned = project
                    .volumes
                    .iter()
                    .flat_map(|v| v.node_ids.iter().copied())
                    .collect();
                self.exclusions.retain_unassigned(&assigned);
            }
            changed = self.project()?.volumes != before_vols || self.exclusions != prev_excluded;
            if changed {
                snap = Some(super::ProjectSnapshot {
                    action: "set_physical_splits".into(),
                    scope: HistoryScope::default(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: before_vols,
                    image_overrides: before_images,
                    work_meta: None,
                    asset_delta: super::AssetDeltaSnapshot::default(),
                    replaced_asset_ids_delta: Vec::new(),
                });
                self.invalidate_compiled_all();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
        }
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
            preview_explicit_splits_from_table_with_exclusions(
                project,
                table,
                specs,
                subtitle_pattern,
                1.0,
                state_version,
                compile_limits,
                &self.exclusions.ids,
            )
            .map_err(SessionError::InvalidInput)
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
            preview_auto_splits_from_table_with_exclusions(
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
            )
            .map_err(SessionError::InvalidInput)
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
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("auto_split_volumes")?;
            self.check_expected_state_version(expected_state_version)?;
            BOUNDS.split_target_pages.check(
                "target_pages",
                target_pages,
                Some(RangeUnit::Pages),
            )?;
            let project = self.project_mut()?;
            let before_vols = project.volumes.clone();
            let before_images = project.image_overrides.clone();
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
            let out = auto_split_physical_books_with_exclusions(
                project,
                &ids,
                target_pages,
                title_prefix,
                subtitle_pattern,
                None,
                respect_containers,
                &prev_excluded.ids,
            )
            .map_err(SessionError::InvalidInput)?;
            if !prev_excluded.ids.is_empty() {
                self.exclusions
                    .retain_unassigned(&ids.into_iter().collect());
            }
            changed = self.project()?.volumes != before_vols || self.exclusions != prev_excluded;
            if changed {
                snap = Some(super::ProjectSnapshot {
                    action: "auto_split_volumes".into(),
                    scope: HistoryScope::default(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: before_vols,
                    image_overrides: before_images,
                    work_meta: None,
                    asset_delta: super::AssetDeltaSnapshot::default(),
                    replaced_asset_ids_delta: Vec::new(),
                });
                self.invalidate_compiled_all();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
        }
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
        self.read_chapter_with(node_id, offset, limit, ReadChapterOptions::default())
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
        read_chapter_with(
            work,
            &project.image_overrides,
            node_id,
            offset,
            limit,
            options,
        )
        .ok_or(SessionError::NodeNotFound(node_id.0))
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
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut text_changed = false;
        let res = (|| {
            self.require_editable_work("edit_block")?;
            snap = self.capture_node_snapshot("edit_block", node_id);
            let project = self.project_mut()?;
            let ProjectSource::Literary(work) = &mut project.source else {
                return Err(SessionError::UnsupportedForPdf("edit_block"));
            };
            let (edit_res, did_text_change) = edit_block_text_with_detail(
                work,
                &project.image_overrides,
                node_id,
                block_index,
                new_text,
                format,
                align,
            )
            .map_err(|err| match err {
                EditBlockError::PlainNewlineUnsupported => SessionError::PlainNewlineUnsupported,
                EditBlockError::Markup(err) => SessionError::InvalidMarkup(err),
                EditBlockError::InvalidInput(msg) => SessionError::InvalidInput(msg),
                EditBlockError::Spec(err) => err.into(),
            })?;
            text_changed = did_text_change;
            if edit_res.changed {
                self.invalidate_compiled_all();
            }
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

    pub fn delete_blocks(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
    ) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let prev_excluded = self.exclusions.clone();
        let prev_merged_kinds = self.merged_heading_kinds.clone();
        let res = (|| {
            self.require_editable_work("delete_blocks")?;
            if block_indices.is_empty() {
                return Err(SessionError::InvalidInput(
                    "block_indices must not be empty".into(),
                ));
            }
            snap = self.capture_node_snapshot("delete_blocks", node_id);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("delete_blocks"))?;
            let n =
                delete_blocks(work, node_id, block_indices).map_err(SessionError::InvalidInput)?;
            remap_keep_with_next_after_delete(&mut project.volumes, node_id, block_indices);
            remap_occurrence_caption_overrides_after_delete(
                &mut project.image_overrides,
                node_id,
                block_indices,
            );
            self.remap_merged_heading_kinds_after_delete(node_id, block_indices);
            self.invalidate_compiled_all();
            Ok(n)
        })();
        if let Ok(&deleted) = res.as_ref()
            && let Some(mut s) = snap
        {
            if deleted == 1 {
                s.action = "delete_block".into();
            }
            self.push_snapshot_with_meta(s, prev_excluded, prev_merged_kinds);
        }
        self.record_result("delete_blocks", &sw, res, |n| {
            format!("deleted {n} block(s) from node {}", node_id.0)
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
            case_sensitive,
            include_titles,
            whole_word: false,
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

    /// Find & Replace with optional stale-preview `expected_state_version` guard.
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
            if opts.case_sensitive && find == replace {
                return Ok(ReplaceReport {
                    dry_run,
                    replacements: 0,
                    affected_nodes: Vec::new(),
                    by_node: Vec::new(),
                    samples_total: 0,
                    samples: Vec::new(),
                    state_version: self.state_version,
                });
            }
            if !dry_run {
                snap =
                    self.capture_scoped_text_snapshot("replace_text", scope, opts.only.as_deref());
            }
            let extra_archive_bytes = if replace.len() > find.len()
                || !opts.case_sensitive
                || replace
                    .bytes()
                    .any(|b| matches!(b, b'"' | b'\\' | 0..=0x1F))
            {
                let project = self.project()?;
                let ref_custom = project.referenced_custom_asset_ids();
                let custom_bytes: usize = project
                    .custom_assets
                    .items
                    .iter()
                    .filter(|(id, _)| ref_custom.contains(*id))
                    .map(|(_, a)| a.bytes.len())
                    .sum();
                let font_bytes = self.referenced_custom_font_bytes(project);
                custom_bytes.saturating_add(font_bytes)
            } else {
                0
            };
            let project = self.project_mut()?;
            let ProjectSource::Literary(work) = &mut project.source else {
                return Err(SessionError::UnsupportedForPdf("replace_text"));
            };
            let mut report = replace_text_with_archive_overhead(
                work,
                &mut project.image_overrides,
                scope,
                find,
                replace,
                opts,
                dry_run,
                extra_archive_bytes,
            )
            .map_err(SessionError::InvalidInput)?;
            if !dry_run && report.replacements > 0 {
                if opts.include_titles {
                    self.refresh_group_subtitles(&mut snap)?;
                }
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
            s.scope = HistoryScope::nodes(r.affected_nodes.clone());
            self.push_snapshot(s);
        }
        self.record_result("replace_text", &sw, res, |r| {
            format!(
                "dry_run={dry_run} replacements={} affected_nodes={}",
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
            if !dry_run {
                snap = self.capture_scoped_text_snapshot(
                    "apply_smart_typography",
                    scope,
                    opts.only.as_deref(),
                );
            }
            let project = self.project_mut()?;
            let ProjectSource::Literary(work) = &mut project.source else {
                return Err(SessionError::UnsupportedForPdf("apply_smart_typography"));
            };
            let mut report =
                apply_smart_typography(work, &mut project.image_overrides, scope, dry_run, opts)
                    .map_err(SessionError::InvalidInput)?;
            if !dry_run && (report.blocks_modified > 0 || report.titles_modified > 0) {
                if report.titles_modified > 0 {
                    self.refresh_group_subtitles(&mut snap)?;
                }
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
            s.scope = HistoryScope::nodes(r.by_node.iter().map(|n| n.node_id).collect());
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
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        if project.is_pdf() {
            return Ok(Vec::new());
        }

        let Some(work) = project.work() else {
            return Ok(Vec::new());
        };
        let node_map = work.node_map();
        let vol_node_order: HashMap<NodeId, usize> =
            Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                .unwrap_or_else(|_| vol.node_ids.clone())
                .into_iter()
                .enumerate()
                .map(|(idx, nid)| (nid, idx))
                .collect();
        let resolved_titles = work.resolved_titles();
        let source_captions = collect_volume_source_captions(work, Some(vol), &node_map);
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

        let export_names: HashMap<AssetId, String> =
            compute_book_asset_export_names(work).into_iter().collect();
        let mut out = Vec::with_capacity(work.assets.len());
        for (id, asset) in &work.assets.items {
            // EPUB artwork declared outside the reading order has no printed size or DPI.
            if work.assets.cover.as_ref() == Some(id) && !image_usages.contains_key(id) {
                continue;
            }
            let spec = project
                .image_overrides
                .get(id)
                .unwrap_or(ImageSpec::default_ref());
            let source_caption = source_captions.get(id).cloned().flatten();
            let occurrences = image_occurrences.remove(id).unwrap_or_default();
            let mut diag = inspect_image_with_occurrences_for_volume(
                id,
                asset,
                spec,
                &vol.layout,
                source_caption,
                occurrences,
                Some(&vol_node_order),
            );
            if let Some(nodes) = image_usages.remove(id) {
                diag.used_in_node_ids = nodes;
            }
            diag.export_name = export_names.get(id).cloned();
            if let Some(compiled) = self.compiled_diagnostics(volume_id) {
                diag.locate_illustration(&compiled.image_pages);
            }
            out.push(diag);
        }
        Ok(out)
    }

    fn inspect_single_book_asset(
        &self,
        asset_id: &AssetId,
        volume_id: Option<u32>,
    ) -> Result<ImageDiagnostic, SessionError> {
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
        let asset = work
            .assets
            .get(asset_id)
            .ok_or_else(|| SessionError::AssetNotFound(asset_id.0.clone()))?;
        let resolved_titles = work.resolved_titles();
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
        let used_in_node_ids = image_usages.remove(asset_id).unwrap_or_default();
        let occurrences = image_occurrences.remove(asset_id).unwrap_or_default();
        let node_map = work.node_map();
        let target_vol = if let Some(vid) = volume_id {
            Some(
                project
                    .volume(vid)
                    .ok_or(SessionError::VolumeNotFound(vid))?,
            )
        } else {
            let used_set: std::collections::HashSet<NodeId> =
                used_in_node_ids.iter().copied().collect();
            project
                .volumes
                .iter()
                .find(|v| {
                    let expanded =
                        crate::model::Work::expand_node_ids_with_map(&v.node_ids, &node_map)
                            .unwrap_or_else(|_| v.node_ids.clone());
                    expanded.iter().any(|nid| used_set.contains(nid))
                })
                .or_else(|| project.volumes.first())
        };
        let vol_node_order: Option<HashMap<NodeId, usize>> = target_vol.map(|v| {
            Work::expand_node_ids_with_map(&v.node_ids, &node_map)
                .unwrap_or_else(|_| v.node_ids.clone())
                .into_iter()
                .enumerate()
                .map(|(idx, nid)| (nid, idx))
                .collect()
        });
        let source_captions = collect_volume_source_captions(work, target_vol, &node_map);
        let default_layout = LayoutSpec::default();
        let layout = target_vol.map_or(&default_layout, |v| &v.layout);
        let spec = project
            .image_overrides
            .get(asset_id)
            .unwrap_or(ImageSpec::default_ref());
        let source_caption = source_captions.get(asset_id).cloned().flatten();
        let mut diag = inspect_image_with_occurrences_for_volume(
            asset_id,
            asset,
            spec,
            layout,
            source_caption,
            occurrences,
            vol_node_order.as_ref(),
        );
        diag.used_in_node_ids = used_in_node_ids;
        diag.export_name = compute_book_asset_export_names(work)
            .into_iter()
            .find_map(|(id, name)| (id == *asset_id).then_some(name));
        Ok(diag)
    }

    /// Replaces an existing book illustration's raw bytes and canonical MIME type in `work.assets`.
    /// Enforces the `.quire` archive total byte cap (`MAX_ARCHIVE_TOTAL_BYTES`) so replacing images
    /// can never create a project that fails to reopen, and records only the single swapped
    /// `(AssetId, Asset)` in the undo stack.
    pub fn replace_book_asset(
        &mut self,
        asset_id: &AssetId,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<ImageDiagnostic, SessionError> {
        self.replace_book_asset_for_volume(asset_id, mime, bytes, None)
    }

    /// Volume-scoped variant of [`Self::replace_book_asset`] returning print DPI computed against
    /// `volume_id`'s layout (matching `inspect_images(volume_id)`).
    pub fn replace_book_asset_for_volume(
        &mut self,
        asset_id: &AssetId,
        mime: &str,
        bytes: Vec<u8>,
        volume_id: Option<u32>,
    ) -> Result<ImageDiagnostic, SessionError> {
        let sw = Stopwatch::start();
        let byte_len = bytes.len();
        let mut snap = None;
        let mut changed = false;
        let mut res = (|| {
            self.require_editable_work("replace_book_asset")?;
            {
                let project = self.project()?;
                if let Some(vid) = volume_id
                    && project.volume(vid).is_none()
                {
                    return Err(SessionError::VolumeNotFound(vid));
                }
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
                let existing = work
                    .assets
                    .get(asset_id)
                    .ok_or_else(|| SessionError::AssetNotFound(asset_id.0.clone()))?;
                let delta = bytes.len() as i64 - existing.bytes.len() as i64;
                self.check_project_archive_headroom(delta)?;
            }
            let (canonical_mime, decoded_dims) = validate_and_decode_image_asset(mime, &bytes)?;
            let project = self.project_mut()?;
            let prev_asset = {
                let work = project
                    .work_mut()
                    .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
                let slot = work
                    .assets
                    .items
                    .get_mut(asset_id)
                    .ok_or_else(|| SessionError::AssetNotFound(asset_id.0.clone()))?;
                if slot.mime != canonical_mime || slot.bytes != bytes {
                    let prev = std::mem::replace(
                        slot,
                        Asset::with_intrinsic_dims(
                            canonical_mime.to_string(),
                            bytes,
                            Ok(decoded_dims),
                        ),
                    );
                    let was_replaced = work.replaced_asset_ids.contains(asset_id);
                    let prev_source_hash = work.replaced_asset_source_hashes.get(asset_id).cloned();
                    work.replaced_asset_ids.insert(asset_id.clone());
                    if !was_replaced && prev_source_hash.is_none() {
                        work.replaced_asset_source_hashes
                            .insert(asset_id.clone(), crate::sha256::sha256_hex(&prev.bytes));
                    }
                    Some((prev, was_replaced, prev_source_hash))
                } else {
                    None
                }
            };
            if let Some((prev, was_replaced, prev_source_hash)) = prev_asset {
                snap = Some(super::ProjectSnapshot {
                    action: "replace_book_asset".into(),
                    scope: HistoryScope::default(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: project.volumes.clone(),
                    image_overrides: project.image_overrides.clone(),
                    work_meta: None,
                    asset_delta: super::AssetDeltaSnapshot::from_replaced_book_assets(vec![(
                        asset_id.clone(),
                        prev,
                    )]),
                    replaced_asset_ids_delta: vec![super::ReplacedAssetMetaDelta {
                        asset_id: asset_id.clone(),
                        was_replaced,
                        prev_source_hash,
                    }],
                });
                self.invalidate_compiled_all();
                changed = true;
            }
            self.inspect_single_book_asset(asset_id, volume_id)
        })();
        if let Ok(ref mut diag) = res
            && changed
            && let Some(s) = snap
            && self.push_snapshot(s)
        {
            let warn = crate::diagnostics::StructuredWarning::undo_budget_exceeded();
            diag.warnings.push(warn.message.clone());
            diag.structured_warnings.push(warn);
        }
        self.record_result("replace_book_asset", &sw, res, |d| {
            format!(
                "replaced book asset ({byte_len} bytes, mime={}, dpi={:?})",
                d.mime, d.effective_dpi
            )
        })
    }

    /// Stages a bulk illustration replacement batch from either one unopened ZIP archive or loose
    /// named files. Validates content, decodes dimensions once, computes DPI
    /// before -> after and project archive headroom, and stores at most one active staged batch in
    /// session memory keyed by `batch_id` + `state_version`.
    pub fn stage_book_asset_batch(
        &mut self,
        payload: AssetBatchPayload,
        volume_id: Option<u32>,
    ) -> Result<AssetBatchStageReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("replace_book_asset")?;
            let resolved_vol_id = {
                let project = self.project()?;
                match volume_id {
                    Some(vid) => {
                        if project.volume(vid).is_none() {
                            return Err(SessionError::VolumeNotFound(vid));
                        }
                        vid
                    }
                    None => project.volumes.first().map_or(1, |v| v.id),
                }
            };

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
            let mut total_input_bytes: usize = 0;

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
                            let extracted = extract_asset_batch_zip(&file.bytes)
                                .map_err(SessionError::InvalidInput)?;
                            for entry in extracted {
                                total_input_bytes =
                                    total_input_bytes.saturating_add(entry.bytes.len());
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
                            total_input_bytes = total_input_bytes.saturating_add(file.bytes.len());
                        }
                        if total_input_bytes > MAX_BATCH_INPUT_BYTES {
                            return Err(SessionError::InvalidInput(format!(
                                "batch input exceeds maximum size limit of {} MiB",
                                MAX_BATCH_INPUT_BYTES / (1024 * 1024)
                            )));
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

            let headroom_bytes = self.project_archive_headroom_bytes()?;
            let project = self.project()?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
            let vol = project
                .volume(resolved_vol_id)
                .ok_or(SessionError::VolumeNotFound(resolved_vol_id))?;

            let export_list = compute_book_asset_export_names(work);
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

            let node_map = work.node_map();
            let source_captions = collect_volume_source_captions(work, Some(vol), &node_map);

            let mut occurrences = BTreeMap::new();
            for nid in Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                .map_err(SessionError::InvalidInput)?
            {
                if let Some(&node) = node_map.get(&nid) {
                    collect_image_occurrences_with_title(
                        node,
                        &node.title,
                        &project.image_overrides,
                        &mut occurrences,
                    );
                }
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
            let mut projected_delta_bytes: i64 = 0;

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

                let spec = project
                    .image_overrides
                    .get(&aid)
                    .cloned()
                    .unwrap_or_default();
                let source_caption = source_captions.get(&aid).cloned().flatten();
                let before_diag = inspect_image_with_occurrences(
                    &aid,
                    existing,
                    &spec,
                    &vol.layout,
                    source_caption.clone(),
                    occurrences.remove(&aid).unwrap_or_default(),
                );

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
                    row.dpi_before = before_diag.effective_dpi;
                    row.severity_before = Some(before_diag.severity);
                    row.dpi_after = before_diag.effective_dpi;
                    row.severity_after = Some(before_diag.severity);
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
                let after_diag = inspect_image_with_occurrences(
                    &aid,
                    &candidate_asset,
                    &spec,
                    &vol.layout,
                    source_caption,
                    before_diag.occurrences,
                );
                matched_count += 1;
                projected_delta_bytes = projected_delta_bytes.saturating_add(size_delta);

                let mut row = make_row(
                    AssetBatchRowStatus::Matched,
                    Some(aid.clone()),
                    export_name,
                    new_len,
                    size_delta,
                );
                let px = dims.raster_px();
                row.width_px = px.map(|(w, _)| w);
                row.height_px = px.map(|(_, h)| h);
                row.dpi_before = before_diag.effective_dpi;
                row.severity_before = Some(before_diag.severity);
                row.dpi_after = after_diag.effective_dpi;
                row.severity_after = Some(after_diag.severity);
                row.mime = Some(canonical_mime.to_string());

                staged_replacements.push((
                    rank,
                    super::StagedBatchReplacement {
                        asset_id: aid,
                        canonical_mime: candidate_asset.mime,
                        bytes: candidate_asset.bytes,
                        dims,
                    },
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
            let unmatched_omitted = unmatched_count.saturating_sub(unmatched_kept);
            let over_limit_bytes = if projected_delta_bytes > headroom_bytes {
                (projected_delta_bytes - headroom_bytes) as usize
            } else {
                0
            };

            let state_version = self.state_version;
            self.next_batch_seq = self.next_batch_seq.wrapping_add(1).max(1);
            let batch_id = format!("batch-{}", self.next_batch_seq);

            // Enforce staged batch memory cap (MAX_BATCH_INPUT_BYTES) before storing.
            let staged_bytes: usize = staged_replacements.iter().map(|(_, r)| r.bytes.len()).sum();
            if staged_bytes > MAX_BATCH_INPUT_BYTES {
                return Err(SessionError::InvalidInput(format!(
                    "staged illustration batch exceeds maximum size limit of {} MiB",
                    MAX_BATCH_INPUT_BYTES / (1024 * 1024)
                )));
            }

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
                project_headroom_bytes: headroom_bytes,
                projected_delta_bytes,
                over_limit_bytes,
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

    /// Applies the staged bulk illustration replacement batch (or a selected subset of its matched
    /// `AssetId`s) as ONE single undo step, invalidating caches and dropping the staged batch.
    pub fn apply_book_asset_batch(
        &mut self,
        batch_id: &str,
        selected_asset_ids: Option<&[AssetId]>,
        expected_state_version: Option<u64>,
    ) -> Result<AssetBatchApplyReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut changed = false;
        let mut res = (|| {
            self.require_editable_work("replace_book_asset")?;
            self.check_expected_state_version(expected_state_version)?;

            let (batch_vol_id, batch_state_version, selected_indices) = {
                let batch = self.staged_asset_batch.as_ref().ok_or_else(|| {
                    SessionError::InvalidInput(
                        "no staged illustration batch is active; preview the batch first".into(),
                    )
                })?;
                if batch.batch_id != batch_id {
                    return Err(SessionError::InvalidInput(format!(
                        "staged illustration batch '{batch_id}' not found or superseded; preview the batch again"
                    )));
                }
                if batch.state_version != self.state_version {
                    return Err(SessionError::StalePreview {
                        expected: batch.state_version,
                        actual: self.state_version,
                    });
                }
                let indices: Vec<usize> = match selected_asset_ids {
                    None => (0..batch.replacements.len()).collect(),
                    Some(req_ids) => {
                        let by_id: HashMap<&AssetId, usize> = batch
                            .replacements
                            .iter()
                            .enumerate()
                            .map(|(i, r)| (&r.asset_id, i))
                            .collect();
                        let mut seen = HashSet::with_capacity(req_ids.len());
                        let mut out = Vec::with_capacity(req_ids.len());
                        for aid in req_ids {
                            let Some(&idx) = by_id.get(aid) else {
                                return Err(SessionError::InvalidInput(format!(
                                    "asset '{}' is not a replaceable entry in batch '{batch_id}'",
                                    aid.0
                                )));
                            };
                            if seen.insert(idx) {
                                out.push(idx);
                            }
                        }
                        out.sort_unstable();
                        out
                    }
                };
                if indices.is_empty() {
                    return Err(SessionError::InvalidInput(
                        "batch apply requires at least one matched illustration".into(),
                    ));
                }
                // Re-verify aggregate archive headroom atomically before mutating anything.
                let project = self.project()?;
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
                let mut total_delta: i64 = 0;
                for &idx in &indices {
                    let rep = &batch.replacements[idx];
                    let existing = work
                        .assets
                        .get(&rep.asset_id)
                        .ok_or_else(|| SessionError::AssetNotFound(rep.asset_id.0.clone()))?;
                    total_delta = total_delta
                        .saturating_add(rep.bytes.len() as i64 - existing.bytes.len() as i64);
                }
                self.check_project_archive_headroom(total_delta)?;
                (batch.volume_id, batch.state_version, indices)
            };

            let _ = batch_state_version;
            let batch = self
                .staged_asset_batch
                .take()
                .expect("validated staged_asset_batch");
            let selected_set: HashSet<usize> = selected_indices.into_iter().collect();

            let mut replaced_prevs: Vec<(AssetId, Asset)> = Vec::with_capacity(selected_set.len());
            let mut replaced_ids: Vec<AssetId> = Vec::with_capacity(selected_set.len());
            let mut replaced_flag_delta: Vec<super::ReplacedAssetMetaDelta> =
                Vec::with_capacity(selected_set.len());
            {
                let project = self.project_mut()?;
                let volumes_snap = project.volumes.clone();
                let overrides_snap = project.image_overrides.clone();
                let work = project
                    .work_mut()
                    .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
                for (idx, rep) in batch.replacements.into_iter().enumerate() {
                    if !selected_set.contains(&idx) {
                        continue;
                    }
                    if let Some(slot) = work.assets.items.get_mut(&rep.asset_id) {
                        let prev = std::mem::replace(
                            slot,
                            Asset::with_intrinsic_dims(rep.canonical_mime, rep.bytes, Ok(rep.dims)),
                        );
                        let was_replaced = work.replaced_asset_ids.contains(&rep.asset_id);
                        let prev_source_hash = work
                            .replaced_asset_source_hashes
                            .get(&rep.asset_id)
                            .cloned();
                        work.replaced_asset_ids.insert(rep.asset_id.clone());
                        if !was_replaced && prev_source_hash.is_none() {
                            work.replaced_asset_source_hashes.insert(
                                rep.asset_id.clone(),
                                crate::sha256::sha256_hex(&prev.bytes),
                            );
                        }
                        replaced_flag_delta.push(super::ReplacedAssetMetaDelta {
                            asset_id: rep.asset_id.clone(),
                            was_replaced,
                            prev_source_hash,
                        });
                        replaced_ids.push(rep.asset_id.clone());
                        replaced_prevs.push((rep.asset_id, prev));
                    }
                }
                if !replaced_prevs.is_empty() {
                    snap = Some(super::ProjectSnapshot {
                        action: "replace_book_asset_batch".into(),
                        scope: HistoryScope::default(),
                        tree: super::TreeSnapshot::Unchanged,
                        volumes: volumes_snap,
                        image_overrides: overrides_snap,
                        work_meta: None,
                        asset_delta: super::AssetDeltaSnapshot::from_replaced_book_assets(
                            replaced_prevs,
                        ),
                        replaced_asset_ids_delta: replaced_flag_delta,
                    });
                    changed = true;
                }
            }

            if changed {
                self.invalidate_compiled_all();
            }

            let mut diagnostics = Vec::with_capacity(replaced_ids.len());
            for aid in &replaced_ids {
                diagnostics.push(self.inspect_single_book_asset(aid, Some(batch_vol_id))?);
            }

            Ok(AssetBatchApplyReport {
                replaced_count: replaced_ids.len(),
                replaced_asset_ids: replaced_ids,
                diagnostics,
                state_version: self.state_version,
                warnings: Vec::new(),
                structured_warnings: Vec::new(),
            })
        })();
        if let Ok(ref mut report) = res
            && changed
            && let Some(s) = snap
            && self.push_snapshot(s)
        {
            let warn = crate::diagnostics::StructuredWarning::undo_budget_exceeded();
            report.warnings.push(warn.message.clone());
            report.structured_warnings.push(warn);
        }
        self.record_result("apply_book_asset_batch", &sw, res, |r| {
            format!("replaced {} illustrations", r.replaced_count)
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

    /// Merges a partial `ImageSpecPatch` into the asset's existing print configuration
    /// and validates all bounds before committing.
    pub fn configure_image(
        &mut self,
        asset_id: AssetId,
        patch: ImageSpecPatch,
    ) -> Result<ImageSpec, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("configure_image")?;
            let project = self.project_mut()?;
            if project
                .work()
                .is_none_or(|w| w.assets.get(&asset_id).is_none())
                && project.custom_assets.get(&asset_id).is_none()
            {
                return Err(SessionError::AssetNotFound(asset_id.0));
            }
            let mut patch_occ_keys: Vec<String> = Vec::new();
            if let Some(Some(ref entries)) = patch.occurrence_caption_overrides {
                if entries.len() > MAX_OCCURRENCE_CAPTION_OVERRIDES * 2 {
                    return Err(SessionError::InvalidInput(format!(
                        "occurrence_caption_overrides exceeds maximum of {MAX_OCCURRENCE_CAPTION_OVERRIDES} entries (got {})",
                        entries.len()
                    )));
                }
                patch_occ_keys.extend(entries.keys().cloned());
            }
            let current = project
                .image_overrides
                .get(&asset_id)
                .unwrap_or(ImageSpec::default_ref());
            let mut merged = current.clone();
            merged.apply_patch(patch);
            merged.validate().map_err(SessionError::from)?;
            if !patch_occ_keys.is_empty() || !merged.occurrence_caption_overrides.is_empty() {
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("configure_image"))?;
                let node_map = work.node_map();
                for key in patch_occ_keys
                    .iter()
                    .chain(merged.occurrence_caption_overrides.keys())
                {
                    if ImageSpec::parse_occurrence_key(key).is_none() {
                        return Err(SessionError::InvalidInput(format!(
                            "invalid occurrence_caption_overrides key '{key}'; expected '<node_id>:<block_index>'"
                        )));
                    }
                    if Work::image_asset_at_occurrence_key_with_map(&node_map, key)
                        != Some(&asset_id)
                    {
                        return Err(SessionError::InvalidInput(format!(
                            "occurrence_caption_overrides key '{key}' does not match an image block for asset '{}'",
                            asset_id.0
                        )));
                    }
                }
            }
            if merged != *current {
                snap = Some(super::ProjectSnapshot {
                    action: "configure_image".into(),
                    scope: HistoryScope::default(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: project.volumes.clone(),
                    image_overrides: project.image_overrides.clone(),
                    work_meta: None,
                    asset_delta: super::AssetDeltaSnapshot::default(),
                    replaced_asset_ids_delta: Vec::new(),
                });
                project.image_overrides.insert(asset_id, merged.clone());
                self.invalidate_compiled_all();
                changed = true;
            }
            Ok(merged)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("configure_image", &sw, res, |_| {
            "updated image print spec".to_string()
        })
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
