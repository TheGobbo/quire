//! Asset-library naming and conflict policy shared by Local Native and Browser WASM.
//!
//! Adapters own the lookups (directory scans and OS stat on native, in-memory maps in the
//! browser) and pass in what they found. Every upload runs validation first and the conflict
//! checks second: craft uploads get a [`CraftUpload`] only after validation passes, and fonts are
//! checked with [`font_upload_name`] and [`validate_font_upload`] before [`check_font_conflicts`].

use std::collections::{BTreeMap, HashSet};

use unicode_normalization::UnicodeNormalization;

use crate::error::{ErrorCode, ErrorReason, SessionError};
use crate::images::validate_and_decode_image_asset;
use crate::policy::MAX_SAFE_FILENAME_LEN;
use crate::typeset::{
    FontAdmissionErrorCode, FontAdmissionRecord, FontDecision, FontZipExtraction,
    QuarantinedFontEntry, admit_font_bytes, extract_fonts_from_zip,
};

/// Craft-image categories. One asset-ID namespace spans all three.
pub const CRAFT_CATEGORIES: [&str; 3] = ["initials", "ornaments", "pages"];

/// Bulk upload and stored initials use the same letter evidence as the typesetter.
/// Omit ambiguous names so that the artist can assign them explicitly.
pub fn initial_asset_letters(names: &[String]) -> BTreeMap<String, char> {
    names
        .iter()
        .filter_map(|id| crate::model::initial_asset_letter(id).map(|ch| (id.clone(), ch)))
        .collect()
}

/// Asset IDs and stored font filenames, in UTF-8 bytes.
const MAX_ASSET_ID_BYTES: usize = 80;

/// A broken library rule, with the stable wire code (`invalid_input` or `asset_exists`) and
/// a typed cause for rejected images or fonts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRuleError {
    pub code: ErrorCode,
    pub message: String,
    pub font_admission_code: Option<FontAdmissionErrorCode>,
    reason: Option<ErrorReason>,
}

impl LibraryRuleError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::InvalidInput,
            message: message.into(),
            font_admission_code: None,
            reason: None,
        }
    }

    fn invalid_font(admission_code: FontAdmissionErrorCode, message: impl Into<String>) -> Self {
        Self {
            font_admission_code: Some(admission_code),
            ..Self::invalid(message)
        }
    }

    fn exists(message: String) -> Self {
        Self {
            code: ErrorCode::AssetExists,
            ..Self::invalid(message)
        }
    }

    /// Preserve the same cause and limits as a rejection while editing the book.
    pub fn rejection(&self) -> Option<SessionError> {
        self.reason.map(|reason| SessionError::Rejected {
            reason,
            message: self.message.clone(),
        })
    }
}

impl std::fmt::Display for LibraryRuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Case-folded NFC key under which two names collide on POSIX, NTFS, APFS, and HFS+.
pub fn normalized_asset_key(name: &str) -> String {
    let lowered: String = name.nfc().flat_map(char::to_lowercase).collect();
    lowered.nfc().collect()
}

/// The stored name that `name` collides with: an exact match, else the first stored name with
/// the same [`normalized_asset_key`].
pub fn find_colliding_name<'a>(
    stored: impl IntoIterator<Item = &'a str>,
    name: &str,
) -> Option<&'a str> {
    let key = normalized_asset_key(name);
    let mut folded = None;
    for candidate in stored {
        if candidate == name {
            return Some(candidate);
        }
        if folded.is_none() && normalized_asset_key(candidate) == key {
            folded = Some(candidate);
        }
    }
    folded
}

/// A reviewed library can authorize a folded name only if its actual file
/// is unambiguous. An exact stored spelling can still be reviewed directly.
/// Browser libraries may contain legacy filenames with a different upload name.
pub fn font_upload_targets<'a>(
    stored: &'a [String],
    aliases: &[String],
) -> BTreeMap<String, Option<&'a str>> {
    let mut targets = BTreeMap::new();
    for (name, spelling) in stored.iter().zip(stored).chain(stored.iter().zip(aliases)) {
        let file = Some(name.as_str());
        let target = targets
            .entry(normalized_asset_key(spelling))
            .or_insert(file);
        if *target != file {
            *target = None;
        }
    }
    targets
}

/// Returns `true` when the base stem of `segment` (before the first `.`, trailing spaces
/// ignored) is a Windows device name: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`,
/// `COM0`..`COM9`, `LPT0`..`LPT9`, or `COM`/`LPT` with a superscript digit, in any case.
pub fn is_windows_reserved_name(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|reserved| base.eq_ignore_ascii_case(reserved))
    {
        return true;
    }
    // Compare by `char`, never by byte slice, so multi-byte stems such as "Noé" cannot panic.
    let mut chars = base.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    match (chars.next(), chars.next()) {
        (Some(digit), None) => {
            (prefix.eq_ignore_ascii_case("com") || prefix.eq_ignore_ascii_case("lpt"))
                && (digit.is_ascii_digit() || matches!(digit, '\u{00B9}' | '\u{00B2}' | '\u{00B3}'))
        }
        _ => false,
    }
}

/// Returns `true` when `segment` is one safe file or directory name on POSIX and Windows: at most
/// `max_len` UTF-8 bytes, no surrounding whitespace, no leading `-` (unless allowed), no leading
/// or trailing `.`, no `..`, no path separator, Windows-illegal, or control character, and no
/// Windows device name.
pub fn is_safe_path_segment(segment: &str, max_len: usize, allow_leading_dash: bool) -> bool {
    !(segment.is_empty()
        || segment.trim() != segment
        || segment.len() > max_len
        || (!allow_leading_dash && segment.starts_with('-'))
        || segment.starts_with('.')
        || segment.ends_with('.')
        || segment.contains("..")
        || segment.chars().any(|c| {
            matches!(c, '<' | '>' | '"' | '/' | '\\' | '|' | '?' | '*' | ':') || c.is_control()
        })
        || is_windows_reserved_name(segment))
}

/// Returns `true` for Unicode bidi override, isolate, and mark characters and the line and
/// paragraph separators, which can spoof a file extension or break a line inside a file name.
pub fn is_unsafe_filename_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'..='\u{200F}'
            | '\u{2028}'..='\u{2029}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Sanitizes a user-facing upload or download file name while preserving Unicode letters and
/// digits: drops path separators, control and bidi or line-separator format characters, quotes,
/// and Windows-forbidden characters, trims spaces and dots, prefixes Windows device names, and
/// caps the length with the extension kept.
pub fn sanitize_download_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file.bin");
    let cleaned: String = base
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !is_unsafe_filename_format_char(c)
                && !matches!(
                    c,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\''
                )
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let trimmed = trimmed.trim();
    if trimmed.is_empty() {
        return "file.bin".to_string();
    }
    let safe = if is_windows_reserved_name(trimmed) {
        format!("file_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if safe.chars().count() <= MAX_SAFE_FILENAME_LEN {
        return safe;
    }
    if let Some((stem, ext)) = safe.rsplit_once('.')
        && !ext.is_empty()
        && ext.chars().count() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN
            .saturating_sub(ext.chars().count() + 1)
            .max(1);
        let short_stem: String = stem.chars().take(max_stem).collect();
        let short_stem = short_stem.trim_end_matches(['.', ' ']);
        let stem_part = if short_stem.is_empty() {
            "file"
        } else {
            short_stem
        };
        return format!("{stem_part}.{ext}");
    }
    safe.chars().take(MAX_SAFE_FILENAME_LEN).collect()
}

/// Sanitizes a file name to ASCII letters, digits, `.`, `-`, and `_`, every other character
/// becoming `_`, then trims dots, prefixes Windows device names, and caps the length with the
/// extension kept.
pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file.bin");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        return "file.bin".to_string();
    }
    let mut safe = if is_windows_reserved_name(trimmed) {
        format!("file_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if safe.len() <= MAX_SAFE_FILENAME_LEN {
        return safe;
    }
    if let Some((stem, ext)) = safe.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
        let short_stem: String = stem.chars().take(max_stem).collect();
        safe = format!("{short_stem}.{ext}");
        return safe;
    }
    safe.chars().take(MAX_SAFE_FILENAME_LEN).collect()
}

/// Truncates `s` at the largest UTF-8 character boundary at or below `max_bytes`.
pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Sanitizes a font file name in NFC while preserving Unicode letters and digits: keeps Unicode
/// alphanumeric characters plus `.`, `-`, and `_` (mapping every other character to `_`),
/// collapses `..`, trims outer `.`, prefixes Windows device names, and caps the UTF-8 byte length
/// at [`MAX_SAFE_FILENAME_LEN`] with any short extension kept.
pub fn sanitize_font_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("file.bin");
    let nfc: String = base.nfc().collect();
    let mut cleaned: String = nfc
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", ".");
    }
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        return "file.bin".to_string();
    }
    let safe = if is_windows_reserved_name(trimmed) {
        format!("file_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if safe.len() <= MAX_SAFE_FILENAME_LEN {
        return safe;
    }
    if let Some((stem, ext)) = safe.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 16
    {
        let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
        let short_stem = truncate_utf8_bytes(stem, max_stem).trim_end_matches('.');
        let stem_part = if short_stem.is_empty() {
            "file"
        } else {
            short_stem
        };
        return format!("{stem_part}.{ext}");
    }
    let short = truncate_utf8_bytes(&safe, MAX_SAFE_FILENAME_LEN);
    if short.is_empty() {
        "file.bin".to_string()
    } else {
        short.to_string()
    }
}

/// Validates an asset ID or stored font filename as one safe path segment.
pub fn validate_asset_id(asset_id: &str) -> Result<(), LibraryRuleError> {
    if is_safe_path_segment(asset_id, MAX_ASSET_ID_BYTES, false) {
        return Ok(());
    }
    Err(LibraryRuleError::invalid(
        "asset_id must be 1..=80 characters without leading '-' or '.', trailing '.', spaces at ends, Windows-illegal or reserved filename characters, path separators, '..', or control characters",
    ))
}

fn validate_craft_id(id: &str) -> Result<(), LibraryRuleError> {
    validate_asset_id(id)?;
    if id.contains('.') {
        return Err(LibraryRuleError::invalid(
            "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')",
        ));
    }
    Ok(())
}

/// A typed name keeps its spelling unless it matches a stored ornament. For an
/// automatic name, preserve recognizable Latin stems and give unnamed art a free ID.
pub fn ornament_upload_id(
    filename: &str,
    typed: &str,
    existing: &[String],
) -> Result<String, LibraryRuleError> {
    let typed = typed.trim();
    let id = if typed.is_empty() {
        let base = filename.rsplit(['/', '\\']).next().unwrap_or_default();
        let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
        let mut slug = String::new();
        let mut separator = false;
        for ch in stem
            .nfd()
            .filter(|&c| !unicode_normalization::char::is_combining_mark(c))
        {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                if slug.is_empty() && !ch.is_ascii_alphanumeric() {
                    continue;
                }
                if separator && !slug.is_empty() {
                    slug.push('-');
                }
                separator = false;
                slug.push(ch);
                if slug.len() >= MAX_ASSET_ID_BYTES {
                    break;
                }
            } else {
                separator = true;
            }
        }
        slug.truncate(MAX_ASSET_ID_BYTES);
        let stem = slug.trim_end_matches(['_', '-']);
        if validate_craft_id(stem).is_err() {
            let taken: HashSet<_> = existing.iter().map(|id| normalized_asset_key(id)).collect();
            let mut name = String::from("ornament");
            for n in 2.. {
                if !taken.contains(&name) {
                    break;
                }
                name = format!("ornament-{n}");
            }
            return Ok(name);
        }
        stem.to_string()
    } else {
        validate_craft_id(typed)?;
        typed.to_string()
    };
    Ok(find_colliding_name(existing.iter().map(String::as_str), &id).map_or(id, str::to_owned))
}

/// A content ID never falls back to a filename, even when absent from the library.
fn font_digest_query(query: &str) -> Option<String> {
    let digest = query.trim().to_ascii_lowercase();
    FontDecision::valid_digest(&digest).then_some(digest)
}

pub(crate) fn reviewed_quarantined_font<'a>(
    query: &str,
    entries: &'a [QuarantinedFontEntry],
) -> Result<Option<&'a QuarantinedFontEntry>, LibraryRuleError> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(None);
    }
    let key = font_digest_query(query)
        .is_none()
        .then(|| normalized_asset_key(query));
    let mut matches = entries.iter().filter(|entry| {
        entry.digest.eq_ignore_ascii_case(query)
            || key
                .as_ref()
                .is_some_and(|key| normalized_asset_key(&entry.name) == *key)
    });
    let Some(entry) = matches.next() else {
        return Ok(None);
    };
    if matches.any(|other| {
        !other.digest.eq_ignore_ascii_case(&entry.digest)
            || other.is_system_font != entry.is_system_font
    }) {
        return Err(LibraryRuleError::invalid(
            "Ambiguous disabled font name. Specify the SHA-256 digest.",
        ));
    }
    Ok(Some(entry))
}

#[derive(Default, serde::Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct FontRemovalTargets {
    pub names: Vec<String>,
    pub digests: Vec<String>,
}

/// Resolve storage names and book purges together. Only a reviewed digest
/// can address every copy of the same bytes or remove an embedded face.
pub fn font_removal_targets<'a, T>(
    query: &str,
    reviewed: &[String],
    files: impl IntoIterator<Item = (&'a str, T)>,
    digest_of: impl Fn(T) -> String,
) -> Result<FontRemovalTargets, LibraryRuleError> {
    if let Some(digest) = font_digest_query(query) {
        if !reviewed.iter().any(|id| id.eq_ignore_ascii_case(&digest)) {
            return Ok(Default::default());
        }
        let names = files
            .into_iter()
            .filter_map(|(name, file)| (digest_of(file) == digest).then(|| name.to_owned()))
            .collect();
        return Ok(FontRemovalTargets {
            names,
            digests: vec![digest],
        });
    }
    let names: Vec<_> = files.into_iter().map(|(name, _)| name.to_owned()).collect();
    let targets = font_upload_targets(&names, &[]);
    let ambiguous = || LibraryRuleError::invalid("Ambiguous font filename.");
    let lookup = |spelling: &str| match targets.get(&normalized_asset_key(spelling)) {
        Some(None) => Err(ambiguous()),
        target => Ok(target.copied().flatten()),
    };
    let mut target = lookup(query)?;
    if target.is_none() && validate_asset_id(query).is_ok() {
        // Older installs used both filename sanitizers. Neither alias can
        // authorize choosing between two different files.
        let nfc: String = query.nfc().collect();
        let unicode = lookup(&sanitize_font_filename(&nfc))?;
        let ascii = lookup(&sanitize_filename(&nfc))?;
        if unicode.is_some() && ascii.is_some() && unicode != ascii {
            return Err(ambiguous());
        }
        target = unicode.or(ascii);
    }
    Ok(FontRemovalTargets {
        names: target.into_iter().map(str::to_owned).collect(),
        digests: Vec::new(),
    })
}

/// A craft-image upload whose category, ID, and bytes passed validation.
#[derive(Debug)]
pub struct CraftUpload<'a> {
    category: &'a str,
    asset_id: &'a str,
    /// Canonical MIME sniffed from the bytes.
    pub mime: &'static str,
}

/// Validates a craft-image upload before any lookup of stored assets.
pub fn validate_craft_upload<'a>(
    category: &'a str,
    asset_id: &'a str,
    mime_hint: &str,
    bytes: &[u8],
) -> Result<CraftUpload<'a>, LibraryRuleError> {
    if !CRAFT_CATEGORIES.contains(&category) {
        return Err(LibraryRuleError::invalid(
            "category must be 'initials', 'ornaments', or 'pages'",
        ));
    }
    validate_craft_id(asset_id)?;
    let (mime, _) =
        validate_and_decode_image_asset(mime_hint, bytes).map_err(|err| LibraryRuleError {
            reason: Some(err.reason()),
            ..LibraryRuleError::invalid(format!("invalid image asset '{asset_id}': {err}"))
        })?;
    Ok(CraftUpload {
        category,
        asset_id,
        mime,
    })
}

impl CraftUpload<'_> {
    /// Checks, in order, the shared ID namespace (which `overwrite` never lifts), the stored asset
    /// in the same category, and a custom asset of the open book. `stored_in(category)` returns
    /// the stored ID in `category` that collides with this one. Returns that stored ID in this
    /// category when it is spelled differently, since the upload supersedes it.
    pub fn check_conflicts(
        &self,
        overwrite: bool,
        in_open_book: bool,
        mut stored_in: impl FnMut(&str) -> Option<String>,
    ) -> Result<Option<String>, LibraryRuleError> {
        let (id, category) = (self.asset_id, self.category);
        for other in CRAFT_CATEGORIES.into_iter().filter(|c| *c != category) {
            if stored_in(other).is_some() {
                return Err(LibraryRuleError::invalid(format!(
                    "asset '{id}' already exists in {other}; craft asset IDs share one namespace across initials, ornaments, and pages. Remove it from {other} first"
                )));
            }
        }
        let stored = stored_in(category);
        if !overwrite && stored.is_some() {
            return Err(LibraryRuleError::exists(format!(
                "asset '{id}' already exists in {category}; pass overwrite: true or remove it first"
            )));
        }
        if !overwrite && in_open_book {
            return Err(LibraryRuleError::exists(format!(
                "asset '{id}' already exists in the open book; pass overwrite: true or remove it first"
            )));
        }
        Ok(stored.filter(|stored| stored != id))
    }
}

/// Validates one uploaded font before any lookup of stored fonts. Returns its typed
/// [`FontAdmissionRecord`], or a [`LibraryRuleError`] carrying [`FontAdmissionErrorCode`]
/// alongside the human-readable reason.
pub fn validate_font_upload(bytes: &[u8]) -> Result<FontAdmissionRecord, LibraryRuleError> {
    admit_font_bytes(bytes).map_err(|e| LibraryRuleError::invalid_font(e.code(), e.to_string()))
}

/// The font extension that the first four bytes announce, if any. Faces are parsed later by
/// [`validate_font_upload`]; this only reads the signature.
fn sniff_font_ext(bytes: &[u8]) -> Option<&'static str> {
    match bytes.get(..4)? {
        b"OTTO" => Some("otf"),
        b"ttcf" => Some("ttc"),
        b"\x00\x01\x00\x00" | b"true" | b"typ1" => Some("ttf"),
        _ => None,
    }
}

/// The file picker and the installer must agree on whether one approval
/// covers a collection of entries or a single face file.
pub fn is_font_zip_upload(filename: &str, bytes: &[u8]) -> bool {
    crate::typeset::is_zip_bytes(bytes) || filename.to_ascii_lowercase().ends_with(".zip")
}

fn invalid_font_filename() -> LibraryRuleError {
    LibraryRuleError::invalid_font(
        FontAdmissionErrorCode::InvalidFilename,
        "invalid font filename: must include a non-empty name before the file extension",
    )
}

/// The name an uploaded font is stored under, in both runtimes: the upload name made safe by
/// [`sanitize_download_filename`] (the name Local Native receives over HTTP), NFC-normalized and
/// sanitized with Unicode letters and digits preserved by [`sanitize_font_filename`], with a
/// `.ttf`, `.otf`, or `.ttc` extension (the sniffed one when the name has none of these), and
/// capped at 80 UTF-8 bytes. Fails with `invalid_input` when the bytes carry no font signature or
/// no name is left before the extension. Apply it at upload only: fonts stored under an earlier,
/// raw name keep that name.
pub fn font_upload_name(raw_filename: &str, bytes: &[u8]) -> Result<String, LibraryRuleError> {
    let upload_name = sanitize_download_filename(raw_filename);
    let detected_ext = sniff_font_ext(bytes).ok_or_else(|| {
        LibraryRuleError::invalid_font(
            FontAdmissionErrorCode::InvalidContainer,
            "no valid TTF/OTF/TTC font faces found in file",
        )
    })?;
    let sanitized = sanitize_font_filename(&upload_name);
    let (raw_stem, orig_ext) = match sanitized.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, Some(ext.to_ascii_lowercase())),
        _ => (sanitized.as_str(), None),
    };
    let stem = raw_stem.trim_matches(['.', '-']);
    if stem.is_empty() {
        return Err(invalid_font_filename());
    }
    let final_ext = match orig_ext.as_deref() {
        Some(ext @ ("ttf" | "otf" | "ttc")) => ext,
        _ => detected_ext,
    };
    let max_stem = MAX_ASSET_ID_BYTES.saturating_sub(final_ext.len() + 1);
    let stem = truncate_utf8_bytes(stem, max_stem).trim_end_matches(['.', '-']);
    if stem.is_empty() {
        return Err(invalid_font_filename());
    }
    let safe_name = format!("{stem}.{final_ext}");
    validate_asset_id(&safe_name).map_err(|err| {
        LibraryRuleError::invalid_font(FontAdmissionErrorCode::InvalidFilename, err.message)
    })?;
    Ok(safe_name)
}

/// The stored names of one upload's fonts, in order, each by [`font_upload_name`]. A name whose
/// [`normalized_asset_key`] repeats an earlier one gets the first free `-2`, `-3`, ... suffix.
fn font_upload_names<'a>(
    fonts: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<Vec<String>, LibraryRuleError> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for (raw_filename, bytes) in fonts {
        let name = font_upload_name(raw_filename, bytes)?;
        if seen.insert(normalized_asset_key(&name)) {
            names.push(name);
            continue;
        }
        let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, "ttf"));
        let mut n = 2usize;
        loop {
            let suffix = format!("-{n}");
            let max_stem = MAX_ASSET_ID_BYTES
                .saturating_sub(ext.len() + 1 + suffix.len())
                .max(1);
            let prefix = truncate_utf8_bytes(stem, max_stem);
            let trimmed = prefix.trim_end_matches(['.', '-']);
            let stem_part = if trimmed.is_empty() { "font" } else { trimmed };
            let candidate = format!("{stem_part}{suffix}.{ext}");
            if seen.insert(normalized_asset_key(&candidate)) {
                names.push(candidate);
                break;
            }
            n += 1;
        }
    }
    Ok(names)
}

/// Extracts the fonts of an uploaded `.zip` and names each one as [`font_upload_name`] names a
/// single upload, so a font gets the same stored name alone or inside an archive.
pub fn extract_font_upload_zip(zip_bytes: &[u8]) -> Result<FontZipExtraction, LibraryRuleError> {
    let mut extracted = extract_fonts_from_zip(zip_bytes).map_err(|message| {
        LibraryRuleError::invalid_font(FontAdmissionErrorCode::ZipRejected, message)
    })?;
    let names = font_upload_names(
        extracted
            .fonts
            .iter()
            .map(|font| (font.filename.as_str(), font.bytes.as_slice())),
    )?;
    for (font, name) in extracted.fonts.iter_mut().zip(names) {
        font.filename = name;
    }
    Ok(extracted)
}

/// Fails with `asset_exists`, naming each stored font that an upload collides with, unless
/// `overwrite`. Call it only after every font of the upload passed [`validate_font_upload`].
pub fn check_font_conflicts(stored: &[String], overwrite: bool) -> Result<(), LibraryRuleError> {
    match stored {
        _ if overwrite => Ok(()),
        [] => Ok(()),
        [one] => Err(LibraryRuleError::exists(format!(
            "font '{one}' already exists in local library; pass overwrite: true or remove it first"
        ))),
        many => Err(LibraryRuleError::exists(format!(
            "fonts ({}) already exist in local library; pass overwrite: true or remove them first",
            many.join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#;

    fn font_bytes() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
        std::fs::read(path).expect("read bundled font")
    }

    fn stored<'a>(table: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Option<String> + 'a {
        move |category| {
            let names = table
                .iter()
                .filter(|(c, _)| *c == category)
                .map(|(_, n)| *n);
            find_colliding_name(names, "fleuron").map(String::from)
        }
    }

    #[test]
    fn proposed_ornament_names_follow_craft_admission_and_stored_spelling() {
        let taken = ["Ornament", "ornament-2", "Écume", "ΟΣ1"].map(String::from);
        for (file, typed, expected) in [
            ("Étoile.png", "", "Etoile"),
            ("E\u{301}toile de nuit.webp", "", "Etoile-de-nuit"),
            ("---fleuron_01---.png", "", "fleuron_01"),
            ("花.png", "", "ornament-3"),
            ("CON.png", "", "ornament-3"),
            ("_.svg", "e\u{301}cume", "Écume"),
            ("_.svg", "Ος1", "Ος1"),
            ("_.svg", "Οσ1", "ΟΣ1"),
        ] {
            let id = ornament_upload_id(file, typed, &taken).unwrap();
            assert_eq!(id, expected);
            validate_craft_upload("ornaments", &id, "image/svg+xml", SVG).unwrap();
        }
        for invalid in [
            "a.png",
            "-edge",
            "a/b",
            "COM¹",
            "a\u{85}b",
            &"名".repeat(27),
        ] {
            assert!(ornament_upload_id("x.svg", invalid, &taken).is_err());
            assert!(validate_craft_upload("ornaments", invalid, "image/svg+xml", SVG).is_err());
        }
        let long = "á".repeat(MAX_ASSET_ID_BYTES + 4);
        assert_eq!(
            ornament_upload_id(&long, "", &[]).unwrap(),
            "a".repeat(MAX_ASSET_ID_BYTES)
        );
    }

    #[test]
    fn zip_selection_uses_the_installers_filename_or_signature_rule() {
        for name in ["faces.ttf", "faces.zip", "FACES.ZIP", "book"] {
            assert!(is_font_zip_upload(name, b"PK\x03\x04"));
        }
        for bytes in [b"OTTO".as_slice(), b"ttcf", b"\0\x01\0\0", b""] {
            assert!(is_font_zip_upload("bundle.ZIP", bytes));
            assert!(!is_font_zip_upload("broken.otf", bytes));
        }
    }

    #[test]
    fn ambiguous_replacements_never_depend_on_library_enumeration_order() {
        for [a, b] in [
            ["Name.ttf", "NAME.ttf"],
            ["Résumé.ttf", "Re\u{301}sume\u{301}.ttf"],
            ["ΟΣ2.ttf", "Οσ2.ttf"],
        ] {
            for order in [[a, b], [b, a]] {
                let stored = order.map(String::from);
                let actual = font_upload_targets(&stored, &[]);
                assert_eq!(actual[&normalized_asset_key(a)], None);
                for name in &stored {
                    assert_eq!(
                        find_colliding_name(stored.iter().map(String::as_str), name),
                        Some(name.as_str())
                    );
                }
            }
        }
        let names = ["Palm Leaf.ttf", "Palm_Leaf.ttf", "Stem Cap.ttf"].map(String::from);
        let aliases = ["Palm_Leaf.ttf", "Palm_Leaf.ttf", "Stem_Cap.ttf"].map(String::from);
        let map = font_upload_targets(&names, &aliases);
        assert_eq!(map["palm_leaf.ttf"], None);
        assert_eq!(map["palm leaf.ttf"], Some("Palm Leaf.ttf"));
        assert_eq!(map["stem_cap.ttf"], Some("Stem Cap.ttf"));
    }

    #[test]
    fn normalized_asset_key_matches_shared_cross_runtime_fixture() {
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            key: String,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/asset_keys.json")).unwrap();
        assert!(cases.len() >= 10);
        for case in cases {
            assert_eq!(
                normalized_asset_key(&case.name),
                case.key,
                "{:?}",
                case.name
            );
        }
    }

    #[derive(serde::Deserialize)]
    struct FontNameCase {
        name: String,
        magic: String,
        stored: Option<String>,
        code: Option<String>,
    }

    /// The first four bytes of each font container, or of a PNG for "none".
    fn signature(magic: &str) -> &'static [u8] {
        match magic {
            "ttf" => b"\x00\x01\x00\x00",
            "otf" => b"OTTO",
            "ttc" => b"ttcf",
            _ => b"\x89PNG",
        }
    }

    #[test]
    fn font_upload_name_gives_one_cross_os_safe_name_or_invalid_input_for_every_upload() {
        let cases: Vec<FontNameCase> =
            serde_json::from_str(include_str!("../tests/fixtures/font_upload_names.json")).unwrap();
        assert!(cases.len() >= 20);
        for case in cases {
            let bytes = signature(&case.magic);
            let got = font_upload_name(&case.name, bytes).map_err(|e| {
                let expected = if case.magic == "none" {
                    FontAdmissionErrorCode::InvalidContainer
                } else {
                    FontAdmissionErrorCode::InvalidFilename
                };
                assert_eq!(e.font_admission_code, Some(expected), "{:?}", case.name);
                e.code.as_str()
            });
            match (&case.stored, &case.code) {
                (Some(stored), None) => {
                    assert_eq!(got.as_deref(), Ok(stored.as_str()), "{:?}", case.name);
                    assert!(is_safe_path_segment(stored, MAX_ASSET_ID_BYTES, false));
                }
                (None, Some(code)) => assert_eq!(got, Err(code.as_str()), "{:?}", case.name),
                _ => panic!("case {:?} needs exactly one of stored or code", case.name),
            }
            // Local Native receives an HTTP upload under its `sanitize_download_filename` name.
            let over_http = font_upload_name(&sanitize_download_filename(&case.name), bytes);
            assert_eq!(
                over_http.map_err(|e| e.code.as_str()),
                got,
                "{:?}",
                case.name
            );
        }
    }

    #[test]
    fn font_upload_names_suffix_each_name_whose_key_repeats_an_earlier_one() {
        let ttf = signature("ttf");
        assert_eq!(
            font_upload_names([("A.ttf", ttf), ("a.ttf", ttf), ("A-2.ttf", ttf)]).unwrap(),
            ["A.ttf", "a-2.ttf", "A-2-2.ttf"]
        );
        assert_eq!(
            font_upload_names([("CON.ttf", ttf), ("file_CON.ttf", ttf)]).unwrap(),
            ["file_CON.ttf", "file_CON-2.ttf"]
        );
        let long = format!("{}.ttf", "L".repeat(100));
        let names = font_upload_names([(long.as_str(), ttf), (long.as_str(), ttf)]).unwrap();
        assert_eq!(names[1], format!("{}-2.ttf", "L".repeat(74)));
        let long_cjk = format!("{}.otf", "源".repeat(40));
        let cjk_names = font_upload_names([
            (long_cjk.as_str(), signature("otf")),
            (long_cjk.as_str(), signature("otf")),
        ])
        .unwrap();
        assert!(
            cjk_names
                .iter()
                .all(|n| is_safe_path_segment(n, MAX_ASSET_ID_BYTES, false))
        );
        assert_eq!(cjk_names[0], format!("{}.otf", "源".repeat(25)));
        assert_eq!(cjk_names[1], format!("{}-2.otf", "源".repeat(24)));
        let distinct = font_upload_names([
            ("源ノ明朝.otf", signature("otf")),
            ("思源宋体.otf", signature("otf")),
        ])
        .unwrap();
        assert_eq!(distinct, ["源ノ明朝.otf", "思源宋体.otf"]);
        let err = font_upload_names([("ok.ttf", ttf), ("x.ttf", signature("none"))]).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(
            err.font_admission_code,
            Some(FontAdmissionErrorCode::InvalidContainer)
        );
        assert_eq!(err.message, "no valid TTF/OTF/TTC font faces found in file");
    }

    #[test]
    fn a_font_an_archive_holds_under_a_raw_upload_name_loads_under_that_name() {
        use crate::archive::{export_project_archive, import_project_archive};
        use crate::model::{AssetId, LiteraryNode, NodeId, NodeKind, Project, Work};

        let raw = "My:Font v1.ttf";
        let mut project = Project::from_work(Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            ..Default::default()
        });
        project.custom_fonts.insert(raw, "font/ttf", font_bytes());
        let restored = import_project_archive(&export_project_archive(&project).unwrap()).unwrap();
        assert!(
            restored
                .custom_fonts
                .items
                .contains_key(&AssetId(raw.into()))
        );
        // The upload rule names only new uploads; a stored font keeps the name it has.
        assert_eq!(
            font_upload_name(raw, &font_bytes()).unwrap(),
            "MyFont_v1.ttf"
        );
    }

    #[test]
    fn find_colliding_name_prefers_exact_then_first_folded_match() {
        let names = ["FLEURON", "Fleuron", "fleuron"];
        assert_eq!(find_colliding_name(names, "fleuron"), Some("fleuron"));
        assert_eq!(find_colliding_name(names, "fleurON"), Some("FLEURON"));
        assert_eq!(
            find_colliding_name(["Cafe\u{301}"], "café"),
            Some("Cafe\u{301}")
        );
        assert_eq!(find_colliding_name(names, "vine"), None);
    }

    #[test]
    fn asset_ids_reject_every_unsafe_segment_and_accept_unicode_stems() {
        let too_long = "a".repeat(81);
        let too_long_utf8 = "é".repeat(41);
        for bad in [
            "",
            " lead",
            "trail ",
            "-dash",
            ".dot",
            "trailing.",
            "a..b",
            "a/b",
            "a\\b",
            "C:notes",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "bad\u{0}id",
            "bad\u{85}id",
            "CON",
            "con.png",
            "nul",
            "AUX .svg",
            "conout$",
            "COM1",
            "lpt9.ttf",
            "COM\u{B9}",
            "lpt\u{B3}.svg",
            too_long.as_str(),
            too_long_utf8.as_str(),
        ] {
            let err = validate_asset_id(bad).expect_err(bad);
            assert_eq!(err.code, ErrorCode::InvalidInput, "{bad:?}");
        }
        for good in [
            "Noé",
            "éé",
            "a中",
            "🎉",
            "COM10",
            "console",
            "con-1",
            &"a".repeat(80),
        ] {
            assert!(validate_asset_id(good).is_ok(), "{good:?}");
        }
        assert!(is_safe_path_segment("-owner", 64, true));
        assert!(!is_safe_path_segment("-owner", 64, false));
    }

    #[test]
    fn craft_upload_validation_errors_come_before_any_conflict() {
        let everywhere = [("initials", "fleuron"), ("ornaments", "fleuron")];
        let cases: [(&str, &str, &[u8], &str); 4] = [
            ("covers", "fleuron", SVG, "category must be"),
            ("ornaments", "CON", SVG, "asset_id must be"),
            ("ornaments", "fleuron.png", SVG, "without a file extension"),
            (
                "ornaments",
                "fleuron",
                b"not an image",
                "invalid image asset 'fleuron'",
            ),
        ];
        for (category, id, bytes, expected) in cases {
            let err = validate_craft_upload(category, id, "image/svg+xml", bytes)
                .map(|_| ())
                .expect_err(expected);
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert!(err.message.contains(expected), "{}", err.message);
        }
        // A valid upload that collides everywhere reports the namespace rule first.
        let upload = validate_craft_upload("ornaments", "fleuron", "image/png", SVG).unwrap();
        assert_eq!(upload.mime, "image/svg+xml");
        let err = upload
            .check_conflicts(true, true, stored(&everywhere))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(
            err.message
                .contains("already exists in initials; craft asset IDs share one namespace")
        );
    }

    #[test]
    fn craft_conflicts_follow_category_then_open_book_and_report_superseded_spelling() {
        let upload = validate_craft_upload("ornaments", "fleuron", "image/svg+xml", SVG).unwrap();
        let same_cat = [("ornaments", "Fleuron")];

        let err = upload
            .check_conflicts(false, true, stored(&same_cat))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::AssetExists);
        assert_eq!(
            err.message,
            "asset 'fleuron' already exists in ornaments; pass overwrite: true or remove it first"
        );

        let err = upload
            .check_conflicts(false, true, stored(&[]))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::AssetExists);
        assert!(err.message.contains("already exists in the open book"));

        assert_eq!(
            upload.check_conflicts(true, true, stored(&same_cat)),
            Ok(Some("Fleuron".to_string()))
        );
        assert_eq!(
            upload.check_conflicts(true, false, stored(&[("ornaments", "fleuron")])),
            Ok(None)
        );
        assert_eq!(upload.check_conflicts(false, false, stored(&[])), Ok(None));
    }

    #[test]
    fn craft_uploads_and_book_edits_report_the_same_image_rejections() {
        for bytes in [b"".as_slice(), b"broken", b"<svg"] {
            let direct = validate_and_decode_image_asset("image/svg+xml", bytes).unwrap_err();
            let expected = SessionError::from(direct).to_structured();
            for category in CRAFT_CATEGORIES {
                let err =
                    validate_craft_upload(category, "rose", "image/svg+xml", bytes).unwrap_err();
                let detail = err.rejection().unwrap().to_structured();
                assert_eq!(detail.reason, expected.reason);
                assert_eq!(detail.limit, expected.limit);
                assert!(detail.message.contains("rose"));
            }
        }
    }

    #[test]
    fn rejected_font_uploads_carry_a_wire_reason_for_the_failed_operation() {
        // A complete table directory with no usable OpenType face.
        let sparse = b"\x00\x01\x00\x00\x00\x01\0\0\0\0\0\0ZZZZ\0\0\0\0\0\0\0\0\0\0\0\0";
        let empty = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()))
            .finish()
            .unwrap();
        for (err, code) in [
            (
                validate_font_upload(sparse).unwrap_err(),
                "open_type_parse_failed",
            ),
            (
                extract_font_upload_zip(empty.get_ref()).unwrap_err(),
                "zip_rejected",
            ),
            (
                extract_font_upload_zip(b"broken").unwrap_err(),
                "zip_rejected",
            ),
        ] {
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert_eq!(serde_json::to_value(err.font_admission_code).unwrap(), code);
        }
    }

    #[test]
    fn font_upload_validates_bytes_and_names_every_conflict() {
        let record = validate_font_upload(&font_bytes()).unwrap();
        assert!(record.face_count >= 1);
        assert_eq!(
            record.outline_kind,
            crate::typeset::FontOutlineKind::TrueType
        );
        let err = validate_font_upload(b"not a font").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(
            err.font_admission_code,
            Some(FontAdmissionErrorCode::InvalidContainer)
        );

        assert_eq!(check_font_conflicts(&[], false), Ok(()));
        assert_eq!(check_font_conflicts(&["A.ttf".into()], true), Ok(()));
        let one = check_font_conflicts(&["A.ttf".into()], false).unwrap_err();
        assert_eq!(one.code, ErrorCode::AssetExists);
        assert_eq!(
            one.message,
            "font 'A.ttf' already exists in local library; pass overwrite: true or remove it first"
        );
        let many = check_font_conflicts(&["A.ttf".into(), "B.otf".into()], false).unwrap_err();
        assert_eq!(many.code, ErrorCode::AssetExists);
        assert_eq!(
            many.message,
            "fonts (A.ttf, B.otf) already exist in local library; pass overwrite: true or remove them first"
        );
    }
}
