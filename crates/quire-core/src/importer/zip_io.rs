use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};

use base64::Engine as _;
use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

use crate::diagnostics::StructuredWarning;
use crate::images::{
    ImageIntrinsicDims, MAX_IMAGE_ASSET_BYTES, manuscript_image, sanitize_mime_essence,
    sanitize_mime_type,
};
use crate::importer::budget::{
    ImportWarningLog, MAX_IMPORT_PATH_BYTES, MAX_IMPORT_TEXT_BYTES, short_path,
};
use crate::importer::{ImportError, ImportStructureReason};

use crate::policy::{MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES};

/// Maximum number of ZIP central-directory entries accepted in a single archive.
pub use crate::policy::MAX_IMPORT_ZIP_ENTRIES;

/// Maximum trailing window scanned for a ZIP End-of-Central-Directory (EOCD) record
/// (`22`-byte fixed EOCD header + `65,535`-byte maximum ZIP comment).
const MAX_EOCD_SCAN_BYTES: usize = 22 + 65_535;

/// Classification of a ZIP container derived strictly from central-directory headers
/// (and an uncompressed stored `mimetype` entry when present) with zero payload decompression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipContainerKind {
    QuireArchive,
    Epub,
    Docx,
    OpenDocument,
    MarkdownBundle,
    OtherZip,
}

/// Pre-`ZipArchive` rejection returned by [`sniff_zip_container`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipSniffError {
    NotZip,
    TooManyEntries(u64),
    PathTooLong,
    Malformed,
}

/// Returns `true` when `bytes` begins with a ZIP local-file-header (`PK\x03\x04`) or
/// empty-archive EOCD (`PK\x05\x06`) signature.
pub fn has_zip_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && (&bytes[..4] == b"PK\x03\x04" || &bytes[..4] == b"PK\x05\x06")
}

/// Constant-memory ZIP EOCD + central-directory pre-check and container classifier.
///
/// Runs BEFORE `ZipArchive::new` so a spoofed 1,000,000-entry EOCD or oversized entry path is
/// rejected in O(1) memory, and disambiguates `.quire`, `.epub`, `.docx`, `.odt`, and generic
/// `.zip` containers with zero payload decompression.
pub fn sniff_zip_container(bytes: &[u8]) -> Result<ZipContainerKind, ZipSniffError> {
    if !has_zip_magic(bytes) {
        return Err(ZipSniffError::NotZip);
    }
    if bytes.len() < 22 {
        return Err(ZipSniffError::Malformed);
    }

    // Locate the last structurally valid End-of-Central-Directory record in the trailing window.
    // Tolerates trailing NUL/CRLF/padding bytes after the EOCD (matching `zip::ZipArchive`)
    // by requiring `eocd_end <= bytes.len()` and verifying the central directory bounds sit inside
    // `0..=eocd` (and start with `PK\x01\x02` when non-empty).
    let scan_start = bytes.len().saturating_sub(MAX_EOCD_SCAN_BYTES);
    let mut parsed_eocd: Option<(usize, u64, usize, usize)> = None;
    let mut i = bytes.len() - 22;
    loop {
        if bytes.get(i..i + 4) == Some(b"PK\x05\x06") {
            match parse_eocd_candidate(bytes, i) {
                Ok(Some(candidate)) => {
                    parsed_eocd = Some(candidate);
                    break;
                }
                Ok(None) => {}
                Err(err) => return Err(err),
            }
        }
        if i == scan_start {
            break;
        }
        i -= 1;
    }
    let (_eocd, _total_entries, mut pos, cd_end) = parsed_eocd.ok_or(ZipSniffError::Malformed)?;

    let mut has_project_json = false;
    let mut has_epub_container = false;
    let mut has_epub_mimetype = false;
    let mut has_odt_mimetype = false;
    let mut has_word_document = false;
    let mut has_content_types = false;
    let mut has_root_rels = false;
    let mut has_word_prefix = false;
    let mut has_non_word_ooxml_prefix = false;
    let mut has_combine_manifest = false;
    let mut has_manuscript_md = false;
    let mut root_md_count = 0usize;
    let mut has_non_bundle_file = false;
    let mut entry_count = 0usize;

    while pos < cd_end {
        let Some(hdr_end) = pos.checked_add(46) else {
            return Err(ZipSniffError::Malformed);
        };
        if hdr_end > cd_end || bytes.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err(ZipSniffError::Malformed);
        }
        entry_count += 1;
        if entry_count > MAX_IMPORT_ZIP_ENTRIES {
            return Err(ZipSniffError::TooManyEntries(entry_count as u64));
        }
        let compression_method = u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]);
        let comp_size = u32::from_le_bytes([
            bytes[pos + 20],
            bytes[pos + 21],
            bytes[pos + 22],
            bytes[pos + 23],
        ]);
        let uncomp_size = u32::from_le_bytes([
            bytes[pos + 24],
            bytes[pos + 25],
            bytes[pos + 26],
            bytes[pos + 27],
        ]);
        let name_len = usize::from(u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]));
        let extra_len = usize::from(u16::from_le_bytes([bytes[pos + 30], bytes[pos + 31]]));
        let comment_len = usize::from(u16::from_le_bytes([bytes[pos + 32], bytes[pos + 33]]));
        let local_header_offset = u32::from_le_bytes([
            bytes[pos + 42],
            bytes[pos + 43],
            bytes[pos + 44],
            bytes[pos + 45],
        ]);

        if name_len > MAX_IMPORT_PATH_BYTES {
            return Err(ZipSniffError::PathTooLong);
        }
        let name_end = hdr_end
            .checked_add(name_len)
            .ok_or(ZipSniffError::Malformed)?;
        let next_pos = name_end
            .checked_add(extra_len)
            .and_then(|n| n.checked_add(comment_len))
            .ok_or(ZipSniffError::Malformed)?;
        if next_pos > cd_end {
            return Err(ZipSniffError::Malformed);
        }

        let raw_name = &bytes[hdr_end..name_end];
        let name = strip_leading_slash_dot(raw_name);

        if cd_path_eq(name, b"project.json") {
            has_project_json = true;
        } else if cd_path_eq(name, b"META-INF/container.xml") {
            has_epub_container = true;
        } else if cd_path_eq(name, b"word/document.xml") {
            has_word_document = true;
        } else if cd_path_eq(name, b"[Content_Types].xml") {
            has_content_types = true;
        } else if cd_path_eq(name, b"_rels/.rels") {
            has_root_rels = true;
        } else if cd_path_eq(name, b"0000-manifest.json") {
            has_combine_manifest = true;
        } else if cd_path_eq(name, b"mimetype") {
            // Only inspect uncompressed Stored `mimetype` payload (strictly zero decompression).
            if compression_method == 0
                && comp_size == uncomp_size
                && comp_size <= 128
                && let Some(payload) =
                    read_stored_mimetype_payload(bytes, local_header_offset, comp_size)
            {
                if payload == b"application/epub+zip" {
                    has_epub_mimetype = true;
                } else if payload.starts_with(b"application/vnd.oasis.opendocument.") {
                    has_odt_mimetype = true;
                }
            }
        }
        if cd_path_starts_with(name, b"word/") {
            has_word_prefix = true;
        } else if cd_path_starts_with(name, b"xl/") || cd_path_starts_with(name, b"ppt/") {
            has_non_word_ooxml_prefix = true;
        }
        classify_md_bundle_cd_entry(
            name,
            &mut has_manuscript_md,
            &mut root_md_count,
            &mut has_non_bundle_file,
        );

        pos = next_pos;
    }

    if has_epub_container || has_epub_mimetype {
        Ok(ZipContainerKind::Epub)
    } else if has_word_document
        || (has_content_types && has_word_prefix)
        || (has_content_types
            && has_root_rels
            && !has_non_word_ooxml_prefix
            && zip_has_wordprocessingml_content_type(bytes))
    {
        Ok(ZipContainerKind::Docx)
    } else if has_project_json {
        Ok(ZipContainerKind::QuireArchive)
    } else if has_odt_mimetype {
        Ok(ZipContainerKind::OpenDocument)
    } else if !has_combine_manifest
        && (has_manuscript_md || (root_md_count == 1 && !has_non_bundle_file))
    {
        Ok(ZipContainerKind::MarkdownBundle)
    } else {
        Ok(ZipContainerKind::OtherZip)
    }
}

/// Bounded fallback check for valid OPC Word packages whose `officeDocument` part lives outside
/// `word/` (e.g. `custom/dir/main.xml` or root `document.xml`). Reads at most 256 KiB of
/// `[Content_Types].xml` only when `[Content_Types].xml` and `_rels/.rels` are both present.
fn zip_has_wordprocessingml_content_type_reader<R: Read + Seek + ?Sized>(reader: &mut R) -> bool {
    const MAX_CT_SNIFF_BYTES: u64 = 256 * 1024;
    if reader.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let Ok(mut archive) = ZipArchive::new(reader) else {
        return false;
    };
    let Ok(file) = archive.by_name("[Content_Types].xml") else {
        return false;
    };
    let mut buf = Vec::new();
    if file.take(MAX_CT_SNIFF_BYTES).read_to_end(&mut buf).is_err() {
        return false;
    }
    let mut ignored = ImportWarningLog::new();
    let text = decode_xml_bytes(&buf, "[Content_Types].xml", &mut ignored);
    text.contains("wordprocessingml.document.main+xml")
        || text.contains("wordprocessingml.template.main+xml")
}

fn zip_has_wordprocessingml_content_type(bytes: &[u8]) -> bool {
    let mut cur = std::io::Cursor::new(bytes);
    zip_has_wordprocessingml_content_type_reader(&mut cur)
}

/// Streaming equivalent of [`sniff_zip_container`] that inspects only the magic header, trailing
/// EOCD window, and central directory slice without reading the full file into memory.
pub fn sniff_zip_container_reader<R: Read + Seek + ?Sized>(
    reader: &mut R,
    file_len: u64,
) -> Result<ZipContainerKind, ZipSniffError> {
    const MAX_CD_READ_BYTES: u64 = 32 * 1024 * 1024;
    if file_len < 4 {
        return Err(ZipSniffError::NotZip);
    }
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| ZipSniffError::Malformed)?;
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|_| ZipSniffError::Malformed)?;
    if !has_zip_magic(&magic) {
        return Err(ZipSniffError::NotZip);
    }
    if file_len < 22 {
        return Err(ZipSniffError::Malformed);
    }

    let tail_len = file_len.min(MAX_EOCD_SCAN_BYTES as u64) as usize;
    let tail_start = file_len - tail_len as u64;
    reader
        .seek(SeekFrom::Start(tail_start))
        .map_err(|_| ZipSniffError::Malformed)?;
    let mut tail = vec![0u8; tail_len];
    reader
        .read_exact(&mut tail)
        .map_err(|_| ZipSniffError::Malformed)?;

    let mut found: Option<(u64, u64)> = None;
    let mut i = tail_len - 22;
    loop {
        if tail.get(i..i + 4) == Some(b"PK\x05\x06") {
            let comment_len = usize::from(u16::from_le_bytes([tail[i + 20], tail[i + 21]]));
            if i.checked_add(22)
                .and_then(|n| n.checked_add(comment_len))
                .is_some_and(|end| end <= tail_len)
            {
                let entries_16 = u16::from_le_bytes([tail[i + 10], tail[i + 11]]);
                let cd_size_32 =
                    u32::from_le_bytes([tail[i + 12], tail[i + 13], tail[i + 14], tail[i + 15]]);
                let cd_offset_32 =
                    u32::from_le_bytes([tail[i + 16], tail[i + 17], tail[i + 18], tail[i + 19]]);
                let mut total_entries = u64::from(entries_16);
                let mut cd_size = u64::from(cd_size_32);
                let mut cd_offset = u64::from(cd_offset_32);
                let entries_z64 = entries_16 == u16::MAX;
                let size_z64 = cd_size_32 == u32::MAX;
                let off_z64 = cd_offset_32 == u32::MAX;
                let mut ok = true;
                if entries_z64 || size_z64 || off_z64 {
                    ok = false;
                    if let Some(loc) = i.checked_sub(20)
                        && tail.get(loc..loc + 4) == Some(b"PK\x06\x07")
                    {
                        let z64_off = u64::from_le_bytes([
                            tail[loc + 8],
                            tail[loc + 9],
                            tail[loc + 10],
                            tail[loc + 11],
                            tail[loc + 12],
                            tail[loc + 13],
                            tail[loc + 14],
                            tail[loc + 15],
                        ]);
                        let mut z64 = [0u8; 56];
                        if z64_off.checked_add(56).is_some_and(|e| e <= file_len)
                            && reader.seek(SeekFrom::Start(z64_off)).is_ok()
                            && reader.read_exact(&mut z64).is_ok()
                            && &z64[..4] == b"PK\x06\x06"
                        {
                            if entries_z64 {
                                total_entries = u64::from_le_bytes([
                                    z64[32], z64[33], z64[34], z64[35], z64[36], z64[37], z64[38],
                                    z64[39],
                                ]);
                            }
                            if size_z64 {
                                cd_size = u64::from_le_bytes([
                                    z64[40], z64[41], z64[42], z64[43], z64[44], z64[45], z64[46],
                                    z64[47],
                                ]);
                            }
                            if off_z64 {
                                cd_offset = u64::from_le_bytes([
                                    z64[48], z64[49], z64[50], z64[51], z64[52], z64[53], z64[54],
                                    z64[55],
                                ]);
                            }
                            ok = true;
                        }
                    }
                }
                if ok {
                    if total_entries > MAX_IMPORT_ZIP_ENTRIES as u64 {
                        return Err(ZipSniffError::TooManyEntries(total_entries));
                    }
                    let eocd_abs = tail_start + i as u64;
                    if let Some(cd_end) = cd_offset.checked_add(cd_size)
                        && cd_end <= eocd_abs
                    {
                        if cd_size == 0 {
                            found = Some((cd_offset, 0));
                            break;
                        }
                        let mut sig = [0u8; 4];
                        if reader.seek(SeekFrom::Start(cd_offset)).is_ok()
                            && reader.read_exact(&mut sig).is_ok()
                            && &sig == b"PK\x01\x02"
                        {
                            found = Some((cd_offset, cd_size));
                            break;
                        }
                    }
                }
            }
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    let (cd_offset, cd_size) = found.ok_or(ZipSniffError::Malformed)?;
    if cd_size > MAX_CD_READ_BYTES {
        return Err(ZipSniffError::PathTooLong);
    }
    let mut cd = vec![0u8; cd_size as usize];
    if cd_size > 0 {
        reader
            .seek(SeekFrom::Start(cd_offset))
            .map_err(|_| ZipSniffError::Malformed)?;
        reader
            .read_exact(&mut cd)
            .map_err(|_| ZipSniffError::Malformed)?;
    }

    let mut has_project_json = false;
    let mut has_epub_container = false;
    let mut has_epub_mimetype = false;
    let mut has_odt_mimetype = false;
    let mut has_word_document = false;
    let mut has_content_types = false;
    let mut has_root_rels = false;
    let mut has_word_prefix = false;
    let mut has_non_word_ooxml_prefix = false;
    let mut has_combine_manifest = false;
    let mut has_manuscript_md = false;
    let mut root_md_count = 0usize;
    let mut has_non_bundle_file = false;
    let mut entry_count = 0usize;

    let mut pos = 0usize;
    let cd_end = cd.len();
    while pos < cd_end {
        let Some(hdr_end) = pos.checked_add(46) else {
            return Err(ZipSniffError::Malformed);
        };
        if hdr_end > cd_end || cd.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err(ZipSniffError::Malformed);
        }
        entry_count += 1;
        if entry_count > MAX_IMPORT_ZIP_ENTRIES {
            return Err(ZipSniffError::TooManyEntries(entry_count as u64));
        }
        let compression_method = u16::from_le_bytes([cd[pos + 10], cd[pos + 11]]);
        let comp_size =
            u32::from_le_bytes([cd[pos + 20], cd[pos + 21], cd[pos + 22], cd[pos + 23]]);
        let uncomp_size =
            u32::from_le_bytes([cd[pos + 24], cd[pos + 25], cd[pos + 26], cd[pos + 27]]);
        let name_len = usize::from(u16::from_le_bytes([cd[pos + 28], cd[pos + 29]]));
        let extra_len = usize::from(u16::from_le_bytes([cd[pos + 30], cd[pos + 31]]));
        let comment_len = usize::from(u16::from_le_bytes([cd[pos + 32], cd[pos + 33]]));
        let local_header_offset =
            u32::from_le_bytes([cd[pos + 42], cd[pos + 43], cd[pos + 44], cd[pos + 45]]);
        if name_len > MAX_IMPORT_PATH_BYTES {
            return Err(ZipSniffError::PathTooLong);
        }
        let name_end = hdr_end
            .checked_add(name_len)
            .ok_or(ZipSniffError::Malformed)?;
        let next_pos = name_end
            .checked_add(extra_len)
            .and_then(|n| n.checked_add(comment_len))
            .ok_or(ZipSniffError::Malformed)?;
        if next_pos > cd_end {
            return Err(ZipSniffError::Malformed);
        }
        let name = strip_leading_slash_dot(&cd[hdr_end..name_end]);
        if cd_path_eq(name, b"project.json") {
            has_project_json = true;
        } else if cd_path_eq(name, b"META-INF/container.xml") {
            has_epub_container = true;
        } else if cd_path_eq(name, b"word/document.xml") {
            has_word_document = true;
        } else if cd_path_eq(name, b"[Content_Types].xml") {
            has_content_types = true;
        } else if cd_path_eq(name, b"_rels/.rels") {
            has_root_rels = true;
        } else if cd_path_eq(name, b"0000-manifest.json") {
            has_combine_manifest = true;
        } else if cd_path_eq(name, b"mimetype")
            && compression_method == 0
            && comp_size == uncomp_size
            && comp_size <= 128
            && local_header_offset != u32::MAX
            && let Some(payload) = read_stored_mimetype_payload_reader(
                reader,
                u64::from(local_header_offset),
                comp_size,
            )
        {
            if payload == b"application/epub+zip" {
                has_epub_mimetype = true;
            } else if payload.starts_with(b"application/vnd.oasis.opendocument.") {
                has_odt_mimetype = true;
            }
        }
        if cd_path_starts_with(name, b"word/") {
            has_word_prefix = true;
        } else if cd_path_starts_with(name, b"xl/") || cd_path_starts_with(name, b"ppt/") {
            has_non_word_ooxml_prefix = true;
        }
        classify_md_bundle_cd_entry(
            name,
            &mut has_manuscript_md,
            &mut root_md_count,
            &mut has_non_bundle_file,
        );
        pos = next_pos;
    }

    let kind = if has_epub_container || has_epub_mimetype {
        ZipContainerKind::Epub
    } else if has_word_document
        || (has_content_types && has_word_prefix)
        || (has_content_types
            && has_root_rels
            && !has_non_word_ooxml_prefix
            && zip_has_wordprocessingml_content_type_reader(reader))
    {
        ZipContainerKind::Docx
    } else if has_project_json {
        ZipContainerKind::QuireArchive
    } else if has_odt_mimetype {
        ZipContainerKind::OpenDocument
    } else if !has_combine_manifest
        && (has_manuscript_md || (root_md_count == 1 && !has_non_bundle_file))
    {
        ZipContainerKind::MarkdownBundle
    } else {
        ZipContainerKind::OtherZip
    };
    let _ = reader.seek(SeekFrom::Start(0));
    Ok(kind)
}

fn read_stored_mimetype_payload_reader<R: Read + Seek + ?Sized>(
    reader: &mut R,
    local_header_offset: u64,
    comp_size: u32,
) -> Option<Vec<u8>> {
    reader.seek(SeekFrom::Start(local_header_offset)).ok()?;
    let mut header = [0u8; 30];
    reader.read_exact(&mut header).ok()?;
    if &header[..4] != b"PK\x03\x04" {
        return None;
    }
    let lh_name_len = u64::from(u16::from_le_bytes([header[26], header[27]]));
    let lh_extra_len = u64::from(u16::from_le_bytes([header[28], header[29]]));
    let data_start = local_header_offset
        .checked_add(30)?
        .checked_add(lh_name_len)?
        .checked_add(lh_extra_len)?;
    reader.seek(SeekFrom::Start(data_start)).ok()?;
    let mut buf = vec![0u8; comp_size as usize];
    reader.read_exact(&mut buf).ok()?;
    Some(buf.trim_ascii().to_vec())
}

fn classify_md_bundle_cd_entry(
    name: &[u8],
    has_manuscript_md: &mut bool,
    root_md_count: &mut usize,
    has_non_bundle_file: &mut bool,
) {
    if name.is_empty() || name.ends_with(b"/") || name.ends_with(b"\\") {
        return;
    }
    if cd_path_starts_with_ascii_ci(name, b"__macosx/") || name.starts_with(b".") {
        return;
    }
    let has_sep = name.iter().any(|&b| b == b'/' || b == b'\\');
    if !has_sep {
        if cd_path_eq_ascii_ci(name, b"manuscript.md") {
            *has_manuscript_md = true;
            *root_md_count += 1;
            return;
        }
        if ends_with_ascii_ci(name, b".md") || ends_with_ascii_ci(name, b".markdown") {
            *root_md_count += 1;
            return;
        }
    }
    let is_image_ext = ends_with_ascii_ci(name, b".png")
        || ends_with_ascii_ci(name, b".jpg")
        || ends_with_ascii_ci(name, b".jpeg")
        || ends_with_ascii_ci(name, b".gif")
        || ends_with_ascii_ci(name, b".webp")
        || ends_with_ascii_ci(name, b".svg");
    if !(cd_path_starts_with_ascii_ci(name, b"images/") || is_image_ext) {
        *has_non_bundle_file = true;
    }
}

fn cd_path_eq_ascii_ci(name: &[u8], expected: &[u8]) -> bool {
    if name.len() != expected.len() {
        return false;
    }
    name.iter().zip(expected.iter()).all(|(&a, &b)| {
        let norm_a = if a == b'\\' { b'/' } else { a };
        norm_a.eq_ignore_ascii_case(&b)
    })
}

fn cd_path_starts_with_ascii_ci(name: &[u8], prefix: &[u8]) -> bool {
    if name.len() < prefix.len() {
        return false;
    }
    name.iter().zip(prefix.iter()).all(|(&a, &b)| {
        let norm_a = if a == b'\\' { b'/' } else { a };
        norm_a.eq_ignore_ascii_case(&b)
    })
}

fn ends_with_ascii_ci(name: &[u8], suffix: &[u8]) -> bool {
    name.len() >= suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// Validates a candidate EOCD at `eocd` and returns `Ok(Some((eocd, total_entries, cd_offset, cd_end)))`
/// when structurally plausible, `Ok(None)` when a false-positive `PK\x05\x06` signature should be
/// skipped, or `Err(ZipSniffError::TooManyEntries(_))` when a valid EOCD exceeds the entry budget.
fn parse_eocd_candidate(
    bytes: &[u8],
    eocd: usize,
) -> Result<Option<(usize, u64, usize, usize)>, ZipSniffError> {
    let comment_len = usize::from(u16::from_le_bytes([bytes[eocd + 20], bytes[eocd + 21]]));
    let Some(eocd_end) = eocd
        .checked_add(22)
        .and_then(|n| n.checked_add(comment_len))
    else {
        return Ok(None);
    };
    if eocd_end > bytes.len() {
        return Ok(None);
    }

    let entries_16 = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]);
    let cd_size_32 = u32::from_le_bytes([
        bytes[eocd + 12],
        bytes[eocd + 13],
        bytes[eocd + 14],
        bytes[eocd + 15],
    ]);
    let cd_offset_32 = u32::from_le_bytes([
        bytes[eocd + 16],
        bytes[eocd + 17],
        bytes[eocd + 18],
        bytes[eocd + 19],
    ]);

    let mut total_entries = u64::from(entries_16);
    let mut cd_size = u64::from(cd_size_32);
    let mut cd_offset = u64::from(cd_offset_32);
    let entries_needs_z64 = entries_16 == u16::MAX;
    let cd_size_needs_z64 = cd_size_32 == u32::MAX;
    let cd_offset_needs_z64 = cd_offset_32 == u32::MAX;
    let needs_zip64 = entries_needs_z64 || cd_size_needs_z64 || cd_offset_needs_z64;

    // Only consult the ZIP64 EOCD Locator when the standard EOCD holds a 0xFFFF / 0xFFFF_FFFF
    // sentinel, and only override the fields that actually requested ZIP64 indirection.
    if needs_zip64 {
        let mut found_zip64 = false;
        if let Some(loc) = eocd.checked_sub(20)
            && bytes.get(loc..loc + 4) == Some(b"PK\x06\x07")
        {
            let z64_off = u64::from_le_bytes([
                bytes[loc + 8],
                bytes[loc + 9],
                bytes[loc + 10],
                bytes[loc + 11],
                bytes[loc + 12],
                bytes[loc + 13],
                bytes[loc + 14],
                bytes[loc + 15],
            ]);
            if let Some(z) = usize::try_from(z64_off).ok()
                && let Some(z_end) = z.checked_add(56)
                && let Some(z64) = bytes.get(z..z_end)
                && &z64[..4] == b"PK\x06\x06"
            {
                if entries_needs_z64 {
                    total_entries = u64::from_le_bytes([
                        z64[32], z64[33], z64[34], z64[35], z64[36], z64[37], z64[38], z64[39],
                    ]);
                }
                if cd_size_needs_z64 {
                    cd_size = u64::from_le_bytes([
                        z64[40], z64[41], z64[42], z64[43], z64[44], z64[45], z64[46], z64[47],
                    ]);
                }
                if cd_offset_needs_z64 {
                    cd_offset = u64::from_le_bytes([
                        z64[48], z64[49], z64[50], z64[51], z64[52], z64[53], z64[54], z64[55],
                    ]);
                }
                found_zip64 = true;
            }
        }
        if !found_zip64 {
            return Ok(None);
        }
    }

    if total_entries > MAX_IMPORT_ZIP_ENTRIES as u64 {
        return Err(ZipSniffError::TooManyEntries(total_entries));
    }

    let Some(cd_end_u64) = cd_offset.checked_add(cd_size) else {
        return Ok(None);
    };
    if cd_end_u64 > eocd as u64 {
        return Ok(None);
    }
    let Ok(cd_start) = usize::try_from(cd_offset) else {
        return Ok(None);
    };
    let Ok(cd_end) = usize::try_from(cd_end_u64) else {
        return Ok(None);
    };
    if cd_size > 0 {
        let Some(sig_end) = cd_start.checked_add(4) else {
            return Ok(None);
        };
        if bytes.get(cd_start..sig_end) != Some(b"PK\x01\x02") {
            return Ok(None);
        }
    }
    Ok(Some((eocd, total_entries, cd_start, cd_end)))
}

/// Overflow-safe bounds check for a 32-bit ZIP local-file-header offset on both 32-bit (`wasm32`)
/// and 64-bit targets. Returns `Some((lh, lh_end))` only when `offset + header_len` does not
/// overflow `u32` or `usize` and sits inside `0..=buf_len`.
fn checked_local_header_bounds(
    local_header_offset: u32,
    header_len: u32,
    buf_len: usize,
) -> Option<(usize, usize)> {
    if local_header_offset == u32::MAX {
        return None;
    }
    let end_u32 = local_header_offset.checked_add(header_len)?;
    let start = usize::try_from(local_header_offset).ok()?;
    let end = start.checked_add(usize::try_from(header_len).ok()?)?;
    if usize::try_from(end_u32).ok()? != end || end > buf_len {
        return None;
    }
    Some((start, end))
}

fn read_stored_mimetype_payload(
    bytes: &[u8],
    local_header_offset: u32,
    comp_size: u32,
) -> Option<&[u8]> {
    let (lh, lh_end) = checked_local_header_bounds(local_header_offset, 30, bytes.len())?;
    let header = bytes.get(lh..lh_end)?;
    if header.get(..4) != Some(b"PK\x03\x04") {
        return None;
    }
    let lh_name_len = usize::from(u16::from_le_bytes([header[26], header[27]]));
    let lh_extra_len = usize::from(u16::from_le_bytes([header[28], header[29]]));
    let comp_len = usize::try_from(comp_size).ok()?;
    let data_start = lh_end.checked_add(lh_name_len)?.checked_add(lh_extra_len)?;
    let data_end = data_start.checked_add(comp_len)?;
    bytes.get(data_start..data_end).map(|p| p.trim_ascii())
}

fn strip_leading_slash_dot(mut name: &[u8]) -> &[u8] {
    loop {
        if let Some(rest) = name.strip_prefix(b"/").or_else(|| name.strip_prefix(b"\\")) {
            name = rest;
        } else if let Some(rest) = name
            .strip_prefix(b"./")
            .or_else(|| name.strip_prefix(b".\\"))
        {
            name = rest;
        } else {
            return name;
        }
    }
}

fn cd_path_eq(name: &[u8], expected: &[u8]) -> bool {
    if name.len() != expected.len() {
        return false;
    }
    name.iter().zip(expected.iter()).all(|(&a, &b)| {
        let norm_a = if a == b'\\' { b'/' } else { a };
        norm_a == b
    })
}

fn cd_path_starts_with(name: &[u8], prefix: &[u8]) -> bool {
    if name.len() < prefix.len() {
        return false;
    }
    name.iter().zip(prefix.iter()).all(|(&a, &b)| {
        let norm_a = if a == b'\\' { b'/' } else { a };
        norm_a == b
    })
}

pub struct ZipBudget {
    pub remaining_total: usize,
    pub max_total_bytes: usize,
    pub max_entry_bytes: usize,
}

impl Default for ZipBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl ZipBudget {
    pub fn new() -> Self {
        Self::with_limits(MAX_ARCHIVE_TOTAL_BYTES, MAX_ARCHIVE_ENTRY_BYTES)
    }

    /// Creates a budget sized for the active host runtime (`2 GiB` total / `256 MiB` media entry
    /// on 64-bit native; `256 MiB` / `64 MiB` on `wasm32`).
    pub fn for_runtime() -> Self {
        Self::with_limits(
            crate::policy::runtime_max_archive_total_bytes(),
            crate::policy::runtime_max_media_entry_bytes(),
        )
    }

    pub const fn with_limits(max_total_bytes: usize, max_entry_bytes: usize) -> Self {
        Self {
            remaining_total: max_total_bytes,
            max_total_bytes,
            max_entry_bytes,
        }
    }

    /// Rejects oversized raw ZIP containers upfront before central-directory parsing or
    /// inflation, closing unreferenced-payload bypasses while keeping error messages honest.
    pub fn check_container_bytes(&self, raw_bytes: u64) -> Result<(), ImportError> {
        if raw_bytes > self.max_total_bytes as u64 {
            let mib = (raw_bytes as f64 / (1024.0 * 1024.0) * 10.0).ceil() / 10.0;
            return Err(ImportError::SizeLimit(format!(
                "source archive is too large ({mib:.1} MiB; maximum is {} MiB)",
                self.max_total_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    }
}

/// Pre-indexed ZIP entry names supporting exact lookup plus Unicode NFC/NFD fallback.
pub struct ZipIndex {
    exact: HashSet<String>,
    by_nfc: HashMap<String, String>,
    has_non_ascii: bool,
}

impl ZipIndex {
    pub fn build<R: Read + std::io::Seek>(
        archive: &ZipArchive<R>,
        warnings: &mut ImportWarningLog,
    ) -> Result<Self, ImportError> {
        if archive.len() > MAX_IMPORT_ZIP_ENTRIES {
            return Err(ImportError::invalid_structure(
                ImportStructureReason::ZipEntryLimit,
                format!(
                    "archive contains {} ZIP entries (maximum {}); split or simplify the source file first",
                    archive.len(),
                    MAX_IMPORT_ZIP_ENTRIES
                ),
            ));
        }
        let mut exact = HashSet::with_capacity(archive.len());
        let mut by_nfc: HashMap<String, String> = HashMap::new();
        let mut warned_dups: HashSet<String> = HashSet::new();
        let mut has_non_ascii = false;
        for name in archive.file_names().flatten() {
            let owned = name.into_owned();
            if owned.len() > MAX_IMPORT_PATH_BYTES {
                return Err(ImportError::ContentLimit(format!(
                    "source exceeds import content limit (maximum {MAX_IMPORT_PATH_BYTES} bytes per archive path); simplify or repack the source archive first"
                )));
            }
            let is_ascii = owned.is_ascii();
            if !is_ascii {
                has_non_ascii = true;
            }
            let normalized = normalize_path_cow(&owned);
            let same_as_owned = is_ascii && matches!(normalized, std::borrow::Cow::Borrowed(_));
            if same_as_owned {
                if !owned.ends_with('/') {
                    let is_dup = by_nfc.contains_key(&owned) || !exact.insert(owned.clone());
                    if is_dup && warned_dups.insert(owned.clone()) {
                        warnings.push_structured_with(|| {
                            StructuredWarning::archive_duplicate_entry(
                                short_path(&owned).into_owned(),
                            )
                        });
                    }
                }
                continue;
            }
            let norm_nfc: String = if normalized.is_ascii() {
                normalized.into_owned()
            } else {
                normalized.nfc().collect()
            };
            if !owned.ends_with('/') {
                let is_dup = !exact.insert(owned.clone())
                    || exact.contains(&norm_nfc)
                    || by_nfc.contains_key(&norm_nfc);
                if is_dup && warned_dups.insert(norm_nfc.clone()) {
                    warnings.push_structured_with(|| {
                        StructuredWarning::archive_duplicate_entry(short_path(&owned).into_owned())
                    });
                }
            }
            by_nfc.insert(norm_nfc, owned);
        }
        Ok(Self {
            exact,
            by_nfc,
            has_non_ascii,
        })
    }

    pub fn resolve<'a>(&'a self, normalized_path: &'a str) -> Option<&'a str> {
        // Any archive entry in `self` is <= MAX_IMPORT_PATH_BYTES; NFC cannot shrink a valid UTF-8
        // path by more than ~4x, so longer lookups can never match and skip NFC allocation in O(1).
        if normalized_path.len() > MAX_IMPORT_PATH_BYTES * 4 {
            return None;
        }
        if self.exact.contains(normalized_path) {
            return Some(normalized_path);
        }
        if !self.has_non_ascii || normalized_path.is_ascii() {
            return self.by_nfc.get(normalized_path).map(String::as_str);
        }
        let key: String = normalized_path.nfc().collect();
        self.by_nfc.get(&key).map(String::as_str)
    }
}

pub fn read_zip_string<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    path: &str,
    budget: &mut ZipBudget,
    warnings: &mut ImportWarningLog,
) -> Result<String, ImportError> {
    let mut buf = Vec::new();
    read_zip_into(archive, zip_index, path, &mut buf, budget)?;
    Ok(decode_xml_bytes_owned(buf, path, warnings))
}

pub fn read_zip_into<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    path: &str,
    out: &mut Vec<u8>,
    budget: &mut ZipBudget,
) -> Result<(), ImportError> {
    let normalized = normalize_path_cow(path);
    let actual_name = zip_index.resolve(&normalized).unwrap_or(&normalized);
    let file = archive
        .by_name(actual_name)
        .map_err(|e| ImportError::InvalidArchive(format!("{}: {e}", short_path(&normalized))))?;
    let allowed = budget.max_entry_bytes.min(budget.remaining_total);
    // Bound pre-allocation by compressed size so a spoofed header cannot reserve tens of MiB,
    // while allocating `size + 1` bytes for legitimate entries so `read_to_end`'s trailing EOF
    // probe never triggers a 2x Vec doubling reallocation on multi-megabyte media assets.
    let safe_hint = (file.compressed_size().saturating_mul(16).max(64 * 1024))
        .min(file.size())
        .min(allowed as u64);
    let reserve_hint = usize::try_from(safe_hint).unwrap_or(0);
    if reserve_hint > 0 {
        if out.is_empty() {
            out.reserve_exact(reserve_hint.saturating_add(1));
        } else {
            out.reserve(reserve_hint.saturating_add(1));
        }
    }
    let start_len = out.len();
    let mut limited = file.take(allowed.saturating_add(1) as u64);
    let read_res = limited.read_to_end(out);
    let read_bytes = out.len().saturating_sub(start_len);
    if let Err(e) = read_res {
        // Charge bytes actually inflated before the error (e.g. bad CRC-32 at EOF) so a corrupt
        // entry cannot bypass the import-wide decompression budget by failing repeatedly.
        budget.remaining_total = budget.remaining_total.saturating_sub(read_bytes.max(4096));
        return Err(ImportError::InvalidArchive(format!(
            "{}: {e}",
            short_path(&normalized)
        )));
    }
    if read_bytes > allowed {
        budget.remaining_total = budget.remaining_total.saturating_sub(read_bytes);
        if read_bytes > budget.max_entry_bytes {
            return Err(ImportError::SizeLimit(format!(
                "{}: entry exceeds per-entry decompressed size limit ({} bytes)",
                short_path(&normalized),
                budget.max_entry_bytes
            )));
        }
        return Err(ImportError::SizeLimit(format!(
            "{}: archive exceeds aggregate decompressed size limit ({} bytes total)",
            short_path(&normalized),
            budget.max_total_bytes
        )));
    }
    if out.capacity() > out.len().saturating_add(64 * 1024) {
        out.shrink_to_fit();
    }
    budget.remaining_total = budget.remaining_total.saturating_sub(read_bytes);
    Ok(())
}

pub(crate) fn decode_utf16_units(body: &[u8], big_endian: bool) -> Vec<u16> {
    let from_bytes = if big_endian {
        u16::from_be_bytes
    } else {
        u16::from_le_bytes
    };
    body.as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(from_bytes)
        .collect()
}

fn decode_strict_utf16(
    body: &[u8],
    big_endian: bool,
    max_utf8_bytes: usize,
    limit_msg: &str,
) -> Result<String, ImportError> {
    let endian = if big_endian { "BE" } else { "LE" };
    if !body.len().is_multiple_of(2) {
        return Err(ImportError::TextEncoding(format!(
            "text file must be valid UTF-8 or UTF-16 with BOM (truncated UTF-16 {endian} data)"
        )));
    }
    // Each UTF-16 code unit maps to at most 3 UTF-8 bytes; check coarse upper bound early.
    if body.len() > max_utf8_bytes.saturating_mul(2) {
        return Err(ImportError::invalid_structure(
            ImportStructureReason::TextSizeLimit,
            limit_msg,
        ));
    }
    let units = decode_utf16_units(body, big_endian);
    String::from_utf16(&units).map_err(|_| {
        ImportError::TextEncoding(format!(
            "text file must be valid UTF-8 or UTF-16 with BOM (invalid UTF-16 {endian} sequence)"
        ))
    })
}

fn is_valid_utf16_sample(body: &[u8], big_endian: bool) -> bool {
    if !body.len().is_multiple_of(2) {
        return false;
    }
    let sample = &body[..body.len().min(4096) & !1];
    let units = decode_utf16_units(sample, big_endian);
    if units.contains(&0) {
        return false;
    }
    // Allow trailing split surrogate only when truncated at the 4 KiB sample boundary.
    let check = if sample.len() < body.len()
        && units
            .last()
            .is_some_and(|&u| (0xD800..=0xDBFF).contains(&u))
    {
        &units[..units.len() - 1]
    } else {
        &units[..]
    };
    String::from_utf16(check).is_ok()
}

/// Owned variant of [`decode_xml_bytes`] that transfers UTF-8 buffers without BOM directly into
/// a `String` with zero copy.
pub fn decode_xml_bytes_owned(raw: Vec<u8>, path: &str, warnings: &mut ImportWarningLog) -> String {
    if raw.starts_with(&[0xFF, 0xFE])
        || raw.starts_with(&[0xFE, 0xFF])
        || raw.starts_with(&[0xEF, 0xBB, 0xBF])
        || (raw.len() >= 4 && ((raw[0] == b'<' && raw[1] == 0) || (raw[0] == 0 && raw[1] == b'<')))
    {
        return decode_xml_bytes(&raw, path, warnings);
    }
    match String::from_utf8(raw) {
        Ok(s) => s,
        Err(err) => {
            let bytes = err.into_bytes();
            warnings.push_structured_with(|| {
                StructuredWarning::import_legacy_encoding(short_path(path).into_owned())
            });
            decode_windows_1252(&bytes)
        }
    }
}

/// Decodes XML/XHTML bytes handling UTF-16 LE/BE (with or without BOM), UTF-8 (with or
/// without BOM), and legacy Windows-1252/Latin-1 chapters (recording a warning on fallback).
pub fn decode_xml_bytes(raw: &[u8], path: &str, warnings: &mut ImportWarningLog) -> String {
    // 1) UTF-16 LE BOM or BOM-less LE XML (`<\0`)
    if raw.starts_with(&[0xFF, 0xFE]) || (raw.len() >= 4 && raw[0] == b'<' && raw[1] == 0) {
        let body = raw.strip_prefix(&[0xFF, 0xFE]).unwrap_or(raw);
        return String::from_utf16_lossy(&decode_utf16_units(body, false));
    }
    // 2) UTF-16 BE BOM or BOM-less BE XML (`\0<`)
    if raw.starts_with(&[0xFE, 0xFF]) || (raw.len() >= 4 && raw[0] == 0 && raw[1] == b'<') {
        let body = raw.strip_prefix(&[0xFE, 0xFF]).unwrap_or(raw);
        return String::from_utf16_lossy(&decode_utf16_units(body, true));
    }
    // 3) UTF-8 (fast path)
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if let Ok(s) = std::str::from_utf8(body) {
        return s.to_string();
    }
    // 4) Non-UTF-8 legacy single-byte encoding (Latin-1 / Windows-1252) -> decode cleanly + warn
    warnings.push_structured_with(|| {
        StructuredWarning::import_legacy_encoding(short_path(path).into_owned())
    });
    decode_windows_1252(body)
}

/// Decodes strict text bytes (UTF-8 with optional BOM, or UTF-16 LE/BE with BOM), normalizing
/// `\r\n` and `\r` to `\n`, enforcing `MAX_IMPORT_TEXT_BYTES`, and rejecting binary/NUL payloads.
pub fn decode_text_bytes(raw: &[u8]) -> Result<String, ImportError> {
    let limit_msg = format!(
        "source exceeds import content limit (maximum {} MiB of text); split the source into smaller files first",
        MAX_IMPORT_TEXT_BYTES / (1024 * 1024)
    );
    decode_text_bytes_bounded(raw, MAX_IMPORT_TEXT_BYTES, &limit_msg)
}

/// Decodes standalone HTML/XHTML bytes allowing inline `data:image/...;base64,...` image payloads
/// up to the archive ceiling (`MAX_ARCHIVE_TOTAL_BYTES`, 256 MiB) while still capping the non-image
/// HTML markup and prose at `MAX_IMPORT_TEXT_BYTES` (48 MiB).
pub fn decode_html_text_bytes(raw: &[u8]) -> Result<String, ImportError> {
    let raw_limit_msg = format!(
        "HTML source exceeds total import size limit (maximum {} MiB including embedded images); reduce embedded image sizes or split the source",
        MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024)
    );
    let decoded = decode_text_bytes_bounded(raw, MAX_ARCHIVE_TOTAL_BYTES, &raw_limit_msg)?;
    let non_image_bytes = count_html_non_data_image_bytes(&decoded);
    if non_image_bytes > MAX_IMPORT_TEXT_BYTES {
        return Err(ImportError::ContentLimit(format!(
            "source exceeds import content limit (maximum {} MiB of text excluding embedded images); split the source into smaller files first",
            MAX_IMPORT_TEXT_BYTES / (1024 * 1024)
        )));
    }
    Ok(decoded)
}

fn count_html_non_data_image_bytes(html: &str) -> usize {
    let bytes = html.as_bytes();
    let prefix = b"data:image/";
    let b64_marker = b";base64,";
    let mut embedded_b64_bytes = 0usize;
    let mut i = 0usize;
    while i + prefix.len() <= bytes.len() {
        if (bytes[i] == b'd' || bytes[i] == b'D')
            && bytes[i..i + prefix.len()].eq_ignore_ascii_case(prefix)
        {
            let search_end = (i + prefix.len() + 64).min(bytes.len());
            let mut found = None;
            let mut k = i + prefix.len();
            while k + b64_marker.len() <= search_end {
                if bytes[k] == b';'
                    && bytes[k..k + b64_marker.len()].eq_ignore_ascii_case(b64_marker)
                {
                    found = Some(k + b64_marker.len());
                    break;
                }
                if matches!(bytes[k], b'"' | b'\'' | b'<' | b'>' | b' ' | b'\n' | b'\r') {
                    break;
                }
                k += 1;
            }
            if let Some(b64_start) = found {
                let mut end = b64_start;
                while end < bytes.len() {
                    let b = bytes[end];
                    if b.is_ascii_alphanumeric()
                        || matches!(
                            b,
                            b'+' | b'/' | b'=' | b'-' | b'_' | b' ' | b'\t' | b'\n' | b'\r'
                        )
                    {
                        end += 1;
                    } else {
                        break;
                    }
                }
                embedded_b64_bytes = embedded_b64_bytes.saturating_add(end - b64_start);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    bytes.len().saturating_sub(embedded_b64_bytes)
}

/// Normalizes `\r\n` and standalone `\r` to `\n` via contiguous slice copies (zero per-char UTF-8
/// re-decoding).
fn normalize_crlf_to_lf(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push_str(&src[start..i]);
            out.push('\n');
            i += 1;
            if i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        out.push_str(&src[start..]);
    }
    out
}

fn decode_text_bytes_bounded(
    raw: &[u8],
    max_utf8_bytes: usize,
    limit_msg: &str,
) -> Result<String, ImportError> {
    if raw.is_empty() {
        return Err(ImportError::invalid_structure(
            ImportStructureReason::EmptyFile,
            "text file is empty (0 bytes)",
        ));
    }
    // Reject UTF-32 BOMs explicitly (UTF-32 LE starts with FF FE 00 00, which would otherwise
    // look like UTF-16 LE BOM followed by NUL).
    if raw.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || raw.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return Err(ImportError::TextEncoding(
            "text file must be valid UTF-8 or UTF-16 with BOM (UTF-32 is not supported)".into(),
        ));
    }

    if let Some(body) = raw.strip_prefix(&[0xFF, 0xFE]) {
        let decoded = decode_strict_utf16(body, false, max_utf8_bytes, limit_msg)?;
        return finalize_decoded_text(decoded, max_utf8_bytes, limit_msg);
    }
    if let Some(body) = raw.strip_prefix(&[0xFE, 0xFF]) {
        let decoded = decode_strict_utf16(body, true, max_utf8_bytes, limit_msg)?;
        return finalize_decoded_text(decoded, max_utf8_bytes, limit_msg);
    }

    // Fast path for UTF-8 (the 99.9% case): validate directly on `&[u8]` and normalize CRLF in
    // one allocation instead of allocating a temporary String and copying it a second time.
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if body.len() > max_utf8_bytes {
        return Err(ImportError::invalid_structure(
            ImportStructureReason::TextSizeLimit,
            limit_msg,
        ));
    }
    if body.contains(&0) {
        return Err(ImportError::TextEncoding(
            "plain text file must be valid UTF-8 or UTF-16 with BOM (binary or legacy-encoded files are not supported)".into(),
        ));
    }
    let s = std::str::from_utf8(body).map_err(|_| {
        ImportError::TextEncoding(
            "plain text file must be valid UTF-8 or UTF-16 with BOM (binary or legacy-encoded files are not supported)".into(),
        )
    })?;
    let trimmed = s.strip_prefix('\u{FEFF}').unwrap_or(s);
    if trimmed.as_bytes().contains(&b'\r') {
        Ok(normalize_crlf_to_lf(trimmed))
    } else {
        Ok(trimmed.to_string())
    }
}

fn finalize_decoded_text(
    decoded: String,
    max_utf8_bytes: usize,
    limit_msg: &str,
) -> Result<String, ImportError> {
    if decoded.len() > max_utf8_bytes {
        return Err(ImportError::invalid_structure(
            ImportStructureReason::TextSizeLimit,
            limit_msg,
        ));
    }
    if decoded.as_bytes().contains(&0) {
        return Err(ImportError::TextEncoding(
            "plain text file must be valid UTF-8 or UTF-16 with BOM (binary or legacy-encoded files are not supported)".into(),
        ));
    }
    let trimmed = decoded.strip_prefix('\u{FEFF}').unwrap_or(&decoded);
    if trimmed.as_bytes().contains(&b'\r') {
        Ok(normalize_crlf_to_lf(trimmed))
    } else if decoded.starts_with('\u{FEFF}') {
        Ok(trimmed.to_string())
    } else {
        Ok(decoded)
    }
}

/// Fast validation check used during sniffing to verify `bytes` is decodable UTF-8 or UTF-16
/// with BOM (no NUL bytes in non-UTF-16 payloads and not a binary container).
pub fn is_decodable_text_bytes(raw: &[u8]) -> bool {
    if raw.is_empty()
        || raw.starts_with(&[0xFF, 0xFE, 0x00, 0x00])
        || raw.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return false;
    }
    if let Some(body) = raw.strip_prefix(&[0xFF, 0xFE]) {
        return is_valid_utf16_sample(body, false);
    }
    if let Some(body) = raw.strip_prefix(&[0xFE, 0xFF]) {
        return is_valid_utf16_sample(body, true);
    }
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    // For files <= 64 KiB validate all bytes; for larger files validate a prefix up to a UTF-8 boundary
    // (the full file is still strictly validated by `decode_text_bytes` on import).
    let check_len = body.len().min(64 * 1024);
    let sample = &body[..check_len];
    if sample.contains(&0) {
        return false;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(e) => check_len < body.len() && e.error_len().is_none(),
    }
}

/// Decodes a `data:image/...` URI with bounded base64/SVG parsing and `sanitize_mime_type`,
/// enforcing `MAX_IMAGE_ASSET_BYTES`, without rejecting opaque payloads (used by EPUB import
/// to retain broken embedded images for later replacement).
pub fn decode_data_image_uri_unvalidated(uri: &str) -> Option<(String, Vec<u8>)> {
    if !uri
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
    {
        return None;
    }
    let rest = uri.get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let raw_mime = parts.next()?.trim();
    if !raw_mime
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("image/"))
    {
        return None;
    }
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        let max_b64_len = (MAX_IMAGE_ASSET_BYTES / 3 + 2) * 4;
        let mut compact = Vec::with_capacity(payload.len().min(max_b64_len));
        for &b in payload.as_bytes() {
            if !b.is_ascii_whitespace() {
                if compact.len() >= max_b64_len {
                    return None;
                }
                compact.push(b);
            }
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&compact)
            .ok()?;
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_ASSET_BYTES {
            return None;
        }
        let mime = sanitize_mime_type(raw_mime, &bytes);
        Some((mime, bytes))
    } else if sanitize_mime_essence(raw_mime).as_deref() == Some("image/svg+xml") {
        if payload.len() > MAX_IMAGE_ASSET_BYTES * 3 {
            return None;
        }
        let decoded = percent_decode(payload);
        if decoded.is_empty() || decoded.len() > MAX_IMAGE_ASSET_BYTES {
            return None;
        }
        Some(("image/svg+xml".to_string(), decoded.into_bytes()))
    } else {
        None
    }
}

/// Decodes and strictly validates a `data:image/...` URI via `sanitize_mime_type`,
/// `manuscript_image`, and `MAX_IMAGE_ASSET_BYTES`.
pub fn decode_data_image_uri(uri: &str) -> Option<(String, Vec<u8>, ImageIntrinsicDims)> {
    let (mime, bytes) = decode_data_image_uri_unvalidated(uri)?;
    let (canonical, dims) = manuscript_image(&mime, &bytes)?;
    Some((canonical.to_string(), bytes, dims))
}

pub fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/svg+xml" => "svg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "bin",
    }
}

pub fn decode_windows_1252(bytes: &[u8]) -> String {
    const CP1252_80_9F: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
        '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if (0x80..=0x9F).contains(&b) {
            out.push(CP1252_80_9F[(b - 0x80) as usize]);
        } else {
            out.push(b as char);
        }
    }
    out
}

pub fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[..idx].to_string(),
        None => String::new(),
    }
}

pub fn file_stem(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.split('.').next().unwrap_or(base).to_string()
}

/// Derives a sanitized fallback document title from an optional source filename.
/// Strips directory prefixes, trailing extension, and control characters.
pub fn sanitized_filename_stem(filename: Option<&str>) -> Option<String> {
    let raw = filename?;
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    if base.is_empty() {
        return None;
    }
    let stem = match base.rsplit_once('.') {
        Some((s, ext)) if !s.is_empty() && !ext.is_empty() && ext.len() <= 10 => s,
        _ => base,
    };
    let cleaned: String = stem.chars().filter(|c| !c.is_control()).take(200).collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Resolves a raw href against `base_dir`. The `#fragment` and `?query` are cut off before
/// percent-decoding, so a `%23` or `%3F` in a file name stays part of the name.
pub fn resolve_href(base_dir: &str, raw_href: &str) -> String {
    let file_part = raw_href.split(['#', '?']).next().unwrap_or(raw_href);
    if !file_part.as_bytes().contains(&b'%') {
        return resolve_path(base_dir, file_part);
    }
    resolve_path(base_dir, &percent_decode(file_part))
}

/// Resolves an already-decoded archive path against `base_dir`. A `#` or `?` is part of the name.
pub fn resolve_path(base_dir: &str, path: &str) -> String {
    if !path.is_empty()
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.starts_with('.')
        && !path.contains('\\')
        && !path.contains("//")
        && !path.contains("/.")
        && !base_dir.starts_with('/')
        && !base_dir.ends_with('/')
        && !base_dir.contains('\\')
        && !base_dir.contains("//")
        && !base_dir.contains("..")
        && !base_dir.contains("/.")
    {
        if base_dir.is_empty() {
            return path.to_string();
        }
        let mut out = String::with_capacity(base_dir.len() + 1 + path.len());
        out.push_str(base_dir);
        out.push('/');
        out.push_str(path);
        return out;
    }
    let combined = if base_dir.is_empty() || path.starts_with('/') {
        path.trim_start_matches('/').to_string()
    } else {
        format!("{base_dir}/{path}")
    };
    normalize_path(&combined)
}

fn is_already_normalized_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains("//")
    {
        return false;
    }
    !path.split('/').any(|seg| seg == "." || seg == "..")
}

pub fn normalize_path_cow(path: &str) -> std::borrow::Cow<'_, str> {
    if is_already_normalized_path(path) {
        std::borrow::Cow::Borrowed(path)
    } else {
        std::borrow::Cow::Owned(normalize_path(path))
    }
}

pub fn normalize_path(path: &str) -> String {
    if is_already_normalized_path(path) {
        return path.to_string();
    }
    let replaced = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn is_xhtml_media_type(mt: &str) -> bool {
    let m = mt.to_ascii_lowercase();
    m.contains("xhtml") || m.contains("html")
}

pub fn guess_mime(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8], zip::CompressionMethod)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            for (name, data, method) in entries {
                let opts = SimpleFileOptions::default().compression_method(*method);
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn sniff_zip_container_disambiguates_epub_docx_odt_quire_and_generic_zip() {
        let epub = make_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                zip::CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                b"<container/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(sniff_zip_container(&epub), Ok(ZipContainerKind::Epub));

        // ODT has a stored `mimetype` entry too, and must NEVER classify as EPUB!
        let odt = make_zip(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.text",
                zip::CompressionMethod::Stored,
            ),
            (
                "content.xml",
                b"<office:document-content/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(
            sniff_zip_container(&odt),
            Ok(ZipContainerKind::OpenDocument)
        );

        let docx = make_zip(&[
            (
                "[Content_Types].xml",
                b"<Types/>",
                zip::CompressionMethod::Deflated,
            ),
            (
                "word/document.xml",
                b"<w:document/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(sniff_zip_container(&docx), Ok(ZipContainerKind::Docx));

        let quire = make_zip(&[("project.json", b"{}", zip::CompressionMethod::Deflated)]);
        assert_eq!(
            sniff_zip_container(&quire),
            Ok(ZipContainerKind::QuireArchive)
        );

        let xlsx = make_zip(&[
            (
                "[Content_Types].xml",
                b"<Types/>",
                zip::CompressionMethod::Deflated,
            ),
            (
                "xl/workbook.xml",
                b"<workbook/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(sniff_zip_container(&xlsx), Ok(ZipContainerKind::OtherZip));
    }

    #[test]
    fn sniff_zip_container_rejects_spoofed_1m_entry_eocd_in_constant_memory() {
        // Construct a tiny 100-byte ZIP with a ZIP64 EOCD declaring 1,000,000 entries.
        let mut raw = make_zip(&[("a.txt", b"hi", zip::CompressionMethod::Stored)]);
        // Find real EOCD and append a forged ZIP64 EOCD + locator right before it.
        let eocd_pos = raw
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("eocd");
        let eocd_tail = raw.split_off(eocd_pos);
        let z64_offset = raw.len() as u64;
        // ZIP64 EOCD record (56 bytes)
        raw.extend_from_slice(b"PK\x06\x06");
        raw.extend_from_slice(&44u64.to_le_bytes()); // size of remaining record
        raw.extend_from_slice(&45u16.to_le_bytes()); // version made by
        raw.extend_from_slice(&45u16.to_le_bytes()); // version needed
        raw.extend_from_slice(&0u32.to_le_bytes()); // disk number
        raw.extend_from_slice(&0u32.to_le_bytes()); // disk with cd
        raw.extend_from_slice(&1_000_000u64.to_le_bytes()); // entries on disk
        raw.extend_from_slice(&1_000_000u64.to_le_bytes()); // total entries
        raw.extend_from_slice(&0u64.to_le_bytes()); // cd size
        raw.extend_from_slice(&0u64.to_le_bytes()); // cd offset
        // ZIP64 EOCD Locator (20 bytes)
        raw.extend_from_slice(b"PK\x06\x07");
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&z64_offset.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        // Standard EOCD with sentinel 0xFFFF total entries
        let mut eocd = eocd_tail;
        eocd[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        eocd[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        raw.extend_from_slice(&eocd);

        assert_eq!(
            sniff_zip_container(&raw),
            Err(ZipSniffError::TooManyEntries(1_000_000))
        );
    }

    #[test]
    fn decode_text_bytes_handles_utf8_utf16_boms_crlf_and_rejects_binary() {
        assert_eq!(
            decode_text_bytes(b"\xEF\xBB\xBFHello\r\nWorld\rNext").unwrap(),
            "Hello\nWorld\nNext"
        );
        // UTF-16 LE with BOM
        let mut le = vec![0xFF, 0xFE];
        for u in "Olá\r\nMundo".encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text_bytes(&le).unwrap(), "Olá\nMundo");
        // UTF-16 BE with BOM
        let mut be = vec![0xFE, 0xFF];
        for u in "日本語\n章".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_text_bytes(&be).unwrap(), "日本語\n章");
        // Reject binary NUL and invalid UTF-8
        assert!(decode_text_bytes(b"hello\0world").is_err());
        assert!(decode_text_bytes(&[0xFF, 0x00, 0x80, 0x81]).is_err());
        assert!(decode_text_bytes(b"").is_err());
    }

    #[test]
    fn zip_index_rejects_archives_exceeding_entry_budget() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for i in 0..=MAX_IMPORT_ZIP_ENTRIES {
                zw.start_file(format!("e/{i}"), opts).unwrap();
            }
            zw.finish().unwrap();
        }
        let archive = ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut warnings = ImportWarningLog::new();
        let err = ZipIndex::build(&archive, &mut warnings)
            .err()
            .expect("archive past MAX_IMPORT_ZIP_ENTRIES must fail");
        assert_eq!(
            err.structure_reason(),
            Some(ImportStructureReason::ZipEntryLimit)
        );
        assert!(matches!(
            err,
            ImportError::InvalidStructure {
                reason: ImportStructureReason::ZipEntryLimit,
                ref message,
            } if message.contains("ZIP entries")
        ));
    }

    #[test]
    fn zip_index_rejects_oversized_paths_and_read_zip_charges_failed_reads() {
        let mut long_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut long_buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            let long_name = format!("OEBPS/{}.xhtml", "d".repeat(MAX_IMPORT_PATH_BYTES));
            zw.start_file(long_name, opts).unwrap();
            zw.finish().unwrap();
        }
        let archive = ZipArchive::new(Cursor::new(long_buf.into_inner())).unwrap();
        let mut warnings = ImportWarningLog::new();
        let err = ZipIndex::build(&archive, &mut warnings)
            .err()
            .expect("entry past MAX_IMPORT_PATH_BYTES must fail");
        assert!(matches!(err, ImportError::ContentLimit(msg) if msg.contains("archive path")));

        let payload = vec![b'Z'; 128 * 1024];
        let mut bad_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut bad_buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zw.start_file("OEBPS/bad.bin", opts).unwrap();
            zw.write_all(&payload).unwrap();
            zw.finish().unwrap();
        }
        let mut bytes = bad_buf.into_inner();
        let marker = b"ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ";
        let pos = bytes
            .windows(marker.len())
            .position(|w| w == marker)
            .expect("stored payload found");
        bytes[pos] ^= 0xFF;

        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let index = ZipIndex::build(&archive, &mut warnings).unwrap();
        let mut budget = ZipBudget {
            remaining_total: 256 * 1024,
            ..ZipBudget::new()
        };
        let mut out = Vec::new();
        assert!(
            read_zip_into(&mut archive, &index, "OEBPS/bad.bin", &mut out, &mut budget).is_err()
        );
        assert!(
            budget.remaining_total <= 128 * 1024,
            "failed CRC read must charge bytes against ZipBudget (remaining={})",
            budget.remaining_total
        );
        let huge_non_ascii = "é".repeat(MAX_IMPORT_PATH_BYTES * 3);
        assert!(index.resolve(&huge_non_ascii).is_none());
    }

    #[test]
    fn sniff_zip_container_handles_u32_local_header_overflow_without_panicking() {
        // Direct u32-bound check so 64-bit host tests also verify zero wasm32 usize overflow.
        for bad_offset in [
            0xffff_fff0u32,
            0xffff_fffcu32,
            0xffff_fffeu32,
            0xffff_ffffu32,
        ] {
            assert_eq!(checked_local_header_bounds(bad_offset, 30, 128), None);
        }
        assert_eq!(checked_local_header_bounds(0, 30, 128), Some((0, 30)));
        assert_eq!(checked_local_header_bounds(99, 30, 128), None);

        // Craft ~120-byte ZIPs with a Stored `mimetype` entry whose CD `local_header_offset`
        // would wrap 32-bit `lh + 30` on wasm32.
        let base = make_zip(&[(
            "mimetype",
            b"application/epub+zip",
            zip::CompressionMethod::Stored,
        )]);
        let cd_pos = base
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .expect("central directory header");
        for bad_offset in [
            0xffff_fff0u32,
            0xffff_fffcu32,
            0xffff_fffeu32,
            0xffff_ffffu32,
        ] {
            let mut crafted = base.clone();
            crafted[cd_pos + 42..cd_pos + 46].copy_from_slice(&bad_offset.to_le_bytes());
            assert_eq!(
                sniff_zip_container(&crafted),
                Ok(ZipContainerKind::OtherZip),
                "crafted offset {bad_offset:#x} must not panic or misclassify"
            );
        }
    }

    #[test]
    fn sniff_zip_container_tolerates_trailing_bytes_and_guards_zip64_sentinels() {
        let epub = make_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                zip::CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                b"<container/>",
                zip::CompressionMethod::Deflated,
            ),
        ]);
        for suffix in [
            vec![0u8; 1],
            b"\r\n".to_vec(),
            vec![0u8; 512],
            [b"PK\x05\x06".as_slice(), &[0xFF; 20]].concat(),
        ] {
            let mut padded = epub.clone();
            padded.extend_from_slice(&suffix);
            assert_eq!(
                sniff_zip_container(&padded),
                Ok(ZipContainerKind::Epub),
                "valid EPUB with {} trailing bytes must sniff cleanly",
                suffix.len()
            );
        }

        // A bogus ZIP64 locator before a non-sentinel standard EOCD must NOT override standard
        // EOCD counts/offsets.
        let mut raw = epub.clone();
        let eocd_pos = raw
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("eocd");
        let eocd_tail = raw.split_off(eocd_pos);
        let z64_offset = raw.len() as u64;
        raw.extend_from_slice(b"PK\x06\x06");
        raw.extend_from_slice(&44u64.to_le_bytes());
        raw.extend_from_slice(&45u16.to_le_bytes());
        raw.extend_from_slice(&45u16.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&999_999u64.to_le_bytes());
        raw.extend_from_slice(&999_999u64.to_le_bytes());
        raw.extend_from_slice(&0u64.to_le_bytes());
        raw.extend_from_slice(&0u64.to_le_bytes());
        raw.extend_from_slice(b"PK\x06\x07");
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&z64_offset.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&eocd_tail); // No 0xFFFF / 0xFFFF_FFFF sentinels!
        assert_eq!(
            sniff_zip_container(&raw),
            Ok(ZipContainerKind::Epub),
            "non-sentinel standard EOCD must ignore unrequested ZIP64 locator"
        );
    }

    #[test]
    fn zip_io_uses_neutral_archive_wording_and_distinguishes_aggregate_budget() {
        let dup_zip = make_zip(&[
            ("a.xml", b"first", zip::CompressionMethod::Stored),
            ("./a.xml", b"second", zip::CompressionMethod::Stored),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(dup_zip)).expect("open zip");
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).expect("build index");
        let w = warnings.into_structured_vec();
        assert_eq!(w.len(), 1);
        assert!(
            w[0].message.starts_with("archive contains duplicate entry"),
            "duplicate entry warning must be format-neutral: {}",
            w[0].message
        );
        assert!(matches!(
            w[0].detail,
            Some(crate::warning_classify::WarningDetail::ArchiveDuplicateEntry { .. })
        ));

        let mut tiny_budget = ZipBudget {
            remaining_total: 2,
            ..ZipBudget::new()
        };
        let mut out = Vec::new();
        let err = read_zip_into(&mut archive, &idx, "a.xml", &mut out, &mut tiny_budget)
            .expect_err("exhausted aggregate ZipBudget must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("aggregate decompressed size limit"),
            "expected aggregate budget distinction, got: {msg}"
        );
        assert!(
            !msg.contains("corrupt or unreadable container"),
            "SizeLimit must report a truthful size error, got: {msg}"
        );

        let budget_10m = ZipBudget::with_limits(10 * 1024 * 1024, 4 * 1024 * 1024);
        assert!(budget_10m.check_container_bytes(10 * 1024 * 1024).is_ok());
        let over = budget_10m
            .check_container_bytes(11 * 1024 * 1024)
            .expect_err("oversized raw ZIP container must be rejected upfront");
        assert_eq!(
            over.reason(),
            Some(crate::error::ErrorReason::ImportSizeLimit)
        );
        assert!(over.to_string().contains("source archive is too large"));
    }
}
