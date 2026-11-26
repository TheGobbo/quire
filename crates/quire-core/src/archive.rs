use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use serde::Serialize;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::model::{
    AssetId, AssetStore, ImageSpec, PdfSourceInfo, PhysicalBook, Project, SourceKind, Work,
};

/// Per-entry decompressed byte limit for manifest and asset entries in `.quire` archives (64 MiB).
pub const MAX_ARCHIVE_ENTRY_BYTES: usize = 64 * 1024 * 1024;
/// Dedicated byte limit for `source.pdf` inside a PDF `.quire` archive (128 MiB, matching upload cap).
pub const MAX_ARCHIVE_SOURCE_PDF_BYTES: usize = crate::impose::MAX_SOURCE_PDF_BYTES;
/// Total decompressed byte budget across an entire `.quire` archive (256 MiB).
pub const MAX_ARCHIVE_TOTAL_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ArchiveError {
    #[error("zip archive error")]
    Zip(#[from] zip::result::ZipError),
    #[error("i/o error while accessing archive")]
    Io(#[from] std::io::Error),
    #[error("project manifest serialization error")]
    Json(#[from] serde_json::Error),
    #[error("missing project.json in archive")]
    MissingManifest,
    #[error("missing asset entry in archive")]
    MissingAsset,
    #[error("missing source.pdf in PDF project archive")]
    MissingSourcePdf,
    #[error("unsafe or disallowed archive entry path '{0}'")]
    InvalidEntryPath(String),
    #[error("archive exceeds decompressed size limit ({0} bytes)")]
    SizeLimitExceeded(usize),
}

fn is_epub_source(kind: &SourceKind) -> bool {
    *kind == SourceKind::Epub
}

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

/// Exports a complete `Project` (literary tree, physical splits, typography/imposition specs,
/// imported book assets, custom craft assets, and custom fonts) as a portable `.quire` ZIP archive.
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
    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);

    let json_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let bin_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let manifest_view = ExportManifest {
        version: &project.version,
        source_kind: project.source_kind,
        pdf_source: project.pdf_source.as_ref(),
        work: &project.work,
        volumes: &project.volumes,
        custom_assets,
        custom_fonts,
        image_overrides: &project.image_overrides,
    };
    let manifest = serde_json::to_vec_pretty(&manifest_view)?;
    writer.start_file("project.json", json_opts)?;
    writer.write_all(&manifest)?;

    if let Some(ref pdf_bytes) = project.source_pdf {
        if pdf_bytes.len() > MAX_ARCHIVE_SOURCE_PDF_BYTES {
            return Err(ArchiveError::SizeLimitExceeded(
                MAX_ARCHIVE_SOURCE_PDF_BYTES,
            ));
        }
        writer.start_file("source.pdf", bin_opts)?;
        writer.write_all(pdf_bytes)?;
    }

    for (id, asset) in &project.work.assets.items {
        let entry = format!("assets/{}", encode_asset_key(id));
        writer.start_file(entry, bin_opts)?;
        writer.write_all(&asset.bytes)?;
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

    let mut project: Project = serde_json::from_slice(&manifest_bytes)?;

    for (id, asset) in &mut project.work.assets.items {
        asset.bytes = read_archive_asset(&mut archive, "assets", id, &mut remaining_total)?;
    }

    for (id, asset) in &mut project.custom_assets.items {
        asset.bytes = read_archive_asset(&mut archive, "custom_assets", id, &mut remaining_total)?;
    }

    for (id, font) in &mut project.custom_fonts.items {
        font.bytes = read_archive_asset(&mut archive, "custom_fonts", id, &mut remaining_total)?;
    }

    if project.source_kind == SourceKind::Pdf {
        let pdf_bytes = match archive.by_name("source.pdf") {
            Ok(f) => read_bounded(f, MAX_ARCHIVE_SOURCE_PDF_BYTES, &mut remaining_total)?,
            Err(zip::result::ZipError::FileNotFound) => {
                return Err(ArchiveError::MissingSourcePdf);
            }
            Err(err) => return Err(ArchiveError::Zip(err)),
        };
        project.source_pdf = Some(pdf_bytes);
    }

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
    if out.is_empty() {
        out.push_str("empty");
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
