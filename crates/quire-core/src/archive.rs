use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek, Write};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::diagnostics::{StructuredWarning, WarningCode};
use crate::error::{ErrorReason, SpecError};
use crate::images::sanitize_mime_type;
use crate::model::{
    AssetId, AssetStore, ChapterExclusions, ImageSpec, MAX_SOURCE_PDF_BYTES, NodeId, PdfProject,
    PdfSourceInfo, PhysicalBook, Project, ProjectSource, QUIRE_VERSION, SourceKind, Work,
    WorkMetadata, is_future_archive_version,
};
use crate::typeset::{validate_font_container_bytes, validate_font_for_typst};

pub use crate::policy::{MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES};

/// Dedicated byte limit for `source.pdf` inside a PDF `.quire` archive (128 MiB, matching upload cap).
pub const MAX_ARCHIVE_SOURCE_PDF_BYTES: usize = MAX_SOURCE_PDF_BYTES;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ArchiveError {
    #[error("zip archive error")]
    Zip(#[from] zip::result::ZipError),
    #[error("i/o error while accessing archive")]
    Io(#[from] std::io::Error),
    #[error("project manifest serialization error")]
    Json(#[from] serde_json::Error),
    /// The manifest did not parse and declares a version this release cannot read.
    #[error(
        "project archive version '{found}' is newer than this Quire release ({supported}) can read"
    )]
    UnsupportedFutureVersion {
        found: String,
        supported: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("missing project.json in archive")]
    MissingManifest,
    #[error("missing asset entry in archive")]
    MissingAsset,
    #[error("missing source.pdf in PDF project archive")]
    MissingSourcePdf,
    #[error("PDF project archive is missing pdf_source metadata")]
    MissingPdfMetadata,
    #[error("unsafe or disallowed archive entry path '{0}'")]
    InvalidEntryPath(String),
    #[error("archive exceeds decompressed size limit ({0} bytes)")]
    SizeLimitExceeded(usize),
    #[error("invalid project data: {0}")]
    InvalidProject(#[from] SpecError),
    #[error("could not read embedded PDF")]
    InvalidPdf(#[source] crate::pdf::ImposeError),
    #[error("invalid embedded font '{0}': {1}")]
    InvalidFont(String, String),
}

impl ArchiveError {
    pub const fn reason(&self) -> Option<ErrorReason> {
        Some(match self {
            Self::Zip(_) => ErrorReason::CorruptZip,
            Self::Json(_) => ErrorReason::BadManifest,
            Self::UnsupportedFutureVersion { .. } => ErrorReason::UnsupportedVersion,
            Self::MissingManifest => ErrorReason::MissingManifest,
            Self::MissingAsset | Self::MissingSourcePdf | Self::MissingPdfMetadata => {
                ErrorReason::MissingAsset
            }
            Self::InvalidEntryPath(_) => ErrorReason::UnsafePath,
            Self::SizeLimitExceeded(_) => ErrorReason::ArchiveSizeLimit,
            Self::InvalidProject(err) => err.reason(),
            Self::InvalidPdf(err) => return err.reason(),
            Self::Io(_) | Self::InvalidFont(..) => return None,
        })
    }
}

fn is_epub_source(kind: &SourceKind) -> bool {
    *kind == SourceKind::Epub
}

/// Wire manifest stored as `project.json` inside `.quire` archives.
/// Keeps 100% backward compatibility with archives written by earlier Quire releases.
#[derive(Serialize)]
struct ExportManifest<'a> {
    version: &'a str,
    #[serde(skip_serializing_if = "is_epub_source")]
    source_kind: SourceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf_source: Option<&'a PdfSourceInfo>,
    work: &'a Work,
    volumes: &'a [PhysicalBook],
    custom_assets: &'a AssetStore,
    #[serde(skip_serializing_if = "AssetStore::is_empty")]
    custom_fonts: &'a AssetStore,
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    excluded_node_ids: &'a BTreeSet<NodeId>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    excluded_chapter_anchors: &'a BTreeMap<NodeId, NodeId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    accepted_words: &'a BTreeSet<String>,
}

/// Count with the same serializer as export. A single writer type keeps the
/// manifest serializer shared on WASM, without buffering a second project.json.
fn write_json(writer: &mut dyn Write, value: &(impl Serialize + ?Sized)) -> serde_json::Result<()> {
    serde_json::to_writer(writer, value)
}

pub(crate) fn json_bytes(value: &(impl Serialize + ?Sized)) -> i64 {
    struct Counter(i64);

    impl Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len() as i64;
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut counter = Counter(0);
    write_json(&mut counter, value).expect("archive fields serialize into an infallible counter");
    counter.0
}

fn empty_work_json_bytes() -> i64 {
    static EMPTY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *EMPTY.get_or_init(|| json_bytes(&Work::default()))
}

fn archive_work(project: &Project) -> std::borrow::Cow<'_, Work> {
    // For PDF projects, materialize the lightweight compatibility Work shell only for project.json.

    match &project.source {
        ProjectSource::Literary(work) => std::borrow::Cow::Borrowed(work),
        ProjectSource::PreTypesetPdf(pdf) => std::borrow::Cow::Owned(Work {
            metadata: WorkMetadata {
                title: pdf.title.clone(),
                authors: pdf.authors.clone(),
                language: None,
                identifier: None,
            },
            tree: Vec::new(),
            assets: AssetStore::default(),
            source_format: None,
            source_page_direction: pdf.source_page_direction,
            source_writing_mode: None,
            detected_language: None,
            import_warnings: pdf
                .import_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect(),
            structured_import_warnings: pdf.import_warnings.clone(),
            next_node_id: None,
            replaced_asset_ids: std::collections::BTreeSet::new(),
            replaced_asset_source_hashes: std::collections::BTreeMap::new(),
            structure_decision: None,
        }),
    }
}

impl<'a> ExportManifest<'a> {
    fn new(
        project: &'a Project,
        work: &'a Work,
        custom_assets: &'a AssetStore,
        custom_fonts: &'a AssetStore,
        exclusions: &'a ChapterExclusions,
    ) -> Self {
        Self {
            // A save writes this release's format, whatever release the book was read from.
            version: QUIRE_VERSION,
            source_kind: project.source_kind(),
            pdf_source: match &project.source {
                ProjectSource::Literary(_) => None,
                ProjectSource::PreTypesetPdf(pdf) => Some(&pdf.info),
            },
            work,
            volumes: &project.volumes,
            custom_assets,
            custom_fonts,
            image_overrides: &project.image_overrides,
            excluded_node_ids: &exclusions.ids,
            excluded_chapter_anchors: &exclusions.anchors,
            accepted_words: &project.accepted_words,
        }
    }
}

/// Remaining space for edits, limited by both the individual manifest
/// and the whole uncompressed archive. Signed so a shrinking edit can recover space.
#[derive(Clone, Copy)]
pub(crate) struct EditCapacity {
    manifest_left: i64,
    pub(crate) archive_left: i64,
    total_limit: usize,
}

impl EditCapacity {
    pub(crate) fn new(manifest: i64, binary: usize) -> Self {
        Self::with_total_limit(
            manifest,
            binary,
            crate::policy::runtime_max_archive_total_bytes(),
        )
    }

    #[cfg(test)]
    pub(crate) fn project(
        project: &Project,
        volumes: &[PhysicalBook],
        custom_assets: &AssetStore,
        custom_fonts: &AssetStore,
        exclusions: &ChapterExclusions,
        extra_bytes: usize,
    ) -> Self {
        Self::project_with_work_bytes(
            project,
            volumes,
            custom_assets,
            custom_fonts,
            exclusions,
            extra_bytes,
            None,
        )
        .0
    }

    /// Exact equivalent of [`Self::project`] that reuses a cached `serde_json` byte length for
    /// `project.source`'s `Work` when supplied, avoiding re-serializing multi-megabyte chapter
    /// trees across volume, split, imposition, typography, and undo/redo operations.
    #[cfg(test)]
    pub(crate) fn project_with_work_bytes(
        project: &Project,
        volumes: &[PhysicalBook],
        custom_assets: &AssetStore,
        custom_fonts: &AssetStore,
        exclusions: &ChapterExclusions,
        extra_bytes: usize,
        cached_work_json_bytes: Option<i64>,
    ) -> (Self, Option<i64>) {
        Self::project_with_work_bytes_and_limit(
            project,
            volumes,
            custom_assets,
            custom_fonts,
            exclusions,
            extra_bytes,
            cached_work_json_bytes,
            crate::policy::runtime_max_archive_total_bytes(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn project_with_work_bytes_and_limit(
        project: &Project,
        volumes: &[PhysicalBook],
        custom_assets: &AssetStore,
        custom_fonts: &AssetStore,
        exclusions: &ChapterExclusions,
        extra_bytes: usize,
        cached_work_json_bytes: Option<i64>,
        total_limit: usize,
    ) -> (Self, Option<i64>) {
        let work = archive_work(project);
        let (manifest_bytes, work_bytes_out) = match (&project.source, cached_work_json_bytes) {
            (ProjectSource::Literary(live_work), cached_work_bytes) => {
                let work_bytes = cached_work_bytes.unwrap_or_else(|| json_bytes(live_work));
                let empty_work = Work::default();
                let mut shell = ExportManifest::new(
                    project,
                    &empty_work,
                    custom_assets,
                    custom_fonts,
                    exclusions,
                );
                shell.volumes = volumes;
                let total = json_bytes(&shell) - empty_work_json_bytes() + work_bytes;
                (total, Some(work_bytes))
            }
            (ProjectSource::PreTypesetPdf(_), _) => {
                let mut manifest =
                    ExportManifest::new(project, &work, custom_assets, custom_fonts, exclusions);
                manifest.volumes = volumes;
                (json_bytes(&manifest), None)
            }
        };
        let framing_upper = estimate_zip_framing_bytes(
            project.source_pdf_bytes().is_some(),
            &work,
            custom_assets,
            custom_fonts,
            total_limit > 2 * 1024 * 1024 * 1024,
        );
        let framing_excess =
            framing_upper.saturating_sub(crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES);
        let binary = work
            .assets
            .total_bytes()
            .saturating_add(extra_bytes)
            .saturating_add(project.source_pdf_bytes().map_or(0, <[u8]>::len))
            .saturating_add(framing_excess);
        (
            Self::with_total_limit(manifest_bytes, binary, total_limit),
            work_bytes_out,
        )
    }

    fn with_total_limit(manifest: i64, binary: usize, total_limit: usize) -> Self {
        Self {
            manifest_left: MAX_ARCHIVE_ENTRY_BYTES as i64 - manifest,
            archive_left: total_limit as i64 - manifest - binary as i64,
            total_limit,
        }
    }

    pub(crate) fn changed(self, manifest: i64, binary: i64) -> Self {
        Self {
            manifest_left: self.manifest_left - manifest,
            archive_left: self.archive_left - manifest - binary,
            total_limit: self.total_limit,
        }
    }

    /// A newly registered font can already put an open project over budget.
    /// Permit recovery without requiring the whole deficit to be fixed in one step.
    fn excess(self, previous: Self) -> (i64, usize) {
        let entry = previous.manifest_left.min(0) - self.manifest_left;
        let total = previous.archive_left.min(0) - self.archive_left;
        if entry >= total {
            (entry, MAX_ARCHIVE_ENTRY_BYTES)
        } else {
            (total, self.total_limit)
        }
    }

    pub(crate) fn over_limit(self, previous: Self) -> usize {
        self.excess(previous).0.max(0) as usize
    }

    pub(crate) fn check_change(self, previous: Self) -> Result<(), usize> {
        let (bytes, limit) = self.excess(previous);
        if bytes > 0 { Err(limit) } else { Ok(()) }
    }

    pub(crate) fn after(self, growth: i64) -> Result<Self, usize> {
        let next = self.changed(growth, 0);
        next.check_change(self)?;
        Ok(next)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportManifest {
    version: String,
    #[serde(default)]
    source_kind: SourceKind,
    #[serde(default)]
    pdf_source: Option<PdfSourceInfo>,
    work: Work,
    volumes: Vec<PhysicalBook>,
    custom_assets: AssetStore,
    #[serde(default)]
    custom_fonts: AssetStore,
    #[serde(default)]
    image_overrides: BTreeMap<AssetId, ImageSpec>,
    #[serde(default)]
    excluded_node_ids: BTreeSet<NodeId>,
    #[serde(default)]
    excluded_chapter_anchors: BTreeMap<NodeId, NodeId>,
    #[serde(default)]
    accepted_words: BTreeSet<String>,
    /// Written by releases up to 2026.12.20 to restore a merged chapter's kind on a later
    /// split. Undo now restores exact kinds, so the stored value is read and discarded.
    #[serde(default, rename = "merged_heading_kinds")]
    _legacy_merged_heading_kinds: serde::de::IgnoredAny,
}

/// Project payload plus optional session-level structural metadata restored from a `.quire` archive.
pub(crate) struct ImportedArchive {
    pub(crate) project: Project,
    pub(crate) exclusions: ChapterExclusions,
}

/// The one manifest field read again when the strict parse fails, so an archive from a later
/// release reports its version rather than the field or variant this release does not know.
#[derive(Deserialize)]
struct ManifestVersionHeader {
    version: String,
}

/// The one imposition field read again from every manifest: whether each volume saved its
/// printer check. A manifest from before the check has no such field.
#[derive(Deserialize)]
struct PrinterCheckProbe {
    #[serde(default)]
    volumes: Vec<PrinterCheckVolume>,
}

#[derive(Deserialize)]
struct PrinterCheckVolume {
    #[serde(default)]
    imposition: Option<PrinterCheckImposition>,
}

#[derive(Deserialize)]
struct PrinterCheckImposition {
    #[serde(default)]
    printer_checked: Option<bool>,
}

/// Books saved before the printer check counted any print offset as a checked printer. A saved
/// value, `false` included, is kept: what the core writes, it reads back.
fn restore_legacy_printer_checks(manifest_bytes: &[u8], volumes: &mut [PhysicalBook]) {
    let Ok(probe) = serde_json::from_slice::<PrinterCheckProbe>(manifest_bytes) else {
        return;
    };
    for (volume, saved) in volumes.iter_mut().zip(probe.volumes) {
        let saved = saved.imposition.and_then(|imp| imp.printer_checked);
        if saved.is_none() {
            volume.imposition.printer_checked = volume.imposition.is_calibrated();
        }
    }
}

/// Parses `project.json`. A manifest that parses loads whatever version it declares, as before;
/// one that fails is reported as unsupported when its version is a valid CalVer newer than this
/// release. Malformed or non-CalVer versions stay `Json` (`BadManifest`).
fn parse_import_manifest(bytes: &[u8]) -> Result<ImportManifest, ArchiveError> {
    serde_json::from_slice(bytes).map_err(|source| {
        match serde_json::from_slice::<ManifestVersionHeader>(bytes) {
            Ok(header) if is_future_archive_version(&header.version) => {
                ArchiveError::UnsupportedFutureVersion {
                    found: header.version,
                    supported: QUIRE_VERSION.to_string(),
                    source,
                }
            }
            _ => ArchiveError::Json(source),
        }
    })
}

/// Exports a complete `Project` (literary tree or pre-typeset PDF, physical splits,
/// typography/imposition specs, imported book assets, custom craft assets, and custom fonts)
/// as a portable `.quire` ZIP archive.
pub fn export_project_archive(project: &Project) -> Result<Vec<u8>, ArchiveError> {
    export_project_archive_with_stores(project, &project.custom_assets, &project.custom_fonts)
}

/// Zero-copy variant allowing `QuireSession` to filter `custom_assets` and populate
/// referenced `custom_fonts` on export without cloning `project.work` or mutating live state.
pub(crate) fn export_project_archive_with_stores(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
) -> Result<Vec<u8>, ArchiveError> {
    let empty_excluded = ChapterExclusions::default();
    export_project_archive_with_metadata(project, custom_assets, custom_fonts, &empty_excluded)
}

/// Zero-copy archive export carrying session-level deliberate exclusions alongside filtered
/// custom assets and embedded fonts.
pub(crate) fn export_project_archive_with_metadata(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    exclusions: &ChapterExclusions,
) -> Result<Vec<u8>, ArchiveError> {
    export_project_archive_with_metadata_and_limit(
        project,
        custom_assets,
        custom_fonts,
        exclusions,
        crate::policy::runtime_max_archive_total_bytes(),
    )
}

/// Zero-copy archive export enforcing an explicit decompressed payload ceiling `max_total`
/// (and corresponding container ceiling `max_total + ARCHIVE_CONTAINER_OVERHEAD_BYTES`).
pub(crate) fn export_project_archive_with_metadata_and_limit(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    exclusions: &ChapterExclusions,
    max_total: usize,
) -> Result<Vec<u8>, ArchiveError> {
    let mut cursor = Cursor::new(Vec::new());
    export_project_archive_to_writer_with_limit(
        project,
        custom_assets,
        custom_fonts,
        exclusions,
        &mut cursor,
        max_total,
    )?;
    Ok(cursor.into_inner())
}

/// Streams a `.quire` project archive directly into `dest`, enforcing BOTH the uncompressed
/// payload ceiling `max_total` AND the raw container ceiling
/// `max_total + ARCHIVE_CONTAINER_OVERHEAD_BYTES` so Quire never exports an archive that its
/// transport or Studio preflight refuses to reopen.
pub(crate) fn export_project_archive_to_writer_with_limit<W: Write + Seek>(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    exclusions: &ChapterExclusions,
    dest: &mut W,
    max_total: usize,
) -> Result<(), ArchiveError> {
    // Fast Deflate level 1 keeps archive exports snappy on large manifests while still compressing
    // repetitive JSON cleanly; binary assets/PDFs are stored uncompressed (`Stored`).
    let json_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));
    let max_container = max_total.saturating_add(crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES);
    let max_pdf = crate::policy::runtime_max_source_pdf_bytes();
    let max_media = crate::policy::runtime_max_media_entry_bytes();

    let work_ref = archive_work(project);
    let source_pdf_bytes = project.source_pdf_bytes();

    // Enforce tree depth before serializing so no archive can exceed `serde_json`'s recursion limit.
    if let ProjectSource::Literary(work) = &project.source {
        work.validate_tree_depth().map_err(SpecError::Structure)?;
    }

    let manifest_view =
        ExportManifest::new(project, &work_ref, custom_assets, custom_fonts, exclusions);
    let mut manifest = Vec::new();
    write_json(&mut manifest, &manifest_view)?;
    if manifest.len() > MAX_ARCHIVE_ENTRY_BYTES {
        return Err(ArchiveError::SizeLimitExceeded(MAX_ARCHIVE_ENTRY_BYTES));
    }
    let mut total_uncompressed: usize = manifest.len();
    let mut add_entry_bytes = |len: usize, entry_limit: usize| -> Result<(), ArchiveError> {
        if len > entry_limit {
            return Err(ArchiveError::SizeLimitExceeded(entry_limit));
        }
        total_uncompressed = total_uncompressed
            .checked_add(len)
            .ok_or(ArchiveError::SizeLimitExceeded(max_total))?;
        if total_uncompressed > max_total {
            return Err(ArchiveError::SizeLimitExceeded(max_total));
        }
        Ok(())
    };

    if let Some(pdf_bytes) = source_pdf_bytes {
        add_entry_bytes(pdf_bytes.len(), max_pdf)?;
    }
    if let ProjectSource::Literary(work) = &project.source {
        for asset in work.assets.items.values() {
            add_entry_bytes(asset.bytes.len(), max_media)?;
        }
    }
    for asset in custom_assets.items.values() {
        add_entry_bytes(asset.bytes.len(), max_media)?;
    }
    for font in custom_fonts.items.values() {
        add_entry_bytes(font.bytes.len(), MAX_ARCHIVE_ENTRY_BYTES)?;
    }

    let use_zip64 = total_uncompressed > 2 * 1024 * 1024 * 1024;
    // Match `EditCapacity` and `check_project_container_fit` exactly on ZIP64 framing slack so
    // admission, incremental edits, and export enforce the exact same byte boundary.
    let use_zip64_framing = max_total > 2 * 1024 * 1024 * 1024;
    let framing_upper = estimate_zip_framing_bytes(
        source_pdf_bytes.is_some(),
        &work_ref,
        custom_assets,
        custom_fonts,
        use_zip64_framing,
    );
    let projected_container = total_uncompressed
        .checked_add(framing_upper)
        .ok_or(ArchiveError::SizeLimitExceeded(max_container))?;
    if projected_container > max_container {
        return Err(ArchiveError::SizeLimitExceeded(max_container));
    }

    let bin_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(use_zip64);

    let start_pos = dest.stream_position()?;
    let mut writer = ZipWriter::new(dest);

    writer.start_file("project.json", json_opts)?;
    writer.write_all(&manifest)?;

    if let Some(pdf_bytes) = source_pdf_bytes {
        writer.start_file(
            "source.pdf",
            bin_opts.large_file(use_zip64 || pdf_bytes.len() > 2 * 1024 * 1024 * 1024),
        )?;
        writer.write_all(pdf_bytes)?;
    }

    if let ProjectSource::Literary(work) = &project.source {
        for (id, asset) in &work.assets.items {
            let entry = format!("assets/{}", encode_asset_key(id));
            writer.start_file(entry, bin_opts)?;
            writer.write_all(&asset.bytes)?;
        }
    }

    for (id, asset) in &custom_assets.items {
        let entry = format!("custom_assets/{}", encode_asset_key(id));
        writer.start_file(entry, bin_opts)?;
        writer.write_all(&asset.bytes)?;
    }

    for (id, font) in &custom_fonts.items {
        let entry = format!("custom_fonts/{}", encode_asset_key(id));
        writer.start_file(entry, bin_opts)?;
        writer.write_all(&font.bytes)?;
    }

    let dest = writer.finish()?;
    let written_bytes = dest.stream_position()?.saturating_sub(start_pos);
    if written_bytes > max_container as u64 {
        return Err(ArchiveError::SizeLimitExceeded(max_container));
    }
    Ok(())
}

/// Read only the shelf artwork, without creating a session, deserializing the chapter tree,
/// or loading unrelated assets. A missing or unreadable preview always falls back to a title leaf.
pub fn shelf_cover_png<R: Read + std::io::Seek>(reader: R) -> Option<Vec<u8>> {
    #[derive(Deserialize)]
    struct CoverManifest {
        work: CoverWork,
    }
    #[derive(Deserialize)]
    struct CoverWork {
        #[serde(deserialize_with = "AssetStore::deserialize_work")]
        assets: AssetStore,
    }

    let mut archive = crate::importer::zip_io::open_zip_archive(reader).ok()?;
    validate_archive_entry_paths(&archive).ok()?;
    if !archive
        .file_names()
        .flatten()
        .any(|name| name.starts_with("assets/"))
    {
        return None;
    }

    let mut remaining = crate::policy::runtime_max_archive_total_bytes();
    let json = read_bounded(
        archive.by_name("project.json").ok()?,
        MAX_ARCHIVE_ENTRY_BYTES,
        &mut remaining,
    )
    .ok()?;
    let assets = serde_json::from_slice::<CoverManifest>(&json)
        .ok()?
        .work
        .assets;
    drop(json);
    let id = assets.cover.as_ref()?;
    assets.get(id)?;
    let bytes = read_archive_asset(&mut archive, "assets", id, &mut remaining).ok()?;
    let dims = crate::images::probe_image_intrinsic_dims("", &bytes).ok()?;
    dims.check_pixels().ok()?;

    // Re-encode a static raster at twice the shelf card's display size. Never send the
    // original asset (including active formats and embedded metadata) to the landing page.
    let image = image::load_from_memory(&bytes).ok()?;
    let mut png = Cursor::new(Vec::new());
    image
        .thumbnail(360, 460)
        .to_rgba8()
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

/// Imports a portable `.quire` ZIP archive back into a lossless `Project`.
/// Rejects path-traversal or unexpected archive entries, enforces bounded decompression
/// budgets, and rejects archives missing declared asset or font blobs.
pub fn import_project_archive(bytes: &[u8]) -> Result<Project, ArchiveError> {
    import_project_archive_with_metadata(bytes).map(|loaded| loaded.project)
}

/// Imports a portable `.quire` ZIP archive along with optional session-level structural metadata
/// (deliberately excluded node IDs and merged-heading original `NodeKind` provenance).
pub(crate) fn import_project_archive_with_metadata(
    bytes: &[u8],
) -> Result<ImportedArchive, ArchiveError> {
    import_project_archive_from_reader(Cursor::new(bytes))
}

/// Streaming `.quire` archive loader over any `Read + Seek` (such as `BufReader<File>` on
/// native hosts), avoiding a redundant full-file RAM buffer when opening large books.
pub(crate) fn import_project_archive_from_reader<R: Read + Seek>(
    reader: R,
) -> Result<ImportedArchive, ArchiveError> {
    let mut archive = crate::importer::zip_io::open_zip_archive(reader)?;
    validate_archive_entry_paths(&archive)?;
    let mut remaining_total = crate::policy::runtime_max_archive_total_bytes();

    let manifest_bytes = match archive.by_name("project.json") {
        Ok(f) => read_bounded(f, MAX_ARCHIVE_ENTRY_BYTES, &mut remaining_total)?,
        Err(zip::result::ZipError::FileNotFound) => return Err(ArchiveError::MissingManifest),
        Err(err) => return Err(ArchiveError::Zip(err)),
    };

    let mut manifest = parse_import_manifest(&manifest_bytes)?;
    // Legacy archives omitted `printer_checked` on calibrated volumes. Only re-probe the raw JSON
    // when at least one volume could actually change (`!printer_checked && is_calibrated()`).
    if manifest
        .volumes
        .iter()
        .any(|v| !v.imposition.printer_checked && v.imposition.is_calibrated())
    {
        restore_legacy_printer_checks(&manifest_bytes, &mut manifest.volumes);
    }
    manifest
        .work
        .validate_tree_depth()
        .map_err(SpecError::Structure)?;
    // Archives written before structured warnings stored only the message text. Assign typed
    // identity once at the archive load boundary for legacy PDF warnings so downstream reopen
    // dedupe and imposition forwarding key off `WarningCode` rather than message text.
    if manifest.work.structured_import_warnings.is_empty() {
        manifest.work.structured_import_warnings = manifest
            .work
            .import_warnings
            .iter()
            .map(|w| {
                if manifest.source_kind == SourceKind::Pdf {
                    classify_legacy_pdf_import_warning(w)
                } else {
                    StructuredWarning::general(w.clone())
                }
            })
            .collect();
    }

    for (id, asset) in &mut manifest.work.assets.items {
        let bytes = read_archive_asset(&mut archive, "assets", id, &mut remaining_total)?;
        asset.set_bytes(bytes);
        asset.mime = sanitize_mime_type(&asset.mime, &asset.bytes);
    }

    for (id, asset) in &mut manifest.custom_assets.items {
        let bytes = read_archive_asset(&mut archive, "custom_assets", id, &mut remaining_total)?;
        asset.set_bytes(bytes);
        asset.mime = sanitize_mime_type(&asset.mime, &asset.bytes);
    }

    let mut dropped_font_warnings: Vec<String> = Vec::new();
    let mut invalid_font_ids: Vec<AssetId> = Vec::new();
    for (id, font) in &mut manifest.custom_fonts.items {
        let bytes = read_archive_asset(&mut archive, "custom_fonts", id, &mut remaining_total)?;
        // Keep the fast container/TTC bomb guard as a hard archive error, while
        // dropping unsubsettable or glyf-corrupted embedded fonts with a clear warning so one
        // damaged font never locks the user out of their entire `.quire` project/draft.
        validate_font_container_bytes(&bytes)
            .map_err(|reason| ArchiveError::InvalidFont(id.0.clone(), reason.to_string()))?;
        if let Err(reason) = validate_font_for_typst(&bytes) {
            dropped_font_warnings.push(format!(
                "skipped unreadable embedded font '{}': {reason}",
                id.0
            ));
            invalid_font_ids.push(id.clone());
            continue;
        }
        font.set_bytes(bytes);
        font.mime = sanitize_mime_type(&font.mime, &font.bytes);
    }
    for id in invalid_font_ids {
        manifest.custom_fonts.items.remove(&id);
    }
    for msg in dropped_font_warnings {
        if !manifest.work.import_warnings.contains(&msg) {
            manifest.work.import_warnings.push(msg.clone());
            manifest.work.structured_import_warnings.push(
                crate::diagnostics::StructuredWarning::new(
                    crate::diagnostics::WarningCode::DroppedContent,
                    msg,
                    None,
                ),
            );
        }
    }

    let source = match manifest.source_kind {
        SourceKind::Epub => ProjectSource::Literary(manifest.work),
        SourceKind::Pdf => {
            let info = manifest
                .pdf_source
                .ok_or(ArchiveError::MissingPdfMetadata)?;
            let pdf_bytes = match archive.by_name("source.pdf") {
                Ok(f) => read_bounded(
                    f,
                    crate::policy::runtime_max_source_pdf_bytes(),
                    &mut remaining_total,
                )?,
                Err(zip::result::ZipError::FileNotFound) => {
                    return Err(ArchiveError::MissingSourcePdf);
                }
                Err(err) => return Err(ArchiveError::Zip(err)),
            };
            // Older presets could change the PDF sheet binding without updating facing spreads.
            for vol in &mut manifest.volumes {
                vol.layout.page_direction = vol.imposition.page_direction;
            }
            ProjectSource::PreTypesetPdf(PdfProject {
                title: manifest.work.metadata.title,
                authors: manifest.work.metadata.authors,
                info,
                source_page_direction: manifest.work.source_page_direction,
                import_warnings: manifest.work.structured_import_warnings,
                bytes: pdf_bytes.into(),
            })
        }
    };

    if manifest.accepted_words.len() > crate::policy::MAX_ACCEPTED_WORDS {
        return Err(SpecError::Settings(format!(
            "accepted_words exceeds maximum of {} entries (got {})",
            crate::policy::MAX_ACCEPTED_WORDS,
            manifest.accepted_words.len()
        ))
        .into());
    }
    let mut accepted_words = BTreeSet::new();
    let mut seen_accepted_keys = std::collections::HashSet::new();
    for raw in manifest.accepted_words {
        let normalized = crate::spell::normalize_accepted_word(&raw)
            .map_err(|err| SpecError::Settings(format!("invalid accepted_words entry: {err}")))?;
        if seen_accepted_keys.insert(crate::spell::canonical_word_key(&normalized)) {
            accepted_words.insert(normalized);
        }
    }

    let mut project = Project {
        version: manifest.version,
        source,
        volumes: manifest.volumes,
        custom_assets: manifest.custom_assets,
        custom_fonts: manifest.custom_fonts,
        image_overrides: manifest.image_overrides,
        accepted_words,
    };
    for spec in project.image_overrides.values() {
        if spec.occurrence_caption_overrides.len() > crate::model::MAX_OCCURRENCE_CAPTION_OVERRIDES
        {
            return Err(SpecError::Settings(format!(
                "occurrence_caption_overrides exceeds maximum of {} entries (got {})",
                crate::model::MAX_OCCURRENCE_CAPTION_OVERRIDES,
                spec.occurrence_caption_overrides.len()
            ))
            .into());
        }
    }
    if project.work().is_some() {
        for vol in &mut project.volumes {
            // Refuse a damaged stored page or sheet before fitting it, so the fit never hides it.
            vol.layout.validate(None, None)?;
            vol.imposition.validate()?;
            vol.layout.fit_to_sheet(&vol.imposition)?;
        }
    }
    project.refresh_book_subtitles()?;
    project.prune_orphaned_occurrence_caption_overrides();
    let exclusions = if let Some(work) = project.work() {
        let node_map = work.node_map();
        let mut excluded = ChapterExclusions {
            ids: manifest.excluded_node_ids,
            anchors: manifest.excluded_chapter_anchors,
        };
        excluded.prune(&project, &node_map);
        excluded
    } else {
        ChapterExclusions::default()
    };
    check_project_container_fit(
        &project,
        &project.custom_assets,
        &project.custom_fonts,
        &exclusions,
        project
            .custom_assets
            .total_bytes()
            .saturating_add(project.custom_fonts.total_bytes()),
        crate::policy::runtime_max_archive_total_bytes(),
    )?;
    Ok(ImportedArchive {
        project,
        exclusions,
    })
}

/// Assigns typed `WarningCode` identity to legacy text-only PDF warnings loaded from archives
/// written before `structured_import_warnings` existed.
fn classify_legacy_pdf_import_warning(msg: &str) -> StructuredWarning {
    if msg.starts_with("source PDF appears damaged or truncated")
        || msg.contains("referenced a missing content object")
        || msg.contains("undecodable content stream")
    {
        let page = msg
            .strip_prefix("source PDF page ")
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|tok| tok.parse::<usize>().ok());
        let missing_pages = msg
            .find(" page(s) reference missing content objects")
            .and_then(|pos| {
                msg[..pos]
                    .rsplit_once(' ')
                    .map(|(_, n)| n)
                    .or(Some(&msg[..pos]))
            })
            .and_then(|tok| tok.parse::<usize>().ok());
        return StructuredWarning::source_pdf_damaged(page, missing_pages, msg.to_string());
    }
    if msg.starts_with("source PDF contains mixed page sizes") {
        return StructuredWarning::new(WarningCode::MixedPageSizes, msg.to_string(), None);
    }
    if msg.starts_with("skipped unreadable embedded font") {
        return StructuredWarning::new(WarningCode::DroppedContent, msg.to_string(), None);
    }
    StructuredWarning::general(msg.to_string())
}

fn validate_archive_entry_paths<R: Read + std::io::Seek>(
    archive: &ZipArchive<R>,
) -> Result<(), ArchiveError> {
    for entry in archive.file_names() {
        let name = entry?;
        let has_unsafe = name.is_empty()
            || name.starts_with('/')
            || name.starts_with('\\')
            || name.contains('\\')
            || name.contains('\0')
            || name.split('/').any(|seg| seg == "..");
        let allowed_prefix = name == "project.json"
            || name == "source.pdf"
            || name.starts_with("assets/")
            || name.starts_with("custom_assets/")
            || name.starts_with("custom_fonts/");
        if has_unsafe || !allowed_prefix {
            return Err(ArchiveError::InvalidEntryPath(name.into_owned()));
        }
    }
    Ok(())
}

fn read_archive_asset<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    prefix: &str,
    id: &AssetId,
    remaining_total: &mut usize,
) -> Result<Vec<u8>, ArchiveError> {
    let primary = format!("{prefix}/{}", encode_asset_key(id));
    let legacy = format!("{prefix}/{}", encode_asset_key_legacy(id));

    let entry_limit = if prefix == "assets" || prefix == "custom_assets" {
        crate::policy::runtime_max_media_entry_bytes()
    } else {
        MAX_ARCHIVE_ENTRY_BYTES
    };
    match archive.by_name(&primary) {
        Ok(f) => return read_bounded(f, entry_limit, remaining_total),
        Err(zip::result::ZipError::FileNotFound) => {}
        Err(err) => return Err(ArchiveError::Zip(err)),
    }

    if legacy != primary {
        match archive.by_name(&legacy) {
            Ok(f) => return read_bounded(f, entry_limit, remaining_total),
            Err(zip::result::ZipError::FileNotFound) => {}
            Err(err) => return Err(ArchiveError::Zip(err)),
        }
    }

    Err(ArchiveError::MissingAsset)
}

fn read_bounded<R: Read>(
    reader: zip::read::ZipFile<'_, R>,
    max_entry: usize,
    remaining_total: &mut usize,
) -> Result<Vec<u8>, ArchiveError> {
    let allowed = max_entry.min(*remaining_total);
    // Pre-size from the ZIP header while bounding initial allocation by compressed size so a
    // spoofed uncompressed size header cannot reserve tens of MiB up front.
    let safe_hint = (reader.compressed_size().saturating_mul(16).max(64 * 1024))
        .min(reader.size())
        .min(allowed as u64) as usize;
    let mut out = Vec::with_capacity(safe_hint);
    let mut limited = reader.take(allowed.saturating_add(1) as u64);
    limited.read_to_end(&mut out)?;
    if out.len() > allowed {
        return Err(ArchiveError::SizeLimitExceeded(
            if max_entry <= *remaining_total {
                max_entry
            } else {
                crate::policy::runtime_max_archive_total_bytes()
            },
        ));
    }
    *remaining_total = remaining_total.saturating_sub(out.len());
    Ok(out)
}

/// Exact byte length of `encode_asset_key(id)` without allocating a String.
fn encoded_asset_key_len(id: &AssetId) -> usize {
    encoded_asset_key_str_len(&id.0)
}

pub(crate) fn encoded_asset_key_str_len(raw: &str) -> usize {
    if raw.is_empty() {
        return "%empty".len();
    }
    raw.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') {
                1usize
            } else {
                3usize
            }
        })
        .sum()
}

/// Conservative upper bound on the ZIP framing bytes (local header, central directory header,
/// optional ZIP64 extra fields, and duplicated entry name) for one `.quire` archive entry.
#[inline]
const fn zip_entry_framing_upper_bound(name_len: usize, large_file: bool) -> usize {
    // Exact `zip` crate headers: 30 + 46 = 76 bytes (standard) or 30 + 20 + 46 + 28 = 124 bytes
    // (ZIP64); +32 bytes/entry margin guards against optional extra fields.
    let fixed: usize = if large_file { 156 } else { 108 };
    fixed.saturating_add(name_len.saturating_mul(2))
}

/// Worst-case Deflate stored-block expansion slack for any valid `project.json` manifest
/// (`<= MAX_ARCHIVE_ENTRY_BYTES`). Keeping this constant (independent of live `manifest_len`)
/// guarantees `estimate_zip_framing_bytes` is invariant across text/metadata edits, so
/// `EditCapacity::changed` and `export_project_archive_to_writer_with_limit` agree to the byte.
const MAX_MANIFEST_DEFLATE_SLACK: usize = (MAX_ARCHIVE_ENTRY_BYTES / 1024) + 64;

/// Maximum extra raw/encoded bytes added to a font filename by `escape_rank_zero_font_name`,
/// `with_supplemental_rank`, and `unique_archive_font_name` (`~sys4294967295-` + `_4294967295`).
pub(crate) const MAX_FONT_NAME_EXPANSION_BYTES: usize = 48;

/// Conservative upper bound on total ZIP container overhead (all headers, central directory,
/// EOCD/ZIP64 trailers, and worst-case Deflate expansion on `project.json`) for a `.quire` export.
pub(crate) fn estimate_zip_framing_bytes(
    has_source_pdf: bool,
    work: &Work,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    use_zip64: bool,
) -> usize {
    estimate_zip_framing_bytes_for_font_names(
        has_source_pdf,
        work,
        custom_assets,
        custom_fonts.items.keys().map(|id| id.0.as_str()),
        0,
        use_zip64,
    )
}

/// Streaming framing bound that accepts candidate font names directly without building a
/// temporary `AssetStore`. `per_font_name_margin` reserves worst-case rank/collision suffixes.
pub(crate) fn estimate_project_zip_framing_upper_bound<'a>(
    project: &Project,
    custom_assets: &AssetStore,
    font_names: impl IntoIterator<Item = &'a str>,
    per_font_name_margin: usize,
    use_zip64: bool,
) -> usize {
    let work = archive_work(project);
    estimate_zip_framing_bytes_for_font_names(
        project.source_pdf_bytes().is_some(),
        &work,
        custom_assets,
        font_names,
        per_font_name_margin,
        use_zip64,
    )
}

fn estimate_zip_framing_bytes_for_font_names<'a>(
    has_source_pdf: bool,
    work: &Work,
    custom_assets: &AssetStore,
    font_names: impl IntoIterator<Item = &'a str>,
    per_font_name_margin: usize,
    use_zip64: bool,
) -> usize {
    // EOCD (22) + optional ZIP64 EOCD (56) + locator (20) + margin.
    let mut total: usize = 256;
    // `project.json` framing + constant worst-case Deflate expansion slack.
    total = total
        .saturating_add(zip_entry_framing_upper_bound("project.json".len(), false))
        .saturating_add(MAX_MANIFEST_DEFLATE_SLACK);
    if has_source_pdf {
        total = total.saturating_add(zip_entry_framing_upper_bound("source.pdf".len(), use_zip64));
    }
    for id in work.assets.items.keys() {
        let name_len = "assets/".len().saturating_add(encoded_asset_key_len(id));
        total = total.saturating_add(zip_entry_framing_upper_bound(name_len, use_zip64));
    }
    for id in custom_assets.items.keys() {
        let name_len = "custom_assets/"
            .len()
            .saturating_add(encoded_asset_key_len(id));
        total = total.saturating_add(zip_entry_framing_upper_bound(name_len, use_zip64));
    }
    for name in font_names {
        let name_len = "custom_fonts/"
            .len()
            .saturating_add(encoded_asset_key_str_len(name))
            .saturating_add(per_font_name_margin);
        total = total.saturating_add(zip_entry_framing_upper_bound(name_len, use_zip64));
    }
    total
}

/// Guaranteed upper bound on the `serde_json` serialized byte length of any UTF-8 string.
/// When `scan_escapes` is `false`, returns `6 * len + 2` in O(1) without scanning string bytes;
/// when `true`, scans bytes in one pass (charging 2 bytes for `"` / `\` and a conservative 6 bytes
/// for all `0x00..=0x1F` control bytes).
#[inline]
fn json_string_bytes_upper_bound(s: &str, scan_escapes: bool) -> usize {
    if !scan_escapes {
        return 2usize.saturating_add(s.len().saturating_mul(6));
    }
    let extra: usize = s
        .bytes()
        .map(|b| {
            if b < 0x20 {
                5usize
            } else if b == b'"' || b == b'\\' {
                1usize
            } else {
                0usize
            }
        })
        .sum();
    2usize.saturating_add(s.len()).saturating_add(extra)
}

fn asset_store_json_upper_bound(store: &AssetStore, scan_escapes: bool) -> usize {
    let mut total = 32usize;
    if let Some(cover) = &store.cover {
        total = total.saturating_add(json_string_bytes_upper_bound(&cover.0, scan_escapes));
    }
    for (id, asset) in &store.items {
        total = total
            .saturating_add(16)
            .saturating_add(json_string_bytes_upper_bound(&id.0, scan_escapes))
            .saturating_add(json_string_bytes_upper_bound(&asset.mime, scan_escapes));
    }
    total
}

/// Conservative upper bound on the serialized `custom_fonts` JSON contribution for candidate
/// `(name, mime)` pairs before font selection/deduplication runs.
pub(crate) fn estimate_candidate_fonts_manifest_upper_bound<'a>(
    fonts: impl IntoIterator<Item = (&'a str, &'a str)>,
    scan_escapes: bool,
) -> usize {
    let mut count = 0usize;
    let mut total = 0usize;
    for (name, mime) in fonts {
        count += 1;
        total = total
            .saturating_add(16)
            .saturating_add(json_string_bytes_upper_bound(name, scan_escapes))
            .saturating_add(MAX_FONT_NAME_EXPANSION_BYTES)
            .saturating_add(json_string_bytes_upper_bound(mime, scan_escapes).max(40));
    }
    if count == 0 {
        0
    } else {
        total.saturating_add(64)
    }
}

fn inline_json_upper_bound(inline: &crate::model::Inline, scan_escapes: bool) -> usize {
    use crate::model::Inline;
    match inline {
        Inline::Text(s) => 32usize.saturating_add(json_string_bytes_upper_bound(s, scan_escapes)),
        Inline::Superscript(s) | Inline::Subscript(s) => {
            40usize.saturating_add(json_string_bytes_upper_bound(s, scan_escapes))
        }
        Inline::Ruby { base, annotation } => 64usize
            .saturating_add(json_string_bytes_upper_bound(base, scan_escapes))
            .saturating_add(json_string_bytes_upper_bound(annotation, scan_escapes)),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Footnote(children) => {
            children.iter().fold(40usize, |acc, c| {
                acc.saturating_add(inline_json_upper_bound(c, scan_escapes))
            })
        }
        Inline::LineBreak => 32,
    }
}

fn block_json_upper_bound(block: &crate::model::Block, scan_escapes: bool) -> usize {
    use crate::model::Block;
    match block {
        Block::Paragraph { content, align: _ } => content.iter().fold(72usize, |acc, c| {
            acc.saturating_add(inline_json_upper_bound(c, scan_escapes))
        }),
        Block::Heading {
            level: _,
            content,
            align: _,
        } => content.iter().fold(84usize, |acc, c| {
            acc.saturating_add(inline_json_upper_bound(c, scan_escapes))
        }),
        Block::SceneBreak => 32,
        Block::BlockQuote(blocks) => blocks.iter().fold(44usize, |acc, b| {
            acc.saturating_add(block_json_upper_bound(b, scan_escapes))
        }),
        Block::List {
            ordered: _,
            items,
            start: _,
            list_style: _,
        } => items.iter().fold(128usize, |acc, item| {
            item.iter().fold(acc.saturating_add(4), |a, c| {
                a.saturating_add(inline_json_upper_bound(c, scan_escapes))
            })
        }),
        Block::Table { headers, rows } => {
            let hdr = headers.iter().fold(64usize, |acc, cell| {
                cell.iter().fold(acc.saturating_add(4), |a, c| {
                    a.saturating_add(inline_json_upper_bound(c, scan_escapes))
                })
            });
            rows.iter().fold(hdr, |acc, row| {
                row.iter().fold(acc.saturating_add(4), |r, cell| {
                    cell.iter().fold(r.saturating_add(4), |a, c| {
                        a.saturating_add(inline_json_upper_bound(c, scan_escapes))
                    })
                })
            })
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => 84usize
            .saturating_add(json_string_bytes_upper_bound(&asset_id.0, scan_escapes))
            .saturating_add(json_string_bytes_upper_bound(alt, scan_escapes))
            .saturating_add(
                caption
                    .as_deref()
                    .map_or(4, |c| json_string_bytes_upper_bound(c, scan_escapes)),
            ),
        Block::Preformatted { content, language } => content.iter().fold(
            80usize.saturating_add(
                language
                    .as_deref()
                    .map_or(0, |l| json_string_bytes_upper_bound(l, scan_escapes)),
            ),
            |acc, c| acc.saturating_add(inline_json_upper_bound(c, scan_escapes)),
        ),
    }
}

fn node_json_upper_bound(node: &crate::model::LiteraryNode, scan_escapes: bool) -> usize {
    let crate::model::LiteraryNode {
        id: _,
        kind: _,
        title,
        blocks,
        children,
    } = node;
    let total = 112usize.saturating_add(json_string_bytes_upper_bound(title, scan_escapes));
    let total = blocks.iter().fold(total, |acc, b| {
        acc.saturating_add(block_json_upper_bound(b, scan_escapes))
    });
    children.iter().fold(total, |acc, c| {
        acc.saturating_add(node_json_upper_bound(c, scan_escapes))
    })
}

fn work_non_tree_shell_bytes(work: &Work) -> usize {
    #[derive(Serialize)]
    struct WorkNonTreeShell<'a> {
        metadata: &'a WorkMetadata,
        tree: &'static [crate::model::LiteraryNode],
        assets: &'a AssetStore,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_format: Option<crate::model::SourceFormat>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_page_direction: Option<crate::model::PageDirection>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_writing_mode: Option<crate::model::SourceWritingMode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detected_language: &'a Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        import_warnings: &'a Vec<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        structured_import_warnings: &'a Vec<StructuredWarning>,
        #[serde(skip_serializing_if = "Option::is_none")]
        next_node_id: Option<u32>,
        #[serde(skip_serializing_if = "BTreeSet::is_empty")]
        replaced_asset_ids: &'a BTreeSet<AssetId>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        replaced_asset_source_hashes: &'a BTreeMap<AssetId, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        structure_decision: &'a Option<Box<crate::importer::StructureDecision>>,
    }

    let Work {
        metadata,
        tree: _,
        assets: _,
        source_format,
        source_page_direction,
        source_writing_mode,
        detected_language,
        import_warnings,
        structured_import_warnings,
        next_node_id,
        replaced_asset_ids,
        replaced_asset_source_hashes,
        structure_decision,
    } = work;

    let empty_assets = AssetStore::default();
    let shell = WorkNonTreeShell {
        metadata,
        tree: &[],
        assets: &empty_assets,
        source_format: *source_format,
        source_page_direction: *source_page_direction,
        source_writing_mode: *source_writing_mode,
        detected_language,
        import_warnings,
        structured_import_warnings,
        next_node_id: *next_node_id,
        replaced_asset_ids,
        replaced_asset_source_hashes,
        structure_decision,
    };
    json_bytes(&shell).max(0) as usize
}

fn manifest_shell_base_bytes(
    project: &Project,
    work: &Work,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    exclusions: &ChapterExclusions,
) -> usize {
    let empty_work = Work::default();
    let shell = ExportManifest::new(
        project,
        &empty_work,
        custom_assets,
        custom_fonts,
        exclusions,
    );
    let shell_without_work = (json_bytes(&shell) - empty_work_json_bytes()).max(0) as usize;
    shell_without_work.saturating_add(work_non_tree_shell_bytes(work))
}

fn work_tree_and_assets_upper_bound(work: &Work, scan_escapes: bool) -> usize {
    let tree_bytes = work.tree.iter().fold(0usize, |acc, node| {
        acc.saturating_add(node_json_upper_bound(node, scan_escapes))
    });
    tree_bytes.saturating_add(asset_store_json_upper_bound(&work.assets, scan_escapes))
}

/// Guaranteed upper bound on the serialized `project.json` byte length for an `ExportManifest`
/// without serializing `work.tree` or `work.assets`.
#[cfg(test)]
pub(crate) fn estimate_project_manifest_upper_bound(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    extra_fonts_json_upper: usize,
    exclusions: &ChapterExclusions,
    scan_escapes: bool,
) -> usize {
    let work = archive_work(project);
    manifest_shell_base_bytes(project, &work, custom_assets, custom_fonts, exclusions)
        .saturating_add(work_tree_and_assets_upper_bound(&work, scan_escapes))
        .saturating_add(extra_fonts_json_upper)
}

/// Returns `true` when a guaranteed upper bound on `project.json` stays within both
/// `MAX_ARCHIVE_ENTRY_BYTES` (64 MiB) and `remaining_total`. Checks the O(entries + nodes)
/// `6 * len + 2` bound first with zero text-byte scanning, and only runs the O(text bytes)
/// JSON-escape scan if the quick bound exceeds either limit.
pub(crate) fn manifest_fits_fast_bound(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    extra_fonts_quick: usize,
    extra_fonts_tight: impl FnOnce() -> usize,
    exclusions: &ChapterExclusions,
    remaining_total: usize,
) -> bool {
    let work = archive_work(project);
    manifest_fits_fast_bound_for_work(
        project,
        &work,
        custom_assets,
        custom_fonts,
        extra_fonts_quick,
        extra_fonts_tight,
        exclusions,
        remaining_total,
    )
}

#[allow(clippy::too_many_arguments)]
fn manifest_fits_fast_bound_for_work(
    project: &Project,
    work: &Work,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    extra_fonts_quick: usize,
    extra_fonts_tight: impl FnOnce() -> usize,
    exclusions: &ChapterExclusions,
    remaining_total: usize,
) -> bool {
    let budget = MAX_ARCHIVE_ENTRY_BYTES.min(remaining_total);
    let base = manifest_shell_base_bytes(project, work, custom_assets, custom_fonts, exclusions);
    let quick = base
        .saturating_add(work_tree_and_assets_upper_bound(work, false))
        .saturating_add(extra_fonts_quick);
    if quick <= budget {
        return true;
    }
    let tight = base
        .saturating_add(work_tree_and_assets_upper_bound(work, true))
        .saturating_add(extra_fonts_tight());
    tight <= budget
}

/// Enforces the shared container-admission invariant across import, load, append, replace-source,
/// incremental edit, and export: exact serialized `project.json` must stay within
/// `MAX_ARCHIVE_ENTRY_BYTES` (64 MiB), and manifest + binary payloads + any ZIP framing above
/// `ARCHIVE_CONTAINER_OVERHEAD_BYTES` (32 MiB) must stay within `max_total`, so no admitted
/// project can fail initial export. When ZIP framing is at most 32 MiB and a conservative upper
/// bound on `project.json` (`O(entries + nodes)` `6 * len + 2` check first, falling back to an
/// `O(text bytes)` escape scan only when needed) plus binary payloads stays within both limits,
/// returns `Ok(())` without serializing the manuscript tree.
pub(crate) fn check_project_container_fit(
    project: &Project,
    custom_assets: &AssetStore,
    custom_fonts: &AssetStore,
    exclusions: &ChapterExclusions,
    extra_bytes: usize,
    max_total: usize,
) -> Result<(), ArchiveError> {
    let work = archive_work(project);
    let framing_upper = estimate_zip_framing_bytes(
        project.source_pdf_bytes().is_some(),
        &work,
        custom_assets,
        custom_fonts,
        max_total > 2 * 1024 * 1024 * 1024,
    );
    let framing_excess =
        framing_upper.saturating_sub(crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES);
    let binary_total = work
        .assets
        .total_bytes()
        .saturating_add(extra_bytes)
        .saturating_add(project.source_pdf_bytes().map_or(0, <[u8]>::len));
    if framing_excess == 0
        && let Some(remaining_total) = max_total.checked_sub(binary_total)
        && manifest_fits_fast_bound_for_work(
            project,
            &work,
            custom_assets,
            custom_fonts,
            0,
            || 0,
            exclusions,
            remaining_total,
        )
    {
        return Ok(());
    }
    let (cap, _) = EditCapacity::project_with_work_bytes_and_limit(
        project,
        &project.volumes,
        custom_assets,
        custom_fonts,
        exclusions,
        extra_bytes,
        None,
        max_total,
    );
    if cap.manifest_left < 0 {
        return Err(ArchiveError::SizeLimitExceeded(MAX_ARCHIVE_ENTRY_BYTES));
    }
    if cap.archive_left < 0 {
        return Err(ArchiveError::SizeLimitExceeded(if framing_excess > 0 {
            max_total.saturating_add(crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES)
        } else {
            max_total
        }));
    }
    Ok(())
}

/// Reversible, collision-free ZIP entry key for arbitrary `AssetId` strings.
fn encode_asset_key(id: &AssetId) -> String {
    if id.0.is_empty() {
        // Every `%` in a non-empty key is followed by two uppercase hex digits, so `%empty` is
        // strictly disjoint from every non-empty key (including `"empty"` and `"%empty"`).
        return "%empty".to_string();
    }
    let mut out = String::with_capacity(id.0.len() + 8);
    for b in id.0.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_') {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(hex_nibble(b >> 4));
            out.push(hex_nibble(b & 0x0F));
        }
    }
    out
}

fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

/// Backward-compatible legacy key used by earlier `.quire` archives.
fn encode_asset_key_legacy(id: &AssetId) -> String {
    id.0.trim_start_matches('/').replace("..", "__")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{encode_asset_key, export_project_archive, import_project_archive};
    use crate::model::{
        AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, PageDirection, Project,
        Work, WorkMetadata,
    };

    #[test]
    fn encode_asset_key_is_injective_for_empty_and_literal_empty_and_roundtrips_archive() {
        let keys = [
            "", "empty", "%empty", "%25empty", "a/b", "a%2Fb", "..", "img.png",
        ];
        let encoded: Vec<String> = keys
            .iter()
            .map(|k| encode_asset_key(&AssetId((*k).into())))
            .collect();
        let unique: HashSet<&str> = encoded.iter().map(String::as_str).collect();
        assert_eq!(
            unique.len(),
            keys.len(),
            "encoded asset keys must be strictly injective: {encoded:?}"
        );
        assert_eq!(encode_asset_key(&AssetId("empty".into())), "empty");

        let mut assets = AssetStore::default();
        let empty_bytes = b"empty-id-bytes".to_vec();
        let literal_bytes = b"literal-empty-bytes".to_vec();
        assets.insert("", "application/octet-stream", empty_bytes.clone());
        assets.insert("empty", "application/octet-stream", literal_bytes.clone());

        let work = Work {
            metadata: WorkMetadata {
                title: "Key Injectivity".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let zip_bytes = export_project_archive(&Project::from_work(work)).unwrap();
        let restored = import_project_archive(&zip_bytes).unwrap();
        let restored_work = restored.work().unwrap();
        assert_eq!(
            restored_work
                .assets
                .get(&AssetId(String::new()))
                .unwrap()
                .bytes,
            empty_bytes
        );
        assert_eq!(
            restored_work
                .assets
                .get(&AssetId("empty".into()))
                .unwrap()
                .bytes,
            literal_bytes
        );
    }

    #[test]
    fn import_project_archive_sanitizes_crafted_crlf_mime_values() {
        use std::io::{Cursor, Read};

        use crate::model::Asset;

        let png_bytes = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
        ];
        let raw_bytes = b"not-a-valid-image".to_vec();
        let svg_bytes =
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>".to_vec();

        let mut work = Work {
            metadata: WorkMetadata {
                title: "Crafted MIME".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let injected = "image/png\r\nX-Injected: yes\r\nSet-Cookie: pwn=1";
        work.assets
            .items
            .insert(AssetId("fig-png".into()), Asset::new(injected, png_bytes));
        work.assets
            .items
            .insert(AssetId("fig-bin".into()), Asset::new(injected, raw_bytes));
        let mut project = Project::from_work(work);
        project.custom_assets.items.insert(
            AssetId("orn-svg".into()),
            Asset::new("image/svg+xml\r\nX-Header: bad", svg_bytes),
        );

        let crafted_zip = export_project_archive(&project).unwrap();
        // Verify the exported manifest literally carries the poisoned CRLF MIME before load.
        {
            let mut reader = zip::ZipArchive::new(Cursor::new(&crafted_zip)).unwrap();
            let mut manifest = String::new();
            reader
                .by_name("project.json")
                .unwrap()
                .read_to_string(&mut manifest)
                .unwrap();
            assert!(manifest.contains("X-Injected: yes"));
        }

        let restored = import_project_archive(&crafted_zip).unwrap();
        let rw = restored.work().unwrap();

        let fig_png = rw.assets.get(&AssetId("fig-png".into())).unwrap();
        assert_eq!(fig_png.mime, "image/png");
        assert!(!fig_png.mime.contains('\r') && !fig_png.mime.contains('\n'));

        let fig_bin = rw.assets.get(&AssetId("fig-bin".into())).unwrap();
        assert_eq!(fig_bin.mime, "application/octet-stream");
        assert!(!fig_bin.mime.contains('\r') && !fig_bin.mime.contains('\n'));

        let orn_svg = restored
            .custom_assets
            .get(&AssetId("orn-svg".into()))
            .unwrap();
        assert_eq!(orn_svg.mime, "image/svg+xml");
        assert!(!orn_svg.mime.contains('\r') && !orn_svg.mime.contains('\n'));
    }

    #[test]
    fn archive_drops_unsubsettable_embedded_font_with_warning_and_keeps_project() {
        let font_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        let mut zero_glyf = std::fs::read(&font_path).expect("read bundled test font");
        let num_tables = u16::from_be_bytes([zero_glyf[4], zero_glyf[5]]) as usize;
        let mut patched = false;
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            if &zero_glyf[o..o + 4] == b"glyf" {
                zero_glyf[o + 12..o + 16].copy_from_slice(&0u32.to_be_bytes());
                patched = true;
                break;
            }
        }
        assert!(patched, "expected glyf table in bundled test font");

        let work = Work {
            metadata: WorkMetadata {
                title: "Recoverable Archive".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Important user prose that must stay recoverable.".into(),
                )])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project
            .custom_fonts
            .insert("BrokenFont.ttf", "font/ttf", zero_glyf);

        let archive_bytes = export_project_archive(&project).expect("export archive with bad font");
        let restored = import_project_archive(&archive_bytes)
            .expect("archive with one unsubsettable embedded font must still open cleanly");
        assert!(
            restored.custom_fonts.is_empty(),
            "unsubsettable embedded font must be dropped on load"
        );
        let rw = restored.work().expect("literary work");
        assert!(
            rw.import_warnings
                .iter()
                .any(|w| w.contains("BrokenFont.ttf")
                    && w.contains("skipped unreadable embedded font")),
            "expected clear warning about dropped font, got: {:?}",
            rw.import_warnings
        );
        assert!(
            rw.structured_import_warnings
                .iter()
                .any(|w| w.message.contains("BrokenFont.ttf")),
            "expected structured warning about dropped font, got: {:?}",
            rw.structured_import_warnings
        );

        // Session-level load must also succeed cleanly and surface the warning in StructureReport.
        let mut session = crate::session::QuireSession::new();
        let report = session
            .load_project_archive(&archive_bytes)
            .expect("session load_project_archive must recover project");
        assert_eq!(report.title, "Recoverable Archive");
        assert!(
            report
                .import_warnings
                .iter()
                .any(|w| w.contains("BrokenFont.ttf")),
            "StructureReport must carry the dropped-font warning: {:?}",
            report.import_warnings
        );

        // Hard container/TTC bomb guard must STILL reject the archive.
        let mut bomb_project = Project::from_work(Work {
            metadata: WorkMetadata {
                title: "TTC Bomb".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        });
        let mut ttc_bomb = Vec::new();
        ttc_bomb.extend_from_slice(b"ttcf");
        ttc_bomb.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc_bomb.extend_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
        bomb_project
            .custom_fonts
            .insert("Bomb.ttc", "font/collection", ttc_bomb);
        let bomb_zip = export_project_archive(&bomb_project).expect("export bomb archive");
        assert!(
            import_project_archive(&bomb_zip).is_err(),
            "TTC container bomb must remain a hard archive error"
        );
    }

    /// Rewrites `project.json` inside an exported archive, keeping every other entry.
    fn with_manifest_bytes(zip_bytes: &[u8], manifest: &[u8]) -> Vec<u8> {
        use std::io::{Cursor, Read, Write};

        let mut src = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..src.len() {
            let mut entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == "project.json" {
                bytes = manifest.to_vec();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(&bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    fn with_manifest(zip_bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut src = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_reader(src.by_name("project.json").unwrap()).unwrap();
        edit(&mut manifest);
        with_manifest_bytes(zip_bytes, &serde_json::to_vec(&manifest).unwrap())
    }

    /// A manifest that parses loads whatever version it declares. A manifest that fails to parse
    /// is reported as an unsupported version when its version is not this release or earlier, and
    /// as a bad manifest otherwise.
    #[test]
    fn manifest_parse_failures_name_a_newer_archive_version_and_readable_archives_load_as_before() {
        use super::ArchiveError;
        use crate::error::{ErrorCode, ErrorReason, SessionError};
        use crate::model::QUIRE_VERSION;

        let base = export_project_archive(&Project::from_work(Work {
            metadata: WorkMetadata {
                title: "Versions".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        }))
        .unwrap();
        let set_version = |v: &str| {
            let v = v.to_string();
            move |m: &mut serde_json::Value| m["version"] = serde_json::Value::String(v)
        };
        let next_year = format!("{}.01.01", QUIRE_VERSION[..4].parse::<u32>().unwrap() + 1);

        // Readable archives, including a later one whose manifest this release still parses.
        for version in ["2026.11.24", QUIRE_VERSION, next_year.as_str()] {
            let project = import_project_archive(&with_manifest(&base, set_version(version)))
                .unwrap_or_else(|e| panic!("{version} must load: {e}"));
            assert_eq!(project.version, version);
        }

        let unknown_field = |m: &mut serde_json::Value| {
            m["spreads"] = serde_json::json!({ "facing": true });
        };
        let unknown_format = |m: &mut serde_json::Value| {
            m["volumes"][0]["imposition"]["format"] = "duodecimo".into();
        };
        let edits: [&dyn Fn(&mut serde_json::Value); 2] = [&unknown_field, &unknown_format];

        let next_hotfix = format!("{QUIRE_VERSION}.2");
        for version in [next_hotfix.as_str(), next_year.as_str(), "2040.12.31"] {
            for edit in edits {
                let zip = with_manifest(&base, |m| {
                    set_version(version)(m);
                    edit(m);
                });
                let err = import_project_archive(&zip).unwrap_err();
                match &err {
                    ArchiveError::UnsupportedFutureVersion {
                        found, supported, ..
                    } => {
                        assert_eq!(found, version);
                        assert_eq!(supported, QUIRE_VERSION);
                    }
                    other => panic!("{version}: expected UnsupportedFutureVersion, got {other:?}"),
                }
                assert_eq!(err.reason(), Some(ErrorReason::UnsupportedVersion));
                assert!(
                    std::error::Error::source(&err).is_some(),
                    "the parse error stays attached as the cause"
                );
                let structured = SessionError::from(err).to_structured();
                assert_eq!(structured.code, ErrorCode::ArchiveFailed);
                assert_eq!(structured.reason, Some(ErrorReason::UnsupportedVersion));
                assert!(
                    structured.message.contains(version),
                    "{}",
                    structured.message
                );
            }
        }

        // The same damage under a readable version, non-CalVer string, or no usable version is a
        // bad manifest.
        let bad_manifests: Vec<Vec<u8>> = vec![
            with_manifest(&base, |m| {
                set_version("2026.11.24")(m);
                unknown_field(m);
            }),
            with_manifest(&base, |m| {
                set_version(QUIRE_VERSION)(m);
                unknown_format(m);
            }),
            with_manifest(&base, |m| {
                set_version("")(m);
                unknown_field(m);
            }),
            with_manifest(&base, |m| {
                set_version("abc\n\x1b[31m")(m);
                unknown_field(m);
            }),
            with_manifest(&base, |m| {
                set_version("2.0")(m);
                unknown_format(m);
            }),
            with_manifest(&base, |m| {
                m.as_object_mut().unwrap().remove("version");
                unknown_field(m);
            }),
            with_manifest(&base, |m| {
                m["version"] = serde_json::json!(2);
                unknown_format(m);
            }),
            with_manifest_bytes(&base, br#"{"version":"2.0","work":"#),
            with_manifest_bytes(&base, b"not json"),
        ];
        for (idx, zip) in bad_manifests.iter().enumerate() {
            let err = import_project_archive(zip).unwrap_err();
            assert!(
                matches!(err, ArchiveError::Json(_)),
                "case {idx}: expected Json, got {err:?}"
            );
            assert_eq!(err.reason(), Some(ErrorReason::BadManifest), "case {idx}");
        }
    }

    /// A stored page is checked before it is fitted to its sheet: a damaged margin anchor or
    /// sheet is refused with the field it names, and never reaches the margin carry.
    #[test]
    fn a_damaged_margin_anchor_or_sheet_is_refused_by_name_before_the_page_is_fitted() {
        use super::ArchiveError;
        use crate::error::{RoomShortfall, SpecError};

        let base = export_project_archive(&Project::from_work(Work {
            metadata: WorkMetadata {
                title: "Damaged page".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        }))
        .unwrap();
        let anchor = |inner: f64, outer: f64, page_width: f64| {
            serde_json::json!({
                "inner_mm": inner,
                "outer_mm": outer,
                "top_mm": 16.0,
                "bottom_mm": 18.0,
                "page_width_mm": page_width,
                "page_height_mm": 210.0,
            })
        };
        let range_cases = [
            (
                "margin_anchor.inner_mm",
                with_manifest(&base, |m| {
                    m["volumes"][0]["layout"]["margin_anchor"] = anchor(-1e16, 1e16 + 250.0, 148.5);
                }),
            ),
            (
                "margin_anchor.outer_mm",
                with_manifest(&base, |m| {
                    m["volumes"][0]["layout"]["margin_anchor"] = anchor(10.0, 1e16, 148.5);
                }),
            ),
            (
                "margin_anchor.page_width_mm",
                with_manifest(&base, |m| {
                    m["volumes"][0]["layout"]["margin_anchor"] = anchor(10.0, 10.0, 0.001);
                }),
            ),
            (
                "sheet_width_mm",
                with_manifest(&base, |m| {
                    m["volumes"][0]["imposition"]["sheet_width_mm"] = (-297.0).into();
                }),
            ),
            (
                "sheet_height_mm",
                with_manifest(&base, |m| {
                    m["volumes"][0]["imposition"]["sheet_height_mm"] = 0.0.into();
                }),
            ),
        ];
        let too_wide = with_manifest(&base, |m| {
            m["volumes"][0]["layout"]["margin_anchor"] = anchor(70.0, 70.0, 148.5);
        });
        // A regression that loops in the margin carry fails here instead of hanging the suite.
        let load = |zip: Vec<u8>| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || tx.send(import_project_archive(&zip).map(drop)));
            rx.recv_timeout(std::time::Duration::from_secs(20))
                .expect("loading a damaged archive must finish")
        };
        for (field, zip) in range_cases {
            match load(zip) {
                Err(ArchiveError::InvalidProject(SpecError::Range(range))) => {
                    assert_eq!(range.field, field);
                }
                other => panic!("{field}: expected a Range refusal, got {other:?}"),
            }
        }
        match load(too_wide) {
            Err(ArchiveError::InvalidProject(SpecError::Room(RoomShortfall::Margins {
                fields,
                ..
            }))) => assert_eq!(
                fields,
                [
                    "margin_anchor.inner_mm",
                    "margin_anchor.outer_mm",
                    "margin_anchor.page_width_mm"
                ]
            ),
            other => panic!("expected the anchor's margins to be refused, got {other:?}"),
        }
    }

    fn legacy_pdf_project(source_direction: Option<PageDirection>) -> Project {
        use crate::model::PdfSourceInfo;

        let pdf_bytes = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Count 1/Kids[3 0 R]>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 420 595]>>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000052 00000 n \n0000000101 00000 n \ntrailer<</Size 4/Root 1 0 R>>\nstartxref\n169\n%%EOF\n".to_vec();
        Project::from_pdf(
            "Legacy PDF".into(),
            Vec::new(),
            source_direction,
            Vec::new(),
            PdfSourceInfo {
                page_count: 1,
                page_width_mm: 148.2,
                page_height_mm: 209.9,
                max_page_width_mm: Some(148.2),
                max_page_height_mm: Some(209.9),
                mixed_page_sizes: false,
                page_sizes_mm: Default::default(),
            },
            pdf_bytes,
        )
    }

    #[test]
    fn reopened_pdf_spreads_follow_sheet_binding_and_preserve_source_direction() {
        for (source, binding) in [
            (PageDirection::Ltr, PageDirection::Rtl),
            (PageDirection::Rtl, PageDirection::Ltr),
        ] {
            let mut project = legacy_pdf_project(Some(source));
            project.volumes[0].imposition.page_direction = binding;
            let archive = export_project_archive(&project).unwrap();
            let loaded = import_project_archive(&archive).unwrap();

            assert_eq!(loaded.source.source_page_direction(), Some(source));
            assert_eq!(loaded.volumes[0].imposition.page_direction, binding);
            assert_eq!(loaded.volumes[0].layout.page_direction, binding);
        }
    }

    #[test]
    fn legacy_text_only_pdf_warnings_receive_typed_identity_at_archive_load_boundary() {
        use crate::diagnostics::{WarningCode, WarningDetail};

        let project = legacy_pdf_project(None);
        let base_zip = export_project_archive(&project).unwrap();
        let legacy_zip = with_manifest(&base_zip, |m| {
            m["work"]["import_warnings"] = serde_json::json!([
                "source PDF appears damaged or truncated: missing %%EOF marker and 2 page(s) reference missing content objects (those pages will render blank)",
                "source PDF page 4 contained 1 undecodable content stream(s) that were skipped",
                "source PDF contains mixed page sizes (148.0–210.0 × 210.0–297.0 mm); each page will be scaled/placed individually inside its sheet cell",
                "skipped unreadable embedded font 'Bad.ttf': invalid glyf",
                "custom legacy advisory note"
            ]);
            m["work"]
                .as_object_mut()
                .unwrap()
                .remove("structured_import_warnings");
        });

        let loaded = import_project_archive(&legacy_zip).expect("legacy PDF archive loads");
        let crate::model::ProjectSource::PreTypesetPdf(pdf) = loaded.source else {
            panic!("expected PDF project");
        };
        assert_eq!(pdf.import_warnings.len(), 5);
        assert_eq!(pdf.import_warnings[0].code, WarningCode::SourcePdfDamaged);
        assert_eq!(
            pdf.import_warnings[0].detail,
            Some(WarningDetail::SourcePdfDamaged {
                page: None,
                missing_pages: Some(2),
            })
        );
        assert_eq!(pdf.import_warnings[1].code, WarningCode::SourcePdfDamaged);
        assert_eq!(
            pdf.import_warnings[1].detail,
            Some(WarningDetail::SourcePdfDamaged {
                page: Some(4),
                missing_pages: None,
            })
        );
        assert_eq!(pdf.import_warnings[2].code, WarningCode::MixedPageSizes);
        assert_eq!(pdf.import_warnings[3].code, WarningCode::DroppedContent);
        assert_eq!(pdf.import_warnings[4].code, WarningCode::General);
    }

    #[test]
    fn archive_structural_metadata_roundtrips_and_omits_empty_fields() {
        use std::collections::{BTreeMap, BTreeSet};
        use std::io::{Cursor, Read};

        use super::{export_project_archive_with_metadata, import_project_archive_with_metadata};
        use crate::model::ChapterExclusions;

        let work = Work {
            metadata: WorkMetadata {
                title: "Metadata Roundtrip".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![
                        Block::paragraph(vec![Inline::Text("First.".into())]),
                        Block::heading(2, vec![Inline::Text("Epilogue".into())]),
                        Block::paragraph(vec![Inline::Text("After.".into())]),
                    ],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Ch 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Second.".into())])],
                    children: Vec::new(),
                },
            ],
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project.volumes[0].node_ids = vec![NodeId(1)];

        // Empty metadata must omit the optional JSON keys for backward compatibility.
        let empty_zip = export_project_archive(&project).unwrap();
        {
            let mut reader = zip::ZipArchive::new(Cursor::new(&empty_zip)).unwrap();
            let mut manifest = String::new();
            reader
                .by_name("project.json")
                .unwrap()
                .read_to_string(&mut manifest)
                .unwrap();
            assert!(!manifest.contains("excluded_node_ids"));
            assert!(!manifest.contains("excluded_chapter_anchors"));
        }

        let mut excluded = ChapterExclusions {
            ids: BTreeSet::from([NodeId(2), NodeId(1), NodeId(99)]),
            anchors: BTreeMap::new(),
        };
        let zip_bytes = export_project_archive_with_metadata(
            &project,
            &project.custom_assets,
            &project.custom_fonts,
            &excluded,
        )
        .unwrap();
        let restored = import_project_archive_with_metadata(&zip_bytes).unwrap();
        assert_eq!(restored.exclusions.ids, BTreeSet::from([NodeId(2)]));
        assert!(restored.exclusions.anchors.is_empty());

        // Only a deliberately excluded node may reference a surviving printed chapter.
        for (anchor, valid) in [(1, true), (2, false), (99, false)] {
            excluded.anchors = BTreeMap::from([
                (NodeId(2), NodeId(anchor)),
                (NodeId(1), NodeId(1)),
                (NodeId(99), NodeId(1)),
            ]);
            let bytes = export_project_archive_with_metadata(
                &project,
                &project.custom_assets,
                &project.custom_fonts,
                &excluded,
            )
            .unwrap();
            let saved = import_project_archive_with_metadata(&bytes).unwrap();
            assert_eq!(saved.exclusions.anchors.len(), usize::from(valid));
            assert_eq!(
                saved.exclusions.anchors.get(&NodeId(2)),
                valid.then_some(&NodeId(1))
            );
        }
    }

    #[test]
    fn edit_capacity_with_cached_work_bytes_matches_full_manifest_serialization_exactly() {
        use std::collections::{BTreeMap, BTreeSet};

        use super::EditCapacity;
        use crate::model::ChapterExclusions;

        let work = Work {
            metadata: WorkMetadata {
                title: "Cached Work Bytes".into(),
                authors: vec!["Binder".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "First paragraph with \"quotes\" and \\backslashes\\.".into(),
                )])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let project = Project::from_work(work);
        let exclusions = ChapterExclusions {
            ids: BTreeSet::from([NodeId(1)]),
            anchors: BTreeMap::new(),
        };
        let direct = EditCapacity::project(
            &project,
            &project.volumes,
            &project.custom_assets,
            &project.custom_fonts,
            &exclusions,
            1234,
        );
        let (cold, work_bytes) = EditCapacity::project_with_work_bytes(
            &project,
            &project.volumes,
            &project.custom_assets,
            &project.custom_fonts,
            &exclusions,
            1234,
            None,
        );
        assert!(work_bytes.is_some());
        let (warm, work_bytes_2) = EditCapacity::project_with_work_bytes(
            &project,
            &project.volumes,
            &project.custom_assets,
            &project.custom_fonts,
            &exclusions,
            1234,
            work_bytes,
        );
        assert_eq!(work_bytes, work_bytes_2);
        assert_eq!(direct.manifest_left, cold.manifest_left);
        assert_eq!(direct.archive_left, cold.archive_left);
        assert_eq!(direct.manifest_left, warm.manifest_left);
        assert_eq!(direct.archive_left, warm.archive_left);
    }

    #[test]
    fn encoded_asset_key_len_matches_encode_asset_key_for_ascii_and_unicode() {
        use super::encoded_asset_key_len;

        let cjk_250 = "葉".repeat(250);
        let samples = [
            "",
            "empty",
            "%empty",
            "images/plate-01_final.png",
            "OEBPS/Images/café 100% (copy).jpg",
            cjk_250.as_str(),
        ];
        for raw in samples {
            let id = AssetId(raw.to_string());
            assert_eq!(
                encoded_asset_key_len(&id),
                encode_asset_key(&id).len(),
                "length mismatch for asset id {raw:?}"
            );
        }
    }

    #[test]
    fn archive_export_container_roundtrip_invariant_with_long_non_ascii_asset_keys() {
        use std::io::Cursor;

        use super::{
            ArchiveError, EditCapacity, estimate_zip_framing_bytes,
            export_project_archive_to_writer_with_limit,
        };
        use crate::model::ChapterExclusions;

        // 1,000 illustrated assets with 250-char non-ASCII IDs (~2,250-byte percent-encoded keys),
        // exercising ~4.7 MiB of raw ZIP framing above the uncompressed payload.
        let mut assets = AssetStore::default();
        let prefix = "葉".repeat(245);
        for i in 0..1_000usize {
            let id = format!("{prefix}{i:05}");
            assets.insert(id, "image/png", vec![0x89, b'P', b'N', b'G', 0, 1, 2, 3]);
        }
        let work = Work {
            metadata: WorkMetadata {
                title: "Long Non-ASCII Keys".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Illustrated.".into())])],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let project = Project::from_work(work);
        let exclusions = ChapterExclusions::default();

        // Standard export succeeds, stays strictly below both our framing upper bound and the
        // active runtime container admission limit, and round-trips through import.
        let mut out = Cursor::new(Vec::new());
        export_project_archive_to_writer_with_limit(
            &project,
            &project.custom_assets,
            &project.custom_fonts,
            &exclusions,
            &mut out,
            crate::policy::runtime_max_archive_total_bytes(),
        )
        .expect("1,000 long non-ASCII keys must export within container slack");
        let zip_bytes = out.into_inner();
        let framing_upper = estimate_zip_framing_bytes(
            false,
            project.work().unwrap(),
            &project.custom_assets,
            &project.custom_fonts,
            false,
        );
        assert!(
            zip_bytes.len() <= crate::policy::runtime_max_archive_container_bytes(),
            "exported archive ({}) exceeded runtime container limit ({})",
            zip_bytes.len(),
            crate::policy::runtime_max_archive_container_bytes()
        );
        assert!(
            zip_bytes.len() > 4 * 1024 * 1024,
            "fixture must exercise multi-MiB ZIP framing (got {} bytes)",
            zip_bytes.len()
        );
        assert!(
            framing_upper < crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES,
            "1,000 long CJK keys framing ({framing_upper}) should fit inside 32 MiB slack"
        );
        let reopened = import_project_archive(&zip_bytes).expect("exported archive must reopen");
        assert_eq!(reopened.work().unwrap().assets.items.len(), 1_000);

        // Adversarial container-ceiling invariant: construct a book whose ZIP framing alone
        // exceeds `ARCHIVE_CONTAINER_OVERHEAD_BYTES` (8,500 x 250-char CJK keys ~= 39 MiB framing)
        // and set `tight_total` right above the uncompressed payload so uncompressed fits while
        // container bytes exceed `tight_total + ARCHIVE_CONTAINER_OVERHEAD_BYTES`.
        let mut huge_keys = AssetStore::default();
        for i in 0..8_500usize {
            let id = format!("{prefix}{i:05}");
            huge_keys.insert(id, "application/octet-stream", vec![1u8; 4]);
        }
        let huge_work = Work {
            metadata: WorkMetadata {
                title: "Extreme Framing".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Text.".into())])],
                children: Vec::new(),
            }],
            assets: huge_keys,
            ..Default::default()
        };
        let huge_proj = Project::from_work(huge_work);
        let huge_framing = estimate_zip_framing_bytes(
            false,
            huge_proj.work().unwrap(),
            &huge_proj.custom_assets,
            &huge_proj.custom_fonts,
            false,
        );
        assert!(
            huge_framing > crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES,
            "fixture framing ({huge_framing}) must exceed ARCHIVE_CONTAINER_OVERHEAD_BYTES"
        );
        let (base_cap, _) = EditCapacity::project_with_work_bytes_and_limit(
            &huge_proj,
            &huge_proj.volumes,
            &huge_proj.custom_assets,
            &huge_proj.custom_fonts,
            &exclusions,
            0,
            None,
            crate::policy::MAX_ARCHIVE_TOTAL_BYTES,
        );
        let uncompressed_plus_excess =
            (crate::policy::MAX_ARCHIVE_TOTAL_BYTES as i64 - base_cap.archive_left) as usize;
        let framing_excess = huge_framing - crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES;
        let uncompressed_exact = uncompressed_plus_excess.saturating_sub(framing_excess);
        let tight_total = uncompressed_exact + 1024;
        let expected_container_limit =
            tight_total + crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES;
        let mut sink = Cursor::new(Vec::new());
        let err = export_project_archive_to_writer_with_limit(
            &huge_proj,
            &huge_proj.custom_assets,
            &huge_proj.custom_fonts,
            &exclusions,
            &mut sink,
            tight_total,
        )
        .expect_err(
            "exporter must refuse archives whose container size exceeds the admission bound",
        );
        assert!(
            matches!(err, ArchiveError::SizeLimitExceeded(lim) if lim == expected_container_limit),
            "expected container SizeLimitExceeded({expected_container_limit}), got {err:?}"
        );
        assert!(
            sink.into_inner().is_empty(),
            "container pre-check must fail before writing any bytes to destination"
        );

        // EditCapacity agrees with the framing excess above ARCHIVE_CONTAINER_OVERHEAD_BYTES.
        let (cap, _) = EditCapacity::project_with_work_bytes_and_limit(
            &huge_proj,
            &huge_proj.volumes,
            &huge_proj.custom_assets,
            &huge_proj.custom_fonts,
            &exclusions,
            0,
            None,
            tight_total,
        );
        assert!(
            cap.archive_left < 0,
            "EditCapacity must account for ZIP framing exceeding ARCHIVE_CONTAINER_OVERHEAD_BYTES"
        );
    }

    #[test]
    fn edit_capacity_accepts_manifest_growth_only_when_export_stays_within_container_bound() {
        use std::io::Cursor;

        use super::{EditCapacity, export_project_archive_to_writer_with_limit};
        use crate::model::ChapterExclusions;

        // Build a book with 8,500 long CJK keys so ZIP framing exceeds the 32 MiB slack.
        let mut assets = AssetStore::default();
        let prefix = "葉".repeat(245);
        for i in 0..8_500usize {
            let id = format!("{prefix}{i:05}");
            assets.insert(id, "application/octet-stream", vec![1u8; 4]);
        }
        let make_project = |extra_chars: usize| {
            let text = "a".repeat(extra_chars);
            let work = Work {
                metadata: WorkMetadata {
                    title: "Boundary Growth".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Ch".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(text)])],
                    children: Vec::new(),
                }],
                assets: assets.clone(),
                ..Default::default()
            };
            Project::from_work(work)
        };

        let exclusions = ChapterExclusions::default();
        let base_proj = make_project(0);
        let (probe_cap, _) = EditCapacity::project_with_work_bytes_and_limit(
            &base_proj,
            &base_proj.volumes,
            &base_proj.custom_assets,
            &base_proj.custom_fonts,
            &exclusions,
            0,
            None,
            crate::policy::MAX_ARCHIVE_TOTAL_BYTES,
        );
        let used =
            (crate::policy::MAX_ARCHIVE_TOTAL_BYTES as i64 - probe_cap.archive_left) as usize;

        // Place total_limit so exactly 65,536 bytes of manifest growth fit inside EditCapacity.
        for growth in [4_096usize, 32_768, 65_536] {
            let exact_limit = used + growth;
            let (cap_before, _) = EditCapacity::project_with_work_bytes_and_limit(
                &base_proj,
                &base_proj.volumes,
                &base_proj.custom_assets,
                &base_proj.custom_fonts,
                &exclusions,
                0,
                None,
                exact_limit,
            );
            assert_eq!(cap_before.archive_left, growth as i64);
            cap_before
                .after(growth as i64)
                .expect("exact-fit manifest growth must be accepted by EditCapacity");

            let grown_proj = make_project(growth);
            let mut out = Cursor::new(Vec::new());
            export_project_archive_to_writer_with_limit(
                &grown_proj,
                &grown_proj.custom_assets,
                &grown_proj.custom_fonts,
                &exclusions,
                &mut out,
                exact_limit,
            )
            .expect("every edit accepted by EditCapacity must succeed on archive export");
            assert!(
                out.into_inner().len()
                    <= exact_limit + crate::policy::ARCHIVE_CONTAINER_OVERHEAD_BYTES
            );

            // One extra byte above EditCapacity's remaining budget is refused by BOTH
            // export AND container admission (`check_project_container_fit`).
            assert!(cap_before.after(growth as i64 + 1).is_err());
            let over_proj = make_project(growth + 1);
            assert!(
                super::check_project_container_fit(
                    &over_proj,
                    &over_proj.custom_assets,
                    &over_proj.custom_fonts,
                    &exclusions,
                    0,
                    exact_limit,
                )
                .is_err(),
                "admission must reject any project whose export would fail the container bound"
            );
            super::check_project_container_fit(
                &grown_proj,
                &grown_proj.custom_assets,
                &grown_proj.custom_fonts,
                &exclusions,
                0,
                exact_limit,
            )
            .expect("exact-fit project must pass container admission");
            let mut over_out = Cursor::new(Vec::new());
            assert!(
                export_project_archive_to_writer_with_limit(
                    &over_proj,
                    &over_proj.custom_assets,
                    &over_proj.custom_fonts,
                    &exclusions,
                    &mut over_out,
                    exact_limit,
                )
                .is_err()
            );
        }
    }

    #[test]
    fn manifest_upper_bound_covers_all_work_variants_and_escapes() {
        use crate::model::{
            ChapterExclusions, ImageSpec, OrderedListStyle, SourceFormat, SourceWritingMode,
            TextAlign,
        };

        let tricky = "quote \" slash \\ ctrl \u{0000}\u{0007}\u{001f}\n\t\r CJK 日本語 📚";
        let mut work = Work::default();
        work.metadata.title = tricky.to_owned();
        work.metadata.authors = vec![tricky.to_owned()];
        work.metadata.language = Some("ja".to_owned());
        work.metadata.identifier = Some("urn:uuid:test".to_owned());
        work.source_format = Some(SourceFormat::Epub);
        work.source_page_direction = Some(PageDirection::Rtl);
        work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
        work.detected_language = Some("ja".to_owned());
        work.import_warnings = vec![tricky.to_owned()];
        work.next_node_id = Some(99);
        let img_id = work
            .assets
            .insert("img/\"\\a.png", "image/png", vec![1u8; 8]);
        work.assets.cover = Some(img_id.clone());
        work.replaced_asset_ids.insert(img_id.clone());
        work.replaced_asset_source_hashes
            .insert(img_id.clone(), "0".repeat(64));

        let rich_inlines = vec![
            Inline::Text(tricky.to_owned()),
            Inline::Superscript(tricky.to_owned()),
            Inline::Subscript(tricky.to_owned()),
            Inline::Ruby {
                base: tricky.to_owned(),
                annotation: tricky.to_owned(),
            },
            Inline::Emphasis(vec![Inline::Strong(vec![Inline::Footnote(vec![
                Inline::Text(tricky.to_owned()),
                Inline::LineBreak,
            ])])]),
        ];
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::FrontMatter,
            title: tricky.to_owned(),
            blocks: vec![
                Block::Paragraph {
                    content: rich_inlines.clone(),
                    align: Some(TextAlign::Right),
                },
                Block::Heading {
                    level: 3,
                    content: rich_inlines.clone(),
                    align: Some(TextAlign::Center),
                },
                Block::SceneBreak,
                Block::BlockQuote(vec![Block::Paragraph {
                    content: rich_inlines.clone(),
                    align: None,
                }]),
                Block::List {
                    ordered: true,
                    items: vec![rich_inlines.clone(), vec![Inline::Text("item".into())]],
                    start: Some(12),
                    list_style: Some(OrderedListStyle::LowerRoman),
                },
                Block::Table {
                    headers: vec![rich_inlines.clone()],
                    rows: vec![vec![rich_inlines.clone()]],
                },
                Block::Image {
                    asset_id: img_id.clone(),
                    alt: tricky.to_owned(),
                    caption: Some(tricky.to_owned()),
                },
                Block::Preformatted {
                    content: rich_inlines,
                    language: Some("rust".to_owned()),
                },
            ],
            children: vec![LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Child".into(),
                blocks: vec![],
                children: vec![],
            }],
        }];

        let mut proj = Project::from_work(work);
        proj.image_overrides.insert(
            img_id,
            ImageSpec {
                caption_override: Some(tricky.to_owned()),
                ..Default::default()
            },
        );
        proj.custom_assets
            .insert("divider.png", "image/png", vec![2u8; 8]);
        proj.custom_fonts.insert(
            "~sys2-tricky\"\\name.ttf",
            "application/octet-stream",
            vec![3u8; 8],
        );
        let mut exclusions = ChapterExclusions::default();
        exclusions.ids.insert(NodeId(2));
        exclusions.anchors.insert(NodeId(2), NodeId(1));

        let exact_manifest = super::json_bytes(&super::ExportManifest::new(
            &proj,
            proj.work().unwrap(),
            &proj.custom_assets,
            &proj.custom_fonts,
            &exclusions,
        )) as usize;
        for scan_escapes in [false, true] {
            let bound_with_fonts = super::estimate_project_manifest_upper_bound(
                &proj,
                &proj.custom_assets,
                &proj.custom_fonts,
                0,
                &exclusions,
                scan_escapes,
            );
            assert!(
                bound_with_fonts >= exact_manifest,
                "manifest upper bound (scan_escapes={scan_escapes}, {bound_with_fonts}) must never underestimate exact JSON ({exact_manifest})"
            );

            let extra_fonts = super::estimate_candidate_fonts_manifest_upper_bound(
                proj.custom_fonts
                    .items
                    .iter()
                    .map(|(id, asset)| (id.0.as_str(), asset.mime.as_str())),
                scan_escapes,
            );
            let empty_fonts = AssetStore::default();
            let bound_candidate_fonts = super::estimate_project_manifest_upper_bound(
                &proj,
                &proj.custom_assets,
                &empty_fonts,
                extra_fonts,
                &exclusions,
                scan_escapes,
            );
            assert!(
                bound_candidate_fonts >= exact_manifest,
                "candidate-font manifest upper bound (scan_escapes={scan_escapes}, {bound_candidate_fonts}) must never underestimate exact JSON ({exact_manifest})"
            );
        }
    }

    #[test]
    fn container_admission_enforces_independent_manifest_entry_limit() {
        use super::{ArchiveError, MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES};
        use crate::model::ChapterExclusions;

        let make_proj = |pad_len: usize| {
            let mut work = Work::default();
            work.metadata.title = "Manifest Cap".into();
            work.assets.insert("tiny.png", "image/png", vec![0u8; 4096]);
            work.tree = vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("a".repeat(pad_len))])],
                children: vec![],
            }];
            Project::from_work(work)
        };
        let exclusions = ChapterExclusions::default();
        let base = make_proj(0);
        let base_manifest = super::json_bytes(&super::ExportManifest::new(
            &base,
            base.work().unwrap(),
            &base.custom_assets,
            &base.custom_fonts,
            &exclusions,
        )) as usize;
        let exact_pad = MAX_ARCHIVE_ENTRY_BYTES - base_manifest;

        let exact = make_proj(exact_pad);
        super::check_project_container_fit(
            &exact,
            &exact.custom_assets,
            &exact.custom_fonts,
            &exclusions,
            0,
            MAX_ARCHIVE_TOTAL_BYTES,
        )
        .expect("exact 64 MiB manifest with tiny assets must be admitted");

        let over = make_proj(exact_pad + 1);
        let err = super::check_project_container_fit(
            &over,
            &over.custom_assets,
            &over.custom_fonts,
            &exclusions,
            0,
            MAX_ARCHIVE_TOTAL_BYTES,
        )
        .expect_err("64 MiB + 1 manifest must be refused even when total binary size is tiny");
        assert!(matches!(
            err,
            ArchiveError::SizeLimitExceeded(MAX_ARCHIVE_ENTRY_BYTES)
        ));
    }
}
