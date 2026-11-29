use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::impose::{SignaturePlan, plan_signatures_for_document};
use crate::model::{
    Block, ChapterStart, DEFAULT_PAPER_CALIPER_MM, LayoutSpec, LiteraryNode, NodeId, NodeKind,
    PhysicalBook, Project, TocConfig, Work, validate_text_field,
};

const MM_TO_PT: f64 = 72.0 / 25.4;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct PhysicalSplitSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author_line: Option<String>,
    pub node_ids: Vec<NodeId>,
    #[serde(default)]
    pub include_toc: Option<bool>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional, type = "Partial<TocConfig>"))]
    pub toc: Option<TocConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct VolumeEstimate {
    pub volume_id: u32,
    pub title: String,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub author_line: Option<String>,
    /// Number of `NodeKind::Chapter` nodes assigned to this volume (matches `StructureReport.chapter_count` sums).
    pub chapter_count: usize,
    /// Total assigned reading-order nodes (including any FrontMatter / BackMatter).
    pub node_count: usize,
    /// Exact assigned content node IDs in reading order (preserves gapped/explicit splits).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub node_ids: Vec<NodeId>,
    pub word_count: usize,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub first_node: Option<NodeId>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub last_node: Option<NodeId>,
    /// Literary containers spanned (e.g. `["Volume 1: Clown"]`, showing mid-volume splits clearly).
    pub literary_containers: Vec<String>,
    /// Layout-aware page estimate computed from actual trim, margins, font size, leading, and paragraph density.
    pub estimated_pages: usize,
    pub estimated_spine_mm: f64,
    /// Pre-compile signature estimate from `estimated_pages` and this volume's imposition settings
    /// so binders can inspect signature count and blank padding before running a full compile.
    pub estimated_signature_plan: SignaturePlan,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Groups a contiguous set of sibling literary nodes (at top-level or inside an existing
/// container) under a new container (`Volume`, `Part`, or `Book`).
/// Rejects unknown IDs, duplicates, and non-contiguous selections so grouping never silently reorders the book.
pub fn group_literary_nodes(
    work: &mut Work,
    kind: NodeKind,
    title: String,
    member_ids: &[NodeId],
) -> Result<NodeId, String> {
    if !matches!(kind, NodeKind::Part | NodeKind::Volume | NodeKind::Book) {
        return Err("container kind must be part, volume, or book".into());
    }
    if title.trim().is_empty() {
        return Err("container title must not be empty".into());
    }
    validate_text_field(&title, "title", 500)?;
    if member_ids.is_empty() {
        return Err("member_ids must not be empty".into());
    }

    let mut unique = HashSet::with_capacity(member_ids.len());
    for &id in member_ids {
        if !unique.insert(id) {
            return Err(format!("duplicate node_id {} in member_ids", id.0));
        }
        if work.find_node(id).is_none() {
            return Err(format!("unknown node_id {}", id.0));
        }
    }

    let new_id = NodeId(work.max_node_id() + 1);
    let mut title_opt = Some(title);

    fn try_group_in(
        siblings: &mut Vec<LiteraryNode>,
        kind: NodeKind,
        title_opt: &mut Option<String>,
        new_id: NodeId,
        target: &HashSet<NodeId>,
    ) -> Result<bool, String> {
        let positions: Vec<usize> = siblings
            .iter()
            .enumerate()
            .filter_map(|(idx, n)| target.contains(&n.id).then_some(idx))
            .collect();

        if !positions.is_empty() {
            if positions.len() != target.len() {
                return Err(
                    "member_ids must all share the same parent container (cannot group across levels)"
                        .into(),
                );
            }
            let min_pos = positions[0];
            let max_pos = *positions.last().unwrap();
            if max_pos - min_pos + 1 != positions.len() {
                return Err(
                    "member_ids must be contiguous in reading order (non-contiguous grouping would reorder the book)"
                        .into(),
                );
            }

            let children: Vec<LiteraryNode> = siblings.drain(min_pos..=max_pos).collect();
            let container = LiteraryNode {
                id: new_id,
                kind,
                title: title_opt.take().unwrap_or_default(),
                blocks: Vec::new(),
                children,
            };
            siblings.insert(min_pos, container);
            return Ok(true);
        }

        for node in siblings.iter_mut() {
            if try_group_in(&mut node.children, kind, title_opt, new_id, target)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    let grouped = try_group_in(&mut work.tree, kind, &mut title_opt, new_id, &unique)?;
    if !grouped {
        return Err("member_ids must all share the same parent container".into());
    }
    Ok(new_id)
}

/// Dissolves a literary container (`Volume`, `Part`, or `Book`), restoring its children
/// in exact reading order at the container's position.
pub fn ungroup_literary_node(work: &mut Work, container_id: NodeId) -> Result<usize, String> {
    fn try_ungroup(
        siblings: &mut Vec<LiteraryNode>,
        target: NodeId,
    ) -> Result<Option<usize>, String> {
        if let Some(pos) = siblings.iter().position(|n| n.id == target) {
            if !matches!(
                siblings[pos].kind,
                NodeKind::Part | NodeKind::Volume | NodeKind::Book
            ) {
                return Err(format!(
                    "node {} is not a container (part, volume, or book)",
                    target.0
                ));
            }
            let removed = siblings.remove(pos);
            let restored = removed.children.len();
            siblings.splice(pos..pos, removed.children);
            return Ok(Some(restored));
        }
        for node in siblings.iter_mut() {
            if let Some(n) = try_ungroup(&mut node.children, target)? {
                return Ok(Some(n));
            }
        }
        Ok(None)
    }

    try_ungroup(&mut work.tree, container_id)?
        .ok_or_else(|| format!("node {} not found", container_id.0))
}

/// Renames and/or reclassifies a literary node (e.g. marking scraper notes as `BackMatter`).
/// Rejects turning a container that still has children into a non-container kind,
/// and returns `Ok(true)` only when metadata actually changed.
pub fn update_node_metadata(
    work: &mut Work,
    node_id: NodeId,
    title: Option<String>,
    kind: Option<NodeKind>,
) -> Result<bool, String> {
    if let Some(ref t) = title {
        if t.trim().is_empty() {
            return Err("node title must not be empty".into());
        }
        validate_text_field(t, "title", 500)?;
    }
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if let Some(k) = kind
        && !node.children.is_empty()
        && !matches!(k, NodeKind::Part | NodeKind::Volume | NodeKind::Book)
    {
        return Err(format!(
            "cannot change node {} to non-container kind while it has {} child node(s); ungroup it first",
            node_id.0,
            node.children.len()
        ));
    }
    let mut changed = false;
    if let Some(t) = title
        && node.title != t
    {
        node.title = t;
        changed = true;
    }
    if let Some(k) = kind
        && node.kind != k
    {
        node.kind = k;
        changed = true;
    }
    Ok(changed)
}

/// Picks the existing volume whose settings the new book at `new_idx` inherits: the one sharing
/// the most chapters with it, so deleting or reordering books never moves one book's settings
/// onto another. Both halves of a split volume inherit from it. Ties go to a matching title and
/// subtitle, then to the nearer position. With no shared chapters, the volume at the same
/// position is used; the caller falls back to the first volume when there is none.
fn inherited_volume_index(
    prev_volumes: &[PhysicalBook],
    prev_leaves: &[HashSet<NodeId>],
    new_idx: usize,
    title: &str,
    subtitle: Option<&str>,
    new_leaves: &[NodeId],
) -> Option<usize> {
    let name_score = |v: &PhysicalBook| {
        let title_eq = v.title == title;
        u8::from(title_eq) * 2 + u8::from(title_eq && v.subtitle.as_deref() == subtitle)
    };
    let overlap_best = prev_leaves
        .iter()
        .enumerate()
        .map(|(i, leaves)| {
            let overlap = new_leaves.iter().filter(|id| leaves.contains(id)).count();
            (i, overlap)
        })
        .filter(|&(_, overlap)| overlap > 0)
        .max_by_key(|&(i, overlap)| {
            (
                overlap,
                name_score(&prev_volumes[i]),
                std::cmp::Reverse(i.abs_diff(new_idx)),
            )
        })
        .map(|(i, _)| i);
    overlap_best.or_else(|| (new_idx < prev_volumes.len()).then_some(new_idx))
}

/// Replaces the project's physical book partition while:
/// - expanding any container (`Volume`/`Part`/`Book`) IDs into their constituent content nodes,
/// - rejecting empty titles, duplicate/overlapping node IDs, and out-of-reading-order splits,
/// - warning when non-boilerplate chapters are omitted from all physical books,
/// - carrying layout, imposition, TOC, and caliper settings over from the existing volume each
///   new book shares the most chapters with (see `inherited_volume_index`).
pub fn set_physical_splits(
    project: &mut Project,
    specs: Vec<PhysicalSplitSpec>,
) -> Result<Vec<VolumeEstimate>, String> {
    if specs.is_empty() {
        return Err("at least one physical volume split is required".into());
    }
    let Some(work) = project.work() else {
        return Err("physical volume splits are only available for literary projects".into());
    };

    let reading_pos: std::collections::HashMap<NodeId, usize> = work
        .reading_order_nodes()
        .into_iter()
        .enumerate()
        .map(|(i, n)| (n.id, i))
        .collect();

    let prev_volumes = &project.volumes;
    let prev_leaves: Vec<HashSet<NodeId>> = prev_volumes
        .iter()
        .map(|v| {
            work.expand_node_ids(&v.node_ids)
                .unwrap_or_else(|_| v.node_ids.clone())
                .into_iter()
                .collect()
        })
        .collect();
    let fallback_layout = prev_volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let fallback_imposition = prev_volumes
        .first()
        .map(|v| v.imposition.clone())
        .unwrap_or_default();
    let fallback_caliper = prev_volumes
        .first()
        .map(|v| v.paper_caliper_mm)
        .unwrap_or(DEFAULT_PAPER_CALIPER_MM);

    let mut seen_across_books: HashSet<NodeId> = HashSet::new();
    let mut prev_book_last_pos: Option<usize> = None;
    let mut volumes = Vec::with_capacity(specs.len());

    for (idx, spec) in specs.into_iter().enumerate() {
        if spec.title.trim().is_empty() {
            return Err(format!("physical book {} title must not be empty", idx + 1));
        }
        validate_text_field(&spec.title, "split.title", 500)?;
        if let Some(ref sub) = spec.subtitle {
            validate_text_field(sub, "split.subtitle", 500)?;
        }
        if let Some(ref auth) = spec.author_line {
            validate_text_field(auth, "split.author_line", 300)?;
        }
        if spec.node_ids.is_empty() {
            return Err(format!("physical book {} has empty node_ids", idx + 1));
        }
        let expanded_ids = work.expand_node_ids(&spec.node_ids)?;
        if expanded_ids.is_empty() {
            return Err(format!(
                "physical book {} resolved to zero content nodes",
                idx + 1
            ));
        }
        let mut seen_in_book: HashSet<NodeId> = HashSet::with_capacity(expanded_ids.len());
        let mut prev_pos: Option<(NodeId, usize)> = None;
        for &nid in &expanded_ids {
            if !seen_in_book.insert(nid) {
                return Err(format!(
                    "physical book {} contains duplicate node_id {}",
                    idx + 1,
                    nid.0
                ));
            }
            if !seen_across_books.insert(nid) {
                return Err(format!(
                    "node_id {} appears in more than one physical book (overlapping splits)",
                    nid.0
                ));
            }
            if let Some(&pos) = reading_pos.get(&nid) {
                if let Some((prev_id, pp)) = prev_pos
                    && pos < pp
                {
                    return Err(format!(
                        "physical book {} node_ids must be in reading order (node {} precedes node {})",
                        idx + 1,
                        nid.0,
                        prev_id.0
                    ));
                }
                if prev_pos.is_none()
                    && let Some(prev_max) = prev_book_last_pos
                    && pos < prev_max
                {
                    return Err(format!(
                        "physical book {} must follow physical book {} in reading order",
                        idx + 1,
                        idx
                    ));
                }
                prev_pos = Some((nid, pos));
            }
        }
        if let Some((_, last_p)) = prev_pos {
            prev_book_last_pos = Some(last_p);
        }

        let prev = inherited_volume_index(
            prev_volumes,
            &prev_leaves,
            idx,
            &spec.title,
            spec.subtitle.as_deref(),
            &expanded_ids,
        )
        .map(|i| &prev_volumes[i]);
        let mut toc = match spec.toc {
            Some(explicit_toc) => {
                explicit_toc.validate()?;
                explicit_toc
            }
            None => prev.map(|v| v.toc.clone()).unwrap_or_default(),
        };
        if let Some(inc) = spec.include_toc {
            toc.enabled = inc;
        }

        volumes.push(PhysicalBook {
            id: (idx + 1) as u32,
            title: spec.title,
            subtitle: spec.subtitle,
            author_line: spec
                .author_line
                .or_else(|| work.metadata.authors.first().cloned()),
            node_ids: expanded_ids,
            toc,
            layout: prev
                .map(|v| v.layout.clone())
                .unwrap_or_else(|| fallback_layout.clone()),
            imposition: prev
                .map(|v| v.imposition.clone())
                .unwrap_or_else(|| fallback_imposition.clone()),
            paper_caliper_mm: prev.map(|v| v.paper_caliper_mm).unwrap_or(fallback_caliper),
        });
    }

    project.volumes = volumes;
    let mut estimates = summarize_volumes(project);

    // Surface an explicit warning when non-boilerplate nodes were skipped inside a volume's span
    // or left out of every physical book, so gaps like `[17, 19]` never drop chapters silently.
    let Some(work) = project.work() else {
        return Ok(estimates);
    };
    for (v_idx, vol) in project.volumes.iter().enumerate() {
        let positions: Vec<usize> = vol
            .node_ids
            .iter()
            .filter_map(|id| reading_pos.get(id).copied())
            .collect();
        if let (Some(&min_p), Some(&max_p)) = (positions.first(), positions.last()) {
            let in_vol: HashSet<NodeId> = vol.node_ids.iter().copied().collect();
            let skipped: Vec<u32> = work
                .reading_order_nodes()
                .into_iter()
                .enumerate()
                .filter(|(p, n)| {
                    *p > min_p
                        && *p < max_p
                        && !in_vol.contains(&n.id)
                        && !crate::model::is_auto_excluded_boilerplate(n)
                })
                .map(|(_, n)| n.id.0)
                .collect();
            if !skipped.is_empty()
                && let Some(est) = estimates.get_mut(v_idx)
            {
                let sample: Vec<String> = skipped.iter().take(5).map(u32::to_string).collect();
                est.warnings.push(format!(
                    "volume {} skips {} non-boilerplate node(s) within its span (node_id: {})",
                    vol.id,
                    skipped.len(),
                    sample.join(", ")
                ));
            }
        }
    }

    let omitted_chapters = unassigned_non_boilerplate_nodes(project);
    if !omitted_chapters.is_empty()
        && let Some(first) = estimates.first_mut()
    {
        let sample: Vec<String> = omitted_chapters
            .iter()
            .take(5)
            .map(u32::to_string)
            .collect();
        first.warnings.push(format!(
            "{} non-boilerplate node(s) are not assigned to any physical volume (e.g. node_id: {})",
            omitted_chapters.len(),
            sample.join(", ")
        ));
    }

    Ok(estimates)
}

/// Returns IDs of non-boilerplate default-book nodes that are not assigned to any physical volume.
pub fn unassigned_non_boilerplate_nodes(project: &Project) -> Vec<u32> {
    let Some(work) = project.work() else {
        return Vec::new();
    };
    let mut assigned: HashSet<NodeId> = HashSet::new();
    for vol in &project.volumes {
        if let Ok(expanded) = work.expand_node_ids(&vol.node_ids) {
            assigned.extend(expanded);
        } else {
            assigned.extend(vol.node_ids.iter().copied());
        }
    }
    work.default_book_node_ids()
        .into_iter()
        .filter(|id| !assigned.contains(id))
        .map(|id| id.0)
        .collect()
}

/// Counts Latin-equivalent character units in `text`, weighting wide CJK / fullwidth
/// ideographs at ~2.2x average proportional serif width (~1.0em vs 0.44em) so CJK books
/// do not systematically underestimate page counts.
pub(crate) fn visual_char_units(text: &str) -> f64 {
    let mut units = 0.0f64;
    for ch in text.chars() {
        units += if is_wide_cjk_char(ch) { 2.2 } else { 1.0 };
    }
    units
}

fn is_wide_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0x20000..=0x2FA1F
    )
}

/// Estimates how many body lines a single block occupies under `layout`.
pub(crate) fn estimate_block_lines(block: &Block, layout: &LayoutSpec) -> f64 {
    let body_w_pt = ((layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm)
        * MM_TO_PT)
        .max(12.0);
    let body_h_pt = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        * MM_TO_PT)
        .max(12.0);
    let chars_per_line = (body_w_pt / (layout.font_size_pt * 0.44)).max(1.0);
    let line_step_pt = layout.leading_pt.max(layout.font_size_pt).max(4.0);
    let lines_per_page = (body_h_pt / line_step_pt).max(1.0);

    match block {
        Block::Paragraph(inlines) => {
            let mut text = String::new();
            for i in inlines {
                i.plain_text(&mut text);
            }
            let chars = visual_char_units(&text) + 3.0;
            (chars / chars_per_line).ceil().max(1.0)
        }
        Block::Heading { .. } => 3.0,
        Block::SceneBreak => 2.0,
        Block::BlockQuote(inner) => {
            let q_cpl = (chars_per_line * 0.85).max(1.0);
            inner
                .iter()
                .map(|b| (visual_char_units(&b.plain_text()) / q_cpl).ceil().max(1.0))
                .sum()
        }
        Block::List { items, .. } => {
            let l_cpl = (chars_per_line * 0.90).max(1.0);
            items
                .iter()
                .map(|item| {
                    let mut text = String::new();
                    for i in item {
                        i.plain_text(&mut text);
                    }
                    (visual_char_units(&text) / l_cpl).ceil().max(1.0)
                })
                .sum()
        }
        Block::Table { headers, rows } => {
            let row_count = rows.len() + usize::from(!headers.is_empty());
            (row_count as f64 * 1.4).max(2.0)
        }
        Block::Image { .. } => lines_per_page * 0.45,
    }
}

/// Estimates how many pages a single chapter node occupies given the real `LayoutSpec`
/// (accounting for trim, margins, font size, true baseline-to-baseline leading,
/// CJK wide characters, paragraph line-wrap waste, chapter opening sink, and recto overhead).
pub fn estimate_node_pages(node: &LiteraryNode, layout: &LayoutSpec) -> f64 {
    let body_w_pt = ((layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm)
        * MM_TO_PT)
        .max(12.0);
    let body_h_pt = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        * MM_TO_PT)
        .max(12.0);

    // Proportional serif average advance is ~0.44 * font_size_pt (no artificial floor that would
    // hide extreme valid trim/font combinations such as 70×70 mm at 72 pt).
    let chars_per_line = (body_w_pt / (layout.font_size_pt * 0.44)).max(1.0);
    let line_step_pt = layout.leading_pt.max(layout.font_size_pt).max(4.0);
    let lines_per_page = (body_h_pt / line_step_pt).max(1.0);

    let sink_lines = ((layout.chapter_top_space_mm + 16.0) * MM_TO_PT) / line_step_pt;
    let mut total_lines = sink_lines;

    for block in &node.blocks {
        match block {
            Block::Paragraph(inlines) => {
                let mut text = String::new();
                for i in inlines {
                    i.plain_text(&mut text);
                }
                let chars = visual_char_units(&text) + 3.0;
                total_lines += (chars / chars_per_line).ceil().max(1.0);
            }
            Block::Heading { .. } => total_lines += 3.0,
            Block::SceneBreak => total_lines += 2.0,
            Block::BlockQuote(inner) => {
                let q_cpl = (chars_per_line * 0.85).max(1.0);
                for b in inner {
                    let chars = visual_char_units(&b.plain_text());
                    total_lines += (chars / q_cpl).ceil().max(1.0);
                }
            }
            Block::List { items, .. } => {
                let l_cpl = (chars_per_line * 0.90).max(1.0);
                for item in items {
                    let mut text = String::new();
                    for i in item {
                        i.plain_text(&mut text);
                    }
                    let chars = visual_char_units(&text);
                    total_lines += (chars / l_cpl).ceil().max(1.0);
                }
            }
            Block::Table { headers, rows } => {
                let row_count = rows.len() + usize::from(!headers.is_empty());
                total_lines += (row_count as f64 * 1.4).max(2.0);
            }
            Block::Image { .. } => total_lines += lines_per_page * 0.45,
        }
    }

    let raw_pages = (total_lines / lines_per_page).max(0.25);
    match layout.chapter_start {
        ChapterStart::Recto => {
            let ceil_p = raw_pages.ceil();
            if (ceil_p as usize) % 2 == 1 {
                ceil_p + 1.0
            } else {
                ceil_p
            }
        }
        ChapterStart::NextPage => raw_pages.ceil(),
        ChapterStart::SamePage => raw_pages,
    }
}

/// Computes unified `(word_count, estimated_pages, literary_containers, expanded_ids)` for a
/// physical volume so `inspect_structure`, `set_physical_splits`, and compile guardrails agree exactly.
pub fn estimate_volume_metrics(
    work: &Work,
    vol: &PhysicalBook,
    scale: f64,
) -> (usize, usize, Vec<String>, Vec<NodeId>) {
    let mut words = 0usize;
    let mut est_body_pages = 0.0f64;
    let mut containers = Vec::new();
    let expanded = work
        .expand_node_ids(&vol.node_ids)
        .unwrap_or_else(|_| vol.node_ids.clone());
    for &id in &expanded {
        if let Some(n) = work.find_node(id) {
            words = words.saturating_add(n.word_count());
            est_body_pages += estimate_node_pages(n, &vol.layout) * scale;
            for anc in work.ancestor_titles(id) {
                if !containers.contains(&anc) {
                    containers.push(anc);
                }
            }
        }
    }
    let front = if vol.layout.include_title_page {
        2.0
    } else {
        0.0
    } + if vol.toc.enabled { 2.0 } else { 0.0 }
        + if vol.layout.include_end_page {
            2.0
        } else {
            0.0
        };
    let est_pages = (est_body_pages + front).round().max(4.0) as usize;
    (words, est_pages, containers, expanded)
}

/// Automatically partitions `node_ids` into balanced physical books targeting `target_pages` each.
/// Supports `{n}`, `{total}`, and `{volume}` placeholders in `subtitle_pattern`, expands container
/// IDs cleanly, and optionally respects literary container boundaries (`respect_containers`).
#[allow(clippy::too_many_arguments)]
pub fn auto_split_physical_books(
    project: &mut Project,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    calibration_scale: Option<f64>,
    respect_containers: bool,
) -> Result<Vec<VolumeEstimate>, String> {
    if !(24..=1200).contains(&target_pages) {
        return Err(format!(
            "target_pages must be between 24 and 1200 (got {target_pages})"
        ));
    }
    if node_ids.is_empty() {
        return Err("node_ids must not be empty".into());
    }
    let Some(work) = project.work() else {
        return Err("auto-splitting is only available for literary projects".into());
    };

    let expanded = work.expand_node_ids(node_ids)?;
    if expanded.is_empty() {
        return Err("node_ids resolved to zero content nodes".into());
    }

    let layout = project
        .volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let scale = calibration_scale.unwrap_or(1.0).clamp(0.5, 2.0);
    let target = target_pages as f64;
    let front_pages = if layout.include_title_page { 2.0 } else { 0.0 };
    let usable_target = (target - front_pages).max(16.0);

    // Group into contiguous segments if `respect_containers` is requested.
    type SplitSegment = (Option<String>, Vec<(NodeId, f64)>);
    let mut segments: Vec<SplitSegment> = Vec::new();
    for &id in &expanded {
        let node = work
            .find_node(id)
            .ok_or_else(|| format!("unknown node_id {}", id.0))?;
        let p = estimate_node_pages(node, &layout) * scale;
        let container_key = if respect_containers {
            work.ancestor_titles(id).into_iter().next()
        } else {
            None
        };
        if let Some((last_key, last_vec)) = segments.last_mut()
            && *last_key == container_key
        {
            last_vec.push((id, p));
        } else {
            segments.push((container_key, vec![(id, p)]));
        }
    }

    let mut chunks: Vec<(Option<String>, Vec<NodeId>)> = Vec::new();
    let mut split_container_warnings: Vec<String> = Vec::new();
    for (seg_container, seg_nodes) in segments {
        let seg_total: f64 = seg_nodes.iter().map(|(_, p)| *p).sum();
        let raw_books = (seg_total / usable_target).max(1.0);
        // Prefer ceiling whenever rounding down would push books >18% over `target_pages`.
        let rounded = raw_books.round() as usize;
        let num_books = if rounded > 0 && (seg_total / rounded as f64) > usable_target * 1.18 {
            raw_books.ceil() as usize
        } else {
            rounded.max(1)
        }
        .min(seg_nodes.len());

        if respect_containers
            && num_books > 1
            && let Some(ref cname) = seg_container
        {
            split_container_warnings.push(format!(
                "respect_containers: container '{cname}' (~{seg_total:.0} est. pages) exceeded target_pages ({target_pages}) and was split across {num_books} physical volumes"
            ));
        }

        let mut seg_chunks: Vec<Vec<NodeId>> = Vec::with_capacity(num_books);
        let mut cur = Vec::new();
        let mut cur_pages = 0.0f64;
        let mut remaining_pages = seg_total;

        let seg_len = seg_nodes.len();
        for (i, (id, p)) in seg_nodes.into_iter().enumerate() {
            let remaining_nodes = seg_len - i;
            let remaining_books = num_books.saturating_sub(seg_chunks.len()).max(1);
            // Recompute running ideal from remaining pages so rounding drift never piles onto the final volume.
            let dynamic_ideal = (remaining_pages / remaining_books as f64).max(1.0);
            if !cur.is_empty()
                && seg_chunks.len() + 1 < num_books
                && (cur_pages + p * 0.5 >= dynamic_ideal || remaining_nodes == remaining_books)
            {
                seg_chunks.push(std::mem::take(&mut cur));
                remaining_pages = (remaining_pages - cur_pages).max(0.0);
                cur_pages = 0.0;
            }
            cur.push(id);
            cur_pages += p;
        }
        if !cur.is_empty() {
            seg_chunks.push(cur);
        }
        for c in seg_chunks {
            chunks.push((seg_container.clone(), c));
        }
    }

    let total_books = chunks.len();
    let base_title = title_prefix
        .filter(|s| !s.is_empty())
        .unwrap_or(&work.metadata.title);
    let sub_pat = subtitle_pattern.unwrap_or("Book {n}");

    let specs: Vec<PhysicalSplitSpec> = chunks
        .into_iter()
        .enumerate()
        .map(|(i, (seg_container, ids))| {
            let vol_label = seg_container
                .or_else(|| {
                    ids.first()
                        .and_then(|&id| work.ancestor_titles(id).into_iter().next())
                })
                .unwrap_or_default();
            let subtitle = sub_pat
                .replace("{n}", &(i + 1).to_string())
                .replace("{total}", &total_books.to_string())
                .replace("{volume}", &vol_label);
            PhysicalSplitSpec {
                title: base_title.to_string(),
                subtitle: Some(subtitle),
                author_line: work.metadata.authors.first().cloned(),
                node_ids: ids,
                include_toc: None,
                toc: None,
            }
        })
        .collect();

    let mut estimates = set_physical_splits(project, specs)?;
    if (scale - 1.0).abs() > 1e-6 {
        let scaled = summarize_volumes_with_scale(project, scale);
        for (est, sc) in estimates.iter_mut().zip(scaled) {
            est.estimated_pages = sc.estimated_pages;
            est.estimated_spine_mm = sc.estimated_spine_mm;
            est.estimated_signature_plan = sc.estimated_signature_plan;
        }
    }
    if let Some(first) = estimates.first_mut() {
        first.warnings.extend(split_container_warnings);
    }
    let overshoot_limit = ((target_pages as f64) * 1.35).ceil() as usize;
    for est in &mut estimates {
        if est.estimated_pages > overshoot_limit {
            est.warnings.push(format!(
                "volume {} estimated size ({} pages) exceeds target_pages ({target_pages}) by more than 35% (large chapter or container boundary)",
                est.volume_id, est.estimated_pages
            ));
        }
    }
    Ok(estimates)
}

pub fn summarize_volumes(project: &Project) -> Vec<VolumeEstimate> {
    summarize_volumes_with_scale(project, 1.0)
}

pub fn summarize_volumes_with_scale(project: &Project, scale: f64) -> Vec<VolumeEstimate> {
    match &project.source {
        crate::model::ProjectSource::PreTypesetPdf(pdf) => project
            .volumes
            .iter()
            .map(|vol| {
                let exact_pages = pdf.info.page_count;
                let est_sig_plan = plan_signatures_for_document(exact_pages, &vol.imposition);
                let spine_mm =
                    estimate_spine_thickness_mm(est_sig_plan.padded_pages, vol.paper_caliper_mm);
                let mut warnings = Vec::new();
                if spine_mm > 40.0 {
                    warnings.push(format!(
                        "estimated spine thickness ({spine_mm:.1} mm) exceeds 40 mm hand-binding comfort limit; use Page range in Impose Options to bind in smaller volumes"
                    ));
                }
                VolumeEstimate {
                    volume_id: vol.id,
                    title: vol.title.clone(),
                    subtitle: vol.subtitle.clone(),
                    author_line: vol.author_line.clone(),
                    chapter_count: 0,
                    node_count: 0,
                    word_count: 0,
                    first_node: None,
                    last_node: None,
                    node_ids: Vec::new(),
                    literary_containers: Vec::new(),
                    estimated_pages: exact_pages,
                    estimated_spine_mm: spine_mm,
                    estimated_signature_plan: est_sig_plan,
                    warnings,
                }
            })
            .collect(),
        crate::model::ProjectSource::Literary(work) => project
            .volumes
            .iter()
            .map(|vol| {
                let (words, est_pages, containers, expanded) =
                    estimate_volume_metrics(work, vol, scale);
                let est_sig_plan = plan_signatures_for_document(est_pages, &vol.imposition);
                let spine_mm =
                    estimate_spine_thickness_mm(est_sig_plan.padded_pages, vol.paper_caliper_mm);
                let mut warnings = Vec::new();
                if spine_mm > 40.0 {
                    warnings.push(format!(
                        "estimated spine thickness ({spine_mm:.1} mm) exceeds 40 mm hand-binding comfort limit; consider splitting into smaller physical volumes"
                    ));
                }
                let chapter_count = expanded
                    .iter()
                    .filter(|&&id| {
                        work.find_node(id)
                            .is_some_and(|n| n.kind == NodeKind::Chapter)
                    })
                    .count();
                VolumeEstimate {
                    volume_id: vol.id,
                    title: vol.title.clone(),
                    subtitle: vol.subtitle.clone(),
                    author_line: vol.author_line.clone(),
                    chapter_count,
                    node_count: expanded.len(),
                    word_count: words,
                    first_node: expanded.first().copied(),
                    last_node: expanded.last().copied(),
                    node_ids: expanded,
                    literary_containers: containers,
                    estimated_pages: est_pages,
                    estimated_spine_mm: spine_mm,
                    estimated_signature_plan: est_sig_plan,
                    warnings,
                }
            })
            .collect(),
    }
}

/// Computes estimated text-block spine thickness (mm) from padded page count and leaf caliper.
pub fn estimate_spine_thickness_mm(padded_pages: usize, paper_caliper_mm: f64) -> f64 {
    let leaves = padded_pages.div_ceil(2) as f64;
    ((leaves * paper_caliper_mm) * 10.0).round() / 10.0
}
