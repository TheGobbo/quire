//! Hunspell `.aff` / `.dic` admission, legacy encoding transcoding, `.oxt`/`.zip` extraction,
//! and bounded `spellbook` parsing shared by Local Native and Browser WASM.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::error::SessionError;
use crate::importer::zip_io::{ZipSniffError, open_zip_archive, preflight_zip_entries};
use crate::library_rules::is_windows_reserved_name;
use crate::model::normalize_language_tag;
use crate::policy::{
    MAX_ACCEPTED_WORD_BYTES, MAX_DICTIONARY_AFF_BYTES, MAX_DICTIONARY_ARCHIVE_BYTES,
    MAX_DICTIONARY_ARCHIVE_ENTRIES, MAX_DICTIONARY_DIC_BYTES, MAX_DICTIONARY_EXPANDED_FLAGS,
    MAX_DICTIONARY_LICENSE_BYTES, MAX_DICTIONARY_META_BYTES, MAX_DICTIONARY_NAME_BYTES,
    MAX_DICTIONARY_SOURCE_BYTES, MAX_DICTIONARY_WHITESPACE_SCAN_BYTES, MAX_WORD_FILTER_CHARS,
    MAX_WORD_REVIEW_TOKEN_BYTES,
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
    // Canonicalize to ASCII lowercase so case-insensitive filesystems (Windows/macOS),
    // case-sensitive filesystems (Linux), and IndexedDB all share one storage identity.
    Ok(trimmed.to_ascii_lowercase())
}

/// Validates that a Review Words or Allowed-words filter query fits within
/// `MAX_WORD_FILTER_CHARS` Unicode scalar values so Native HTTP and Browser WASM agree on every
/// query length.
pub fn validate_word_filter(filter: Option<&str>) -> Result<(), SessionError> {
    if let Some(raw) = filter {
        let chars = raw.chars().count();
        if chars > MAX_WORD_FILTER_CHARS {
            return Err(SessionError::InvalidInput(format!(
                "word filter exceeds maximum length of {MAX_WORD_FILTER_CHARS} characters (got {chars})"
            )));
        }
    }
    Ok(())
}

/// Computes the canonical, idempotent, order-independent lookup key for a reviewed word or
/// accepted spelling (soft hyphens stripped, curly apostrophe unified to `'`, Unicode lowercased,
/// then NFC normalized so `f(f(x)) == f(x)` even for combining sequences like `J\u{030C}`).
pub fn canonical_word_key(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|&c| c != '\u{00AD}')
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .flat_map(char::to_lowercase)
        .nfc()
        .collect()
}

/// Returns a bounded, idempotent canonical key guaranteed to be `<= MAX_WORD_REVIEW_TOKEN_BYTES`
/// UTF-8 bytes AFTER case-folding and NFC normalization (even for case-expanding characters like
/// `İ`), ensuring every review lookup key fits cleanly over both WASM and HTTP transports.
pub fn canonical_bounded_key(raw: &str) -> String {
    let trimmed = raw.trim();
    // Cap input pre-fold at 2x target bytes so pathological 500 KiB tokens never run full NFC.
    let pre = if trimmed.len() <= MAX_WORD_REVIEW_TOKEN_BYTES * 2 {
        trimmed
    } else {
        let mut end = MAX_WORD_REVIEW_TOKEN_BYTES * 2;
        while end > 0 && !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        &trimmed[..end]
    };
    let folded = canonical_word_key(pre);
    if folded.len() <= MAX_WORD_REVIEW_TOKEN_BYTES {
        return folded;
    }
    let mut end = MAX_WORD_REVIEW_TOKEN_BYTES;
    while end > 0 && !folded.is_char_boundary(end) {
        end -= 1;
    }
    folded[..end].to_string()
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

fn infer_language_tag_from_segment(seg: &str) -> Option<String> {
    let base = seg.trim().trim_end_matches(".aff").trim_end_matches(".dic");
    let parts: Vec<&str> = base
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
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

/// Infers a canonical BCP-47 language tag from a dictionary filename or relative stem such as
/// `en_US`, `pt-BR`, `de_DE_frami`, `es_ANY`, `fr-classique`, or `en/index`.
pub fn infer_language_tag_from_stem(stem: &str) -> Option<String> {
    for seg in stem.rsplit('/') {
        if seg.is_empty() {
            continue;
        }
        if let Some(tag) = infer_language_tag_from_segment(seg) {
            return Some(tag);
        }
    }
    None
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

/// Scans the leading header lines of raw `.aff` bytes for a `SET <encoding>` directive,
/// splitting on `\n`, `\r\n`, and standalone `\r` line endings.
fn detect_declared_encoding(aff_raw: &[u8]) -> Option<String> {
    let body = aff_raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(aff_raw);
    for line in body
        .split(|&b| b == b'\n' || b == b'\r')
        .filter(|l| !l.is_empty())
        .take(256)
    {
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

/// Iterates over lines identically to `spellbook-0.4.2`'s `Lines::new` / `advance_line`:
/// strips a leading UTF-8 BOM and skips every `#` comment line (ignoring leading whitespace).
fn spellbook_lines(text: &str) -> impl Iterator<Item = &str> {
    text.strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
}

/// Parses one recognized `FLAG` mode token identically to `spellbook::aff::FlagType::from_str`
/// (exact case: `"UTF-8"`, `"long"`, or `"num"`).
fn parse_flag_mode_token(mode: &str) -> Option<&'static str> {
    match mode {
        "UTF-8" => Some("utf-8"),
        "long" => Some("long"),
        "num" => Some("num"),
        _ => None,
    }
}

/// Extracts the raw flag slice from one `.dic` entry line AND an exact O(N) upper bound on
/// `spellbook-0.4.2`'s internal whitespace-lookahead byte work for that line.
///
/// Mirrors `spellbook-0.4.2/src/aff/parser.rs::parse_dic_line`:
/// - trims outer whitespace and skips comment lines starting with `/` (length > 1);
/// - fast path (`/` before any `\`, `' '`, or `'\t'`, with `idx != 0`): takes
///   `split_whitespace().next()` after `'/'` so `word/ 1` resolves alias `1`;
/// - slow path (contains `' '`, `\`, or leading `/`): terminates at `'\t'` (even after `' '`),
///   stops at morphological tags (`<space><ws*><lowercase><lowercase>:`), and takes non-whitespace
///   chars immediately after an unescaped `'/'`.
fn extract_dic_flag_str_and_ws_work(raw_line: &str) -> (Option<&str>, usize) {
    let line = raw_line.trim();
    if line.is_empty() || (line.starts_with('/') && line.len() > 1) {
        return (None, 0);
    }
    let Some(first_idx) = line.find(['/', '\\', ' ', '\t']) else {
        return (None, 0);
    };
    let first_byte = line.as_bytes()[first_idx];
    if first_byte == b'/' && first_idx != 0 {
        let flagset = line[first_idx + 1..]
            .split_whitespace()
            .next()
            .unwrap_or("");
        return ((!flagset.is_empty()).then_some(flagset), 0);
    }
    if first_byte == b'\t' {
        return (None, 0);
    }

    let tail = &line[first_idx..];
    let mut ws_scan_bytes: usize = 0;
    let mut cached_ws_run_end: usize = 0;
    let mut escaped = false;
    let mut iter = tail.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        match ch {
            '/' if escaped => {
                escaped = false;
                continue;
            }
            '/' if idx != 0 => {
                let rest = &tail[idx + 1..];
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                let flags = &rest[..end];
                return ((!flags.is_empty()).then_some(flags), ws_scan_bytes);
            }
            '\t' => return (None, ws_scan_bytes),
            ' ' => {
                // Consume ONLY consecutive ASCII spaces (`' '`) so a following `'\t'` still
                // terminates the entry on the next iteration identically to `spellbook`.
                let run_start = idx;
                let mut ascii_spaces: usize = 1;
                while iter.peek().is_some_and(|&(_, c)| c == ' ') {
                    iter.next();
                    ascii_spaces += 1;
                }
                let after_spaces = iter.peek().map_or(tail.len(), |&(p, _)| p);
                if run_start >= cached_ws_run_end {
                    let rel = tail[after_spaces..]
                        .find(|c: char| !c.is_whitespace())
                        .unwrap_or(tail.len() - after_spaces);
                    cached_ws_run_end = after_spaces + rel;
                }
                // Each `' '` inside this whitespace run scans at most up to `cached_ws_run_end`
                // in `spellbook`'s `input[idx + 1..].find(|c| !c.is_whitespace())`.
                ws_scan_bytes = ws_scan_bytes.saturating_add(
                    ascii_spaces.saturating_mul(cached_ws_run_end.saturating_sub(run_start)),
                );
                if cached_ws_run_end < tail.len() {
                    let mut look = tail[cached_ws_run_end..].chars();
                    if look.next().is_some_and(char::is_lowercase)
                        && look.next().is_some_and(char::is_lowercase)
                        && look.next() == Some(':')
                    {
                        return (None, ws_scan_bytes);
                    }
                }
                escaped = false;
                continue;
            }
            _ => {}
        }
        escaped = ch == '\\';
    }
    (None, ws_scan_bytes)
}

fn count_raw_flags(flag_mode: Option<&str>, flags: &str) -> usize {
    if flags.is_empty() {
        return 0;
    }
    match flag_mode {
        Some("num") => flags.split(',').filter(|p| !p.is_empty()).count(),
        Some("long") => flags.len().div_ceil(2),
        Some("utf-8") => flags.encode_utf16().count(),
        _ => flags.len(),
    }
}

fn resolve_flag_len(flag_mode: Option<&str>, af_lens: &[usize], raw_flags: &str) -> usize {
    if !af_lens.is_empty()
        && flag_mode != Some("num")
        && let Ok(idx) = raw_flags.parse::<u16>()
        && let idx = usize::from(idx)
        && idx >= 1
        && idx <= af_lens.len()
    {
        return af_lens[idx - 1];
    }
    count_raw_flags(flag_mode, raw_flags)
}

/// Single-pass sequential `.aff` + `.dic` analyzer matching `spellbook-0.4.2`'s exact uppercase
/// `AFF_PARSERS`, `#` comment skipping, sequential `FLAG` mode updates, `split_once('/')` affix
/// continuations, `AF` alias tables, and `.dic` line rules.
///
/// Serves as the single source of truth for BOTH legacy non-ASCII `FLAG long` validation (in
/// `decode_hunspell_pair`) AND expanded flag / whitespace resource budgets (before
/// `spellbook::Dictionary::new`). Returns whether any recognized `FLAG` directive was declared.
fn analyze_hunspell_pair(
    aff_utf8: &str,
    dic_utf8: &str,
    check_legacy_non_ascii_long: bool,
    enforce_budgets: bool,
) -> Result<bool, SessionError> {
    const SINGLE_FLAG_DIRECTIVES: &[&str] = &[
        "FORBIDDENWORD",
        "CIRCUMFIX",
        "KEEPCASE",
        "NEEDAFFIX",
        "NOSUGGEST",
        "SUBSTANDARD",
        "WARN",
        "COMPOUNDFLAG",
        "COMPOUNDBEGIN",
        "COMPOUNDMIDDLE",
        "COMPOUNDEND",
        "ONLYINCOMPOUND",
        "COMPOUNDPERMITFLAG",
        "COMPOUNDFORBIDFLAG",
        "COMPOUNDROOT",
        "FORCEUCASE",
    ];
    const LEGACY_LONG_ERR: &str = "dictionary uses non-ASCII FLAG long flags in a legacy encoding, which is not supported; convert the dictionary to UTF-8 or FLAG num";

    let mut flag_mode: Option<&'static str> = None;
    let mut any_flag_declared = false;
    let mut af_lens: Vec<usize> = Vec::new();
    let mut af_remaining: usize = 0;
    let mut total_flags: usize = 0;

    for line in spellbook_lines(aff_utf8) {
        let mut parts = line.split_whitespace();
        let Some(cmd) = parts.next() else {
            continue;
        };
        let in_legacy_long = check_legacy_non_ascii_long && flag_mode == Some("long");
        match cmd {
            "FLAG" => {
                if let Some(mode) = parts.next()
                    && let Some(parsed) = parse_flag_mode_token(mode)
                {
                    flag_mode = Some(parsed);
                    any_flag_declared = true;
                }
            }
            "AF" => {
                if let Some(val) = parts.next() {
                    // Match `spellbook::aff::parser::parse_flag_aliases`: each `AF <N>` header
                    // starts a table appended onto `af_lens`, parsed under the `flag_mode` active
                    // at that line.
                    if af_remaining == 0 {
                        if let Ok(n) = val.parse::<usize>() {
                            af_remaining = n;
                            if enforce_budgets {
                                af_lens.reserve(n.min(4096));
                            }
                        }
                    } else {
                        if in_legacy_long && !val.is_ascii() {
                            return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
                        }
                        if enforce_budgets {
                            let len = count_raw_flags(flag_mode, val);
                            af_lens.push(len);
                            total_flags = total_flags.saturating_add(len);
                            if total_flags > MAX_DICTIONARY_EXPANDED_FLAGS {
                                return Err(SessionError::InvalidInput(
                                    "Hunspell dictionary exceeds expanded flag memory budget"
                                        .into(),
                                ));
                            }
                        }
                        af_remaining -= 1;
                    }
                }
            }
            "PFX" | "SFX" => {
                let flag_tok = parts.next();
                if in_legacy_long && flag_tok.is_some_and(|tok| !tok.is_ascii()) {
                    return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
                }
                let _strip_or_cross = parts.next();
                if let Some(add_tok) = parts.next()
                    && let Some((_, raw_flags)) = add_tok.split_once('/')
                {
                    // Match `spellbook`: `split_word_and_flagset_naive` splits on the first `/`
                    // without backslash escaping and resolves under the current `flag_mode`.
                    if in_legacy_long && !raw_flags.is_ascii() {
                        return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
                    }
                    if enforce_budgets {
                        total_flags = total_flags
                            .saturating_add(resolve_flag_len(flag_mode, &af_lens, raw_flags));
                        if total_flags > MAX_DICTIONARY_EXPANDED_FLAGS {
                            return Err(SessionError::InvalidInput(
                                "Hunspell dictionary exceeds expanded flag memory budget".into(),
                            ));
                        }
                    }
                }
            }
            "COMPOUNDRULE" => {
                if in_legacy_long && parts.next().is_some_and(|tok| !tok.is_ascii()) {
                    return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
                }
            }
            "CHECKCOMPOUNDPATTERN" => {
                if in_legacy_long {
                    for tok in parts.take(2) {
                        if let Some((_, raw_flags)) = tok.split_once('/')
                            && !raw_flags.is_ascii()
                        {
                            return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
                        }
                    }
                }
            }
            _ if in_legacy_long
                && SINGLE_FLAG_DIRECTIVES.contains(&cmd)
                && parts.next().is_some_and(|tok| !tok.is_ascii()) =>
            {
                return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
            }
            _ => {}
        }
    }

    let dic_in_legacy_long = check_legacy_non_ascii_long && flag_mode == Some("long");
    if !enforce_budgets && !dic_in_legacy_long {
        return Ok(any_flag_declared);
    }

    // Match `spellbook-0.4.2`: skip leading `#` comments and the first non-comment row-count line,
    // then ignore `#` comments, empty lines, and `/...` comment lines on all entry lines.
    let mut total_ws_scan_bytes: usize = 0;
    for raw_line in spellbook_lines(dic_utf8).skip(1) {
        let line = raw_line.trim();
        if line.is_empty() || (line.starts_with('/') && line.len() > 1) {
            continue;
        }
        if enforce_budgets && line.len() > u16::MAX as usize {
            return Err(SessionError::InvalidInput(
                "Hunspell dictionary entry exceeds 65,535-byte limit".into(),
            ));
        }
        let (flags_opt, ws_scan) = extract_dic_flag_str_and_ws_work(line);
        if enforce_budgets {
            total_ws_scan_bytes = total_ws_scan_bytes.saturating_add(ws_scan);
            if total_ws_scan_bytes > MAX_DICTIONARY_WHITESPACE_SCAN_BYTES {
                return Err(SessionError::InvalidInput(
                    "Hunspell dictionary contains excessive internal whitespace".into(),
                ));
            }
        }
        if let Some(flags) = flags_opt {
            if dic_in_legacy_long && !flags.is_ascii() {
                return Err(SessionError::InvalidInput(LEGACY_LONG_ERR.into()));
            }
            if enforce_budgets {
                total_flags =
                    total_flags.saturating_add(resolve_flag_len(flag_mode, &af_lens, flags));
                if total_flags > MAX_DICTIONARY_EXPANDED_FLAGS {
                    return Err(SessionError::InvalidInput(
                        "Hunspell dictionary exceeds expanded flag memory budget".into(),
                    ));
                }
            }
        }
    }
    Ok(any_flag_declared)
}

fn validate_hunspell_flag_budget(aff_utf8: &str, dic_utf8: &str) -> Result<(), SessionError> {
    let _ = analyze_hunspell_pair(aff_utf8, dic_utf8, false, true)?;
    Ok(())
}

/// Rewrites a non-UTF-8 `SET <encoding>` directive line to `SET UTF-8` after transcoding so
/// the normalized `.aff` file stays self-consistent when stored and re-opened later.
/// When `inject_utf8_flags` is true (legacy single-byte encoding with no `FLAG` directive),
/// inserts `FLAG UTF-8` so transcoded non-ASCII single-byte flags keep distinct identities.
fn rewrite_set_utf8(aff: &str, inject_utf8_flags: bool) -> String {
    let mut out = String::with_capacity(aff.len() + 24);
    let mut replaced = false;
    for line in aff.split('\n') {
        if !replaced {
            let trimmed = line.trim();
            let mut parts = trimmed.split_whitespace();
            if let (Some(cmd), Some(_enc)) = (parts.next(), parts.next())
                && cmd.eq_ignore_ascii_case("SET")
            {
                out.push_str("SET UTF-8\n");
                if inject_utf8_flags {
                    out.push_str("FLAG UTF-8\n");
                }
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
    let dic_utf8 = normalize_newlines(&dic_decoded);
    let aff_utf8 = if encoding == encoding_rs::UTF_8 {
        aff_norm
    } else {
        let any_flag_declared = analyze_hunspell_pair(&aff_norm, &dic_utf8, true, false)?;
        // Single-byte legacy dictionaries without an explicit FLAG directive used 1 byte = 1 flag.
        // After transcoding to UTF-8, `FLAG UTF-8` preserves a 1-to-1 flag per Unicode scalar so
        // distinct non-ASCII single-byte flags never collapse onto the same UTF-8 leading byte.
        let inject_utf8_flags = !any_flag_declared;
        rewrite_set_utf8(&aff_norm, inject_utf8_flags)
    };

    // Enforce limits on the normalized UTF-8 output too so transcoding expansion can never store
    // a file that reload would reject.
    if aff_utf8.len() > MAX_DICTIONARY_AFF_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "normalized dictionary .aff file exceeds maximum size of {} MiB",
            MAX_DICTIONARY_AFF_BYTES / (1024 * 1024)
        )));
    }
    if dic_utf8.len() > MAX_DICTIONARY_DIC_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "normalized dictionary .dic file exceeds maximum size of {} MiB",
            MAX_DICTIONARY_DIC_BYTES / (1024 * 1024)
        )));
    }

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
    // Preflight the ZIP central directory in O(1) memory BEFORE `zip::ZipArchive::new` allocates
    // metadata, blocking spoofed EOCD counts and duplicate physical filenames past the entry cap.
    preflight_zip_entries(zip_bytes, MAX_DICTIONARY_ARCHIVE_ENTRIES).map_err(|err| match err {
        ZipSniffError::TooManyEntries(n) => SessionError::InvalidInput(format!(
            "dictionary archive contains too many entries ({n}; maximum is {MAX_DICTIONARY_ARCHIVE_ENTRIES})"
        )),
        ZipSniffError::PathTooLong => SessionError::InvalidInput(
            "dictionary archive contains an overly long entry path".into(),
        ),
        ZipSniffError::NotZip | ZipSniffError::Malformed => {
            SessionError::InvalidInput("invalid dictionary archive: malformed ZIP container".into())
        }
    })?;
    let mut archive = open_zip_archive(Cursor::new(zip_bytes))
        .map_err(|e| SessionError::InvalidInput(format!("invalid dictionary archive: {e}")))?;
    // Defense in depth: re-check the entry count reported by `zip::ZipArchive` after opening.
    if archive.len() > MAX_DICTIONARY_ARCHIVE_ENTRIES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary archive contains too many entries ({}; maximum is {MAX_DICTIONARY_ARCHIVE_ENTRIES})",
            archive.len()
        )));
    }

    // Group matching (normalized_stem_key -> (full_relative_stem, entry_index)).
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
        let replaced = raw_name.replace('\\', "/");
        let name = replaced.trim_start_matches("./");
        if name.starts_with('/') || name.split('/').any(|seg| seg == "..") {
            continue;
        }
        let file_name = name.rsplit('/').next().unwrap_or(name);
        let lower = file_name.to_ascii_lowercase();
        // Skip dotfiles and LibreOffice hyphenation files (`hyph_*.dic`), but NEVER skip `th_*`
        // for `.aff`/`.dic` (Thai uses `th_TH.aff`/`th_TH.dic`; thesauri use `.dat`/`.idx`).
        if lower.starts_with('.') || lower.starts_with("hyph_") || lower.starts_with("hyph-") {
            continue;
        }
        if lower.ends_with(".aff") && name.len() > 4 {
            let rel_stem = &name[..name.len() - 4];
            let key = rel_stem.to_ascii_lowercase();
            aff_entries.insert(key, (rel_stem.to_string(), idx));
        } else if lower.ends_with(".dic") && name.len() > 4 {
            let rel_stem = &name[..name.len() - 4];
            let key = rel_stem.to_ascii_lowercase();
            dic_entries.insert(key, (rel_stem.to_string(), idx));
        } else if license_idx.is_none()
            && (lower == "license"
                || lower == "license.txt"
                || lower == "copying"
                || lower.starts_with("readme"))
        {
            license_idx = Some(idx);
        }
    }

    let mut raw_pairs: Vec<(String, usize, usize)> = Vec::new();
    for (key, (rel_stem, aff_i)) in &aff_entries {
        if let Some((_, dic_i)) = dic_entries.get(key) {
            raw_pairs.push((rel_stem.clone(), *aff_i, *dic_i));
        }
    }
    if raw_pairs.is_empty() {
        return Err(SessionError::InvalidInput(
            "archive does not contain a matching Hunspell .aff and .dic pair".into(),
        ));
    }

    // Strip a leading `dictionaries/` prefix ONLY when every discovered pair shares it (using
    // byte-level ASCII prefix matching so non-ASCII stems like `abcdefghijklé` can never panic).
    const DICTS_PREFIX: &[u8] = b"dictionaries/";
    let has_dicts_prefix = |s: &str| -> bool {
        s.len() > DICTS_PREFIX.len()
            && s.as_bytes()[..DICTS_PREFIX.len()].eq_ignore_ascii_case(DICTS_PREFIX)
    };
    let strip_dicts_prefix = raw_pairs.iter().all(|(s, _, _)| has_dicts_prefix(s));
    let pairs: Vec<(String, usize, usize)> = raw_pairs
        .into_iter()
        .map(|(s, a, d)| {
            let display = if strip_dicts_prefix {
                // Safe: `has_dicts_prefix` verified the first `DICTS_PREFIX.len()` bytes are ASCII.
                s[DICTS_PREFIX.len()..].to_string()
            } else {
                s
            };
            (display, a, d)
        })
        .collect();

    let available_stems: Vec<String> = pairs.iter().map(|(s, _, _)| s.clone()).collect();
    let chosen = if let Some(want) = preferred_stem {
        // Match against the exact advertised stems FIRST (without trimming whitespace or
        // stripping `./` / `dictionaries/`) so stems like `en` and `en ` or `./en/index` and
        // `dictionaries/en/index` always round-trip unambiguously.
        let want_raw = want.replace('\\', "/").to_ascii_lowercase();
        let exact = pairs
            .iter()
            .find(|(s, _, _)| s.to_ascii_lowercase() == want_raw)
            .cloned();
        let fallback = if exact.is_none() {
            let want_trimmed = want_raw.trim();
            let trimmed_match = pairs
                .iter()
                .find(|(s, _, _)| s.to_ascii_lowercase() == want_trimmed)
                .cloned();
            trimmed_match.or_else(|| {
                let want_no_dot = want_trimmed.trim_start_matches("./");
                let want_stripped = if strip_dicts_prefix {
                    want_no_dot
                        .strip_prefix("dictionaries/")
                        .unwrap_or(want_no_dot)
                } else {
                    want_no_dot
                };
                pairs
                    .iter()
                    .find(|(s, _, _)| s.to_ascii_lowercase() == want_stripped)
                    .cloned()
            })
        } else {
            None
        };
        exact.or(fallback).ok_or_else(|| {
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
                let leaf = s.rsplit('/').next().unwrap_or(s);
                let is_generic = leaf.eq_ignore_ascii_case("index");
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
    let display_name = name.trim();
    if display_name.is_empty() || display_name.len() > MAX_DICTIONARY_NAME_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary name must be 1 to {MAX_DICTIONARY_NAME_BYTES} bytes"
        )));
    }
    if display_name.chars().any(char::is_control) {
        return Err(SessionError::InvalidInput(
            "dictionary name cannot contain control characters".into(),
        ));
    }
    let derive_from_name = id.trim().is_empty();
    let inferred_lang = derive_from_name
        .then(|| infer_language_tag_from_stem(display_name))
        .flatten();
    let valid_id = if derive_from_name {
        let slug = crate::slugify_ascii(display_name, 48);
        let candidate = if slug.is_empty() {
            inferred_lang
                .clone()
                .unwrap_or_else(|| "custom-dictionary".to_string())
        } else {
            slug
        };
        validate_dictionary_id(&candidate)?
    } else {
        validate_dictionary_id(id)?
    };
    let clean_source = match source {
        Some(raw) => {
            let s = raw.trim().to_string();
            if s.is_empty() {
                None
            } else if s.len() > MAX_DICTIONARY_SOURCE_BYTES || s.chars().any(char::is_control) {
                return Err(SessionError::InvalidInput(format!(
                    "dictionary source must be at most {MAX_DICTIONARY_SOURCE_BYTES} printable bytes"
                )));
            } else {
                Some(s)
            }
        }
        None => None,
    };
    let clean_license = match license {
        Some(raw) => {
            let s = raw.trim().to_string();
            if s.is_empty() {
                None
            } else if s.len() > MAX_DICTIONARY_LICENSE_BYTES {
                return Err(SessionError::InvalidInput(format!(
                    "dictionary license text exceeds {} KiB limit",
                    MAX_DICTIONARY_LICENSE_BYTES / 1024
                )));
            } else {
                Some(s)
            }
        }
        None => None,
    };
    let normalized_lang = match language {
        Some(raw) if !raw.trim().is_empty() => Some(normalize_language_tag(raw).ok_or_else(|| {
            SessionError::InvalidInput(format!(
                "invalid dictionary language tag '{raw}' (expected BCP-47 such as en-US or pt-BR)"
            ))
        })?),
        _ => inferred_lang,
    };

    let (declared_encoding, aff_utf8, dic_utf8) = decode_hunspell_pair(aff_raw, dic_raw)?;
    validate_hunspell_flag_budget(&aff_utf8, &dic_utf8)?;

    let mut hasher = Sha256Hasher::new();
    hasher.update(aff_utf8.as_bytes());
    hasher.update(&[0]);
    hasher.update(dic_utf8.as_bytes());
    let sha256 = format_sha256_hex(&hasher.finalize());

    // Isolate unexpected panics in third-party `.aff`/`.dic` parsing on unwind targets (native).
    // On `wasm32` (`panic = abort`), the browser worker isolates any fatal trap and restarts cleanly.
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
        source: clean_source,
        license: clean_license,
    };

    let meta_len = serde_json::to_vec(&info)
        .map_err(|e| {
            SessionError::InvalidInput(format!("failed to encode dictionary metadata: {e}"))
        })?
        .len();
    if meta_len > MAX_DICTIONARY_META_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary metadata exceeds {} KiB limit",
            MAX_DICTIONARY_META_BYTES / 1024
        )));
    }

    let files = NormalizedDictionaryFiles {
        info: info.clone(),
        aff_utf8: aff_bytes_vec,
        dic_utf8: dic_bytes_vec,
    };
    let loaded = LoadedDictionary { info, dict: parsed };
    Ok((loaded, files))
}

/// Verifies that normalized UTF-8 `.aff` and `.dic` bytes match `expected_sha256` using the
/// single core content-digest formula.
pub fn verify_dictionary_digest(expected_sha256: &str, aff_utf8: &[u8], dic_utf8: &[u8]) -> bool {
    let mut hasher = Sha256Hasher::new();
    hasher.update(aff_utf8);
    hasher.update(&[0]);
    hasher.update(dic_utf8);
    format_sha256_hex(&hasher.finalize()) == expected_sha256
}

/// Reloads and verifies an already-normalized dictionary from Local Library or IndexedDB while
/// preserving its stored `DictionaryInfo` (including original declared `encoding` such as
/// `ISO8859-1`) so warm session cache equality holds identically across runtimes.
pub fn reload_normalized_dictionary(
    info: DictionaryInfo,
    aff_utf8: &[u8],
    dic_utf8: &[u8],
) -> Result<LoadedDictionary, SessionError> {
    let valid_id = validate_dictionary_id(&info.id)?;
    if valid_id != info.id {
        return Err(SessionError::InvalidInput(
            "stored dictionary metadata id is not canonical".into(),
        ));
    }
    let meta_len = serde_json::to_vec(&info)
        .map_err(|e| {
            SessionError::InvalidInput(format!("failed to encode dictionary metadata: {e}"))
        })?
        .len();
    if meta_len > MAX_DICTIONARY_META_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "dictionary metadata exceeds {} KiB limit",
            MAX_DICTIONARY_META_BYTES / 1024
        )));
    }
    if aff_utf8.len() != info.aff_bytes
        || dic_utf8.len() != info.dic_bytes
        || aff_utf8.len() > MAX_DICTIONARY_AFF_BYTES
        || dic_utf8.len() > MAX_DICTIONARY_DIC_BYTES
    {
        return Err(SessionError::InvalidInput(format!(
            "stored dictionary '{}' failed size integrity check",
            info.id
        )));
    }
    let aff_str = std::str::from_utf8(aff_utf8)
        .map_err(|_| SessionError::InvalidInput("stored .aff is not valid UTF-8".into()))?;
    let dic_str = std::str::from_utf8(dic_utf8)
        .map_err(|_| SessionError::InvalidInput("stored .dic is not valid UTF-8".into()))?;

    if !verify_dictionary_digest(&info.sha256, aff_utf8, dic_utf8) {
        return Err(SessionError::InvalidInput(format!(
            "stored dictionary '{}' failed integrity check",
            info.id
        )));
    }

    validate_hunspell_flag_budget(aff_str, dic_str)?;

    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        spellbook::Dictionary::new(aff_str, dic_str)
    }))
    .map_err(|_| {
        SessionError::InvalidInput(
            "Hunspell dictionary parser aborted while reading stored .aff/.dic pair".into(),
        )
    })?
    .map_err(|err| SessionError::InvalidInput(format!("invalid Hunspell dictionary: {err}")))?;

    Ok(LoadedDictionary { info, dict: parsed })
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
