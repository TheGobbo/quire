use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use super::binding::PageDirection;
use super::bounds::{
    BOUNDS, CHAPTER_AFTER_SPACE_DEFAULT_MM, CHAPTER_BREAK_SPACE_DEFAULT_MM,
    CHAPTER_HEADING_ORNAMENT_HEIGHT_DEFAULT_MM, CHAPTER_ORNAMENT_GAP_DEFAULT_MM,
    CHAPTER_TITLE_SIZE_DEFAULT_PT, CHAPTER_TITLE_TRACKING_DEFAULT_EM, CHAPTER_TOP_SPACE_DEFAULT_MM,
    DROP_CAP_GAP_DEFAULT_MM, DROP_CAP_LINES_DEFAULT, END_PAGE_ORNAMENT_GAP_DEFAULT_MM,
    FONT_SIZE_DEFAULT_PT, IMAGE_WIDTH_DEFAULT_PCT, INDENT_DEFAULT_EM, IntBound, LEADING_DEFAULT_PT,
    MARGIN_BOTTOM_DEFAULT_MM, MARGIN_INNER_DEFAULT_MM, MARGIN_OUTER_DEFAULT_MM,
    MARGIN_TOP_DEFAULT_MM, MAX_ADDED_PAGE_NAME_CHARS, MAX_ADDED_PAGE_SOURCE_CHARS,
    MAX_ADDED_PAGE_TEXT_CHARS, MAX_ADDED_PAGES, MAX_PAGE_SUBTITLE_CHARS, MAX_PAGE_TITLE_CHARS,
    NumericBound, OPENING_LEAD_IN_WORDS_DEFAULT, PAGE_NUMBER_FIRST_DEFAULT,
    PAGE_NUMBER_SIZE_DEFAULT_PT, PAGE_ORNAMENT_GAP_DEFAULT_MM, PAGE_ORNAMENT_HEIGHT_DEFAULT_MM,
    PAGE_ORNAMENT_OPACITY_DEFAULT, RUNNING_HEAD_SIZE_DEFAULT_PT, SCENE_BREAK_HEIGHT_DEFAULT_MM,
    TEXT_BLOCK_MIN_MM, TOC_DEPTH_DEFAULT, TRIM_HEIGHT_DEFAULT_MM, TRIM_WIDTH_DEFAULT_MM,
};
use super::imposition::ImpositionSpec;
use super::language::{normalize_language_tag, primary_lang_subtag};
use super::work::{AssetId, AssetStore, Block, Caption, NodeId, image_source_caption};
use crate::error::{MarginAxis, RangeUnit, RoomShortfall, SpecError};
use crate::images::ImageRole;

/// Default bundled serif family name shipped with Quire.
pub const BUNDLED_DEFAULT_FONT: &str = "Liberation Serif";

/// Default English table-of-contents title stored when no custom heading has been set.
pub const DEFAULT_TOC_TITLE: &str = "Contents";

/// Returns the default localized table-of-contents heading for a BCP-47 language tag.
pub fn default_toc_title_for_language(lang: Option<&str>) -> &'static str {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match primary.as_str() {
        "pt" => "Sumário",
        "es" => "Índice",
        "fr" => "Table des matières",
        "de" => "Inhalt",
        "it" => "Indice",
        "nl" => "Inhoud",
        "ru" => "Содержание",
        "pl" => "Spis treści",
        "ar" => "المحتويات",
        "he" => "תוכן העניינים",
        "ja" => "目次",
        "zh" => "目录",
        "ko" => "목차",
        _ => DEFAULT_TOC_TITLE,
    }
}

/// Base horizontal writing direction for inline text shaping and paragraph layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    #[default]
    Ltr,
    Rtl,
}

/// Writing mode declared or detected in the source document (OPF/XHTML/CSS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SourceWritingMode {
    #[default]
    HorizontalLtr,
    HorizontalRtl,
    /// Vertical right-to-left (`tategaki`, CSS `writing-mode: vertical-rl` / `tb-rl`).
    /// Detected and surfaced with an explicit warning until upstream Typst supports vertical layout.
    VerticalRl,
}

/// How each chapter begins relative to the preceding page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChapterStart {
    /// Classic craft hardcover: always open on an odd (right-hand / recto) page,
    /// inserting a completely blank verso page whenever needed.
    #[default]
    Recto,
    /// Open on the next available page (recto or verso); saves sheets on chapter-heavy books.
    NextPage,
    /// Flow continuously on the same page after `chapter_break_space_mm` vertical padding.
    SamePage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChapterHeadingStyle {
    #[default]
    Centered,
    Left,
    /// Centered chapter title accented with a crisp horizontal rule underneath.
    Ornamental,
}

/// Placement of a custom ornament relative to the chapter heading, or the words of a title, divider
/// or end page, that it prints with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChapterHeadingOrnamentPosition {
    Above,
    #[default]
    Below,
    /// Centered behind the heading stack, faded by the ornament's opacity.
    Behind,
}

/// Letter case applied to a printed heading or running head. The source text never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TextCase {
    #[default]
    AsWritten,
    Uppercase,
    SmallCaps,
}

/// Printed elements that take `accent_color` when one is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct AccentTargets {
    /// Chapter titles and label lines, divider titles, and the Contents title.
    #[serde(default = "default_true")]
    pub headings: bool,
    /// Typographic drop caps. Woodcut images keep their own ink.
    #[serde(default = "default_true")]
    pub drop_cap: bool,
    /// Hairlines under chapter headings and the words of title, divider and end pages, and the text
    /// scene-break glyph. Image ornaments keep their own ink.
    #[serde(default = "default_true")]
    pub rules: bool,
    /// Running-head text (page numbers stay black).
    #[serde(default)]
    pub running_head: bool,
}

impl Default for AccentTargets {
    fn default() -> Self {
        Self {
            headings: true,
            drop_cap: true,
            rules: true,
            running_head: false,
        }
    }
}

/// Partial patch for `AccentTargets`; omitted fields keep their value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct AccentTargetsPatch {
    pub headings: Option<bool>,
    pub drop_cap: Option<bool>,
    pub rules: Option<bool>,
    pub running_head: Option<bool>,
}

impl AccentTargets {
    pub fn apply_patch(&mut self, patch: AccentTargetsPatch) {
        if let Some(v) = patch.headings {
            self.headings = v;
        }
        if let Some(v) = patch.drop_cap {
            self.drop_cap = v;
        }
        if let Some(v) = patch.rules {
            self.rules = v;
        }
        if let Some(v) = patch.running_head {
            self.running_head = v;
        }
    }
}

/// Label line printed above each chapter title, derived at typeset time from the chapter's
/// position among the book's chapters. The source titles never change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChapterLabelMode {
    #[default]
    None,
    /// `1`
    Number,
    /// `I`
    Roman,
    /// `Chapter 1`
    LabeledNumber,
    /// `Chapter I`
    LabeledRoman,
}

/// Opening words of each chapter set in capitals after the drop cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OpeningLeadIn {
    #[default]
    None,
    /// Every word on the first printed line.
    FirstLine,
    /// The first `opening_lead_in_words` words.
    Words,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OpeningLeadInStyle {
    #[default]
    SmallCaps,
    Uppercase,
    BoldUppercase,
}

/// What the recto (odd-page) running head prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RunningHeadRecto {
    #[default]
    Chapter,
    /// `Part · Chapter` once a part or book divider has opened; the chapter title before that.
    PartAndChapter,
    /// The book title.
    Book,
}

/// Parses `#RRGGBB` (any case, surrounding whitespace ignored) into canonical uppercase
/// `#RRGGBB`. Every other form, including CSS names, short hex, and alpha, is rejected so a
/// stored color always prints as one exact Typst `rgb()` literal.
pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_uppercase()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PageNumberPosition {
    None,
    #[default]
    BottomCenter,
    BottomOuter,
    // Classic trade-book page number on the outer edge of the running header.
    TopOuter,
}

/// Where printed page numbering begins. Physical page indices used for imposition and spreads
/// never shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PageNumberStart {
    // Blind-folio counting from physical leaf 1 (front-matter pages stay unnumbered).
    #[default]
    FirstPage,
    // Start printed numbering at the first body `NodeKind::Chapter`; earlier pages stay unnumbered.
    FirstChapter,
    // Start printed numbering at one specific chapter in the book.
    Chapter {
        node_id: NodeId,
    },
}

// Custom strict `Deserialize` so unit variants (`first_page`, `first_chapter`) reject unknown
// keys such as `node_id` (including `node_id: null`) identically across WASM and Native.
// Serde's derived internally-tagged unit deserializer silently ignores extra map entries.
impl<'de> Deserialize<'de> for PageNumberStart {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = PageNumberStart;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a page_number_start object with `mode`")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut mode: Option<String> = None;
                let mut has_node_id = false;
                let mut node_id: Option<NodeId> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "mode" => {
                            if mode.is_some() {
                                return Err(serde::de::Error::duplicate_field("mode"));
                            }
                            mode = Some(map.next_value()?);
                        }
                        "node_id" => {
                            if has_node_id {
                                return Err(serde::de::Error::duplicate_field("node_id"));
                            }
                            has_node_id = true;
                            node_id = Some(map.next_value()?);
                        }
                        other => {
                            return Err(serde::de::Error::unknown_field(
                                other,
                                &["mode", "node_id"],
                            ));
                        }
                    }
                }
                let mode = mode.ok_or_else(|| serde::de::Error::missing_field("mode"))?;
                match mode.as_str() {
                    "first_page" => {
                        if has_node_id {
                            return Err(serde::de::Error::unknown_field("node_id", &["mode"]));
                        }
                        Ok(PageNumberStart::FirstPage)
                    }
                    "first_chapter" => {
                        if has_node_id {
                            return Err(serde::de::Error::unknown_field("node_id", &["mode"]));
                        }
                        Ok(PageNumberStart::FirstChapter)
                    }
                    "chapter" => match node_id {
                        Some(node_id) => Ok(PageNumberStart::Chapter { node_id }),
                        None => Err(serde::de::Error::missing_field("node_id")),
                    },
                    other => Err(serde::de::Error::unknown_variant(
                        other,
                        &["first_page", "first_chapter", "chapter"],
                    )),
                }
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}

impl PageNumberStart {
    pub const fn node_id(self) -> Option<NodeId> {
        match self {
            Self::Chapter { node_id } => Some(node_id),
            Self::FirstPage | Self::FirstChapter => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TocStyle {
    /// Dotted leaders connecting chapter titles to right-aligned page numbers.
    #[default]
    Classic,
    /// Clean whitespace gap with right-aligned page numbers (no dotted leaders).
    Clean,
    /// Tighter single-spaced entries (9pt) for 40+ chapter webnovel volumes.
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct TocConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_toc_title")]
    pub title: String,
    #[serde(default)]
    pub style: TocStyle,
    #[serde(default = "default_toc_depth")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 3)))]
    pub depth: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct TocPatch {
    pub enabled: Option<bool>,
    /// TOC heading (default: `'Contents'`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub title: Option<String>,
    pub style: Option<TocStyle>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 3)))]
    pub depth: Option<u8>,
}

fn default_toc_title() -> String {
    DEFAULT_TOC_TITLE.to_string()
}

fn default_toc_depth() -> u8 {
    TOC_DEPTH_DEFAULT as u8
}

impl Default for TocConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            title: default_toc_title(),
            style: TocStyle::Classic,
            depth: 1,
        }
    }
}

impl TocConfig {
    pub(crate) fn with_patch(
        self,
        include_toc: Option<bool>,
        patch: Option<TocPatch>,
    ) -> Result<Self, SpecError> {
        let patch = patch.unwrap_or_default();
        if let (Some(flag), Some(enabled)) = (include_toc, patch.enabled)
            && flag != enabled
        {
            return Err(SpecError::Settings(
                "include_toc and toc.enabled must agree when both are set".into(),
            ));
        }
        let next = Self {
            enabled: patch.enabled.or(include_toc).unwrap_or(self.enabled),
            title: patch.title.unwrap_or(self.title),
            style: patch.style.unwrap_or(self.style),
            depth: patch.depth.unwrap_or(self.depth),
        };
        next.validate()?;
        Ok(next)
    }

    /// Returns the heading to print for the table of contents: preserves any user-customized
    /// title, and localizes the untouched default `"Contents"` (or blank title) to `lang`.
    pub fn effective_title(&self, lang: Option<&str>) -> &str {
        if self.uses_default_title() {
            default_toc_title_for_language(lang)
        } else {
            self.title.as_str()
        }
    }

    /// True while the title is blank or the untouched default, which both print the default
    /// heading in the book's language.
    pub fn uses_default_title(&self) -> bool {
        let trimmed = self.title.trim();
        trimmed.is_empty() || trimmed == DEFAULT_TOC_TITLE
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        BOUNDS
            .layout
            .toc_depth
            .check("toc.depth", self.depth as usize, None)?;
        validate_text_field(&self.title, "toc.title", 200)
    }
}

/// Validates a short metadata/typography string: rejects NUL bytes and unbounded lengths
/// that would break PDF page layout or title-page rendering.
pub fn validate_text_field(value: &str, field: &str, max_chars: usize) -> Result<(), SpecError> {
    if value.contains('\0') {
        return Err(SpecError::Settings(format!(
            "{field} must not contain NUL bytes"
        )));
    }
    let length = IntBound {
        min: 0,
        max: max_chars,
        default: 0,
    };
    length.check(field, value.chars().count(), Some(RangeUnit::Characters))
}

/// Canonical form of a book language override.
pub(crate) fn checked_language_tag(raw: &str) -> Result<String, SpecError> {
    normalize_language_tag(raw).ok_or_else(|| {
        SpecError::Settings("language must be a BCP-47 tag such as pt-BR, en or de".into())
    })
}

/// Formats a floating-point value compactly for validation errors, using scientific notation for
/// extreme magnitudes so out-of-range values like `1e308` never expand into 300-digit strings.
pub fn format_f64_compact(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        if v.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        }
    } else if v == 0.0 {
        "0".to_string()
    } else if v.abs() >= 1e9 || v.abs() < 1e-4 {
        format!("{v:e}")
    } else {
        format!("{v}")
    }
}

/// User-supplied chapter-initial / drop-cap mechanism (no bundled ornament bloat).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum DropCapStyle {
    #[default]
    None,
    /// Typographic drop-cap rendered with either the body font or a user-supplied display font.
    Typographic {
        #[serde(default)]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        font_family: Option<String>,
        #[serde(default = "default_drop_cap_lines")]
        #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 5)))]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 20)))]
        gap_mm: f64,
    },
    /// User-supplied woodcut/historiated initial images mapped by uppercase letter (`A`..`Z`).
    WoodcutImages {
        #[cfg_attr(
            feature = "schemars",
            schemars(schema_with = "woodcut_assets_by_letter_schema")
        )]
        #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, AssetId>"))]
        assets_by_letter: BTreeMap<char, AssetId>,
        #[serde(default = "default_drop_cap_lines")]
        #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 5)))]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 20)))]
        gap_mm: f64,
    },
}

#[cfg(feature = "schemars")]
fn woodcut_assets_by_letter_schema(_gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "patternProperties": {
            "^.$": {
                "type": "string"
            }
        },
        "additionalProperties": false
    })
}

/// Single-letter artwork cannot stand for an uppercase expansion such as ß -> SS.
pub(crate) fn uppercase_initial(ch: char) -> char {
    let mut upper = ch.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) => single,
        _ => ch,
    }
}

/// Explicit letter tokens in library identifiers and legacy artwork paths. An arbitrary
/// name gives no evidence of what letter is drawn, nor do two conflicting tokens.
pub fn initial_asset_letter(id: &str) -> Option<char> {
    fn letter(token: &str) -> Option<char> {
        match token.as_bytes() {
            [ch] if ch.is_ascii_alphabetic() => Some(char::from(ch.to_ascii_uppercase())),
            _ => None,
        }
    }

    let name = id.rsplit(['/', '\\']).next()?.trim();
    let stem = name
        .rsplit_once('.')
        .filter(|(_, ext)| {
            ["png", "jpg", "jpeg", "webp", "svg", "gif"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        })
        .map_or(name, |(stem, _)| stem);
    let mut tokens = stem
        .trim()
        .split(|ch: char| ch == '-' || ch == '_' || ch.is_whitespace());
    let first = letter(tokens.next()?);
    let last = tokens.next_back().and_then(letter);
    match (first, last) {
        (Some(a), Some(b)) if a != b => None,
        _ => first.or(last),
    }
}

impl DropCapStyle {
    /// Normalizes `WoodcutImages` letter keys to uppercase so lowercase inputs like `'a'`
    /// match chapter opening initials reliably.
    pub fn normalize_keys(&mut self) {
        if let DropCapStyle::WoodcutImages {
            assets_by_letter, ..
        } = self
        {
            let mut normalized = BTreeMap::new();
            for (ch, aid) in std::mem::take(assets_by_letter) {
                let upper = uppercase_initial(ch);
                if ch == upper || !normalized.contains_key(&upper) {
                    normalized.insert(upper, aid);
                }
            }
            *assets_by_letter = normalized;
        }
    }
}

fn default_drop_cap_lines() -> u8 {
    DROP_CAP_LINES_DEFAULT as u8
}

fn default_drop_cap_gap() -> f64 {
    DROP_CAP_GAP_DEFAULT_MM
}

/// Reversible per-chapter typography nudges (e.g. pulling back a 2-line trailing page).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ChapterOverride {
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = -4.0, max = 4.0)))]
    pub leading_delta_pt: f64,
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = -0.1, max = 0.2)))]
    pub tracking_em: f64,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub drop_cap_asset: Option<AssetId>,
    // The letter the artwork was chosen for. A text edit must never silently rebind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub drop_cap_letter: Option<char>,
}

impl ChapterOverride {
    /// Older books can name the letter on the artwork without a separate assignment.
    pub(crate) fn expected_initial(&self) -> Option<char> {
        let asset = self.drop_cap_asset.as_ref()?;
        self.drop_cap_letter
            .or_else(|| initial_asset_letter(&asset.0))
    }
}

/// Print-oriented image placement & B&W laser prep specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImagePlacement {
    #[default]
    Inline,
    FullPagePlate,
    Hidden,
}

/// Lossless quarter-turn clockwise rotation applied during typesetting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageRotation {
    #[default]
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl ImageRotation {
    /// Clockwise angle in degrees (`0`, `90`, `180`, or `270`).
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    /// True when the rotation swaps visual width and height (`90°` or `270°`).
    pub const fn swaps_dimensions(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }

    pub const fn rotated_dims_u32(self, w: u32, h: u32) -> (u32, u32) {
        if self.swaps_dimensions() {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub const fn rotated_dims_f64(self, w: f64, h: f64) -> (f64, f64) {
        if self.swaps_dimensions() {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub const fn is_default(self) -> bool {
        matches!(self, Self::Deg0)
    }
}

/// Horizontal alignment of an inline illustration within the body text column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageAlignment {
    Left,
    #[default]
    Center,
    Right,
}

/// How full-page artwork or a full-page plate fits its page box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PageArtworkFit {
    /// Entire image fits edge-to-edge within the full trim page without cropping.
    #[default]
    Contain,
    /// Fills the entire trim page edge-to-edge, cropping overflow cleanly to the trim box.
    Cover,
    /// Entire image fits inside the book's typographic margins (gutter, outer, top, bottom).
    Margins,
}

/// Framing and orientation for full-page custom artwork (title, divider, or end page).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct PageArtworkFraming {
    #[serde(default)]
    pub fit: PageArtworkFit,
    #[serde(default)]
    pub rotation: ImageRotation,
    /// Scale multiplier (`0.25..=3.0`, default `1.0`). Under `cover` fit, values below `1.0`
    /// clamp to `1.0` so the artwork always fills the page with no empty gaps.
    #[serde(default = "default_one_f64")]
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0.25, max = 3), description = "")
    )]
    pub zoom: f64,
    /// Horizontal focal position in `[-1.0, 1.0]` (`-1.0` = left, `0.0` = center, `1.0` = right).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_x: f64,
    /// Vertical focal position in `[-1.0, 1.0]` (`-1.0` = top, `0.0` = center, `1.0` = bottom).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_y: f64,
}

impl Default for PageArtworkFraming {
    fn default() -> Self {
        Self {
            fit: PageArtworkFit::Contain,
            rotation: ImageRotation::Deg0,
            zoom: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

/// Partial patch for `PageArtworkFraming` so updating one field preserves unrelated fields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct PageArtworkFramingPatch {
    pub fit: Option<PageArtworkFit>,
    pub rotation: Option<ImageRotation>,
    /// Scale multiplier (`0.25..=3.0`; default `1.0`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0.25, max = 3), description = "")
    )]
    pub zoom: Option<f64>,
    /// Horizontal focal position (`-1.0..=1.0`; `0.0` = center).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_x: Option<f64>,
    /// Vertical focal position (`-1.0..=1.0`; `0.0` = center).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_y: Option<f64>,
}

impl PageArtworkFraming {
    pub fn is_default(&self) -> bool {
        self.fit == PageArtworkFit::Contain
            && self.rotation == ImageRotation::Deg0
            && (self.zoom - 1.0).abs() < 1e-9
            && self.offset_x.abs() < 1e-9
            && self.offset_y.abs() < 1e-9
    }

    pub fn apply_patch(&mut self, patch: PageArtworkFramingPatch) {
        if let Some(v) = patch.fit {
            self.fit = v;
        }
        if let Some(v) = patch.rotation {
            self.rotation = v;
        }
        if let Some(v) = patch.zoom {
            self.zoom = v;
        }
        if let Some(v) = patch.offset_x {
            self.offset_x = v;
        }
        if let Some(v) = patch.offset_y {
            self.offset_y = v;
        }
    }

    pub fn validate(&self, prefix: &str) -> Result<(), SpecError> {
        let b = BOUNDS.page_artwork;
        b.zoom.check(&format!("{prefix}.zoom"), self.zoom, None)?;
        b.offset_x
            .check(&format!("{prefix}.offset_x"), self.offset_x, None)?;
        b.offset_y
            .check(&format!("{prefix}.offset_y"), self.offset_y, None)
    }
}

/// The ornament and hairline rule printed with the words of a title, divider or end page. Full-page
/// artwork that prints on the page replaces them with the words.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct PageOrnamentSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub asset: Option<AssetId>,
    /// Placement of `asset` relative to the page's words.
    #[serde(default)]
    pub position: ChapterHeadingOrnamentPosition,
    /// Height in mm (default `14.0`). A page with less room prints it lower.
    #[serde(default = "default_page_ornament_height_mm")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 3, max = 60)))]
    pub height_mm: f64,
    /// Opacity of the ornament when it prints `behind` the words (default `1.0`).
    #[serde(default = "default_page_ornament_opacity")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.1, max = 1)))]
    pub opacity: f64,
    /// Space in mm between the stacked words, ornament and rule. Like `show_rule`, it starts at a
    /// value of its own on each page, so a stored ornament always names it.
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 20)))]
    pub gap_mm: f64,
    /// Print a hairline rule below the words.
    pub show_rule: bool,
}

/// Partial patch for `PageOrnamentSpec`; omitted fields keep their value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct PageOrnamentPatch {
    /// Ornament image (`null` clears).
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<AssetId>", description = "")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub asset: Option<Option<AssetId>>,
    pub position: Option<ChapterHeadingOrnamentPosition>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 3, max = 60)))]
    pub height_mm: Option<f64>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.1, max = 1)))]
    pub opacity: Option<f64>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 20)))]
    pub gap_mm: Option<f64>,
    pub show_rule: Option<bool>,
}

impl PageOrnamentSpec {
    fn page_default(gap_mm: f64, show_rule: bool) -> Self {
        Self {
            asset: None,
            position: ChapterHeadingOrnamentPosition::default(),
            height_mm: PAGE_ORNAMENT_HEIGHT_DEFAULT_MM,
            opacity: PAGE_ORNAMENT_OPACITY_DEFAULT,
            gap_mm,
            show_rule,
        }
    }

    /// A title page prints no rule until one is asked for.
    pub fn title_page_default() -> Self {
        Self::page_default(PAGE_ORNAMENT_GAP_DEFAULT_MM, false)
    }

    pub fn divider_default() -> Self {
        Self::page_default(PAGE_ORNAMENT_GAP_DEFAULT_MM, true)
    }

    pub fn end_page_default() -> Self {
        Self::page_default(END_PAGE_ORNAMENT_GAP_DEFAULT_MM, true)
    }

    pub fn apply_patch(&mut self, patch: PageOrnamentPatch) {
        if let Some(v) = patch.asset {
            self.asset = v.and_then(ornament_id);
        }
        if let Some(v) = patch.position {
            self.position = v;
        }
        if let Some(v) = patch.height_mm {
            self.height_mm = v;
        }
        if let Some(v) = patch.opacity {
            self.opacity = v;
        }
        if let Some(v) = patch.gap_mm {
            self.gap_mm = v;
        }
        if let Some(v) = patch.show_rule {
            self.show_rule = v;
        }
    }

    pub fn validate(&self, prefix: &str) -> Result<(), SpecError> {
        let b = BOUNDS.page_ornament;
        let mm = Some(RangeUnit::Mm);
        b.height_mm
            .check(&format!("{prefix}.height_mm"), self.height_mm, mm)?;
        b.opacity
            .check(&format!("{prefix}.opacity"), self.opacity, None)?;
        b.gap_mm.check(&format!("{prefix}.gap_mm"), self.gap_mm, mm)
    }

    /// The ornament as it prints, when one is set.
    pub(crate) fn ornament(&self, role: ImageRole) -> Option<TitleOrnament<'_>> {
        let b = BOUNDS.page_ornament;
        Some(TitleOrnament {
            role,
            asset: self.asset.as_ref()?,
            position: self.position,
            height_mm: b.height_mm.clamp(self.height_mm),
            opacity: b.opacity.clamp(self.opacity),
        })
    }
}

/// Maximum character length for edited or overridden image captions.
pub const MAX_IMAGE_CAPTION_CHARS: usize = 500;

/// Maximum per-occurrence caption override entries allowed on a single image asset.
pub const MAX_OCCURRENCE_CAPTION_OVERRIDES: usize = 256;

static DEFAULT_IMAGE_SPEC: ImageSpec = ImageSpec {
    placement: ImagePlacement::Inline,
    grayscale: false,
    contrast: 1.0,
    brightness: 0.0,
    width_percent: 85.0,
    cap_to_natural_size: true,
    caption_override: None,
    occurrence_caption_overrides: BTreeMap::new(),
    rotation: ImageRotation::Deg0,
    alignment: ImageAlignment::Center,
    plate_fit: PageArtworkFit::Margins,
    zoom: 1.0,
    offset_x: 0.0,
    offset_y: 0.0,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ImageSpec {
    #[serde(default)]
    pub placement: ImagePlacement,
    /// Convert to 8-bit grayscale for crisp B&W laser printing.
    #[serde(default)]
    pub grayscale: bool,
    /// Linear contrast multiplier (`1.0` = unchanged, `> 1.0` = punchier black/white).
    #[serde(default = "default_one_f64")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.1, max = 5.0)))]
    pub contrast: f64,
    /// Brightness offset in `[-1.0, 1.0]` (`0.0` = unchanged).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = -1.0, max = 1.0)))]
    pub brightness: f64,
    /// Width percentage of body column for `Inline` placement (default `85.0`).
    #[serde(default = "default_width_percent")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 5.0, max = 100.0)))]
    pub width_percent: f64,
    /// When true (default), inline raster images never print below 150 DPI: the printed width is
    /// the lower of `width_percent` and the image's 150 DPI natural width. Independent of
    /// `width_percent`; it stays on until it is set to false.
    #[serde(default = "default_true")]
    pub cap_to_natural_size: bool,
    /// `None` prints the source caption, a blank string hides it, any other text replaces it.
    #[serde(default)]
    pub caption_override: Option<String>,
    /// Per-occurrence caption overrides keyed by `"{node_id}:{block_idx}"` (or
    /// `"{node_id}:{block_idx}.{child_idx}"` inside nested blockquotes). Checked before
    /// `caption_override` so editing one figure does not clobber another use of the same asset.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub occurrence_caption_overrides: BTreeMap<String, String>,
    /// Quarter-turn clockwise rotation (`deg0`, `deg90`, `deg180`, `deg270`).
    #[serde(default)]
    pub rotation: ImageRotation,
    /// Horizontal alignment in the text column for `Inline` placement (default `center`).
    #[serde(default)]
    pub alignment: ImageAlignment,
    /// Page fit mode for `FullPagePlate` placement (default `margins`).
    #[serde(default = "default_plate_fit")]
    pub plate_fit: PageArtworkFit,
    /// Crop zoom multiplier inside the image frame (`1.0..=3.0`, default `1.0`).
    #[serde(default = "default_one_f64")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 3.0)))]
    pub zoom: f64,
    /// Horizontal focal position in `[-1.0, 1.0]` (`-1.0` = left, `0.0` = center, `1.0` = right).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = -1.0, max = 1.0)))]
    pub offset_x: f64,
    /// Vertical focal position in `[-1.0, 1.0]` (`-1.0` = top, `0.0` = center, `1.0` = bottom).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = -1.0, max = 1.0)))]
    pub offset_y: f64,
}

fn default_one_f64() -> f64 {
    1.0
}

fn default_width_percent() -> f64 {
    IMAGE_WIDTH_DEFAULT_PCT
}

fn default_plate_fit() -> PageArtworkFit {
    PageArtworkFit::Margins
}

fn default_true() -> bool {
    true
}

fn default_chapter_top_space() -> f64 {
    CHAPTER_TOP_SPACE_DEFAULT_MM
}

fn default_chapter_break_space() -> f64 {
    CHAPTER_BREAK_SPACE_DEFAULT_MM
}

fn default_scene_break_height_mm() -> f64 {
    SCENE_BREAK_HEIGHT_DEFAULT_MM
}

fn default_chapter_heading_ornament_height_mm() -> f64 {
    CHAPTER_HEADING_ORNAMENT_HEIGHT_DEFAULT_MM
}

fn default_chapter_title_size_pt() -> f64 {
    CHAPTER_TITLE_SIZE_DEFAULT_PT
}

fn default_chapter_title_tracking_em() -> f64 {
    CHAPTER_TITLE_TRACKING_DEFAULT_EM
}

fn default_opening_lead_in_words() -> u8 {
    OPENING_LEAD_IN_WORDS_DEFAULT as u8
}

fn default_chapter_ornament_gap_mm() -> f64 {
    CHAPTER_ORNAMENT_GAP_DEFAULT_MM
}

fn default_chapter_after_space_mm() -> f64 {
    CHAPTER_AFTER_SPACE_DEFAULT_MM
}

fn default_running_head_size_pt() -> f64 {
    RUNNING_HEAD_SIZE_DEFAULT_PT
}

fn default_page_number_size_pt() -> f64 {
    PAGE_NUMBER_SIZE_DEFAULT_PT
}

fn default_page_number_first() -> u16 {
    PAGE_NUMBER_FIRST_DEFAULT as u16
}

fn default_page_ornament_height_mm() -> f64 {
    PAGE_ORNAMENT_HEIGHT_DEFAULT_MM
}

fn default_page_ornament_opacity() -> f64 {
    PAGE_ORNAMENT_OPACITY_DEFAULT
}

/// A blank ornament ID clears the ornament.
pub(crate) fn ornament_id(id: AssetId) -> Option<AssetId> {
    let trimmed = id.0.trim();
    (!trimmed.is_empty()).then(|| AssetId(trimmed.to_string()))
}

/// Deserializes an explicit JSON `null` as `Some(None)` while omitted keys remain `None`,
/// allowing partial patch structs to distinguish "leave unchanged" from "clear to null".
pub(crate) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Partial patch for `configure_image` so updating one field (e.g. `brightness`)
/// preserves unrelated fields (e.g. `grayscale`, `width_percent`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ImageSpecPatch {
    pub placement: Option<ImagePlacement>,
    pub grayscale: Option<bool>,
    /// Linear contrast multiplier (`1.0` = unchanged, `>1.0` = punchier B&W; `0.1..=5.0`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0.1, max = 5), description = "")
    )]
    pub contrast: Option<f64>,
    /// Brightness offset (`-1.0..=1.0`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub brightness: Option<f64>,
    /// Inline width percentage of text column (`5..=100`; default `85`). Does not change
    /// `cap_to_natural_size`, so a capped image prints at the lower of the two widths.
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 5, max = 100), description = "Inline column width %.")
    )]
    pub width_percent: Option<f64>,
    /// Cap inline raster images at their 150 DPI natural width (default `true`). Stays on until
    /// set to `false`; setting `width_percent` alone leaves it unchanged.
    #[cfg_attr(feature = "schemars", schemars(description = "Inline rasters only."))]
    pub cap_to_natural_size: Option<bool>,
    /// Printed caption: `null` restores the source caption, `""` hides it, other text replaces it.
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            with = "Option<String>",
            description = "null restores source, '' hides."
        )
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub caption_override: Option<Option<String>>,
    /// Per-occurrence caption overrides keyed by `"{node_id}:{block_idx}"`.
    /// Omitted leaves existing entries unchanged; `null` clears all occurrence overrides; a map
    /// merges entries (`null` value removes that occurrence's override, `""` hides it, other text
    /// replaces it).
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            with = "Option<BTreeMap<String, Option<String>>>",
            description = "'node_id:block_idx' -> caption (null clears)."
        )
    )]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional = nullable, type = "Record<string, string | null> | null")
    )]
    pub occurrence_caption_overrides: Option<Option<BTreeMap<String, Option<String>>>>,
    /// Quarter-turn clockwise rotation (`deg0`, `deg90`, `deg180`, `deg270`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub rotation: Option<ImageRotation>,
    /// Horizontal alignment in the text column for `Inline` placement (`left`, `center`, `right`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub alignment: Option<ImageAlignment>,
    /// Page fit mode for `FullPagePlate` placement (`margins`, `contain`, `cover`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub plate_fit: Option<PageArtworkFit>,
    /// Crop zoom multiplier inside the image frame (`1.0..=3.0`; default `1.0`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 1, max = 3), description = "")
    )]
    pub zoom: Option<f64>,
    /// Horizontal focal position (`-1.0..=1.0`; `0.0` = center).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_x: Option<f64>,
    /// Vertical focal position (`-1.0..=1.0`; `0.0` = center).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -1, max = 1), description = "")
    )]
    pub offset_y: Option<f64>,
}

impl ImageSpec {
    /// Canonical key for a top-level image occurrence in `occurrence_caption_overrides`.
    pub fn occurrence_key(node_id: NodeId, block_idx: usize) -> String {
        format!("{}:{}", node_id.0, block_idx)
    }

    /// Canonical key for an image occurrence at `path` (top-level `[block_idx]` or nested
    /// blockquote `[outer_idx, inner_idx, ...]`).
    pub fn occurrence_key_path(node_id: NodeId, path: &[usize]) -> String {
        if let [single] = path {
            return Self::occurrence_key(node_id, *single);
        }
        let mut key = format!("{}:", node_id.0);
        for (i, seg) in path.iter().enumerate() {
            if i > 0 {
                key.push('.');
            }
            use std::fmt::Write as _;
            let _ = write!(key, "{seg}");
        }
        key
    }

    pub(crate) fn occurrence_key_at(
        node_id: NodeId,
        path_prefix: &[usize],
        index: usize,
    ) -> String {
        if path_prefix.is_empty() {
            return Self::occurrence_key(node_id, index);
        }
        let mut key = Self::occurrence_key_path(node_id, path_prefix);
        use std::fmt::Write as _;
        let _ = write!(key, ".{index}");
        key
    }

    /// Borrows the canonical default [`ImageSpec`] without allocating or cloning.
    pub const fn default_ref() -> &'static Self {
        &DEFAULT_IMAGE_SPEC
    }

    /// Parses and validates a canonical `occurrence_caption_overrides` key (`"{node_id}:{idx}"`
    /// or `"{node_id}:{outer}.{inner}"`). Block indices are parsed as `u32` so wasm32 and 64-bit
    /// native accept and reject the exact same keys.
    pub fn parse_occurrence_key(key: &str) -> Option<(NodeId, Vec<usize>)> {
        if key.is_empty() || key.len() > 64 {
            return None;
        }
        let (node_str, path_str) = key.split_once(':')?;
        if path_str.contains(':')
            || node_str.is_empty()
            || !node_str.bytes().all(|b| b.is_ascii_digit())
            || (node_str.len() > 1 && node_str.starts_with('0'))
        {
            return None;
        }
        let node_id = NodeId(node_str.parse::<u32>().ok()?);
        let mut path = Vec::new();
        for seg in path_str.split('.') {
            if seg.is_empty()
                || !seg.bytes().all(|b| b.is_ascii_digit())
                || (seg.len() > 1 && seg.starts_with('0'))
            {
                return None;
            }
            let idx = seg.parse::<u32>().ok()?;
            path.push(usize::try_from(idx).ok()?);
        }
        if path.is_empty() {
            return None;
        }
        Some((node_id, path))
    }

    /// A visible figure consumes a paired paragraph even if an override replaces its
    /// caption. Hiding the figure leaves that paragraph in the flow of the text.
    pub(crate) fn printed_caption_at<'a>(
        &'a self,
        node_id: NodeId,
        path_prefix: &[usize],
        blocks: &'a [Block],
        index: usize,
    ) -> (Option<Caption<'a>>, bool) {
        if self.placement == ImagePlacement::Hidden {
            return (None, false);
        }
        let source = image_source_caption(blocks, index);
        let consumed = matches!(source, Some(Caption::Paired(_)));
        let printed = if self.occurrence_caption_overrides.is_empty() {
            self.resolve_caption(source)
        } else {
            self.resolve_caption_for_key(
                &Self::occurrence_key_at(node_id, path_prefix, index),
                source,
            )
        };
        (printed, consumed)
    }

    /// Resolves the caption that prints, given the image's `source` caption
    /// (see `image_source_caption`) and this spec's `caption_override`.
    pub fn resolve_caption<'a>(&'a self, source: Option<Caption<'a>>) -> Option<Caption<'a>> {
        match self.caption_override.as_deref() {
            None => source,
            Some(ov) if ov.trim().is_empty() => None,
            Some(ov) => Some(Caption::Text(ov)),
        }
    }

    /// Resolves the caption for a specific figure occurrence key, preferring
    /// `occurrence_caption_overrides[key]` over asset-level `caption_override` and `source`.
    pub fn resolve_caption_for_key<'a>(
        &'a self,
        key: &str,
        source: Option<Caption<'a>>,
    ) -> Option<Caption<'a>> {
        if let Some(ov) = self.occurrence_caption_overrides.get(key) {
            if ov.trim().is_empty() {
                None
            } else {
                Some(Caption::Text(ov.as_str()))
            }
        } else {
            self.resolve_caption(source)
        }
    }

    /// Resolves the caption for a top-level figure occurrence `(node_id, block_idx)`.
    pub fn resolve_caption_for_occurrence<'a>(
        &'a self,
        node_id: NodeId,
        block_idx: usize,
        source: Option<Caption<'a>>,
    ) -> Option<Caption<'a>> {
        if self.occurrence_caption_overrides.is_empty() {
            return self.resolve_caption(source);
        }
        let key = Self::occurrence_key(node_id, block_idx);
        self.resolve_caption_for_key(&key, source)
    }

    pub fn apply_patch(&mut self, patch: ImageSpecPatch) {
        if let Some(v) = patch.placement {
            self.placement = v;
        }
        if let Some(v) = patch.grayscale {
            self.grayscale = v;
        }
        if let Some(v) = patch.contrast {
            self.contrast = v;
        }
        if let Some(v) = patch.brightness {
            self.brightness = v;
        }
        if let Some(v) = patch.width_percent {
            self.width_percent = v;
        }
        if let Some(v) = patch.cap_to_natural_size {
            self.cap_to_natural_size = v;
        }
        let has_explicit_occ_patch = patch.occurrence_caption_overrides.is_some();
        if let Some(v) = patch.caption_override {
            self.caption_override = v;
            if !has_explicit_occ_patch {
                self.occurrence_caption_overrides.clear();
            }
        }
        if let Some(ov_map) = patch.occurrence_caption_overrides {
            match ov_map {
                None => self.occurrence_caption_overrides.clear(),
                Some(entries) => {
                    let mut additions = Vec::new();
                    for (key, val) in entries {
                        match val {
                            None => {
                                self.occurrence_caption_overrides.remove(&key);
                            }
                            Some(text) => additions.push((key, text)),
                        }
                    }
                    for (key, text) in additions {
                        if self.occurrence_caption_overrides.len()
                            > MAX_OCCURRENCE_CAPTION_OVERRIDES
                            && !self.occurrence_caption_overrides.contains_key(&key)
                        {
                            break;
                        }
                        self.occurrence_caption_overrides.insert(key, text);
                    }
                }
            }
        }
        if let Some(v) = patch.rotation {
            self.rotation = v;
        }
        if let Some(v) = patch.alignment {
            self.alignment = v;
        }
        if let Some(v) = patch.plate_fit {
            self.plate_fit = v;
        }
        if let Some(v) = patch.zoom {
            self.zoom = v;
        }
        if let Some(v) = patch.offset_x {
            self.offset_x = v;
        }
        if let Some(v) = patch.offset_y {
            self.offset_y = v;
        }
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        let b = BOUNDS.image;
        b.width_percent.check(
            "image width_percent",
            self.width_percent,
            Some(RangeUnit::Percent),
        )?;
        b.contrast.check("image contrast", self.contrast, None)?;
        b.brightness
            .check("image brightness", self.brightness, None)?;
        b.zoom.check("image zoom", self.zoom, None)?;
        b.offset_x.check("image offset_x", self.offset_x, None)?;
        b.offset_y.check("image offset_y", self.offset_y, None)?;
        if let Some(ref cap) = self.caption_override {
            validate_text_field(cap, "caption_override", MAX_IMAGE_CAPTION_CHARS)?;
        }
        if self.occurrence_caption_overrides.len() > MAX_OCCURRENCE_CAPTION_OVERRIDES {
            return Err(SpecError::Settings(format!(
                "occurrence_caption_overrides exceeds maximum of {MAX_OCCURRENCE_CAPTION_OVERRIDES} entries (got {})",
                self.occurrence_caption_overrides.len()
            )));
        }
        for (key, cap) in &self.occurrence_caption_overrides {
            if Self::parse_occurrence_key(key).is_none() {
                return Err(SpecError::Settings(format!(
                    "invalid occurrence_caption_overrides key '{key}'; expected '<node_id>:<block_index>'"
                )));
            }
            validate_text_field(cap, "caption_override", MAX_IMAGE_CAPTION_CHARS)?;
        }
        Ok(())
    }
}

impl Default for ImageSpec {
    fn default() -> Self {
        Self {
            placement: ImagePlacement::Inline,
            grayscale: false,
            contrast: 1.0,
            brightness: 0.0,
            width_percent: 85.0,
            cap_to_natural_size: true,
            caption_override: None,
            occurrence_caption_overrides: BTreeMap::new(),
            rotation: ImageRotation::Deg0,
            alignment: ImageAlignment::Center,
            plate_fit: PageArtworkFit::Margins,
            zoom: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

/// Single-page binder insert kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AddedPageKind {
    HalfTitle,
    Dedication,
    Epigraph,
    /// Title verso / copyright / colophon page (also accepts `"colophon"` alias).
    #[serde(alias = "colophon")]
    Credits,
    /// Full blank leaf (2 pages: recto + verso).
    BlankLeaf,
}

impl AddedPageKind {
    /// Core default page start rule for each added page kind.
    pub const fn default_starts_on(self) -> AddedPageStart {
        match self {
            Self::Credits => AddedPageStart::NextPage,
            Self::HalfTitle | Self::Dedication | Self::Epigraph | Self::BlankLeaf => {
                AddedPageStart::Recto
            }
        }
    }

    pub const fn default_name(self) -> &'static str {
        match self {
            Self::HalfTitle => "Half Title",
            Self::Dedication => "Dedication",
            Self::Epigraph => "Epigraph",
            Self::Credits => "Credits",
            Self::BlankLeaf => "Blank Leaf",
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HalfTitle => "half_title",
            Self::Dedication => "dedication",
            Self::Epigraph => "epigraph",
            Self::Credits => "credits",
            Self::BlankLeaf => "blank_leaf",
        }
    }
}

/// How an added binder page starts relative to preceding content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AddedPageStart {
    #[default]
    Recto,
    NextPage,
}

/// Legal book-boundary slot for a single-page binder insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "slot", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddedPagePosition {
    BeforeTitle,
    AfterTitle,
    BeforeContents,
    AfterContents,
    AfterDivider { node_id: NodeId },
    BeforeEnd,
}

/// User-added single-page binder insert (half-title, credits/verso, dedication, epigraph, or blank leaf).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct AddedPage {
    /// Stable identifier within the volume (`1..=64` ASCII `[A-Za-z0-9_-]`; empty string auto-assigns on patch).
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "ID `[A-Za-z0-9_-]{1,64}`; empty = auto.")
    )]
    pub id: String,
    pub kind: AddedPageKind,
    pub position: AddedPagePosition,
    #[serde(default)]
    pub starts_on: AddedPageStart,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub heading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub asset_id: Option<AssetId>,
    #[serde(default)]
    pub framing: PageArtworkFraming,
    #[serde(default)]
    pub list_in_contents: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl AddedPage {
    /// Normalizes line endings (`\r\n` / `\r` -> `\n`), trims single-line fields, and enforces
    /// `BlankLeaf` recto invariant.
    pub fn normalize(&mut self) {
        self.id = self.id.trim().to_string();
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            self.name = self.kind.default_name().to_string();
        }
        self.heading = self
            .heading
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.text = self
            .text
            .take()
            .map(|s| {
                s.replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty());
        self.source = self
            .source
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if self.kind == AddedPageKind::BlankLeaf {
            self.starts_on = AddedPageStart::Recto;
            self.list_in_contents = false;
        }
        if self.asset_id.is_none() {
            self.framing = PageArtworkFraming::default();
        }
    }

    pub fn validate(&self, index: usize) -> Result<(), SpecError> {
        let prefix = format!("added_pages[{index}]");
        if self.id.is_empty()
            || self.id.len() > 64
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(SpecError::Settings(format!(
                "{prefix}.id must be 1..=64 ASCII alphanumeric, '-', or '_' characters"
            )));
        }
        if self.name.trim().is_empty() {
            return Err(SpecError::Settings(format!(
                "{prefix}.name must not be empty"
            )));
        }
        validate_text_field(
            &self.name,
            &format!("{prefix}.name"),
            MAX_ADDED_PAGE_NAME_CHARS,
        )?;
        if self.name.chars().any(|c| c.is_control()) {
            return Err(SpecError::Settings(format!(
                "{prefix}.name must not contain control characters"
            )));
        }
        if let Some(ref h) = self.heading {
            validate_text_field(h, &format!("{prefix}.heading"), MAX_PAGE_TITLE_CHARS)?;
            if h.chars().any(|c| c.is_control()) {
                return Err(SpecError::Settings(format!(
                    "{prefix}.heading must not contain control characters"
                )));
            }
        }
        if let Some(ref t) = self.text {
            validate_text_field(t, &format!("{prefix}.text"), MAX_ADDED_PAGE_TEXT_CHARS)?;
            if t.chars().any(|c| c.is_control() && c != '\n') {
                return Err(SpecError::Settings(format!(
                    "{prefix}.text must not contain control characters other than line feeds"
                )));
            }
        }
        if let Some(ref s) = self.source {
            validate_text_field(s, &format!("{prefix}.source"), MAX_ADDED_PAGE_SOURCE_CHARS)?;
            if s.chars().any(|c| c.is_control()) {
                return Err(SpecError::Settings(format!(
                    "{prefix}.source must not contain control characters"
                )));
            }
        }
        if self.kind == AddedPageKind::BlankLeaf && self.starts_on != AddedPageStart::Recto {
            return Err(SpecError::Settings(format!(
                "{prefix}: blank_leaf must start on recto"
            )));
        }
        self.framing.validate(&format!("{prefix}.framing"))
    }
}

/// Page sizes offered by name. The core holds them so it can say how each one lands on the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum TrimPreset {
    A5,
    Trade,
    Pocket,
    Royal,
}

impl TrimPreset {
    pub const ALL: [Self; 4] = [Self::A5, Self::Trade, Self::Pocket, Self::Royal];

    /// `(width_mm, height_mm)`; Trade is 6 × 9 in.
    pub const fn size_mm(self) -> (f64, f64) {
        match self {
            Self::A5 => (148.0, 210.0),
            Self::Trade => (152.4, 228.6),
            Self::Pocket => (110.0, 178.0),
            Self::Royal => (156.0, 234.0),
        }
    }
}

/// How the page size is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PageSizeMode {
    /// The typed trim, whatever the sheet and fold.
    Fixed,
    /// The room one page has on the sheet and fold, so the page prints at its own size.
    FitSheet,
}

impl PageSizeMode {
    /// Layouts saved before the mode existed had a typed trim.
    fn stored_default() -> Self {
        Self::Fixed
    }
}

/// Margins set by hand on a page of `page_width_mm` by `page_height_mm`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarginAnchor {
    pub inner_mm: f64,
    pub outer_mm: f64,
    pub top_mm: f64,
    pub bottom_mm: f64,
    pub page_width_mm: f64,
    pub page_height_mm: f64,
}

impl MarginAnchor {
    /// Refuses a page outside the trim bounds, a margin outside the margin bounds, or opposite
    /// margins that leave less than the text block floor on the page they were set on.
    fn validate(&self) -> Result<(), SpecError> {
        let b = BOUNDS.layout;
        let mm = Some(RangeUnit::Mm);
        b.trim_width_mm
            .check("margin_anchor.page_width_mm", self.page_width_mm, mm)?;
        b.trim_height_mm
            .check("margin_anchor.page_height_mm", self.page_height_mm, mm)?;
        b.margin_inner_mm
            .check("margin_anchor.inner_mm", self.inner_mm, mm)?;
        b.margin_outer_mm
            .check("margin_anchor.outer_mm", self.outer_mm, mm)?;
        b.margin_top_mm
            .check("margin_anchor.top_mm", self.top_mm, mm)?;
        b.margin_bottom_mm
            .check("margin_anchor.bottom_mm", self.bottom_mm, mm)?;
        match margin_shortfall([
            (
                MarginAxis::Horizontal,
                [
                    "margin_anchor.inner_mm",
                    "margin_anchor.outer_mm",
                    "margin_anchor.page_width_mm",
                ],
                [self.inner_mm, self.outer_mm],
                self.page_width_mm,
                self.page_width_mm,
            ),
            (
                MarginAxis::Vertical,
                [
                    "margin_anchor.top_mm",
                    "margin_anchor.bottom_mm",
                    "margin_anchor.page_height_mm",
                ],
                [self.top_mm, self.bottom_mm],
                self.page_height_mm,
                self.page_height_mm,
            ),
        ]) {
            Some(room) => Err(SpecError::Room(room)),
            None => Ok(()),
        }
    }
}

/// Craft-first physical typography specification. A new book's page fits its A4 folio sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct LayoutSpec {
    #[cfg_attr(feature = "schemars", schemars(range(min = 50.0, max = 500.0)))]
    pub trim_width_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 50.0, max = 600.0)))]
    pub trim_height_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 480.0)))]
    pub margin_inner_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 480.0)))]
    pub margin_outer_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 580.0)))]
    pub margin_top_mm: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 580.0)))]
    pub margin_bottom_mm: f64,
    /// Whether the trim follows the room one page has on the sheet. Stored layouts without it
    /// keep their typed trim.
    #[serde(default = "PageSizeMode::stored_default")]
    pub page_size: PageSizeMode,
    /// The margins set by hand and the page they were set on. A Fit page scales its margins from
    /// them, so a round trip through other folds returns them exactly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub margin_anchor: Option<MarginAnchor>,
    pub font_family: String,
    #[cfg_attr(feature = "schemars", schemars(range(min = 4.0, max = 72.0)))]
    pub font_size_pt: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 4.0, max = 288.0)))]
    pub leading_pt: f64,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 10.0)))]
    pub indent_em: f64,
    /// Book language the binder set, as a BCP-47 tag: hyphenation, quotes, chapter labels and the
    /// titles Quire writes follow it. `None` uses the manuscript's own language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub language: Option<String>,
    #[serde(default)]
    pub text_direction: TextDirection,
    #[serde(default)]
    pub page_direction: PageDirection,
    #[serde(default)]
    pub chapter_start: ChapterStart,
    #[serde(default = "default_chapter_break_space")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 100.0)))]
    pub chapter_break_space_mm: f64,
    #[serde(default = "default_chapter_top_space")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 120.0)))]
    pub chapter_top_space_mm: f64,
    #[serde(default)]
    pub chapter_heading_style: ChapterHeadingStyle,
    /// Optional display font family for chapter headings, dividers, and Contents title;
    /// `None` uses `font_family`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_heading_font: Option<String>,
    /// Optional monospace font family for preformatted text (code listings, ASCII art, tables
    /// set in spaces); `None` sets it in `font_family`.
    #[serde(
        default,
        alias = "code_font_family",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub monospace_font: Option<String>,
    /// Chapter title size in pt.
    #[serde(default = "default_chapter_title_size_pt")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 10.0, max = 36.0)))]
    pub chapter_title_size_pt: f64,
    #[serde(default)]
    pub chapter_title_case: TextCase,
    /// Chapter title letterspacing in em (zeroed for right-to-left and cursive-joining scripts).
    #[serde(default = "default_chapter_title_tracking_em")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 0.4)))]
    pub chapter_title_tracking_em: f64,
    /// Second ink as `#RRGGBB` for the elements `accent_targets` selects; `None` prints all text in
    /// black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub accent_color: Option<String>,
    #[serde(default)]
    pub accent_targets: AccentTargets,
    #[serde(default)]
    pub chapter_label_mode: ChapterLabelMode,
    /// Word printed before the number in labeled modes; `None` uses the book language's word for
    /// "Chapter".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_label_text: Option<String>,
    #[serde(default)]
    pub opening_lead_in: OpeningLeadIn,
    /// Words set in capitals when `opening_lead_in` is `words`.
    #[serde(default = "default_opening_lead_in_words")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 12)))]
    pub opening_lead_in_words: u8,
    #[serde(default)]
    pub opening_lead_in_style: OpeningLeadInStyle,
    /// Space in mm between the stacked label, title, ornament, and rule of a chapter heading.
    #[serde(default = "default_chapter_ornament_gap_mm")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1.0, max = 24.0)))]
    pub chapter_ornament_gap_mm: f64,
    /// Space in mm between the chapter heading and the opening text.
    #[serde(default = "default_chapter_after_space_mm")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 2.0, max = 36.0)))]
    pub chapter_after_space_mm: f64,
    /// Optional custom ornament image asset printed above, below, or behind chapter headings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_heading_ornament_asset: Option<AssetId>,
    /// Placement of `chapter_heading_ornament_asset` relative to chapter titles.
    #[serde(default)]
    pub chapter_heading_ornament_position: ChapterHeadingOrnamentPosition,
    /// Target height in mm for custom chapter-heading ornament images (default `8.0`).
    #[serde(default = "default_chapter_heading_ornament_height_mm")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 3.0, max = 60.0)))]
    pub chapter_heading_ornament_height_mm: f64,
    /// Opacity of the ornament when it prints `behind` the heading (default `1.0`).
    #[serde(default = "default_one_f64")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.1, max = 1.0)))]
    pub chapter_heading_ornament_opacity: f64,
    #[serde(default = "default_true")]
    pub include_title_page: bool,
    #[serde(default = "default_true")]
    pub justify: bool,
    #[serde(default = "default_true")]
    pub hyphenate: bool,
    #[serde(default = "default_true")]
    pub widow_orphan_control: bool,
    #[serde(default = "default_true")]
    pub running_headers: bool,
    /// Where the page number sits on each body page. Books saved before the rename stored it
    /// as `folio_position`.
    #[serde(default, alias = "folio_position")]
    pub page_number_position: PageNumberPosition,
    #[serde(default = "default_page_number_size_pt")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 6.5, max = 12.0)))]
    pub page_number_size_pt: f64,
    #[serde(default)]
    pub page_number_start: PageNumberStart,
    #[serde(default = "default_page_number_first")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 9999)))]
    pub page_number_first: u16,
    #[serde(default = "default_running_head_size_pt")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 6.5, max = 12.0)))]
    pub running_head_size_pt: f64,
    #[serde(default)]
    pub running_head_case: TextCase,
    #[serde(default = "default_true")]
    pub running_head_italic: bool,
    /// Running-head letterspacing in em (zeroed for right-to-left and cursive-joining scripts).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(range(min = 0.0, max = 0.3)))]
    pub running_head_tracking_em: f64,
    #[serde(default)]
    pub running_head_recto: RunningHeadRecto,
    pub scene_break_glyph: String,
    /// Optional custom fleuron / ornament image asset for scene breaks.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub scene_break_asset: Option<AssetId>,
    /// Target height in mm for custom scene-break ornament images (default `10.0`, range `4.0..=35.0`).
    #[serde(default = "default_scene_break_height_mm")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 4.0, max = 35.0)))]
    pub scene_break_height_mm: f64,
    /// Optional external full-page artwork replacing the auto-generated typographic Title page.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub title_page_asset: Option<AssetId>,
    /// Framing (fit, rotation, zoom, focal offset) for `title_page_asset`.
    #[serde(default)]
    pub title_page_framing: PageArtworkFraming,
    /// Ornament and rule of the typographic Title page.
    #[serde(default = "PageOrnamentSpec::title_page_default")]
    pub title_page_ornament: PageOrnamentSpec,
    /// Optional external full-page artwork replacing specific Book/Part/Volume half-title divider pages.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, AssetId>"))]
    pub divider_page_assets: BTreeMap<NodeId, AssetId>,
    /// Framing overrides for specific divider page artworks.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, PageArtworkFraming>"))]
    pub divider_page_framings: BTreeMap<NodeId, PageArtworkFraming>,
    /// Ornament and rule of every divider page that has no full-page artwork of its own.
    #[serde(default = "PageOrnamentSpec::divider_default")]
    pub divider_ornament: PageOrnamentSpec,
    /// Append a closing / End-of-Volume page after the final chapter (default `false`).
    #[serde(default)]
    pub include_end_page: bool,
    /// Optional heading for the End-of-Volume page (defaults to `End of <subtitle>` or `End of <title>`).
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub end_page_title: Option<String>,
    /// Optional secondary line / colophon note for the End-of-Volume page.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub end_page_subtitle: Option<String>,
    /// Optional external full-page artwork replacing the typographic End-of-Volume page.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub end_page_asset: Option<AssetId>,
    /// Framing (fit, rotation, zoom, focal offset) for `end_page_asset`.
    #[serde(default)]
    pub end_page_framing: PageArtworkFraming,
    /// Ornament and rule of the typographic End-of-Volume page.
    #[serde(default = "PageOrnamentSpec::end_page_default")]
    pub end_page_ornament: PageOrnamentSpec,
    /// User-added single-page binder inserts (half-title, credits/verso, dedication, epigraph, blank leaf).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added_pages: Vec<AddedPage>,
    pub drop_cap: DropCapStyle,
    #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, ChapterOverride>"))]
    pub chapter_overrides: BTreeMap<NodeId, ChapterOverride>,
    /// Per-block indices wrapped in Typst `block(sticky: true)` to keep a paragraph, heading,
    /// or scene break attached to the following block (manual widow/orphan fine-tuning).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, Array<number>>"))]
    pub keep_with_next_blocks: BTreeMap<NodeId, BTreeSet<usize>>,
}

impl LayoutSpec {
    /// Families the binder selected explicitly, excluding automatic script fallbacks.
    pub(crate) fn selected_fonts(&self) -> impl Iterator<Item = &str> {
        let drop_cap = match &self.drop_cap {
            DropCapStyle::Typographic { font_family, .. } => font_family.as_deref(),
            _ => None,
        };
        [
            Some(self.font_family.as_str()),
            self.chapter_heading_font.as_deref(),
            self.monospace_font.as_deref(),
            drop_cap,
        ]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    }

    /// The monospace font family when one is set and not blank; preformatted text otherwise uses
    /// the body font stack.
    pub fn monospace_font(&self) -> Option<&str> {
        self.monospace_font
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// The binder's language override when one is set and not blank.
    pub fn language(&self) -> Option<&str> {
        self.language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// The accent ink when one is set, as canonical `#RRGGBB`.
    pub fn accent_color(&self) -> Option<String> {
        self.accent_color.as_deref().and_then(normalize_hex_color)
    }

    /// Assets assigned as full-page artwork for the title, divider and end pages. They print as
    /// page artwork whatever their inline `ImageSpec.placement` says.
    pub fn page_artwork_assets(&self) -> impl Iterator<Item = &AssetId> {
        self.title_page_asset
            .iter()
            .chain(self.end_page_asset.iter())
            .chain(self.divider_page_assets.values())
            .chain(self.added_pages.iter().filter_map(|p| p.asset_id.as_ref()))
    }

    /// All assets assigned to layout chrome roles (full-page artwork, heading, book-page and
    /// scene-break ornaments, woodcut drop-cap sets, and per-chapter drop-cap overrides). Hiding a
    /// book image inline must never suppress its use in any of these layout roles.
    pub fn layout_artwork_assets(&self) -> Vec<&AssetId> {
        let mut ids: Vec<&AssetId> = self.page_artwork_assets().collect();
        ids.extend(self.title_ornaments().map(|orn| orn.asset));
        if let Some(ref sb) = self.scene_break_asset {
            ids.push(sb);
        }
        if let DropCapStyle::WoodcutImages {
            ref assets_by_letter,
            ..
        } = self.drop_cap
        {
            ids.extend(assets_by_letter.values());
        }
        for ov in self.chapter_overrides.values() {
            if let Some(ref dc) = ov.drop_cap_asset {
                ids.push(dc);
            }
        }
        ids
    }

    /// The ornament every chapter heading prints with, when one is set.
    pub(crate) fn heading_ornament(&self) -> Option<TitleOrnament<'_>> {
        let bounds = BOUNDS.layout;
        Some(TitleOrnament {
            role: ImageRole::ChapterHeadingOrnament,
            asset: self.chapter_heading_ornament_asset.as_ref()?,
            position: self.chapter_heading_ornament_position,
            height_mm: bounds
                .chapter_heading_ornament_height_mm
                .clamp(self.chapter_heading_ornament_height_mm),
            opacity: bounds
                .chapter_heading_ornament_opacity
                .clamp(self.chapter_heading_ornament_opacity),
        })
    }

    /// The ornaments set for chapter headings and for the words of title, divider and end pages.
    pub(crate) fn title_ornaments(&self) -> impl Iterator<Item = TitleOrnament<'_>> {
        let pages = [
            (ImageRole::TitlePageOrnament, &self.title_page_ornament),
            (ImageRole::DividerOrnament, &self.divider_ornament),
            (ImageRole::EndPageOrnament, &self.end_page_ornament),
        ];
        self.heading_ornament().into_iter().chain(
            pages
                .into_iter()
                .filter_map(|(role, spec)| spec.ornament(role)),
        )
    }

    /// Whether the book includes the page an ornament of `role` prints on. Headings and dividers
    /// follow the manuscript and have no switch of their own.
    pub(crate) fn includes_ornament_page(&self, role: ImageRole) -> bool {
        match role {
            ImageRole::TitlePageOrnament => self.include_title_page,
            ImageRole::EndPageOrnament => self.include_end_page,
            _ => true,
        }
    }

    /// The full-page artwork that prints in place of the words an ornament of `role` prints with.
    /// Each divider has its own, in `divider_page_assets`.
    pub(crate) fn ornament_page_artwork(&self, role: ImageRole) -> Option<&AssetId> {
        match role {
            ImageRole::TitlePageOrnament => self.title_page_asset.as_ref(),
            ImageRole::EndPageOrnament => self.end_page_asset.as_ref(),
            _ => None,
        }
    }

    /// The current margins on the current trim.
    pub fn current_margins(&self) -> MarginAnchor {
        MarginAnchor {
            inner_mm: self.margin_inner_mm,
            outer_mm: self.margin_outer_mm,
            top_mm: self.margin_top_mm,
            bottom_mm: self.margin_bottom_mm,
            page_width_mm: self.trim_width_mm,
            page_height_mm: self.trim_height_mm,
        }
    }

    /// Whether a Fit page on `imposition`'s sheet and fold clears the smallest page on both axes.
    pub fn fit_room_clears_floor(imposition: &ImpositionSpec) -> bool {
        let b = BOUNDS.layout;
        let (room_w, room_h) = imposition.cell_available_mm();
        room_w >= b.trim_width_mm.min && room_h >= b.trim_height_mm.min
    }

    /// For a `fit_sheet` layout, makes the trim the room one page has on `imposition`'s sheet and
    /// fold, capped at the largest trim, and carries the anchored margins to it on each axis
    /// (see [`carry_margins`]). The anchor is set from the current margins first when absent,
    /// and is never changed here. A `fixed` layout is left alone.
    pub fn fit_to_sheet(&mut self, imposition: &ImpositionSpec) -> Result<(), SpecError> {
        if self.page_size != PageSizeMode::FitSheet {
            return Ok(());
        }
        let b = BOUNDS.layout;
        let (room_w, room_h) = imposition.cell_available_mm();
        if !Self::fit_room_clears_floor(imposition) {
            return Err(SpecError::Room(RoomShortfall::FitPage {
                fields: [
                    "format",
                    "sheet_width_mm",
                    "sheet_height_mm",
                    "sheet_margin_mm",
                ]
                .map(String::from)
                .to_vec(),
                room_width_mm: room_w,
                room_height_mm: room_h,
                floor_mm: b.trim_width_mm.min.max(b.trim_height_mm.min),
                format: imposition.format,
                sheet_width_mm: imposition.sheet_width_mm,
                sheet_height_mm: imposition.sheet_height_mm,
            }));
        }
        let anchor = self.margin_anchor.unwrap_or_else(|| self.current_margins());
        anchor.validate()?;
        self.margin_anchor = Some(anchor);
        let (width, height) = (
            room_w.min(b.trim_width_mm.max),
            room_h.min(b.trim_height_mm.max),
        );
        let ([inner, outer], _) = carry_margins(
            [anchor.inner_mm, anchor.outer_mm],
            anchor.page_width_mm,
            width,
        );
        let ([top, bottom], _) = carry_margins(
            [anchor.top_mm, anchor.bottom_mm],
            anchor.page_height_mm,
            height,
        );
        self.trim_width_mm = width;
        self.trim_height_mm = height;
        self.margin_inner_mm = inner;
        self.margin_outer_mm = outer;
        self.margin_top_mm = top;
        self.margin_bottom_mm = bottom;
        Ok(())
    }

    /// The smallest page the current margins leave the text block floor on: `(width, height)`.
    pub fn page_floor_mm(&self) -> (f64, f64) {
        (
            self.margin_inner_mm + self.margin_outer_mm + TEXT_BLOCK_MIN_MM,
            self.margin_top_mm + self.margin_bottom_mm + TEXT_BLOCK_MIN_MM,
        )
    }

    /// For a Fit page, which axes keep margins below the anchored ones to leave the text block
    /// floor: `(horizontal, vertical)`. `None` when the page is fixed or has no anchor.
    pub fn margins_held_for_text(&self) -> Option<(bool, bool)> {
        let anchor = self
            .margin_anchor
            .filter(|_| self.page_size == PageSizeMode::FitSheet)?;
        let (_, horizontal) = carry_margins(
            [anchor.inner_mm, anchor.outer_mm],
            anchor.page_width_mm,
            self.trim_width_mm,
        );
        let (_, vertical) = carry_margins(
            [anchor.top_mm, anchor.bottom_mm],
            anchor.page_height_mm,
            self.trim_height_mm,
        );
        Some((horizontal, vertical))
    }

    /// The first pair of opposite margins that leaves less than the text block floor on the trim.
    pub fn margin_room(&self) -> Option<RoomShortfall> {
        self.margin_room_from(self.trim_width_mm, self.trim_height_mm)
    }

    /// [`Self::margin_room`], with the margins taken as set on a page `from_w` by `from_h` mm,
    /// so `fit_margins_mm` carries them to the trim the way a Fit page does.
    pub(crate) fn margin_room_from(&self, from_w: f64, from_h: f64) -> Option<RoomShortfall> {
        margin_shortfall([
            (
                MarginAxis::Horizontal,
                ["margin_inner_mm", "margin_outer_mm", "trim_width_mm"],
                [self.margin_inner_mm, self.margin_outer_mm],
                self.trim_width_mm,
                from_w,
            ),
            (
                MarginAxis::Vertical,
                ["margin_top_mm", "margin_bottom_mm", "trim_height_mm"],
                [self.margin_top_mm, self.margin_bottom_mm],
                self.trim_height_mm,
                from_h,
            ),
        ])
    }

    pub fn validate(
        &self,
        work_assets: Option<&AssetStore>,
        custom_assets: Option<&AssetStore>,
    ) -> Result<(), SpecError> {
        let check_assets = work_assets.is_some() || custom_assets.is_some();
        self.validate_with_asset_lookup(check_assets, |aid| {
            work_assets.is_some_and(|s| s.get(aid).is_some())
                || custom_assets.is_some_and(|s| s.get(aid).is_some())
        })
    }

    /// Validates all layout invariants using a caller-supplied asset-existence predicate (zero
    /// asset-byte cloning for staged dry-run validation).
    pub(crate) fn validate_with_asset_lookup(
        &self,
        check_assets: bool,
        asset_exists: impl Fn(&AssetId) -> bool,
    ) -> Result<(), SpecError> {
        let b = BOUNDS.layout;
        let mm = Some(RangeUnit::Mm);
        b.trim_width_mm
            .check("trim_width_mm", self.trim_width_mm, mm)?;
        b.trim_height_mm
            .check("trim_height_mm", self.trim_height_mm, mm)?;
        b.margin_inner_mm
            .check("margin_inner_mm", self.margin_inner_mm, mm)?;
        b.margin_outer_mm
            .check("margin_outer_mm", self.margin_outer_mm, mm)?;
        b.margin_top_mm
            .check("margin_top_mm", self.margin_top_mm, mm)?;
        b.margin_bottom_mm
            .check("margin_bottom_mm", self.margin_bottom_mm, mm)?;
        if let Some(room) = self.margin_room() {
            return Err(SpecError::Room(room));
        }
        if let Some(anchor) = &self.margin_anchor {
            anchor.validate()?;
        }
        b.font_size_pt
            .check("font_size_pt", self.font_size_pt, Some(RangeUnit::Pt))?;
        // Leading scales with the font: solid at minimum, four lines' worth at most.
        NumericBound {
            min: self.font_size_pt * b.leading_ratio.min,
            max: self.font_size_pt * b.leading_ratio.max,
            default: self.font_size_pt * b.leading_ratio.default,
        }
        .check("leading_pt", self.leading_pt, Some(RangeUnit::Pt))?;
        b.indent_em
            .check("indent_em", self.indent_em, Some(RangeUnit::Em))?;
        b.chapter_break_space_mm.check(
            "chapter_break_space_mm",
            self.chapter_break_space_mm,
            mm,
        )?;
        b.chapter_top_space_mm
            .check("chapter_top_space_mm", self.chapter_top_space_mm, mm)?;
        validate_text_field(&self.font_family, "font_family", 160)?;
        if let Some(ref heading_font) = self.chapter_heading_font {
            validate_text_field(heading_font, "chapter_heading_font", 160)?;
        }
        if let Some(ref mono) = self.monospace_font {
            validate_text_field(mono, "monospace_font", 160)?;
        }
        if let Some(lang) = self.language() {
            checked_language_tag(lang)?;
        }
        b.chapter_heading_ornament_height_mm.check(
            "chapter_heading_ornament_height_mm",
            self.chapter_heading_ornament_height_mm,
            mm,
        )?;
        b.chapter_heading_ornament_opacity.check(
            "chapter_heading_ornament_opacity",
            self.chapter_heading_ornament_opacity,
            None,
        )?;
        b.chapter_title_size_pt.check(
            "chapter_title_size_pt",
            self.chapter_title_size_pt,
            Some(RangeUnit::Pt),
        )?;
        b.chapter_title_tracking_em.check(
            "chapter_title_tracking_em",
            self.chapter_title_tracking_em,
            Some(RangeUnit::Em),
        )?;
        if let Some(ref color) = self.accent_color
            && normalize_hex_color(color).is_none()
        {
            return Err(SpecError::Settings(
                "accent_color must be a 6-digit hex color such as #8B2626".into(),
            ));
        }
        if let Some(ref label) = self.chapter_label_text {
            validate_text_field(label, "chapter_label_text", b.chapter_label_max_chars)?;
            if label.chars().any(char::is_control) {
                return Err(SpecError::Settings(
                    "chapter_label_text must not contain control characters".into(),
                ));
            }
        }
        b.opening_lead_in_words.check(
            "opening_lead_in_words",
            usize::from(self.opening_lead_in_words),
            None,
        )?;
        b.chapter_ornament_gap_mm.check(
            "chapter_ornament_gap_mm",
            self.chapter_ornament_gap_mm,
            mm,
        )?;
        b.chapter_after_space_mm.check(
            "chapter_after_space_mm",
            self.chapter_after_space_mm,
            mm,
        )?;
        b.running_head_size_pt.check(
            "running_head_size_pt",
            self.running_head_size_pt,
            Some(RangeUnit::Pt),
        )?;
        b.page_number_size_pt.check(
            "page_number_size_pt",
            self.page_number_size_pt,
            Some(RangeUnit::Pt),
        )?;
        b.page_number_first.check(
            "page_number_first",
            usize::from(self.page_number_first),
            None,
        )?;
        b.running_head_tracking_em.check(
            "running_head_tracking_em",
            self.running_head_tracking_em,
            Some(RangeUnit::Em),
        )?;
        validate_text_field(&self.scene_break_glyph, "scene_break_glyph", 64)?;
        b.scene_break_height_mm
            .check("scene_break_height_mm", self.scene_break_height_mm, mm)?;
        if let Some(ref end_t) = self.end_page_title {
            validate_text_field(end_t, "end_page_title", MAX_PAGE_TITLE_CHARS)?;
        }
        if let Some(ref end_sub) = self.end_page_subtitle {
            validate_text_field(end_sub, "end_page_subtitle", MAX_PAGE_SUBTITLE_CHARS)?;
        }
        if self.added_pages.len() > MAX_ADDED_PAGES {
            return Err(SpecError::Settings(format!(
                "added_pages exceeds maximum of {MAX_ADDED_PAGES} pages (got {})",
                self.added_pages.len()
            )));
        }
        let mut seen_added_ids = std::collections::HashSet::with_capacity(self.added_pages.len());
        for (idx, page) in self.added_pages.iter().enumerate() {
            page.validate(idx)?;
            if !seen_added_ids.insert(page.id.as_str()) {
                return Err(SpecError::Settings(format!(
                    "duplicate added_pages id '{}'",
                    page.id
                )));
            }
            if let Some(ref aid) = page.asset_id
                && check_assets
                && !asset_exists(aid)
            {
                return Err(SpecError::MissingAsset(format!(
                    "added_pages[{idx}].asset_id '{}' not found in project",
                    aid.0
                )));
            }
        }
        if let Some(ref aid) = self.chapter_heading_ornament_asset
            && check_assets
            && !asset_exists(aid)
        {
            return Err(SpecError::MissingAsset(format!(
                "chapter_heading_ornament_asset '{}' not found in project",
                aid.0
            )));
        }
        if let Some(ref aid) = self.scene_break_asset
            && check_assets
            && !asset_exists(aid)
        {
            return Err(SpecError::MissingAsset(format!(
                "scene_break_asset '{}' not found in project",
                aid.0
            )));
        }
        if let Some(ref aid) = self.title_page_asset
            && check_assets
            && !asset_exists(aid)
        {
            return Err(SpecError::MissingAsset(format!(
                "title_page_asset '{}' not found in project",
                aid.0
            )));
        }
        if let Some(ref aid) = self.end_page_asset
            && check_assets
            && !asset_exists(aid)
        {
            return Err(SpecError::MissingAsset(format!(
                "end_page_asset '{}' not found in project",
                aid.0
            )));
        }
        if check_assets {
            for (nid, aid) in &self.divider_page_assets {
                if !asset_exists(aid) {
                    return Err(SpecError::MissingAsset(format!(
                        "divider_page_assets[{}] asset '{}' not found in project",
                        nid.0, aid.0
                    )));
                }
            }
        }
        for (field, ornament) in [
            ("title_page_ornament", &self.title_page_ornament),
            ("divider_ornament", &self.divider_ornament),
            ("end_page_ornament", &self.end_page_ornament),
        ] {
            ornament.validate(field)?;
            if let Some(ref aid) = ornament.asset
                && check_assets
                && !asset_exists(aid)
            {
                return Err(SpecError::MissingAsset(format!(
                    "{field}.asset '{}' not found in project",
                    aid.0
                )));
            }
        }
        self.title_page_framing.validate("title_page_framing")?;
        self.end_page_framing.validate("end_page_framing")?;
        for (nid, framing) in &self.divider_page_framings {
            framing.validate(&format!("divider_page_framings[{}]", nid.0))?;
        }
        match &self.drop_cap {
            DropCapStyle::None => {}
            DropCapStyle::Typographic {
                font_family,
                lines,
                gap_mm,
            } => {
                if let Some(f) = font_family {
                    validate_text_field(f, "drop_cap.font_family", 160)?;
                }
                b.drop_cap_lines.check(
                    "drop_cap.lines",
                    *lines as usize,
                    Some(RangeUnit::Lines),
                )?;
                b.drop_cap_gap_mm.check("drop_cap.gap_mm", *gap_mm, mm)?;
            }
            DropCapStyle::WoodcutImages {
                assets_by_letter,
                lines,
                gap_mm,
            } => {
                b.drop_cap_lines.check(
                    "drop_cap.lines",
                    *lines as usize,
                    Some(RangeUnit::Lines),
                )?;
                b.drop_cap_gap_mm.check("drop_cap.gap_mm", *gap_mm, mm)?;
                if check_assets {
                    for (ch, aid) in assets_by_letter {
                        if !asset_exists(aid) {
                            return Err(SpecError::MissingAsset(format!(
                                "drop_cap woodcut asset '{}' for letter '{ch}' not found in project",
                                aid.0
                            )));
                        }
                    }
                }
            }
        }
        for (nid, ov) in &self.chapter_overrides {
            let ob = BOUNDS.chapter_override;
            ob.leading_delta_pt.check(
                &format!("chapter_overrides[{}].leading_delta_pt", nid.0),
                ov.leading_delta_pt,
                Some(RangeUnit::Pt),
            )?;
            ob.tracking_em.check(
                &format!("chapter_overrides[{}].tracking_em", nid.0),
                ov.tracking_em,
                Some(RangeUnit::Em),
            )?;
            if let Some(ref aid) = ov.drop_cap_asset
                && check_assets
                && !asset_exists(aid)
            {
                return Err(SpecError::MissingAsset(format!(
                    "chapter_overrides[{}].drop_cap_asset '{}' not found in project",
                    nid.0, aid.0
                )));
            }
        }
        Ok(())
    }
}

/// A custom ornament printed with a title: on every chapter heading, or with the words of the
/// title page, every divider page or the end page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TitleOrnament<'a> {
    /// The place it prints in, as diagnostics name it.
    pub(crate) role: ImageRole,
    pub(crate) asset: &'a AssetId,
    pub(crate) position: ChapterHeadingOrnamentPosition,
    /// Height of the box the artwork is contained in, within its bounds. The box is as wide as
    /// the text column.
    pub(crate) height_mm: f64,
    opacity: f64,
}

impl TitleOrnament<'_> {
    /// The strength the artwork is faded to. Only an ornament behind its title prints faded.
    pub(crate) fn fade(&self) -> Option<f64> {
        (self.position == ChapterHeadingOrnamentPosition::Behind && self.opacity < 0.999)
            .then_some(self.opacity)
    }
}

/// One axis of opposite margins: `(axis, [first, second, trim] field names, margins, trim, page
/// the margins were set on)`.
type MarginAxisRoom<'a> = (MarginAxis, [&'a str; 3], [f64; 2], f64, f64);

/// The first axis whose two opposite margins leave less than the text block floor on its trim.
fn margin_shortfall(axes: [MarginAxisRoom<'_>; 2]) -> Option<RoomShortfall> {
    axes.into_iter()
        .find_map(|(axis, fields, margins, trim, from)| {
            (margins[0] + margins[1] > trim - TEXT_BLOCK_MIN_MM).then(|| RoomShortfall::Margins {
                fields: fields.map(String::from).to_vec(),
                axis,
                margins_mm: margins,
                trim_mm: trim,
                min_trim_mm: margins[0] + margins[1] + TEXT_BLOCK_MIN_MM,
                fit_margins_mm: carry_margins(margins, from, trim).0,
            })
        })
}

/// Carries two opposite margins set on a page `from_mm` long to a page `to_mm` long: scaled with
/// the page and rounded to 0.1 mm, or kept exactly when the page is the same. When rounding
/// alone would leave less than the text block floor, the sides that rounded up round down
/// instead. When the scaled margins would leave less than it, both shrink in proportion and round
/// down to leave it; the flag reports that they were held back.
pub(crate) fn carry_margins(margins: [f64; 2], from_mm: f64, to_mm: f64) -> ([f64; 2], bool) {
    let ratio = if (to_mm - from_mm).abs() < 1e-9 {
        1.0
    } else {
        to_mm / from_mm
    };
    let scaled = margins.map(|m| m * ratio);
    let round_down = |m: f64| (m * 10.0 + 1e-9).floor() / 10.0;
    let room = (to_mm - TEXT_BLOCK_MIN_MM).max(0.0);
    if scaled[0] + scaled[1] <= room {
        let mut shown = if ratio == 1.0 {
            scaled
        } else {
            scaled.map(|m| (m * 10.0).round() / 10.0)
        };
        let mut most_rounded_up_first = [0, 1];
        most_rounded_up_first
            .sort_by(|&a, &b| (shown[b] - scaled[b]).total_cmp(&(shown[a] - scaled[a])));
        for side in most_rounded_up_first {
            if shown[0] + shown[1] <= room {
                break;
            }
            shown[side] = round_down(scaled[side]);
        }
        if shown[0] + shown[1] <= room {
            return (shown, false);
        }
    }
    let k = (room / (scaled[0] + scaled[1])).min(1.0);
    let mut held = scaled.map(|m| round_down(m * k));
    // Each step strictly lowers one margin or stops, so the loop ends on any input.
    while held[0] + held[1] > room {
        let wider = usize::from(held[1] > held[0]);
        let lower = ((held[wider] * 10.0).round() - 1.0).max(0.0) / 10.0;
        if lower >= held[wider] {
            break;
        }
        held[wider] = lower;
    }
    (held, true)
}

impl Default for LayoutSpec {
    fn default() -> Self {
        Self {
            trim_width_mm: TRIM_WIDTH_DEFAULT_MM,
            trim_height_mm: TRIM_HEIGHT_DEFAULT_MM,
            margin_inner_mm: MARGIN_INNER_DEFAULT_MM,
            margin_outer_mm: MARGIN_OUTER_DEFAULT_MM,
            margin_top_mm: MARGIN_TOP_DEFAULT_MM,
            margin_bottom_mm: MARGIN_BOTTOM_DEFAULT_MM,
            page_size: PageSizeMode::FitSheet,
            // A new book's margins are anchored on its page, as resolving would anchor them.
            margin_anchor: Some(MarginAnchor {
                inner_mm: MARGIN_INNER_DEFAULT_MM,
                outer_mm: MARGIN_OUTER_DEFAULT_MM,
                top_mm: MARGIN_TOP_DEFAULT_MM,
                bottom_mm: MARGIN_BOTTOM_DEFAULT_MM,
                page_width_mm: TRIM_WIDTH_DEFAULT_MM,
                page_height_mm: TRIM_HEIGHT_DEFAULT_MM,
            }),
            font_family: BUNDLED_DEFAULT_FONT.to_string(),
            font_size_pt: FONT_SIZE_DEFAULT_PT,
            leading_pt: LEADING_DEFAULT_PT,
            indent_em: INDENT_DEFAULT_EM,
            text_direction: TextDirection::Ltr,
            page_direction: PageDirection::Ltr,
            chapter_start: ChapterStart::Recto,
            chapter_break_space_mm: default_chapter_break_space(),
            chapter_top_space_mm: default_chapter_top_space(),
            chapter_heading_style: ChapterHeadingStyle::Centered,
            chapter_heading_font: None,
            monospace_font: None,
            language: None,
            chapter_title_size_pt: default_chapter_title_size_pt(),
            chapter_title_case: TextCase::AsWritten,
            chapter_title_tracking_em: default_chapter_title_tracking_em(),
            accent_color: None,
            accent_targets: AccentTargets::default(),
            chapter_label_mode: ChapterLabelMode::None,
            chapter_label_text: None,
            opening_lead_in: OpeningLeadIn::None,
            opening_lead_in_words: default_opening_lead_in_words(),
            opening_lead_in_style: OpeningLeadInStyle::SmallCaps,
            chapter_ornament_gap_mm: default_chapter_ornament_gap_mm(),
            chapter_after_space_mm: default_chapter_after_space_mm(),
            chapter_heading_ornament_asset: None,
            chapter_heading_ornament_position: ChapterHeadingOrnamentPosition::Below,
            chapter_heading_ornament_height_mm: default_chapter_heading_ornament_height_mm(),
            chapter_heading_ornament_opacity: 1.0,
            include_title_page: true,
            justify: true,
            hyphenate: true,
            widow_orphan_control: true,
            running_headers: true,
            page_number_position: PageNumberPosition::BottomCenter,
            page_number_size_pt: default_page_number_size_pt(),
            page_number_start: PageNumberStart::FirstPage,
            page_number_first: default_page_number_first(),
            running_head_size_pt: default_running_head_size_pt(),
            running_head_case: TextCase::AsWritten,
            running_head_italic: true,
            running_head_tracking_em: 0.0,
            running_head_recto: RunningHeadRecto::Chapter,
            scene_break_glyph: "* * *".to_string(),
            scene_break_asset: None,
            scene_break_height_mm: default_scene_break_height_mm(),
            title_page_asset: None,
            title_page_framing: PageArtworkFraming::default(),
            title_page_ornament: PageOrnamentSpec::title_page_default(),
            divider_page_assets: BTreeMap::new(),
            divider_page_framings: BTreeMap::new(),
            divider_ornament: PageOrnamentSpec::divider_default(),
            include_end_page: false,
            end_page_title: None,
            end_page_subtitle: None,
            end_page_asset: None,
            end_page_framing: PageArtworkFraming::default(),
            end_page_ornament: PageOrnamentSpec::end_page_default(),
            added_pages: Vec::new(),
            drop_cap: DropCapStyle::None,
            chapter_overrides: BTreeMap::new(),
            keep_with_next_blocks: BTreeMap::new(),
        }
    }
}
