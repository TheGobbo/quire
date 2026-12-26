//! Font ZIP extraction: bounded decompression, entry path safety, filename sanitization, and
//! static-over-variable selection for archives such as Google Fonts downloads.

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};

use typst::foundations::Bytes;
use unicode_normalization::UnicodeNormalization;

use crate::library_rules::{is_windows_reserved_name, normalized_asset_key, truncate_utf8_bytes};
use crate::policy::{MAX_FONT_ZIP_ENTRIES, MAX_SAFE_FILENAME_LEN};

use super::fonts::{has_sfnt_fvar_table, validate_font_for_typst};

const MAX_FONT_ZIP_FILES: usize = 64;
const MAX_FONT_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_FONT_ZIP_TOTAL_BYTES: usize = 96 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ExtractedFontFile {
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FontZipExtraction {
    pub fonts: Vec<ExtractedFontFile>,
    pub skipped_variable_count: usize,
    pub skipped_corrupt_count: usize,
    pub skipped_corrupt_names: Vec<String>,
}

/// Reports whether `bytes` begins with a ZIP local-file-header signature (`PK\x03\x04`).
pub fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04"
}

fn validate_font_zip_entry_path(raw_name: &str) -> Result<(), String> {
    if raw_name.contains('\0') || raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
    }
    let mut segments = raw_name.split(['/', '\\']);
    if let Some(first) = segments.next()
        && (first == ".." || first.contains(':'))
    {
        return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
    }
    for seg in segments {
        if seg == ".." {
            return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
        }
    }
    Ok(())
}

fn sanitize_zip_font_basename(raw_base: &str) -> Option<String> {
    let trimmed = raw_base.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed == ".." {
        return None;
    }
    let (raw_stem, raw_ext) = trimmed.rsplit_once('.')?;
    let ext = raw_ext.to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
        return None;
    }
    let nfc_stem: String = raw_stem.nfc().collect();
    let mut clean: String = nfc_stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    let trimmed_stem = clean.trim_matches(['.', '-']);
    if trimmed_stem.is_empty() {
        return None;
    }
    let safe_stem = if is_windows_reserved_name(trimmed_stem) {
        format!("file_{trimmed_stem}")
    } else {
        trimmed_stem.to_string()
    };
    let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
    let capped = truncate_utf8_bytes(&safe_stem, max_stem);
    let final_stem = capped.trim_end_matches(['.', '-']);
    if final_stem.is_empty() {
        return None;
    }
    Some(format!("{final_stem}.{ext}"))
}

fn disambiguate_font_filename(basename: &str, used_keys: &mut HashSet<String>) -> String {
    let (stem, ext) = basename.rsplit_once('.').unwrap_or((basename, "ttf"));
    let mut n = 2usize;
    loop {
        let suffix = format!("-{n}");
        let max_stem = MAX_SAFE_FILENAME_LEN
            .saturating_sub(ext.len() + 1 + suffix.len())
            .max(1);
        let prefix = truncate_utf8_bytes(stem, max_stem);
        let trimmed = prefix.trim_end_matches(['.', '-']);
        let stem_part = if trimmed.is_empty() { "font" } else { trimmed };
        let candidate = format!("{stem_part}{suffix}.{ext}");
        if used_keys.insert(normalized_asset_key(&candidate)) {
            return candidate;
        }
        n += 1;
    }
}

/// Extracts valid `.ttf`, `.otf`, and `.ttc` font files from a ZIP archive with
/// bounded decompression limits, path-traversal rejection, and Google Fonts
/// static-over-variable selection.
pub fn extract_fonts_from_zip(zip_bytes: &[u8]) -> Result<FontZipExtraction, String> {
    let mut archive = crate::importer::zip_io::open_zip_archive(Cursor::new(zip_bytes))
        .map_err(|e| format!("invalid font ZIP archive: {e}"))?;
    if archive.len() > MAX_FONT_ZIP_ENTRIES {
        return Err(format!(
            "font ZIP archive has {} entries, exceeding the maximum of {MAX_FONT_ZIP_ENTRIES}",
            archive.len()
        ));
    }

    struct SelectedEntry {
        index: usize,
        raw_path: String,
        basename: String,
        in_static_dir: bool,
    }

    let mut selected = Vec::new();
    for (index, name_res) in archive.file_names().enumerate() {
        let raw_name = name_res
            .map_err(|e| format!("invalid entry name in font ZIP archive: {e}"))?
            .into_owned();
        validate_font_zip_entry_path(&raw_name)?;
        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        let segments: Vec<&str> = raw_name
            .split(['/', '\\'])
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        let Some(&raw_base) = segments.last() else {
            continue;
        };
        if segments
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
        {
            continue;
        }
        let Some(basename) = sanitize_zip_font_basename(raw_base) else {
            continue;
        };
        let in_static_dir = segments[..segments.len().saturating_sub(1)]
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case("static"));
        selected.push(SelectedEntry {
            index,
            raw_path: raw_name,
            basename,
            in_static_dir,
        });
    }

    if selected.len() > MAX_FONT_ZIP_FILES {
        return Err(format!(
            "font ZIP archive contains {} font files, exceeding the maximum of {MAX_FONT_ZIP_FILES}",
            selected.len()
        ));
    }

    struct CandidateFont {
        raw_path: String,
        basename: String,
        in_static_dir: bool,
        is_variable: bool,
        bytes: Bytes,
    }

    let mut remaining_total = MAX_FONT_ZIP_TOTAL_BYTES;
    let mut candidates = Vec::with_capacity(selected.len());
    let mut skipped_corrupt = 0usize;
    let mut skipped_corrupt_names: Vec<String> = Vec::new();

    for sel in selected {
        let entry = archive
            .by_index(sel.index)
            .map_err(|e| format!("read font entry '{}' from ZIP: {e}", sel.basename))?;
        if entry.is_dir() {
            continue;
        }
        let allowed_here = MAX_FONT_FILE_BYTES.min(remaining_total);
        let initial_cap = (entry.size() as usize)
            .min(allowed_here)
            .min(4 * 1024 * 1024);
        let mut raw_bytes = Vec::with_capacity(initial_cap);
        let mut limited = entry.take((allowed_here as u64).saturating_add(1));
        limited
            .read_to_end(&mut raw_bytes)
            .map_err(|e| format!("decompress font entry '{}' from ZIP: {e}", sel.basename))?;
        if raw_bytes.len() > allowed_here {
            if raw_bytes.len() > MAX_FONT_FILE_BYTES {
                return Err(format!(
                    "font entry '{}' exceeds maximum size of {} MiB",
                    sel.basename,
                    MAX_FONT_FILE_BYTES / (1024 * 1024)
                ));
            }
            return Err(format!(
                "font ZIP archive exceeds maximum total uncompressed size of {} MiB",
                MAX_FONT_ZIP_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        remaining_total = remaining_total.saturating_sub(raw_bytes.len());

        let data = Bytes::new(raw_bytes);
        if validate_font_for_typst(data.as_slice()).is_err() {
            skipped_corrupt += 1;
            skipped_corrupt_names.push(sel.basename);
            continue;
        }
        let is_variable = has_sfnt_fvar_table(data.as_slice())
            || sel.basename.to_ascii_lowercase().contains("variablefont");
        candidates.push(CandidateFont {
            raw_path: sel.raw_path,
            basename: sel.basename,
            in_static_dir: sel.in_static_dir,
            is_variable,
            bytes: data,
        });
    }

    if candidates.is_empty() {
        return Err(if skipped_corrupt > 0 {
            "no valid TTF/OTF/TTC font files found in ZIP archive (skipped unreadable font entries)"
                .into()
        } else {
            "no valid TTF/OTF/TTC font files found in ZIP archive".into()
        });
    }

    // Prefer static faces when an archive ships both static and variable builds (e.g. Google Fonts).
    let has_static = candidates.iter().any(|c| !c.is_variable);
    let has_variable = candidates.iter().any(|c| c.is_variable);
    let skipped_variable_count = if has_static && has_variable {
        let before = candidates.len();
        candidates.retain(|c| !c.is_variable);
        before - candidates.len()
    } else {
        0
    };

    // Group by case-folded NFC key so collisions can prefer `static/` entries before disambiguating.
    let mut grouped: BTreeMap<String, Vec<CandidateFont>> = BTreeMap::new();
    for cand in candidates {
        grouped
            .entry(normalized_asset_key(&cand.basename))
            .or_default()
            .push(cand);
    }

    let mut used_keys: HashSet<String> = HashSet::with_capacity(grouped.len());
    let mut resolved: Vec<ExtractedFontFile> = Vec::new();
    let mut extras: Vec<CandidateFont> = Vec::new();

    for (norm_key, mut group) in grouped {
        group.sort_by(|a, b| a.raw_path.cmp(&b.raw_path));
        if group.len() > 1 && group.iter().any(|c| c.in_static_dir) {
            group.retain(|c| c.in_static_dir);
        }
        let mut iter = group.into_iter();
        if let Some(primary) = iter.next() {
            used_keys.insert(norm_key);
            resolved.push(ExtractedFontFile {
                filename: primary.basename,
                bytes: primary.bytes.to_vec(),
            });
        }
        extras.extend(iter);
    }

    for extra in extras {
        let filename = disambiguate_font_filename(&extra.basename, &mut used_keys);
        resolved.push(ExtractedFontFile {
            filename,
            bytes: extra.bytes.to_vec(),
        });
    }

    resolved.sort_by(|a, b| {
        normalized_asset_key(&a.filename)
            .cmp(&normalized_asset_key(&b.filename))
            .then_with(|| a.filename.cmp(&b.filename))
    });

    skipped_corrupt_names.sort_by(|a, b| {
        normalized_asset_key(a)
            .cmp(&normalized_asset_key(b))
            .then_with(|| a.cmp(b))
    });

    Ok(FontZipExtraction {
        fonts: resolved,
        skipped_variable_count,
        skipped_corrupt_count: skipped_corrupt,
        skipped_corrupt_names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use crate::library_rules::is_safe_path_segment;

    fn sample_font_bytes() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        std::fs::read(path).expect("read bundled font")
    }

    #[test]
    fn zip_extraction_preserves_distinct_unicode_names_and_byte_bounds() {
        let font = sample_font_bytes();
        let long_cjk = format!("{}.otf", "源".repeat(40));
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (entry, data) in [
                ("源ノ明朝.otf", font.as_slice()),
                ("思源宋体.otf", font.as_slice()),
                ("sub/De\u{0301}ja\u{0300} Vu.ttf", font.as_slice()),
                ("other/Déjà Vu.ttf", font.as_slice()),
                (long_cjk.as_str(), font.as_slice()),
                (&format!("dup/{long_cjk}"), font.as_slice()),
                ("CON.ttf", font.as_slice()),
                ("broken.ttf", b"not-a-font".as_slice()),
            ] {
                w.start_file(entry, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        let extracted = extract_fonts_from_zip(&buf.into_inner()).expect("extract font zip");
        let names: Vec<&str> = extracted
            .fonts
            .iter()
            .map(|f| f.filename.as_str())
            .collect();
        assert!(names.contains(&"源ノ明朝.otf"), "got {names:?}");
        assert!(names.contains(&"思源宋体.otf"), "got {names:?}");
        assert!(names.contains(&"Déjà_Vu.ttf"), "got {names:?}");
        assert!(names.contains(&"Déjà_Vu-2.ttf"), "got {names:?}");
        assert!(names.contains(&"file_CON.ttf"), "got {names:?}");
        for name in &names {
            assert!(
                is_safe_path_segment(name, MAX_SAFE_FILENAME_LEN, false),
                "unsafe extracted name: {name:?}"
            );
        }
        assert_eq!(extracted.skipped_corrupt_count, 1);
        assert_eq!(extracted.skipped_corrupt_names, vec!["broken.ttf"]);
    }
}
