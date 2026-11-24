use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use typst::Library;
use typst::utils::LazyHash;

use crate::archive::{export_project_archive, import_project_archive};
use crate::diagnostics::BookDiagnostics;
use crate::edit::{
    BoilerplateCandidate, ChapterView, ReplaceReport, TypographyCleanReport,
    apply_smart_typography, delete_block, detect_boilerplate, edit_block_text, read_chapter,
    replace_text,
};
use crate::error::SessionError;
use crate::images::{ImageDiagnostic, inspect_image};
use crate::importer::Importer;
use crate::impose::{
    FlipEdge, ImposedResult, ImpositionSpec, generate_calibration_sheet_pdf, impose_folio_pdf,
};
use crate::model::{
    AssetId, ChapterHeadingStyle, ChapterOverride, ChapterStart, DropCapStyle, FolioPosition,
    ImageSpec, LayoutSpec, LiteraryNode, NodeId, NodeKind, Project, QUIRE_VERSION, TocConfig,
    TocStyle,
};
use crate::structure::{
    PhysicalSplitSpec, VolumeEstimate, auto_split_physical_books, estimate_node_pages,
    group_literary_nodes, set_physical_splits, summarize_volumes, update_node_metadata,
};
use crate::trace::{DiagnosticBundle, Stopwatch, TraceBuffer};
use crate::typeset::{
    ChapterPreview, CompiledBook, FontRegistry, PreviewFormat, compile_book_with_library,
    measure_sample_pages_with_library, new_library, preview_chapter,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSummary {
    pub id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub word_count: usize,
    pub block_count: usize,
    pub children: Vec<NodeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructureReport {
    pub quire_version: &'static str,
    pub title: String,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub total_nodes: usize,
    pub chapter_count: usize,
    pub total_words: usize,
    pub asset_count: usize,
    pub asset_bytes: usize,
    pub loaded_font_families: Vec<String>,
    pub volumes: Vec<VolumeEstimate>,
    pub boilerplate_candidates: Vec<BoilerplateCandidate>,
    pub tree: Vec<NodeSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSettingsView {
    pub volume_id: u32,
    pub title: String,
    pub subtitle: Option<String>,
    pub author_line: Option<String>,
    pub chapter_count: usize,
    pub toc: TocConfig,
    pub layout: LayoutSpec,
    pub imposition: ImpositionSpec,
    pub paper_caliper_mm: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TocPatch {
    pub enabled: Option<bool>,
    pub title: Option<String>,
    pub style: Option<TocStyle>,
    pub depth: Option<u8>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypographyPatch {
    pub trim_width_mm: Option<f64>,
    pub trim_height_mm: Option<f64>,
    pub margin_inner_mm: Option<f64>,
    pub margin_outer_mm: Option<f64>,
    pub margin_top_mm: Option<f64>,
    pub margin_bottom_mm: Option<f64>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f64>,
    pub leading_pt: Option<f64>,
    pub indent_em: Option<f64>,
    /// Controls how chapters start: `"recto"` (odd page), `"next_page"`, or `"same_page"`.
    pub chapter_start: Option<ChapterStart>,
    pub chapter_break_space_mm: Option<f64>,
    pub chapter_top_space_mm: Option<f64>,
    pub chapter_heading_style: Option<ChapterHeadingStyle>,
    pub include_title_page: Option<bool>,
    pub justify: Option<bool>,
    pub hyphenate: Option<bool>,
    pub widow_orphan_control: Option<bool>,
    pub running_headers: Option<bool>,
    pub folio_position: Option<FolioPosition>,
    /// Shorthand for `toc.enabled`.
    pub include_toc: Option<bool>,
    /// Full TOC customization (`enabled`, `title`, `style`, `depth`).
    pub toc: Option<TocPatch>,
    pub scene_break_glyph: Option<String>,
    pub scene_break_asset: Option<Option<AssetId>>,
    pub drop_cap: Option<DropCapStyle>,
    /// Per-chapter nudges merged into `layout.chapter_overrides`.
    #[serde(default)]
    pub chapter_overrides: BTreeMap<NodeId, ChapterOverride>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImpositionPatch {
    pub sheet_width_mm: Option<f64>,
    pub sheet_height_mm: Option<f64>,
    pub sheets_per_signature: Option<usize>,
    pub balance_signatures: Option<bool>,
    pub flip_edge: Option<FlipEdge>,
    pub creep_mm: Option<f64>,
    pub back_offset_x_mm: Option<f64>,
    pub back_offset_y_mm: Option<f64>,
    pub fold_marks: Option<bool>,
    pub trim_marks: Option<bool>,
    pub collation_marks: Option<bool>,
    pub paper_caliper_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NudgeAction {
    pub node_id: NodeId,
    pub title: String,
    pub before_trailing_lines: usize,
    pub leading_delta_pt: f64,
    pub tracking_em: f64,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NudgeReport {
    pub dry_run: bool,
    pub volume_id: u32,
    pub before_pages: usize,
    pub after_pages: usize,
    pub before_short_trailing: usize,
    pub after_short_trailing: usize,
    pub before_sheets: usize,
    pub after_sheets: usize,
    pub actions: Vec<NudgeAction>,
}

/// Layer 2 stateful command bus serving MCP, CLI, tests, and the browser WASM worker.
/// Zero duplicated domain logic across presentation layers.
pub struct QuireSession {
    project: Option<Project>,
    fonts: FontRegistry,
    library: LazyHash<Library>,
    compiled_cache: BTreeMap<u32, CompiledBook>,
    traces: TraceBuffer,
}

impl Default for QuireSession {
    fn default() -> Self {
        Self::new()
    }
}

impl QuireSession {
    pub fn new() -> Self {
        Self {
            project: None,
            fonts: FontRegistry::new(),
            library: new_library(),
            compiled_cache: BTreeMap::new(),
            traces: TraceBuffer::default(),
        }
    }

    pub fn set_verbose_logging(&mut self, enabled: bool) {
        self.traces.set_verbose_stderr(enabled);
    }

    pub fn is_verbose_logging(&self) -> bool {
        self.traces.is_verbose_stderr()
    }

    /// Exports a privacy-safe diagnostic bundle (version, target, font count, project counts/settings,
    /// and recent trace events — ZERO book text, titles, or file paths).
    pub fn export_trace_report(&self) -> DiagnosticBundle {
        self.traces
            .build_bundle(self.fonts.face_count(), self.project.as_ref())
    }

    pub fn clear_traces(&mut self) {
        self.traces.clear();
    }

    pub fn add_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        self.compiled_cache.clear();
        let added = self.fonts.add_font_bytes(bytes);
        if added > 0 {
            self.traces.record_ok(
                "add_font_bytes",
                None,
                format!("registered {added} font face(s)"),
            );
        }
        added
    }

    pub fn font_families(&self) -> Vec<String> {
        self.fonts.families()
    }

    pub fn project(&self) -> Result<&Project, SessionError> {
        self.project.as_ref().ok_or(SessionError::NoProject)
    }

    fn project_mut(&mut self) -> Result<&mut Project, SessionError> {
        self.project.as_mut().ok_or(SessionError::NoProject)
    }

    fn record_result<T>(
        &mut self,
        op: &str,
        sw: &Stopwatch,
        res: Result<T, SessionError>,
        ok_summary: impl FnOnce(&T) -> String,
    ) -> Result<T, SessionError> {
        let elapsed = sw.elapsed_ms();
        match &res {
            Ok(val) => self.traces.record_ok(op, elapsed, ok_summary(val)),
            Err(err) => self.traces.record_err(op, elapsed, "failed", err),
        }
        res
    }

    pub fn add_custom_asset(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<AssetId, SessionError> {
        let sw = Stopwatch::start();
        let byte_len = bytes.len();
        let res = (|| {
            let project = self.project_mut()?;
            let aid = project.custom_assets.insert(id, mime, bytes);
            self.compiled_cache.clear();
            Ok(aid)
        })();
        self.record_result("add_custom_asset", &sw, res, |_| {
            format!("stored custom asset ({byte_len} bytes)")
        })
    }

    pub fn import_source(
        &mut self,
        importer: &dyn Importer,
        bytes: &[u8],
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let format_id = importer.format_id();
        let input_bytes = bytes.len();
        let res = (|| {
            let work = importer.import(bytes)?;
            self.project = Some(Project::from_work(work));
            self.compiled_cache.clear();
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_source", &sw, res, |r| {
            format!(
                "format={format_id} input={input_bytes}B chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    pub fn load_project_archive(&mut self, bytes: &[u8]) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            let project = import_project_archive(bytes)?;
            self.project = Some(project);
            self.compiled_cache.clear();
            self.inspect_structure(0, 40)
        })();
        self.record_result("load_project_archive", &sw, res, |r| {
            format!(
                "archive={input_bytes}B volumes={} chapters={} words={}",
                r.volumes.len(),
                r.chapter_count,
                r.total_words
            )
        })
    }

    pub fn export_project_archive(&mut self) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            Ok(export_project_archive(project)?)
        })();
        self.record_result("export_project_archive", &sw, res, |b| {
            format!("exported {} bytes", b.len())
        })
    }

    pub fn inspect_structure(
        &self,
        tree_offset: usize,
        tree_limit: usize,
    ) -> Result<StructureReport, SessionError> {
        let project = self.project()?;
        let work = &project.work;
        let total_top = work.tree.len();
        let slice = if tree_offset >= total_top {
            &[][..]
        } else {
            &work.tree[tree_offset..tree_offset.saturating_add(tree_limit).min(total_top)]
        };

        Ok(StructureReport {
            quire_version: QUIRE_VERSION,
            title: work.metadata.title.clone(),
            authors: work.metadata.authors.clone(),
            language: work.metadata.language.clone(),
            total_nodes: work.total_nodes(),
            chapter_count: work.chapter_nodes().len(),
            total_words: work.total_words(),
            asset_count: work.assets.len(),
            asset_bytes: work.assets.total_bytes(),
            loaded_font_families: self.fonts.families(),
            volumes: summarize_volumes(project),
            boilerplate_candidates: detect_boilerplate(work),
            tree: slice.iter().map(summarize_node).collect(),
        })
    }

    pub fn get_volume_settings(&self, volume_id: u32) -> Result<VolumeSettingsView, SessionError> {
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        Ok(VolumeSettingsView {
            volume_id: vol.id,
            title: vol.title.clone(),
            subtitle: vol.subtitle.clone(),
            author_line: vol.author_line.clone(),
            chapter_count: vol.node_ids.len(),
            toc: vol.toc.clone(),
            layout: vol.layout.clone(),
            imposition: vol.imposition.clone(),
            paper_caliper_mm: vol.paper_caliper_mm,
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
        let res = (|| {
            let project = self.project_mut()?;
            group_literary_nodes(&mut project.work, kind, title, member_ids)
                .map_err(SessionError::InvalidInput)
        })();
        self.record_result("group_literary", &sw, res, |id| {
            format!("grouped {count} nodes into node {}", id.0)
        })
    }

    pub fn update_node(
        &mut self,
        node_id: NodeId,
        title: Option<String>,
        kind: Option<NodeKind>,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            update_node_metadata(&mut project.work, node_id, title, kind)
                .map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(())
        })();
        self.record_result("update_node", &sw, res, |_| {
            format!("updated node {}", node_id.0)
        })
    }

    pub fn set_physical_splits(
        &mut self,
        specs: Vec<PhysicalSplitSpec>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            let out = set_physical_splits(project, specs).map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(out)
        })();
        self.record_result("set_physical_splits", &sw, res, |vols| {
            format!("configured {} physical volume(s)", vols.len())
        })
    }

    /// Auto-splits into balanced physical books targeting `target_pages` each,
    /// using a fast 3-chapter Typst calibration compile when fonts are available
    /// so actual compiled page counts stay tightly aligned with `target_pages`.
    pub fn auto_split_volumes(
        &mut self,
        node_ids: Option<Vec<NodeId>>,
        target_pages: usize,
        title_prefix: Option<&str>,
        subtitle_pattern: Option<&str>,
    ) -> Result<Vec<VolumeEstimate>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let (ids, layout) = {
                let project = self.project()?;
                let ids = node_ids.unwrap_or_else(|| {
                    project
                        .work
                        .chapter_nodes()
                        .into_iter()
                        .map(|n| n.id)
                        .collect()
                });
                let layout = project
                    .volumes
                    .first()
                    .map(|v| v.layout.clone())
                    .unwrap_or_default();
                (ids, layout)
            };

            let calibration_scale = self.calibrate_page_scale(&ids, &layout);
            let project = self.project_mut()?;
            let out = auto_split_physical_books(
                project,
                &ids,
                target_pages,
                title_prefix,
                subtitle_pattern,
                calibration_scale,
            )
            .map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(out)
        })();
        self.record_result("auto_split_volumes", &sw, res, |vols| {
            format!(
                "target={target_pages}pp -> {} physical volume(s)",
                vols.len()
            )
        })
    }

    fn calibrate_page_scale(&self, ids: &[NodeId], layout: &LayoutSpec) -> Option<f64> {
        if self.fonts.face_count() == 0 || ids.len() < 3 {
            return None;
        }
        let project = self.project.as_ref()?;
        let sample_ids = [ids[0], ids[ids.len() / 2], ids[ids.len() - 1]];
        let est: f64 = sample_ids
            .iter()
            .filter_map(|&id| project.work.find_node(id))
            .map(|n| estimate_node_pages(n, layout))
            .sum();
        if est < 1.0 {
            return None;
        }
        let actual = measure_sample_pages_with_library(
            &project.work,
            &sample_ids,
            layout,
            &self.fonts,
            &self.library,
        )
        .ok()?;
        Some((actual as f64 / est).clamp(0.55, 1.6))
    }

    pub fn read_chapter(
        &self,
        node_id: NodeId,
        offset: usize,
        limit: usize,
    ) -> Result<ChapterView, SessionError> {
        let project = self.project()?;
        read_chapter(&project.work, node_id, offset, limit)
            .ok_or(SessionError::NodeNotFound(node_id.0))
    }

    pub fn edit_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
        new_text: String,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            edit_block_text(&mut project.work, node_id, block_index, new_text)
                .map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(())
        })();
        self.record_result("edit_block", &sw, res, |_| {
            format!("edited node {} block {block_index}", node_id.0)
        })
    }

    pub fn delete_block(
        &mut self,
        node_id: NodeId,
        block_index: usize,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            delete_block(&mut project.work, node_id, block_index)
                .map_err(SessionError::InvalidInput)?;
            self.compiled_cache.clear();
            Ok(())
        })();
        self.record_result("delete_block", &sw, res, |_| {
            format!("deleted node {} block {block_index}", node_id.0)
        })
    }

    pub fn replace_text(
        &mut self,
        scope: Option<&[NodeId]>,
        find: &str,
        replace: &str,
        case_sensitive: bool,
    ) -> Result<ReplaceReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            let report = replace_text(&mut project.work, scope, find, replace, case_sensitive)
                .map_err(SessionError::InvalidInput)?;
            if report.replacements > 0 {
                self.compiled_cache.clear();
            }
            Ok(report)
        })();
        self.record_result("replace_text", &sw, res, |r| {
            format!(
                "replacements={} affected_nodes={}",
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
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            let report = apply_smart_typography(&mut project.work, scope, dry_run);
            if !dry_run && (report.blocks_modified > 0 || report.titles_modified > 0) {
                self.compiled_cache.clear();
            }
            Ok(report)
        })();
        self.record_result("apply_smart_typography", &sw, res, |r| {
            format!(
                "dry_run={dry_run} titles={} blocks={}",
                r.titles_modified, r.blocks_modified
            )
        })
    }

    pub fn inspect_images(&self, volume_id: u32) -> Result<Vec<ImageDiagnostic>, SessionError> {
        let project = self.project()?;
        let vol = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?;
        let mut out = Vec::with_capacity(project.work.assets.len());
        for (id, asset) in &project.work.assets.items {
            let spec = project.image_overrides.get(id).cloned().unwrap_or_default();
            out.push(inspect_image(id, asset, &spec, &vol.layout));
        }
        Ok(out)
    }

    pub fn configure_image(
        &mut self,
        asset_id: AssetId,
        spec: ImageSpec,
    ) -> Result<(), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project_mut()?;
            if project.work.assets.get(&asset_id).is_none() {
                return Err(SessionError::AssetNotFound(asset_id.0));
            }
            project.image_overrides.insert(asset_id, spec);
            self.compiled_cache.clear();
            Ok(())
        })();
        self.record_result("configure_image", &sw, res, |_| {
            "updated image print spec".to_string()
        })
    }

    pub fn set_typography(
        &mut self,
        volume_id: u32,
        patch: TypographyPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            {
                let project = self.project_mut()?;
                let vol = project
                    .volume_mut(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;

                if let Some(v) = patch.trim_width_mm {
                    vol.layout.trim_width_mm = v;
                }
                if let Some(v) = patch.trim_height_mm {
                    vol.layout.trim_height_mm = v;
                }
                if let Some(v) = patch.margin_inner_mm {
                    vol.layout.margin_inner_mm = v;
                }
                if let Some(v) = patch.margin_outer_mm {
                    vol.layout.margin_outer_mm = v;
                }
                if let Some(v) = patch.margin_top_mm {
                    vol.layout.margin_top_mm = v;
                }
                if let Some(v) = patch.margin_bottom_mm {
                    vol.layout.margin_bottom_mm = v;
                }
                if let Some(v) = patch.font_family {
                    vol.layout.font_family = v;
                }
                if let Some(v) = patch.font_size_pt {
                    vol.layout.font_size_pt = v;
                }
                if let Some(v) = patch.leading_pt {
                    vol.layout.leading_pt = v;
                }
                if let Some(v) = patch.indent_em {
                    vol.layout.indent_em = v;
                }
                if let Some(v) = patch.chapter_start {
                    vol.layout.chapter_start = v;
                }
                if let Some(v) = patch.chapter_break_space_mm {
                    vol.layout.chapter_break_space_mm = v;
                }
                if let Some(v) = patch.chapter_top_space_mm {
                    vol.layout.chapter_top_space_mm = v;
                }
                if let Some(v) = patch.chapter_heading_style {
                    vol.layout.chapter_heading_style = v;
                }
                if let Some(v) = patch.include_title_page {
                    vol.layout.include_title_page = v;
                }
                if let Some(v) = patch.justify {
                    vol.layout.justify = v;
                }
                if let Some(v) = patch.hyphenate {
                    vol.layout.hyphenate = v;
                }
                if let Some(v) = patch.widow_orphan_control {
                    vol.layout.widow_orphan_control = v;
                }
                if let Some(v) = patch.running_headers {
                    vol.layout.running_headers = v;
                }
                if let Some(v) = patch.folio_position {
                    vol.layout.folio_position = v;
                }
                if let Some(v) = patch.include_toc {
                    vol.toc.enabled = v;
                }
                if let Some(tp) = patch.toc {
                    if let Some(e) = tp.enabled {
                        vol.toc.enabled = e;
                    }
                    if let Some(t) = tp.title {
                        vol.toc.title = t;
                    }
                    if let Some(s) = tp.style {
                        vol.toc.style = s;
                    }
                    if let Some(d) = tp.depth {
                        vol.toc.depth = d.clamp(1, 3);
                    }
                }
                if let Some(v) = patch.scene_break_glyph {
                    vol.layout.scene_break_glyph = v;
                }
                if let Some(v) = patch.scene_break_asset {
                    vol.layout.scene_break_asset = v;
                }
                if let Some(v) = patch.drop_cap {
                    vol.layout.drop_cap = v;
                }
                for (nid, ov) in patch.chapter_overrides {
                    vol.layout.chapter_overrides.insert(nid, ov);
                }
            }

            self.compiled_cache.remove(&volume_id);
            self.get_volume_settings(volume_id)
        })();
        self.record_result("set_typography", &sw, res, |v| {
            format!(
                "vol={} size={}pt leading={}pt",
                v.volume_id, v.layout.font_size_pt, v.layout.leading_pt
            )
        })
    }

    pub fn set_imposition(
        &mut self,
        volume_id: u32,
        patch: ImpositionPatch,
    ) -> Result<VolumeSettingsView, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            {
                let project = self.project_mut()?;
                let vol = project
                    .volume_mut(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;

                if let Some(v) = patch.sheet_width_mm {
                    vol.imposition.sheet_width_mm = v;
                }
                if let Some(v) = patch.sheet_height_mm {
                    vol.imposition.sheet_height_mm = v;
                }
                if let Some(v) = patch.sheets_per_signature {
                    vol.imposition.sheets_per_signature =
                        v.clamp(1, crate::impose::MAX_SHEETS_PER_SIGNATURE);
                }
                if let Some(v) = patch.balance_signatures {
                    vol.imposition.balance_signatures = v;
                }
                if let Some(v) = patch.flip_edge {
                    vol.imposition.flip_edge = v;
                }
                if let Some(v) = patch.creep_mm {
                    vol.imposition.creep_mm = v;
                }
                if let Some(v) = patch.back_offset_x_mm {
                    vol.imposition.back_offset_x_mm = v;
                }
                if let Some(v) = patch.back_offset_y_mm {
                    vol.imposition.back_offset_y_mm = v;
                }
                if let Some(v) = patch.fold_marks {
                    vol.imposition.fold_marks = v;
                }
                if let Some(v) = patch.trim_marks {
                    vol.imposition.trim_marks = v;
                }
                if let Some(v) = patch.collation_marks {
                    vol.imposition.collation_marks = v;
                }
                if let Some(v) = patch.paper_caliper_mm {
                    vol.paper_caliper_mm = v.clamp(0.04, 0.4);
                }
            }

            self.compiled_cache.remove(&volume_id);
            self.get_volume_settings(volume_id)
        })();
        self.record_result("set_imposition", &sw, res, |v| {
            format!(
                "vol={} sig_sheets={} creep={}mm",
                v.volume_id, v.imposition.sheets_per_signature, v.imposition.creep_mm
            )
        })
    }

    /// Explicit, reversible helper that applies subtle per-chapter `leading_delta_pt` / `tracking_em`
    /// overrides strictly to chapters flagged with 1–4 line trailing pages, re-compiles to verify
    /// exact impact, and reverts cleanly if `dry_run = true`.
    pub fn nudge_trailing_pages(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
    ) -> Result<NudgeReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let before = self.compile_and_inspect(volume_id)?;

            let max_lead = max_leading_delta_pt.abs().clamp(0.1, 1.2);
            let max_track = max_tracking_em.abs().clamp(0.0, 0.025);

            let mut planned: Vec<(NodeId, String, usize, f64, f64)> = Vec::new();
            for stp in &before.short_trailing_pages {
                let frac = (stp.trailing_lines as f64 / 4.0).clamp(0.35, 1.0);
                let lead_delta = -((max_lead * frac) * 100.0).round() / 100.0;
                let track_delta = -((max_track * frac) * 10000.0).round() / 10000.0;
                planned.push((
                    stp.node_id,
                    stp.title.clone(),
                    stp.trailing_lines,
                    lead_delta,
                    track_delta,
                ));
            }

            if planned.is_empty() {
                return Ok(NudgeReport {
                    dry_run,
                    volume_id,
                    before_pages: before.total_pages,
                    after_pages: before.total_pages,
                    before_short_trailing: 0,
                    after_short_trailing: 0,
                    before_sheets: before.signature_plan.total_sheets,
                    after_sheets: before.signature_plan.total_sheets,
                    actions: Vec::new(),
                });
            }

            // Compile against a cloned candidate volume so errors or dry-runs never mutate live state.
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
                compile_book_with_library(
                    &project.work,
                    &candidate_vol,
                    &self.fonts,
                    &self.library,
                    &project.custom_assets,
                    &project.image_overrides,
                    &candidate_vol.imposition,
                )?
            };

            let after = compiled_candidate.diagnostics.clone();
            let remaining_ids: std::collections::HashSet<NodeId> = after
                .short_trailing_pages
                .iter()
                .map(|s| s.node_id)
                .collect();

            let actions = planned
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

            if !dry_run {
                let vol = self
                    .project_mut()?
                    .volume_mut(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                for &(nid, _, _, ld, td) in &planned {
                    let entry = vol.layout.chapter_overrides.entry(nid).or_default();
                    entry.leading_delta_pt = ld;
                    entry.tracking_em = td;
                }
                self.compiled_cache.insert(volume_id, compiled_candidate);
            }

            Ok(NudgeReport {
                dry_run,
                volume_id,
                before_pages: before.total_pages,
                after_pages: after.total_pages,
                before_short_trailing: before.short_trailing_pages.len(),
                after_short_trailing: after.short_trailing_pages.len(),
                before_sheets: before.signature_plan.total_sheets,
                after_sheets: after.signature_plan.total_sheets,
                actions,
            })
        })();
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
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let target_id = match node_id {
                Some(id) => id,
                None => *vol
                    .node_ids
                    .first()
                    .ok_or(SessionError::EmptyVolume(volume_id))?,
            };
            let node = project
                .work
                .find_node(target_id)
                .ok_or(SessionError::NodeNotFound(target_id.0))?;

            let preview = preview_chapter(
                &project.work,
                vol,
                node,
                &self.fonts,
                &self.library,
                &project.custom_assets,
                &project.image_overrides,
                max_pages,
                format,
            )?;
            Ok(preview)
        })();
        self.record_result("preview_chapter", &sw, res, |p| {
            format!(
                "vol={volume_id} node={} format={:?} pages={}/{}",
                p.node_id.0, p.format, p.rendered_pages, p.total_chapter_pages
            )
        })
    }

    pub fn compile_and_inspect(&mut self, volume_id: u32) -> Result<BookDiagnostics, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;

            let compiled = compile_book_with_library(
                &project.work,
                vol,
                &self.fonts,
                &self.library,
                &project.custom_assets,
                &project.image_overrides,
                &vol.imposition,
            )?;

            let diag = compiled.diagnostics.clone();
            self.compiled_cache.insert(volume_id, compiled);
            Ok(diag)
        })();
        self.record_result("compile_book", &sw, res, |d| {
            format!(
                "vol={volume_id} pages={} sheets={} blank_versos={} short_trailing={} widows={}",
                d.total_pages,
                d.signature_plan.total_sheets,
                d.blank_verso_pages.len(),
                d.short_trailing_pages.len(),
                d.widows_and_orphans.len()
            )
        })
    }

    pub fn compiled_pdf(&self, volume_id: u32) -> Option<&[u8]> {
        self.compiled_cache
            .get(&volume_id)
            .map(|c| c.pdf_bytes.as_slice())
    }

    pub fn impose_volume(&mut self, volume_id: u32) -> Result<ImposedResult, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let imp_spec = self
                .project()?
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?
                .imposition
                .clone();
            let raw_pdf = &self
                .compiled_cache
                .get(&volume_id)
                .ok_or_else(|| SessionError::InvalidInput("missing compiled book in cache".into()))?
                .pdf_bytes;

            Ok(impose_folio_pdf(raw_pdf, &imp_spec)?)
        })();
        self.record_result("impose_pdf", &sw, res, |r| {
            format!(
                "vol={volume_id} sides={} sheets={} bytes={}",
                r.output_pdf_pages,
                r.plan.total_sheets,
                r.pdf_bytes.len()
            )
        })
    }

    pub fn generate_calibration_sheet(
        &mut self,
        volume_id: Option<u32>,
    ) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let spec = match (&self.project, volume_id) {
                (Some(p), Some(vid)) => p
                    .volume(vid)
                    .map(|v| v.imposition.clone())
                    .unwrap_or_default(),
                (Some(p), None) => p
                    .volumes
                    .first()
                    .map(|v| v.imposition.clone())
                    .unwrap_or_default(),
                (None, _) => Default::default(),
            };
            Ok(generate_calibration_sheet_pdf(&spec)?)
        })();
        self.record_result("generate_calibration_sheet", &sw, res, |b| {
            format!("generated {} bytes (2 pages)", b.len())
        })
    }
}

fn summarize_node(node: &LiteraryNode) -> NodeSummary {
    NodeSummary {
        id: node.id,
        kind: node.kind,
        title: node.title.clone(),
        word_count: node.word_count(),
        block_count: node.blocks.len(),
        children: node.children.iter().map(summarize_node).collect(),
    }
}
