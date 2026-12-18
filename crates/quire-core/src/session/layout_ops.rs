use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::diagnostics::{
    BookDiagnostics, StructuredWarning, analyze_pdf_document, refresh_imposition_diagnostics,
};
use crate::error::RangeUnit;
use crate::error::{ErrorReason, SessionError, SpecError};
use crate::impose::{
    ImpositionSpec, plan::checked_page_range, plan_signatures_for_document, upright_page_scale,
};
use crate::model::bounds::{BOUNDS, IntBound, MAX_PAGE_SUBTITLE_CHARS, MAX_PAGE_TITLE_CHARS};
use crate::model::{
    AddedPagePosition, AssetId, Block, CreepMode, DropCapStyle, LayoutSpec, NodeId,
    PageArtworkFraming, PageSizeMode, PhysicalBook, ProjectSource, Work, checked_language_tag,
    format_f64_compact, normalize_hex_color, validate_text_field,
};
use crate::structure::{
    build_book_pages_sequence, estimate_volume_pagination, subtitles,
    unassigned_non_boilerplate_nodes_excluding, volume_printing_dividers,
};
use crate::trace::Stopwatch;
use crate::typeset::{
    ChapterPreview, CompileOptions, MemoryProfile, PreviewFormat, PreviewPageKind,
    compile_book_with_cache, preview_added_page_with_cache, preview_chapter_window_with_cache,
    preview_divider_page_with_cache, preview_special_page_with_cache, shared_library,
};

use super::{
    ChapterOverridePatch, ImpositionPatch, Project, QuireSession, TypographyPatch,
    TypographyPreviewReport, VolumeSettingsView,
};

fn optional_title_line(
    text: Option<String>,
    field: &str,
    max_chars: usize,
) -> Result<Option<String>, SessionError> {
    let cleaned = text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(line) = &cleaned {
        validate_text_field(line, field, max_chars)?;
        if line.chars().any(char::is_control) {
            return Err(SessionError::InvalidInput(format!(
                "{field} must not contain control characters"
            )));
        }
    }
    Ok(cleaned)
}

/// After a fold change, turns the sheet when that keeps the book's page: a Fit page takes the
/// only orientation with room for the smallest page, else keeps its shape (portrait, landscape
/// or square, then the closest proportions); a fixed page prints largest. A tie keeps the sheet
/// as it is.
fn turned_for_page(imposition: ImpositionSpec, layout: &LayoutSpec) -> ImpositionSpec {
    let turned = imposition.turned();
    let (width, height) = (layout.trim_width_mm, layout.trim_height_mm);
    let better = match layout.page_size {
        PageSizeMode::FitSheet => match (
            LayoutSpec::fit_room_clears_floor(&imposition),
            LayoutSpec::fit_room_clears_floor(&turned),
        ) {
            (false, true) => true,
            (true, false) => false,
            _ => {
                shape_distance(turned.cell_available_mm(), (width, height))
                    < shape_distance(imposition.cell_available_mm(), (width, height))
            }
        },
        PageSizeMode::Fixed => {
            upright_page_scale(&turned, width, height)
                > upright_page_scale(&imposition, width, height)
        }
    };
    if better { turned } else { imposition }
}

/// Whether `vol` already holds everything Page & Paper's reset puts back: the default paper, fold
/// and sheet margin, and for a manuscript a Fit page with the default margins. A Fit page's size
/// follows the paper, so it is not compared.
pub(super) fn page_paper_at_defaults(project: &Project, vol: &PhysicalBook) -> bool {
    let reset = page_and_paper_defaults(project, vol);
    reset.imposition == vol.imposition
        && (project.is_pdf()
            || (vol.layout.page_size == reset.layout.page_size
                && vol.layout.margin_inner_mm == reset.layout.margin_inner_mm
                && vol.layout.margin_outer_mm == reset.layout.margin_outer_mm
                && vol.layout.margin_top_mm == reset.layout.margin_top_mm
                && vol.layout.margin_bottom_mm == reset.layout.margin_bottom_mm))
}

/// `vol` with the sheet size and orientation, fold and sheet margin at their defaults, and a
/// manuscript's page at Fit with the default page and margins, anchored there. A PDF project keeps
/// its page, which is the source's.
fn page_and_paper_defaults(project: &Project, vol: &PhysicalBook) -> PhysicalBook {
    let defaults = ImpositionSpec::default();
    let mut reset = vol.clone();
    let imp = &mut reset.imposition;
    imp.sheet_width_mm = defaults.sheet_width_mm;
    imp.sheet_height_mm = defaults.sheet_height_mm;
    imp.format = defaults.format;
    imp.sheet_margin_mm = defaults.sheet_margin_mm;
    if !project.is_pdf() {
        let layout_defaults = LayoutSpec::default();
        let layout = &mut reset.layout;
        layout.page_size = PageSizeMode::FitSheet;
        // The default margins belong to the default page: anchor them there.
        layout.trim_width_mm = layout_defaults.trim_width_mm;
        layout.trim_height_mm = layout_defaults.trim_height_mm;
        layout.margin_inner_mm = layout_defaults.margin_inner_mm;
        layout.margin_outer_mm = layout_defaults.margin_outer_mm;
        layout.margin_top_mm = layout_defaults.margin_top_mm;
        layout.margin_bottom_mm = layout_defaults.margin_bottom_mm;
        layout.margin_anchor = None;
    }
    reset
}

/// Fits a manuscript's Fit page to `candidate`'s sheet. Returns whether the page or its margins
/// now differ from `vol`'s, so the book needs a new layout. A PDF page is the source's and never
/// changes.
fn resolve_page(
    project: &Project,
    vol: &PhysicalBook,
    candidate: &mut PhysicalBook,
) -> Result<bool, SessionError> {
    if project.is_pdf() {
        return Ok(false);
    }
    candidate.layout.fit_to_sheet(&candidate.imposition)?;
    Ok(candidate.layout.trim_width_mm != vol.layout.trim_width_mm
        || candidate.layout.trim_height_mm != vol.layout.trim_height_mm
        || candidate.layout.current_margins() != vol.layout.current_margins())
}

/// How far a cell's shape is from a page's: whether their orientations differ, then how far
/// apart their proportions are.
fn shape_distance((w, h): (f64, f64), (page_w, page_h): (f64, f64)) -> (bool, f64) {
    let orientation = |w: f64, h: f64| h.partial_cmp(&w);
    (
        orientation(w, h) != orientation(page_w, page_h),
        ((h / w).ln() - (page_h / page_w).ln()).abs(),
    )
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
        next.subtitle = optional_title_line(v, "volume subtitle", MAX_PAGE_SUBTITLE_CHARS)?;
        next.subtitle_pattern = None;
    }
    if let Some(v) = patch.author_line {
        next.author_line = optional_title_line(v, "volume author_line", MAX_PAGE_TITLE_CHARS)?;
    }

    let trim_typed = patch.trim_width_mm.is_some() || patch.trim_height_mm.is_some();
    let margins_typed = patch.margin_inner_mm.is_some()
        || patch.margin_outer_mm.is_some()
        || patch.margin_top_mm.is_some()
        || patch.margin_bottom_mm.is_some();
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
    if let Some(v) = patch.language {
        next.layout.language = v
            .filter(|s| !s.trim().is_empty())
            .map(|s| checked_language_tag(&s))
            .transpose()?;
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

    if next.layout.language != vol.layout.language
        && let Some(line) = subtitles::line_after(work, &project.volumes, &next)?
    {
        next.subtitle = line;
    }

    match patch.page_size {
        Some(PageSizeMode::FitSheet) if trim_typed => {
            return Err(SessionError::InvalidInput(
                "page_size fit_sheet takes the trim from the sheet; leave out trim_width_mm and trim_height_mm".into(),
            ));
        }
        Some(mode) => next.layout.page_size = mode,
        None if trim_typed => next.layout.page_size = PageSizeMode::Fixed,
        None => {}
    }
    // A Fit page re-anchors on margins set by hand or on the page it starts from.
    if next.layout.page_size == PageSizeMode::Fixed
        || margins_typed
        || vol.layout.page_size == PageSizeMode::Fixed
    {
        next.layout.margin_anchor = None;
    }

    // Validate candidate settings strictly BEFORE mutating live volume.
    next.toc = next.toc.with_patch(patch.include_toc, patch.toc)?;
    next.layout
        .validate(Some(&work.assets), Some(&project.custom_assets))
        .map_err(|err| match err {
            // Suggest the margins as set on the page they were typed on.
            SpecError::Room(_) => next
                .layout
                .margin_room_from(vol.layout.trim_width_mm, vol.layout.trim_height_mm)
                .map_or(err, SpecError::Room),
            other => other,
        })?;
    next.layout.fit_to_sheet(&next.imposition)?;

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
                    if dc != merged.drop_cap_asset || merged.drop_cap_letter.is_none() {
                        merged.drop_cap_letter = dc.as_ref().and_then(|asset| {
                            crate::model::initial_asset_letter(&asset.0).or_else(|| {
                                crate::typeset::markup::opening_letter(
                                    nodes[&nid],
                                    &project.image_overrides,
                                )
                            })
                        });
                    }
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
        let res = (|| {
            self.require_editable_work("set_typography")?;
            self.check_expected_state_version(expected_state_version)?;
            let project = self.project()?;
            let book = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let (candidate, changed) = apply_typography_patch(project, book, patch)?;
            if changed {
                self.commit_book(
                    "set_typography",
                    candidate,
                    Self::invalidate_compiled_volume,
                )?;
            }
            self.get_volume_settings(volume_id)
        })();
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
        let numbers = project.chapter_numbers();

        let before_est = estimate_volume_pagination(work, vol, 1.0, &continued, &numbers);
        let before_plan = plan_signatures_for_document(before_est.estimated_pages, &vol.imposition);
        let before_pages = before_est.estimated_pages;
        let before_sheets = before_plan.total_sheets;
        let before_blanks = before_plan.blank_pages;

        let (candidate, changed) = apply_typography_patch(project, vol, patch)?;
        if changed {
            self.book_edit_capacity(&candidate)?;
        }

        let after_est = estimate_volume_pagination(work, &candidate, 1.0, &continued, &numbers);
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
            &numbers,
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
        self.set_imposition_after_reset(volume_id, patch, false)
    }

    /// Applies `patch` to a volume's imposition and fits a Fit page to the new sheet. With
    /// `reset_page_paper`, the sheet size and orientation, fold and sheet margin first go back to
    /// their defaults, and a manuscript's page to Fit with the default margins; `patch` then
    /// applies on top. Either way it is one undo step. A PDF project keeps its page, which is the
    /// source's.
    pub fn set_imposition_after_reset(
        &mut self,
        volume_id: u32,
        patch: ImpositionPatch,
        reset_page_paper: bool,
    ) -> Result<VolumeSettingsView, SessionError> {
        let action = if reset_page_paper {
            "reset_page_paper"
        } else {
            "set_imposition"
        };
        let sw = Stopwatch::start();
        let res = (|| {
            let compiled_total_pages = self
                .project
                .as_ref()
                .and_then(|p| p.pdf_source().map(|i| i.page_count))
                .or_else(|| {
                    self.compiled_cache
                        .get(&volume_id)
                        .map(|c| c.diagnostics.total_pages)
                });
            let (candidate, relayout) = {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                // The patch applies to the reset volume; the calibration record and the no-op
                // check still compare with the volume as it was.
                let base = if reset_page_paper {
                    Some(page_and_paper_defaults(project, vol))
                } else {
                    None
                };
                let start = base.as_ref().unwrap_or(vol);
                let mut next_imp = start.imposition.clone();
                let mut next_caliper = start.paper_caliper_mm;
                let calibration_set = patch.sets_calibration();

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
                if let Some(v) = patch.print_offset_x_mm {
                    next_imp.print_offset_x_mm = v;
                }
                if let Some(v) = patch.print_offset_y_mm {
                    next_imp.print_offset_y_mm = v;
                }
                if let Some(v) = patch.printer_checked {
                    next_imp.printer_checked = v;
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
                let check_range = patch.page_range.is_some() || compiled_total_pages.is_some();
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

                if !project.is_pdf()
                    && next_imp.format != start.imposition.format
                    && patch.sheet_width_mm.is_none()
                    && patch.sheet_height_mm.is_none()
                {
                    next_imp = turned_for_page(next_imp, &start.layout);
                }
                next_imp.record_calibration(&vol.imposition, calibration_set);

                if let Some(segments) = next_imp.validate_and_parse_range()?
                    && check_range
                {
                    checked_page_range(&segments, compiled_total_pages)?;
                }

                let dir_sync = patch.page_direction.is_some()
                    && vol.layout.page_direction != next_imp.page_direction;
                if base.is_none()
                    && vol.imposition == next_imp
                    && (vol.paper_caliper_mm - next_caliper).abs() <= 1e-9
                    && !dir_sync
                {
                    return self.get_volume_settings(volume_id);
                }
                let mut candidate = start.clone();
                if patch.page_direction.is_some() {
                    candidate.layout.page_direction = next_imp.page_direction;
                }
                candidate.imposition = next_imp;
                candidate.paper_caliper_mm = next_caliper;
                let relayout =
                    resolve_page(project, vol, &mut candidate)? || (dir_sync && !project.is_pdf());
                if candidate == *vol {
                    return self.get_volume_settings(volume_id);
                }
                (candidate, relayout)
            };
            self.commit_page_and_paper(action, candidate, relayout)
        })();
        self.record_result(action, &sw, res, |v| {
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

    /// Commits a sheet or page change as one undo step. `relayout` says the page or its margins
    /// changed, so the compiled book is stale; otherwise only the imposition diagnostics of the
    /// compiled book are refreshed.
    fn commit_page_and_paper(
        &mut self,
        action: &'static str,
        candidate: PhysicalBook,
        relayout: bool,
    ) -> Result<VolumeSettingsView, SessionError> {
        let volume_id = candidate.id;
        self.commit_book(
            action,
            candidate,
            if relayout {
                Self::invalidate_compiled_volume
            } else {
                Self::invalidate_nudge_volume
            },
        )?;
        if !relayout
            && let Some(cached) = self.compiled_cache.get_mut(&volume_id)
            && let Some(project) = self.project.as_ref()
            && let Some(vol) = project.volume(volume_id)
        {
            refresh_imposition_diagnostics(
                &mut cached.diagnostics,
                &vol.layout,
                project.pdf_source(),
                &vol.imposition,
                vol.paper_caliper_mm,
            );
        }
        self.get_volume_settings(volume_id)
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
                        max_pages,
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
                        max_pages,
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
                        max_pages,
                        self.memory_profile,
                        &project.chapter_numbers(),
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
                        max_pages,
                        self.memory_profile,
                        &project.chapter_numbers(),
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
                &project.chapter_numbers(),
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
            let estimate =
                estimate_volume_pagination(work, vol, 1.0, &continued, &project.chapter_numbers());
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
            let numbers = project.chapter_numbers();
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
                    chapter_numbers: &numbers,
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

pub(super) fn append_unassigned_chapter_warning(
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
