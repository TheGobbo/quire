use std::collections::{BTreeSet, HashSet};
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::archive::{ArchiveError, export_project_archive_with_stores, import_project_archive};
use crate::error::SessionError;
use crate::images::image_mime_to_ext;
use crate::importer::{Importer, ImporterRegistry, SniffedSource};
use crate::impose::{
    CreepMode, ImposedResult, creep_excessive_warning, effective_creep_mm, extract_pdf_pages,
    generate_calibration_sheet_pdf, impose_loaded_pdf_with_options, impose_pdf_with_options,
    inspect_pdf, load_pdf_for_imposition, parse_page_range, plan_signatures_for_document,
    sheet_size_slug,
};
use crate::model::{AssetId, AssetStore, Block, NodeId, Project, ProjectSource};
use crate::structure::estimate_volume_pagination;
use crate::trace::Stopwatch;
use crate::typeset::PreviewFormat;

use super::{QuireSession, StructureReport, ascii_slug, engine_imposition};

impl QuireSession {
    /// Sniffs `bytes` (and optional `filename`) through `registry`, dispatching to either
    /// pre-typeset PDF import or the matching registered literary [`Importer`], and recording
    /// privacy-safe (filename-free) pre-parse rejections into the trace buffer.
    pub fn import_with_registry(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<StructureReport, SessionError> {
        match registry.sniff(filename, &bytes) {
            Ok(SniffedSource::Pdf) => self.import_pdf(filename, bytes),
            Ok(SniffedSource::Literary(imp)) => self.import_source(imp, &bytes),
            Err(rej) => {
                self.record_trace_error(rej.op, &SessionError::InvalidInput(rej.trace_message));
                Err(SessionError::InvalidInput(rej.user_message))
            }
        }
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
            self.replace_project(Project::from_work(work), AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_source", &sw, res, |r| {
            format!(
                "format={format_id} input={input_bytes}B chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Imports a pre-typeset PDF directly for signature imposition without re-typesetting.
    pub fn import_pdf(
        &mut self,
        filename: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            let inspected = inspect_pdf(&bytes, filename).map_err(SessionError::PdfImport)?;
            let stored_bytes = inspected.repaired_bytes.unwrap_or(bytes);
            let project = Project::from_pdf(
                inspected.title,
                inspected.authors,
                inspected.page_direction,
                inspected.warnings,
                inspected.info,
                stored_bytes,
            );
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_pdf", &sw, res, |r| {
            let (pages, w, h) = r.pdf_source.as_ref().map_or((0, 0.0, 0.0), |p| {
                (p.page_count, p.page_width_mm, p.page_height_mm)
            });
            format!("input={input_bytes}B pages={pages} size={w:.1}x{h:.1}mm")
        })
    }

    pub fn load_project_archive(&mut self, bytes: &[u8]) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            let mut project = import_project_archive(bytes)?;
            for vol in &mut project.volumes {
                vol.layout.drop_cap.normalize_keys();
            }
            if let ProjectSource::PreTypesetPdf(ref mut pdf) = project.source {
                // Keep previously recorded damaged-source notices when the embedded PDF was
                // already repaired before saving (pages whose content streams were missing still
                // render blank even after cross-reference repair).
                let prior_damage_warnings: Vec<String> = pdf
                    .import_warnings
                    .iter()
                    .filter(|w| w.starts_with("source PDF appears damaged or truncated:"))
                    .cloned()
                    .collect();
                let inspected = inspect_pdf(&pdf.bytes, Some(&pdf.title)).map_err(|e| {
                    SessionError::Archive(ArchiveError::InvalidProject(format!(
                        "invalid embedded PDF: {e}"
                    )))
                })?;
                if let Some(repaired) = inspected.repaired_bytes {
                    pdf.bytes = repaired;
                }
                pdf.info = inspected.info;
                let mut merged_warnings = inspected.warnings;
                if !merged_warnings
                    .iter()
                    .any(|w| w.starts_with("source PDF appears damaged or truncated:"))
                {
                    merged_warnings.extend(prior_damage_warnings);
                }
                pdf.import_warnings = merged_warnings;
                if let Some(vol) = project.volumes.first()
                    && let Some(raw_range) = vol.imposition.page_range.as_deref()
                    && !raw_range.trim().is_empty()
                {
                    parse_page_range(raw_range, pdf.info.page_count)
                        .map_err(|e| SessionError::Archive(ArchiveError::InvalidProject(e)))?;
                }
            }
            project
                .validate()
                .map_err(|e| SessionError::Archive(ArchiveError::InvalidProject(e)))?;
            let embedded_fonts = std::mem::take(&mut project.custom_fonts);
            self.replace_project(project, embedded_fonts);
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
            let ref_assets = project.referenced_custom_asset_ids();
            let mut filtered_custom_assets = AssetStore::default();
            for (id, asset) in &project.custom_assets.items {
                if ref_assets.contains(id) {
                    filtered_custom_assets.insert(
                        id.0.clone(),
                        asset.mime.clone(),
                        asset.bytes.clone(),
                    );
                }
            }

            let ref_families = project.referenced_font_families();
            let mut embedded_fonts = AssetStore::default();
            for (fname, entry) in self.user_fonts.iter().chain(&self.archive_fonts) {
                if entry
                    .families_lower
                    .iter()
                    .any(|fam| ref_families.contains(fam))
                    && !embedded_fonts
                        .items
                        .values()
                        .any(|existing| existing.bytes == entry.bytes)
                {
                    embedded_fonts.insert(fname.clone(), entry.mime.clone(), entry.bytes.clone());
                }
            }

            Ok(export_project_archive_with_stores(
                project,
                &filtered_custom_assets,
                &embedded_fonts,
            )?)
        })();
        self.record_result("export_project_archive", &sw, res, |b| {
            format!("exported {} bytes", b.len())
        })
    }

    /// Exports every book illustration in `work.assets` into a Stored (uncompressed) ZIP archive
    /// with sanitized, basename-safe, collision-free filenames. Referenced illustrations appear
    /// first in reading order, followed by any unreferenced book assets in deterministic key order.
    pub fn export_book_assets_zip(&self) -> Result<Vec<u8>, SessionError> {
        self.require_editable_work("export_book_assets_zip")?;
        let work = self
            .project()?
            .work()
            .ok_or(SessionError::UnsupportedForPdf("export_book_assets_zip"))?;
        if work.assets.is_empty() {
            return Err(SessionError::InvalidInput(
                "book contains no illustrations to export".into(),
            ));
        }

        let mut ordered_ids: Vec<&AssetId> = Vec::with_capacity(work.assets.len());
        let mut seen: BTreeSet<&AssetId> = BTreeSet::new();
        for node in work.reading_order_nodes() {
            collect_referenced_book_asset_ids(
                &node.blocks,
                &work.assets,
                &mut seen,
                &mut ordered_ids,
            );
        }
        for id in work.assets.items.keys() {
            if seen.insert(id) {
                ordered_ids.push(id);
            }
        }

        let mut used_names_lower: HashSet<String> = HashSet::with_capacity(ordered_ids.len());
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for id in ordered_ids {
                let Some(asset) = work.assets.get(id) else {
                    continue;
                };
                let fname = safe_zip_asset_filename(&id.0, &asset.mime, &mut used_names_lower);
                writer
                    .start_file(fname, opts)
                    .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
                writer
                    .write_all(&asset.bytes)
                    .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
            }
            writer
                .finish()
                .map_err(|e| SessionError::InvalidInput(format!("zip finalize error: {e}")))?;
        }
        Ok(cursor.into_inner())
    }

    pub fn compiled_pdf(&self, volume_id: u32) -> Option<&[u8]> {
        if let Some(project) = self.project.as_ref()
            && project.is_pdf()
        {
            return project.volume(volume_id).and(project.source_pdf_bytes());
        }
        self.compiled_cache
            .get(&volume_id)
            .map(|c| c.pdf_bytes.as_slice())
    }

    pub fn impose_volume(&mut self, volume_id: u32) -> Result<ImposedResult, SessionError> {
        self.impose_volume_signature(volume_id, None)
    }

    pub fn impose_volume_signature(
        &mut self,
        volume_id: u32,
        signature_index: Option<usize>,
    ) -> Result<ImposedResult, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if signature_index == Some(0) {
                return Err(SessionError::InvalidInput(
                    "signature_index must be >= 1".into(),
                ));
            }
            let is_pdf = self.project()?.is_pdf();
            if is_pdf {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let imp_spec = vol.imposition.clone();
                imp_spec.validate().map_err(SessionError::InvalidInput)?;
                let raw_pdf = project
                    .source_pdf_bytes()
                    .ok_or_else(|| SessionError::InvalidInput("missing source PDF bytes".into()))?;
                let mut imposed = impose_pdf_with_options(
                    raw_pdf,
                    &imp_spec,
                    vol.paper_caliper_mm,
                    signature_index,
                )?;
                for warn in project.source.import_warnings() {
                    if warn.starts_with("source PDF appears damaged or truncated:")
                        && !imposed.warnings.iter().any(|w| w == warn)
                    {
                        imposed.warnings.push(warn.clone());
                    }
                }
                return Ok(imposed);
            }

            if !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, caliper_mm, margin_inner_mm) = {
                let vol = self
                    .project()?
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                (
                    engine_imposition(&vol.imposition, false),
                    vol.paper_caliper_mm,
                    vol.layout.margin_inner_mm,
                )
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;
            let raw_pdf = &self
                .compiled_cache
                .get(&volume_id)
                .ok_or_else(|| SessionError::InvalidInput("missing compiled book in cache".into()))?
                .pdf_bytes;

            let mut imposed =
                impose_pdf_with_options(raw_pdf, &imp_spec, caliper_mm, signature_index)?;
            imposed.warnings.extend(creep_excessive_warning(
                &imp_spec,
                caliper_mm,
                &imposed.plan,
                margin_inner_mm,
            ));
            Ok(imposed)
        })();
        self.record_result("impose_pdf", &sw, res, |r| {
            format!(
                "vol={volume_id} sig={:?} sides={} sheets={} bytes={}",
                signature_index,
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
                    .ok_or(SessionError::VolumeNotFound(vid))?
                    .imposition
                    .clone(),
                (None, Some(vid)) => return Err(SessionError::VolumeNotFound(vid)),
                (Some(p), None) => p
                    .volumes
                    .first()
                    .map(|v| v.imposition.clone())
                    .unwrap_or_default(),
                (None, None) => Default::default(),
            };
            spec.validate().map_err(SessionError::InvalidInput)?;
            Ok(generate_calibration_sheet_pdf(&spec)?)
        })();
        self.record_result("generate_calibration_sheet", &sw, res, |b| {
            format!("generated {} bytes (2 pages)", b.len())
        })
    }

    /// Exports every individual signature of `volume_id` as separate zero-padded PDF files
    /// bundled into a single uncompressed (Stored) ZIP archive for one-click batch printing.
    pub fn export_all_signatures_zip(
        &mut self,
        volume_id: u32,
    ) -> Result<(Vec<u8>, usize), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let is_pdf = self.project()?.is_pdf();
            if !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, caliper_mm, title_slug) = {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let slug = ascii_slug(&vol.title);
                (
                    engine_imposition(&vol.imposition, is_pdf),
                    vol.paper_caliper_mm,
                    slug,
                )
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;

            let loaded = {
                let raw_pdf: &[u8] = if is_pdf {
                    self.project()?.source_pdf_bytes().ok_or_else(|| {
                        SessionError::InvalidInput("missing source PDF bytes".into())
                    })?
                } else {
                    self.compiled_cache
                        .get(&volume_id)
                        .ok_or_else(|| {
                            SessionError::InvalidInput("missing compiled book in cache".into())
                        })?
                        .pdf_bytes
                        .as_slice()
                };
                load_pdf_for_imposition(raw_pdf)?
            };

            let plan = plan_signatures_for_document(loaded.page_count(), &imp_spec);
            let num_sigs = plan.sheets_per_sig.len().max(1);
            let pad_w = num_sigs.to_string().len().max(2);
            let sheet_tag = sheet_size_slug(&imp_spec);

            let mut cursor = Cursor::new(Vec::new());
            {
                let mut writer = ZipWriter::new(&mut cursor);
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                for sig in 1..=num_sigs {
                    let imposed =
                        impose_loaded_pdf_with_options(&loaded, &imp_spec, caliper_mm, Some(sig))?;
                    let fname = format!(
                        "{title_slug}-vol{volume_id}-sig-{sig:0pad_w$}-of-{num_sigs:0pad_w$}-{sheet_tag}.pdf"
                    );
                    writer
                        .start_file(fname, opts)
                        .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
                    writer
                        .write_all(&imposed.pdf_bytes)
                        .map_err(|e| SessionError::InvalidInput(format!("zip write error: {e}")))?;
                }
                writer
                    .finish()
                    .map_err(|e| SessionError::InvalidInput(format!("zip finalize error: {e}")))?;
            }
            Ok((cursor.into_inner(), num_sigs))
        })();
        self.record_result("export_all_signatures_zip", &sw, res, |(b, n)| {
            format!("vol={volume_id} sigs={n} bytes={}", b.len())
        })
    }

    /// Exports a fast 1-page (trim-size) or 1-sheet (imposed 1:1 on the configured print sheet)
    /// test-print PDF for checking font size, margins, and paper feel without printing a full book.
    ///
    /// Mode rules:
    /// - When `node_id` is `Some(nid)`, `page_1based` is a 1-based page within that chapter. Only
    ///   that chapter is typeset, so this works for included and excluded chapters and never
    ///   reads the compiled volume cache.
    /// - When `node_id` is `None`, `page_1based` is a 1-based page of the imported PDF or of the
    ///   whole volume (page 1 is the title page when it is enabled). An uncompiled volume is
    ///   compiled first, so the result does not depend on compile-cache state.
    /// - Imposed-sheet creep scales against the largest signature of the volume's plan: the
    ///   compiled plan for a full-volume print and the estimated plan for a chapter print, so
    ///   neither depends on compile-cache state.
    /// - When `imposed_sheet` is `true`, pages are aligned to the sheet boundary
    ///   `((page - 1) / pages_per_sheet) * pages_per_sheet + 1` so recto/verso margin parity is
    ///   preserved across Folio (4 pp), Quarto (8 pp), Octavo (16 pp), and Sextodecimo (32 pp).
    pub fn export_test_print_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<Vec<u8>, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if page_1based == 0 {
                return Err(SessionError::InvalidInput(
                    "test print page number must be >= 1".into(),
                ));
            }
            let is_pdf = self.project()?.is_pdf();
            if is_pdf && node_id.is_some() {
                return Err(SessionError::InvalidInput(
                    "node_id cannot be specified for PDF-imported projects".into(),
                ));
            }
            // Without `node_id` the page number always counts from volume page 1, so an
            // uncompiled volume is compiled first instead of falling back to Chapter 1.
            if node_id.is_none() && !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, caliper_mm, real_max_sheets) = {
                let project = self.project()?;
                let vol = project
                    .volume(volume_id)
                    .ok_or(SessionError::VolumeNotFound(volume_id))?;
                let imp = engine_imposition(&vol.imposition, is_pdf);
                let sheets_per_sig = match (&project.source, node_id) {
                    (ProjectSource::PreTypesetPdf(pdf), _) => {
                        plan_signatures_for_document(pdf.info.page_count, &imp).sheets_per_sig
                    }
                    (ProjectSource::Literary(work), Some(_)) => {
                        plan_signatures_for_document(
                            estimate_volume_pagination(
                                work,
                                vol,
                                1.0,
                                &project.containers_continued_in(volume_id),
                            )
                            .estimated_pages,
                            &imp,
                        )
                        .sheets_per_sig
                    }
                    (ProjectSource::Literary(_), None) => self
                        .compiled_cache
                        .get(&volume_id)
                        .ok_or_else(|| {
                            SessionError::InvalidInput("missing compiled book in cache".into())
                        })?
                        .diagnostics
                        .signature_plan
                        .sheets_per_sig
                        .clone(),
                };
                let real_max = sheets_per_sig.into_iter().max().unwrap_or(1).max(1);
                (imp, vol.paper_caliper_mm, real_max)
            };
            imp_spec.validate().map_err(SessionError::InvalidInput)?;

            // Scale creep for the single-sheet test print so its nested bifolia match the
            // outer sheet of the real signature instead of absorbing the full book's creep.
            let layers = imp_spec.format.spine_fold_layers();
            let real_bifolia = real_max_sheets * layers;
            let mut test_imp = imp_spec.clone();
            test_imp.sheets_per_signature = 1;
            test_imp.creep_mode = CreepMode::Manual;
            test_imp.creep_mm = if layers > 1 && real_bifolia > 1 {
                effective_creep_mm(&imp_spec, caliper_mm, real_max_sheets) * (layers - 1) as f64
                    / (real_bifolia - 1) as f64
            } else {
                0.0
            };
            test_imp.balance_signatures = false;
            test_imp.uniform_signatures = false;
            test_imp.custom_signatures = None;
            test_imp.front_flyleaves = 0;
            test_imp.back_flyleaves = 0;
            test_imp.page_range = None;

            let pps = test_imp.format.pages_per_sheet();

            // Explicit `node_id` ALWAYS renders that chapter directly (even if the volume is
            // compiled), preventing excluded-chapter test prints from exporting the wrong page.
            if node_id.is_none() {
                let raw_pdf: &[u8] = if is_pdf {
                    self.project()?.source_pdf_bytes().ok_or_else(|| {
                        SessionError::InvalidInput("missing source PDF bytes".into())
                    })?
                } else {
                    self.compiled_cache
                        .get(&volume_id)
                        .ok_or_else(|| {
                            SessionError::InvalidInput("missing compiled book in cache".into())
                        })?
                        .pdf_bytes
                        .as_slice()
                };
                let total = inspect_pdf(raw_pdf, None)?.info.page_count;
                if page_1based > total {
                    return Err(SessionError::InvalidInput(format!(
                        "page {page_1based} is out of bounds for volume {volume_id} ({total} page(s))"
                    )));
                }
                if !imposed_sheet {
                    return Ok(extract_pdf_pages(raw_pdf, &[page_1based])?);
                }
                // Align to sheet boundary so odd pages always land on recto and even pages on verso.
                let sheet_start = ((page_1based - 1) / pps) * pps + 1;
                let end = sheet_start.saturating_add(pps - 1).min(total);
                let pages: Vec<usize> = (sheet_start..=end).collect();
                let subset = extract_pdf_pages(raw_pdf, &pages)?;
                return Ok(
                    impose_pdf_with_options(&subset, &test_imp, caliper_mm, None)?.pdf_bytes,
                );
            }

            // Explicit chapter: typeset ONLY the parity-aligned chapter window.
            let (start_page, sample_count) = if imposed_sheet {
                (((page_1based - 1) / pps) * pps + 1, pps)
            } else {
                (page_1based, 1)
            };
            let preview = self.preview_chapter_window_capped(
                volume_id,
                node_id,
                sample_count,
                start_page.saturating_sub(1),
                true,
                PreviewFormat::Pdf,
                32,
            )?;
            if page_1based > preview.total_chapter_pages {
                return Err(SessionError::InvalidInput(format!(
                    "page {page_1based} is out of bounds for chapter {} ({} page(s))",
                    preview.node_id.0, preview.total_chapter_pages
                )));
            }
            let preview_pdf = preview.pdf_bytes.ok_or_else(|| {
                SessionError::InvalidInput("preview did not produce PDF bytes".into())
            })?;
            if !imposed_sheet {
                Ok(preview_pdf)
            } else {
                Ok(impose_pdf_with_options(&preview_pdf, &test_imp, caliper_mm, None)?.pdf_bytes)
            }
        })();
        self.record_result("export_test_print_pdf", &sw, res, |b| {
            format!(
                "vol={volume_id} node={node_id:?} page={page_1based} imposed_sheet={imposed_sheet} bytes={}",
                b.len()
            )
        })
    }
}

fn collect_referenced_book_asset_ids<'a>(
    blocks: &'a [Block],
    assets: &'a AssetStore,
    seen: &mut BTreeSet<&'a AssetId>,
    out: &mut Vec<&'a AssetId>,
) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                if let Some((stored_id, _)) = assets.items.get_key_value(asset_id)
                    && seen.insert(stored_id)
                {
                    out.push(stored_id);
                }
            }
            Block::BlockQuote(inner) => collect_referenced_book_asset_ids(inner, assets, seen, out),
            _ => {}
        }
    }
}

/// Produces a basename-safe, collision-free ZIP entry filename whose extension matches the
/// asset's actual MIME type (falling back to the asset ID's extension when MIME is unrecognized).
fn safe_zip_asset_filename(asset_id: &str, mime: &str, used_lower: &mut HashSet<String>) -> String {
    let base = asset_id.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let (raw_stem, raw_ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 10 => (s, Some(e)),
        _ => (base, None),
    };
    let mime_ext = image_mime_to_ext(mime);
    let ext = if mime_ext != "bin" {
        mime_ext.to_string()
    } else {
        raw_ext
            .map(|e| {
                e.chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect::<String>()
            })
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "bin".to_string())
    };
    let mut clean = String::with_capacity(raw_stem.len().min(64));
    let mut prev_sep = false;
    for ch in raw_stem.chars() {
        let mapped = if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            ch
        } else {
            '_'
        };
        if mapped == '_' {
            if !prev_sep && !clean.is_empty() {
                clean.push('_');
                prev_sep = true;
            }
        } else {
            clean.push(mapped);
            prev_sep = false;
        }
        if clean.len() >= 64 {
            break;
        }
    }
    let stem = clean.trim_matches(|c| matches!(c, '_' | '-' | '.'));
    let stem = if stem.is_empty() {
        "illustration".to_string()
    } else if is_windows_reserved_stem(stem) {
        format!("{stem}_img")
    } else {
        stem.to_string()
    };

    let first = format!("{stem}.{ext}");
    if used_lower.insert(first.to_ascii_lowercase()) {
        return first;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{stem}_{n}.{ext}");
        if used_lower.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let low = stem.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}
