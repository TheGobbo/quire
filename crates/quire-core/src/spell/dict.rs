//! Hunspell `.aff` / `.dic` admission, legacy encoding transcoding, `.oxt`/`.zip` extraction,
//! and bounded `spellbook` parsing shared by Local Native and Browser WASM.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::error::SessionError;
use crate::library_rules::is_windows_reserved_name;
use crate::model::normalize_language_tag;
use crate::policy::{
    MAX_ACCEPTED_WORD_BYTES, MAX_DICTIONARY_AFF_BYTES, MAX_DICTIONARY_ARCHIVE_BYTES,
    MAX_DICTIONARY_ARCHIVE_ENTRIES, MAX_DICTIONARY_DIC_BYTES, MAX_DICTIONARY_LICENSE_BYTES,
};
use crate::sha256::{Sha256Hasher, format_sha256_hex};

/// Maximum UTF-8 bytes of a dictionary identifier (`en-US`, `pt-BR`, `custom-latin`).
const MAX_DICTIONARY_ID_BYTES: usize = 64;

/// Public metadata describing an installed or active Hunspell dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DictionaryInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub language: Option<String>,
    pub encoding: String,
    pub aff_bytes: usize,
    pub dic_bytes: usize,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub license: Option<String>,
}

/// Validated, UTF-8 normalized dictionary files ready for Library persistence and reuse.
#[derive(Debug, Clone)]
pub struct NormalizedDictionaryFiles {
    pub info: DictionaryInfo,
    pub aff_utf8: Vec<u8>,
    pub dic_utf8: Vec<u8>,
}

/// Active parsed `spellbook::Dictionary` cached on `QuireSession`.
pub struct LoadedDictionary {
    pub info: DictionaryInfo,
    pub(crate) dict: spellbook::Dictionary,
}

impl LoadedDictionary {
    pub fn check(&self, word: &str) -> bool {
        self.dict.check(word)
    }

    pub fn suggest(&self, word: &str, max_suggestions: usize) -> Vec<String> {
        let mut raw = Vec::new();
        self.dict.suggest(word, &mut raw);
        let mut out = Vec::with_capacity(max_suggestions.min(raw.len()));
        for candidate in raw {
            if !candidate.is_empty() && !out.contains(&candidate) {
                out.push(candidate);
                if out.len() >= max_suggestions {
                    break;
                }
            }
        }
        out
    }
}

/// Files extracted from a LibreOffice `.oxt` or generic `.zip` Hunspell dictionary archive.
#[derive(Debug, Clone)]
pub struct ExtractedDictionaryArchive {
    pub stem: String,
    pub language_hint: Option<String>,
    pub aff_raw: Vec<u8>,
    pub dic_raw: Vec<u8>,
    pub license_text: Option<String>,
    pub available_stems: Vec<String>,
}

/// Validates and canonicalizes a dictionary ID so it is safe on POSIX, Windows, and IndexedDB.
pub fn validate_dictionary_id(raw: &str) -> Result<String, SessionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SessionError::InvalidInput(
            "dictionary id cannot be empty".into(),
        ));
    }
    if trimmed.len() > MAX_DICTIONARY_ID_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary id exceeds {MAX_DICTIONARY_ID_BYTES} bytes"
        )));
    }
    if trimmed == "." || trimmed == ".." || trimmed.starts_with('.') {
        return Err(SessionError::InvalidInput(
            "dictionary id cannot start with '.'".into(),
        ));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(SessionError::InvalidInput(
            "dictionary id may contain only ASCII letters, digits, '-' and '_'".into(),
        ));
    }
    if is_windows_reserved_name(trimmed) {
        return Err(SessionError::InvalidInput(format!(
            "dictionary id '{trimmed}' is reserved on Windows"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates and normalizes one book-specific accepted spelling for `.quire` persistence.
pub fn normalize_accepted_word(raw: &str) -> Result<String, SessionError> {
    let nfc: String = raw.trim().nfc().collect();
    if nfc.is_empty() {
        return Err(SessionError::InvalidInput(
            "accepted word cannot be empty".into(),
        ));
    }
    if nfc.len() > MAX_ACCEPTED_WORD_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "accepted word exceeds {MAX_ACCEPTED_WORD_BYTES} bytes"
        )));
    }
    if nfc.chars().any(|ch| ch.is_control() || ch == '\u{FEFF}') {
        return Err(SessionError::InvalidInput(
            "accepted word cannot contain control characters".into(),
        ));
    }
    Ok(nfc)
}

/// Infers a canonical BCP-47 language tag from a dictionary filename stem such as `en_US`,
/// `pt-BR`, `de_DE_frami`, `es_ANY`, or `fr-classique`.
pub fn infer_language_tag_from_stem(stem: &str) -> Option<String> {
    let base = stem
        .trim()
        .trim_end_matches(".aff")
        .trim_end_matches(".dic");
    let parts: Vec<&str> = base.split(['_', '-']).filter(|s| !s.is_empty()).collect();
    let first = *parts.first()?;
    if parts.len() >= 2 {
        let second = parts[1];
        if second.len() == 2 && second.bytes().all(|b| b.is_ascii_alphabetic()) {
            let candidate = format!("{first}-{second}");
            if let Some(tag) = normalize_language_tag(&candidate) {
                return Some(tag);
            }
        }
    }
    normalize_language_tag(first)
}

fn map_hunspell_encoding(declared: &str) -> Option<&'static encoding_rs::Encoding> {
    let upper = declared.trim().to_ascii_uppercase();
    let label = match upper.as_str() {
        "UTF-8" | "UTF8" => "utf-8",
        "ISO8859-1" | "ISO-8859-1" | "LATIN1" | "MICROSOFT-CP1252" | "CP1252" | "WINDOWS-1252" => {
            "windows-1252"
        }
        "ISO8859-2" | "ISO-8859-2" | "LATIN2" => "iso-8859-2",
        "ISO8859-3" | "ISO-8859-3" => "iso-8859-3",
        "ISO8859-4" | "ISO-8859-4" => "iso-8859-4",
        "ISO8859-5" | "ISO-8859-5" => "iso-8859-5",
        "ISO8859-6" | "ISO-8859-6" => "iso-8859-6",
        "ISO8859-7" | "ISO-8859-7" => "iso-8859-7",
        "ISO8859-8" | "ISO-8859-8" => "iso-8859-8",
        "ISO8859-9" | "ISO-8859-9" => "windows-1254",
        "ISO8859-10" | "ISO-8859-10" => "iso-8859-10",
        "ISO8859-13" | "ISO-8859-13" => "iso-8859-13",
        "ISO8859-14" | "ISO-8859-14" => "iso-8859-14",
        "ISO8859-15" | "ISO-8859-15" => "iso-8859-15",
        "ISO8859-16" | "ISO-8859-16" => "iso-8859-16",
        "KOI8-R" => "koi8-r",
        "KOI8-U" => "koi8-u",
        "MICROSOFT-CP1250" | "CP1250" | "WINDOWS-1250" => "windows-1250",
        "MICROSOFT-CP1251" | "CP1251" | "WINDOWS-1251" => "windows-1251",
        "MICROSOFT-CP1253" | "CP1253" | "WINDOWS-1253" => "windows-1253",
        "MICROSOFT-CP1254" | "CP1254" | "WINDOWS-1254" => "windows-1254",
        "MICROSOFT-CP1255" | "CP1255" | "WINDOWS-1255" => "windows-1255",
        "MICROSOFT-CP1256" | "CP1256" | "WINDOWS-1256" => "windows-1256",
        "MICROSOFT-CP1257" | "CP1257" | "WINDOWS-1257" => "windows-1257",
        "MICROSOFT-CP1258" | "CP1258" | "WINDOWS-1258" => "windows-1258",
        "TIS-620" | "TIS620" => "windows-874",
        _ => return encoding_rs::Encoding::for_label(upper.as_bytes()),
    };
    encoding_rs::Encoding::for_label(label.as_bytes())
}

/// Scans the leading header lines of raw `.aff` bytes for a `SET <encoding>` directive.
fn detect_declared_encoding(aff_raw: &[u8]) -> Option<String> {
    let body = aff_raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(aff_raw);
    for line in body.split(|&b| b == b'\n').take(256) {
        let trimmed = String::from_utf8_lossy(line);
        let trimmed = trimmed.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(cmd), Some(enc)) = (parts.next(), parts.next())
            && cmd.eq_ignore_ascii_case("SET")
        {
            return Some(enc.to_ascii_uppercase());
        }
    }
    None
}

/// Rewrites a non-UTF-8 `SET <encoding>` directive line to `SET UTF-8` after transcoding so
/// the normalized `.aff` file stays self-consistent when stored and re-opened later.
fn rewrite_set_utf8(aff: &str) -> String {
    let mut out = String::with_capacity(aff.len() + 8);
    let mut replaced = false;
    for line in aff.split('\n') {
        if !replaced {
            let trimmed = line.trim();
            let mut parts = trimmed.split_whitespace();
            if let (Some(cmd), Some(_enc)) = (parts.next(), parts.next())
                && cmd.eq_ignore_ascii_case("SET")
            {
                out.push_str("SET UTF-8\n");
                replaced = true;
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if !aff.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

fn normalize_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Decodes raw Hunspell `.aff` and `.dic` bytes into UTF-8 strings with normalized `\n` line
/// endings, handling UTF-8 BOM and legacy `SET ISO8859-*` / `KOI8-R` / `CP125*` dictionaries.
///
/// Returns `(declared_encoding, aff_utf8, dic_utf8)`.
pub fn decode_hunspell_pair(
    aff_raw: &[u8],
    dic_raw: &[u8],
) -> Result<(String, String, String), SessionError> {
    if aff_raw.is_empty() {
        return Err(SessionError::InvalidInput(
            "dictionary .aff file is empty".into(),
        ));
    }
    if dic_raw.is_empty() {
        return Err(SessionError::InvalidInput(
            "dictionary .dic file is empty".into(),
        ));
    }
    if aff_raw.len() > MAX_DICTIONARY_AFF_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary .aff file is too large ({:.1} MiB; maximum is {} MiB)",
            aff_raw.len() as f64 / (1024.0 * 1024.0),
            MAX_DICTIONARY_AFF_BYTES / (1024 * 1024)
        )));
    }
    if dic_raw.len() > MAX_DICTIONARY_DIC_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary .dic file is too large ({:.1} MiB; maximum is {} MiB)",
            dic_raw.len() as f64 / (1024.0 * 1024.0),
            MAX_DICTIONARY_DIC_BYTES / (1024 * 1024)
        )));
    }

    let declared = detect_declared_encoding(aff_raw).unwrap_or_else(|| "UTF-8".to_string());
    let encoding = map_hunspell_encoding(&declared).ok_or_else(|| {
        SessionError::InvalidInput(format!(
            "unsupported Hunspell dictionary encoding '{declared}'; convert the .aff and .dic files to UTF-8"
        ))
    })?;

    let aff_slice = aff_raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(aff_raw);
    let dic_slice = dic_raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(dic_raw);

    let (aff_decoded, aff_had_errors) = if encoding == encoding_rs::UTF_8 {
        match std::str::from_utf8(aff_slice) {
            Ok(s) => (s.to_string(), false),
            Err(_) => (String::new(), true),
        }
    } else {
        let (cow, _, had_errors) = encoding.decode(aff_slice);
        (cow.into_owned(), had_errors)
    };
    if aff_had_errors {
        return Err(SessionError::InvalidInput(format!(
            "dictionary .aff file is not valid {declared} text"
        )));
    }

    let (dic_decoded, dic_had_errors) = if encoding == encoding_rs::UTF_8 {
        match std::str::from_utf8(dic_slice) {
            Ok(s) => (s.to_string(), false),
            Err(_) => (String::new(), true),
        }
    } else {
        let (cow, _, had_errors) = encoding.decode(dic_slice);
        (cow.into_owned(), had_errors)
    };
    if dic_had_errors {
        return Err(SessionError::InvalidInput(format!(
            "dictionary .dic file is not valid {declared} text"
        )));
    }

    let aff_norm = normalize_newlines(&aff_decoded);
    let aff_utf8 = if encoding == encoding_rs::UTF_8 {
        aff_norm
    } else {
        rewrite_set_utf8(&aff_norm)
    };
    let dic_utf8 = normalize_newlines(&dic_decoded);
    Ok((declared, aff_utf8, dic_utf8))
}

fn read_bounded_entry<R: Read>(
    mut reader: R,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, SessionError> {
    let mut out = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    reader
        .by_ref()
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|e| SessionError::InvalidInput(format!("failed to read {label}: {e}")))?;
    if out.len() > max_bytes {
        return Err(SessionError::InvalidInput(format!(
            "{label} exceeds maximum size of {:.1} MiB",
            max_bytes as f64 / (1024.0 * 1024.0)
        )));
    }
    Ok(out)
}

/// Safely extracts a matching `.aff` + `.dic` Hunspell pair (and optional license/README) from a
/// LibreOffice `.oxt` or `.zip` dictionary archive, ignoring `hyph_*.dic` and `th_*.dat` files.
pub fn extract_dictionary_from_zip(
    zip_bytes: &[u8],
    preferred_stem: Option<&str>,
) -> Result<ExtractedDictionaryArchive, SessionError> {
    if zip_bytes.len() > MAX_DICTIONARY_ARCHIVE_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary archive is too large ({:.1} MiB; maximum is {} MiB)",
            zip_bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_DICTIONARY_ARCHIVE_BYTES / (1024 * 1024)
        )));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| SessionError::InvalidInput(format!("invalid dictionary archive: {e}")))?;
    if archive.len() > MAX_DICTIONARY_ARCHIVE_ENTRIES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary archive contains too many entries ({}; maximum is {MAX_DICTIONARY_ARCHIVE_ENTRIES})",
            archive.len()
        )));
    }

    // Group matching (stem_path -> (aff_index, dic_index)).
    let mut aff_entries: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut dic_entries: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut license_idx: Option<usize> = None;

    for idx in 0..archive.len() {
        let entry = archive.by_index(idx).map_err(|e| {
            SessionError::InvalidInput(format!("unreadable dictionary archive entry: {e}"))
        })?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().map_err(|e| {
            SessionError::InvalidInput(format!("invalid entry name in dictionary archive: {e}"))
        })?;
        let name = raw_name.replace('\\', "/");
        if name.starts_with('/') || name.split('/').any(|seg| seg == "..") {
            continue;
        }
        let file_name = name.rsplit('/').next().unwrap_or(&name);
        let lower = file_name.to_ascii_lowercase();
        if lower.starts_with('.') || lower.starts_with("hyph_") || lower.starts_with("th_") {
            continue;
        }
        if let Some(stem_full) = name.strip_suffix(".aff").or_else(|| {
            lower
                .ends_with(".aff")
                .then(|| &name[..name.len().saturating_sub(4)])
        }) {
            let key = stem_full.to_ascii_lowercase();
            let display_stem = file_name[..file_name.len().saturating_sub(4)].to_string();
            aff_entries.insert(key, (display_stem, idx));
        } else if let Some(stem_full) = name.strip_suffix(".dic").or_else(|| {
            lower
                .ends_with(".dic")
                .then(|| &name[..name.len().saturating_sub(4)])
        }) {
            let key = stem_full.to_ascii_lowercase();
            let display_stem = file_name[..file_name.len().saturating_sub(4)].to_string();
            dic_entries.insert(key, (display_stem, idx));
        } else if license_idx.is_none()
            && (lower == "license"
                || lower == "license.txt"
                || lower == "copying"
                || lower.starts_with("readme"))
        {
            license_idx = Some(idx);
        }
    }

    let mut pairs: Vec<(String, usize, usize)> = Vec::new();
    for (key, (display_stem, aff_i)) in &aff_entries {
        if let Some((_, dic_i)) = dic_entries.get(key) {
            pairs.push((display_stem.clone(), *aff_i, *dic_i));
        }
    }
    if pairs.is_empty() {
        return Err(SessionError::InvalidInput(
            "archive does not contain a matching Hunspell .aff and .dic pair".into(),
        ));
    }

    let available_stems: Vec<String> = pairs.iter().map(|(s, _, _)| s.clone()).collect();
    let chosen = if let Some(want) = preferred_stem {
        let want_lower = want.trim().to_ascii_lowercase();
        pairs
            .iter()
            .find(|(s, _, _)| s.to_ascii_lowercase() == want_lower)
            .cloned()
            .ok_or_else(|| {
                SessionError::InvalidInput(format!(
                    "dictionary variant '{want}' not found in archive (available: {})",
                    available_stems.join(", ")
                ))
            })?
    } else {
        // Prefer a stem that names a language (e.g. `en_US`) over generic `index`, else shortest.
        pairs
            .iter()
            .min_by_key(|(s, _, _)| {
                let is_generic = s.eq_ignore_ascii_case("index");
                (is_generic, s.len(), s.to_ascii_lowercase())
            })
            .cloned()
            .expect("pairs non-empty")
    };

    let (stem, aff_i, dic_i) = chosen;
    let aff_raw = {
        let entry = archive.by_index(aff_i).map_err(|e| {
            SessionError::InvalidInput(format!("failed to open .aff in archive: {e}"))
        })?;
        read_bounded_entry(entry, MAX_DICTIONARY_AFF_BYTES, "dictionary .aff")?
    };
    let dic_raw = {
        let entry = archive.by_index(dic_i).map_err(|e| {
            SessionError::InvalidInput(format!("failed to open .dic in archive: {e}"))
        })?;
        read_bounded_entry(entry, MAX_DICTIONARY_DIC_BYTES, "dictionary .dic")?
    };
    let license_text = if let Some(li) = license_idx {
        archive.by_index(li).ok().and_then(|entry| {
            let mut raw = Vec::new();
            let _ = entry
                .take(MAX_DICTIONARY_LICENSE_BYTES as u64)
                .read_to_end(&mut raw);
            let text = String::from_utf8_lossy(&raw).trim().to_string();
            (!text.is_empty()).then_some(text)
        })
    } else {
        None
    };

    let language_hint = infer_language_tag_from_stem(&stem);
    Ok(ExtractedDictionaryArchive {
        stem,
        language_hint,
        aff_raw,
        dic_raw,
        license_text,
        available_stems,
    })
}

/// Validates, decodes, hashes, and parses a Hunspell `.aff` + `.dic` pair through `spellbook`.
///
/// Always returns both the ready-to-use [`LoadedDictionary`] and normalized UTF-8 bytes
/// ([`NormalizedDictionaryFiles`]) for persistence in Browser Storage or the Local Library.
pub fn admit_and_parse_dictionary(
    aff_raw: &[u8],
    dic_raw: &[u8],
    id: &str,
    name: &str,
    language: Option<&str>,
    source: Option<String>,
    license: Option<String>,
) -> Result<(LoadedDictionary, NormalizedDictionaryFiles), SessionError> {
    let valid_id = validate_dictionary_id(id)?;
    let display_name = name.trim();
    if display_name.is_empty() || display_name.len() > 120 {
        return Err(SessionError::InvalidInput(
            "dictionary name must be 1 to 120 characters".into(),
        ));
    }
    let normalized_lang = match language {
        Some(raw) if !raw.trim().is_empty() => Some(normalize_language_tag(raw).ok_or_else(|| {
            SessionError::InvalidInput(format!(
                "invalid dictionary language tag '{raw}' (expected BCP-47 such as en-US or pt-BR)"
            ))
        })?),
        _ => None,
    };

    let (declared_encoding, aff_utf8, dic_utf8) = decode_hunspell_pair(aff_raw, dic_raw)?;

    let mut hasher = Sha256Hasher::new();
    hasher.update(aff_utf8.as_bytes());
    hasher.update(&[0]);
    hasher.update(dic_utf8.as_bytes());
    let sha256 = format_sha256_hex(&hasher.finalize());

    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        spellbook::Dictionary::new(&aff_utf8, &dic_utf8)
    }))
    .map_err(|_| {
        SessionError::InvalidInput(
            "Hunspell dictionary parser aborted while reading this .aff/.dic pair".into(),
        )
    })?
    .map_err(|err| SessionError::InvalidInput(format!("invalid Hunspell dictionary: {err}")))?;

    let aff_bytes_vec = aff_utf8.into_bytes();
    let dic_bytes_vec = dic_utf8.into_bytes();
    let info = DictionaryInfo {
        id: valid_id,
        name: display_name.to_string(),
        language: normalized_lang,
        encoding: declared_encoding,
        aff_bytes: aff_bytes_vec.len(),
        dic_bytes: dic_bytes_vec.len(),
        sha256,
        source,
        license,
    };

    let files = NormalizedDictionaryFiles {
        info: info.clone(),
        aff_utf8: aff_bytes_vec,
        dic_utf8: dic_bytes_vec,
    };
    let loaded = LoadedDictionary { info, dict: parsed };
    Ok((loaded, files))
}

/// Extracts, derives canonical metadata, validates, decodes, and parses a `.oxt` or `.zip`
/// Hunspell dictionary archive in one shared core entry point for Local Native and Browser WASM.
#[allow(clippy::too_many_arguments)]
pub fn admit_and_parse_dictionary_archive(
    zip_bytes: &[u8],
    id_override: Option<&str>,
    name_override: Option<&str>,
    language_override: Option<&str>,
    source: Option<String>,
    license_override: Option<String>,
    preferred_stem: Option<&str>,
) -> Result<(LoadedDictionary, NormalizedDictionaryFiles, Vec<String>), SessionError> {
    let extracted = extract_dictionary_from_zip(zip_bytes, preferred_stem)?;
    let derived_id = id_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| extracted.language_hint.clone())
        .unwrap_or_else(|| {
            let slug = crate::slugify_ascii(&extracted.stem, 48);
            if slug.is_empty() {
                "custom-dictionary".to_string()
            } else {
                slug
            }
        });
    let derived_name = name_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            extracted
                .language_hint
                .clone()
                .unwrap_or_else(|| extracted.stem.clone())
        });
    let lang = language_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(extracted.language_hint.as_deref());
    let license = license_override.or(extracted.license_text);

    let (loaded, files) = admit_and_parse_dictionary(
        &extracted.aff_raw,
        &extracted.dic_raw,
        &derived_id,
        &derived_name,
        lang,
        source,
        license,
    )?;
    Ok((loaded, files, extracted.available_stems))
}
