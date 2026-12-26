use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Seek, SeekFrom};

use base64::Engine as _;
use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

use crate::diagnostics::{StructuredWarning, WarningDetail};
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

/// Maximum trailing window scanned for a ZIP End-of-Central-Directory (EOCD) record,
/// matching `zip 9.8.2`'s 64-bit `min_eocd_position` lookback (`size_of::<Zip32CentralDirectoryEnd>()`
/// (32) + `size_of::<Magic>()` (4) + `65_536` = `65_572`, also covering `wasm32`'s `65_564`).
const MAX_EOCD_SCAN_BYTES: usize = 36 + 65_536;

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
///
/// Delegates to [`sniff_zip_container_reader`] over a [`std::io::Cursor`] so byte-slice (WASM)
/// and disk-backed (Native) imports execute the exact same central-directory walker.
pub fn sniff_zip_container(bytes: &[u8]) -> Result<ZipContainerKind, ZipSniffError> {
    let mut cur = std::io::Cursor::new(bytes);
    sniff_zip_container_reader(&mut cur, bytes.len() as u64)
}

/// Opens a ZIP archive pinned to byte-0 (`ArchiveOffset::Known(0)`), eliminating `zip`'s
/// heuristic prepended-offset rescans so [`locate_zip_central_directory`], [`preflight_zip_entries`],
/// [`sniff_zip_container_reader`], and archive opening always agree on the exact same central directory.
pub fn open_zip_archive<R: Read + Seek>(reader: R) -> zip::result::ZipResult<ZipArchive<R>> {
    ZipArchive::with_config(
        zip::read::Config {
            archive_offset: zip::read::ArchiveOffset::Known(0),
        },
        reader,
    )
}

/// Bounded fallback check for valid OPC Word packages whose `officeDocument` part lives outside
/// `word/` (e.g. `custom/dir/main.xml` or root `document.xml`). Reads at most 256 KiB of
/// `[Content_Types].xml` only when `[Content_Types].xml` and `_rels/.rels` are both present.
fn zip_has_wordprocessingml_content_type_reader<R: Read + Seek + ?Sized>(reader: &mut R) -> bool {
    const MAX_CT_SNIFF_BYTES: u64 = 256 * 1024;
    if reader.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let Ok(mut archive) = open_zip_archive(reader) else {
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

/// Locates and validates a ZIP archive's End-of-Central-Directory (and ZIP64 EOCD when sentinel
/// fields are present) in constant memory, matching `zip 9.8.2` candidate geometry before
/// enforcing `max_entries`. Returns `(central_directory_offset, central_directory_size, declared_entries)`.
fn locate_zip_central_directory<R: Read + Seek + ?Sized>(
    reader: &mut R,
    file_len: u64,
    max_entries: usize,
) -> Result<(u64, u64, u64), ZipSniffError> {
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

    let mut found: Option<(u64, u64, u64)> = None;
    let mut too_many_fallback: Option<u64> = None;
    let mut i = tail_len - 22;
    let has_earlier_eocd_sig = |before_idx: usize| -> bool {
        let end = (before_idx + 3).min(tail.len());
        end >= 4 && tail[..end].windows(4).any(|w| w == b"PK\x05\x06")
    };
    loop {
        if tail.get(i..i + 4) == Some(b"PK\x05\x06") {
            let comment_len = usize::from(u16::from_le_bytes([tail[i + 20], tail[i + 21]]));
            if i.checked_add(22)
                .and_then(|n| n.checked_add(comment_len))
                .is_some_and(|end| end <= tail_len)
            {
                let eocd_abs = tail_start + i as u64;
                let disk_number = u16::from_le_bytes([tail[i + 4], tail[i + 5]]);
                let disk_with_cd = u16::from_le_bytes([tail[i + 6], tail[i + 7]]);
                let entries_on_disk = u16::from_le_bytes([tail[i + 8], tail[i + 9]]);
                let entries_16 = u16::from_le_bytes([tail[i + 10], tail[i + 11]]);
                let cd_size_32 =
                    u32::from_le_bytes([tail[i + 12], tail[i + 13], tail[i + 14], tail[i + 15]]);
                let cd_offset_32 =
                    u32::from_le_bytes([tail[i + 16], tail[i + 17], tail[i + 18], tail[i + 19]]);

                // Match `zip 9.8.2` under `ArchiveOffset::Known(0)` (`Zip32CentralDirectoryEnd::may_be_zip64`
                // + `find_central_directory_end`): consult the ZIP64 locator at `eocd_abs - 20`
                // directly from `reader` (even with a 65,535-byte EOCD comment) ONLY when a legacy
                // field carries a ZIP64 sentinel. Once `PK\x06\x07` parses, NEVER fall back to
                // ZIP32, and once a candidate satisfies `Known(0)` acceptance, enforce limits
                // immediately instead of scanning backward to an earlier decoy EOCD.
                let legacy_has_sentinel =
                    entries_16 == u16::MAX || cd_size_32 == u32::MAX || cd_offset_32 == u32::MAX;
                let mut loc_buf = [0u8; 20];
                let has_z64_locator = legacy_has_sentinel
                    && eocd_abs.checked_sub(20).is_some_and(|loc_abs| {
                        reader.seek(SeekFrom::Start(loc_abs)).is_ok()
                            && reader.read_exact(&mut loc_buf).is_ok()
                            && &loc_buf[..4] == b"PK\x06\x07"
                    });

                if has_z64_locator {
                    let loc_abs = eocd_abs - 20;
                    let loc_disk =
                        u32::from_le_bytes([loc_buf[4], loc_buf[5], loc_buf[6], loc_buf[7]]);
                    let z64_off = u64::from_le_bytes([
                        loc_buf[8],
                        loc_buf[9],
                        loc_buf[10],
                        loc_buf[11],
                        loc_buf[12],
                        loc_buf[13],
                        loc_buf[14],
                        loc_buf[15],
                    ]);
                    let loc_total_disks =
                        u32::from_le_bytes([loc_buf[16], loc_buf[17], loc_buf[18], loc_buf[19]]);
                    let mut z64 = [0u8; 56];
                    if loc_total_disks <= 1
                        && z64_off.checked_add(56).is_some_and(|e| e <= loc_abs)
                        && reader.seek(SeekFrom::Start(z64_off)).is_ok()
                        && reader.read_exact(&mut z64).is_ok()
                        && &z64[..4] == b"PK\x06\x06"
                    {
                        let z64_record_size = u64::from_le_bytes([
                            z64[4], z64[5], z64[6], z64[7], z64[8], z64[9], z64[10], z64[11],
                        ]);
                        let z64_disk = u32::from_le_bytes([z64[16], z64[17], z64[18], z64[19]]);
                        let z64_disk_cd = u32::from_le_bytes([z64[20], z64[21], z64[22], z64[23]]);
                        let z64_entries_disk = u64::from_le_bytes([
                            z64[24], z64[25], z64[26], z64[27], z64[28], z64[29], z64[30], z64[31],
                        ]);
                        let z64_entries = u64::from_le_bytes([
                            z64[32], z64[33], z64[34], z64[35], z64[36], z64[37], z64[38], z64[39],
                        ]);
                        let z64_cd_size = u64::from_le_bytes([
                            z64[40], z64[41], z64[42], z64[43], z64[44], z64[45], z64[46], z64[47],
                        ]);
                        let z64_cd_off = u64::from_le_bytes([
                            z64[48], z64[49], z64[50], z64[51], z64[52], z64[53], z64[54], z64[55],
                        ]);
                        if z64_record_size.checked_add(12) == Some(loc_abs - z64_off)
                            && z64_disk == 0
                            && z64_disk_cd == loc_disk
                            && z64_entries_disk == z64_entries
                        {
                            let min_cd_bytes = z64_entries.saturating_mul(46);
                            // Matches `zip 9.8.2` `find_central_directory.rs:449-458` acceptance.
                            if z64_off >= min_cd_bytes.saturating_add(z64_cd_off) {
                                if z64_entries > max_entries as u64 {
                                    return Err(ZipSniffError::TooManyEntries(z64_entries));
                                }
                                if z64_entries == 0 {
                                    if z64_cd_size != 0
                                        || (z64_cd_off != z64_off && has_earlier_eocd_sig(i))
                                    {
                                        return Err(ZipSniffError::Malformed);
                                    }
                                    found = Some((z64_cd_off, 0, 0));
                                    break;
                                }
                                let mut sig = [0u8; 4];
                                if z64_cd_size >= min_cd_bytes
                                    && let Some(cd_end) = z64_cd_off.checked_add(z64_cd_size)
                                    && cd_end <= z64_off
                                    && (cd_end == z64_off || !has_earlier_eocd_sig(i))
                                    && z64_cd_off < z64_off
                                    && reader.seek(SeekFrom::Start(z64_cd_off)).is_ok()
                                    && reader.read_exact(&mut sig).is_ok()
                                    && &sig == b"PK\x01\x02"
                                {
                                    found = Some((z64_cd_off, z64_cd_size, z64_entries));
                                    break;
                                }
                                return Err(ZipSniffError::Malformed);
                            } else if z64_entries > max_entries as u64 {
                                too_many_fallback.get_or_insert(z64_entries);
                            }
                        }
                    }
                } else if disk_number == 0 && disk_with_cd == 0 && entries_on_disk == entries_16 {
                    let total_entries = u64::from(entries_16);
                    let cd_size = u64::from(cd_size_32);
                    let cd_offset = u64::from(cd_offset_32);
                    if total_entries == 0 {
                        // Matches `zip 9.8.2` `find_central_directory.rs:302-310`.
                        if cd_offset <= eocd_abs {
                            if cd_size != 0 || (cd_offset != eocd_abs && has_earlier_eocd_sig(i)) {
                                return Err(ZipSniffError::Malformed);
                            }
                            found = Some((cd_offset, 0, 0));
                            break;
                        }
                    } else if cd_offset.checked_add(4).is_some_and(|e| e <= eocd_abs) {
                        // Matches `zip 9.8.2` `ArchiveOffset::Known(0)` (`find_central_directory.rs:328-333`):
                        // probe `PK\x01\x02` ONLY at `cd_offset` directly. Once confirmed, `Known(0)`
                        // selects this EOCD, so enforce entry, size, and non-abutting fallback
                        // limits immediately rather than letting `zip 9.8.2` fall back to an
                        // earlier cloaked EOCD on a header parse failure.
                        let mut sig = [0u8; 4];
                        if reader.seek(SeekFrom::Start(cd_offset)).is_ok()
                            && reader.read_exact(&mut sig).is_ok()
                            && &sig == b"PK\x01\x02"
                        {
                            if total_entries > max_entries as u64 {
                                return Err(ZipSniffError::TooManyEntries(total_entries));
                            }
                            let min_cd_bytes = total_entries.saturating_mul(46);
                            let Some(cd_end) = cd_offset.checked_add(cd_size) else {
                                return Err(ZipSniffError::Malformed);
                            };
                            if cd_size < min_cd_bytes
                                || cd_end > eocd_abs
                                || (cd_end != eocd_abs && has_earlier_eocd_sig(i))
                            {
                                return Err(ZipSniffError::Malformed);
                            }
                            found = Some((cd_offset, cd_size, total_entries));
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
    found.ok_or_else(|| {
        too_many_fallback.map_or(ZipSniffError::Malformed, ZipSniffError::TooManyEntries)
    })
}

/// Validates a ZIP archive's EOCD and central directory in O(1) memory before constructing a
/// `zip::ZipArchive`, enforcing an exact cap on physical central-directory entries (including
/// duplicate physical filenames that `zip::ZipArchive` deduplicates) and per-entry path lengths.
pub(crate) fn preflight_zip_entries(
    bytes: &[u8],
    max_entries: usize,
) -> Result<usize, ZipSniffError> {
    let mut cursor = std::io::Cursor::new(bytes);
    let (cd_offset, cd_size, declared_entries) =
        locate_zip_central_directory(&mut cursor, bytes.len() as u64, max_entries)?;
    if cd_size == 0 {
        return if declared_entries == 0 {
            Ok(0)
        } else {
            Err(ZipSniffError::Malformed)
        };
    }
    cursor
        .seek(SeekFrom::Start(cd_offset))
        .map_err(|_| ZipSniffError::Malformed)?;
    let mut pos = 0u64;
    let mut hdr = [0u8; 46];
    let mut entry_count = 0usize;
    while pos < cd_size {
        let Some(hdr_end) = pos.checked_add(46) else {
            return Err(ZipSniffError::Malformed);
        };
        if hdr_end > cd_size {
            return Err(ZipSniffError::Malformed);
        }
        cursor
            .read_exact(&mut hdr)
            .map_err(|_| ZipSniffError::Malformed)?;
        if &hdr[..4] != b"PK\x01\x02" {
            return Err(ZipSniffError::Malformed);
        }
        entry_count += 1;
        if entry_count > max_entries {
            return Err(ZipSniffError::TooManyEntries(entry_count as u64));
        }
        let name_len = usize::from(u16::from_le_bytes([hdr[28], hdr[29]]));
        let extra_len = u64::from(u16::from_le_bytes([hdr[30], hdr[31]]));
        let comment_len = u64::from(u16::from_le_bytes([hdr[32], hdr[33]]));
        if name_len > MAX_IMPORT_PATH_BYTES {
            return Err(ZipSniffError::PathTooLong);
        }
        let skip_len = (name_len as u64)
            .checked_add(extra_len)
            .and_then(|n| n.checked_add(comment_len))
            .ok_or(ZipSniffError::Malformed)?;
        let next_pos = hdr_end
            .checked_add(skip_len)
            .ok_or(ZipSniffError::Malformed)?;
        if next_pos > cd_size {
            return Err(ZipSniffError::Malformed);
        }
        cursor
            .seek(SeekFrom::Current(skip_len as i64))
            .map_err(|_| ZipSniffError::Malformed)?;
        pos = next_pos;
    }
    if entry_count as u64 != declared_entries {
        return Err(ZipSniffError::Malformed);
    }
    Ok(entry_count)
}

/// Streaming ZIP EOCD + central-directory pre-check and container classifier.
///
/// Inspects only the 4-byte magic header, trailing EOCD window, and central-directory entries
/// one by one (skipping extra fields and entry comments via seek without materializing the full
/// central directory in RAM) so both WASM byte slices and 1 GiB+ disk-backed archives classify
/// identically in O(1) memory.
pub fn sniff_zip_container_reader<R: Read + Seek + ?Sized>(
    reader: &mut R,
    file_len: u64,
) -> Result<ZipContainerKind, ZipSniffError> {
    let (cd_offset, cd_size, declared_entries) =
        locate_zip_central_directory(reader, file_len, MAX_IMPORT_ZIP_ENTRIES)?;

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
    // Defer any stored `mimetype` local-header read until after the buffered CD walk so the
    // sequential BufReader never flushes its buffer mid-walk.
    let mut stored_mimetype_loc: Option<(u32, u32)> = None;

    if cd_size > 0 {
        reader
            .seek(SeekFrom::Start(cd_offset))
            .map_err(|_| ZipSniffError::Malformed)?;
        let mut cd_reader = BufReader::with_capacity(64 * 1024, &mut *reader);
        let mut pos = 0u64;
        let mut hdr = [0u8; 46];
        let mut name_buf: Vec<u8> = Vec::with_capacity(256);

        while pos < cd_size {
            let Some(hdr_end) = pos.checked_add(46) else {
                return Err(ZipSniffError::Malformed);
            };
            if hdr_end > cd_size {
                return Err(ZipSniffError::Malformed);
            }
            cd_reader
                .read_exact(&mut hdr)
                .map_err(|_| ZipSniffError::Malformed)?;
            if &hdr[..4] != b"PK\x01\x02" {
                return Err(ZipSniffError::Malformed);
            }
            entry_count += 1;
            if entry_count > MAX_IMPORT_ZIP_ENTRIES {
                return Err(ZipSniffError::TooManyEntries(entry_count as u64));
            }
            let compression_method = u16::from_le_bytes([hdr[10], hdr[11]]);
            let comp_size = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
            let uncomp_size = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
            let name_len = usize::from(u16::from_le_bytes([hdr[28], hdr[29]]));
            let extra_len = u64::from(u16::from_le_bytes([hdr[30], hdr[31]]));
            let comment_len = u64::from(u16::from_le_bytes([hdr[32], hdr[33]]));
            let local_header_offset = u32::from_le_bytes([hdr[42], hdr[43], hdr[44], hdr[45]]);
            if name_len > MAX_IMPORT_PATH_BYTES {
                return Err(ZipSniffError::PathTooLong);
            }
            let name_end = hdr_end
                .checked_add(name_len as u64)
                .ok_or(ZipSniffError::Malformed)?;
            let skip_len = extra_len
                .checked_add(comment_len)
                .ok_or(ZipSniffError::Malformed)?;
            let next_pos = name_end
                .checked_add(skip_len)
                .ok_or(ZipSniffError::Malformed)?;
            if next_pos > cd_size {
                return Err(ZipSniffError::Malformed);
            }

            name_buf.resize(name_len, 0);
            cd_reader
                .read_exact(&mut name_buf)
                .map_err(|_| ZipSniffError::Malformed)?;
            if skip_len > 0 {
                cd_reader
                    .seek_relative(skip_len as i64)
                    .map_err(|_| ZipSniffError::Malformed)?;
            }

            let name = strip_leading_slash_dot(&name_buf);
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
            {
                stored_mimetype_loc = Some((local_header_offset, comp_size));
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
    }

    if let Some((local_header_offset, comp_size)) = stored_mimetype_loc
        && let Some(payload) =
            read_stored_mimetype_payload_reader(reader, local_header_offset, comp_size, file_len)
    {
        if payload == b"application/epub+zip" {
            has_epub_mimetype = true;
        } else if payload.starts_with(b"application/vnd.oasis.opendocument.") {
            has_odt_mimetype = true;
        }
    }
    if entry_count as u64 != declared_entries {
        return Err(ZipSniffError::Malformed);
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
    local_header_offset: u32,
    comp_size: u32,
    file_len: u64,
) -> Option<Vec<u8>> {
    let (lh, lh_end) = checked_local_header_bounds(local_header_offset, 30, file_len)?;
    reader.seek(SeekFrom::Start(lh)).ok()?;
    let mut header = [0u8; 30];
    reader.read_exact(&mut header).ok()?;
    if &header[..4] != b"PK\x03\x04" {
        return None;
    }
    let lh_name_len = u64::from(u16::from_le_bytes([header[26], header[27]]));
    let lh_extra_len = u64::from(u16::from_le_bytes([header[28], header[29]]));
    let data_start = lh_end.checked_add(lh_name_len)?.checked_add(lh_extra_len)?;
    let data_end = data_start.checked_add(u64::from(comp_size))?;
    if data_end > file_len {
        return None;
    }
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

/// Overflow-safe bounds check for a 32-bit ZIP local-file-header offset on both 32-bit (`wasm32`)
/// and 64-bit targets. Returns `Some((lh, lh_end))` only when `offset + header_len` does not
/// overflow `u32` and sits inside `0..=file_len`.
fn checked_local_header_bounds(
    local_header_offset: u32,
    header_len: u32,
    file_len: u64,
) -> Option<(u64, u64)> {
    if local_header_offset == u32::MAX {
        return None;
    }
    let end_u32 = local_header_offset.checked_add(header_len)?;
    let start = u64::from(local_header_offset);
    let end = u64::from(end_u32);
    if end > file_len {
        return None;
    }
    Some((start, end))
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

    /// Creates a budget sized for the active host runtime (`2,112 MiB` total / `256 MiB` media
    /// entry on 64-bit native; `256 MiB` / `64 MiB` on `wasm32`).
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

#[derive(Debug, Clone)]
struct ZipEntryRef {
    index: usize,
    raw_name: String,
    central_header_start: u64,
}

/// Pre-indexed ZIP entries preserving exact normalized members (preferring the LAST physical
/// central-directory occurrence by `central_header_start`) while falling back to Unicode NFC
/// aliases when no exact member spelling matches.
pub struct ZipIndex {
    exact: HashMap<String, ZipEntryRef>,
    /// Populated only for entries whose NFC form differs from their normalized path (e.g. NFD or
    /// compatibility code points like U+212A Kelvin Sign), keeping ASCII-only archives zero-cost.
    by_nfc: HashMap<String, ZipEntryRef>,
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
        let mut exact: HashMap<String, ZipEntryRef> = HashMap::with_capacity(archive.len());
        let mut by_nfc: HashMap<String, ZipEntryRef> = HashMap::new();
        let mut warned_dups: HashSet<String> = HashSet::new();
        for idx in 0..archive.len() {
            let Some(Ok(name_cow)) = archive.name_for_index(idx) else {
                continue;
            };
            let raw_name = name_cow.into_owned();
            if raw_name.len() > MAX_IMPORT_PATH_BYTES {
                return Err(ImportError::ContentLimit(format!(
                    "source exceeds import content limit (maximum {MAX_IMPORT_PATH_BYTES} bytes per archive path); simplify or repack the source archive first"
                )));
            }
            if raw_name.ends_with('/') {
                continue;
            }
            // `zip::ZipArchive` deduplicates identical raw filenames in place while keeping the
            // last physical entry's metadata (including its `central_header_start` byte offset).
            // Comparing `central_header_start` therefore recovers true central-directory order
            // even across 3+ entry alias cycles (`a`, `./a`, `a`).
            let central_header_start = archive
                .by_index_data(idx)
                .map(|entry| entry.central_header_start())
                .unwrap_or(idx as u64);
            let normalized = normalize_path_cow(&raw_name).into_owned();
            let nfc_alias = if normalized.is_ascii() {
                None
            } else {
                let nfc: String = normalized.nfc().collect();
                (nfc != normalized).then_some(nfc)
            };
            let candidate = ZipEntryRef {
                index: idx,
                raw_name,
                central_header_start,
            };
            let nfc_key = nfc_alias.as_deref().unwrap_or(&normalized);
            let prior = exact
                .get(&normalized)
                .or_else(|| exact.get(nfc_key))
                .or_else(|| by_nfc.get(nfc_key));
            if let Some(existing) = prior
                && warned_dups.insert(nfc_key.to_owned())
            {
                let display = if candidate.central_header_start >= existing.central_header_start {
                    &candidate.raw_name
                } else {
                    &existing.raw_name
                };
                warnings.push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::ArchiveDuplicateEntry {
                        entry: short_path(display).into_owned(),
                    })
                });
            }
            if let Some(nfc_str) = nfc_alias {
                match by_nfc.get_mut(&nfc_str) {
                    None => {
                        by_nfc.insert(nfc_str, candidate.clone());
                    }
                    Some(existing)
                        if candidate.central_header_start >= existing.central_header_start =>
                    {
                        *existing = candidate.clone();
                    }
                    Some(_) => {}
                }
            }
            match exact.get_mut(&normalized) {
                None => {
                    exact.insert(normalized, candidate);
                }
                Some(existing)
                    if candidate.central_header_start >= existing.central_header_start =>
                {
                    *existing = candidate;
                }
                Some(_) => {}
            }
        }
        Ok(Self { exact, by_nfc })
    }

    fn resolve_entry(&self, normalized_path: &str) -> Option<&ZipEntryRef> {
        // Any archive entry in `self` is <= MAX_IMPORT_PATH_BYTES; NFC cannot shrink a valid UTF-8
        // path by more than ~4x, so longer lookups can never match and skip NFC allocation in O(1).
        if normalized_path.len() > MAX_IMPORT_PATH_BYTES * 4 {
            return None;
        }
        if let Some(hit) = self.exact.get(normalized_path) {
            return Some(hit);
        }
        if normalized_path.is_ascii() {
            return self.by_nfc.get(normalized_path);
        }
        // Handles both non-ASCII NFD->NFC aliases and non-ASCII characters whose NFC form is pure
        // ASCII (such as U+212A Kelvin Sign `K` -> ASCII `K`).
        let key: String = normalized_path.nfc().collect();
        self.exact.get(&key).or_else(|| self.by_nfc.get(&key))
    }

    pub fn resolve<'a>(&'a self, normalized_path: &'a str) -> Option<&'a str> {
        self.resolve_entry(normalized_path)
            .map(|entry| entry.raw_name.as_str())
    }

    pub fn resolve_index(&self, normalized_path: &str) -> Option<usize> {
        self.resolve_entry(normalized_path).map(|entry| entry.index)
    }

    /// The one name of the archive member that `normalized_path` reaches, with `/` between its
    /// parts: links that spell the member in another Unicode form get the same name, so the name
    /// can be the key of a table. A path that reaches no member keeps its own.
    pub fn canonical_path(&self, normalized_path: String) -> String {
        let member = self
            .resolve(&normalized_path)
            .filter(|member| *member != normalized_path)
            .map(normalize_path);
        member.unwrap_or(normalized_path)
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
    let idx = zip_index.resolve_index(&normalized).ok_or_else(|| {
        ImportError::InvalidArchive(format!(
            "{}: specified file not found in archive",
            short_path(&normalized)
        ))
    })?;
    let file = archive
        .by_index(idx)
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
                StructuredWarning::from(WarningDetail::EpubLegacyEncoding {
                    path: short_path(path).into_owned(),
                })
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
        StructuredWarning::from(WarningDetail::EpubLegacyEncoding {
            path: short_path(path).into_owned(),
        })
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

    /// Every spelling of a member has the name of the member, and a name stays as it is when it is
    /// looked up again, so it can be a key.
    #[test]
    fn every_spelling_of_a_member_has_one_canonical_path() {
        const NFC: &str = "OEBPS/n\u{f3}tas.xhtml";
        const NFD: &str = "OEBPS/no\u{301}tas.xhtml";
        let canonical = |members: &[&str], path: &str| {
            let entries: Vec<_> = members
                .iter()
                .map(|name| (*name, &b"x"[..], zip::CompressionMethod::Stored))
                .collect();
            let archive = ZipArchive::new(Cursor::new(make_zip(&entries))).unwrap();
            let index = ZipIndex::build(&archive, &mut ImportWarningLog::new()).unwrap();
            let name = index.canonical_path(path.to_string());
            assert_eq!(index.canonical_path(name.clone()), name);
            name
        };
        for member in [NFC, NFD] {
            assert_eq!(canonical(&[member], NFC), member);
            assert_eq!(canonical(&[member], NFD), member);
            // Two members are two files, each under its own name.
            assert_eq!(canonical(&[NFC, NFD], member), member);
        }
        assert_eq!(
            canonical(&["OEBPS\\a.xhtml"], "OEBPS/a.xhtml"),
            "OEBPS/a.xhtml"
        );
        assert_eq!(canonical(&["a.xhtml"], "missing.xhtml"), "missing.xhtml");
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

        // With a ZIP64 sentinel (`entries_16 == u16::MAX`), the same valid ZIP64 locator + EOCD64
        // MUST be consulted and enforce the declared entry count before opening ZipArchive.
        let mut sentinel_raw = raw.clone();
        let eocd_start = sentinel_raw.len() - eocd_tail.len();
        sentinel_raw[eocd_start + 8..eocd_start + 10].copy_from_slice(&u16::MAX.to_le_bytes());
        sentinel_raw[eocd_start + 10..eocd_start + 12].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(
            sniff_zip_container(&sentinel_raw),
            Err(ZipSniffError::TooManyEntries(999_999)),
            "sentinel EOCD must enforce ZIP64 central-directory entry count"
        );

        // Differential check 1: a valid EPUB whose comment ends with a fake sentinel EOCD
        // carrying impossible offset/size and no ZIP64 locator must open identically in both
        // `zip::ZipArchive::new` and `sniff_zip_container` (never prematurely returning TooManyEntries).
        let mut fake_sentinel_eocd = [0u8; 22];
        fake_sentinel_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        fake_sentinel_eocd[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        fake_sentinel_eocd[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        fake_sentinel_eocd[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        fake_sentinel_eocd[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut comment_epub = epub.clone();
        let ce_pos = comment_epub
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("eocd");
        comment_epub[ce_pos + 20..ce_pos + 22]
            .copy_from_slice(&(fake_sentinel_eocd.len() as u16).to_le_bytes());
        comment_epub.extend_from_slice(&fake_sentinel_eocd);
        assert!(ZipArchive::new(Cursor::new(&comment_epub)).is_ok());
        assert_eq!(
            sniff_zip_container(&comment_epub),
            Ok(ZipContainerKind::Epub),
            "impossible sentinel EOCD inside comment must be skipped identically to zip::ZipArchive"
        );

        // Differential check 2: a 257-entry ZIP followed by a forged ZIP64 tail claiming 0 entries
        // starting 1 byte past `z64_off` is skipped by `zip::ZipArchive` (opening the 257 entries)
        // and MUST also be skipped by `preflight_zip_entries` so the 257-entry limit still fires.
        let mut many_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut many_buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for idx in 0..257 {
                zw.start_file(format!("f{idx}.txt"), opts).unwrap();
                zw.write_all(b"x").unwrap();
            }
            zw.finish().unwrap();
        }
        let mut forged_z64 = many_buf.into_inner();
        let forged_z64_off = forged_z64.len() as u64;
        forged_z64.extend_from_slice(b"PK\x06\x06");
        forged_z64.extend_from_slice(&44u64.to_le_bytes());
        forged_z64.extend_from_slice(&45u16.to_le_bytes());
        forged_z64.extend_from_slice(&45u16.to_le_bytes());
        forged_z64.extend_from_slice(&0u32.to_le_bytes());
        forged_z64.extend_from_slice(&0u32.to_le_bytes());
        forged_z64.extend_from_slice(&0u64.to_le_bytes());
        forged_z64.extend_from_slice(&0u64.to_le_bytes());
        forged_z64.extend_from_slice(&0u64.to_le_bytes());
        forged_z64.extend_from_slice(&(forged_z64_off + 1).to_le_bytes()); // past z64_off!
        forged_z64.extend_from_slice(b"PK\x06\x07");
        forged_z64.extend_from_slice(&0u32.to_le_bytes());
        forged_z64.extend_from_slice(&forged_z64_off.to_le_bytes());
        forged_z64.extend_from_slice(&1u32.to_le_bytes());
        let mut forged_tail_eocd = [0u8; 22];
        forged_tail_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        forged_tail_eocd[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        forged_tail_eocd[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        forged_z64.extend_from_slice(&forged_tail_eocd);
        assert_eq!(
            ZipArchive::new(Cursor::new(&forged_z64)).unwrap().len(),
            257
        );
        assert_eq!(
            preflight_zip_entries(&forged_z64, 256),
            Err(ZipSniffError::TooManyEntries(257)),
            "forged empty ZIP64 with cd_offset > z64_off must not hide earlier 257-entry directory"
        );

        // Differential check 3: valid ZIP64 EPUB with a maximum-length 65,535-byte EOCD comment
        // places PK\x06\x07 before the trailing 65,557-byte window; direct seek must still find it.
        let mut max_comment_z64 = epub.clone();
        let e_pos = max_comment_z64
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("eocd");
        let real_cd_size = u32::from_le_bytes([
            max_comment_z64[e_pos + 12],
            max_comment_z64[e_pos + 13],
            max_comment_z64[e_pos + 14],
            max_comment_z64[e_pos + 15],
        ]);
        let real_cd_off = u32::from_le_bytes([
            max_comment_z64[e_pos + 16],
            max_comment_z64[e_pos + 17],
            max_comment_z64[e_pos + 18],
            max_comment_z64[e_pos + 19],
        ]);
        let real_entries =
            u16::from_le_bytes([max_comment_z64[e_pos + 10], max_comment_z64[e_pos + 11]]);
        max_comment_z64.truncate(e_pos);
        let z64_pos = max_comment_z64.len() as u64;
        max_comment_z64.extend_from_slice(b"PK\x06\x06");
        max_comment_z64.extend_from_slice(&44u64.to_le_bytes());
        max_comment_z64.extend_from_slice(&45u16.to_le_bytes());
        max_comment_z64.extend_from_slice(&45u16.to_le_bytes());
        max_comment_z64.extend_from_slice(&0u32.to_le_bytes());
        max_comment_z64.extend_from_slice(&0u32.to_le_bytes());
        max_comment_z64.extend_from_slice(&u64::from(real_entries).to_le_bytes());
        max_comment_z64.extend_from_slice(&u64::from(real_entries).to_le_bytes());
        max_comment_z64.extend_from_slice(&u64::from(real_cd_size).to_le_bytes());
        max_comment_z64.extend_from_slice(&u64::from(real_cd_off).to_le_bytes());
        max_comment_z64.extend_from_slice(b"PK\x06\x07");
        max_comment_z64.extend_from_slice(&0u32.to_le_bytes());
        max_comment_z64.extend_from_slice(&z64_pos.to_le_bytes());
        max_comment_z64.extend_from_slice(&1u32.to_le_bytes());
        let mut max_eocd = [0u8; 22];
        max_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        max_eocd[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        max_eocd[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        max_eocd[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        max_eocd[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        max_eocd[20..22].copy_from_slice(&u16::MAX.to_le_bytes());
        max_comment_z64.extend_from_slice(&max_eocd);
        max_comment_z64.extend(std::iter::repeat_n(b'c', usize::from(u16::MAX)));
        assert!(ZipArchive::new(Cursor::new(&max_comment_z64)).is_ok());
        assert_eq!(
            sniff_zip_container(&max_comment_z64),
            Ok(ZipContainerKind::Epub),
            "valid ZIP64 archive with 65,535-byte EOCD comment must locate PK\\x06\\x07 via direct seek"
        );

        // Differential check 4 (Vector A): ZIP32 with 300 entries whose trailing EOCD sets an
        // undersized `cd_size = 10` (after an earlier valid 1-entry decoy EOCD) MUST be rejected
        // immediately rather than falling back to the decoy EOCD.
        let mut vec_a = make_zip(&[("decoy.txt", b"ok", zip::CompressionMethod::Stored)]);
        let decoy_len = vec_a.len();
        let mut big_cd_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut big_cd_buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for idx in 0..300 {
                zw.start_file(format!("f{idx}.txt"), opts).unwrap();
                zw.write_all(b"x").unwrap();
            }
            zw.finish().unwrap();
        }
        let big_bytes = big_cd_buf.into_inner();
        let big_eocd = big_bytes
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .expect("big eocd");
        let big_cd_off = u32::from_le_bytes([
            big_bytes[big_eocd + 16],
            big_bytes[big_eocd + 17],
            big_bytes[big_eocd + 18],
            big_bytes[big_eocd + 19],
        ]);
        let shifted_cd_off = (decoy_len as u32) + big_cd_off;
        vec_a.extend_from_slice(&big_bytes);
        let tail_eocd = decoy_len + big_eocd;
        vec_a[tail_eocd + 12..tail_eocd + 16].copy_from_slice(&10u32.to_le_bytes()); // undersized cd_size!
        vec_a[tail_eocd + 16..tail_eocd + 20].copy_from_slice(&shifted_cd_off.to_le_bytes());
        assert_eq!(
            preflight_zip_entries(&vec_a, 256),
            Err(ZipSniffError::TooManyEntries(300)),
            "undersized cd_size on a real 300-entry EOCD must not fall back to an earlier 1-entry decoy"
        );

        // Differential check 5 (Vector B): shifted `archive_offset > 0` ZIP64 prepended with
        // `PK\x03\x04` junk is ignored identically by `open_zip_archive` (Known(0)) and preflight.
        let mut shifted_prefix = b"PK\x03\x04".to_vec();
        shifted_prefix.extend(std::iter::repeat_n(0u8, 96));
        let mut vec_b = shifted_prefix;
        vec_b.extend_from_slice(&max_comment_z64);
        assert!(open_zip_archive(Cursor::new(&vec_b)).is_err());
        assert!(preflight_zip_entries(&vec_b, 256).is_err());

        // Differential check 6 (Vector C): trailing fake `PK\x06\x07` + sentinel `PK\x05\x06`
        // whose EOCD64 fails validation MUST NOT fall back to legacy ZIP32 fields (`entries_16 = 65535`).
        let mut vec_c = epub.clone();
        vec_c.extend_from_slice(b"PK\x06\x07");
        vec_c.extend_from_slice(&0u32.to_le_bytes());
        vec_c.extend_from_slice(&0u64.to_le_bytes()); // points at PK\x03\x04, NOT PK\x06\x06!
        vec_c.extend_from_slice(&1u32.to_le_bytes());
        let mut vec_c_eocd = [0u8; 22];
        vec_c_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        vec_c_eocd[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        vec_c_eocd[10..12].copy_from_slice(&u16::MAX.to_le_bytes());
        vec_c_eocd[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        vec_c_eocd[16..20].copy_from_slice(&0u32.to_le_bytes());
        vec_c.extend_from_slice(&vec_c_eocd);
        assert!(open_zip_archive(Cursor::new(&vec_c)).is_ok());
        assert_eq!(
            sniff_zip_container(&vec_c),
            Ok(ZipContainerKind::Epub),
            "invalid EOCD64 after parsed PK\\x06\\x07 must skip cleanly without falling back to ZIP32"
        );

        // Differential check 7 (non-abutting EOCD fallback cloak at 65,565 bytes back):
        // valid 300-entry ZIP ending with EOCD1, followed by 65,472 zero bytes, a 48-byte CDFH
        // carrying a truncated extra field `[0x01, 0x00]`, 1 padding byte, and non-abutting EOCD2
        // declaring entries=1, cd_size=48. EOCD1 sits at `file_len - 65_565` (inside `zip 9.8.2`'s
        // 65,572-byte 64-bit lookback). Preflight and sniffer MUST reject via `has_earlier_eocd_sig`.
        let mut cloak = big_bytes.clone();
        cloak.extend(std::iter::repeat_n(0u8, 65_472));
        let decoy_cd_off = cloak.len() as u32;
        let mut decoy_cdfh = [0u8; 48];
        decoy_cdfh[0..4].copy_from_slice(b"PK\x01\x02");
        decoy_cdfh[30..32].copy_from_slice(&2u16.to_le_bytes()); // extra_len = 2
        decoy_cdfh[46..48].copy_from_slice(&[0x01, 0x00]); // truncated ZIP64 extra field
        cloak.extend_from_slice(&decoy_cdfh);
        cloak.push(0x00); // 1 padding byte makes EOCD2 non-abutting!
        let mut eocd2 = [0u8; 22];
        eocd2[0..4].copy_from_slice(b"PK\x05\x06");
        eocd2[8..10].copy_from_slice(&1u16.to_le_bytes());
        eocd2[10..12].copy_from_slice(&1u16.to_le_bytes());
        eocd2[12..16].copy_from_slice(&(decoy_cdfh.len() as u32).to_le_bytes());
        eocd2[16..20].copy_from_slice(&decoy_cd_off.to_le_bytes());
        cloak.extend_from_slice(&eocd2);
        assert_eq!(
            preflight_zip_entries(&cloak, 256),
            Err(ZipSniffError::Malformed),
            "non-abutting decoy EOCD over an earlier EOCD within 65,572 B must be rejected"
        );
        assert_eq!(
            sniff_zip_container(&cloak),
            Err(ZipSniffError::Malformed),
            "sniffer must reject non-abutting decoy EOCD over an earlier EOCD within 65,572 B"
        );

        // Differential check 8 (`entry_count != declared_entries` on a single-EOCD archive):
        // one 94-byte CDFH (`name_len = 48`) paired with an abutting EOCD declaring 2 entries.
        let mut mismatch = b"PK\x03\x04".to_vec();
        let mm_cd_off = mismatch.len() as u32;
        let mut cdfh_94 = [0u8; 94];
        cdfh_94[0..4].copy_from_slice(b"PK\x01\x02");
        cdfh_94[28..30].copy_from_slice(&48u16.to_le_bytes()); // name_len = 48 -> 46 + 48 = 94
        cdfh_94[46..94].fill(b'a');
        mismatch.extend_from_slice(&cdfh_94);
        let mut mm_eocd = [0u8; 22];
        mm_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        mm_eocd[8..10].copy_from_slice(&2u16.to_le_bytes());
        mm_eocd[10..12].copy_from_slice(&2u16.to_le_bytes());
        mm_eocd[12..16].copy_from_slice(&94u32.to_le_bytes());
        mm_eocd[16..20].copy_from_slice(&mm_cd_off.to_le_bytes());
        mismatch.extend_from_slice(&mm_eocd);
        assert_eq!(
            preflight_zip_entries(&mismatch, 256),
            Err(ZipSniffError::Malformed),
            "CD with 1 physical entry when EOCD declares 2 must be rejected"
        );
        assert_eq!(
            sniff_zip_container(&mismatch),
            Err(ZipSniffError::Malformed),
            "sniffer must reject CD with fewer entries than declared"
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

    #[test]
    fn zip_index_resolves_last_alias_in_both_orders_and_avoids_false_nfc_duplicates() {
        // 1. Single NFC non-ASCII filename must NOT emit a duplicate warning.
        let single_nfc = make_zip(&[("café.xhtml", b"ok", zip::CompressionMethod::Stored)]);
        let archive = ZipArchive::new(std::io::Cursor::new(single_nfc)).expect("open zip");
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).expect("build index");
        assert!(
            warnings.into_structured_vec().is_empty(),
            "single NFC entry must not trigger archive_duplicate_entry"
        );
        assert_eq!(idx.resolve("café.xhtml"), Some("café.xhtml"));
        assert_eq!(idx.resolve("cafe\u{0301}.xhtml"), Some("café.xhtml"));

        // 2. `./chapter.xhtml` followed by `chapter.xhtml` must resolve to `chapter.xhtml` (last).
        let alias_then_canon = make_zip(&[
            ("./chapter.xhtml", b"WRONG", zip::CompressionMethod::Stored),
            ("chapter.xhtml", b"CORRECT", zip::CompressionMethod::Stored),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(alias_then_canon)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        assert_eq!(idx.resolve("chapter.xhtml"), Some("chapter.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "chapter.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"CORRECT");

        // 3. `chapter.xhtml` followed by `./chapter.xhtml` must resolve to `./chapter.xhtml` (last).
        let canon_then_alias = make_zip(&[
            ("chapter.xhtml", b"WRONG", zip::CompressionMethod::Stored),
            (
                "./chapter.xhtml",
                b"CORRECT",
                zip::CompressionMethod::Stored,
            ),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(canon_then_alias)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        assert_eq!(idx.resolve("chapter.xhtml"), Some("./chapter.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "chapter.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"CORRECT");

        // 4. Distinct NFC + NFD members emit one collision warning while keeping each exact
        //    spelling addressable (matching `every_spelling_of_a_member_has_one_canonical_path`),
        //    and a lone NFD member still resolves via its NFC spelling.
        let nfc_nfd = make_zip(&[
            ("café.xhtml", b"FIRST", zip::CompressionMethod::Stored),
            (
                "cafe\u{0301}.xhtml",
                b"SECOND",
                zip::CompressionMethod::Stored,
            ),
        ]);
        let archive = ZipArchive::new(std::io::Cursor::new(nfc_nfd)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        assert_eq!(idx.resolve("café.xhtml"), Some("café.xhtml"));
        assert_eq!(
            idx.resolve("cafe\u{0301}.xhtml"),
            Some("cafe\u{0301}.xhtml")
        );
        let lone_nfd = make_zip(&[(
            "cafe\u{0301}.xhtml",
            b"ONLY",
            zip::CompressionMethod::Stored,
        )]);
        let archive = ZipArchive::new(std::io::Cursor::new(lone_nfd)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert!(warnings.into_structured_vec().is_empty());
        assert_eq!(idx.resolve("café.xhtml"), Some("cafe\u{0301}.xhtml"));

        // 5. Three-entry alias cycle (`chapter.xhtml`, `./chapter.xhtml`, `chapter.xhtml`):
        //    `zip::ZipArchive` deduplicates identical raw keys in place while keeping the last
        //    physical `central_header_start`; the final occurrence (`Prose 2`) must still win.
        fn ieee_crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn make_raw_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
            let mut raw = Vec::new();
            let mut cd = Vec::new();
            for &(name, data) in entries {
                let nb = name.as_bytes();
                let crc = ieee_crc32(data);
                let flags: u16 = if name.is_ascii() { 0 } else { 0x0800 };
                let local_off = raw.len() as u32;
                raw.extend_from_slice(b"PK\x03\x04");
                raw.extend_from_slice(&20u16.to_le_bytes());
                raw.extend_from_slice(&flags.to_le_bytes());
                raw.extend_from_slice(&0u16.to_le_bytes());
                raw.extend_from_slice(&0u32.to_le_bytes());
                raw.extend_from_slice(&crc.to_le_bytes());
                raw.extend_from_slice(&(data.len() as u32).to_le_bytes());
                raw.extend_from_slice(&(data.len() as u32).to_le_bytes());
                raw.extend_from_slice(&(nb.len() as u16).to_le_bytes());
                raw.extend_from_slice(&0u16.to_le_bytes());
                raw.extend_from_slice(nb);
                raw.extend_from_slice(data);

                cd.extend_from_slice(b"PK\x01\x02");
                cd.extend_from_slice(&20u16.to_le_bytes());
                cd.extend_from_slice(&20u16.to_le_bytes());
                cd.extend_from_slice(&flags.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u32.to_le_bytes());
                cd.extend_from_slice(&crc.to_le_bytes());
                cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
                cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
                cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u16.to_le_bytes());
                cd.extend_from_slice(&0u32.to_le_bytes());
                cd.extend_from_slice(&local_off.to_le_bytes());
                cd.extend_from_slice(nb);
            }
            let cd_off = raw.len() as u32;
            let cd_len = cd.len() as u32;
            let count = entries.len() as u16;
            raw.extend_from_slice(&cd);
            raw.extend_from_slice(b"PK\x05\x06");
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(&count.to_le_bytes());
            raw.extend_from_slice(&count.to_le_bytes());
            raw.extend_from_slice(&cd_len.to_le_bytes());
            raw.extend_from_slice(&cd_off.to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw
        }

        let three_entry = make_raw_stored_zip(&[
            ("chapter.xhtml", b"Prose 0"),
            ("./chapter.xhtml", b"Prose 1"),
            ("chapter.xhtml", b"Prose 2"),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(three_entry)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        assert_eq!(idx.resolve("chapter.xhtml"), Some("chapter.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "chapter.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"Prose 2");

        // 6. Reverse 3-entry cycle (`./chapter.xhtml`, `chapter.xhtml`, `./chapter.xhtml`) must
        //    likewise read the final physical occurrence.
        let reverse_three = make_raw_stored_zip(&[
            ("./chapter.xhtml", b"Prose 0"),
            ("chapter.xhtml", b"Prose 1"),
            ("./chapter.xhtml", b"Prose 2"),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(reverse_three)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "chapter.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"Prose 2");

        // 7. Non-ASCII input whose NFC normalization is pure ASCII (U+212A Kelvin Sign -> `K`)
        //    keeps distinct members addressable under their own exact spelling while emitting one
        //    collision warning, and falls back across spellings when only one member exists.
        let kelvin_then_ascii = make_zip(&[
            ("\u{212A}.xhtml", b"KELVIN", zip::CompressionMethod::Stored),
            ("K.xhtml", b"ASCII_K", zip::CompressionMethod::Stored),
        ]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(kelvin_then_ascii)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert_eq!(warnings.into_structured_vec().len(), 1);
        assert_eq!(idx.resolve("\u{212A}.xhtml"), Some("\u{212A}.xhtml"));
        assert_eq!(idx.resolve("K.xhtml"), Some("K.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "\u{212A}.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"KELVIN");

        let kelvin_only = make_zip(&[(
            "\u{212A}.xhtml",
            b"ONLY_KELVIN",
            zip::CompressionMethod::Stored,
        )]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(kelvin_only)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert!(warnings.into_structured_vec().is_empty());
        assert_eq!(idx.resolve("K.xhtml"), Some("\u{212A}.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "K.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"ONLY_KELVIN");

        let ascii_only = make_zip(&[("K.xhtml", b"ONLY_K", zip::CompressionMethod::Stored)]);
        let mut archive = ZipArchive::new(std::io::Cursor::new(ascii_only)).unwrap();
        let mut warnings = ImportWarningLog::new();
        let idx = ZipIndex::build(&archive, &mut warnings).unwrap();
        assert!(warnings.into_structured_vec().is_empty());
        assert_eq!(idx.resolve("\u{212A}.xhtml"), Some("K.xhtml"));
        let mut out = Vec::new();
        let mut budget = ZipBudget::new();
        read_zip_into(&mut archive, &idx, "\u{212A}.xhtml", &mut out, &mut budget).unwrap();
        assert_eq!(out, b"ONLY_K");
    }

    #[test]
    fn sniff_zip_container_handles_large_central_directory_comments_identically() {
        // Build a valid stored ZIP with 600 entries x 60 KiB entry comments (~36 MiB CD,
        // exceeding the former 32 MiB reader-only cliff).
        let mut raw = Vec::with_capacity(37 * 1024 * 1024);
        let mut cd = Vec::with_capacity(37 * 1024 * 1024);
        let comment = vec![b'x'; 60 * 1024];
        let mut add_entry = |name: &[u8], data: &[u8], cmt: &[u8]| {
            let local_off = raw.len() as u32;
            raw.extend_from_slice(b"PK\x03\x04");
            raw.extend_from_slice(&20u16.to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(&0u32.to_le_bytes());
            raw.extend_from_slice(&0u32.to_le_bytes());
            raw.extend_from_slice(&(data.len() as u32).to_le_bytes());
            raw.extend_from_slice(&(data.len() as u32).to_le_bytes());
            raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
            raw.extend_from_slice(&0u16.to_le_bytes());
            raw.extend_from_slice(name);
            raw.extend_from_slice(data);

            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&(cmt.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name);
            cd.extend_from_slice(cmt);
        };
        add_entry(b"META-INF/container.xml", b"<container/>", b"");
        for i in 0..600 {
            let name = format!("ch_{i:04}.xhtml");
            add_entry(name.as_bytes(), b"<p>ok</p>", &comment);
        }
        let cd_offset = raw.len() as u32;
        let cd_size = cd.len() as u32;
        raw.extend_from_slice(&cd);
        raw.extend_from_slice(b"PK\x05\x06");
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());
        raw.extend_from_slice(&601u16.to_le_bytes());
        raw.extend_from_slice(&601u16.to_le_bytes());
        raw.extend_from_slice(&cd_size.to_le_bytes());
        raw.extend_from_slice(&cd_offset.to_le_bytes());
        raw.extend_from_slice(&0u16.to_le_bytes());

        assert!(cd_size > 35 * 1024 * 1024);
        let slice_res = sniff_zip_container(&raw);
        let reader_res =
            sniff_zip_container_reader(&mut std::io::Cursor::new(&raw), raw.len() as u64);
        assert_eq!(slice_res, Ok(ZipContainerKind::Epub));
        assert_eq!(reader_res, Ok(ZipContainerKind::Epub));
    }
}
