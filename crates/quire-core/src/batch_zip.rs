//! Bounded, memory-safe ZIP reader for bulk illustration replacement.
//!
//! Security & cross-OS invariants (`L5`, `L8`):
//! - Recognizes ZIP archives by magic signature (`PK\x03\x04` or `PK\x05\x06`), never by extension.
//! - Rejects compressed inputs over `MAX_BATCH_INPUT_BYTES` before reading the central directory.
//! - Rejects archives with more than `MAX_BATCH_ZIP_ENTRIES` directory entries.
//! - Rejects path-traversal entries (`..`, leading `/` or `\`, Windows drive prefixes, NUL bytes).
//! - Rejects encrypted/password-protected entries with a clear error.
//! - Skips OS metadata (`__MACOSX/`, `.DS_Store`, `._*`, hidden dotfiles, `Thumbs.db`, `desktop.ini`).
//! - Validates POSIX and Windows safe basenames (rejecting Windows reserved device names,
//!   control characters, and trailing dots/spaces).
//! - Bounds inflation without trusting the ZIP header's declared uncompressed size:
//!   per-entry inflation stops at `MAX_IMAGE_ASSET_BYTES + 1` (producing a `too_large` row without
//!   failing the whole batch), while total uncompressed bytes across the archive are capped at
//!   `MAX_BATCH_INPUT_BYTES`.
//! - Never writes to the host filesystem and adds zero new dependencies (reuses workspace `zip`).

use std::io::{Cursor, Read};

use zip::result::ZipError;

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::images::MAX_IMAGE_ASSET_BYTES;

/// Maximum number of loose files or extracted image entries accepted in a single batch.
pub const MAX_BATCH_FILES: usize = 500;

/// Maximum number of central-directory entries inspected in an illustration replacement ZIP.
pub use crate::policy::MAX_BATCH_ZIP_ENTRIES;

/// Maximum compressed input bytes AND maximum total uncompressed bytes read from a batch ZIP.
pub const MAX_BATCH_INPUT_BYTES: usize = MAX_ARCHIVE_TOTAL_BYTES;

/// Maximum unmatched rows serialized in a batch stage report (remaining count reported in `unmatched_omitted`).
pub const MAX_BATCH_UNMATCHED_ROWS: usize = 50;

/// Maximum characters preserved in a sanitized display filename returned to callers.
pub const MAX_BATCH_DISPLAY_NAME_CHARS: usize = 128;

/// One extracted candidate entry from an illustration replacement ZIP archive.
#[derive(Debug, Clone)]
pub struct ExtractedBatchEntry {
    /// Original sanitized display basename (after last `/` or `\`), cleaned of control/bidi chars.
    pub display_name: String,
    /// Raw basename used strictly for ASCII matching (never joined to a filesystem path).
    pub raw_basename: String,
    /// Validated decompressed bytes (`Vec::new()` when `too_large == true`).
    pub bytes: Vec<u8>,
    /// Observed byte size (`bytes.len()` or capped threshold when `too_large == true`).
    pub size_bytes: usize,
    /// `true` when this single entry exceeded `MAX_IMAGE_ASSET_BYTES` and inflation stopped early.
    pub too_large: bool,
    /// `true` when the entry basename failed POSIX/Windows safety validation (cannot match).
    pub unsafe_basename: bool,
}

/// Returns `true` when `bytes` starts with a ZIP local-file-header (`PK\x03\x04`) or
/// empty-archive end-of-central-directory (`PK\x05\x06`) signature.
pub fn looks_like_zip_signature(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && bytes[0] == b'P'
        && bytes[1] == b'K'
        && ((bytes[2] == 0x03 && bytes[3] == 0x04) || (bytes[2] == 0x05 && bytes[3] == 0x06))
}

/// Extracts the text after the last `/` or `\` separator. Never joins to any path.
pub fn basename_from_raw(raw: &str) -> &str {
    raw.rsplit(['/', '\\']).next().unwrap_or(raw)
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Cleans an untrusted filename for display in reports: takes the basename, strips control and
/// bidirectional-override characters, and truncates to `MAX_BATCH_DISPLAY_NAME_CHARS`.
pub fn sanitize_display_filename(raw: &str) -> String {
    let base = basename_from_raw(raw);
    let mut out = String::new();
    for ch in base.chars() {
        if ch.is_control() || is_bidi_control(ch) {
            continue;
        }
        if out.chars().count() >= MAX_BATCH_DISPLAY_NAME_CHARS {
            break;
        }
        out.push(ch);
    }
    out
}

/// Returns `true` if `raw_path` refers to OS metadata that should be silently ignored in a batch
/// (`__MACOSX/` directory tree, hidden dotfiles like `.DS_Store` / `._*`, `Thumbs.db`, `desktop.ini`).
pub fn is_ignored_os_metadata(raw_path: &str) -> bool {
    let segments: Vec<&str> = raw_path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    let Some(&base) = segments.last() else {
        return true;
    };
    if segments
        .iter()
        .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
    {
        return true;
    }
    base.starts_with('.')
        || base.eq_ignore_ascii_case("thumbs.db")
        || base.eq_ignore_ascii_case("desktop.ini")
}

/// Returns `true` when `base` is a safe single-component filename across POSIX and Windows.
pub fn is_safe_cross_os_basename(base: &str) -> bool {
    if base.is_empty() || base == "." || base == ".." || base.len() > 255 {
        return false;
    }
    if base.ends_with('.') || base.ends_with(' ') {
        return false;
    }
    if base.chars().any(|c| {
        c.is_control()
            || is_bidi_control(c)
            || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return false;
    }
    let stem = base.split('.').next().unwrap_or(base);
    let upper = stem.to_ascii_uppercase();
    !matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Validates an archive entry path against traversal, absolute paths, drive prefixes, and NUL bytes.
fn validate_zip_entry_path(raw: &str) -> Result<(), String> {
    if raw.is_empty() || raw.contains('\0') {
        return Err("ZIP archive contains an empty or NUL-bearing entry path".into());
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(format!(
            "ZIP archive contains unsafe absolute entry path '{}'",
            sanitize_display_filename(raw)
        ));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(format!(
            "ZIP archive contains unsafe drive-prefixed entry path '{}'",
            sanitize_display_filename(raw)
        ));
    }
    for seg in raw.split(['/', '\\']) {
        if seg == ".." {
            return Err(format!(
                "ZIP archive contains unsafe path traversal entry '{}'",
                sanitize_display_filename(raw)
            ));
        }
        if seg.chars().any(|c| c.is_control()) {
            return Err("ZIP archive contains an entry path with control characters".into());
        }
    }
    Ok(())
}

/// Reads a ZIP archive of replacement illustrations in memory under strict `L5`/`L8` bounds.
pub fn extract_asset_batch_zip(zip_bytes: &[u8]) -> Result<Vec<ExtractedBatchEntry>, String> {
    let mut remaining = MAX_BATCH_INPUT_BYTES;
    extract_asset_batch_zip_with_limits(zip_bytes, MAX_IMAGE_ASSET_BYTES, &mut remaining)
}

/// Loose files and inflated entries draw from the same budget in selection order.
pub(crate) fn charge_batch_bytes(remaining: &mut usize, bytes: usize) -> Result<(), String> {
    *remaining = remaining.checked_sub(bytes).ok_or_else(|| {
        format!(
            "batch exceeds maximum total uncompressed size limit of {} MiB",
            MAX_BATCH_INPUT_BYTES / (1024 * 1024)
        )
    })?;
    Ok(())
}

pub(crate) fn extract_asset_batch_zip_with_limits(
    zip_bytes: &[u8],
    per_entry_cap: usize,
    remaining: &mut usize,
) -> Result<Vec<ExtractedBatchEntry>, String> {
    if zip_bytes.is_empty() {
        return Err("empty ZIP archive (0 bytes)".into());
    }
    if zip_bytes.len() > MAX_BATCH_INPUT_BYTES {
        return Err(format!(
            "ZIP archive exceeds maximum size limit of {} MiB",
            MAX_BATCH_INPUT_BYTES / (1024 * 1024)
        ));
    }
    if !looks_like_zip_signature(zip_bytes) {
        return Err("invalid ZIP archive: missing ZIP file signature".into());
    }

    let mut archive = crate::importer::zip_io::open_zip_archive(Cursor::new(zip_bytes))
        .map_err(|e| format!("invalid ZIP archive: {e}"))?;
    if archive.len() > MAX_BATCH_ZIP_ENTRIES {
        return Err(format!(
            "ZIP archive has {} entries, exceeding the maximum size limit of {MAX_BATCH_ZIP_ENTRIES} entries",
            archive.len()
        ));
    }

    struct PendingEntry {
        index: usize,
        raw_basename: String,
        display_name: String,
        unsafe_basename: bool,
    }

    let mut pending = Vec::new();
    for index in 0..archive.len() {
        let raw_name = match archive.name_for_index(index) {
            Some(Ok(name)) => name.into_owned(),
            Some(Err(_)) | None => {
                return Err("invalid ZIP archive: entry name is not valid UTF-8".into());
            }
        };
        validate_zip_entry_path(&raw_name)?;
        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        if is_ignored_os_metadata(&raw_name) {
            continue;
        }
        let raw_base = basename_from_raw(&raw_name).to_string();
        let display_name = sanitize_display_filename(&raw_base);
        let unsafe_basename = !is_safe_cross_os_basename(&raw_base);
        pending.push(PendingEntry {
            index,
            raw_basename: raw_base,
            display_name,
            unsafe_basename,
        });
    }

    if pending.len() > MAX_BATCH_FILES {
        return Err(format!(
            "too many files in batch: {} files exceed the maximum of {MAX_BATCH_FILES} files",
            pending.len()
        ));
    }

    let mut out = Vec::with_capacity(pending.len());

    for item in pending {
        let entry = match archive.by_index(item.index) {
            Ok(e) => e,
            Err(ZipError::UnsupportedArchive(msg))
                if msg.to_ascii_lowercase().contains("password") =>
            {
                return Err("ZIP archive is encrypted or password-protected".into());
            }
            Err(e) => return Err(format!("invalid ZIP archive: {e}")),
        };
        if entry.encrypted() {
            return Err("ZIP archive is encrypted or password-protected".into());
        }
        if entry.is_dir() {
            continue;
        }

        let declared = usize::try_from(entry.size()).unwrap_or(usize::MAX);
        if declared > per_entry_cap {
            // Declared uncompressed size already exceeds the per-image cap: report as `too_large`
            // immediately without inflating a single byte.
            out.push(ExtractedBatchEntry {
                display_name: item.display_name,
                raw_basename: item.raw_basename,
                bytes: Vec::new(),
                size_bytes: declared,
                too_large: true,
                unsafe_basename: item.unsafe_basename,
            });
            continue;
        }

        let read_limit = per_entry_cap.min(*remaining);
        let initial_cap = declared.min(read_limit).min(4 * 1024 * 1024);
        let mut buf = Vec::with_capacity(initial_cap);
        let mut limited = entry.take((read_limit as u64).saturating_add(1));
        limited.read_to_end(&mut buf).map_err(|e| {
            format!(
                "invalid ZIP archive: failed to decompress '{}': {e}",
                item.display_name
            )
        })?;

        // Charge EVERY inflated byte against the strict global inflate budget (including entries
        // whose actual stream overflows their declared size into `too_large`) so a crafted small
        // ZIP cannot trigger multi-GiB inflate CPU amplification.
        charge_batch_bytes(remaining, buf.len())?;

        if buf.len() > per_entry_cap {
            let reported_size = declared.max(buf.len());
            out.push(ExtractedBatchEntry {
                display_name: item.display_name,
                raw_basename: item.raw_basename,
                bytes: Vec::new(),
                size_bytes: reported_size,
                too_large: true,
                unsafe_basename: item.unsafe_basename,
            });
            continue;
        }

        let size_bytes = buf.len();
        out.push(ExtractedBatchEntry {
            display_name: item.display_name,
            raw_basename: item.raw_basename,
            bytes: buf,
            size_bytes,
            too_large: false,
            unsafe_basename: item.unsafe_basename,
        });
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::{SimpleFileOptions, ZipWriter};

    use super::*;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cur = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cur);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        cur.into_inner()
    }

    #[test]
    fn skips_os_metadata_and_extracts_valid_entries() {
        let zip = make_zip(&[
            ("__MACOSX/._plate-01.png", b"junk"),
            (".DS_Store", b"junk"),
            ("Thumbs.db", b"junk"),
            ("nested/desktop.ini", b"junk"),
            ("nested/plate-01.png", b"hello-png"),
        ]);
        let entries = extract_asset_batch_zip(&zip).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].raw_basename, "plate-01.png");
        assert_eq!(entries[0].bytes, b"hello-png");
        assert!(!entries[0].too_large);
        assert!(!entries[0].unsafe_basename);
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths_and_non_zip() {
        assert!(extract_asset_batch_zip(b"not a zip").is_err());
        let trav = make_zip(&[("../evil.png", b"x")]);
        assert!(
            extract_asset_batch_zip(&trav)
                .unwrap_err()
                .contains("traversal")
        );
        let abs = make_zip(&[("/etc/passwd", b"x")]);
        assert!(
            extract_asset_batch_zip(&abs)
                .unwrap_err()
                .contains("absolute")
        );
        let drv = make_zip(&[("C:\\evil.png", b"x")]);
        assert!(
            extract_asset_batch_zip(&drv)
                .unwrap_err()
                .contains("drive-prefixed")
        );
    }

    #[test]
    fn validates_posix_and_windows_basenames() {
        assert!(is_safe_cross_os_basename("plate-01.png"));
        assert!(!is_safe_cross_os_basename("CON.png"));
        assert!(!is_safe_cross_os_basename("nul.jpg"));
        assert!(!is_safe_cross_os_basename("COM1.png"));
        assert!(!is_safe_cross_os_basename("LPT9.webp"));
        assert!(!is_safe_cross_os_basename("bad."));
        assert!(!is_safe_cross_os_basename("bad "));
        assert!(!is_safe_cross_os_basename("a:b.png"));
    }

    #[test]
    fn rejects_zip_exceeding_max_batch_files() {
        let mut names = Vec::new();
        for i in 0..=MAX_BATCH_FILES {
            names.push((format!("img-{i:04}.png"), b"a".as_slice()));
        }
        let refs: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        let zip = make_zip(&refs);
        let err = extract_asset_batch_zip(&zip).unwrap_err();
        assert!(err.contains("too many files"));
    }

    #[test]
    fn strips_bidi_and_control_chars_from_display_name() {
        let cleaned = sanitize_display_filename("dir/\u{202E}evil\u{0007}.png");
        assert_eq!(cleaned, "evil.png");
    }

    fn patch_zip_declared_uncompressed_size(zip: &mut [u8], new_size: u32) {
        let le = new_size.to_le_bytes();
        // Patch every local file header (PK\x03\x04, uncompressed size at offset +22..+26)
        // and every central directory header (PK\x01\x02, uncompressed size at offset +24..+28).
        for i in 0..zip.len().saturating_sub(28) {
            if &zip[i..i + 4] == b"PK\x03\x04" {
                zip[i + 22..i + 26].copy_from_slice(&le);
            } else if &zip[i..i + 4] == b"PK\x01\x02" {
                zip[i + 24..i + 28].copy_from_slice(&le);
            }
        }
    }

    #[test]
    fn marks_declared_oversize_entry_too_large_without_inflating_and_enforces_global_inflate_budget()
     {
        // 1. Entry declaring > MAX_IMAGE_ASSET_BYTES immediately produces TooLarge without inflating.
        let mut declared_huge = make_zip(&[("huge.png", b"tiny-stream")]);
        let declared_bytes = (MAX_IMAGE_ASSET_BYTES as u32) + 1234;
        patch_zip_declared_uncompressed_size(&mut declared_huge, declared_bytes);
        // Corrupt the deflated payload bytes after the local header (offset 30 + "huge.png".len()).
        // If `extract_asset_batch_zip` attempted to inflate it, decompression would error instead
        // of returning `too_large: true`.
        let payload_start = 30 + "huge.png".len();
        declared_huge[payload_start] ^= 0xFF;
        let entries = extract_asset_batch_zip(&declared_huge).expect("upfront too_large skip");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].too_large);
        assert!(entries[0].bytes.is_empty());
        assert_eq!(entries[0].size_bytes, declared_bytes as usize);

        // 2. Every inflated byte across all entries is charged against the strict global inflate
        // budget, even when each individual entry fits under `per_entry_cap`.
        let payload = vec![b'A'; 1000];
        let multi = make_zip(&[
            ("b1.png", &payload),
            ("b2.png", &payload),
            ("b3.png", &payload),
        ]);
        let err = extract_asset_batch_zip_with_limits(&multi, 1024, &mut 2500).unwrap_err();
        assert!(
            err.contains("total uncompressed size limit"),
            "unexpected error: {err}"
        );
        let ok =
            extract_asset_batch_zip_with_limits(&multi, 1024, &mut 3000).expect("within budget");
        assert_eq!(ok.len(), 3);
        assert!(ok.iter().all(|e| !e.too_large && e.bytes.len() == 1000));

        // 3. A spoofed-header bomb claiming 16 bytes while inflating to 4096 bytes is rejected
        // immediately on the first entry instead of inflating unboundedly.
        let mut spoofed = make_zip(&[("bomb.png", &vec![b'Z'; 4096])]);
        patch_zip_declared_uncompressed_size(&mut spoofed, 16);
        assert!(extract_asset_batch_zip_with_limits(&spoofed, 1024, &mut 2500).is_err());
    }

    #[test]
    fn loose_files_and_inflated_bytes_share_a_budget_in_either_order() {
        let zip = make_zip(&[("a.png", b"123"), ("b.png", b"4567")]);
        for loose_bytes in [0, 1, 17, 1024] {
            for limit in [loose_bytes + 6, loose_bytes + 7, loose_bytes + 8] {
                for zip_first in [false, true] {
                    let mut remaining = limit;
                    let result = [zip_first, !zip_first].into_iter().try_for_each(|is_zip| {
                        if is_zip {
                            extract_asset_batch_zip_with_limits(&zip, 8, &mut remaining).map(|_| ())
                        } else {
                            charge_batch_bytes(&mut remaining, loose_bytes)
                        }
                    });
                    assert_eq!(result.is_ok(), limit >= loose_bytes + 7);
                    if result.is_ok() {
                        assert_eq!(remaining, limit - loose_bytes - 7);
                    }
                }
            }
        }
    }
}
