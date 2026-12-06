use std::collections::{BTreeMap, HashMap};

use crate::diagnostics::{
    StructuredWarning, analyze_pdf_document, classify_warnings, pdf_oversize_structured_warning,
};
use crate::edit::{
    BlockAlignPatch, ChapterView, EditBlockResult, ReadChapterOptions, ReplaceOptions,
    ReplaceReport, SampleWindow, SmartTypographyOptions, TextFormat, TypographyCleanReport,
    apply_smart_typography, delete_block, delete_blocks, detect_boilerplate,
    edit_block_text_with_detail, read_chapter_with, replace_text,
};
use crate::error::SessionError;
use crate::images::{
    ImageDiagnostic, canonical_image_mime, collect_image_usages, collect_source_captions,
    compute_book_asset_export_names, inspect_image_with_caption, inspect_layout_artwork,
    validate_image_intrinsic_dims,
};
use crate::impose::{
    compute_imposition_summary, creep_excessive_structured_warning,
    imposition_plan_structured_warnings, plan_signatures_for_document,
    sheet_orientation_mismatch_structured_warning,
};
use crate::model::{
    Asset, AssetId, ContractBounds, ImageSpec, ImageSpecPatch, LayoutSpec, NodeId, NodeKind,
    PageDirection, ProjectSource, QUIRE_VERSION, SourceKind, SourceWritingMode, TextDirection,
    is_cjk_traditionally_vertical_language, is_rtl_language,
};
use crate::structure::{
    PhysicalSplitSpec, SplitPreviewReport, VolumeEstimate, auto_split_physical_books,
    build_compiled_toc_preview, estimate_volume_pagination, group_literary_nodes,
    preview_auto_splits_from_table, preview_explicit_splits_from_table,
    set_physical_splits_with_pattern, summarize_volumes, unassigned_non_boilerplate_nodes,
    ungroup_literary_node, update_node_metadata,
};
use crate::trace::Stopwatch;
use crate::typeset::{effective_chapter_break_space_mm, resolve_title_page_lines};

use super::{
    MAX_READ_CHAPTER_BLOCKS, QuireSession, StructureReport, VolumeSettingsView,
    remap_keep_with_next_after_delete, summarize_node,
};

impl QuireSession {
    pub fn inspect_structure(
        &self,
        tree_offset: usize,
        tree_limit: usize,
    ) -> Result<StructureReport, SessionError> {
        let project = self.project()?;
        let mut structured_warnings: Vec<StructuredWarning> = Vec::new();
        let any_vol_is_ltr_cjk = project.volumes.iter().any(|v| {
            v.layout.page_direction == PageDirection::Ltr
                && v.layout.text_direction == TextDirection::Ltr
        });

        match &project.source {
            ProjectSource::PreTypesetPdf(pdf) => {
                let structured_import_warnings = classify_warnings(&pdf.import_warnings);
                let warnings = structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();
                Ok(StructureReport {
                    quire_version: QUIRE_VERSION,
                    source_kind: SourceKind::Pdf,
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
                    volumes: summarize_volumes(project),
                    boilerplate_candidates: Vec::new(),
                    import_warnings: pdf.import_warnings.clone(),
                    structured_import_warnings,
                    warnings,
                    structured_warnings,
                    tree_truncated: false,
                    tree: Vec::new(),
                    state_version: self.state_version,
                    bounds: ContractBounds::current(),
                })
            }
            ProjectSource::Literary(work) => {
                let total_top = work.tree.len();
                let slice_end = tree_offset.saturating_add(tree_limit).min(total_top);
                let slice = if tree_offset >= total_top {
                    &[][..]
                } else {
                    &work.tree[tree_offset..slice_end]
                };

                let unassigned = unassigned_non_boilerplate_nodes(project);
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

                let import_warnings: Vec<String> = work
                    .import_warnings
                    .iter()
                    .filter(|w| {
                        !(w.contains("has no OPF page-progression-direction")
                            && !any_vol_is_ltr_cjk)
                    })
                    .cloned()
                    .collect();

                let structured_import_warnings = classify_warnings(&import_warnings);
                let warnings = structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect();

                Ok(StructureReport {
                    quire_version: QUIRE_VERSION,
                    source_kind: SourceKind::Epub,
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
                    volumes: summarize_volumes(project),
                    boilerplate_candidates: detect_boilerplate(work),
                    import_warnings,
                    structured_import_warnings,
                    warnings,
                    structured_warnings,
                    tree_truncated: slice_end < total_top,
                    tree: slice.iter().map(summarize_node).collect(),
                    state_version: self.state_version,
                    bounds: ContractBounds::current(),
                })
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
            mut warnings,
            compiled_signature_plan,
            compiled_spine_mm,
            compiled_warnings,
            compiled_structured_warnings,
            source_page_mm,
            upright_source,
            artwork_diagnostics,
            toc_preview,
        ) = match &project.source {
            ProjectSource::PreTypesetPdf(pdf) => {
                let page_basis = pdf.info.page_count;
                let mut warnings = imposition_plan_structured_warnings(page_basis, &vol.imposition);
                if let Some(w) = pdf_oversize_structured_warning(&pdf.info, &vol.imposition) {
                    warnings.push(w);
                }
                // A PDF source is its own compiled book: its page count is exact, so its diagnostics are
                // known without a compile (the same ones `compile_and_inspect` reports for it).
                let diag =
                    analyze_pdf_document(&pdf.info, vol, &vol.imposition, &pdf.import_warnings);
                (
                    0,
                    0,
                    page_basis,
                    warnings,
                    Some(diag.signature_plan),
                    Some(diag.estimated_spine_mm),
                    Some(diag.warnings),
                    Some(diag.structured_warnings),
                    Some((pdf.info.page_width_mm, pdf.info.page_height_mm)),
                    false,
                    Vec::new(),
                    Vec::new(),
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
                let (page_basis, toc_preview) = match compiled {
                    Some(c) => (
                        c.diagnostics.total_pages,
                        build_compiled_toc_preview(work, vol, &c.diagnostics, &continued),
                    ),
                    None => {
                        let est = estimate_volume_pagination(work, vol, 1.0, &continued);
                        (est.estimated_pages, est.toc_preview)
                    }
                };
                let warnings = imposition_plan_structured_warnings(page_basis, &vol.imposition);
                (
                    chapter_count,
                    expanded.len(),
                    page_basis,
                    warnings,
                    compiled.map(|c| c.diagnostics.signature_plan.clone()),
                    compiled.map(|c| c.diagnostics.estimated_spine_mm),
                    compiled.map(|c| c.diagnostics.warnings.clone()),
                    compiled.map(|c| c.diagnostics.structured_warnings.clone()),
                    Some((vol.layout.trim_width_mm, vol.layout.trim_height_mm)),
                    true,
                    artwork_diagnostics,
                    toc_preview,
                )
            }
        };
        let active_plan = compiled_signature_plan
            .clone()
            .unwrap_or_else(|| plan_signatures_for_document(page_basis, &vol.imposition));
        let max_sheets_in_sig = active_plan
            .sheets_per_sig
            .iter()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1);
        let imposition_summary = compute_imposition_summary(
            &vol.imposition,
            source_page_mm,
            upright_source,
            vol.paper_caliper_mm,
            max_sheets_in_sig,
        );
        warnings.extend(sheet_orientation_mismatch_structured_warning(
            &vol.imposition,
            source_page_mm,
            upright_source,
        ));
        if !project.is_pdf() {
            warnings.extend(creep_excessive_structured_warning(
                &vol.imposition,
                vol.paper_caliper_mm,
                &active_plan,
                vol.layout.margin_inner_mm,
            ));
        }
        let structured_warnings = warnings;
        let warnings = structured_warnings
            .iter()
            .map(|w| w.message.clone())
            .collect();
        let title_page_lines = project
            .work()
            .map(|work| resolve_title_page_lines(work, vol));
        Ok(VolumeSettingsView {
            volume_id: vol.id,
            title: vol.title.clone(),
            subtitle: vol.subtitle.clone(),
            author_line: vol.author_line.clone(),
            chapter_count,
            node_count,
            toc: vol.toc.clone(),
            layout: vol.layout.clone(),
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
            self.invalidate_compiled_all();
            Ok(id)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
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
            }
            self.invalidate_compiled_all();
            Ok(restored)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("ungroup_literary", &sw, res, |n| {
            format!("ungrouped node {} ({n} children restored)", container_id.0)
        })
    }

    pub fn update_node(
        &mut self,
        node_id: NodeId,
        title: Option<String>,
        kind: Option<NodeKind>,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("update_node")?;
            snap = self.capture_node_snapshot("update_node", node_id);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("update_node"))?;
            changed = update_node_metadata(work, node_id, title, kind)
                .map_err(SessionError::InvalidInput)?;
            if changed {
                self.invalidate_compiled_all();
            }
            Ok(())
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("update_node", &sw, res, |_| {
            format!("updated node {}", node_id.0)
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
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("set_physical_splits")?;
            self.check_expected_state_version(expected_state_version)?;
            let project = self.project_mut()?;
            let before_vols = project.volumes.clone();
            let before_images = project.image_overrides.clone();
            let out = set_physical_splits_with_pattern(project, specs, subtitle_pattern)
                .map_err(SessionError::InvalidInput)?;
            changed = project.volumes != before_vols;
            if changed {
                snap = Some(super::ProjectSnapshot {
                    action: "set_physical_splits".into(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: before_vols,
                    image_overrides: before_images,
                    replaced_book_asset: None,
                });
                self.invalidate_compiled_all();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_physical_splits", &sw, res, |vols| {
            format!("configured {} physical volume(s)", vols.len())
        })
    }

    /// Dry-run explicit split evaluation using the cached per-leaf table (`SP-1`, `SP-2`, `SP-9`).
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
            preview_explicit_splits_from_table(
                project,
                table,
                specs,
                subtitle_pattern,
                1.0,
                state_version,
                compile_limits,
            )
            .map_err(SessionError::InvalidInput)
        })();
        self.record_result("preview_physical_splits", &sw, res, |r| {
            format!("dry_run explicit -> {} volume(s)", r.volumes.len())
        })
    }

    /// Dry-run auto-split suggestion using the cached per-leaf table (`SP-1`, `SP-3`, `SP-9`).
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
            preview_auto_splits_from_table(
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

    /// Toggles whether a single leaf chapter `node_id` is excluded from print.
    ///
    /// Uses the canonical document reading order in `project.work`, preserves every surviving
    /// physical volume's own layout/imposition/TOC/caliper settings (never shifting Volume 2's
    /// settings onto Volume 1), and refuses to exclude the last printed chapter in the book.
    /// Returns `Ok(true)` if the chapter is now excluded, `Ok(false)` if re-included.
    pub fn toggle_node_excluded(&mut self, node_id: NodeId) -> Result<bool, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("toggle_node_excluded")?;
            snap = self.capture_meta_snapshot("toggle_node_excluded");
            let project = self.project_mut()?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("toggle_node_excluded"))?;
            let node_map = work.node_map();
            let Some(&target) = node_map.get(&node_id) else {
                return Err(SessionError::NodeNotFound(node_id.0));
            };
            if !target.children.is_empty() {
                return Err(SessionError::InvalidInput(format!(
                    "node {} is a container; toggle exclusion on individual leaf chapters",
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
                let expanded =
                    crate::model::Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                        .map_err(SessionError::InvalidInput)?;
                vol_leaves.push(expanded);
            }
            let continued_before = Self::continuation_snapshot(project);

            let owner_idx = vol_leaves.iter().position(|ids| ids.contains(&node_id));
            let now_excluded = if let Some(v_idx) = owner_idx {
                let total_assigned: usize = vol_leaves.iter().map(Vec::len).sum();
                if total_assigned <= 1 {
                    return Err(SessionError::InvalidInput(
                        "cannot exclude the only printed chapter in the book".into(),
                    ));
                }
                vol_leaves[v_idx].retain(|&id| id != node_id);
                if vol_leaves[v_idx].is_empty() {
                    // Drop the emptied volume cleanly while preserving each surviving volume's
                    // exact settings, then re-number IDs sequentially 1..=N.
                    project.volumes.remove(v_idx);
                    for (idx, vol) in project.volumes.iter_mut().enumerate() {
                        vol.id = (idx + 1) as u32;
                    }
                    self.invalidate_compiled_all();
                } else {
                    let vol = &mut project.volumes[v_idx];
                    vol.node_ids = vol_leaves[v_idx].clone();
                    let vid = vol.id;
                    self.invalidate_compiled_volume(vid);
                }
                true
            } else {
                if project.volumes.is_empty() {
                    return Err(SessionError::InvalidInput(
                        "no physical volumes available to include chapter".into(),
                    ));
                }
                // Pick the last volume whose first leaf starts at or before `target_pos`
                // so volumes remain strictly monotonically ordered in reading order.
                let mut dest_idx = 0usize;
                for (i, ids) in vol_leaves.iter().enumerate() {
                    if let Some(min_pos) = ids.iter().filter_map(|id| order_pos.get(id)).min()
                        && *min_pos <= target_pos
                    {
                        dest_idx = i;
                    }
                }
                let mut next_ids = vol_leaves[dest_idx].clone();
                next_ids.push(node_id);
                next_ids.sort_by_key(|id| order_pos.get(id).copied().unwrap_or(usize::MAX));
                next_ids.dedup();
                let vol = &mut project.volumes[dest_idx];
                vol.node_ids = next_ids;
                let vid = vol.id;
                self.invalidate_compiled_volume(vid);
                false
            };
            // Moving a chapter can change which volume opens a Volume/Part in a neighbour.
            self.evict_changed_continuations(&continued_before);

            Ok(now_excluded)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("toggle_node_excluded", &sw, res, |excluded| {
            format!(
                "node {} {}",
                node_id.0,
                if *excluded { "excluded" } else { "included" }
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
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("auto_split_volumes")?;
            self.check_expected_state_version(expected_state_version)?;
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
            let out = auto_split_physical_books(
                project,
                &ids,
                target_pages,
                title_prefix,
                subtitle_pattern,
                None,
                respect_containers,
            )
            .map_err(SessionError::InvalidInput)?;
            changed = project.volumes != before_vols;
            if changed {
                snap = Some(super::ProjectSnapshot {
                    action: "auto_split_volumes".into(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: before_vols,
                    image_overrides: before_images,
                    replaced_book_asset: None,
                });
                self.invalidate_compiled_all();
            }
            Ok(out)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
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
            .map_err(SessionError::InvalidInput)?;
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
            if !text_changed {
                s.action = "edit_block_align".into();
            }
            self.push_snapshot(s);
        }
        self.record_result("edit_block", &sw, res, |r| {
            format!(
                "edited node {} block {block_index} (changed={})",
                node_id.0, r.changed
            )
        })
    }

    pub fn delete_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let res = (|| {
            self.require_editable_work("delete_block")?;
            snap = self.capture_node_snapshot("delete_block", node_id);
            let project = self.project_mut()?;
            let work = project
                .work_mut()
                .ok_or(SessionError::UnsupportedForPdf("delete_block"))?;
            delete_block(work, node_id, block_index).map_err(SessionError::InvalidInput)?;
            remap_keep_with_next_after_delete(&mut project.volumes, node_id, &[block_index]);
            self.invalidate_compiled_all();
            Ok(())
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("delete_block", &sw, res, |_| {
            format!("deleted node {} block {block_index}", node_id.0)
        })
    }

    pub fn delete_blocks(
        &mut self,
        node_id: NodeId,
        block_indices: &[usize],
    ) -> Result<usize, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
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
            self.invalidate_compiled_all();
            Ok(n)
        })();
        if res.is_ok()
            && let Some(s) = snap
        {
            self.push_snapshot(s);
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
                snap = self.capture_scoped_text_snapshot("replace_text", scope);
            }
            let project = self.project_mut()?;
            let ProjectSource::Literary(work) = &mut project.source else {
                return Err(SessionError::UnsupportedForPdf("replace_text"));
            };
            let mut report = replace_text(
                work,
                &mut project.image_overrides,
                scope,
                find,
                replace,
                opts,
                dry_run,
            )
            .map_err(SessionError::InvalidInput)?;
            if !dry_run && report.replacements > 0 {
                self.invalidate_compiled_all();
            }
            report.state_version = self.state_version;
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && r.replacements > 0
            && let Some(s) = snap
        {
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
                snap = self.capture_scoped_text_snapshot("apply_smart_typography", scope);
            }
            let project = self.project_mut()?;
            let ProjectSource::Literary(work) = &mut project.source else {
                return Err(SessionError::UnsupportedForPdf("apply_smart_typography"));
            };
            let mut report =
                apply_smart_typography(work, &mut project.image_overrides, scope, dry_run, opts)
                    .map_err(SessionError::InvalidInput)?;
            if !dry_run && (report.blocks_modified > 0 || report.titles_modified > 0) {
                self.invalidate_compiled_all();
            }
            report.state_version = self.state_version;
            Ok(report)
        })();
        if let Ok(ref r) = res
            && !dry_run
            && (r.blocks_modified > 0 || r.titles_modified > 0)
            && let Some(s) = snap
        {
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
        let source_captions = collect_volume_source_captions(work, Some(vol), &node_map);
        let mut image_usages = BTreeMap::new();
        for node in work.reading_order_nodes() {
            collect_image_usages(node.id, &node.blocks, &mut image_usages);
        }

        let export_names: HashMap<AssetId, String> =
            compute_book_asset_export_names(work).into_iter().collect();
        let mut out = Vec::with_capacity(work.assets.len());
        for (id, asset) in &work.assets.items {
            let spec = project.image_overrides.get(id).cloned().unwrap_or_default();
            let source_caption = source_captions.get(id).cloned().flatten();
            let mut diag =
                inspect_image_with_caption(id, asset, &spec, &vol.layout, source_caption);
            if let Some(nodes) = image_usages.remove(id) {
                diag.used_in_node_ids = nodes;
            }
            diag.export_name = export_names.get(id).cloned();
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
        let mut image_usages = BTreeMap::new();
        for node in work.reading_order_nodes() {
            collect_image_usages(node.id, &node.blocks, &mut image_usages);
        }
        let used_in_node_ids = image_usages.remove(asset_id).unwrap_or_default();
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
        let source_captions = collect_volume_source_captions(work, target_vol, &node_map);
        let default_layout = LayoutSpec::default();
        let layout = target_vol.map_or(&default_layout, |v| &v.layout);
        let spec = project
            .image_overrides
            .get(asset_id)
            .cloned()
            .unwrap_or_default();
        let source_caption = source_captions.get(asset_id).cloned().flatten();
        let mut diag = inspect_image_with_caption(asset_id, asset, &spec, layout, source_caption);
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
        let res = (|| {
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
                // Reserve headroom for project.json + referenced custom assets & fonts so a
                // replaced image can never push `.quire` export past `MAX_ARCHIVE_TOTAL_BYTES`.
                let ref_custom = project.referenced_custom_asset_ids();
                let custom_bytes: usize = project
                    .custom_assets
                    .items
                    .iter()
                    .filter(|(id, _)| ref_custom.contains(*id))
                    .map(|(_, a)| a.bytes.len())
                    .sum();
                let ref_families = project.referenced_font_families();
                let font_bytes: usize = self
                    .user_fonts
                    .values()
                    .chain(self.archive_fonts.values())
                    .filter(|e| e.families_lower.iter().any(|f| ref_families.contains(f)))
                    .map(|e| e.bytes.len())
                    .sum();
                let projected_assets = work
                    .assets
                    .total_bytes()
                    .saturating_sub(existing.bytes.len())
                    .saturating_add(bytes.len())
                    .saturating_add(custom_bytes)
                    .saturating_add(font_bytes);
                let manifest_headroom = 4 * 1024 * 1024;
                if projected_assets.saturating_add(manifest_headroom)
                    > crate::archive::MAX_ARCHIVE_TOTAL_BYTES
                {
                    return Err(SessionError::InvalidInput(format!(
                        "replacing this image would exceed the {} MiB maximum project size; resize or compress the image first",
                        crate::archive::MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024)
                    )));
                }
            }
            let canonical_mime =
                canonical_image_mime(mime, &bytes).map_err(SessionError::InvalidInput)?;
            let decoded_dims = validate_image_intrinsic_dims(canonical_mime, &bytes);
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
                    Some(std::mem::replace(
                        slot,
                        Asset::with_intrinsic_dims(canonical_mime.to_string(), bytes, decoded_dims),
                    ))
                } else {
                    None
                }
            };
            if let Some(prev) = prev_asset {
                snap = Some(super::ProjectSnapshot {
                    action: "replace_book_asset".into(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: project.volumes.clone(),
                    image_overrides: project.image_overrides.clone(),
                    replaced_book_asset: Some((asset_id.clone(), prev)),
                });
                self.invalidate_compiled_all();
                changed = true;
            }
            self.inspect_single_book_asset(asset_id, volume_id)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("replace_book_asset", &sw, res, |d| {
            format!(
                "replaced book asset ({byte_len} bytes, mime={}, dpi={:?})",
                d.mime, d.effective_dpi
            )
        })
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
            let current = project
                .image_overrides
                .get(&asset_id)
                .cloned()
                .unwrap_or_default();
            let mut merged = current.clone();
            merged.apply_patch(patch);
            merged.validate().map_err(SessionError::InvalidInput)?;
            if merged != current {
                snap = Some(super::ProjectSnapshot {
                    action: "configure_image".into(),
                    tree: super::TreeSnapshot::Unchanged,
                    volumes: project.volumes.clone(),
                    image_overrides: project.image_overrides.clone(),
                    replaced_book_asset: None,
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
