use std::collections::{HashMap, HashSet};
use std::io::Read;

use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

use quire_core::importer::ImportError;

use crate::budget::{ImportWarningLog, MAX_EPUB_PATH_BYTES, short_path};

/// Per-entry decompressed byte limit inside an EPUB (64 MiB).
pub(crate) const MAX_EPUB_ENTRY_BYTES: usize = 64 * 1024 * 1024;
/// Aggregate decompressed byte budget across an entire EPUB (256 MiB).
pub(crate) const MAX_EPUB_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// Maximum number of ZIP central-directory entries accepted in a single EPUB archive.
pub(crate) const MAX_EPUB_ZIP_ENTRIES: usize = 20_000;

pub(crate) struct ZipBudget {
    pub(crate) remaining_total: usize,
}

impl ZipBudget {
    pub(crate) fn new() -> Self {
        Self {
            remaining_total: MAX_EPUB_TOTAL_BYTES,
        }
    }
}

/// Pre-indexed ZIP entry names supporting exact lookup plus Unicode NFC/NFD fallback.
pub(crate) struct ZipIndex {
    exact: HashSet<String>,
    by_nfc: HashMap<String, String>,
    has_non_ascii: bool,
}

impl ZipIndex {
    pub(crate) fn build<R: Read + std::io::Seek>(
        archive: &ZipArchive<R>,
        warnings: &mut ImportWarningLog,
    ) -> Result<Self, ImportError> {
        if archive.len() > MAX_EPUB_ZIP_ENTRIES {
            return Err(ImportError::InvalidStructure(format!(
                "EPUB archive contains {} ZIP entries (maximum {}); split or simplify the source file first",
                archive.len(),
                MAX_EPUB_ZIP_ENTRIES
            )));
        }
        let mut exact = HashSet::with_capacity(archive.len());
        let mut by_nfc = HashMap::with_capacity(archive.len());
        let mut warned_dups: HashSet<String> = HashSet::new();
        let mut has_non_ascii = false;
        for name in archive.file_names().flatten() {
            let owned = name.into_owned();
            if owned.len() > MAX_EPUB_PATH_BYTES {
                return Err(ImportError::InvalidStructure(format!(
                    "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
                )));
            }
            if !owned.is_ascii() {
                has_non_ascii = true;
            }
            let norm_nfc: String = normalize_path(&owned).nfc().collect();
            if !owned.ends_with('/')
                && !exact.insert(owned.clone())
                && warned_dups.insert(owned.clone())
            {
                warnings.push_with(|| {
                    format!(
                        "EPUB archive contains duplicate entry '{}'; using last occurrence",
                        short_path(&owned)
                    )
                });
            }
            by_nfc.insert(norm_nfc, owned);
        }
        Ok(Self {
            exact,
            by_nfc,
            has_non_ascii,
        })
    }

    pub(crate) fn resolve<'a>(&'a self, normalized_path: &'a str) -> Option<&'a str> {
        // Any archive entry in `self` is <= MAX_EPUB_PATH_BYTES; NFC cannot shrink a valid UTF-8
        // path by more than ~4x, so longer lookups can never match and skip NFC allocation in O(1).
        if normalized_path.len() > MAX_EPUB_PATH_BYTES * 4 {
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

pub(crate) fn read_zip_string<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    path: &str,
    budget: &mut ZipBudget,
    warnings: &mut ImportWarningLog,
) -> Result<String, ImportError> {
    let mut buf = Vec::new();
    read_zip_into(archive, zip_index, path, &mut buf, budget)?;
    Ok(decode_xml_bytes(&buf, path, warnings))
}

pub(crate) fn read_zip_into<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    path: &str,
    out: &mut Vec<u8>,
    budget: &mut ZipBudget,
) -> Result<(), ImportError> {
    let normalized = normalize_path(path);
    let actual_name = zip_index.resolve(&normalized).unwrap_or(&normalized);
    let file = archive
        .by_name(actual_name)
        .map_err(|e| ImportError::InvalidArchive(format!("{}: {e}", short_path(&normalized))))?;
    let allowed = MAX_EPUB_ENTRY_BYTES.min(budget.remaining_total);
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
        return Err(ImportError::InvalidArchive(format!(
            "{}: entry exceeds decompressed size limit ({allowed} bytes)",
            short_path(&normalized)
        )));
    }
    budget.remaining_total = budget.remaining_total.saturating_sub(read_bytes);
    Ok(())
}

/// Decodes XML/XHTML bytes handling UTF-16 LE/BE (with or without BOM), UTF-8 (with or
/// without BOM), and legacy Windows-1252/Latin-1 chapters (recording a warning on fallback).
pub(crate) fn decode_xml_bytes(raw: &[u8], path: &str, warnings: &mut ImportWarningLog) -> String {
    // 1) UTF-16 LE BOM or BOM-less LE XML (`<\0`)
    if raw.starts_with(&[0xFF, 0xFE]) || (raw.len() >= 4 && raw[0] == b'<' && raw[1] == 0) {
        let body = raw.strip_prefix(&[0xFF, 0xFE]).unwrap_or(raw);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // 2) UTF-16 BE BOM or BOM-less BE XML (`\0<`)
    if raw.starts_with(&[0xFE, 0xFF]) || (raw.len() >= 4 && raw[0] == 0 && raw[1] == b'<') {
        let body = raw.strip_prefix(&[0xFE, 0xFF]).unwrap_or(raw);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // 3) UTF-8 (fast path)
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if let Ok(s) = std::str::from_utf8(body) {
        return s.to_string();
    }
    // 4) Non-UTF-8 legacy single-byte encoding (Latin-1 / Windows-1252) -> decode cleanly + warn
    warnings.push_with(|| {
        format!(
            "{}: non-UTF-8 bytes detected; decoded as Windows-1252/Latin-1",
            short_path(path)
        )
    });
    decode_windows_1252(body)
}

pub(crate) fn decode_windows_1252(bytes: &[u8]) -> String {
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

pub(crate) fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[..idx].to_string(),
        None => String::new(),
    }
}

pub(crate) fn file_stem(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.split('.').next().unwrap_or(base).to_string()
}

/// Resolves a raw href against `base_dir`. The `#fragment` and `?query` are cut off before
/// percent-decoding, so a `%23` or `%3F` in a file name stays part of the name.
pub(crate) fn resolve_href(base_dir: &str, raw_href: &str) -> String {
    let file_part = raw_href.split(['#', '?']).next().unwrap_or(raw_href);
    resolve_path(base_dir, &percent_decode(file_part))
}

/// Resolves an already-decoded archive path against `base_dir`. A `#` or `?` is part of the name.
pub(crate) fn resolve_path(base_dir: &str, path: &str) -> String {
    // Fast path: when `base_dir` is already normalized and `path` is a plain relative path
    // with no `.`/`..`/`\`/`//`, concatenate directly instead of re-splitting a deep directory
    // prefix on every element.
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

pub(crate) fn normalize_path(path: &str) -> String {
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

pub(crate) fn percent_decode(s: &str) -> String {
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

pub(crate) fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn is_xhtml_media_type(mt: &str) -> bool {
    let m = mt.to_ascii_lowercase();
    m.contains("xhtml") || m.contains("html")
}

pub(crate) fn guess_mime(path: &str) -> &'static str {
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
    use std::io::Cursor;

    #[test]
    fn zip_index_rejects_archives_exceeding_entry_budget() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for i in 0..=MAX_EPUB_ZIP_ENTRIES {
                zw.start_file(format!("e/{i}"), opts).unwrap();
            }
            zw.finish().unwrap();
        }
        let archive = ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut warnings = ImportWarningLog::new();
        let err = ZipIndex::build(&archive, &mut warnings)
            .err()
            .expect("archive past MAX_EPUB_ZIP_ENTRIES must fail");
        assert!(matches!(err, ImportError::InvalidStructure(msg) if msg.contains("ZIP entries")));
    }

    #[test]
    fn zip_index_rejects_oversized_paths_and_read_zip_charges_failed_reads() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        // 1. Archive entry exceeding MAX_EPUB_PATH_BYTES is rejected during ZipIndex::build.
        let mut long_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut long_buf);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            let long_name = format!("OEBPS/{}.xhtml", "d".repeat(MAX_EPUB_PATH_BYTES));
            zw.start_file(long_name, opts).unwrap();
            zw.finish().unwrap();
        }
        let archive = ZipArchive::new(Cursor::new(long_buf.into_inner())).unwrap();
        let mut warnings = ImportWarningLog::new();
        let err = ZipIndex::build(&archive, &mut warnings)
            .err()
            .expect("entry past MAX_EPUB_PATH_BYTES must fail");
        assert!(
            matches!(err, ImportError::InvalidStructure(msg) if msg.contains("exceeds import content limit") && msg.contains("archive path"))
        );

        // 2. Failed read_zip_into (bad CRC) still deducts read bytes from ZipBudget.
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
        // Oversized non-ASCII resolve returns None in O(1) without panicking.
        let huge_non_ascii = "é".repeat(MAX_EPUB_PATH_BYTES * 3);
        assert!(index.resolve(&huge_non_ascii).is_none());
    }
}
