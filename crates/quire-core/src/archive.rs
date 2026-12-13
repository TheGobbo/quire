use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{ErrorReason, SpecError};
use crate::images::sanitize_mime_type;
use crate::model::{
    AssetId, AssetStore, ImageSpec, MAX_SOURCE_PDF_BYTES, PdfProject, PdfSourceInfo, PhysicalBook,
    Project, ProjectSource, QUIRE_VERSION, SourceKind, Work, WorkMetadata,
    is_future_archive_version,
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
    #[error("invalid embedded PDF: {0}")]
    InvalidPdf(String),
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
            Self::InvalidPdf(_) => ErrorReason::PdfInvalid,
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
}

/// The one manifest field read again when the strict parse fails, so an archive from a later
/// release reports its version rather than the field or variant this release does not know.
#[derive(Deserialize)]
struct ManifestVersionHeader {
    version: String,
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
    // Fast Deflate level 1 keeps archive exports snappy on large manifests while still compressing
    // repetitive JSON cleanly; binary assets/PDFs are stored uncompressed (`Stored`).
    let json_opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));
    let bin_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    // For PDF projects, materialize the lightweight compatibility Work shell only for project.json.
    let pdf_compat_work;
    let (work_ref, pdf_source_ref, source_pdf_bytes): (
        &Work,
        Option<&PdfSourceInfo>,
        Option<&[u8]>,
    ) = match &project.source {
        ProjectSource::Literary(work) => (work, None, None),
        ProjectSource::PreTypesetPdf(pdf) => {
            pdf_compat_work = Work {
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
            };
            (
                &pdf_compat_work,
                Some(&pdf.info),
                Some(pdf.bytes.as_slice()),
            )
        }
    };

    // Enforce tree depth before serializing so no archive can exceed `serde_json`'s recursion limit.
    if let ProjectSource::Literary(work) = &project.source {
        work.validate_tree_depth().map_err(SpecError::Structure)?;
    }

    let manifest_view = ExportManifest {
        version: &project.version,
        source_kind: project.source_kind(),
        pdf_source: pdf_source_ref,
        work: work_ref,
        volumes: &project.volumes,
        custom_assets,
        custom_fonts,
        image_overrides: &project.image_overrides,
    };
    let manifest = serde_json::to_vec(&manifest_view)?;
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
            .ok_or(ArchiveError::SizeLimitExceeded(MAX_ARCHIVE_TOTAL_BYTES))?;
        if total_uncompressed > MAX_ARCHIVE_TOTAL_BYTES {
            return Err(ArchiveError::SizeLimitExceeded(MAX_ARCHIVE_TOTAL_BYTES));
        }
        Ok(())
    };

    if let Some(pdf_bytes) = source_pdf_bytes {
        add_entry_bytes(pdf_bytes.len(), MAX_ARCHIVE_SOURCE_PDF_BYTES)?;
    }
    if let ProjectSource::Literary(work) = &project.source {
        for asset in work.assets.items.values() {
            add_entry_bytes(asset.bytes.len(), MAX_ARCHIVE_ENTRY_BYTES)?;
        }
    }
    for asset in custom_assets.items.values() {
        add_entry_bytes(asset.bytes.len(), MAX_ARCHIVE_ENTRY_BYTES)?;
    }
    for font in custom_fonts.items.values() {
        add_entry_bytes(font.bytes.len(), MAX_ARCHIVE_ENTRY_BYTES)?;
    }

    // Pre-size output buffer to avoid repeated reallocations on multi-megabyte PDF/image projects.
    let binary_bytes = total_uncompressed.saturating_sub(manifest.len());
    let estimated_zip_bytes = binary_bytes
        .saturating_add(manifest.len() / 2)
        .saturating_add(8192);
    let mut cursor = Cursor::new(Vec::with_capacity(estimated_zip_bytes));
    let mut writer = ZipWriter::new(&mut cursor);

    writer.start_file("project.json", json_opts)?;
    writer.write_all(&manifest)?;

    if let Some(pdf_bytes) = source_pdf_bytes {
        writer.start_file("source.pdf", bin_opts)?;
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

    writer.finish()?;
    Ok(cursor.into_inner())
}

/// Imports a portable `.quire` ZIP archive back into a lossless `Project`.
/// Rejects path-traversal or unexpected archive entries, enforces bounded decompression
/// budgets, and rejects archives missing declared asset or font blobs.
pub fn import_project_archive(bytes: &[u8]) -> Result<Project, ArchiveError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    validate_archive_entry_paths(&archive)?;
    let mut remaining_total = MAX_ARCHIVE_TOTAL_BYTES;

    let manifest_bytes = match archive.by_name("project.json") {
        Ok(f) => read_bounded(f, MAX_ARCHIVE_ENTRY_BYTES, &mut remaining_total)?,
        Err(zip::result::ZipError::FileNotFound) => return Err(ArchiveError::MissingManifest),
        Err(err) => return Err(ArchiveError::Zip(err)),
    };

    let mut manifest = parse_import_manifest(&manifest_bytes)?;
    manifest
        .work
        .validate_tree_depth()
        .map_err(SpecError::Structure)?;
    // Archives written before structured warnings stored only the message text.
    if manifest.work.structured_import_warnings.is_empty() {
        manifest.work.structured_import_warnings = manifest
            .work
            .import_warnings
            .iter()
            .map(|w| crate::diagnostics::StructuredWarning::general(w.clone()))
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
        // Keep the fast container/TTC bomb guard as a hard archive error (`R3A-03`), while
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
                Ok(f) => read_bounded(f, MAX_ARCHIVE_SOURCE_PDF_BYTES, &mut remaining_total)?,
                Err(zip::result::ZipError::FileNotFound) => {
                    return Err(ArchiveError::MissingSourcePdf);
                }
                Err(err) => return Err(ArchiveError::Zip(err)),
            };
            ProjectSource::PreTypesetPdf(PdfProject {
                title: manifest.work.metadata.title,
                authors: manifest.work.metadata.authors,
                info,
                source_page_direction: manifest.work.source_page_direction,
                import_warnings: manifest.work.structured_import_warnings,
                bytes: pdf_bytes,
            })
        }
    };

    let mut project = Project {
        version: manifest.version,
        source,
        volumes: manifest.volumes,
        custom_assets: manifest.custom_assets,
        custom_fonts: manifest.custom_fonts,
        image_overrides: manifest.image_overrides,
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
    project.prune_orphaned_occurrence_caption_overrides();
    Ok(project)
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

    match archive.by_name(&primary) {
        Ok(f) => return read_bounded(f, MAX_ARCHIVE_ENTRY_BYTES, remaining_total),
        Err(zip::result::ZipError::FileNotFound) => {}
        Err(err) => return Err(ArchiveError::Zip(err)),
    }

    if legacy != primary {
        match archive.by_name(&legacy) {
            Ok(f) => return read_bounded(f, MAX_ARCHIVE_ENTRY_BYTES, remaining_total),
            Err(zip::result::ZipError::FileNotFound) => {}
            Err(err) => return Err(ArchiveError::Zip(err)),
        }
    }

    Err(ArchiveError::MissingAsset)
}

fn read_bounded<R: Read>(
    reader: R,
    max_entry: usize,
    remaining_total: &mut usize,
) -> Result<Vec<u8>, ArchiveError> {
    let allowed = max_entry.min(*remaining_total);
    let mut out = Vec::new();
    let mut limited = reader.take(allowed.saturating_add(1) as u64);
    limited.read_to_end(&mut out)?;
    if out.len() > allowed {
        return Err(ArchiveError::SizeLimitExceeded(
            if max_entry <= *remaining_total {
                max_entry
            } else {
                MAX_ARCHIVE_TOTAL_BYTES
            },
        ));
    }
    *remaining_total = remaining_total.saturating_sub(out.len());
    Ok(out)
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
        AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
        WorkMetadata,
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
    fn r3a_03_archive_drops_unsubsettable_embedded_font_with_warning_and_keeps_project() {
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
}
