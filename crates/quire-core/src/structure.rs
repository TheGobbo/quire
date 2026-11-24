use serde::{Deserialize, Serialize};

use crate::model::{
    Block, ChapterStart, DEFAULT_PAPER_CALIPER_MM, LayoutSpec, LiteraryNode, NodeId, NodeKind,
    PhysicalBook, Project, TocConfig, Work,
};

const MM_TO_PT: f64 = 72.0 / 25.4;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicalSplitSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub author_line: Option<String>,
    pub node_ids: Vec<NodeId>,
    #[serde(default)]
    pub include_toc: bool,
    #[serde(default)]
    pub toc: Option<TocConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeEstimate {
    pub volume_id: u32,
    pub title: String,
    pub subtitle: Option<String>,
    pub chapter_count: usize,
    pub word_count: usize,
    pub first_node: Option<NodeId>,
    pub last_node: Option<NodeId>,
    /// Literary containers spanned (e.g. `["Volume 1: Clown"]`, showing mid-volume splits clearly).
    pub literary_containers: Vec<String>,
    /// Layout-aware page estimate computed from actual trim, margins, font size, leading, and paragraph density.
    pub estimated_pages: usize,
    pub estimated_spine_mm: f64,
}

/// Groups a set of top-level literary nodes under a new container node (`Volume`, `Part`, or `Book`).
/// Does NOT alter physical book splits (literary tree and physical bindings remain decoupled).
pub fn group_literary_nodes(
    work: &mut Work,
    kind: NodeKind,
    title: String,
    member_ids: &[NodeId],
) -> Result<NodeId, String> {
    if !matches!(kind, NodeKind::Part | NodeKind::Volume | NodeKind::Book) {
        return Err("container kind must be part, volume, or book".into());
    }
    if member_ids.is_empty() {
        return Err("member_ids must not be empty".into());
    }

    let first_pos = work
        .tree
        .iter()
        .position(|n| member_ids.contains(&n.id))
        .ok_or_else(|| "none of the specified member_ids exist at top level".to_string())?;

    let new_id = NodeId(work.max_node_id() + 1);
    let mut children = Vec::new();
    let mut remaining = Vec::with_capacity(work.tree.len());
    for node in std::mem::take(&mut work.tree) {
        if member_ids.contains(&node.id) {
            children.push(node);
        } else {
            remaining.push(node);
        }
    }

    let container = LiteraryNode {
        id: new_id,
        kind,
        title,
        blocks: Vec::new(),
        children,
    };

    let insert_at = first_pos.min(remaining.len());
    remaining.insert(insert_at, container);
    work.tree = remaining;
    Ok(new_id)
}

/// Renames and/or reclassifies a literary node (e.g. marking scraper notes as `BackMatter`).
pub fn update_node_metadata(
    work: &mut Work,
    node_id: NodeId,
    title: Option<String>,
    kind: Option<NodeKind>,
) -> Result<(), String> {
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if let Some(t) = title {
        node.title = t;
    }
    if let Some(k) = kind {
        node.kind = k;
    }
    Ok(())
}

/// Replaces the project's physical book partition while preserving existing layout/imposition
/// defaults from the first volume (or `Default`).
pub fn set_physical_splits(
    project: &mut Project,
    specs: Vec<PhysicalSplitSpec>,
) -> Result<Vec<VolumeEstimate>, String> {
    if specs.is_empty() {
        return Err("at least one physical volume split is required".into());
    }

    let base_layout = project
        .volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let base_imposition = project
        .volumes
        .first()
        .map(|v| v.imposition.clone())
        .unwrap_or_default();
    let base_caliper = project
        .volumes
        .first()
        .map(|v| v.paper_caliper_mm)
        .unwrap_or(DEFAULT_PAPER_CALIPER_MM);

    let mut volumes = Vec::with_capacity(specs.len());
    for (idx, spec) in specs.into_iter().enumerate() {
        if spec.node_ids.is_empty() {
            return Err(format!("physical book {} has empty node_ids", idx + 1));
        }
        for &nid in &spec.node_ids {
            if project.work.find_node(nid).is_none() {
                return Err(format!("unknown node_id {}", nid.0));
            }
        }
        let mut toc = spec.toc.unwrap_or_default();
        if spec.include_toc {
            toc.enabled = true;
        }
        volumes.push(PhysicalBook {
            id: (idx + 1) as u32,
            title: spec.title,
            subtitle: spec.subtitle,
            author_line: spec
                .author_line
                .or_else(|| project.work.metadata.authors.first().cloned()),
            node_ids: spec.node_ids,
            toc,
            layout: base_layout.clone(),
            imposition: base_imposition.clone(),
            paper_caliper_mm: base_caliper,
        });
    }

    project.volumes = volumes;
    Ok(summarize_volumes(project))
}

/// Estimates how many pages a single chapter node occupies given the real `LayoutSpec`
/// (accounting for trim, margins, font size, leading, paragraph line-wrap waste,
/// chapter opening sink, and recto blank-verso overhead).
pub fn estimate_node_pages(node: &LiteraryNode, layout: &LayoutSpec) -> f64 {
    let body_w_pt = ((layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm)
        * MM_TO_PT)
        .max(72.0);
    let body_h_pt = ((layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        * MM_TO_PT)
        .max(72.0);

    // Average proportional serif character advance is ~0.44 * font_size_pt.
    // Typst `par.leading` is inter-line gap (`leading_pt - font_size_pt`), so effective
    // baseline step is `~0.76 * font_size_pt + leading_gap`.
    let chars_per_line = (body_w_pt / (layout.font_size_pt * 0.44)).max(20.0);
    let leading_gap = (layout.leading_pt - layout.font_size_pt).max(1.0);
    let line_step_pt = (layout.font_size_pt * 0.76 + leading_gap).max(6.0);
    let lines_per_page = (body_h_pt / line_step_pt).max(10.0);

    // Chapter heading sink + title block consumes ~5–6 lines on page 1 of a chapter.
    let sink_lines = ((layout.chapter_top_space_mm + 16.0) * MM_TO_PT) / line_step_pt;
    let mut total_lines = sink_lines;

    for block in &node.blocks {
        match block {
            Block::Paragraph(inlines) => {
                let mut text = String::new();
                for i in inlines {
                    i.plain_text(&mut text);
                }
                let chars = text.chars().count() as f64 + 3.0; // indent allowance
                total_lines += (chars / chars_per_line).ceil().max(1.0);
            }
            Block::Heading { .. } => total_lines += 3.0,
            Block::SceneBreak => total_lines += 2.0,
            Block::BlockQuote(inner) => {
                for b in inner {
                    let chars = b.plain_text().chars().count() as f64;
                    total_lines += (chars / (chars_per_line * 0.85)).ceil().max(1.0);
                }
            }
            Block::Image { .. } => total_lines += lines_per_page * 0.55,
        }
    }

    let raw_pages = (total_lines / lines_per_page).max(0.25);
    match layout.chapter_start {
        ChapterStart::Recto => {
            let ceil_p = raw_pages.ceil();
            // Odd page counts trigger a blank verso (+1 page) half the time on average.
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

/// Automatically partitions `node_ids` into balanced physical books targeting `target_pages` each.
/// When `calibration_scale` is supplied (from a fast sample Typst compile), multiplies the
/// layout-aware heuristic so splits hit the target page count tightly.
pub fn auto_split_physical_books(
    project: &mut Project,
    node_ids: &[NodeId],
    target_pages: usize,
    title_prefix: Option<&str>,
    subtitle_pattern: Option<&str>,
    calibration_scale: Option<f64>,
) -> Result<Vec<VolumeEstimate>, String> {
    if node_ids.is_empty() {
        return Err("node_ids must not be empty".into());
    }
    let layout = project
        .volumes
        .first()
        .map(|v| v.layout.clone())
        .unwrap_or_default();
    let scale = calibration_scale.unwrap_or(1.0).clamp(0.5, 2.0);
    let target = target_pages.clamp(24, 1200) as f64;
    let front_pages = if layout.include_title_page { 2.0 } else { 0.0 };

    let mut total_est_pages = 0.0f64;
    let mut node_pages: Vec<(NodeId, f64)> = Vec::with_capacity(node_ids.len());
    for &id in node_ids {
        let node = project
            .work
            .find_node(id)
            .ok_or_else(|| format!("unknown node_id {}", id.0))?;
        let p = estimate_node_pages(node, &layout) * scale;
        total_est_pages += p;
        node_pages.push((id, p));
    }

    let usable_target = (target - front_pages).max(16.0);
    let num_books = ((total_est_pages / usable_target).round() as usize)
        .max(1)
        .min(node_pages.len());
    let ideal_per_book = (total_est_pages / num_books as f64).max(1.0);

    let mut chunks: Vec<Vec<NodeId>> = Vec::with_capacity(num_books);
    let mut cur = Vec::new();
    let mut cur_pages = 0.0f64;

    for (i, (id, p)) in node_pages.into_iter().enumerate() {
        let remaining_nodes = node_ids.len() - i;
        let remaining_books = num_books.saturating_sub(chunks.len());
        if !cur.is_empty()
            && chunks.len() + 1 < num_books
            && (cur_pages + p * 0.5 >= ideal_per_book || remaining_nodes == remaining_books)
        {
            chunks.push(std::mem::take(&mut cur));
            cur_pages = 0.0;
        }
        cur.push(id);
        cur_pages += p;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }

    let base_title = title_prefix
        .filter(|s| !s.is_empty())
        .unwrap_or(&project.work.metadata.title);
    let sub_pat = subtitle_pattern.unwrap_or("Book {n}");

    let specs: Vec<PhysicalSplitSpec> = chunks
        .into_iter()
        .enumerate()
        .map(|(i, ids)| PhysicalSplitSpec {
            title: base_title.to_string(),
            subtitle: Some(sub_pat.replace("{n}", &(i + 1).to_string())),
            author_line: project.work.metadata.authors.first().cloned(),
            node_ids: ids,
            include_toc: false,
            toc: None,
        })
        .collect();

    set_physical_splits(project, specs)?;
    Ok(summarize_volumes_with_scale(project, scale))
}

pub fn summarize_volumes(project: &Project) -> Vec<VolumeEstimate> {
    summarize_volumes_with_scale(project, 1.0)
}

pub fn summarize_volumes_with_scale(project: &Project, scale: f64) -> Vec<VolumeEstimate> {
    project
        .volumes
        .iter()
        .map(|vol| {
            let mut words = 0usize;
            let mut est_body_pages = 0.0f64;
            let mut containers = Vec::new();
            for &id in &vol.node_ids {
                if let Some(n) = project.work.find_node(id) {
                    words += n.word_count();
                    est_body_pages += estimate_node_pages(n, &vol.layout) * scale;
                    for anc in project.work.ancestor_titles(id) {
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
            } + if vol.toc.enabled { 2.0 } else { 0.0 };
            let est_pages = (est_body_pages + front).round().max(4.0) as usize;
            let padded = est_pages.div_ceil(4) * 4;
            VolumeEstimate {
                volume_id: vol.id,
                title: vol.title.clone(),
                subtitle: vol.subtitle.clone(),
                chapter_count: vol.node_ids.len(),
                word_count: words,
                first_node: vol.node_ids.first().copied(),
                last_node: vol.node_ids.last().copied(),
                literary_containers: containers,
                estimated_pages: est_pages,
                estimated_spine_mm: estimate_spine_thickness_mm(padded, vol.paper_caliper_mm),
            }
        })
        .collect()
}

/// Computes estimated text-block spine thickness (mm) from padded page count and leaf caliper.
pub fn estimate_spine_thickness_mm(padded_pages: usize, paper_caliper_mm: f64) -> f64 {
    let leaves = padded_pages.div_ceil(2) as f64;
    ((leaves * paper_caliper_mm) * 10.0).round() / 10.0
}
