//! Asset-library naming and conflict policy shared by Local Native and Browser WASM.
//!
//! Adapters own the lookups (directory scans and OS stat on native, in-memory maps in the
//! browser) and pass in what they found. Every upload runs validation first and the conflict
//! checks second: craft uploads get a [`CraftUpload`] only after validation passes, and fonts are
//! checked with [`validate_font_upload`] before [`check_font_conflicts`].

use unicode_normalization::UnicodeNormalization;

use crate::error::ErrorCode;
use crate::images::validate_and_decode_image_asset;
use crate::typeset::validate_font_for_typst;

/// Craft-image categories. One asset-ID namespace spans all three.
pub const CRAFT_CATEGORIES: [&str; 3] = ["initials", "ornaments", "pages"];

/// Asset IDs and stored font filenames, in UTF-8 bytes.
const MAX_ASSET_ID_BYTES: usize = 80;

/// A broken library rule, with the stable wire code (`invalid_input` or `asset_exists`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRuleError {
    pub code: ErrorCode,
    pub message: String,
}

impl LibraryRuleError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::InvalidInput,
            message: message.into(),
        }
    }

    fn exists(message: String) -> Self {
        Self {
            code: ErrorCode::AssetExists,
            message,
        }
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

/// Validates an asset ID or stored font filename as one safe path segment.
pub fn validate_asset_id(asset_id: &str) -> Result<(), LibraryRuleError> {
    if is_safe_path_segment(asset_id, MAX_ASSET_ID_BYTES, false) {
        return Ok(());
    }
    Err(LibraryRuleError::invalid(
        "asset_id must be 1..=80 characters without leading '-' or '.', trailing '.', spaces at ends, Windows-illegal or reserved filename characters, path separators, '..', or control characters",
    ))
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
    validate_asset_id(asset_id)?;
    if asset_id.contains('.') {
        return Err(LibraryRuleError::invalid(
            "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')",
        ));
    }
    let (mime, _) = validate_and_decode_image_asset(mime_hint, bytes).map_err(|reason| {
        LibraryRuleError::invalid(format!("invalid image asset '{asset_id}': {reason}"))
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

/// Validates one uploaded font before any lookup of stored fonts. Returns its face count.
pub fn validate_font_upload(bytes: &[u8]) -> Result<usize, LibraryRuleError> {
    validate_font_for_typst(bytes).map_err(|e| LibraryRuleError::invalid(e.to_string()))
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
    fn font_upload_validates_bytes_and_names_every_conflict() {
        assert!(validate_font_upload(&font_bytes()).unwrap() >= 1);
        let err = validate_font_upload(b"not a font").unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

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
