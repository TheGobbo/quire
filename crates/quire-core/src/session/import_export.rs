use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::sync::Arc;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::archive::{
    ArchiveError, EditCapacity, MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES,
    export_project_archive_to_writer_with_limit, export_project_archive_with_metadata_and_limit,
    import_project_archive_from_reader, import_project_archive_with_metadata,
};
use crate::diagnostics::{
    BookDiagnostics, StructuredWarning, SystemFontSkipReason, TypstFontSkipReason, WarningCode,
    WarningDetail,
};
use crate::error::{ErrorReason, SessionError, SpecError};
use crate::export::typst_bundle::{
    TypstBundleFonts, pack_typst_bundle, prepare_typst_volume, resolve_typst_volume,
};
use crate::export::{
    ApplyPresetArgs, ExportManuscriptArgs, ExportManuscriptFormat, ExportPresetArgs,
    ManuscriptExportResult, PresetApplied, PresetExported,
    docx::export_docx,
    epub::export_epub,
    markdown::export_markdown,
    preset::{build_craft_preset, prepare_preset_application},
};
use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
use crate::importer::zip_io::ZipBudget;
use crate::importer::{
    AppendOptions, CombineOptions, ImportContext, Importer, ImporterRegistry, ReadSeek,
    SniffedSource, StructurePolicy, append_into_with_limit, merge_works, merge_works_fallible,
    open_combine_bundle_zip,
};
use crate::impose::{
    CreepMode, DuplexMode, ImposedResult, LoadedPdf, effective_creep_mm,
    generate_calibration_sheet_pdf, impose_loaded_pdf_with_options, inspect_pdf,
    load_pdf_for_imposition, parse_page_range, plan_signatures_for_document, sheet_size_slug,
};
use crate::model::layout::BUNDLED_DEFAULT_FONT;
use crate::model::{
    Asset, AssetId, AssetStore, ChapterExclusions, ImagePlacement, NodeId, PhysicalBook, Project,
    ProjectSource, is_future_archive_version,
};
use crate::structure::estimate_volume_pagination_with_images;
use crate::trace::Stopwatch;
use crate::typeset::fonts::{
    FontShadowState, Os2EmbedPolicy, font_file_embed_policy, font_mime_for_name,
};
use crate::typeset::{PreviewFormat, SceneArtwork};

use super::{QuireSession, StructureReport, ascii_slug, engine_imposition};

/// Result of exporting a portable `.quire` project archive, carrying the ZIP bytes plus any
/// non-fatal portability warnings (for example when a referenced native system font has
/// restricted OpenType `OS/2.fsType` embedding permissions or exceeds the archive entry limit).
#[derive(Debug, Clone)]
pub struct ArchiveExportResult {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
    pub structured_warnings: Vec<StructuredWarning>,
}

pub(crate) struct PrintExport {
    pub bytes: Vec<u8>,
    pub structured_warnings: Vec<StructuredWarning>,
}

#[derive(Clone, Copy)]
enum PrintTarget {
    Reading,
    Sheets(Option<usize>),
}

impl PrintTarget {
    fn includes_page(self, signatures: &[usize]) -> bool {
        match self {
            Self::Reading => true,
            Self::Sheets(None) => !signatures.is_empty(),
            Self::Sheets(Some(signature)) => signatures.contains(&signature),
        }
    }
}

fn page_content_warnings(
    warnings: &[StructuredWarning],
) -> impl Iterator<Item = &StructuredWarning> {
    warnings.iter().filter(|w| {
        matches!(
            w.detail,
            Some(
                WarningDetail::UnreadableImage { .. }
                    | WarningDetail::UnreadableLayoutAsset { .. }
                    | WarningDetail::TextOutsideTrim { .. }
                    | WarningDetail::ChapterFolioOverlap { .. }
                    | WarningDetail::AddedPageTextOverflow { .. }
            )
        )
    })
}

fn content_warnings(
    warnings: &[StructuredWarning],
    signature: Option<usize>,
) -> impl Iterator<Item = &StructuredWarning> {
    let unassigned = warnings
        .iter()
        .filter(|w| matches!(w.detail, Some(WarningDetail::UnassignedChapters { .. })));
    unassigned
        .chain(page_content_warnings(warnings))
        .filter(move |warning| match &warning.detail {
            Some(
                WarningDetail::TextOutsideTrim { signatures, .. }
                | WarningDetail::ChapterFolioOverlap { signatures, .. }
                | WarningDetail::AddedPageTextOverflow { signatures, .. },
            ) => PrintTarget::Sheets(signature).includes_page(signatures),
            _ => true,
        })
}

const ARCHIVE_MANIFEST_RESERVE_BYTES: usize = 8 * 1024 * 1024;

/// Returns the supplemental font tier rank encoded in an archive font filename:
/// - `0`: explicit archive font (including `~sys~*` escaped user files)
/// - `1`: `~sys-<rest>`
/// - `n` (`n >= 2`): `~sys<n>-<rest>`
pub(crate) fn supplemental_font_rank(name: &str) -> u32 {
    let Some(after) = name.strip_prefix("~sys") else {
        return 0;
    };
    if after.starts_with('-') {
        return 1;
    }
    let Some((digits, _rest)) = after.split_once('-') else {
        return 0;
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    digits.parse::<u32>().ok().filter(|&n| n >= 2).unwrap_or(0)
}

/// Escapes any literal `~sys*` filename so it stays at supplemental rank `0` without changing its
/// UTF-8 lexicographic order relative to every other string (`"~sys" + tail` -> `"~sys~" + tail`).
pub(super) fn escape_rank_zero_font_name(name: &str) -> String {
    if let Some(tail) = name.strip_prefix("~sys") {
        format!("~sys~{tail}")
    } else {
        name.to_string()
    }
}

/// Formats `name` for the target supplemental tier rank (`1` -> `~sys-<rest>`,
/// `n >= 2` -> `~sys<n>-<rest>`), stripping any prior supplemental rank prefix first so repeated
/// re-exports never stack prefixes.
fn with_supplemental_rank(name: &str, rank: u32) -> String {
    debug_assert!(rank >= 1);
    let stripped = if supplemental_font_rank(name) > 0 {
        name["~sys".len()..]
            .split_once('-')
            .map_or(name, |(_, rest)| rest)
    } else {
        name
    };
    if rank == 1 {
        format!("~sys-{stripped}")
    } else {
        format!("~sys{rank}-{stripped}")
    }
}

fn unique_archive_font_name<T>(base: &str, existing: &BTreeMap<AssetId, T>) -> String {
    if !existing.contains_key(&AssetId(base.to_string())) {
        return base.to_string();
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (base, None),
    };
    for suffix in 2..=10_000 {
        // Use `_` (0x5F > `.` 0x2E) so `Font.ttf` / `~sys-X.ttc` always sort before `Font_2.ttf`
        // / `~sys-X_2.ttc` in `BTreeMap` order.
        let candidate = match ext {
            Some(e) => format!("{stem}_{suffix}.{e}"),
            None => format!("{stem}_{suffix}"),
        };
        if !existing.contains_key(&AssetId(candidate.clone())) {
            return candidate;
        }
    }
    base.to_string()
}

fn bundled_font_filename(font: &typst::text::Font) -> String {
    let info = font.info();
    let fam_slug: String = info
        .family
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let fam = if fam_slug.is_empty() {
        "Font".to_string()
    } else {
        fam_slug
    };
    let weight = info.variant.weight.to_number();
    let is_italic = matches!(
        info.variant.style,
        typst::text::FontStyle::Italic | typst::text::FontStyle::Oblique
    );
    let style_suffix = match (weight >= 600, is_italic) {
        (true, true) => "BoldItalic",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (false, false) => "Regular",
    };
    let data = font.data().as_slice();
    let ext = if data.starts_with(b"ttcf") {
        "ttc"
    } else if data.starts_with(b"OTTO") {
        "otf"
    } else {
        "ttf"
    };
    format!("{fam}-{style_suffix}.{ext}")
}

struct ExportFontOptions {
    embed_system_fonts: bool,
    system_max_policy: Os2EmbedPolicy,
    check_user_and_archive_policy: bool,
    include_bundled_fonts: bool,
    skip_bundled_default_in_system: bool,
    initial_projected_bytes: usize,
    max_total_bytes: usize,
    for_typst_bundle: bool,
}

impl ExportFontOptions {
    fn archive(
        embed_system_fonts: bool,
        initial_projected_bytes: usize,
        max_total_bytes: usize,
    ) -> Self {
        Self {
            embed_system_fonts,
            system_max_policy: Os2EmbedPolicy::PreviewAndPrint,
            check_user_and_archive_policy: false,
            include_bundled_fonts: false,
            skip_bundled_default_in_system: true,
            initial_projected_bytes,
            max_total_bytes,
            for_typst_bundle: false,
        }
    }
}

// Selection borrows the existing files. Checking whether a library edit changed
// the saved book must not copy all of its fonts into a temporary archive.
struct SelectedFont<'a> {
    mime: &'a str,
    bytes: &'a [u8],
    digest: Option<&'a str>,
}

impl<'a> From<&'a super::UserFontEntry> for SelectedFont<'a> {
    fn from(entry: &'a super::UserFontEntry) -> Self {
        Self {
            mime: &entry.mime,
            bytes: &entry.bytes,
            digest: Some(&entry.digest),
        }
    }
}

struct SelectedExportFonts<'a> {
    fonts: BTreeMap<AssetId, SelectedFont<'a>>,
    warnings: Vec<StructuredWarning>,
    bundled_liberation_serif: bool,
    skipped_families: Vec<(String, &'static str)>,
}

impl SelectedExportFonts<'_> {
    fn files(&self) -> impl Iterator<Item = (&AssetId, &str, &[u8])> {
        self.fonts
            .iter()
            .map(|(id, font)| (id, font.mime, font.bytes))
    }

    fn assets(&self) -> AssetStore {
        archive_files(self.files(), true).0
    }
}

fn archive_artwork<'a>(
    project: &'a Project,
    volumes: &[PhysicalBook],
) -> impl Iterator<Item = (&'a AssetId, &'a str, &'a [u8])> {
    let referenced = if project.custom_assets.is_empty() {
        HashSet::new()
    } else {
        project.referenced_custom_asset_ids_for(volumes)
    };
    project
        .custom_assets
        .items
        .iter()
        .filter(move |(id, _)| referenced.contains(*id))
        .map(|(id, file)| (id, file.mime.as_str(), file.bytes.as_slice()))
}

/// Metadata is identical for sizing and saving. Only a real export copies the payloads.
fn archive_files<'a>(
    files: impl Iterator<Item = (&'a AssetId, &'a str, &'a [u8])>,
    include_bytes: bool,
) -> (AssetStore, usize) {
    let mut store = AssetStore::default();
    let mut total = 0usize;
    for (id, mime, bytes) in files {
        total = total.saturating_add(bytes.len());
        let mime = crate::images::sanitize_mime_type(mime, bytes);
        let data = if include_bytes {
            bytes.to_vec()
        } else {
            Vec::new()
        };
        store.items.insert(id.clone(), Asset::new(mime, data));
    }
    (store, total)
}

fn push_font_skip_warning(
    for_typst_bundle: bool,
    family_display: &str,
    family_lower: &str,
    kind: u8,
    warned_skips: &mut HashSet<(String, u8)>,
    structured_warnings: &mut Vec<StructuredWarning>,
    skipped_families: &mut Vec<(String, &'static str)>,
) {
    if !warned_skips.insert((family_lower.to_string(), kind)) {
        return;
    }
    if for_typst_bundle {
        let (reason, label) = match kind {
            0 => (
                TypstFontSkipReason::LicenseNotEditable,
                "license does not permit editable embedding",
            ),
            1 => (TypstFontSkipReason::TooLarge, "exceeds archive size limit"),
            _ => (
                TypstFontSkipReason::SystemFontsExcluded,
                "system fonts excluded",
            ),
        };
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::TypstBundleFontSkipped {
                family: family_display.to_string(),
                reason,
            },
        ));
        skipped_families.push((family_display.to_string(), label));
    } else {
        let reason = if kind == 0 {
            SystemFontSkipReason::RestrictedLicense
        } else {
            SystemFontSkipReason::TooLarge
        };
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::SystemFontNotEmbedded {
                family: family_display.to_string(),
                reason,
            },
        ));
    }
}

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
        self.import_with_registry_and_policy(registry, filename, bytes, StructurePolicy::Auto)
    }

    /// Sniffs and imports `bytes` through `registry` using an explicit [`StructurePolicy`].
    pub fn import_with_registry_and_policy(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        bytes: Vec<u8>,
        structure_policy: StructurePolicy,
    ) -> Result<StructureReport, SessionError> {
        match registry.sniff(filename, &bytes) {
            Ok(SniffedSource::Pdf) => {
                if structure_policy != StructurePolicy::Auto {
                    return Err(SessionError::UnsupportedForPdf("structure_policy"));
                }
                self.import_pdf(filename, bytes)
            }
            Ok(SniffedSource::Literary(imp)) => {
                self.import_source_named_with_policy(imp, filename, &bytes, structure_policy)
            }
            Err(mut rej) => {
                let trace = SessionError::InvalidInput(std::mem::take(&mut rej.trace_message));
                self.record_trace_error(rej.op, &trace);
                Err(rej.into_session_error())
            }
        }
    }

    pub fn import_source(
        &mut self,
        importer: &dyn Importer,
        bytes: &[u8],
    ) -> Result<StructureReport, SessionError> {
        self.import_source_named_with_policy(importer, None, bytes, StructurePolicy::Auto)
    }

    pub fn import_source_named(
        &mut self,
        importer: &dyn Importer,
        filename: Option<&str>,
        bytes: &[u8],
    ) -> Result<StructureReport, SessionError> {
        self.import_source_named_with_policy(importer, filename, bytes, StructurePolicy::Auto)
    }

    /// Streaming counterpart of [`Self::import_with_registry_and_policy`] over a seekable reader
    /// (e.g. `BufReader<File>` on native hosts).
    ///
    /// For ZIP-backed manuscripts (EPUB, DOCX), opens `ZipArchive` directly on `reader` without
    /// buffering the entire compressed container in RAM. For PDFs, checks the active runtime PDF
    /// byte ceiling upfront before reading.
    pub fn import_source_from_reader(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        reader: &mut dyn ReadSeek,
        file_len: u64,
        structure_policy: StructurePolicy,
    ) -> Result<StructureReport, SessionError> {
        match registry.sniff_reader(filename, reader, file_len) {
            Ok(SniffedSource::Pdf) => {
                if structure_policy != StructurePolicy::Auto {
                    return Err(SessionError::UnsupportedForPdf("structure_policy"));
                }
                let max_pdf = crate::policy::runtime_max_source_pdf_bytes();
                if file_len > max_pdf as u64 {
                    let mib = (file_len as f64 / (1024.0 * 1024.0) * 10.0).ceil() / 10.0;
                    return Err(SessionError::PdfImport(crate::pdf::ImposeError::TooLarge(
                        format!(
                            "source PDF is too large ({mib:.1} MiB; maximum is {} MiB)",
                            max_pdf / (1024 * 1024)
                        ),
                    )));
                }
                reader
                    .seek(SeekFrom::Start(0))
                    .map_err(|e| SessionError::InvalidInput(format!("read source PDF: {e}")))?;
                // Reserve `+ 1` so `read_to_end`'s trailing EOF probe does not double a 1 GiB Vec.
                let mut bytes = Vec::with_capacity((file_len as usize).saturating_add(1));
                reader
                    .take((max_pdf as u64).saturating_add(1))
                    .read_to_end(&mut bytes)
                    .map_err(|e| SessionError::InvalidInput(format!("read source PDF: {e}")))?;
                self.import_pdf(filename, bytes)
            }
            Ok(SniffedSource::Literary(imp)) => {
                let sw = Stopwatch::start();
                let format_id = imp.format_id();
                let res = (|| {
                    let mut content_budget = ImportContentBudget::new();
                    let mut zip_budget = ZipBudget::for_runtime();
                    let mut warnings = ImportWarningLog::new();
                    let mut ctx = ImportContext {
                        filename,
                        structure_policy,
                        content_budget: &mut content_budget,
                        zip_budget: &mut zip_budget,
                        warnings: &mut warnings,
                    };
                    let mut work = imp.import_from_reader(reader, file_len, &mut ctx)?;
                    work.attach_import_warnings(warnings);
                    let project = Project::from_work(work);
                    self.check_replacement_project_container_fit(
                        &project,
                        &BTreeMap::new(),
                        &ChapterExclusions::default(),
                    )?;
                    self.replace_project(project, AssetStore::default());
                    self.inspect_structure(0, 40)
                })();
                self.record_result("import_source", &sw, res, |r| {
                    format!(
                        "format={format_id} input={file_len}B chapters={} words={} assets={}",
                        r.chapter_count, r.total_words, r.asset_count
                    )
                })
            }
            Err(mut rej) => {
                let trace = SessionError::InvalidInput(std::mem::take(&mut rej.trace_message));
                self.record_trace_error(rej.op, &trace);
                Err(rej.into_session_error())
            }
        }
    }

    pub fn import_source_named_with_policy(
        &mut self,
        importer: &dyn Importer,
        filename: Option<&str>,
        bytes: &[u8],
        structure_policy: StructurePolicy,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let format_id = importer.format_id();
        let input_bytes = bytes.len();
        let res = (|| {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::for_runtime();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename,
                structure_policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let mut work = importer.import_with_context(bytes, &mut ctx)?;
            work.attach_import_warnings(warnings);
            let project = Project::from_work(work);
            self.check_replacement_project_container_fit(
                &project,
                &BTreeMap::new(),
                &ChapterExclusions::default(),
            )?;
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_source", &sw, res, |r| {
            format!(
                "format={format_id} input={input_bytes}B chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Combines multiple literary manuscript files in order into a fresh active project.
    /// Parses, merges, and drops one file at a time under ONE shared `ImportContentBudget` and ONE
    /// shared `ZipBudget`, rejecting `.pdf` and `.quire` files cleanly.
    pub fn import_manuscripts_with_registry(
        &mut self,
        registry: &ImporterRegistry,
        files: Vec<(String, Vec<u8>)>,
        options: CombineOptions,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let file_count = files.len();
        let res = (|| {
            let work = merge_works(registry, files, options)?;
            let project = Project::from_work(work);
            self.check_replacement_project_container_fit(
                &project,
                &BTreeMap::new(),
                &ChapterExclusions::default(),
            )?;
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_manuscripts", &sw, res, |r| {
            format!(
                "files={file_count} chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Combines a fallible stream of literary manuscript files one at a time into a fresh active
    /// project without buffering all inputs simultaneously in RAM.
    pub fn import_manuscripts_stream_with_registry(
        &mut self,
        registry: &ImporterRegistry,
        file_count_hint: usize,
        files: impl IntoIterator<Item = Result<(String, Vec<u8>), SessionError>>,
        options: CombineOptions,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let work = merge_works_fallible(registry, files, options)?;
            let project = Project::from_work(work);
            self.check_replacement_project_container_fit(
                &project,
                &BTreeMap::new(),
                &ChapterExclusions::default(),
            )?;
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_manuscripts", &sw, res, |r| {
            format!(
                "files={file_count_hint} chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Streams a Stored combine batch `.zip` (`0000-manifest.json` + ordered files) into
    /// [`merge_works_fallible`] so Local Native HTTP batches up to 200 files use 1 upload slot.
    pub fn import_manuscripts_bundle_with_registry(
        &mut self,
        registry: &ImporterRegistry,
        bundle_bytes: Vec<u8>,
        options: CombineOptions,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let bundle_len = bundle_bytes.len();
        let res = (|| {
            let stream = open_combine_bundle_zip(bundle_bytes)?;
            let work = merge_works_fallible(registry, stream, options)?;
            let project = Project::from_work(work);
            self.check_replacement_project_container_fit(
                &project,
                &BTreeMap::new(),
                &ChapterExclusions::default(),
            )?;
            self.replace_project(project, AssetStore::default());
            self.inspect_structure(0, 40)
        })();
        self.record_result("import_manuscripts", &sw, res, |r| {
            format!(
                "bundle={bundle_len}B chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    fn reject_append(&mut self, sw: &Stopwatch) -> Result<StructureReport, SessionError> {
        let err = SessionError::Rejected {
            reason: ErrorReason::AppendPdfOrQuire,
            message: "PDF and .quire files cannot be appended to a literary manuscript".into(),
        };
        self.record_result("append_manuscript", sw, Err(err), |_| String::new())
    }

    /// Appends a single literary manuscript onto the open project WITHOUT renumbering any
    /// pre-existing `NodeId` or `NodeId`-keyed binding, in one undoable asset-delta step.
    pub fn append_manuscript_with_registry(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        bytes: Vec<u8>,
        options: AppendOptions,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        if let Err(err) = self.require_editable_work("append_manuscript") {
            return self.record_result("append_manuscript", &sw, Err(err), |_| String::new());
        }
        let importer = match registry.sniff(filename, &bytes) {
            Ok(SniffedSource::Literary(imp)) => imp,
            Ok(SniffedSource::Pdf) => return self.reject_append(&sw),
            Err(rej) if rej.is_quire_archive() => return self.reject_append(&sw),
            Err(mut rej) => {
                let trace = SessionError::InvalidInput(std::mem::take(&mut rej.trace_message));
                self.record_trace_error("append_manuscript", &trace);
                return Err(rej.into_session_error());
            }
        };

        let res = (|| {
            let max_archive_total_bytes = self.archive_total_limit_bytes;
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::with_limits(
                max_archive_total_bytes,
                crate::policy::runtime_max_media_entry_bytes(),
            );
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename,
                structure_policy: options.structure_policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let mut incoming = importer.import_with_context(&bytes, &mut ctx)?;
            drop(bytes);
            incoming.attach_import_warnings(warnings);

            let mut pending = self.begin_edit(self.capture_full_snapshot("append_manuscript"))?;
            let snapshot = &mut pending.history.snap;
            snapshot.work_meta = self.capture_work_meta_snapshot();
            let result = self
                .project_mut()
                .and_then(|project| {
                    append_into_with_limit(
                        project,
                        incoming,
                        options,
                        filename,
                        max_archive_total_bytes,
                    )
                })
                .map(|delta| {
                    snapshot.asset_delta.remove_asset_ids = delta.added_asset_ids;
                    snapshot.scope = super::HistoryScope::nodes(delta.added_node_ids);
                    delta.warnings
                });
            let result = match result {
                Ok(warnings) => self.check_active_project_container_fit().map(|()| warnings),
                Err(err) => Err(err),
            };
            let (warnings, history_dropped) = self.finish_edit(pending, result)?;
            self.invalidate_compiled_all();
            let mut report = self.inspect_structure(0, 40)?;
            for warning in warnings {
                if matches!(
                    warning.detail,
                    Some(WarningDetail::BookPrintSelectionReset { .. })
                ) {
                    report.warnings.push(warning.message.clone());
                    report.structured_warnings.push(warning);
                }
            }
            if history_dropped {
                let warn = StructuredWarning::from(WarningDetail::UndoBudgetExceeded);
                report.warnings.push(warn.message.clone());
                report.structured_warnings.push(warn);
            }
            Ok(report)
        })();
        self.record_result("append_manuscript", &sw, res, |r| {
            format!(
                "input={input_bytes}B chapters={} words={} assets={}",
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
            let (inspected, preloaded) = crate::pdf::inspect_pdf_and_load(
                &bytes,
                filename,
                crate::policy::runtime_max_source_pdf_bytes(),
            )
            .map_err(SessionError::PdfImport)?;
            let project = Project::from_pdf(
                inspected.title,
                inspected.authors,
                inspected.page_direction,
                inspected.warnings,
                inspected.info,
                bytes,
            );
            self.replace_project_with_repair(
                project,
                AssetStore::default(),
                inspected.repaired_bytes,
            );
            if self.memory_profile != crate::typeset::MemoryProfile::LowMemory
                && let Some(loaded) = preloaded
            {
                self.loaded_pdf_cache = Some(((1, true), Arc::new(loaded)));
            }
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
        self.load_project_archive_inner(bytes.len() as u64, || {
            import_project_archive_with_metadata(bytes)
        })
    }

    /// Streaming `.quire` archive loader over a seekable reader (such as `BufReader<File>` on
    /// native hosts), avoiding a redundant full-file RAM buffer on large illustrated/PDF projects.
    pub fn load_project_archive_from_reader<R: Read + Seek>(
        &mut self,
        reader: R,
        input_bytes: u64,
    ) -> Result<StructureReport, SessionError> {
        self.load_project_archive_inner(input_bytes, || import_project_archive_from_reader(reader))
    }

    fn load_project_archive_inner(
        &mut self,
        input_bytes: u64,
        load: impl FnOnce() -> Result<crate::archive::ImportedArchive, ArchiveError>,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let imported = load()?;
            let mut project = imported.project;
            let newer = is_future_archive_version(&project.version)
                .then(|| StructuredWarning::archive_newer_version(&project.version));
            for vol in &mut project.volumes {
                vol.layout.drop_cap.normalize_keys();
            }
            let repaired_pdf = if let ProjectSource::PreTypesetPdf(ref mut pdf) = project.source {
                // Older projects may contain only the repaired copy. Preserve
                // prior findings that reinspection can no longer recover.
                let inspected =
                    inspect_pdf(&pdf.bytes, Some(&pdf.title)).map_err(ArchiveError::InvalidPdf)?;
                pdf.info = inspected.info;
                let mut merged_warnings = inspected.warnings;
                let mut damage: HashSet<_> = merged_warnings
                    .iter()
                    .filter(|w| w.code == WarningCode::SourcePdfDamaged)
                    .map(|w| w.page)
                    .collect();
                let mut other = HashSet::new();
                for warn in std::mem::take(&mut pdf.import_warnings) {
                    let keep = match warn.code {
                        WarningCode::SourcePdfDamaged => damage.insert(warn.page),
                        WarningCode::DroppedContent => other.insert(warn.message.clone()),
                        WarningCode::General if warn.detail.is_none() => {
                            other.insert(warn.message.clone())
                        }
                        _ => false,
                    };
                    if keep {
                        merged_warnings.push(warn);
                    }
                }
                pdf.import_warnings = merged_warnings;
                if let Some(vol) = project.volumes.first()
                    && let Some(raw_range) = vol.imposition.page_range.as_deref()
                    && !raw_range.trim().is_empty()
                {
                    parse_page_range(raw_range, pdf.info.page_count).map_err(|e| {
                        SessionError::Archive(ArchiveError::InvalidProject(SpecError::Settings(e)))
                    })?;
                }
                inspected.repaired_bytes
            } else {
                None
            };
            project
                .validate()
                .map_err(|e| SessionError::Archive(ArchiveError::InvalidProject(e)))?;
            let embedded_fonts = std::mem::take(&mut project.custom_fonts);
            let parsed_embedded = self.parse_embedded_archive_fonts(embedded_fonts);
            self.check_replacement_project_container_fit(
                &project,
                &parsed_embedded,
                &imported.exclusions,
            )?;
            self.replace_project_with_parsed_fonts(project, parsed_embedded, repaired_pdf);
            self.exclusions = imported.exclusions;
            self.prune_structural_metadata();
            let mut report = self.inspect_structure(0, 40)?;
            if let Some(warn) = newer {
                report.warnings.push(warn.message.clone());
                report.structured_warnings.push(warn);
            }
            Ok(report)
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

    /// Exports a `.quire` archive without embedding OS system fonts (used for same-machine
    /// local drafts and Bookshelf checkpoints where host fonts remain available). User-library
    /// and previously embedded archive fonts are always preserved.
    pub fn export_project_archive(&mut self) -> Result<Vec<u8>, SessionError> {
        self.export_project_archive_with_options(false)
            .map(|r| r.bytes)
    }

    /// Exports a portable `.quire` archive, embedding referenced non-bundled native system fonts
    /// permitted by OpenType `OS/2.fsType` and reporting structured portability warnings when a
    /// referenced system font cannot be embedded.
    pub fn export_project_archive_with_report(
        &mut self,
    ) -> Result<ArchiveExportResult, SessionError> {
        self.export_project_archive_with_options(true)
    }

    /// Exact byte size of custom and embedded fonts selected for a local `.quire` archive
    /// (excluding shadowed library/supplemental faces), cached by `(state_version, font_rev)`.
    pub(super) fn referenced_custom_font_bytes(&self, project: &Project) -> usize {
        if project.is_pdf() || (self.user_fonts.is_empty() && self.archive_fonts.is_empty()) {
            return 0;
        }
        if let Ok(guard) = self.archive_font_bytes_cache.lock()
            && let Some((ver, rev, bytes)) = *guard
            && ver == self.state_version
            && rev == self.font_rev
        {
            return bytes;
        }
        let families = self.archive_font_families(project);
        let bytes: usize = self
            .select_export_fonts(
                &families,
                &HashSet::new(),
                &ExportFontOptions::archive(false, 0, self.archive_total_limit_bytes),
            )
            .fonts
            .values()
            .map(|font| font.bytes.len())
            .sum();
        if let Ok(mut guard) = self.archive_font_bytes_cache.lock() {
            *guard = Some((self.state_version, self.font_rev, bytes));
        }
        bytes
    }

    /// Verifies that a candidate project replacing the active project stays within the session's
    /// archive container ceiling (`archive_total_limit_bytes + ARCHIVE_CONTAINER_OVERHEAD_BYTES`)
    /// under `self.user_fonts` plus ONLY `candidate_archive_fonts` (never the outgoing book's old
    /// `self.archive_fonts`), using the exact same `required_archive_families` font selection as
    /// `EditCapacity` and `export_project_archive`'s fallback-drop retry.
    pub(super) fn check_replacement_project_container_fit(
        &self,
        project: &Project,
        candidate_archive_fonts: &BTreeMap<super::BookFontKey, super::UserFontEntry>,
        exclusions: &ChapterExclusions,
    ) -> Result<(), SessionError> {
        self.check_candidate_project_container_fit(
            project,
            candidate_archive_fonts,
            false,
            exclusions,
        )
    }

    pub(super) fn check_active_project_container_fit(&self) -> Result<(), SessionError> {
        let project = self.project()?;
        self.check_candidate_project_container_fit(
            project,
            &self.archive_fonts,
            true,
            &self.exclusions,
        )
    }

    fn check_candidate_project_container_fit(
        &self,
        project: &Project,
        candidate_archive_fonts: &BTreeMap<super::BookFontKey, super::UserFontEntry>,
        use_live_registry: bool,
        exclusions: &ChapterExclusions,
    ) -> Result<(), SessionError> {
        let max_total = self.archive_total_limit_bytes;
        let (filtered_custom, custom_bytes) =
            archive_files(archive_artwork(project, &project.volumes), false);

        // Fast upper-bound admission check (`O(entries + nodes)` quick `6 * len + 2` manifest
        // bound first, falling back to an `O(text bytes)` escape scan only when needed; avoids
        // script-fallback font scanning and full manuscript JSON serialization): bound binary
        // payloads, ZIP framing, and `project.json` manifest size across all library and
        // candidate archive fonts with zero temporary font-tier allocations.
        let book_bytes = project.work().map_or_else(
            || project.source_pdf_bytes().map_or(0, <[u8]>::len),
            |w| w.assets.total_bytes(),
        );
        let max_font_bytes: usize = if project.is_pdf() {
            0
        } else {
            self.user_fonts
                .values()
                .chain(candidate_archive_fonts.values())
                .map(|e| e.bytes.len())
                .fold(0usize, usize::saturating_add)
        };
        let worst_binary = book_bytes
            .saturating_add(custom_bytes)
            .saturating_add(max_font_bytes);
        let candidate_font_meta = || {
            let include = !project.is_pdf();
            self.user_fonts
                .iter()
                .filter(move |_| include)
                .map(|(name, entry)| (name.as_str(), entry.mime.as_str()))
                .chain(
                    Self::candidate_archive_font_meta(candidate_archive_fonts)
                        .filter(move |_| include),
                )
        };
        let worst_framing = crate::archive::estimate_project_zip_framing_upper_bound(
            project,
            &filtered_custom,
            candidate_font_meta().map(|(name, _)| name),
            crate::archive::MAX_FONT_NAME_EXPANSION_BYTES,
            max_total > 2 * 1024 * 1024 * 1024,
        );
        if worst_framing <= crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES
            && let Some(remaining_total) = max_total.checked_sub(worst_binary)
        {
            let empty_fonts = AssetStore::default();
            let extra_fonts_quick = crate::archive::estimate_candidate_fonts_manifest_upper_bound(
                candidate_font_meta(),
                false,
            );
            if crate::archive::manifest_fits_fast_bound(
                project,
                &filtered_custom,
                &empty_fonts,
                extra_fonts_quick,
                || {
                    crate::archive::estimate_candidate_fonts_manifest_upper_bound(
                        candidate_font_meta(),
                        true,
                    )
                },
                exclusions,
                remaining_total,
            ) {
                return Ok(());
            }
        }

        // Exact check matching `edit_capacity_for` and `export_project_archive`'s required-family
        // retry (automatic fallback user fonts are droppable when space is tight).
        let (selected_fonts, font_bytes) = if project.is_pdf()
            || (self.user_fonts.is_empty() && candidate_archive_fonts.is_empty())
        {
            (AssetStore::default(), 0)
        } else {
            let configured = project.referenced_font_families();
            let mut families = configured.clone();
            if !candidate_archive_fonts.is_empty() {
                families = self.archive_font_families_for_with(
                    project,
                    &project.volumes,
                    SceneArtwork::Project(&project.custom_assets),
                    candidate_archive_fonts,
                    use_live_registry,
                );
                Self::required_archive_families_from(
                    candidate_archive_fonts,
                    &configured,
                    &mut families,
                );
            }
            let selected = self.select_export_fonts_with_archive(
                candidate_archive_fonts,
                &families,
                &configured,
                &ExportFontOptions::archive(false, 0, max_total),
            );
            archive_files(selected.files(), false)
        };
        crate::archive::check_project_container_fit(
            project,
            &filtered_custom,
            &selected_fonts,
            exclusions,
            custom_bytes.saturating_add(font_bytes),
            max_total,
        )
        .map_err(SessionError::Archive)
    }

    /// Stable names and digests of the fonts selected for a local save. Replacing
    /// a family can shadow an embedded face without changing any layout setting.
    pub fn archive_font_key(&self) -> Vec<(String, String)> {
        let Some(project) = self.project.as_ref().filter(|p| !p.is_pdf()) else {
            return Vec::new();
        };
        if self.user_fonts.is_empty() && self.archive_fonts.is_empty() {
            return Vec::new();
        }
        let families = self.archive_font_families(project);
        self.select_export_fonts(
            &families,
            &HashSet::new(),
            &ExportFontOptions::archive(false, 0, self.archive_total_limit_bytes),
        )
        .fonts
        .into_iter()
        .filter_map(|(id, font)| Some((id.0, font.digest?.to_owned())))
        .collect()
    }

    /// Shared tier-shadowing and face-selection engine (`user_fonts > archive_fonts > system_fonts
    /// > bundled`) used by BOTH `.quire` archive export (`PreviewAndPrint`, user/archive unchecked)
    /// and Typst source `.zip` export (`Editable`, checking all tiers).
    fn select_export_fonts(
        &self,
        ref_families: &HashSet<String>,
        system_families: &HashSet<String>,
        opts: &ExportFontOptions,
    ) -> SelectedExportFonts<'_> {
        self.select_export_fonts_with_archive(
            &self.archive_fonts,
            ref_families,
            system_families,
            opts,
        )
    }

    fn select_export_fonts_with_archive<'a>(
        &'a self,
        archive_fonts: &'a BTreeMap<super::BookFontKey, super::UserFontEntry>,
        ref_families: &HashSet<String>,
        system_families: &HashSet<String>,
        opts: &ExportFontOptions,
    ) -> SelectedExportFonts<'a> {
        let mut embedded_fonts = BTreeMap::new();
        let mut committed = FontShadowState::default();
        let mut structured_warnings: Vec<StructuredWarning> = Vec::new();
        let mut skipped_families: Vec<(String, &'static str)> = Vec::new();
        let mut warned_skips: HashSet<(String, u8)> = HashSet::new();
        let mut projected_total = opts.initial_projected_bytes;
        let mut bundled_liberation_serif = false;

        if ref_families.is_empty() {
            return SelectedExportFonts {
                fonts: embedded_fonts,
                warnings: structured_warnings,
                bundled_liberation_serif,
                skipped_families,
            };
        }

        // Helper collecting unique matching `(family_lower, family_display)` for an unshadowed UserFontEntry.
        let entry_uncovered_families =
            |entry: &super::UserFontEntry, committed: &FontShadowState| -> Vec<(String, String)> {
                let mut fams = Vec::new();
                for font in entry.parsed.fonts() {
                    let info = font.info();
                    let low = info.family.to_lowercase();
                    let is_var = info.flags.contains(typst::text::FontFlags::VARIABLE);
                    if ref_families.contains(&low)
                        && !committed.is_shadowed(&low, info.variant, is_var)
                        && !fams.iter().any(|(l, _)| l == &low)
                    {
                        fams.push((low, info.family.clone()));
                    }
                }
                fams
            };

        // Tier 1: user_fonts (single-face before collections inside ONE committed tier,
        // matching `rebuild_fonts` so same-tier static + variable faces never shadow each
        // other across the single-face/collection boundary).
        let mut user_stage = FontShadowState::default();
        let mut seen_digests: HashSet<String> = HashSet::new();
        for (filename, archive_name, entry) in self.active_library_fonts_for(archive_fonts) {
            let variants = entry.parsed.face_variants();
            let has_active_ref = variants.iter().any(|(fam, variant, is_var)| {
                ref_families.contains(fam) && !committed.is_shadowed(fam, *variant, *is_var)
            });
            if !has_active_ref {
                continue;
            }
            if opts.check_user_and_archive_policy {
                let policy = font_file_embed_policy(&entry.bytes);
                if policy > opts.system_max_policy {
                    for (low, disp) in entry_uncovered_families(entry, &committed) {
                        push_font_skip_warning(
                            opts.for_typst_bundle,
                            &disp,
                            &low,
                            0,
                            &mut warned_skips,
                            &mut structured_warnings,
                            &mut skipped_families,
                        );
                    }
                    for (fam_lower, variant, is_var) in variants {
                        if ref_families.contains(&fam_lower)
                            && !committed.is_shadowed(&fam_lower, variant, is_var)
                        {
                            user_stage.record(fam_lower, variant, is_var);
                        }
                    }
                    continue;
                }
                let entry_len = entry.bytes.len();
                if entry_len > MAX_ARCHIVE_ENTRY_BYTES
                    || projected_total.saturating_add(entry_len) > opts.max_total_bytes
                {
                    for (low, disp) in entry_uncovered_families(entry, &committed) {
                        push_font_skip_warning(
                            opts.for_typst_bundle,
                            &disp,
                            &low,
                            1,
                            &mut warned_skips,
                            &mut structured_warnings,
                            &mut skipped_families,
                        );
                    }
                    for (fam_lower, variant, is_var) in variants {
                        if ref_families.contains(&fam_lower)
                            && !committed.is_shadowed(&fam_lower, variant, is_var)
                        {
                            user_stage.record(fam_lower, variant, is_var);
                        }
                    }
                    continue;
                }
            }
            for (fam_lower, variant, is_var) in variants {
                if ref_families.contains(&fam_lower)
                    && !committed.is_shadowed(&fam_lower, variant, is_var)
                {
                    user_stage.record(fam_lower, variant, is_var);
                }
            }
            projected_total = projected_total.saturating_add(entry.bytes.len());
            let base_name = if opts.for_typst_bundle {
                filename
            } else {
                &archive_name
            };
            let stored_name = unique_archive_font_name(base_name, &embedded_fonts);
            seen_digests.insert(entry.digest.clone());
            embedded_fonts.insert(AssetId(stored_name), SelectedFont::from(entry));
        }
        committed.merge(user_stage);

        // Tier 2: archive_fonts grouped by ascending supplemental rank (skipping entries
        // completely shadowed by higher tiers). Each surviving rank moves atomically so
        // same-rank single-face static + collection variable faces stay together, and
        // stacked supplemental tiers (`~sys-`, `~sys2-`, ...) preserve exact sender order.
        let mut next_supp_rank: u32 = 1;
        for (tier, entries) in Self::book_font_tiers_from(archive_fonts) {
            let mut rank_entries: Vec<(&str, &super::UserFontEntry)> = Vec::new();
            let mut rank_digests: HashSet<&str> = HashSet::new();
            let mut rank_stage = FontShadowState::default();
            let mut rank_overlaps_higher = false;
            for single_face_pass in [true, false] {
                for &(fname, entry) in &entries {
                    // Quarantined archive fonts loaded without parsing (`face_count == 0`) stay
                    // preserved byte-for-byte in `.quire` archives so saving never strips them
                    // before the user chooses Re-enable or Remove.
                    if entry.face_count == 0 {
                        if single_face_pass
                            && !opts.for_typst_bundle
                            && self.is_font_quarantined(&entry.digest)
                            && !seen_digests.contains(&entry.digest)
                            && rank_digests.insert(entry.digest.as_str())
                        {
                            projected_total = projected_total.saturating_add(entry.bytes.len());
                            rank_entries.push((fname, entry));
                        }
                        continue;
                    }
                    if (entry.face_count == 1) != single_face_pass {
                        continue;
                    }
                    let variants = entry.parsed.face_variants();
                    let has_active_ref = variants.iter().any(|(fam, variant, is_var)| {
                        ref_families.contains(fam) && !committed.is_shadowed(fam, *variant, *is_var)
                    });
                    if !has_active_ref
                        || seen_digests.contains(&entry.digest)
                        || rank_digests.contains(entry.digest.as_str())
                    {
                        continue;
                    }
                    if opts.check_user_and_archive_policy {
                        let policy = font_file_embed_policy(&entry.bytes);
                        if policy > opts.system_max_policy {
                            for (low, disp) in entry_uncovered_families(entry, &committed) {
                                push_font_skip_warning(
                                    opts.for_typst_bundle,
                                    &disp,
                                    &low,
                                    0,
                                    &mut warned_skips,
                                    &mut structured_warnings,
                                    &mut skipped_families,
                                );
                            }
                            for (fam_lower, variant, is_var) in variants {
                                if ref_families.contains(&fam_lower)
                                    && !committed.is_shadowed(&fam_lower, variant, is_var)
                                {
                                    rank_stage.record(fam_lower, variant, is_var);
                                }
                            }
                            continue;
                        }
                        let entry_len = entry.bytes.len();
                        if entry_len > MAX_ARCHIVE_ENTRY_BYTES
                            || projected_total.saturating_add(entry_len) > opts.max_total_bytes
                        {
                            for (low, disp) in entry_uncovered_families(entry, &committed) {
                                push_font_skip_warning(
                                    opts.for_typst_bundle,
                                    &disp,
                                    &low,
                                    1,
                                    &mut warned_skips,
                                    &mut structured_warnings,
                                    &mut skipped_families,
                                );
                            }
                            for (fam_lower, variant, is_var) in variants {
                                if ref_families.contains(&fam_lower)
                                    && !committed.is_shadowed(&fam_lower, variant, is_var)
                                {
                                    rank_stage.record(fam_lower, variant, is_var);
                                }
                            }
                            continue;
                        }
                    }
                    if variants.iter().any(|(fam, variant, is_var)| {
                        ref_families.contains(fam) && committed.is_shadowed(fam, *variant, *is_var)
                    }) {
                        rank_overlaps_higher = true;
                    }
                    for (fam_lower, variant, is_var) in variants {
                        if ref_families.contains(&fam_lower)
                            && !committed.is_shadowed(&fam_lower, variant, is_var)
                        {
                            rank_stage.record(fam_lower, variant, is_var);
                        }
                    }
                    projected_total = projected_total.saturating_add(entry.bytes.len());
                    rank_digests.insert(entry.digest.as_str());
                    rank_entries.push((fname, entry));
                }
            }
            if !rank_entries.is_empty() {
                let target_rank = if !opts.for_typst_bundle
                    && (tier > super::BookFontTier::Embedded(0) || rank_overlaps_higher)
                {
                    let assigned = next_supp_rank;
                    next_supp_rank = next_supp_rank.saturating_add(1);
                    assigned
                } else {
                    0
                };
                for (fname, entry) in rank_entries {
                    let base_name = if target_rank > 0 {
                        with_supplemental_rank(fname, target_rank)
                    } else {
                        fname.to_string()
                    };
                    let stored_name = unique_archive_font_name(&base_name, &embedded_fonts);
                    seen_digests.insert(entry.digest.clone());
                    embedded_fonts.insert(AssetId(stored_name), SelectedFont::from(entry));
                }
            }
            committed.merge(rank_stage);
        }

        // Tier 3: OS system fonts (`self.system_fonts.system_fonts()`).
        let mut system_exact_handled: HashSet<(String, typst::text::FontVariant)> = HashSet::new();
        let mut system_stage = FontShadowState::default();
        if opts.embed_system_fonts || opts.for_typst_bundle {
            let mut selected_system_entries = Vec::new();
            let mut system_overlaps_higher = false;
            for entry in self.system_fonts.system_fonts() {
                let uncovered_matching: Vec<(&str, &str)> = entry
                    .families_lower
                    .iter()
                    .zip(entry.families_display.iter())
                    .filter(|(low, _)| {
                        (!opts.skip_bundled_default_in_system
                            || !low.eq_ignore_ascii_case(BUNDLED_DEFAULT_FONT))
                            && system_families.contains(*low)
                            && entry.face_variants.iter().any(|(fam, variant, is_var)| {
                                fam == *low
                                    && !committed.is_shadowed(fam, *variant, *is_var)
                                    && !system_exact_handled.contains(&(fam.clone(), *variant))
                            })
                    })
                    .map(|(low, disp)| (low.as_str(), disp.as_str()))
                    .collect();
                if uncovered_matching.is_empty() {
                    continue;
                }
                if !opts.embed_system_fonts {
                    for (low, disp) in &uncovered_matching {
                        push_font_skip_warning(
                            opts.for_typst_bundle,
                            disp,
                            low,
                            2,
                            &mut warned_skips,
                            &mut structured_warnings,
                            &mut skipped_families,
                        );
                    }
                    for (fam, variant, is_var) in &entry.face_variants {
                        if system_families.contains(fam)
                            && !committed.is_shadowed(fam, *variant, *is_var)
                        {
                            system_exact_handled.insert((fam.clone(), *variant));
                            system_stage.record(fam.clone(), *variant, *is_var);
                        }
                    }
                    continue;
                }
                if seen_digests.contains(&entry.digest)
                    || selected_system_entries.iter().any(
                        |pending: &&crate::typeset::fonts::SystemFontEntry| {
                            pending.digest == entry.digest
                        },
                    )
                {
                    continue;
                }
                if entry.embed_policy > opts.system_max_policy {
                    for (low, disp) in &uncovered_matching {
                        push_font_skip_warning(
                            opts.for_typst_bundle,
                            disp,
                            low,
                            0,
                            &mut warned_skips,
                            &mut structured_warnings,
                            &mut skipped_families,
                        );
                    }
                    for (fam, variant, is_var) in &entry.face_variants {
                        if system_families.contains(fam)
                            && !committed.is_shadowed(fam, *variant, *is_var)
                        {
                            system_exact_handled.insert((fam.clone(), *variant));
                            system_stage.record(fam.clone(), *variant, *is_var);
                        }
                    }
                    continue;
                }
                let entry_len = entry.bytes.len();
                if entry_len > MAX_ARCHIVE_ENTRY_BYTES
                    || projected_total.saturating_add(entry_len) > opts.max_total_bytes
                {
                    for (low, disp) in &uncovered_matching {
                        push_font_skip_warning(
                            opts.for_typst_bundle,
                            disp,
                            low,
                            1,
                            &mut warned_skips,
                            &mut structured_warnings,
                            &mut skipped_families,
                        );
                    }
                    for (fam, variant, is_var) in &entry.face_variants {
                        if system_families.contains(fam)
                            && !committed.is_shadowed(fam, *variant, *is_var)
                        {
                            system_exact_handled.insert((fam.clone(), *variant));
                            system_stage.record(fam.clone(), *variant, *is_var);
                        }
                    }
                    continue;
                }
                if entry
                    .face_variants
                    .iter()
                    .any(|(fam, variant, is_var)| committed.is_shadowed(fam, *variant, *is_var))
                {
                    system_overlaps_higher = true;
                }
                if uncovered_matching
                    .iter()
                    .any(|(low, _)| low.eq_ignore_ascii_case(BUNDLED_DEFAULT_FONT))
                {
                    bundled_liberation_serif = true;
                }
                selected_system_entries.push(entry);
                projected_total = projected_total.saturating_add(entry_len);
                for (fam, variant, is_var) in &entry.face_variants {
                    if system_families.contains(fam)
                        && !committed.is_shadowed(fam, *variant, *is_var)
                    {
                        system_exact_handled.insert((fam.clone(), *variant));
                        system_stage.record(fam.clone(), *variant, *is_var);
                    }
                }
            }

            // Assign all embedded OS fonts from this export to one atomic tier rank so
            // same-tier static + variable faces stay together on reopen while still ranking
            // strictly below any higher tier (`user_fonts` / `archive_fonts`) they overlap.
            let sys_target_rank = if !opts.for_typst_bundle && system_overlaps_higher {
                next_supp_rank
            } else {
                0
            };
            for entry in selected_system_entries {
                let base_name = if sys_target_rank > 0 {
                    with_supplemental_rank(&entry.name, sys_target_rank)
                } else if opts.for_typst_bundle {
                    entry.name.clone()
                } else {
                    escape_rank_zero_font_name(&entry.name)
                };
                let fname = unique_archive_font_name(&base_name, &embedded_fonts);
                embedded_fonts.insert(
                    AssetId(fname),
                    SelectedFont {
                        mime: entry.mime,
                        bytes: entry.bytes.as_slice(),
                        digest: Some(&entry.digest),
                    },
                );
            }
        }
        committed.merge(system_stage);

        // Tier 4: Bundled runtime fonts loaded via `add_font_bytes` (e.g. `Liberation Serif`)
        // packaged ONLY for standalone Typst source `.zip` exports (never `.quire` archives).
        if opts.include_bundled_fonts {
            let mut handled_bundled_buffers: Vec<&[u8]> = Vec::new();
            for font in self.system_fonts.fonts() {
                let info = font.info();
                let fam_lower = info.family.to_lowercase();
                let is_var = info.flags.contains(typst::text::FontFlags::VARIABLE);
                if !ref_families.contains(&fam_lower)
                    || committed.is_shadowed(&fam_lower, info.variant, is_var)
                    || system_exact_handled.contains(&(fam_lower.clone(), info.variant))
                {
                    continue;
                }
                let raw = font.data().as_slice();
                // Never bypass Tier 3 for OS system fonts already tracked in `system_fonts`.
                if self
                    .system_fonts
                    .system_fonts()
                    .iter()
                    .any(|se| se.bytes.as_slice() == raw)
                {
                    continue;
                }
                if handled_bundled_buffers.contains(&raw)
                    || embedded_fonts
                        .values()
                        .any(|existing| existing.bytes == raw)
                {
                    continue;
                }
                handled_bundled_buffers.push(raw);

                let policy = font_file_embed_policy(raw);
                if policy > opts.system_max_policy {
                    push_font_skip_warning(
                        opts.for_typst_bundle,
                        &info.family,
                        &fam_lower,
                        0,
                        &mut warned_skips,
                        &mut structured_warnings,
                        &mut skipped_families,
                    );
                    continue;
                }
                if raw.len() > MAX_ARCHIVE_ENTRY_BYTES
                    || projected_total.saturating_add(raw.len()) > opts.max_total_bytes
                {
                    push_font_skip_warning(
                        opts.for_typst_bundle,
                        &info.family,
                        &fam_lower,
                        1,
                        &mut warned_skips,
                        &mut structured_warnings,
                        &mut skipped_families,
                    );
                    continue;
                }
                if fam_lower.eq_ignore_ascii_case(BUNDLED_DEFAULT_FONT) {
                    bundled_liberation_serif = true;
                }
                let base_name = bundled_font_filename(font);
                let fname = unique_archive_font_name(&base_name, &embedded_fonts);
                let mime = font_mime_for_name(&fname);
                projected_total = projected_total.saturating_add(raw.len());
                embedded_fonts.insert(
                    AssetId(fname),
                    SelectedFont {
                        mime,
                        bytes: raw,
                        digest: None,
                    },
                );
            }
        }

        SelectedExportFonts {
            fonts: embedded_fonts,
            warnings: structured_warnings,
            bundled_liberation_serif,
            skipped_families,
        }
    }

    fn required_archive_families_from(
        archive_fonts: &BTreeMap<super::BookFontKey, super::UserFontEntry>,
        configured: &HashSet<String>,
        families: &mut HashSet<String>,
    ) {
        let mut required = configured.clone();
        for entry in archive_fonts.values() {
            required.extend(entry.families_lower.iter().cloned());
        }
        families.retain(|family| required.contains(family));
    }

    fn required_archive_families(
        &self,
        configured: &HashSet<String>,
        families: &mut HashSet<String>,
    ) {
        Self::required_archive_families_from(&self.archive_fonts, configured, families);
    }

    /// A different script can activate an archived face even when the edit
    /// shrinks the text. This upper bound only decides whether to recheck the
    /// candidate. It never rejects a change or selects files for a real export.
    pub(super) fn reserve_fallbacks(
        &self,
        project: &Project,
        before: EditCapacity,
    ) -> Option<EditCapacity> {
        if self.archive_fonts.is_empty() {
            return None;
        }
        let mut families = project.referenced_font_families();
        let configured = families.len();
        for font in self.archive_fonts.values() {
            families.extend(font.families_lower.iter().cloned());
        }
        if families.len() == configured {
            return None;
        }

        // Count all possible files without deduplication or shadowing. Reserve
        // the longest supplemental rank and collision suffix for each name.
        let mut possible = AssetStore::default();
        let mut bytes = 0_i64;
        for (i, (name, font)) in self.named_custom_fonts().enumerate() {
            if font.face_count != 0 && !font.families_lower.iter().any(|f| families.contains(f)) {
                continue;
            }
            let id = AssetId(format!("~sys{}-{i}-{name}_{}", u32::MAX, u32::MAX));
            let mime = crate::images::sanitize_mime_type(&font.mime, &font.bytes);
            possible.items.insert(id, Asset::new(mime, Vec::new()));
            bytes += font.bytes.len() as i64;
        }
        // project.json stores names and MIME types. Charging the font payload
        // against that entry too can force a whole-book snapshot on a dry run.
        let metadata = crate::archive::json_bytes(&BTreeMap::from([("custom_fonts", possible)]));
        Some(before.changed(metadata, bytes))
    }

    /// Check a validated craft upload before either host persists it. A smaller
    /// file can still grow project.json when its detected format changes.
    pub fn check_craft_upload_capacity(
        &self,
        id: &AssetId,
        canonical_mime: &str,
        new_bytes: usize,
    ) -> Result<(), SessionError> {
        let Some(delta) = self.check_custom_asset_delta(id, new_bytes)? else {
            return Ok(());
        };
        let project = self.project()?;
        let (mut assets, _) = archive_files(archive_artwork(project, &project.volumes), false);
        let old_size = crate::archive::json_bytes(&assets);
        assets
            .items
            .insert(id.clone(), Asset::new(canonical_mime, Vec::new()));
        let before = self.edit_archive_capacity()?;
        let repaired = std::iter::once(id)
            .filter(|id| !project.work().is_some_and(|w| w.assets.get(id).is_some()));
        self.after_image_repairs(project, before, repaired)
            .changed(crate::archive::json_bytes(&assets) - old_size, delta)
            .check_change(before)
            .map_err(|limit| crate::edit::EditError::ArchiveFull(limit).into())
    }

    pub(super) fn edit_archive_capacity(&self) -> Result<EditCapacity, SessionError> {
        let project = self.project()?;
        Ok(*self
            .edit_capacity
            .get_or_init(|| self.capacity_for_books(project, &project.volumes, &self.exclusions)))
    }

    pub(super) fn measure_archive_capacity(&self) -> Result<EditCapacity, SessionError> {
        let project = self.project()?;
        Ok(self.capacity_for_books(project, &project.volumes, &self.exclusions))
    }

    pub(super) fn capacity_for_books(
        &self,
        project: &Project,
        volumes: &[PhysicalBook],
        exclusions: &ChapterExclusions,
    ) -> EditCapacity {
        self.archive_capacity(
            project,
            volumes,
            exclusions,
            SceneArtwork::Project(&project.custom_assets),
        )
    }

    /// A broken scene divider prints a glyph instead. Repairing it can remove
    /// the last use of an embedded face. Recheck that case without swapping bytes.
    pub(super) fn after_image_repairs<'a>(
        &self,
        project: &Project,
        before: EditCapacity,
        changed: impl Iterator<Item = &'a AssetId>,
    ) -> EditCapacity {
        if self.archive_fonts.is_empty() {
            return before;
        }
        let scenes: HashSet<_> = project
            .volumes
            .iter()
            .filter_map(|book| book.layout.scene_break_asset.as_ref())
            .collect();
        let repaired: HashSet<_> = changed
            .filter(|id| {
                scenes.contains(id)
                    && project
                        .work()
                        .and_then(|w| w.assets.get(id))
                        .or_else(|| project.custom_assets.get(id))
                        .is_some_and(|asset| asset.cached_intrinsic_dims().is_err())
            })
            .collect();
        if repaired.is_empty() {
            return before;
        }
        self.archive_capacity(
            project,
            &project.volumes,
            &self.exclusions,
            SceneArtwork::Repaired(&project.custom_assets, &repaired),
        )
    }

    fn archive_capacity(
        &self,
        project: &Project,
        volumes: &[PhysicalBook],
        exclusions: &ChapterExclusions,
        artwork: SceneArtwork<'_>,
    ) -> EditCapacity {
        let configured = project.referenced_font_families_for(volumes);
        let mut families = configured.clone();
        if !self.archive_fonts.is_empty() {
            families = self.archive_font_families_for(project, volumes, artwork);
            self.required_archive_families(&configured, &mut families);
        }
        let selected = self.select_export_fonts(
            &families,
            &configured,
            &ExportFontOptions::archive(false, 0, self.archive_total_limit_bytes),
        );
        let (fonts, font_bytes) = archive_files(selected.files(), false);
        let (assets, asset_bytes) = archive_files(archive_artwork(project, volumes), false);
        let cached_work_bytes = self.work_metrics_cache.lock().ok().and_then(|mut cache| {
            cache.sync_gen(self.work_gen);
            cache.work_json_bytes
        });
        let (cap, computed_work_bytes) = EditCapacity::project_with_work_bytes_and_limit(
            project,
            volumes,
            &assets,
            &fonts,
            exclusions,
            asset_bytes.saturating_add(font_bytes),
            cached_work_bytes,
            self.archive_total_limit_bytes,
        );
        if let Some(work_bytes) = computed_work_bytes
            && cached_work_bytes.is_none()
            && let Ok(mut cache) = self.work_metrics_cache.lock()
            && cache.work_gen == self.work_gen
        {
            cache.work_json_bytes = Some(work_bytes);
        }
        cap
    }

    /// A text edit can activate a large library font even without growing the text.
    /// If the archive is full, preserve the manuscript, selected fonts and embedded
    /// faces. Only newly discovered fallbacks may be left on the sender's machine.
    fn pack_archive_fonts(
        &self,
        project: &Project,
        options: &ExportFontOptions,
        pack: impl Fn(&AssetStore) -> Result<Vec<u8>, ArchiveError>,
    ) -> Result<(Vec<u8>, Vec<StructuredWarning>), ArchiveError> {
        // A few foreign characters can otherwise pull entire OS font collections
        // into a small manuscript. Only explicitly chosen system families travel.
        let configured = project.referenced_font_families();
        let mut families = self.archive_font_families(project);
        let selected = self.select_export_fonts(&families, &configured, options);
        let failure = match pack(&selected.assets()) {
            Ok(bytes) => return Ok((bytes, selected.warnings)),
            Err(error @ ArchiveError::SizeLimitExceeded(_)) => error,
            Err(err) => return Err(err),
        };
        drop(selected);
        let before = families.len();
        self.required_archive_families(&configured, &mut families);
        if families.len() == before {
            return Err(failure);
        }
        let mut selected = self.select_export_fonts(&families, &configured, options);
        let bytes = pack(&selected.assets())?;
        selected.warnings.push(StructuredWarning::from(
            crate::diagnostics::WarningDetail::FallbackFontsNotEmbedded,
        ));
        Ok((bytes, selected.warnings))
    }

    /// Streaming counterpart of [`Self::export_project_archive_with_options`] that writes the
    /// `.quire` ZIP directly into `dest` (`BufWriter<File>`) without buffering the entire archive
    /// in RAM.
    pub fn export_project_archive_to_writer<W: Write + Seek>(
        &mut self,
        embed_system_fonts: bool,
        dest: &mut W,
    ) -> Result<(Vec<String>, Vec<StructuredWarning>), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            project
                .validate()
                .map_err(|e| SessionError::Archive(ArchiveError::InvalidProject(e)))?;
            let (filtered_custom_assets, asset_bytes) =
                archive_files(archive_artwork(project, &project.volumes), true);
            let manifest_reserve = match &project.source {
                ProjectSource::Literary(work) => {
                    ARCHIVE_MANIFEST_RESERVE_BYTES.max(work.total_words().saturating_mul(24))
                }
                ProjectSource::PreTypesetPdf(_) => ARCHIVE_MANIFEST_RESERVE_BYTES,
            };
            let mut initial_projected_bytes = manifest_reserve;
            if let Some(pdf_bytes) = project.source_pdf_bytes() {
                initial_projected_bytes = initial_projected_bytes.saturating_add(pdf_bytes.len());
            }
            if let ProjectSource::Literary(work) = &project.source {
                for asset in work.assets.items.values() {
                    initial_projected_bytes =
                        initial_projected_bytes.saturating_add(asset.bytes.len());
                }
            }
            initial_projected_bytes = initial_projected_bytes.saturating_add(asset_bytes);

            let max_total = self.archive_total_limit_bytes;
            let options =
                ExportFontOptions::archive(embed_system_fonts, initial_projected_bytes, max_total);
            let configured = project.referenced_font_families();
            let mut families = self.archive_font_families(project);
            let selected = self.select_export_fonts(&families, &configured, &options);
            let mut structured_warnings = selected.warnings.clone();
            let write_res = export_project_archive_to_writer_with_limit(
                project,
                &filtered_custom_assets,
                &selected.assets(),
                &self.exclusions,
                dest,
                max_total,
            );
            match write_res {
                Ok(()) => {}
                Err(failure @ ArchiveError::SizeLimitExceeded(_)) => {
                    let before = families.len();
                    self.required_archive_families(&configured, &mut families);
                    if families.len() == before {
                        return Err(SessionError::Archive(failure));
                    }
                    let retry_selected = self.select_export_fonts(&families, &configured, &options);
                    dest.seek(SeekFrom::Start(0))
                        .map_err(|e| SessionError::InvalidInput(format!("rewind archive: {e}")))?;
                    export_project_archive_to_writer_with_limit(
                        project,
                        &filtered_custom_assets,
                        &retry_selected.assets(),
                        &self.exclusions,
                        dest,
                        max_total,
                    )?;
                    structured_warnings = retry_selected.warnings;
                    structured_warnings.push(StructuredWarning::new(
                        WarningCode::General,
                        "Automatic fallback fonts were omitted to fit the archive size limit. Check font coverage on other devices.".into(),
                        Some(crate::diagnostics::WarningDetail::FallbackFontsNotEmbedded),
                    ));
                }
                Err(err) => return Err(SessionError::Archive(err)),
            }
            let warnings = structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();
            Ok((warnings, structured_warnings))
        })();
        self.record_result("export_project_archive", &sw, res, |(w, _)| {
            format!("streamed warnings={}", w.len())
        })
    }

    /// Exports a `.quire` archive with explicit control over whether referenced non-bundled OS
    /// system fonts are embedded (`true` for portable Save/Download, `false` for same-machine
    /// local drafts and checkpoints).
    pub fn export_project_archive_with_options(
        &mut self,
        embed_system_fonts: bool,
    ) -> Result<ArchiveExportResult, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            project
                .validate()
                .map_err(|e| SessionError::Archive(ArchiveError::InvalidProject(e)))?;
            let (filtered_custom_assets, asset_bytes) =
                archive_files(archive_artwork(project, &project.volumes), true);

            let manifest_reserve = match &project.source {
                ProjectSource::Literary(work) => {
                    ARCHIVE_MANIFEST_RESERVE_BYTES.max(work.total_words().saturating_mul(24))
                }
                ProjectSource::PreTypesetPdf(_) => ARCHIVE_MANIFEST_RESERVE_BYTES,
            };
            let mut initial_projected_bytes = manifest_reserve;
            if let Some(pdf_bytes) = project.source_pdf_bytes() {
                initial_projected_bytes = initial_projected_bytes.saturating_add(pdf_bytes.len());
            }
            if let ProjectSource::Literary(work) = &project.source {
                for asset in work.assets.items.values() {
                    initial_projected_bytes =
                        initial_projected_bytes.saturating_add(asset.bytes.len());
                }
            }
            initial_projected_bytes = initial_projected_bytes.saturating_add(asset_bytes);

            let max_total = self.archive_total_limit_bytes;
            let options =
                ExportFontOptions::archive(embed_system_fonts, initial_projected_bytes, max_total);
            let (bytes, structured_warnings) =
                self.pack_archive_fonts(project, &options, |fonts| {
                    export_project_archive_with_metadata_and_limit(
                        project,
                        &filtered_custom_assets,
                        fonts,
                        &self.exclusions,
                        max_total,
                    )
                })?;
            let warnings = structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();
            Ok(ArchiveExportResult {
                bytes,
                warnings,
                structured_warnings,
            })
        })();
        self.record_result("export_project_archive", &sw, res, |r| {
            format!(
                "exported {} bytes warnings={}",
                r.bytes.len(),
                r.warnings.len()
            )
        })
    }

    /// Exports the active literary manuscript as Clean EPUB 3.3, Styled `.docx`, Clean Markdown
    /// (`.md` or `.zip` with images), or a self-contained Typst source bundle `.zip`.
    /// Rejects pre-typeset PDF projects with [`SessionError::UnsupportedForPdf`].
    pub fn export_manuscript(
        &mut self,
        args: &ExportManuscriptArgs,
    ) -> Result<ManuscriptExportResult, SessionError> {
        let sw = Stopwatch::start();
        let fmt_tag = match args.format {
            ExportManuscriptFormat::Epub => "epub",
            ExportManuscriptFormat::Docx => "docx",
            ExportManuscriptFormat::Markdown => "markdown",
            ExportManuscriptFormat::TypstBundle => "typst_bundle",
        };
        let res = (|| {
            let project = self.project()?;
            if project.is_pdf() {
                return Err(SessionError::UnsupportedForPdf("export_manuscript"));
            }
            match args.format {
                ExportManuscriptFormat::Epub => export_epub(project, args),
                ExportManuscriptFormat::Docx => export_docx(project, args),
                ExportManuscriptFormat::Markdown => export_markdown(project, args),
                ExportManuscriptFormat::TypstBundle => {
                    let (work, book) = resolve_typst_volume(project, args)?;
                    let prepared = prepare_typst_volume(project, work, book, &self.fonts)?;
                    let mut selected = self.select_export_fonts(
                        &prepared.ref_families,
                        &prepared.ref_families,
                        &ExportFontOptions {
                            embed_system_fonts: args.include_system_fonts,
                            system_max_policy: Os2EmbedPolicy::Editable,
                            check_user_and_archive_policy: true,
                            include_bundled_fonts: true,
                            skip_bundled_default_in_system: false,
                            initial_projected_bytes: prepared.initial_bytes,
                            max_total_bytes: MAX_ARCHIVE_TOTAL_BYTES,
                            for_typst_bundle: true,
                        },
                    );
                    for family_display in &prepared.ref_families_display {
                        if !self.fonts.has_family(family_display)
                            && !selected
                                .skipped_families
                                .iter()
                                .any(|(f, _)| f.eq_ignore_ascii_case(family_display))
                        {
                            selected
                                .skipped_families
                                .push((family_display.clone(), "not loaded in session"));
                        }
                    }
                    pack_typst_bundle(
                        prepared,
                        TypstBundleFonts {
                            fonts: selected.assets(),
                            warnings: selected.warnings,
                            bundled_liberation_serif: selected.bundled_liberation_serif,
                            skipped_families: selected.skipped_families,
                        },
                    )
                }
            }
        })();
        self.record_result("export_manuscript", &sw, res, |r| {
            format!(
                "format={fmt_tag} ext={} bytes={} hidden_omitted={} warnings={}",
                r.filename_ext,
                r.bytes.len(),
                r.hidden_images_omitted,
                r.warnings.len()
            )
        })
    }

    /// Pair an explicit download with its ZIP entry in the same session read as `get_asset`.
    /// A custom asset may have bytes but never owns a book illustration's filename.
    pub fn book_asset_export_name(&self, id: &AssetId) -> Option<String> {
        let work = self.project.as_ref()?.work()?;
        work.assets.get(id)?;
        crate::images::compute_book_asset_export_names(work)
            .into_iter()
            .find_map(|(key, name)| (&key == id).then_some(name))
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
            return Err(SessionError::Rejected {
                reason: ErrorReason::NoIllustrations,
                message: "book contains no illustrations to export".into(),
            });
        }

        let export_entries = crate::images::compute_book_asset_export_names(work);
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (id, fname) in export_entries {
                let Some(asset) = work.assets.get(&id) else {
                    continue;
                };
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
            && let Some(pdf) = project.pdf_project()
        {
            project.volume(volume_id)?;
            return Some(self.repaired_pdf.as_deref().unwrap_or(&pdf.bytes));
        }
        self.compiled_cache
            .get(&volume_id)
            .map(|c| c.pdf_bytes.as_slice())
    }

    /// A manuscript proof may contain placeholders. Check the exact compiled volume before
    /// delivering a final file. Imported PDFs retain their original image streams.
    pub fn ensure_print_ready(&mut self, volume_id: u32) -> Result<(), SessionError> {
        self.check_print_target(volume_id, PrintTarget::Reading)
    }

    pub fn ensure_imposed_print_ready(
        &mut self,
        volume_id: u32,
        signature: Option<usize>,
    ) -> Result<(), SessionError> {
        self.check_print_target(volume_id, PrintTarget::Sheets(signature))
    }

    fn check_print_target(
        &mut self,
        volume_id: u32,
        target: PrintTarget,
    ) -> Result<(), SessionError> {
        if self.project()?.is_pdf() {
            return Ok(());
        }
        if !self.compiled_cache.contains_key(&volume_id) {
            self.compile_and_inspect(volume_id)?;
        }
        let diagnostics = self
            .compiled_diagnostics(volume_id)
            .ok_or_else(|| SessionError::InvalidInput("missing compiled book in cache".into()))?;
        for warning in &diagnostics.structured_warnings {
            if let Some(WarningDetail::TextOutsideTrim { signatures, .. }) = &warning.detail
                && target.includes_page(signatures)
            {
                return Err(SessionError::Rejected {
                    reason: ErrorReason::TextOutsideTrim,
                    message: warning.message.clone(),
                });
            }
        }
        for image in &diagnostics.image_warnings {
            if image.placement != ImagePlacement::Hidden
                && let Some(limit) = image.raster_overflow
            {
                return Err(SessionError::Rejected {
                    reason: ErrorReason::ImagePixelLimit,
                    message: format!(
                        "Replace or hide '{}' before printing volume {volume_id} ({limit})",
                        image.asset_id.0
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn compiled_diagnostics(&self, volume_id: u32) -> Option<&BookDiagnostics> {
        self.compiled_cache.get(&volume_id).map(|c| &c.diagnostics)
    }

    fn ensure_loaded_pdf(&mut self, volume_id: u32) -> Result<Arc<LoadedPdf>, SessionError> {
        let key = (volume_id, self.project()?.is_pdf());
        if self.memory_profile != crate::typeset::MemoryProfile::LowMemory
            && let Some((cached_key, cached)) = &self.loaded_pdf_cache
            && *cached_key == key
        {
            return Ok(Arc::clone(cached));
        }
        let loaded = self.load_book_pdf(volume_id)?;
        let loaded = Arc::new(loaded);
        if self.memory_profile != crate::typeset::MemoryProfile::LowMemory {
            self.loaded_pdf_cache = Some((key, Arc::clone(&loaded)));
        }
        Ok(loaded)
    }

    fn load_book_pdf(&self, volume_id: u32) -> Result<LoadedPdf, SessionError> {
        if let Some(pdf) = self.project()?.pdf_project() {
            let working = self
                .compiled_pdf(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let mut loaded = load_pdf_for_imposition(working)?;
            loaded.restore_damage(&pdf.import_warnings);
            return Ok(loaded);
        }
        let compiled = self
            .compiled_cache
            .get(&volume_id)
            .ok_or_else(|| SessionError::InvalidInput("missing compiled book in cache".into()))?;
        let layout = &self
            .project()?
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?
            .layout;
        let mut loaded = crate::pdf::prepare_pdf_for_imposition(&compiled.pdf_bytes)?;
        loaded.facing_margins_mm = Some((layout.margin_inner_mm, layout.margin_outer_mm));
        loaded.head_foot_clear_mm = Some(crate::typeset::markup::marginal_clearance_mm(layout));
        loaded
            .blank_pages
            .clone_from(&compiled.diagnostics.blank_verso_pages);
        loaded
            .edge_art_pages
            .clone_from(&compiled.diagnostics.edge_art_pages);
        Ok(loaded)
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
                return Err(SessionError::Rejected {
                    reason: ErrorReason::SignatureIndexMin,
                    message: "signature_index must be >= 1".into(),
                });
            }
            let is_pdf = self.project()?.is_pdf();
            if signature_index.is_some() {
                self.ensure_imposed_print_ready(volume_id, signature_index)?;
            } else if !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let imp_spec = engine_imposition(&vol.imposition, is_pdf);
            let caliper_mm = vol.paper_caliper_mm;
            imp_spec.validate().map_err(SessionError::from)?;
            if signature_index.is_some() {
                let total_pages = project
                    .pdf_source()
                    .map(|pdf| pdf.page_count)
                    .or_else(|| {
                        self.compiled_diagnostics(volume_id)
                            .map(|diag| diag.total_pages)
                    })
                    .ok_or_else(|| {
                        SessionError::InvalidInput("missing compiled book in cache".into())
                    })?;
                crate::impose::render::check_impose_signature_index(
                    total_pages,
                    &imp_spec,
                    signature_index,
                )?;
            }
            let mut imposed = if self.memory_profile == crate::typeset::MemoryProfile::LowMemory {
                crate::impose::render::impose_owned_pdf_with_options(
                    self.load_book_pdf(volume_id)?,
                    &imp_spec,
                    caliper_mm,
                    signature_index,
                )?
            } else {
                let loaded = self.ensure_loaded_pdf(volume_id)?;
                impose_loaded_pdf_with_options(&loaded, &imp_spec, caliper_mm, signature_index)?
            };
            if let Some(diag) = self.compiled_diagnostics(volume_id) {
                for warning in content_warnings(&diag.structured_warnings, signature_index) {
                    imposed.push_structured_warning(warning.clone());
                }
            }
            Ok(imposed)
        })();
        let res = res.and_then(|imposed| {
            if signature_index.is_some() {
                imposed.ensure_pages_visible()?;
            }
            Ok(imposed)
        });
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

    /// Streaming variant of [`Self::impose_volume_signature`] that writes the imposed PDF directly
    /// to `out` (such as a `BufWriter<File>` on native) without buffering the full PDF in RAM.
    pub fn impose_volume_signature_to_writer<W: Write>(
        &mut self,
        volume_id: u32,
        signature_index: Option<usize>,
        out: &mut W,
    ) -> Result<ImposedResult, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if signature_index == Some(0) {
                return Err(SessionError::Rejected {
                    reason: ErrorReason::SignatureIndexMin,
                    message: "signature_index must be >= 1".into(),
                });
            }
            let is_pdf = self.project()?.is_pdf();
            if signature_index.is_some() {
                self.ensure_imposed_print_ready(volume_id, signature_index)?;
            } else if !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let project = self.project()?;
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let imp_spec = engine_imposition(&vol.imposition, is_pdf);
            let caliper_mm = vol.paper_caliper_mm;
            imp_spec.validate().map_err(SessionError::from)?;
            if signature_index.is_some() {
                let total_pages = project
                    .pdf_source()
                    .map(|pdf| pdf.page_count)
                    .or_else(|| {
                        self.compiled_diagnostics(volume_id)
                            .map(|diag| diag.total_pages)
                    })
                    .ok_or_else(|| {
                        SessionError::InvalidInput("missing compiled book in cache".into())
                    })?;
                crate::impose::render::check_impose_signature_index(
                    total_pages,
                    &imp_spec,
                    signature_index,
                )?;
            }
            let mut imposed = if self.memory_profile == crate::typeset::MemoryProfile::LowMemory {
                let loaded = self.load_book_pdf(volume_id)?;
                crate::impose::render::impose_loaded_pdf_to_writer(
                    &loaded,
                    &imp_spec,
                    caliper_mm,
                    signature_index,
                    out,
                )?
            } else {
                let loaded = self.ensure_loaded_pdf(volume_id)?;
                crate::impose::render::impose_loaded_pdf_to_writer(
                    &loaded,
                    &imp_spec,
                    caliper_mm,
                    signature_index,
                    out,
                )?
            };
            if let Some(diag) = self.compiled_diagnostics(volume_id) {
                for warning in content_warnings(&diag.structured_warnings, signature_index) {
                    imposed.push_structured_warning(warning.clone());
                }
            }
            Ok(imposed)
        })();
        let res = res.and_then(|imposed| {
            if signature_index.is_some() {
                imposed.ensure_pages_visible()?;
            }
            Ok(imposed)
        });
        self.record_result("impose_pdf", &sw, res, |r| {
            format!(
                "vol={volume_id} sig={:?} sides={} sheets={} streamed=true",
                signature_index, r.output_pdf_pages, r.plan.total_sheets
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
            spec.validate().map_err(SessionError::from)?;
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
        self.export_signatures_with_warnings(volume_id)
            .map(|(file, count)| (file.bytes, count))
    }

    pub(crate) fn export_signatures_with_warnings(
        &mut self,
        volume_id: u32,
    ) -> Result<(PrintExport, usize), SessionError> {
        let cap_hint = self
            .project()
            .ok()
            .and_then(|p| p.source_pdf_bytes())
            .map_or(65_536, |b| b.len().saturating_add(65_536));
        let mut cursor = Cursor::new(Vec::with_capacity(cap_hint));
        let (structured_warnings, num_sigs) =
            self.export_signatures_to_writer(volume_id, &mut cursor)?;
        Ok((
            PrintExport {
                bytes: cursor.into_inner(),
                structured_warnings,
            },
            num_sigs,
        ))
    }

    /// Streams every individual signature PDF directly into a Stored ZIP written to `dest`
    /// (such as a `BufWriter<File>` on native) with zero intermediate full-book or per-signature
    /// RAM buffers and automatic ZIP64 support past 2 GiB.
    pub fn export_signatures_to_writer<W: Write + Seek>(
        &mut self,
        volume_id: u32,
        dest: &mut W,
    ) -> Result<(Vec<StructuredWarning>, usize), SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.ensure_imposed_print_ready(volume_id, None)?;
            let project = self.project()?;
            let is_pdf = project.is_pdf();
            let vol = project
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?;
            let title_slug = ascii_slug(&vol.title);
            let imp_spec = engine_imposition(&vol.imposition, is_pdf);
            let caliper_mm = vol.paper_caliper_mm;
            imp_spec.validate().map_err(SessionError::from)?;
            let loaded = self.ensure_loaded_pdf(volume_id)?;
            let job = crate::impose::render::ImpositionJob::new(&loaded, &imp_spec, caliper_mm)?;
            let num_sigs = job.signature_count();
            let pad_w = num_sigs.to_string().len().max(2);
            let pass = imp_spec.duplex_mode.filename_suffix();
            let sheet_tag = sheet_size_slug(&imp_spec);

            let mut warnings = ImportWarningLog::new();
            let job_warnings = {
                let mut writer = ZipWriter::new(dest);
                let opts = SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .large_file(loaded.raw_len > 2 * 1024 * 1024 * 1024);
                let mut first_signature = BTreeMap::new();
                let job_warnings =
                    job.render_signatures_streaming(|sig, page_warnings, write_pdf| {
                        for warning in page_warnings {
                            if let Some(page) = warning.page {
                                if *first_signature.entry(page).or_insert(sig) == sig {
                                    warnings.push_structured_with(|| warning);
                                }
                            } else {
                                warnings.push_structured_summary(warning);
                            }
                        }
                        let fname = format!(
                            "{title_slug}-vol{volume_id}-sig-{sig:0pad_w$}-of-{num_sigs:0pad_w$}{pass}-{sheet_tag}.pdf"
                        );
                        writer.start_file(fname, opts).map_err(|e| {
                            SessionError::InvalidInput(format!("zip write error: {e}"))
                        })?;
                        write_pdf(&mut writer).map_err(SessionError::Impose)?;
                        Ok(())
                    })?;
                writer
                    .finish()
                    .map_err(|e| SessionError::InvalidInput(format!("zip finalize error: {e}")))?;
                job_warnings
            };
            for warning in job_warnings {
                warnings.push_structured_summary(warning);
            }
            if let Some(diag) = self.compiled_diagnostics(volume_id) {
                for warning in content_warnings(&diag.structured_warnings, None) {
                    if warning.page.is_none() {
                        warnings.push_structured_summary(warning.clone());
                    } else {
                        warnings.push_structured_with(|| warning.clone());
                    }
                }
            }
            Ok((warnings.into_structured_vec(), num_sigs))
        })();
        self.record_result("export_all_signatures_zip", &sw, res, |(_, n)| {
            format!("vol={volume_id} sigs={n}")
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
    /// - An imposed test includes both faces, even when the book exports in separate passes.
    ///   Pages are aligned to the sheet boundary
    ///   `((page - 1) / pages_per_sheet) * pages_per_sheet + 1` so recto/verso margin parity is
    ///   preserved across Folio (4 pp), Quarto (8 pp), Octavo (16 pp), and Sextodecimo (32 pp).
    pub fn export_test_print_pdf(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<Vec<u8>, SessionError> {
        self.export_test_print_with_warnings(volume_id, node_id, page_1based, imposed_sheet)
            .map(|file| file.bytes)
    }

    pub(crate) fn export_test_print_with_warnings(
        &mut self,
        volume_id: u32,
        node_id: Option<NodeId>,
        page_1based: usize,
        imposed_sheet: bool,
    ) -> Result<PrintExport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            if page_1based == 0 {
                return Err(SessionError::InvalidInput(
                    "test print page number must be >= 1".into(),
                ));
            }
            let is_pdf = self.project()?.is_pdf();
            if is_pdf && node_id.is_some() {
                return Err(SessionError::UnsupportedForPdf(
                    "export_test_print with node_id",
                ));
            }
            // Without `node_id` the page number always counts from volume page 1, so an
            // uncompiled volume is compiled first instead of falling back to Chapter 1.
            if node_id.is_none() && !is_pdf && !self.compiled_cache.contains_key(&volume_id) {
                self.compile_and_inspect(volume_id)?;
            }
            let (imp_spec, caliper_mm, real_max_sheets, margins, head_foot) = {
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
                            estimate_volume_pagination_with_images(
                                work,
                                vol,
                                1.0,
                                &project.containers_continued_in(volume_id),
                                &project.chapter_numbers(),
                                &project.image_overrides,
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
                let margins = (vol.layout.margin_inner_mm, vol.layout.margin_outer_mm);
                let head_foot = crate::typeset::markup::marginal_clearance_mm(&vol.layout);
                (imp, vol.paper_caliper_mm, real_max, margins, head_foot)
            };
            imp_spec.validate().map_err(SessionError::from)?;

            // Scale creep for the single-sheet test print so its nested bifolia match the
            // outer sheet of the real signature instead of absorbing the full book's creep.
            let layers = imp_spec.format.spine_fold_layers();
            let real_bifolia = real_max_sheets * layers;
            let mut test_imp = imp_spec.clone();
            test_imp.sheets_per_signature = 1;
            // A fronts-only or backs-only export pass can omit the requested page.
            test_imp.duplex_mode = DuplexMode::Duplex;
            test_imp.creep_mode = CreepMode::Manual;
            test_imp.creep_mm = if layers > 1 && real_bifolia > 1 {
                effective_creep_mm(&imp_spec, caliper_mm, real_max_sheets) * (layers - 1) as f64
                    / (real_bifolia - 1) as f64
            } else {
                0.0
            };
            test_imp.balance_signatures = false;
            test_imp.uniform_signatures = false;
            test_imp.clear_book_selection();
            test_imp.front_flyleaves = 0;
            test_imp.back_flyleaves = 0;
            // A test print is a sample, not the book: it never asks for a printer check.
            test_imp.printer_checked = true;

            let pps = test_imp.format.pages_per_sheet();

            let check_page = |total: usize| {
                if page_1based > total {
                    return Err(SessionError::InvalidInput(format!(
                        "page {page_1based} is out of bounds for volume {volume_id} ({total} page(s))"
                    )));
                }
                Ok(())
            };
            // An imposed sample starts on a recto. An explicit chapter bypasses
            // the compiled volume because the chapter may be excluded from it.
            let (start_page, sample_count) = if imposed_sheet {
                (((page_1based - 1) / pps) * pps + 1, pps)
            } else {
                (page_1based, 1)
            };
            let mut warnings = Vec::new();
            if node_id.is_none()
                && let Some(diag) = self.compiled_diagnostics(volume_id)
            {
                let end = start_page.saturating_add(sample_count - 1);
                warnings.extend(
                    page_content_warnings(&diag.structured_warnings)
                        .filter(|w| w.page.is_none_or(|p| (start_page..=end).contains(&p)))
                        .cloned(),
                );
            }
            let imposed = if node_id.is_some() {
                let requested_offset = start_page.saturating_sub(1);
                let target_offset = page_1based.saturating_sub(1);
                let preview = self.preview_chapter_window_capped(
                    volume_id,
                    node_id,
                    sample_count,
                    requested_offset,
                    true,
                    PreviewFormat::Pdf,
                    32,
                    crate::typeset::PreviewSliceMode::ExactProof,
                )?;
                if page_1based > preview.total_chapter_pages {
                    return Err(SessionError::InvalidInput(format!(
                        "page {page_1based} is out of bounds for chapter {} ({} page(s))",
                        preview.node_id.0, preview.total_chapter_pages
                    )));
                }
                let covered_end = preview.page_offset.saturating_add(preview.rendered_pages);
                let covers_target = preview.page_offset == requested_offset
                    && target_offset >= preview.page_offset
                    && target_offset < covered_end;
                let covers_sheet = !imposed_sheet
                    || !preview.slice_clipped_tail
                    || preview.rendered_pages >= sample_count;
                if preview.has_lossy_clip
                    || preview.tail_clipped_in_window
                    || !covers_target
                    || !covers_sheet
                {
                    return Err(SessionError::InvalidInput(format!(
                        "page {page_1based} of chapter {} could not be rendered within the bounded chapter preview window; compile the full book to export a test print of this page",
                        preview.node_id.0
                    )));
                }
                let sample = preview.pdf_bytes.ok_or_else(|| {
                    SessionError::InvalidInput("preview did not produce PDF bytes".into())
                })?;
                warnings.extend(page_content_warnings(&preview.structured_warnings).cloned());
                if !imposed_sheet {
                    // This one-page window begins at the requested chapter page.
                    // Use the same actual-size settings as a compiled trim proof.
                    return Ok(PrintExport {
                        bytes: crate::pdf::extract_pdf_pages_with_warnings(
                            crate::pdf::prepare_pdf_for_imposition(&sample)?,
                            &[1],
                            &mut warnings,
                        )?,
                        structured_warnings: warnings,
                    });
                }
                let mut loaded = crate::pdf::prepare_pdf_for_imposition(&sample)?;
                // The edge check reads the sample's ink as a compile's: the
                // running-head and folio lines, and the pages with edge art.
                loaded.facing_margins_mm = Some(margins);
                loaded.head_foot_clear_mm = Some(head_foot);
                loaded.edge_art_pages = preview.edge_art_pages;
                let mut imposed =
                    crate::impose::render::impose_test_print(&loaded, &test_imp, caliper_mm)?;
                // The extracted chapter window restarts at 1. Link warnings
                // to the chapter pages the user requested.
                for warning in &mut imposed.structured_warnings {
                    if let Some(page) = &mut warning.page {
                        *page += start_page - 1;
                    }
                    if let Some(WarningDetail::PrintedGutterNarrow {
                        signature_margins, ..
                    }) = &mut warning.detail
                    {
                        for margin in signature_margins {
                            margin.page += start_page - 1;
                        }
                    }
                }
                imposed
            } else if imposed_sheet {
                // Use the job's modal page size for trim and sewing marks even when
                // the sample includes an odd-sized cover.
                let loaded = self.ensure_loaded_pdf(volume_id)?;
                let total = loaded.page_count();
                check_page(total)?;
                let end = start_page.saturating_add(sample_count - 1).min(total);
                test_imp.page_range = Some(format!("{start_page}-{end}"));
                crate::impose::render::impose_test_print(&loaded, &test_imp, caliper_mm)?
            } else {
                let loaded = self.ensure_loaded_pdf(volume_id)?;
                check_page(loaded.page_count())?;
                return Ok(PrintExport {
                    bytes: crate::pdf::extract_pdf_pages_from_loaded(
                        &loaded,
                        &[page_1based],
                        &mut warnings,
                    )?,
                    structured_warnings: warnings,
                });
            };
            // Test Print generates its own range, independent of the book's selection.
            warnings.extend(
                imposed
                    .structured_warnings
                    .into_iter()
                    .filter(|w| w.code != WarningCode::PageRangeApplied),
            );
            Ok(PrintExport {
                bytes: imposed.pdf_bytes,
                structured_warnings: warnings,
            })
        })();
        self.record_result("export_test_print_pdf", &sw, res, |b| {
            format!(
                "vol={volume_id} node={node_id:?} page={page_1based} imposed_sheet={imposed_sheet} bytes={}",
                b.bytes.len()
            )
        })
    }

    /// Exports a portable `.quire-preset.json` craft recipe from the selected volume (works on
    /// both literary and pre-typeset PDF projects; scrubs book-specific fields and excludes
    /// direction unless `args.include_direction` is `true`).
    pub fn export_preset(
        &mut self,
        args: &ExportPresetArgs,
    ) -> Result<PresetExported, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let project = self.project()?;
            build_craft_preset(project, args)
        })();
        self.record_result("export_preset", &sw, res, |r| {
            format!("bytes={} warnings={}", r.bytes, r.warnings.len())
        })
    }

    /// Validates and applies a portable `.quire-preset.json` onto one or all physical volumes in
    /// one undoable step. On pre-typeset PDF projects, updates imposition and paper caliper only.
    pub fn apply_preset(&mut self, args: &ApplyPresetArgs) -> Result<PresetApplied, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let prepared = {
                let project = self.project()?;
                let fonts = &self.fonts;
                prepare_preset_application(project, args, |fam| fonts.has_family(fam))?
            };
            let warnings: Vec<String> = prepared
                .structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect();

            // A preset equal to the current settings changes nothing, so it must keep the undo
            // and redo stacks and the state version, like every other settings tool.
            if prepared.volumes_updated.is_empty() {
                return Ok(PresetApplied {
                    preset_name: prepared.preset_name,
                    volumes_updated: Vec::new(),
                    kept: prepared.kept,
                    direction_applied: prepared.direction_applied,
                    pdf_imposition_only: prepared.pdf_imposition_only,
                    state_version: self.state_version,
                    warnings,
                    structured_warnings: prepared.structured_warnings,
                });
            }

            let capacity = self.books_edit_capacity(&prepared.next_volumes, &self.exclusions)?;
            let image_overrides_snap = self.project()?.image_overrides.clone();
            let old_volumes = {
                let project = self.project_mut()?;
                let prev = std::mem::replace(&mut project.volumes, prepared.next_volumes);
                if let Err(err) = project.validate() {
                    project.volumes = prev;
                    return Err(err.into());
                }
                prev
            };

            let snap = super::ProjectSnapshot {
                action: "apply_preset".into(),
                scope: super::HistoryScope::default(),
                tree: super::TreeSnapshot::Unchanged,
                volumes: old_volumes,
                image_overrides: image_overrides_snap,
                work_meta: None,
                asset_delta: super::AssetDeltaSnapshot::default(),
                replaced_asset_ids_delta: Vec::new(),
                accepted_words: None,
            };
            self.invalidate_compiled_all();
            let _ = self.push_snapshot(snap);
            self.edit_capacity = capacity.into();

            Ok(PresetApplied {
                preset_name: prepared.preset_name,
                volumes_updated: prepared.volumes_updated,
                kept: prepared.kept,
                direction_applied: prepared.direction_applied,
                pdf_imposition_only: prepared.pdf_imposition_only,
                state_version: self.state_version,
                warnings,
                structured_warnings: prepared.structured_warnings,
            })
        })();
        self.record_result("apply_preset", &sw, res, |r| {
            format!(
                "vols={} pdf_only={} warnings={}",
                r.volumes_updated.len(),
                r.pdf_imposition_only,
                r.warnings.len()
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_changes_track_exactly_the_files_selected_for_the_shelf() {
        use crate::archive::import_project_archive;
        use crate::importer::MarkdownImporter;
        use crate::typeset::font_bytes_digest;

        fn check(session: &mut QuireSession) -> Vec<(String, String)> {
            let encoded = session.export_project_archive().unwrap();
            let project = import_project_archive(&encoded).unwrap();
            let stored: Vec<_> = project
                .custom_fonts
                .items
                .into_iter()
                .map(|(id, entry)| (id.0, font_bytes_digest(&entry.bytes)))
                .collect();
            assert_eq!(session.archive_font_key(), stored);
            stored
        }

        let read = |face: &str| {
            std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../web/public/fonts/LiberationSerif-{face}.ttf")),
            )
            .unwrap()
        };
        let mut source = QuireSession::new();
        assert!(source.archive_font_key().is_empty());
        source
            .import_source(&MarkdownImporter, b"# Chapter\n\nA sentence.")
            .unwrap();
        let regular = read("Regular");
        assert!(source.add_user_font_bytes("proof.ttf", regular.clone()) > 0);
        let initial = check(&mut source);
        assert_eq!(initial.len(), 1);
        let archive = source.export_project_archive().unwrap();
        let mut reopened = QuireSession::new();
        reopened.load_project_archive(&archive).unwrap();
        for mut session in [source, reopened] {
            assert_eq!(check(&mut session), initial);
            assert!(session.add_user_font_bytes("proof.ttf", regular.clone()) > 0);
            assert_eq!(check(&mut session), initial);
            for face in ["Bold", "Italic", "BoldItalic"] {
                assert!(session.add_user_font_bytes("proof.ttf", read(face)) > 0);
                assert_ne!(check(&mut session), initial);
            }
        }
    }

    #[test]
    fn an_archive_at_capacity_can_omit_only_automatic_library_fonts() {
        use crate::diagnostics::WarningDetail;
        use crate::importer::MarkdownImporter;

        let font = crate::session::edit_capacity::alternate_font_bytes();
        let mut session = QuireSession::new();
        session.add_user_font_bytes("Extra.ttf", font);
        session
            .import_source(&MarkdownImporter, b"# Chapter\n\nOnly one face is loaded.")
            .unwrap();
        let mut project = session.project().unwrap().clone();
        let options =
            ExportFontOptions::archive(true, 0, crate::policy::runtime_max_archive_total_bytes());
        for limit in [MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES] {
            let pack = |fonts: &AssetStore| {
                if fonts.is_empty() {
                    Ok(Vec::new())
                } else {
                    Err(ArchiveError::SizeLimitExceeded(limit))
                }
            };
            let (_, warnings) = session
                .pack_archive_fonts(&project, &options, pack)
                .unwrap();
            assert!(matches!(
                warnings[0].detail,
                Some(WarningDetail::FallbackFontsNotEmbedded)
            ));
            // If the manuscript or artwork alone exceeds the limit, retrying cannot hide it.
            assert!(matches!(
                session.pack_archive_fonts(&project, &options, |_| Err(ArchiveError::SizeLimitExceeded(limit))),
                Err(ArchiveError::SizeLimitExceeded(bytes)) if bytes == limit
            ));
            let prior = std::mem::replace(
                &mut project.volumes[0].layout.font_family,
                session.font_families()[0].clone(),
            );
            assert!(matches!(
                session.pack_archive_fonts(&project, &options, pack),
                Err(ArchiveError::SizeLimitExceeded(bytes)) if bytes == limit
            ));
            project.volumes[0].layout.font_family = prior;
        }
    }

    #[test]
    fn supplemental_rank_and_unique_name_preserve_ordering() {
        assert_eq!(supplemental_font_rank("Font.ttf"), 0);
        assert_eq!(supplemental_font_rank("~sys~-A.ttf"), 0);
        assert_eq!(supplemental_font_rank("~sys0-A.ttf"), 0);
        assert_eq!(supplemental_font_rank("~sys1-A.ttf"), 0);
        assert_eq!(supplemental_font_rank("~sys-A.ttf"), 1);
        assert_eq!(supplemental_font_rank("~sys2-A.ttf"), 2);
        assert_eq!(supplemental_font_rank("~sys12-A.ttf"), 12);

        // Escaping `~sys*` for rank 0 preserves global UTF-8 lexicographic order across every
        // neighbor (`v.ttf` < `~sys-A.ttf` < `~sys-B.ttf` < `~sys.A.ttf` < `~sys2-A.ttf` <
        // `~sys~-A.ttf` < `Ärger.ttf`).
        let ordered = [
            "v.ttf",
            "~sys-A.ttf",
            "~sys-B.ttf",
            "~sys.A.ttf",
            "~sys2-A.ttf",
            "~sys~-A.ttf",
            "Ärger.ttf",
        ];
        let escaped: Vec<String> = ordered
            .iter()
            .map(|n| escape_rank_zero_font_name(n))
            .collect();
        for (raw, esc) in ordered.iter().zip(&escaped) {
            assert_eq!(
                supplemental_font_rank(esc),
                0,
                "escaped {raw:?} -> {esc:?} must be rank 0"
            );
        }
        for pair in escaped.windows(2) {
            assert!(
                pair[0] < pair[1],
                "escape_rank_zero_font_name broke ordering: {:?} >= {:?}",
                pair[0],
                pair[1]
            );
        }

        // Prefix stripping keeps repeated demotions non-stacking.
        assert_eq!(with_supplemental_rank("Zarch.ttc", 1), "~sys-Zarch.ttc");
        assert_eq!(
            with_supplemental_rank("~sys-Zarch.ttc", 2),
            "~sys2-Zarch.ttc"
        );
        assert_eq!(
            with_supplemental_rank("~sys2-Zarch.ttc", 3),
            "~sys3-Zarch.ttc"
        );

        // Collision suffix `_2` (`0x5F`) always sorts after `.` (`0x2E`) so earlier fonts keep
        // priority in `BTreeMap` order for both rank-0 and ranked supplemental names.
        let mut store = AssetStore::default();
        for base in ["Font.ttf", "~sys-X.ttc", "~sys2-X.ttc"] {
            let first = unique_archive_font_name(base, &store.items);
            assert_eq!(first, base);
            store.insert(first.clone(), "font/ttf", vec![1]);
            let second = unique_archive_font_name(base, &store.items);
            assert!(
                first < second,
                "collision rename must sort after original: {first:?} vs {second:?}"
            );
            assert_eq!(
                supplemental_font_rank(&first),
                supplemental_font_rank(&second),
                "collision rename must preserve supplemental rank"
            );
        }
    }

    #[test]
    fn structure_asset_bytes_excludes_shadowed_supplemental_and_archive_fonts() {
        use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

        let regular = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
        )
        .expect("bundled LiberationSerif-Regular.ttf");

        let make_project = || {
            let work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Hello.".into())])],
                    children: Vec::new(),
                }],
                ..Default::default()
            };
            let mut proj = Project::from_work(work);
            proj.volumes[0].layout.font_family = "Liberation Serif".into();
            proj
        };

        // 1. Archive with a rank-0 font AND a shadowed supplemental (~sys-) duplicate of the same
        //    variant must report only the single surviving face's byte length.
        let mut embedded = AssetStore::default();
        embedded.insert("primary.ttf", "font/ttf", regular.clone());
        let mut padded_shadowed = regular.clone();
        padded_shadowed.extend_from_slice(&[0u8; 4096]);
        embedded.insert("~sys-shadowed.ttf", "font/ttf", padded_shadowed.clone());
        let mut s = QuireSession::new();
        s.replace_project(make_project(), embedded);
        let report_supp = s.inspect_structure(0, 40).unwrap();
        assert_eq!(
            report_supp.asset_bytes,
            regular.len(),
            "shadowed supplemental font must not inflate StructureReport.asset_bytes"
        );

        // 2. When a local library font shadows an embedded archive font of a different size,
        //    StructureReport.asset_bytes must report only the winning library font bytes.
        let mut only_archive = AssetStore::default();
        only_archive.insert("embedded.ttf", "font/ttf", padded_shadowed);
        let mut s2 = QuireSession::new();
        s2.replace_project(make_project(), only_archive);
        assert!(s2.add_user_font_bytes("library.ttf", regular.clone()) > 0);
        let report_lib = s2.inspect_structure(0, 40).unwrap();
        assert_eq!(
            report_lib.asset_bytes,
            regular.len(),
            "shadowed embedded archive font must not be added alongside the shadowing library font"
        );
    }

    #[test]
    fn candidate_admission_enforces_active_library_fonts_and_ignores_previous_book_archive_fonts() {
        use crate::archive::{EditCapacity, export_project_archive_with_metadata_and_limit};
        use crate::importer::MarkdownImporter;
        use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

        let regular = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
        )
        .expect("bundled LiberationSerif-Regular.ttf");

        let make_project = |title: &str, family: &str, asset_len: usize| {
            let mut work = Work {
                metadata: crate::model::WorkMetadata {
                    title: title.into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Hello.".into())])],
                    children: Vec::new(),
                }],
                ..Default::default()
            };
            if asset_len > 0 {
                work.assets
                    .insert("plate.png", "image/png", vec![0u8; asset_len]);
            }
            let mut proj = Project::from_work(work);
            proj.volumes[0].layout.font_family = family.into();
            proj
        };

        // 1. Near-limit `.quire` archive opened while `self.user_fonts` holds a matching library
        //    font that would make export exceed `archive_total_limit_bytes` must be rejected
        //    before replacing the active session project.
        let near_proj = make_project("Near Limit", "Liberation Serif", 1024 * 1024);
        let exclusions = ChapterExclusions::default();
        let (cap_without_font, _) = EditCapacity::project_with_work_bytes_and_limit(
            &near_proj,
            &near_proj.volumes,
            &AssetStore::default(),
            &AssetStore::default(),
            &exclusions,
            0,
            None,
            MAX_ARCHIVE_TOTAL_BYTES,
        );
        let used_without_font =
            (MAX_ARCHIVE_TOTAL_BYTES as i64 - cap_without_font.archive_left) as usize;
        // Set limit so the archive itself fits cleanly (100 B slack), but adding `regular`
        // (~380 KiB) from `self.user_fonts` exceeds the limit.
        let tight_limit = used_without_font + 100;
        let archive_bytes = export_project_archive_with_metadata_and_limit(
            &near_proj,
            &AssetStore::default(),
            &AssetStore::default(),
            &exclusions,
            tight_limit,
        )
        .expect("archive without library font fits tight_limit");

        let mut s = QuireSession::new().with_archive_total_limit(tight_limit);
        s.add_user_font_bytes("lib-regular.ttf", regular.clone());
        let err = s.load_project_archive(&archive_bytes).expect_err(
            "archive pushed over limit by active library font must be rejected on open",
        );
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
        assert!(
            s.project().is_err(),
            "failed load must not install unsavable project"
        );

        // 2. Switching from Book A (holding an embedded archive font) to a new Markdown Book B
        //    with tight headroom must NOT charge Book A's outgoing embedded font against Book B.
        let mut book_a_fonts = AssetStore::default();
        book_a_fonts.insert("embedded.ttf", "font/ttf", regular.clone());
        let book_a = make_project("Book A", "Liberation Serif", 0);
        let mut s_switch = QuireSession::new().with_archive_total_limit(64 * 1024);
        s_switch.replace_project(book_a, book_a_fonts);
        // `regular.len()` is ~380 KiB >> 64 KiB limit, so charging Book A's embedded font would
        // reject the tiny Markdown import. Because switching drops Book A's embedded fonts, the
        // import and export must both succeed.
        s_switch
            .import_source(&MarkdownImporter, b"# Book B\n\nTiny prose.")
            .expect(
                "switching away from a book with embedded fonts must not charge old archive_fonts",
            );
        s_switch
            .export_project_archive()
            .expect("newly imported Book B must export cleanly");
    }
}
