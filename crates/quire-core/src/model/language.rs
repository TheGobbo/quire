//! Book language tags: one normalization for imported metadata and the binder's override, and the
//! hyphenation each language gets from Typst.

/// Languages Quire offers for a book, each with the ISO 639-2 and retired codes older books use
/// for it. Every language Typst can hyphenate is here: Typst reads its patterns by two-letter code
/// alone, so a longer code left as it is would turn hyphenation off without a word.
const LANGUAGES: &[(&str, &[&str])] = &[
    ("af", &["afr"]),
    ("ar", &["ara"]),
    ("as", &["asm"]),
    ("be", &["bel"]),
    ("bg", &["bul"]),
    ("bn", &["ben"]),
    ("ca", &["cat"]),
    ("cs", &["ces", "cze"]),
    ("da", &["dan"]),
    ("de", &["deu", "ger"]),
    ("el", &["ell", "gre"]),
    ("en", &["eng"]),
    ("es", &["spa"]),
    ("et", &["est"]),
    ("fa", &["fas", "per"]),
    ("fi", &["fin"]),
    ("fr", &["fra", "fre"]),
    ("gl", &["glg"]),
    ("gu", &["guj"]),
    ("he", &["heb", "iw"]),
    ("hi", &["hin"]),
    ("hr", &["hrv", "scr"]),
    ("hu", &["hun"]),
    ("id", &["ind", "in"]),
    ("is", &["isl", "ice"]),
    ("it", &["ita"]),
    ("ja", &["jpn"]),
    ("ka", &["kat", "geo"]),
    ("kn", &["kan"]),
    ("ko", &["kor"]),
    ("ku", &["kur", "kmr"]),
    ("la", &["lat"]),
    ("lt", &["lit"]),
    ("ml", &["mal"]),
    ("mn", &["mon"]),
    ("mr", &["mar"]),
    ("nb", &["nob"]),
    ("nl", &["nld", "dut"]),
    ("nn", &["nno"]),
    ("no", &["nor"]),
    ("or", &["ori"]),
    ("pa", &["pan"]),
    ("pl", &["pol"]),
    ("pt", &["por"]),
    ("ro", &["ron", "rum", "mo"]),
    ("ru", &["rus"]),
    ("sa", &["san"]),
    ("sk", &["slk", "slo"]),
    ("sl", &["slv"]),
    ("sq", &["sqi", "alb"]),
    ("sr", &["srp", "scc"]),
    ("sv", &["swe"]),
    ("ta", &["tam"]),
    ("te", &["tel"]),
    ("th", &["tha"]),
    ("tk", &["tuk"]),
    ("tr", &["tur"]),
    ("uk", &["ukr"]),
    ("ur", &["urd"]),
    ("vi", &["vie"]),
    ("yi", &["yid", "ji"]),
    ("zh", &["zho", "chi"]),
];

/// Codes outside [`LANGUAGES`] whose script Quire still sets right to left.
const OTHER_RTL_ALIASES: &[(&str, &[&str])] = &[
    ("dv", &["div"]),
    ("ps", &["pus"]),
    ("sd", &["snd"]),
    ("ug", &["uig"]),
];

/// Traditional Chinese, the one script choice that picks a different font.
const TRADITIONAL_CHINESE: &str = "zh-Hant";

/// ISO 639-2 codes for text in no single known language. EPUB requires a language, so a file without
/// one says `und`.
const NO_LANGUAGE: &[&str] = &["und", "mul", "mis", "zxx"];

/// Longest tag kept, the minimum buffer RFC 5646 section 4.4.1 asks parsers to support.
const MAX_LANGUAGE_TAG_BYTES: usize = 35;

/// The language Typst sets a book in when nothing names one.
const UNNAMED_LANGUAGE: &str = "en";

/// The primary subtag of a BCP-47 tag, lowercased and reduced to its two-letter code when it has
/// one (`zh-TW` and `chi` are both `zh`), so a table needs one entry per language.
pub fn primary_lang_subtag(lang: &str) -> String {
    let primary = lang
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    LANGUAGES
        .iter()
        .chain(OTHER_RTL_ALIASES)
        .find(|(_, aliases)| aliases.contains(&primary.as_str()))
        .map_or(primary, |&(code, _)| code.to_string())
}

/// Returns `true` when a BCP-47 language tag's primary subtag is a right-to-left script language.
pub fn is_rtl_language(lang: &str) -> bool {
    matches!(
        primary_lang_subtag(lang).as_str(),
        "ar" | "he" | "fa" | "ur" | "yi" | "ps" | "sd" | "ug" | "ckb" | "dv" | "syr"
    )
}

/// Returns `true` for Japanese and Chinese, where books are traditionally vertical/right-bound
/// or horizontal/left-bound depending on edition.
pub fn is_cjk_traditionally_vertical_language(lang: &str) -> bool {
    matches!(primary_lang_subtag(lang).as_str(), "ja" | "zh")
}

/// Whether a tag says its text is in no single known language (`und`, `mul`, `mis`, `zxx`), as an
/// EPUB without a language does. Such a tag counts as no language at all.
pub fn names_no_language(lang: &str) -> bool {
    NO_LANGUAGE.contains(&primary_lang_subtag(lang).as_str())
}

/// Whether a primary subtag names a language Typst can set.
fn names_language(primary: &str) -> bool {
    !NO_LANGUAGE.contains(&primary) && primary.parse::<typst::text::Lang>().is_ok()
}

/// A binder's language tag in canonical form (`pt_br` and `por-BR` are `pt-BR`), or `None` when it
/// names no language Typst accepts, such as a spelled-out name or `und`.
pub fn normalize_language_tag(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() > MAX_LANGUAGE_TAG_BYTES {
        return None;
    }
    let mut tag = primary_lang_subtag(raw);
    if !names_language(&tag) {
        return None;
    }
    for subtag in raw.split(['-', '_']).skip(1) {
        if !(1..=8).contains(&subtag.len()) || !subtag.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        tag.push('-');
        match subtag.len() {
            2 => tag.push_str(&subtag.to_ascii_uppercase()),
            4 if subtag.bytes().all(|b| b.is_ascii_alphabetic()) => {
                tag.push_str(&subtag[..1].to_ascii_uppercase());
                tag.push_str(&subtag[1..].to_ascii_lowercase());
            }
            _ => tag.push_str(&subtag.to_ascii_lowercase()),
        }
    }
    Some(tag)
}

/// The language code Typst sets text in. Typst hyphenates by this code and ignores the region, so
/// `pt-BR` uses the Portuguese patterns.
pub(crate) fn typst_lang(lang: Option<&str>) -> String {
    let code = lang.map(primary_lang_subtag).unwrap_or_default();
    if names_language(&code) {
        code
    } else {
        UNNAMED_LANGUAGE.to_string()
    }
}

/// Whether Typst has hyphenation patterns for text set in `lang`.
pub(crate) fn hyphenates(lang: Option<&str>) -> bool {
    typst_lang(lang)
        .as_bytes()
        .try_into()
        .ok()
        .and_then(hypher::Lang::from_iso)
        .is_some()
}

/// What sets a volume's language, and the languages a binder can pick instead.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BookLanguage {
    /// Tag used when `LayoutSpec.language` is not set.
    pub automatic: String,
    /// Whether `automatic` comes from the manuscript. `false` when the manuscript names no
    /// language Quire can use, so the volume is set as English until one is chosen.
    pub detected: bool,
    /// Language code the volume is typeset in.
    pub typeset: String,
    /// Whether hyphenation patterns exist for `typeset`.
    pub hyphenates: bool,
    /// Tags offered for `LayoutSpec.language`. Any other valid BCP-47 tag is accepted too.
    pub choices: Vec<String>,
}

impl BookLanguage {
    pub(crate) fn new(source: Option<&str>, effective: Option<&str>) -> Self {
        let source = source.and_then(normalize_language_tag);
        Self {
            detected: source.is_some(),
            automatic: source.unwrap_or_else(|| UNNAMED_LANGUAGE.to_string()),
            typeset: typst_lang(effective),
            hyphenates: hyphenates(effective),
            choices: LANGUAGES
                .iter()
                .map(|&(code, _)| code)
                .chain([TRADITIONAL_CHINESE])
                .map(String::from)
                .collect(),
        }
    }
}

/// Ideographs, kana and associated punctuation. Korean words use spaces, including
/// when written with compatibility or halfwidth Hangul jamo.
pub(crate) fn is_unspaced_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x2E80..=0x312F | 0x3190..=0x9FFF
        | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF9F | 0xFFE0..=0xFFEF | 0x1AFF0..=0x1B16F
        | 0x20000..=0x2FA1F | 0x30000..=0x3347F)
}

pub(crate) fn is_unspaced_char(ch: char) -> bool {
    is_unspaced_cjk(ch)
        || matches!(ch as u32,
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0xA9E0..=0xA9FF
        | 0xAA60..=0xAA7F | 0x116D0..=0x116FF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_letter_codes() -> impl Iterator<Item = String> {
        (b'a'..=b'z')
            .flat_map(|a| (b'a'..=b'z').map(move |b| format!("{}{}", a as char, b as char)))
    }

    #[test]
    fn every_spelling_of_a_hyphenated_language_keeps_its_patterns() {
        for code in two_letter_codes() {
            let own: [u8; 2] = code.as_bytes().try_into().unwrap();
            if hypher::Lang::from_iso(own).is_none() {
                continue;
            }
            let (_, aliases) = LANGUAGES
                .iter()
                .find(|(c, _)| *c == code)
                .unwrap_or_else(|| panic!("Typst hyphenates {code} but Quire does not offer it"));
            assert!(!aliases.is_empty(), "{code} has no three-letter code");
            for spelling in aliases.iter().copied().chain([code.as_str()]) {
                for tag in [
                    spelling.to_string(),
                    spelling.to_uppercase(),
                    format!(" {spelling}-BR "),
                    format!("{spelling}_Latn_419"),
                ] {
                    assert_eq!(typst_lang(Some(&tag)), code, "{tag}");
                    assert!(hyphenates(Some(&tag)), "{tag} lost its patterns");
                }
            }
        }
    }

    #[test]
    fn language_aliases_never_shadow_a_code_or_each_other() {
        let mut seen = std::collections::HashSet::new();
        for (code, aliases) in LANGUAGES.iter().chain(OTHER_RTL_ALIASES) {
            assert!(seen.insert(*code), "{code} is listed twice");
            assert!(code.parse::<typst::text::Lang>().is_ok(), "{code}");
            for alias in *aliases {
                assert!(seen.insert(*alias), "{alias} is listed twice");
            }
        }
    }

    #[test]
    fn normalized_tags_are_stable_and_refuse_what_typst_cannot_set() {
        for (raw, tag) in [
            ("pt_br", "pt-BR"),
            ("por-BR", "pt-BR"),
            (" PT ", "pt"),
            ("zh-hant-tw", "zh-Hant-TW"),
            ("es-419", "es-419"),
            ("de-ch-1996", "de-CH-1996"),
            ("grc", "grc"),
        ] {
            assert_eq!(normalize_language_tag(raw).as_deref(), Some(tag), "{raw}");
        }
        for offered in BookLanguage::new(None, None).choices {
            assert_eq!(
                normalize_language_tag(&offered).as_deref(),
                Some(&*offered),
                "an offered tag is already canonical"
            );
        }
        for bad in [
            "",
            "-",
            "Portuguese",
            "p",
            "pt-",
            "pt--BR",
            "pt-\"x",
            "pt-BR\0",
            "und",
            "mul-Latn",
            "中文",
            "pt-aaaaaaaaa",
            "en-aaaaaaaa-aaaaaaaa-aaaaaaaa-aaaaaaaa",
        ] {
            assert_eq!(normalize_language_tag(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn book_language_tells_an_unnamed_language_from_one_without_patterns() {
        for (source, chosen, automatic, detected, typeset, hyphenates) in [
            (None, None, "en", false, "en", true),
            (Some("Portuguese"), None, "en", false, "en", true),
            (Some("und"), None, "en", false, "en", true),
            (Some("zxx"), Some("pt"), "en", false, "pt", true),
            (Some("por_br"), None, "pt-BR", true, "pt", true),
            (Some("vi"), None, "vi", true, "vi", false),
            (Some("vi"), Some("pt-BR"), "vi", true, "pt", true),
        ] {
            let status = BookLanguage::new(source, chosen.or(source));
            assert_eq!(
                (
                    status.automatic.as_str(),
                    status.detected,
                    status.typeset.as_str(),
                    status.hyphenates
                ),
                (automatic, detected, typeset, hyphenates),
                "{source:?} {chosen:?}"
            );
        }
    }
}
