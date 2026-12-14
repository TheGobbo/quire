use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::diagnostics::{
    BookDiagnostics, StructuredWarning, analyze_pdf_document, refresh_imposition_diagnostics,
};
use crate::error::RangeUnit;
use crate::error::{ErrorReason, SessionError};
use crate::impose::{ImpositionSpec, parse_page_range, plan_signatures_for_document};
use crate::model::bounds::{BOUNDS, IntBound, MAX_PAGE_SUBTITLE_CHARS, MAX_PAGE_TITLE_CHARS};
use crate::model::{
    AddedPagePosition, AssetId, Block, ChapterStart, CreepMode, DropCapStyle, NodeId,
    PageArtworkFraming, PhysicalBook, ProjectSource, Work, format_f64_compact, normalize_hex_color,
};
use crate::structure::{
    build_book_pages_sequence, estimate_volume_pagination,
    unassigned_non_boilerplate_nodes_excluding, volume_printing_dividers,
};
use crate::trace::Stopwatch;
use crate::typeset::{
    ChapterPreview, CompileOptions, MemoryProfile, PreviewFormat, PreviewPageKind,
    compile_book_with_cache, preview_added_page_with_cache, preview_chapter_window_with_cache,
    preview_divider_page_with_cache, preview_special_page_with_cache, shared_library,
};

use super::{
    CachedNudgePreview, ChapterOverridePatch, ImpositionPatch, NudgeAction, NudgeReport, Project,
    QuireSession, TypographyPatch, TypographyPreviewReport, VolumeSettingsView,
};

fn normalized_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Applies `patch` to a cloned candidate of `vol` and validates every constraint before
/// returning `(candidate, will_change)`. Shared by both `set_typography_with_version` and
/// `preview_typography_impact` so dry-run preview and apply never diverge.
fn apply_typography_patch(
    project: &Project,
    vol: &PhysicalBook,
    patch: TypographyPatch,
) -> Result<(PhysicalBook, bool), SessionError> {
    let work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("set_typography"))?;

    let mut next = vol.clone();

    if let Some(v) = patch.title {
        let trimmed = v.trim().to_string();
        IntBound {
            min: 1,
            max: MAX_PAGE_TITLE_CHARS,
            default: 1,
        }
        .check(
            "volume title",
            trimmed.chars().count(),
            Some(RangeUnit::Characters),
        )?;
        if trimmed.chars().any(|c| c.is_control()) {
            return Err(SessionError::InvalidInput(
                "volume title must not contain control characters".into(),
            ));
        }
        next.title = trimmed;
    }
    if let Some(v) = patch.subtitle {
        let cleaned = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(ref s) = cleaned
            && (s.chars().count() > MAX_PAGE_SUBTITLE_CHARS || s.chars().any(|c| c.is_control()))
        {
            return Err(SessionError::InvalidInput(format!(
                "volume subtitle must be <= {MAX_PAGE_SUBTITLE_CHARS} non-control characters"
            )));
        }
        next.subtitle = cleaned;
    }
    if let Some(v) = patch.author_line {
        let cleaned = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(ref s) = cleaned
            && (s.chars().count() > MAX_PAGE_TITLE_CHARS || s.chars().any(|c| c.is_control()))
        {
            return Err(SessionError::InvalidInput(format!(
                "volume author_line must be <= {MAX_PAGE_TITLE_CHARS} non-control characters"
            )));
        }
        next.author_line = cleaned;
    }

    if let Some(v) = patch.trim_width_mm {
        next.layout.trim_width_mm = v;
    }
    if let Some(v) = patch.trim_height_mm {
        next.layout.trim_height_mm = v;
    }
    if let Some(v) = patch.margin_inner_mm {
        next.layout.margin_inner_mm = v;
    }
    if let Some(v) = patch.margin_outer_mm {
        next.layout.margin_outer_mm = v;
    }
    if let Some(v) = patch.margin_top_mm {
        next.layout.margin_top_mm = v;
    }
    if let Some(v) = patch.margin_bottom_mm {
        next.layout.margin_bottom_mm = v;
    }
    if let Some(v) = patch.font_family {
        next.layout.font_family = v.trim().to_string();
    }
    if let Some(v) = patch.font_size_pt {
        next.layout.font_size_pt = v;
    }
    if let Some(v) = patch.leading_pt {
        next.layout.leading_pt = v;
    }
    if let Some(v) = patch.indent_em {
        next.layout.indent_em = v;
    }
    if let Some(v) = patch.text_direction {
        next.layout.text_direction = v;
    }
    if let Some(v) = patch.page_direction {
        next.layout.page_direction = v;
        next.imposition.page_direction = v;
    }
    if let Some(v) = patch.chapter_start {
        next.layout.chapter_start = v;
    }
    if let Some(v) = patch.chapter_break_space_mm {
        next.layout.chapter_break_space_mm = v;
    }
    if let Some(v) = patch.chapter_top_space_mm {
        next.layout.chapter_top_space_mm = v;
    }
    if let Some(v) = patch.chapter_heading_style {
        next.layout.chapter_heading_style = v;
    }
    if let Some(v) = patch.chapter_heading_font {
        next.layout.chapter_heading_font =
            v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.monospace_font {
        next.layout.monospace_font = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.chapter_title_size_pt {
        next.layout.chapter_title_size_pt = v;
    }
    if let Some(v) = patch.chapter_title_case {
        next.layout.chapter_title_case = v;
    }
    if let Some(v) = patch.chapter_title_tracking_em {
        next.layout.chapter_title_tracking_em = v;
    }
    if let Some(v) = patch.accent_color {
        next.layout.accent_color = match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(raw) => Some(
                normalize_hex_color(raw).ok_or_else(|| SessionError::Rejected {
                    reason: ErrorReason::InvalidColor,
                    message: "accent_color must be a 6-digit hex color such as #8B2626".into(),
                })?,
            ),
        };
    }
    if let Some(v) = patch.accent_targets {
        next.layout.accent_targets.apply_patch(v);
    }
    if let Some(v) = patch.chapter_label_mode {
        next.layout.chapter_label_mode = v;
    }
    if let Some(v) = patch.chapter_label_text {
        next.layout.chapter_label_text = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.opening_lead_in {
        next.layout.opening_lead_in = v;
    }
    if let Some(v) = patch.opening_lead_in_words {
        next.layout.opening_lead_in_words = v;
    }
    if let Some(v) = patch.opening_lead_in_style {
        next.layout.opening_lead_in_style = v;
    }
    if let Some(v) = patch.chapter_ornament_gap_mm {
        next.layout.chapter_ornament_gap_mm = v;
    }
    if let Some(v) = patch.chapter_after_space_mm {
        next.layout.chapter_after_space_mm = v;
    }
    if let Some(v) = patch.chapter_heading_ornament_asset {
        next.layout.chapter_heading_ornament_asset = v.and_then(|aid| {
            let trimmed = aid.0.trim().to_string();
            (!trimmed.is_empty()).then_some(AssetId(trimmed))
        });
    }
    if let Some(v) = patch.chapter_heading_ornament_position {
        next.layout.chapter_heading_ornament_position = v;
    }
    if let Some(v) = patch.chapter_heading_ornament_height_mm {
        next.layout.chapter_heading_ornament_height_mm = v;
    }
    if let Some(v) = patch.chapter_heading_ornament_opacity {
        next.layout.chapter_heading_ornament_opacity = v;
    }
    if let Some(v) = patch.include_title_page {
        next.layout.include_title_page = v;
    }
    if let Some(v) = patch.justify {
        next.layout.justify = v;
    }
    if let Some(v) = patch.hyphenate {
        next.layout.hyphenate = v;
    }
    if let Some(v) = patch.widow_orphan_control {
        next.layout.widow_orphan_control = v;
    }
    if let Some(v) = patch.running_headers {
        next.layout.running_headers = v;
    }
    if let Some(v) = patch.page_number_position {
        next.layout.page_number_position = v;
    }
    if let Some(v) = patch.running_head_size_pt {
        next.layout.running_head_size_pt = v;
    }
    if let Some(v) = patch.running_head_case {
        next.layout.running_head_case = v;
    }
    if let Some(v) = patch.running_head_italic {
        next.layout.running_head_italic = v;
    }
    if let Some(v) = patch.running_head_tracking_em {
        next.layout.running_head_tracking_em = v;
    }
    if let Some(v) = patch.running_head_recto {
        next.layout.running_head_recto = v;
    }
    if let Some(v) = patch.scene_break_glyph {
        next.layout.scene_break_glyph = v;
    }
    if let Some(v) = patch.scene_break_asset {
        next.layout.scene_break_asset = v;
    }
    if let Some(v) = patch.scene_break_height_mm {
        next.layout.scene_break_height_mm = v;
    }
    if let Some(v) = patch.title_page_asset {
        if v.is_none() {
            next.layout.title_page_framing = PageArtworkFraming::default();
        }
        next.layout.title_page_asset = v;
    }
    if let Some(fp) = patch.title_page_framing {
        next.layout.title_page_framing.apply_patch(fp);
        if next.layout.title_page_asset.is_none() && !next.layout.title_page_framing.is_default() {
            return Err(SessionError::InvalidInput(
                "title_page_framing requires title_page_asset to be set".into(),
            ));
        }
    }
    for (nid, maybe_asset) in patch.divider_page_assets {
        let Some(node) = work.find_node(nid) else {
            return Err(SessionError::NodeNotFound(nid.0));
        };
        match maybe_asset {
            Some(aid) => {
                if node.children.is_empty() {
                    return Err(SessionError::InvalidInput(format!(
                        "divider_page_assets[{}]: node {} is not a container with a divider page",
                        nid.0, nid.0
                    )));
                }
                next.layout.divider_page_assets.insert(nid, aid);
            }
            None => {
                next.layout.divider_page_assets.remove(&nid);
                next.layout.divider_page_framings.remove(&nid);
            }
        }
    }
    for (nid, maybe_framing) in patch.divider_page_framings {
        let Some(node) = work.find_node(nid) else {
            return Err(SessionError::InvalidInput(format!(
                "divider_page_framings[{}]: literary node {} not found",
                nid.0, nid.0
            )));
        };
        match maybe_framing {
            Some(fp) => {
                if node.children.is_empty() {
                    return Err(SessionError::InvalidInput(format!(
                        "divider_page_framings[{}]: node {} is not a container with a divider page",
                        nid.0, nid.0
                    )));
                }
                let mut merged = next
                    .layout
                    .divider_page_framings
                    .get(&nid)
                    .cloned()
                    .unwrap_or_default();
                merged.apply_patch(fp);
                if merged.is_default() {
                    next.layout.divider_page_framings.remove(&nid);
                } else {
                    if !next.layout.divider_page_assets.contains_key(&nid) {
                        return Err(SessionError::InvalidInput(format!(
                            "divider_page_framings[{}]: divider_page_assets[{}] must be set first",
                            nid.0, nid.0
                        )));
                    }
                    next.layout.divider_page_framings.insert(nid, merged);
                }
            }
            None => {
                next.layout.divider_page_framings.remove(&nid);
            }
        }
    }
    if let Some(v) = patch.include_end_page {
        next.layout.include_end_page = v;
    }
    if let Some(v) = patch.end_page_title {
        next.layout.end_page_title = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.end_page_subtitle {
        next.layout.end_page_subtitle = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = patch.end_page_asset {
        if v.is_none() {
            next.layout.end_page_framing = PageArtworkFraming::default();
        }
        next.layout.end_page_asset = v;
    }
    if let Some(fp) = patch.end_page_framing {
        next.layout.end_page_framing.apply_patch(fp);
        if next.layout.end_page_asset.is_none() && !next.layout.end_page_framing.is_default() {
            return Err(SessionError::InvalidInput(
                "end_page_framing requires end_page_asset to be set".into(),
            ));
        }
    }
    if let Some(mut pages) = patch.added_pages {
        let continued = project.containers_continued_in(vol.id);
        let printing_dividers = volume_printing_dividers(work, vol, &continued);
        let mut used_ids: std::collections::HashSet<String> = pages
            .iter()
            .map(|p| p.id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect();
        let mut seq = 1usize;
        for page in &mut pages {
            page.normalize();
            if page.id.is_empty() {
                loop {
                    let cand = format!("pg-{seq}");
                    seq += 1;
                    if used_ids.insert(cand.clone()) {
                        page.id = cand;
                        break;
                    }
                }
            }
            if let AddedPagePosition::AfterDivider { node_id } = page.position {
                let Some(node) = work.find_node(node_id) else {
                    return Err(SessionError::NodeNotFound(node_id.0));
                };
                if node.children.is_empty() {
                    return Err(SessionError::InvalidInput(format!(
                        "added_pages '{}': node {} is not a container with a divider page",
                        page.id, node_id.0
                    )));
                }
                let already_anchored_here = vol
                    .layout
                    .added_pages
                    .iter()
                    .any(|prev| prev.id == page.id && prev.position == page.position);
                if !printing_dividers.contains(&node_id) && !already_anchored_here {
                    let reason = if continued.contains(&node_id) {
                        format!(
                            "container {} is continued from an earlier physical volume and prints no divider in volume {}",
                            node_id.0, vol.id
                        )
                    } else {
                        format!(
                            "container {} has no printing divider in volume {}",
                            node_id.0, vol.id
                        )
                    };
                    return Err(SessionError::InvalidInput(format!(
                        "added_pages '{}': {reason}",
                        page.id
                    )));
                }
            }
        }
        next.layout.added_pages = pages;
    }
    if let Some(mut v) = patch.drop_cap {
        v.normalize_keys();
        if let DropCapStyle::Typographic {
            ref mut font_family,
            ..
        } = v
            && let Some(f) = font_family.as_mut()
        {
            let trimmed = f.trim().to_string();
            if trimmed.is_empty() {
                *font_family = None;
            } else {
                *f = trimmed;
            }
        }
        next.layout.drop_cap = v;
    }
    if patch.clear_chapter_overrides == Some(true) {
        next.layout.chapter_overrides.clear();
    }
    apply_node_overrides(
        project,
        work,
        &mut next,
        patch.chapter_overrides,
        patch.keep_with_next_blocks,
    )?;

    // Validate candidate settings strictly BEFORE mutating live volume.
    next.toc = next.toc.with_patch(patch.include_toc, patch.toc)?;
    next.layout
        .validate(Some(&work.assets), Some(&project.custom_assets))
        .map_err(SessionError::from)?;

    let will_change = next != *vol;
    Ok((next, will_change))
}

fn apply_node_overrides(
    project: &Project,
    work: &Work,
    next: &mut PhysicalBook,
    chapter_overrides: BTreeMap<NodeId, Option<ChapterOverridePatch>>,
    keep_with_next_blocks: BTreeMap<NodeId, Option<Vec<usize>>>,
) -> Result<(), SessionError> {
    if chapter_overrides.is_empty() && keep_with_next_blocks.is_empty() {
        return Ok(());
    }
    let nodes = work.node_map();
    let mut new_targets = HashSet::new();
    for (nid, maybe_ov) in chapter_overrides {
        if !nodes.contains_key(&nid) {
            return Err(SessionError::NodeNotFound(nid.0));
        }
        match maybe_ov {
            Some(ov_patch) => {
                let prior = next.layout.chapter_overrides.get(&nid);
                let mut merged = prior.cloned().unwrap_or_default();
                if let Some(ld) = ov_patch.leading_delta_pt {
                    merged.leading_delta_pt = ld;
                }
                if let Some(tr) = ov_patch.tracking_em {
                    merged.tracking_em = tr;
                }
                if let Some(dc) = ov_patch.drop_cap_asset {
                    merged.drop_cap_asset = dc;
                }
                let is_noop = merged.leading_delta_pt.abs() < 1e-9
                    && merged.tracking_em.abs() < 1e-9
                    && merged.drop_cap_asset.is_none();
                if is_noop {
                    next.layout.chapter_overrides.remove(&nid);
                } else {
                    if prior.is_none_or(|old| {
                        (merged.leading_delta_pt != 0.0
                            && merged.leading_delta_pt != old.leading_delta_pt)
                            || (merged.tracking_em != 0.0 && merged.tracking_em != old.tracking_em)
                            || (merged.drop_cap_asset.is_some()
                                && merged.drop_cap_asset != old.drop_cap_asset)
                    }) {
                        new_targets.insert(nid);
                    }
                    next.layout.chapter_overrides.insert(nid, merged);
                }
            }
            None => {
                next.layout.chapter_overrides.remove(&nid);
            }
        }
    }
    for (nid, maybe_indices) in keep_with_next_blocks {
        let Some(node) = nodes.get(&nid) else {
            return Err(SessionError::NodeNotFound(nid.0));
        };
        match maybe_indices {
            Some(indices) if !indices.is_empty() => {
                let mut set = BTreeSet::new();
                for idx in indices {
                    let Some(blk) = node.blocks.get(idx) else {
                        return Err(SessionError::InvalidInput(format!(
                            "keep_with_next block index {idx} out of bounds for node {} (len {})",
                            nid.0,
                            node.blocks.len()
                        )));
                    };
                    if !matches!(
                        blk,
                        Block::Paragraph { .. }
                            | Block::Preformatted { .. }
                            | Block::Heading { .. }
                            | Block::SceneBreak
                            | Block::Image { .. }
                    ) {
                        return Err(SessionError::InvalidInput(format!(
                            "keep_with_next block index {idx} on node {} must be a paragraph, preformatted block, heading, scene break, or image",
                            nid.0
                        )));
                    }
                    set.insert(idx);
                }
                let prior = next.layout.keep_with_next_blocks.get(&nid);
                if prior.is_none_or(|old| !set.is_subset(old)) {
                    new_targets.insert(nid);
                }
                next.layout.keep_with_next_blocks.insert(nid, set);
            }
            _ => {
                next.layout.keep_with_next_blocks.remove(&nid);
            }
        }
    }

    // Splits can leave dormant overrides behind. Allow cleanup and keep excluded
    // chapters editable, but direct new settings to the book that prints them.
    if !new_targets.is_empty() {
        for other in project.volumes.iter().filter(|v| v.id != next.id) {
            let leaves = Work::expand_node_ids_with_map(&other.node_ids, &nodes)
                .map_err(SessionError::InvalidInput)?;
            if let Some(id) = leaves.into_iter().find(|id| new_targets.contains(id)) {
                return Err(SessionError::InvalidInput(format!(
                    "node {} belongs to volume {}. Apply its overrides to that volume.",
                    id.0, other.id
                )));
            }
        }
    }
    Ok(())
}

impl QuireSession {
    pub fn set_typography(
        &mut self,
        volume_id: u32,
        patch: TypographyPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        self.set_typography_with_version(volume_id, patch, None)
    }

    /// Applies a typography patch guarded by optional `expected_state_version`.
    pub fn set_typography_with_version(
        &mut self,
        volume_id: u32,
        patch: TypographyPatch,
        expected_state_version: Option<u64>,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut changed = false;
        let res = (|| {
            self.require_editable_work("set_typography")?;
            self.check_expected_state_version(expected_state_version)?;
            {
                let project = self.project_mut()?;
                let (next_vol, will_change) = {
                    let vol = project
                        .volume(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    apply_typography_patch(project, vol, patch)?
                };
                if will_change {
                    snap = Some(super::ProjectSnapshot {
                        action: "set_typography".into(),
                        scope: super::HistoryScope::default(),
                        tree: super::TreeSnapshot::Unchanged,
                        volumes: project.volumes.clone(),
                        image_overrides: project.image_overrides.clone(),
                        work_meta: None,
                        asset_delta: super::AssetDeltaSnapshot::default(),
                        replaced_asset_ids_delta: Vec::new(),
                    });
                    let vol_mut = project
                        .volume_mut(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    *vol_mut = next_vol;
                    changed = true;
                }
            }

            if changed {
                self.invalidate_compiled_volume(volume_id);
            }
            self.get_volume_settings(volume_id)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_typography", &sw, res, |v| {
            format!(
                "vol={} size={}pt leading={}pt",
                v.volume_id, v.layout.font_size_pt, v.layout.leading_pt
            )
        })
    }

    /// Dry-run preview of a typography / book-pages patch, computing before/after
    /// estimated pages, sheets, blank pages, spine thickness, signature plan, and ordered
    /// `book_pages` without mutating session state.
    pub fn preview_typography_impact(
        &self,
        volume_id: u32,
        patch: TypographyPatch,
        expected_state_version: Option<u64>,
    ) -> Result<TypographyPreviewReport, SessionError> {
        self.require_editable_work("set_typography")?;
        self.check_expected_state_version(expected_state_version)?;
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("set_typography"))?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        let continued = project.containers_continued_in(volume_id);

        let before_est = estimate_volume_pagination(work, vol, 1.0, &continued);
        let before_plan = plan_signatures_for_document(before_est.estimated_pages, &vol.imposition);
        let before_pages = before_est.estimated_pages;
        let before_sheets = before_plan.total_sheets;
        let before_blanks = before_plan.blank_pages;

        let (candidate, _) = apply_typography_patch(project, vol, patch)?;

        let after_est = estimate_volume_pagination(work, &candidate, 1.0, &continued);
        let after_plan =
            plan_signatures_for_document(after_est.estimated_pages, &candidate.imposition);
        let after_pages = after_est.estimated_pages;
        let after_sheets = after_plan.total_sheets;
        let after_blanks = after_plan.blank_pages;
        let estimated_spine_mm = crate::structure::estimate_spine_thickness_mm(
            after_plan.padded_pages,
            candidate.paper_caliper_mm,
        );
        let book_pages = build_book_pages_sequence(
            work,
            &candidate,
            &continued,
            &after_plan,
            None,
            Some(&after_est.estimated_page_positions),
            after_pages,
        );

        let structured_warnings: Vec<_> = after_est
            .expanded_ids
            .iter()
            .filter_map(|&id| crate::typeset::chapter_leading_warning(&candidate.layout, id))
            .collect();
        Ok(TypographyPreviewReport {
            volume_id,
            state_version: self.state_version,
            before_pages,
            after_pages,
            delta_pages: after_pages as isize - before_pages as isize,
            before_sheets,
            after_sheets,
            delta_sheets: after_sheets as isize - before_sheets as isize,
            before_blanks,
            after_blanks,
            estimated_spine_mm,
            estimated_signature_plan: after_plan,
            book_pages,
            warnings: structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect(),
            structured_warnings,
        })
    }

    pub fn set_imposition(
        &mut self,
        volume_id: u32,
        patch: ImpositionPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut changed = false;
        let mut invalidate_pdf = false;
        let res = (|| {
            let mut updated_imposition: Option<(ImpositionSpec, f64)> = None;
            let compiled_total_pages = self
                .project
                .as_ref()
                .and_then(|p| p.pdf_source().map(|i| i.page_count))
                .or_else(|| {
                    self.compiled_cache
                        .get(&volume_id)
                        .map(|c| c.diagnostics.total_pages)
                });
            {
                let project = self.project_mut()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let mut next_imp = vol.imposition.clone();
                let mut next_caliper = vol.paper_caliper_mm;

                if let Some(v) = patch.sheet_width_mm {
                    next_imp.sheet_width_mm = v;
                }
                if let Some(v) = patch.sheet_height_mm {
                    next_imp.sheet_height_mm = v;
                }
                if let Some(v) = patch.format {
                    next_imp.format = v;
                }
                if let Some(v) = patch.sheets_per_signature {
                    next_imp.sheets_per_signature = v;
                }
                if let Some(v) = patch.balance_signatures {
                    next_imp.balance_signatures = v;
                }
                if let Some(v) = patch.uniform_signatures {
                    next_imp.uniform_signatures = v;
                }
                if let Some(v) = patch.custom_signatures {
                    next_imp.custom_signatures = v;
                }
                if let Some(v) = patch.flip_edge {
                    next_imp.flip_edge = v;
                }
                if let Some(v) = patch.duplex_mode {
                    next_imp.duplex_mode = v;
                }
                if let Some(v) = patch.reverse_manual_backs {
                    next_imp.reverse_manual_backs = v;
                }
                if let Some(v) = patch.creep_mm {
                    next_imp.creep_mm = v;
                }
                if let Some(v) = patch.creep_mode {
                    next_imp.creep_mode = v;
                }
                if let Some(v) = patch.back_offset_x_mm {
                    next_imp.back_offset_x_mm = v;
                }
                if let Some(v) = patch.back_offset_y_mm {
                    next_imp.back_offset_y_mm = v;
                }
                if let Some(v) = patch.sheet_margin_mm {
                    next_imp.sheet_margin_mm = v;
                }
                if let Some(v) = patch.scaling_mode {
                    next_imp.scaling_mode = v;
                }
                if let Some(v) = patch.page_positioning {
                    next_imp.page_positioning = v;
                }
                if let Some(v) = patch.fold_marks {
                    next_imp.fold_marks = v;
                }
                if let Some(v) = patch.trim_marks {
                    next_imp.trim_marks = v;
                }
                if let Some(v) = patch.collation_marks {
                    next_imp.collation_marks = v;
                }
                if let Some(v) = patch.spine_bounds_marks {
                    next_imp.spine_bounds_marks = v;
                }
                if let Some(v) = patch.mark_tone {
                    next_imp.mark_tone = v;
                }
                if let Some(v) = patch.mark_line_style {
                    next_imp.mark_line_style = v;
                }
                if let Some(sm) = patch.sewing_marks {
                    if let Some(m) = sm.mode {
                        next_imp.sewing_marks.mode = m;
                    }
                    if let Some(s) = sm.stations {
                        next_imp.sewing_marks.stations = s;
                    }
                    if let Some(mm) = sm.margin_mm {
                        next_imp.sewing_marks.margin_mm = mm;
                    }
                    if let Some(tw) = sm.tape_width_mm {
                        next_imp.sewing_marks.tape_width_mm = tw;
                    }
                    if let Some(st) = sm.style {
                        next_imp.sewing_marks.style = st;
                    }
                }
                if let Some(v) = patch.page_direction {
                    next_imp.page_direction = v;
                }
                if let Some(v) = patch.blank_placement {
                    next_imp.blank_placement = v;
                }
                if let Some(v) = patch.front_flyleaves {
                    next_imp.front_flyleaves = v;
                }
                if let Some(v) = patch.back_flyleaves {
                    next_imp.back_flyleaves = v;
                }
                if let Some(v) = patch.page_range {
                    next_imp.page_range = v.and_then(|s| {
                        let t = s.trim().to_string();
                        (!t.is_empty()).then_some(t)
                    });
                }
                if let Some(v) = patch.source_rotation {
                    next_imp.source_rotation = v;
                }
                if let Some(v) = patch.paper_caliper_mm {
                    BOUNDS.imposition.paper_caliper_mm.check(
                        "paper_caliper_mm",
                        v,
                        Some(RangeUnit::Mm),
                    )?;
                    next_caliper = v;
                }

                next_imp.validate().map_err(SessionError::from)?;
                if let (Some(raw_range), Some(total_pages)) =
                    (next_imp.page_range.as_deref(), compiled_total_pages)
                {
                    parse_page_range(raw_range, total_pages).map_err(SessionError::InvalidInput)?;
                }

                let is_pdf = project.is_pdf();
                let (will_change, layout_dir_sync) = {
                    let vol_ref = project
                        .volume(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    let dir_sync = patch.page_direction.is_some()
                        && vol_ref.layout.page_direction != next_imp.page_direction;
                    let differs = vol_ref.imposition != next_imp
                        || (vol_ref.paper_caliper_mm - next_caliper).abs() > 1e-9
                        || dir_sync;
                    (differs, dir_sync)
                };
                if will_change {
                    snap = Some(super::ProjectSnapshot {
                        action: "set_imposition".into(),
                        scope: super::HistoryScope::default(),
                        tree: super::TreeSnapshot::Unchanged,
                        volumes: project.volumes.clone(),
                        image_overrides: project.image_overrides.clone(),
                        work_meta: None,
                        asset_delta: super::AssetDeltaSnapshot::default(),
                        replaced_asset_ids_delta: Vec::new(),
                    });
                    let vol_mut = project
                        .volume_mut(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    if patch.page_direction.is_some() {
                        vol_mut.layout.page_direction = next_imp.page_direction;
                    }
                    vol_mut.imposition = next_imp.clone();
                    vol_mut.paper_caliper_mm = next_caliper;
                    changed = true;
                    invalidate_pdf = layout_dir_sync && !is_pdf;
                    updated_imposition = Some((next_imp, next_caliper));
                }
            }

            if changed {
                if invalidate_pdf {
                    self.invalidate_compiled_volume(volume_id);
                } else {
                    self.invalidate_nudge_volume(volume_id);
                    if let (Some(cached), Some((imp, caliper))) =
                        (self.compiled_cache.get_mut(&volume_id), updated_imposition)
                        && let Some(project) = self.project.as_ref()
                        && let Some(vol) = project.volume(volume_id)
                    {
                        refresh_imposition_diagnostics(
                            &mut cached.diagnostics,
                            &vol.layout,
                            project.pdf_source(),
                            &imp,
                            caliper,
                        );
                    }
                }
            }
            self.get_volume_settings(volume_id)
        })();
        if res.is_ok()
            && changed
            && let Some(s) = snap
        {
            self.push_snapshot(s);
        }
        self.record_result("set_imposition", &sw, res, |v| {
            let mode = match v.imposition.creep_mode {
                CreepMode::Manual => "manual",
                CreepMode::Auto => "auto",
            };
            format!(
                "vol={} sig_sheets={} creep={}mm({})",
                v.volume_id,
                v.imposition.sheets_per_signature,
                format_f64_compact(v.imposition_summary.effective_creep_mm),
                mode
            )
        })
    }

    /// Explicit, reversible helper that applies subtle per-chapter `leading_delta_pt` / `tracking_em`
    /// overrides strictly to chapters flagged with 1–4 line trailing pages, re-compiles to verify
    /// exact impact, keeps ONLY overrides that actually resolved their chapter, and leaves live
    /// state completely untouched on `dry_run = true` or compile error.
    pub fn nudge_trailing_pages(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
    ) -> Result<NudgeReport, SessionError> {
        self.nudge_trailing_pages_with_version(
            volume_id,
            max_leading_delta_pt,
            max_tracking_em,
            dry_run,
            None,
        )
    }

    pub fn nudge_trailing_pages_with_version(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
        expected_state_version: Option<u64>,
    ) -> Result<NudgeReport, SessionError> {
        let sw = Stopwatch::start();
        let mut snap = None;
        let mut committed_any = false;
        let res = (|| {
            self.require_editable_work("nudge_trailing_pages")?;
            self.check_expected_state_version(expected_state_version)?;
            BOUNDS.nudge.max_leading_delta_pt.check(
                "max_leading_delta_pt",
                max_leading_delta_pt,
                None,
            )?;
            BOUNDS
                .nudge
                .max_tracking_em
                .check("max_tracking_em", max_tracking_em, None)?;
            let max_leading_bits = normalized_f64_bits(max_leading_delta_pt);
            let max_tracking_bits = normalized_f64_bits(max_tracking_em);
            let cache_matches = self.nudge_cache.as_ref().is_some_and(|c| {
                c.volume_id == volume_id
                    && c.state_version == self.state_version
                    && c.max_leading_bits == max_leading_bits
                    && c.max_tracking_bits == max_tracking_bits
            });
            if dry_run && cache_matches {
                let mut report = self
                    .nudge_cache
                    .as_ref()
                    .expect("checked cache_matches")
                    .report
                    .clone();
                report.dry_run = true;
                return Ok(report);
            }
            if !dry_run && cache_matches {
                let cached = self.nudge_cache.take().expect("checked cache_matches");
                if cached.resolved_overrides.is_empty() {
                    return Ok(NudgeReport {
                        dry_run: false,
                        after_pages: cached.report.before_pages,
                        after_short_trailing: cached.report.before_short_trailing,
                        after_sheets: cached.report.before_sheets,
                        ..cached.report
                    });
                }
                snap = self.capture_meta_snapshot("nudge_trailing_pages");
                {
                    let project = self.project_mut()?;
                    let vol = project
                        .volume_mut(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    for &(nid, ld, td) in &cached.resolved_overrides {
                        let entry = vol.layout.chapter_overrides.entry(nid).or_default();
                        entry.leading_delta_pt = ld;
                        entry.tracking_em = td;
                    }
                }
                committed_any = true;
                if let Some(compiled_book) = cached.compiled_final {
                    self.bump_state_version();
                    self.insert_compiled_book(volume_id, compiled_book);
                    return Ok(NudgeReport {
                        dry_run: false,
                        state_version: self.state_version,
                        ..cached.report
                    });
                }
                self.invalidate_compiled_volume(volume_id);
                let final_after = self.compile_and_inspect(volume_id)?;
                return Ok(NudgeReport {
                    dry_run: false,
                    after_pages: final_after.total_pages,
                    after_short_trailing: final_after.short_trailing_pages.len(),
                    after_sheets: final_after.signature_plan.total_sheets,
                    state_version: self.state_version,
                    ..cached.report
                });
            }

            let before = self.compile_and_inspect(volume_id)?;
            let layout = &self
                .project()?
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?
                .layout;
            let is_same_page = layout.chapter_start == ChapterStart::SamePage;

            // Never propose a reduction past solid leading, even after rounding a nudge.
            let available_lead =
                max_leading_delta_pt.min(crate::typeset::markup::body_leading_gap_pt(layout));
            let max_lead = max_leading_delta_pt;
            let max_track = max_tracking_em;

            // Look up chapter page lengths so long chapters receive a proportionally gentler nudge.
            let pages_by_chapter: BTreeMap<NodeId, usize> = before
                .chapters
                .iter()
                .map(|c| (c.node_id, c.end_page.saturating_sub(c.start_page) + 1))
                .collect();

            let mut planned: Vec<(NodeId, String, usize, f64, f64)> = Vec::new();
            if max_lead > 1e-6 || max_track > 1e-6 {
                for stp in &before.short_trailing_pages {
                    let ch_pages = pages_by_chapter
                        .get(&stp.node_id)
                        .copied()
                        .unwrap_or(4)
                        .max(2) as f64;
                    let raw_lead = (stp.trailing_lines as f64 * 0.65) / ch_pages;
                    let (lead_delta, frac) = if max_lead > 1e-6 {
                        let min_lead = 0.12_f64.min(max_lead);
                        let needed_lead = raw_lead.clamp(min_lead, max_lead);
                        let f = (needed_lead / max_lead).clamp(0.25, 1.0);
                        let rounded = (needed_lead * 100.0).round() / 100.0;
                        (-rounded.min(available_lead), f)
                    } else {
                        (0.0, (raw_lead / 0.5).clamp(0.25, 1.0))
                    };
                    let track_delta = -((max_track * frac * 10000.0).round() / 10000.0);
                    if lead_delta.abs() > 1e-6 || track_delta.abs() > 1e-6 {
                        planned.push((
                            stp.node_id,
                            stp.title.clone(),
                            stp.trailing_lines,
                            lead_delta,
                            track_delta,
                        ));
                    }
                }
            }

            if planned.is_empty() {
                let report = NudgeReport {
                    dry_run,
                    volume_id,
                    before_pages: before.total_pages,
                    after_pages: before.total_pages,
                    before_short_trailing: before.short_trailing_pages.len(),
                    after_short_trailing: before.short_trailing_pages.len(),
                    before_sheets: before.signature_plan.total_sheets,
                    after_sheets: before.signature_plan.total_sheets,
                    actions: Vec::new(),
                    warnings: Vec::new(),
                    structured_warnings: Vec::new(),
                    state_version: self.state_version,
                };
                if dry_run {
                    self.nudge_cache = Some(CachedNudgePreview {
                        volume_id,
                        state_version: self.state_version,
                        max_leading_bits,
                        max_tracking_bits,
                        report: report.clone(),
                        resolved_overrides: Vec::new(),
                        compiled_final: None,
                    });
                }
                return Ok(report);
            }

            let compiled_candidate = {
                let project = self.project()?;
                let mut candidate_vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?
                    .clone();
                for &(nid, _, _, ld, td) in &planned {
                    let entry = candidate_vol
                        .layout
                        .chapter_overrides
                        .entry(nid)
                        .or_default();
                    entry.leading_delta_pt = ld;
                    entry.tracking_em = td;
                }
                let (_, _, max_actual_pages_override) = self.effective_compile_limits();
                let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("nudge_trailing_pages"))?;
                let continued = project.containers_continued_in(volume_id);
                let mut compiled = compile_book_with_cache(
                    work,
                    &candidate_vol,
                    &self.fonts,
                    &project.custom_assets,
                    &project.image_overrides,
                    &candidate_vol.imposition,
                    &CompileOptions {
                        library: shared_library(),
                        memory_profile: self.memory_profile,
                        max_actual_pages_override,
                        continued_containers: &continued,
                    },
                    Some(&mut self.prepared_asset_cache),
                )?;
                append_unassigned_chapter_warning(
                    project,
                    &self.exclusions.ids,
                    &mut compiled.diagnostics,
                );
                compiled
            };

            let after_pass1 = compiled_candidate.diagnostics.clone();
            let remaining_ids: std::collections::HashSet<NodeId> = after_pass1
                .short_trailing_pages
                .iter()
                .map(|s| s.node_id)
                .collect();

            let mut actions: Vec<NudgeAction> = planned
                .iter()
                .map(|(nid, title, lines, ld, td)| NudgeAction {
                    node_id: *nid,
                    title: title.clone(),
                    before_trailing_lines: *lines,
                    leading_delta_pt: *ld,
                    tracking_em: *td,
                    resolved: !remaining_ids.contains(nid),
                })
                .collect();

            let mut structured_warnings = Vec::new();
            // Under `chapter_start = same_page`, tightening earlier chapters reflows downstream chapters
            // and can create as many new short pages as it removes. Guard against non-improving churn.
            let same_page_no_net_gain = is_same_page
                && after_pass1.short_trailing_pages.len() >= before.short_trailing_pages.len();
            if same_page_no_net_gain {
                structured_warnings.push(StructuredWarning::nudge_same_page_skipped(
                    before.short_trailing_pages.len(),
                    after_pass1.short_trailing_pages.len(),
                ));
                for act in &mut actions {
                    act.resolved = false;
                }
            }

            let resolved_overrides: Vec<(NodeId, f64, f64)> = actions
                .iter()
                .filter(|a| a.resolved)
                .map(|a| (a.node_id, a.leading_delta_pt, a.tracking_em))
                .collect();
            let had_unresolved = resolved_overrides.len() < actions.len();

            let warnings = structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();
            if dry_run {
                let final_after = if same_page_no_net_gain || resolved_overrides.is_empty() {
                    before.clone()
                } else {
                    after_pass1
                };
                let report = NudgeReport {
                    dry_run: true,
                    volume_id,
                    before_pages: before.total_pages,
                    after_pages: final_after.total_pages,
                    before_short_trailing: before.short_trailing_pages.len(),
                    after_short_trailing: final_after.short_trailing_pages.len(),
                    before_sheets: before.signature_plan.total_sheets,
                    after_sheets: final_after.signature_plan.total_sheets,
                    actions,
                    warnings,
                    structured_warnings,
                    state_version: self.state_version,
                };
                let compiled_final = if !had_unresolved
                    && !resolved_overrides.is_empty()
                    && self.memory_profile != MemoryProfile::LowMemory
                {
                    Some(compiled_candidate)
                } else {
                    None
                };
                self.nudge_cache = Some(CachedNudgePreview {
                    volume_id,
                    state_version: self.state_version,
                    max_leading_bits,
                    max_tracking_bits,
                    report: report.clone(),
                    resolved_overrides,
                    compiled_final,
                });
                return Ok(report);
            }

            // Commit ONLY overrides that actually resolved a short trailing page (never leave useless no-op overrides).
            let final_after = if !resolved_overrides.is_empty() {
                snap = self.capture_meta_snapshot("nudge_trailing_pages");
                {
                    let project = self.project_mut()?;
                    let vol = project
                        .volume_mut(volume_id)
                        .ok_or(SessionError::VolumeNotFound(volume_id))?;
                    for &(nid, ld, td) in &resolved_overrides {
                        let entry = vol.layout.chapter_overrides.entry(nid).or_default();
                        entry.leading_delta_pt = ld;
                        entry.tracking_em = td;
                    }
                }
                committed_any = true;
                if had_unresolved {
                    self.invalidate_compiled_volume(volume_id);
                    self.compile_and_inspect(volume_id)?
                } else {
                    self.invalidate_nudge_volume(volume_id);
                    self.insert_compiled_book(volume_id, compiled_candidate);
                    after_pass1
                }
            } else {
                before.clone()
            };

            Ok(NudgeReport {
                dry_run: false,
                volume_id,
                before_pages: before.total_pages,
                after_pages: final_after.total_pages,
                before_short_trailing: before.short_trailing_pages.len(),
                after_short_trailing: final_after.short_trailing_pages.len(),
                before_sheets: before.signature_plan.total_sheets,
                after_sheets: final_after.signature_plan.total_sheets,
                actions,
                warnings,
                structured_warnings,
                state_version: self.state_version,
            })
        })();
        if res.is_ok() {
            if !dry_run
                && committed_any
                && let Some(s) = snap
            {
                self.push_snapshot(s);
            }
        } else if committed_any
            && let Some(s) = snap
            && let Some(project) = self.project.as_mut()
        {
            project.volumes = s.volumes;
            self.invalidate_compiled_volume(volume_id);
        }
        self.record_result("nudge_trailing_pages", &sw, res, |r| {
            format!(
                "vol={volume_id} dry_run={dry_run} pages={}->{} short={}->{}",
                r.before_pages, r.after_pages, r.before_short_trailing, r.after_short_trailing
            )
        })
    }

    /// Fast single-chapter preview (default 1st chapter of `volume_id`, up to `max_pages` pages)
    /// rendered with the active volume's exact layout settings for rapid visual iteration.
    pub fn preview_chapter(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        format: PreviewFormat,
    ) -> Result<ChapterPreview, SessionError> {
        self.preview_chapter_window(volume_id, node_id, max_pages, 0, false, format)
    }

    /// Sliding-window single-chapter preview starting at 0-based `page_offset`.
    /// When `allow_unassigned` is `true`, excluded/boilerplate chapters can also be previewed
    /// using `volume_id`'s typography settings.
    pub fn preview_chapter_window(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        format: PreviewFormat,
    ) -> Result<ChapterPreview, SessionError> {
        self.preview_chapter_window_capped(
            volume_id,
            node_id,
            max_pages,
            page_offset,
            allow_unassigned,
            format,
            BOUNDS.preview_pages.max,
        )
    }

    /// Sliding-window single-chapter preview starting at 0-based `page_offset`, with optional
    /// named special-page selector (`TitlePage`, `DividerPage`, `AddedPage`, `EndPage`).
    #[allow(clippy::too_many_arguments)]
    pub fn preview_chapter_with_page_kind(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        format: PreviewFormat,
        page_kind: Option<PreviewPageKind>,
    ) -> Result<ChapterPreview, SessionError> {
        self.preview_chapter_with_selector(
            volume_id,
            node_id,
            max_pages,
            page_offset,
            allow_unassigned,
            format,
            page_kind,
            None,
        )
    }

    /// Sliding-window single-chapter preview with full special-page and added-page selector.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_chapter_with_selector(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        format: PreviewFormat,
        page_kind: Option<PreviewPageKind>,
        added_page_id: Option<&str>,
    ) -> Result<ChapterPreview, SessionError> {
        let Some(kind) = page_kind else {
            if added_page_id.is_some() {
                return Err(SessionError::InvalidInput(
                    "added_page_id requires page_kind 'added_page'".into(),
                ));
            }
            return self.preview_chapter_window(
                volume_id,
                node_id,
                max_pages,
                page_offset,
                allow_unassigned,
                format,
            );
        };
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("preview_chapter")?;
            if page_offset > 0 {
                return Err(SessionError::InvalidInput(
                    "page_offset must be 0 when page_kind is set".into(),
                ));
            }
            BOUNDS.preview_pages.check("max_pages", max_pages, None)?;
            let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("preview_chapter"))?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            match kind {
                PreviewPageKind::TitlePage | PreviewPageKind::EndPage => {
                    if node_id.is_some() || added_page_id.is_some() {
                        return Err(SessionError::InvalidInput(
                            "page_kind 'title_page' and 'end_page' do not accept 'node_id' or 'added_page_id'".into(),
                        ));
                    }
                    Ok(preview_special_page_with_cache(
                        work,
                        vol,
                        kind,
                        &self.fonts,
                        shared_library(),
                        &project.custom_assets,
                        &project.image_overrides,
                        format,
                        self.memory_profile,
                        Some(&mut self.prepared_asset_cache),
                    )?)
                }
                PreviewPageKind::AddedPage => {
                    if node_id.is_some() {
                        return Err(SessionError::InvalidInput(
                            "page_kind 'added_page' does not accept 'node_id'".into(),
                        ));
                    }
                    let pid = added_page_id
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            SessionError::InvalidInput(
                                "page_kind 'added_page' requires 'added_page_id'".into(),
                            )
                        })?;
                    let page = vol
                        .layout
                        .added_pages
                        .iter()
                        .find(|p| p.id == pid)
                        .ok_or_else(|| {
                            SessionError::InvalidInput(format!(
                                "added page '{pid}' not found in volume {volume_id}"
                            ))
                        })?;
                    Ok(preview_added_page_with_cache(
                        work,
                        vol,
                        page,
                        &self.fonts,
                        shared_library(),
                        &project.custom_assets,
                        &project.image_overrides,
                        format,
                        self.memory_profile,
                        Some(&mut self.prepared_asset_cache),
                    )?)
                }
                PreviewPageKind::DividerPage => {
                    if added_page_id.is_some() {
                        return Err(SessionError::InvalidInput(
                            "page_kind 'divider_page' does not accept 'added_page_id'".into(),
                        ));
                    }
                    let cid = node_id.ok_or_else(|| {
                        SessionError::InvalidInput(
                            "page_kind 'divider_page' requires a container 'node_id'".into(),
                        )
                    })?;
                    let raw_node = work
                        .find_node(cid)
                        .ok_or(SessionError::NodeNotFound(cid.0))?;
                    if raw_node.children.is_empty() || !raw_node.blocks.is_empty() {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not a container with a divider page",
                            cid.0
                        )));
                    }
                    if project.containers_continued_in(volume_id).contains(&cid) {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is continued from an earlier physical volume and has no divider page in volume {volume_id}",
                            cid.0
                        )));
                    }
                    let vol_expanded = work
                        .expand_node_ids(&vol.node_ids)
                        .map_err(SessionError::InvalidInput)?;
                    let expanded = work
                        .expand_node_ids(&[cid])
                        .map_err(SessionError::InvalidInput)?;
                    if !allow_unassigned && !expanded.iter().any(|leaf| vol_expanded.contains(leaf))
                    {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not assigned to physical volume {volume_id}",
                            cid.0
                        )));
                    }
                    Ok(preview_divider_page_with_cache(
                        work,
                        vol,
                        raw_node,
                        &self.fonts,
                        shared_library(),
                        &project.custom_assets,
                        &project.image_overrides,
                        format,
                        self.memory_profile,
                        Some(&mut self.prepared_asset_cache),
                    )?)
                }
            }
        })();
        self.record_result("preview_chapter", &sw, res, |p| {
            format!(
                "vol={volume_id} page_kind={kind:?} node={} format={:?} pages={}",
                p.node_id.0, p.format, p.rendered_pages
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn preview_chapter_window_capped(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        max_pages: usize,
        page_offset: usize,
        allow_unassigned: bool,
        format: PreviewFormat,
        max_allowed_pages: usize,
    ) -> Result<ChapterPreview, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("preview_chapter")?;
            IntBound {
                max: max_allowed_pages,
                ..BOUNDS.preview_pages
            }
            .check("max_pages", max_pages, None)?;
            let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
            let work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("preview_chapter"))?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let vol_expanded = work
                .expand_node_ids(&vol.node_ids)
                .map_err(SessionError::InvalidInput)?;
            let container = node_id.and_then(|id| {
                work.find_node(id)
                    .filter(|n| !n.children.is_empty() && n.blocks.is_empty())
                    .map(|n| (id, n))
            });
            // A container continued from an earlier book prints no divider here (compile
            // suppresses it), so its first chapter in this book is previewed instead.
            let mut continued_leaf = None;
            if let Some((id, raw_node)) = container {
                let expanded = work
                    .expand_node_ids(&[id])
                    .map_err(SessionError::InvalidInput)?;
                if project.containers_continued_in(volume_id).contains(&id) {
                    continued_leaf = expanded
                        .iter()
                        .copied()
                        .find(|leaf| vol_expanded.contains(leaf));
                }
                if continued_leaf.is_none() {
                    if !allow_unassigned && !expanded.iter().any(|leaf| vol_expanded.contains(leaf))
                    {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not assigned to physical volume {volume_id}",
                            id.0
                        )));
                    }
                    let preview = preview_divider_page_with_cache(
                        work,
                        vol,
                        raw_node,
                        &self.fonts,
                        shared_library(),
                        &project.custom_assets,
                        &project.image_overrides,
                        format,
                        self.memory_profile,
                        Some(&mut self.prepared_asset_cache),
                    )?;
                    return Ok(preview);
                }
            }
            let target_id = match continued_leaf.or(node_id) {
                Some(id) => {
                    let expanded = work
                        .expand_node_ids(&[id])
                        .map_err(SessionError::InvalidInput)?;
                    let first = *expanded.first().ok_or(SessionError::NodeNotFound(id.0))?;
                    if !allow_unassigned && !vol_expanded.contains(&first) {
                        return Err(SessionError::InvalidInput(format!(
                            "node {} is not assigned to physical volume {volume_id}",
                            id.0
                        )));
                    }
                    first
                }
                None => *vol_expanded
                    .first()
                    .ok_or(SessionError::EmptyVolume(volume_id))?,
            };
            let node = work
                .find_node(target_id)
                .ok_or(SessionError::NodeNotFound(target_id.0))?;

            let preview = preview_chapter_window_with_cache(
                work,
                vol,
                node,
                &self.fonts,
                shared_library(),
                &project.custom_assets,
                &project.image_overrides,
                max_pages,
                page_offset,
                format,
                self.memory_profile,
                Some(&mut self.prepared_asset_cache),
            )?;
            Ok(preview)
        })();
        self.record_result("preview_chapter", &sw, res, |p| {
            format!(
                "vol={volume_id} node={} offset={} format={:?} pages={}/{}",
                p.node_id.0, p.page_offset, p.format, p.rendered_pages, p.total_chapter_pages
            )
        })
    }

    pub fn compile_and_inspect(&mut self, volume_id: u32) -> Result<BookDiagnostics, SessionError> {
        let sw = Stopwatch::start();
        let mut cache_hit = false;
        let res = (|| {
            let (max_words, max_pages, max_actual_pages_override) = self.effective_compile_limits();
            let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;

            vol.imposition.validate().map_err(SessionError::from)?;

            let work = match &project.source {
                ProjectSource::PreTypesetPdf(pdf) => {
                    return Ok(analyze_pdf_document(
                        &pdf.info,
                        vol,
                        &vol.imposition,
                        &pdf.import_warnings,
                    ));
                }
                ProjectSource::Literary(w) => w,
            };

            vol.layout
                .validate(Some(&work.assets), Some(&project.custom_assets))
                .map_err(SessionError::from)?;
            vol.toc.validate().map_err(SessionError::from)?;

            let max_actual = match max_actual_pages_override {
                Some(0) => usize::MAX,
                Some(n) => n,
                None => self.memory_profile.max_actual_compile_pages(),
            };
            // Fast path: when compile limits have not changed since this volume was compiled, all
            // pre-compile word/page/table guardrails already passed for this exact project state.
            if self.compiled_limits_rev.get(&volume_id) == Some(&self.compile_limits_rev)
                && let Some(cached) = self.compiled_cache.get(&volume_id)
                && cached.diagnostics.total_pages <= max_actual
            {
                cache_hit = true;
                return Ok(cached.diagnostics.clone());
            }

            // Pre-compile memory/size guardrail using the exact same volume estimator as `inspect_structure`
            // so compiling an unsplit 2.7M-word webnovel, pathological trim/font, or giant multi-thousand-cell
            // table returns an actionable error in milliseconds before Typst allocates RAM.
            let continued = project.containers_continued_in(volume_id);
            let estimate = estimate_volume_pagination(work, vol, 1.0, &continued);
            if estimate.words > max_words || estimate.estimated_pages > max_pages {
                return Err(SessionError::VolumeTooLarge {
                    volume_id,
                    words: estimate.words,
                    estimated_pages: estimate.estimated_pages,
                    max_words,
                    max_pages,
                });
            }
            let (max_single_table_cells, max_table_cells) = if max_actual_pages_override == Some(0)
            {
                (usize::MAX, usize::MAX)
            } else {
                (
                    self.memory_profile.max_single_table_cells(),
                    self.memory_profile.max_compile_table_cells(),
                )
            };
            let (table_cells, max_single_cells) =
                crate::structure::count_volume_table_cells(work, vol);
            if max_single_cells > max_single_table_cells {
                return Err(SessionError::VolumeTablesTooLarge {
                    volume_id,
                    table_cells: max_single_cells,
                    max_table_cells: max_single_table_cells,
                    words: estimate.words,
                    estimated_pages: estimate.estimated_pages,
                    max_words,
                    max_pages,
                });
            }
            if table_cells > max_table_cells {
                return Err(SessionError::VolumeTablesTooLarge {
                    volume_id,
                    table_cells,
                    max_table_cells,
                    words: estimate.words,
                    estimated_pages: estimate.estimated_pages,
                    max_words,
                    max_pages,
                });
            }

            if let Some(cached) = self.compiled_cache.get(&volume_id)
                && cached.diagnostics.total_pages <= max_actual
            {
                let diag = cached.diagnostics.clone();
                self.compiled_limits_rev
                    .insert(volume_id, self.compile_limits_rev);
                cache_hit = true;
                return Ok(diag);
            }

            if self.memory_profile == MemoryProfile::LowMemory {
                // Keep at most the active volume's compiled PDF in memory under LowMemory mode.
                self.compiled_cache.clear();
                self.compiled_limits_rev.clear();
                self.loaded_pdf_cache = None;
            }

            let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let ProjectSource::Literary(work) = &project.source else {
                unreachable!("PDF projects returned earlier");
            };
            let mut compiled = compile_book_with_cache(
                work,
                vol,
                &self.fonts,
                &project.custom_assets,
                &project.image_overrides,
                &vol.imposition,
                &CompileOptions {
                    library: shared_library(),
                    memory_profile: self.memory_profile,
                    max_actual_pages_override,
                    continued_containers: &continued,
                },
                Some(&mut self.prepared_asset_cache),
            )?;

            append_unassigned_chapter_warning(
                project,
                &self.exclusions.ids,
                &mut compiled.diagnostics,
            );

            let diag = compiled.diagnostics.clone();
            self.insert_compiled_book(volume_id, compiled);
            Ok(diag)
        })();
        self.record_result("compile_book", &sw, res, |d| {
            format!(
                "vol={volume_id} {}pages={} sheets={} blank_versos={} short_trailing={} widows={}",
                if cache_hit { "cached=true " } else { "" },
                d.total_pages,
                d.signature_plan.total_sheets,
                d.blank_verso_pages.len(),
                d.short_trailing_pages.len(),
                d.widows_and_orphans.len()
            )
        })
    }
}

fn append_unassigned_chapter_warning(
    project: &Project,
    excluded: &BTreeSet<NodeId>,
    diagnostics: &mut BookDiagnostics,
) {
    let unassigned = unassigned_non_boilerplate_nodes_excluding(project, excluded);
    if !unassigned.is_empty() {
        diagnostics.push_structured_warning(StructuredWarning::unassigned_chapters(
            unassigned.len(),
            &unassigned,
        ));
    }
}
