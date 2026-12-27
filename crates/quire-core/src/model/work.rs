use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::warning_classify::StructuredWarning;

use super::PhysicalBook;
use super::language::{is_rtl_language, names_no_language, primary_lang_subtag};
use super::layout::{LayoutSpec, PageDirection, SourceWritingMode};

/// Maximum literary tree nesting depth permitted across all importers and `.quire` archives
/// (keeping JSON depth well below `serde_json`'s 128 recursion limit).
pub const MAX_TREE_DEPTH: usize = 16;

/// Stable identifier for a node in the literary hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(transparent, description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NodeId(pub u32);

/// Stable identifier for a binary asset (image, woodcut initial, ornament).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(transparent, description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetId(pub String);

/// Arc-backed immutable byte buffer for binary book assets, allowing O(1) cloning across
/// Typst compilation, preview windows, HTTP responses, and undo snapshots.
#[derive(Clone, PartialEq, Eq)]
pub struct SharedBytes(typst::foundations::Bytes);

impl Default for SharedBytes {
    fn default() -> Self {
        Self(typst::foundations::Bytes::new(&[] as &[u8]))
    }
}

impl SharedBytes {
    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self(typst::foundations::Bytes::new(bytes))
    }

    pub fn from_typst_bytes(bytes: typst::foundations::Bytes) -> Self {
        Self(bytes)
    }

    pub fn as_slice(&self) -> &[u8] {
        self.0.as_slice()
    }

    pub fn to_typst_bytes(&self) -> typst::foundations::Bytes {
        self.0.clone()
    }

    pub fn into_typst_bytes(self) -> typst::foundations::Bytes {
        self.0
    }
}

impl std::ops::Deref for SharedBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl std::fmt::Debug for SharedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedBytes").field(&self.0.len()).finish()
    }
}

impl From<Vec<u8>> for SharedBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from_vec(bytes)
    }
}

impl From<&[u8]> for SharedBytes {
    fn from(bytes: &[u8]) -> Self {
        Self::from_vec(bytes.to_vec())
    }
}

impl From<typst::foundations::Bytes> for SharedBytes {
    fn from(bytes: typst::foundations::Bytes) -> Self {
        Self::from_typst_bytes(bytes)
    }
}

impl PartialEq<Vec<u8>> for SharedBytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<SharedBytes> for Vec<u8> {
    fn eq(&self, other: &SharedBytes) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<[u8]> for SharedBytes {
    fn eq(&self, other: &[u8]) -> bool {
        self.as_slice() == other
    }
}

impl PartialEq<&[u8]> for SharedBytes {
    fn eq(&self, other: &&[u8]) -> bool {
        self.as_slice() == *other
    }
}

impl PartialEq<SharedBytes> for &[u8] {
    fn eq(&self, other: &SharedBytes) -> bool {
        *self == other.as_slice()
    }
}

impl<const N: usize> PartialEq<[u8; N]> for SharedBytes {
    fn eq(&self, other: &[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for SharedBytes {
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<SharedBytes> for [u8; N] {
    fn eq(&self, other: &SharedBytes) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<SharedBytes> for &[u8; N] {
    fn eq(&self, other: &SharedBytes) -> bool {
        self.as_slice() == other.as_slice()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub mime: String,
    #[serde(skip)]
    pub bytes: SharedBytes,
    #[serde(skip)]
    intrinsic_dims: OnceLock<Result<crate::images::ImageIntrinsicDims, String>>,
    #[serde(skip)]
    fast_hash: OnceLock<u64>,
}

impl Asset {
    pub fn new(mime: impl Into<String>, bytes: impl Into<SharedBytes>) -> Self {
        Self {
            mime: mime.into(),
            bytes: bytes.into(),
            intrinsic_dims: OnceLock::new(),
            fast_hash: OnceLock::new(),
        }
    }

    pub fn with_intrinsic_dims(
        mime: impl Into<String>,
        bytes: impl Into<SharedBytes>,
        dims: Result<crate::images::ImageIntrinsicDims, String>,
    ) -> Self {
        let mime = mime.into();
        let bytes = bytes.into();
        let cell = OnceLock::new();
        // Importers may supply header-only dimensions. A cache hit must never
        // let an oversized raster reach Typst without the same admission check.
        let _ = cell.set(dims.and_then(|dims| {
            dims.check_pixels().map_err(|e| e.to_string())?;
            if matches!(dims, crate::images::ImageIntrinsicDims::Svg { .. }) {
                crate::images::check_image_preview(&mime, &bytes).map_err(|e| e.to_string())?;
            }
            Ok(dims)
        }));
        Self {
            mime,
            bytes,
            intrinsic_dims: cell,
            fast_hash: OnceLock::new(),
        }
    }

    /// Replaces the raw bytes and clears any cached intrinsic dimensions and content hash.
    pub fn set_bytes(&mut self, bytes: impl Into<SharedBytes>) {
        self.bytes = bytes.into();
        self.intrinsic_dims = OnceLock::new();
        self.fast_hash = OnceLock::new();
    }

    /// Cached non-cryptographic content hash for session asset-processing caches.
    pub fn fast_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        *self.fast_hash.get_or_init(|| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            self.bytes.len().hash(&mut h);
            self.bytes.as_slice().hash(&mut h);
            h.finish()
        })
    }

    /// Returns cached intrinsic image dimensions (or decode error), decoding at most once.
    pub fn cached_intrinsic_dims(&self) -> Result<crate::images::ImageIntrinsicDims, &str> {
        match self
            .intrinsic_dims
            .get_or_init(|| crate::images::validate_image_intrinsic_dims(&self.mime, &self.bytes))
        {
            Ok(dims) => Ok(*dims),
            Err(err) => Err(err.as_str()),
        }
    }

    /// Returns whether intrinsic dimensions have already been computed and cached.
    pub fn has_cached_intrinsic_dims(&self) -> bool {
        self.intrinsic_dims.get().is_some()
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AssetStore {
    /// Artwork declared as the cover by the manuscript, independent of printed front matter.
    // Preserve an explicit null: only older work archives lack this field.
    #[serde(default)]
    pub cover: Option<AssetId>,
    pub items: BTreeMap<AssetId, Asset>,
}

impl AssetStore {
    /// Only old book assets need cover recovery. An explicit null must stay empty even if
    /// Replace Source retained a former cover's filename for an ordinary illustration.
    pub(crate) fn deserialize_work<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct SavedAssets {
            #[serde(default, deserialize_with = "super::deserialize_double_option")]
            cover: Option<Option<AssetId>>,
            items: BTreeMap<AssetId, Asset>,
        }
        let SavedAssets { cover, items } = SavedAssets::deserialize(d)?;
        let cover = cover.unwrap_or_else(|| {
            let mut matches = items.keys().filter(|id| {
                let Some((stem, _)) =
                    id.0.rsplit('/')
                        .next()
                        .and_then(|name| name.rsplit_once('.'))
                else {
                    return false;
                };
                matches!(
                    stem.to_ascii_lowercase().as_str(),
                    "cover" | "cover-image" | "cover_image" | "front-cover" | "frontcover"
                )
            });
            let one = matches.next()?;
            matches.next().is_none().then(|| one.clone())
        });
        Ok(Self { cover, items })
    }

    pub fn insert(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: impl Into<SharedBytes>,
    ) -> AssetId {
        let key = AssetId(id.into());
        let bytes = bytes.into();
        let mime = crate::images::sanitize_mime_type(&mime.into(), &bytes);
        self.items.insert(key.clone(), Asset::new(mime, bytes));
        key
    }

    pub fn insert_with_dims(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: impl Into<SharedBytes>,
        dims: Result<crate::images::ImageIntrinsicDims, String>,
    ) -> AssetId {
        let key = AssetId(id.into());
        let bytes = bytes.into();
        let mime = crate::images::sanitize_mime_type(&mime.into(), &bytes);
        self.items
            .insert(key.clone(), Asset::with_intrinsic_dims(mime, bytes, dims));
        key
    }

    pub fn get(&self, id: &AssetId) -> Option<&Asset> {
        self.items.get(id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.items.values().map(|a| a.bytes.len()).sum()
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct WorkMetadata {
    pub title: String,
    pub authors: Vec<String>,
    pub language: Option<String>,
    pub identifier: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    FrontMatter,
    Part,
    Volume,
    Book,
    Chapter,
    BackMatter,
}

impl NodeKind {
    const CONTAINERS: &[Self] = &[Self::Part, Self::Volume, Self::Book];

    pub(crate) fn is_container(self) -> bool {
        Self::CONTAINERS.contains(&self)
    }

    #[cfg(feature = "schemars")]
    pub fn container_schema(_gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "enum": Self::CONTAINERS })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// Kind of rich inline cue exposed on `ReadableBlock.plain_spans`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PlainSpanKind {
    Footnote,
    Ruby,
    LineBreak,
}

/// Exact span of a footnote, ruby annotation, or line break in `ReadableBlock.text`.
///
/// Offsets are UTF-16 code-unit indices into `ReadableBlock.text` (identical to Unicode scalar
/// indices for BMP text and matching JavaScript `String.slice` / `textarea.selectionStart`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PlainInlineSpan {
    pub kind: PlainSpanKind,
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub annotation: Option<String>,
}

/// Renders `inlines` using the exact `Inline::plain_text` formula while recording UTF-16 cue
/// spans for every `Footnote`, `Ruby`, and `LineBreak`.
pub fn collect_plain_inline_spans(inlines: &[Inline]) -> (String, Vec<PlainInlineSpan>) {
    fn walk(
        inlines: &[Inline],
        out: &mut String,
        utf16_pos: &mut usize,
        spans: &mut Vec<PlainInlineSpan>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                    out.push_str(s);
                    *utf16_pos += s.encode_utf16().count();
                }
                Inline::Ruby { base, annotation } => {
                    let start = *utf16_pos;
                    out.push_str(base);
                    *utf16_pos += base.encode_utf16().count();
                    let end = *utf16_pos;
                    spans.push(PlainInlineSpan {
                        kind: PlainSpanKind::Ruby,
                        start,
                        end,
                        annotation: Some(annotation.clone()),
                    });
                }
                Inline::Emphasis(children) | Inline::Strong(children) => {
                    walk(children, out, utf16_pos, spans);
                }
                Inline::Footnote(children) => {
                    let start = *utf16_pos;
                    out.push_str(" [");
                    *utf16_pos += 2;
                    walk(children, out, utf16_pos, spans);
                    out.push(']');
                    *utf16_pos += 1;
                    let end = *utf16_pos;
                    spans.push(PlainInlineSpan {
                        kind: PlainSpanKind::Footnote,
                        start,
                        end,
                        annotation: None,
                    });
                }
                Inline::LineBreak => {
                    let start = *utf16_pos;
                    out.push(' ');
                    *utf16_pos += 1;
                    spans.push(PlainInlineSpan {
                        kind: PlainSpanKind::LineBreak,
                        start,
                        end: *utf16_pos,
                        annotation: None,
                    });
                }
            }
        }
    }
    let mut out = String::new();
    let mut utf16_pos = 0usize;
    let mut spans = Vec::new();
    walk(inlines, &mut out, &mut utf16_pos, &mut spans);
    // Keep spans sorted by start offset (outer footnotes first if nested cues exist).
    spans.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
    (out, spans)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Inline {
    Text(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Superscript(String),
    Subscript(String),
    Ruby { base: String, annotation: String },
    Footnote(Vec<Inline>),
    LineBreak,
}

impl Inline {
    pub fn plain_text(&self, out: &mut String) {
        self.each_text(&mut |text| out.push_str(text));
    }

    /// Visits the pieces of the inline's plain text in order.
    fn each_text(&self, visit: &mut dyn FnMut(&str)) {
        match self {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => visit(s),
            Inline::Ruby { base, .. } => visit(base),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                for c in children {
                    c.each_text(visit);
                }
            }
            Inline::Footnote(children) => {
                visit(" [");
                for c in children {
                    c.each_text(visit);
                }
                visit("]");
            }
            Inline::LineBreak => visit(" "),
        }
    }
}

/// Numbering style for ordered lists (`<ol type="...">`, CSS `list-style-type`, OOXML `w:numFmt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderedListStyle {
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

impl OrderedListStyle {
    pub fn typst_numbering(self) -> &'static str {
        match self {
            Self::Decimal => "1.",
            Self::LowerAlpha => "a.",
            Self::UpperAlpha => "A.",
            Self::LowerRoman => "i.",
            Self::UpperRoman => "I.",
        }
    }

    pub fn html_type(self) -> &'static str {
        match self {
            Self::Decimal => "1",
            Self::LowerAlpha => "a",
            Self::UpperAlpha => "A",
            Self::LowerRoman => "i",
            Self::UpperRoman => "I",
        }
    }

    pub fn docx_num_fmt(self) -> &'static str {
        match self {
            Self::Decimal => "decimal",
            Self::LowerAlpha => "lowerLetter",
            Self::UpperAlpha => "upperLetter",
            Self::LowerRoman => "lowerRoman",
            Self::UpperRoman => "upperRoman",
        }
    }

    pub fn from_html_type(raw: &str) -> Option<Self> {
        match raw.trim() {
            "1" => Some(Self::Decimal),
            "a" => Some(Self::LowerAlpha),
            "A" => Some(Self::UpperAlpha),
            "i" => Some(Self::LowerRoman),
            "I" => Some(Self::UpperRoman),
            _ => None,
        }
    }

    pub fn from_css_list_style_type(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "decimal" | "decimal-leading-zero" => Some(Self::Decimal),
            "lower-alpha" | "lower-latin" => Some(Self::LowerAlpha),
            "upper-alpha" | "upper-latin" => Some(Self::UpperAlpha),
            "lower-roman" => Some(Self::LowerRoman),
            "upper-roman" => Some(Self::UpperRoman),
            _ => None,
        }
    }

    pub fn from_docx_num_fmt(raw: &str) -> Option<Self> {
        match raw.trim() {
            "decimal" | "decimalZero" | "ordinal" | "cardinalText" | "ordinalText" => {
                Some(Self::Decimal)
            }
            "lowerLetter" => Some(Self::LowerAlpha),
            "upperLetter" => Some(Self::UpperAlpha),
            "lowerRoman" => Some(Self::LowerRoman),
            "upperRoman" => Some(Self::UpperRoman),
            _ => None,
        }
    }

    pub fn format_marker(self, ordinal: u32) -> String {
        match self {
            Self::Decimal => format!("{ordinal}."),
            Self::LowerAlpha => format!("{}.", format_list_alpha(ordinal, false)),
            Self::UpperAlpha => format!("{}.", format_list_alpha(ordinal, true)),
            Self::LowerRoman => format!("{}.", format_list_roman(ordinal, false)),
            Self::UpperRoman => format!("{}.", format_list_roman(ordinal, true)),
        }
    }
}

fn format_list_alpha(mut n: u32, upper: bool) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let base = if upper { b'A' } else { b'a' };
    let mut chars = Vec::new();
    while n > 0 {
        let rem = ((n - 1) % 26) as u8;
        chars.push((base + rem) as char);
        n = (n - 1) / 26;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn format_list_roman(mut n: u32, upper: bool) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const TABLE: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(val, sym) in TABLE {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    if upper { out } else { out.to_ascii_lowercase() }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Block {
    #[serde(deserialize_with = "deserialize_paragraph")]
    Paragraph {
        content: Vec<Inline>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<TextAlign>,
    },
    Heading {
        level: u8,
        content: Vec<Inline>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<TextAlign>,
    },
    SceneBreak,
    BlockQuote(Vec<Block>),
    List {
        ordered: bool,
        items: Vec<Vec<Inline>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        list_style: Option<OrderedListStyle>,
    },
    Table {
        headers: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Image {
        asset_id: AssetId,
        alt: String,
        caption: Option<String>,
    },
    /// Text whose spaces and line breaks are significant (code listings). Lines are separated by
    /// `Inline::LineBreak`; a blank line is two consecutive breaks, with none leading or
    /// trailing. Spaces are stored as U+0020 exactly as in the source, tabs already expanded.
    Preformatted {
        content: Vec<Inline>,
        /// Source language hint (Markdown fence info string, EPUB `language-x` class), kept
        /// only so exports can round-trip it. Always passes `model::code_language_hint`, which
        /// loading applies.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "super::lines::deserialize_code_language"
        )]
        language: Option<String>,
    },
}

/// Reads a paragraph's `data` in either stored shape: `{ content, align }`, or the bare inline
/// array that archives saved before paragraph alignment existed (no alignment). Both shapes
/// stream through `deserialize_any`, so no buffered `Content` is added to `quire-wasm`.
fn deserialize_paragraph<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<(Vec<Inline>, Option<TextAlign>), D::Error> {
    use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
    use serde::de::{MapAccess, SeqAccess, Visitor};

    #[derive(Deserialize)]
    struct Fields {
        content: Vec<Inline>,
        #[serde(default)]
        align: Option<TextAlign>,
    }

    struct ParagraphVisitor;

    impl<'de> Visitor<'de> for ParagraphVisitor {
        type Value = (Vec<Inline>, Option<TextAlign>);

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a paragraph object or an array of inlines")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            Ok((Vec::deserialize(SeqAccessDeserializer::new(seq))?, None))
        }

        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            let fields = Fields::deserialize(MapAccessDeserializer::new(map))?;
            Ok((fields.content, fields.align))
        }
    }

    deserializer.deserialize_any(ParagraphVisitor)
}

/// Script-aware word count: counts whitespace-delimited tokens normally for spaced scripts,
/// and estimates word-equivalents for space-less scripts (~2 CJK ideographs/kana ≈ 1 word,
/// ~5 Thai/Lao/Khmer/Myanmar characters ≈ 1 word) so CJK/Thai counts and compile guardrails
/// stay proportional to real book length.
pub fn count_script_words(text: &str) -> usize {
    let mut counter = ScriptWordCounter::default();
    counter.push(text);
    counter.finish()
}

/// [`count_script_words`] over text that arrives in pieces. A word can run from one inline into
/// the next (`un<em>believ</em>able`), and a book report counts every paragraph, so the pieces
/// are read in place and never joined into one string.
#[derive(Default, Clone, Copy)]
pub struct ScriptWordCounter {
    words: usize,
    in_token: bool,
    cjk_chars: usize,
    sea_chars: usize,
    other_alnum: bool,
}

impl ScriptWordCounter {
    pub fn push(&mut self, text: &str) {
        if text.is_ascii() {
            for &b in text.as_bytes() {
                if (b as char).is_whitespace() {
                    if self.in_token {
                        self.end_token();
                    }
                    continue;
                }
                self.in_token = true;
                if !self.other_alnum && b.is_ascii_alphanumeric() {
                    self.other_alnum = true;
                }
            }
            return;
        }
        for ch in text.chars() {
            if ch.is_whitespace() {
                if self.in_token {
                    self.end_token();
                }
                continue;
            }
            self.in_token = true;
            if ch.is_ascii() {
                if !self.other_alnum && ch.is_ascii_alphanumeric() {
                    self.other_alnum = true;
                }
                continue;
            }
            match ch as u32 {
                0x3040..=0x30FF
                | 0x3400..=0x4DBF
                | 0x4E00..=0x9FFF
                | 0xF900..=0xFAFF
                | 0x20000..=0x2FA1F => self.cjk_chars += 1,
                0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF => self.sea_chars += 1,
                _ => self.other_alnum = self.other_alnum || ch.is_alphanumeric(),
            }
        }
    }

    fn end_token(&mut self) {
        if !self.in_token {
            return;
        }
        self.words += if self.cjk_chars > 0 || self.sea_chars > 0 {
            self.cjk_chars.div_ceil(2) + self.sea_chars.div_ceil(5) + usize::from(self.other_alnum)
        } else {
            1
        };
        *self = Self {
            words: self.words,
            ..Self::default()
        };
    }

    pub fn finish(mut self) -> usize {
        self.end_token();
        self.words
    }
}

/// [`count_script_words`] of the inlines' plain text.
pub fn count_inline_words(inlines: &[Inline]) -> usize {
    let mut counter = ScriptWordCounter::default();
    for inline in inlines {
        inline.each_text(&mut |text| counter.push(text));
    }
    counter.finish()
}

impl Block {
    pub fn paragraph(content: Vec<Inline>) -> Self {
        Self::Paragraph {
            content,
            align: None,
        }
    }

    pub fn aligned_paragraph(content: Vec<Inline>, align: Option<TextAlign>) -> Self {
        Self::Paragraph { content, align }
    }

    pub fn heading(level: u8, content: Vec<Inline>) -> Self {
        Self::Heading {
            level,
            content,
            align: None,
        }
    }

    pub fn list(ordered: bool, items: Vec<Vec<Inline>>) -> Self {
        Self::List {
            ordered,
            items,
            start: None,
            list_style: None,
        }
    }

    pub fn ordered_list(
        items: Vec<Vec<Inline>>,
        start: Option<u32>,
        list_style: Option<OrderedListStyle>,
    ) -> Self {
        Self::List {
            ordered: true,
            items,
            start: start.filter(|&n| n != 1),
            list_style: list_style.filter(|&s| s != OrderedListStyle::Decimal),
        }
    }

    /// Canonical plain-text item prefix used identically by `Block::plain_text`, `edit::replace`,
    /// and `edit::smarten` so UTF-16 edit offsets stay synchronized across ordered list styles.
    pub fn list_item_prefix(
        ordered: bool,
        start: Option<u32>,
        list_style: Option<OrderedListStyle>,
        idx: usize,
    ) -> String {
        if ordered {
            let ordinal = start.unwrap_or(1).saturating_add(idx as u32);
            let style = list_style.unwrap_or(OrderedListStyle::Decimal);
            format!("{} ", style.format_marker(ordinal))
        } else {
            "• ".to_string()
        }
    }

    pub fn align(&self) -> Option<TextAlign> {
        match self {
            Block::Paragraph { align, .. } | Block::Heading { align, .. } => *align,
            _ => None,
        }
    }

    pub fn plain_text(&self) -> String {
        let mut buf = String::new();
        match self {
            Block::Paragraph {
                content: inlines, ..
            }
            | Block::Heading {
                content: inlines, ..
            }
            | Block::Preformatted {
                content: inlines, ..
            } => {
                for i in inlines {
                    i.plain_text(&mut buf);
                }
            }
            Block::SceneBreak => buf.push_str("* * *"),
            Block::BlockQuote(blocks) => {
                for (idx, b) in blocks.iter().enumerate() {
                    if idx > 0 {
                        buf.push('\n');
                    }
                    buf.push_str(&b.plain_text());
                }
            }
            Block::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        buf.push('\n');
                    }
                    buf.push_str(&Self::list_item_prefix(*ordered, *start, *list_style, idx));
                    for i in item {
                        i.plain_text(&mut buf);
                    }
                }
            }
            Block::Table { headers, rows } => {
                let format_row = |cells: &[Vec<Inline>], dst: &mut String| {
                    for (ci, cell) in cells.iter().enumerate() {
                        if ci > 0 {
                            dst.push_str(" | ");
                        }
                        for i in cell {
                            i.plain_text(dst);
                        }
                    }
                };
                if !headers.is_empty() {
                    format_row(headers, &mut buf);
                    if !rows.is_empty() {
                        buf.push('\n');
                    }
                }
                for (ri, row) in rows.iter().enumerate() {
                    if ri > 0 {
                        buf.push('\n');
                    }
                    format_row(row, &mut buf);
                }
            }
            Block::Image {
                asset_id,
                alt,
                caption,
            } => {
                buf.push_str(&format_image_plain_text(asset_id, caption.as_deref(), alt));
            }
        }
        buf
    }

    pub fn word_count(&self) -> usize {
        match self {
            Block::Paragraph { content, .. }
            | Block::Heading { content, .. }
            | Block::Preformatted { content, .. } => count_inline_words(content),
            Block::SceneBreak => 0,
            Block::BlockQuote(blocks) => blocks.iter().map(Block::word_count).sum(),
            Block::List { items, .. } => items.iter().map(|item| count_inline_words(item)).sum(),
            // Two cells never share a word, so each one counts on its own.
            Block::Table { headers, rows } => headers
                .iter()
                .chain(rows.iter().flatten())
                .map(|cell| count_inline_words(cell))
                .sum(),
            Block::Image { caption, .. } => caption.as_deref().map(count_script_words).unwrap_or(0),
        }
    }

    /// Returns `true` if this block is an image or contains one nested inside a blockquote.
    pub fn contains_image(&self) -> bool {
        match self {
            Block::Image { .. } => true,
            Block::BlockQuote(inner) => inner.iter().any(Block::contains_image),
            _ => false,
        }
    }
}

/// Format-agnostic literary structure node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiteraryNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub blocks: Vec<Block>,
    pub children: Vec<LiteraryNode>,
}

impl LiteraryNode {
    /// A container's own prose and its children can belong to different physical books.
    pub(crate) fn own_word_count(&self) -> usize {
        self.blocks.iter().map(Block::word_count).sum()
    }

    /// Total for this literary subtree, including all its descendants.
    pub fn word_count(&self) -> usize {
        self.own_word_count()
            + self
                .children
                .iter()
                .map(LiteraryNode::word_count)
                .sum::<usize>()
    }

    /// Whether [`word_count`](Self::word_count) is under `limit`, reading no more text than that
    /// takes. The boilerplate rules ask it of every chapter, and nearly all answer "no" at once.
    pub(crate) fn has_fewer_words_than(&self, limit: usize) -> bool {
        fn count_up_to(node: &LiteraryNode, limit: usize, words: &mut usize) {
            for block in &node.blocks {
                if *words >= limit {
                    return;
                }
                *words += block.word_count();
            }
            for child in &node.children {
                if *words >= limit {
                    return;
                }
                count_up_to(child, limit, words);
            }
        }
        let mut words = 0;
        count_up_to(self, limit, &mut words);
        words < limit
    }
}

/// Origin literary format of a [`Work`]. Stored inside `Work` (not on top-level `.quire`
/// `ImportManifest`) so `SourceKind` stays binary (`epub` | `pdf`) on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Epub,
    Docx,
    Markdown,
    PlainText,
    Html,
    Combined,
}

/// Canonical, format-agnostic literary work produced by any `Importer`.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Work {
    pub metadata: WorkMetadata,
    pub tree: Vec<LiteraryNode>,
    #[serde(deserialize_with = "AssetStore::deserialize_work")]
    pub assets: AssetStore,
    /// Origin literary format (`epub`, `docx`, `markdown`, `plain_text`, `html`, `combined`).
    /// Unknown future variants deserialize leniently as `None` for forward `.quire` compatibility.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::lenient::deserialize_source_format"
    )]
    pub source_format: Option<SourceFormat>,
    /// Page progression direction declared in source metadata (e.g. EPUB OPF `<spine page-progression-direction>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_page_direction: Option<PageDirection>,
    /// Writing mode declared or detected in source chapters / stylesheets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_writing_mode: Option<SourceWritingMode>,
    /// Content language detected from chapter markup when OPF `dc:language` is missing or misdeclared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
    /// Non-fatal warnings recorded during source ingestion (encoding fallbacks, missing/remote
    /// images, DRM declarations, duplicate spine entries, etc.) so nothing is dropped silently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    /// Typed non-fatal warnings recorded during source ingestion.
    /// Unknown future `WarningDetail` or `WarningCode` variants deserialize leniently.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "super::lenient::deserialize_warnings"
    )]
    pub structured_import_warnings: Vec<StructuredWarning>,
    /// Monotonic high-water mark for newly allocated container/node IDs so ungrouped IDs are
    /// never reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_node_id: Option<u32>,
    /// Book illustration `AssetId`s explicitly replaced in Quire (single or batch Replace All),
    /// persisted in `.quire` archives so staged Replace Manuscript Source protects upgraded print
    /// artwork by default.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub replaced_asset_ids: BTreeSet<AssetId>,
    /// Original pre-replacement manuscript SHA-256 (lowercase hex) for book illustrations upgraded
    /// in Quire, enabling shift-proof Tier 1 content matching during Replace Manuscript Source
    /// even when Word/EPUB renumbers media filenames.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced_asset_source_hashes: BTreeMap<AssetId, String>,
    /// Observable record of how the importer normalized headings into `self.tree` (`DA-12`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "super::lenient::deserialize_structure_decision"
    )]
    pub structure_decision: Option<Box<crate::importer::StructureDecision>>,
}

/// How a language names a chapter by number: text set before and after the numeral, as in
/// `Chapter 3` (`"Chapter "`, `""`) or `第3章` (`"第"`, `"章"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterLabelWord {
    pub before: String,
    pub after: String,
}

impl ChapterLabelWord {
    /// A word typed by the author, printed before the numeral with one space.
    pub fn custom(word: &str) -> Self {
        Self {
            before: format!("{} ", word.trim()),
            after: String::new(),
        }
    }

    /// The word the book's language uses, or English when the language has no entry.
    pub fn for_language(lang: Option<&str>) -> Self {
        let (before, after) = chapter_word_parts(lang).unwrap_or(("Chapter ", ""));
        Self {
            before: before.into(),
            after: after.into(),
        }
    }

    /// The label for one numeral, such as `Chapter 3` or `第III章`.
    pub fn label(&self, numeral: &str) -> String {
        format!("{}{numeral}{}", self.before, self.after)
    }
}

/// Chapter numbering words by primary language subtag, shared by the chapter label line and the
/// fallback title of an untitled chapter. A language outside the table has no word.
const CHAPTER_WORDS: &[(&[&str], &str, &str)] = &[
    (&["", "en"], "Chapter ", ""),
    (&["pt", "es"], "Capítulo ", ""),
    (&["fr"], "Chapitre ", ""),
    (&["de"], "Kapitel ", ""),
    (&["it"], "Capitolo ", ""),
    (&["nl"], "Hoofdstuk ", ""),
    (&["ar"], "الفصل ", ""),
    (&["ru"], "Глава ", ""),
    (&["pl"], "Rozdział ", ""),
    (&["he"], "פרק ", ""),
    (&["ja", "zh"], "第", "章"),
    (&["ko"], "제", "장"),
];

/// Every `(before, after)` pair of [`CHAPTER_WORDS`], for recognizing a chapter label in any
/// supported language.
pub(crate) fn chapter_label_words() -> impl Iterator<Item = (&'static str, &'static str)> {
    CHAPTER_WORDS
        .iter()
        .map(|&(_, before, after)| (before, after))
}

fn chapter_word_parts(lang: Option<&str>) -> Option<(&'static str, &'static str)> {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    CHAPTER_WORDS
        .iter()
        .find(|(tags, _, _)| tags.contains(&primary.as_str()))
        .map(|&(_, before, after)| (before, after))
}

/// The fallback title of an untitled node that prints in no volume and so has no number: the
/// language's word for its kind alone (`Chapter`, `Part`, `章`).
fn unnumbered_untitled_label(lang: Option<&str>, kind: NodeKind) -> String {
    let numbered = localized_untitled_label(lang, kind, 1);
    let (before, after) = numbered.split_once('1').unwrap_or((&numbered, ""));
    match (before.trim(), after.trim()) {
        // A language with no word for the kind shows the bare number, so it borrows English.
        ("", "") => unnumbered_untitled_label(None, kind),
        (word, "") | (_, word) => word.to_string(),
    }
}

/// The number each chapter prints with: its 1-based place among the chapters that print, in
/// reading order and across every volume. A chapter that no volume holds (left out by the binder,
/// left out by default on import, or inside a left-out part) takes no number, so the printed
/// chapters always read 1..n with no gap. A part, volume, or book, and an untitled front or back
/// matter section, is numbered by the same rule within its own kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChapterNumbers {
    chapters: HashMap<NodeId, usize>,
    /// Parts, volumes, books, and untitled front or back matter. They print no chapter label.
    others: HashMap<NodeId, usize>,
}

impl ChapterNumbers {
    /// The number a chapter prints with. `None` for any other kind of node.
    pub fn get(&self, id: NodeId) -> Option<usize> {
        self.chapters.get(&id).copied()
    }

    /// The number in the fallback title of an untitled node of any kind.
    pub(crate) fn of_any_kind(&self, id: NodeId) -> Option<usize> {
        self.get(id).or_else(|| self.others.get(&id).copied())
    }
}

/// Derives a language-localized fallback display/typeset label for an untitled literary node
/// (`node.title.trim().is_empty()`) without mutating the canonical AST (`DA-12`).
pub fn localized_untitled_label(lang: Option<&str>, kind: NodeKind, ordinal: usize) -> String {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match kind {
        NodeKind::Part => match primary.as_str() {
            "pt" | "es" | "it" => format!("Parte {ordinal}"),
            "fr" => format!("Partie {ordinal}"),
            "de" => format!("Teil {ordinal}"),
            "nl" => format!("Deel {ordinal}"),
            "ja" | "zh" => format!("第{ordinal}部"),
            "ko" => format!("제{ordinal}부"),
            "" | "en" => format!("Part {ordinal}"),
            _ => ordinal.to_string(),
        },
        NodeKind::Volume => match primary.as_str() {
            "es" => format!("Volumen {ordinal}"),
            "de" => format!("Band {ordinal}"),
            "nl" => format!("Deel {ordinal}"),
            "ja" | "zh" => format!("第{ordinal}巻"),
            "ko" => format!("제{ordinal}권"),
            "" | "en" | "pt" | "fr" | "it" => {
                format!("Volume {ordinal}")
            }
            _ => ordinal.to_string(),
        },
        NodeKind::Book => match primary.as_str() {
            "pt" => format!("Livro {ordinal}"),
            "es" | "it" => format!("Libro {ordinal}"),
            "fr" => format!("Livre {ordinal}"),
            "de" => format!("Buch {ordinal}"),
            "nl" => format!("Boek {ordinal}"),
            "ja" | "zh" => format!("第{ordinal}書"),
            "ko" => format!("제{ordinal}권"),
            "" | "en" => format!("Book {ordinal}"),
            _ => ordinal.to_string(),
        },
        NodeKind::Chapter => match chapter_word_parts(lang) {
            Some((before, after)) => format!("{before}{ordinal}{after}"),
            None => ordinal.to_string(),
        },
        NodeKind::FrontMatter | NodeKind::BackMatter => match primary.as_str() {
            "pt" => format!("Seção {ordinal}"),
            "es" => format!("Sección {ordinal}"),
            "fr" => format!("Section {ordinal}"),
            "de" => format!("Abschnitt {ordinal}"),
            "it" => format!("Sezione {ordinal}"),
            "nl" => format!("Sectie {ordinal}"),
            "ja" | "zh" => format!("第{ordinal}節"),
            "ko" => format!("제{ordinal}절"),
            "" | "en" => format!("Section {ordinal}"),
            _ => ordinal.to_string(),
        },
    }
}

impl Work {
    /// Attaches drained import warnings onto `self`, keeping both typed
    /// `structured_import_warnings` and legacy `import_warnings` synchronized.
    pub fn attach_import_warnings(&mut self, log: crate::importer::budget::ImportWarningLog) {
        let structured = log.into_structured_vec();
        self.import_warnings = structured.iter().map(|w| w.message.clone()).collect();
        self.structured_import_warnings = structured;
    }
    /// Returns the effective language tag, preferring content-detected language when it overrides
    /// missing or misdeclared package metadata. A tag that names no language (`und`) counts as none.
    pub fn effective_language(&self) -> Option<&str> {
        [
            self.detected_language.as_deref(),
            self.metadata.language.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|lang| !names_no_language(lang))
    }

    /// Whether a new book of this work starts with right-to-left text and its spine on the right:
    /// the source runs its lines that way, or its language does. A side that the source names
    /// changes neither, so an importer reports one that differs
    /// ([`crate::importer::report_binding_conflict`]).
    pub fn starts_right_to_left(&self) -> bool {
        self.source_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || self.effective_language().is_some_and(is_rtl_language)
    }

    /// The language a volume is set in: the binder's override, else the manuscript's own.
    pub fn language_for<'a>(&'a self, layout: &'a LayoutSpec) -> Option<&'a str> {
        layout.language().or_else(|| self.effective_language())
    }

    /// The binder's language override for every node that prints under one. A node follows the
    /// first volume that holds it, and a container the first volume that holds one of its nodes.
    pub(crate) fn language_overrides<'v>(
        &self,
        volumes: &'v [PhysicalBook],
    ) -> HashMap<NodeId, &'v str> {
        if volumes.iter().all(|v| v.layout.language().is_none()) {
            return HashMap::new();
        }
        let node_map = self.node_map();
        let ancestors = self.ancestor_containers_map();
        let mut by_node: HashMap<NodeId, Option<&str>> = HashMap::new();
        for vol in volumes {
            let expanded = Self::expand_node_ids_with_map(&vol.node_ids, &node_map)
                .unwrap_or_else(|_| vol.node_ids.clone());
            for id in expanded {
                let containers = ancestors.get(&id).into_iter().flatten();
                for id in containers.map(|&(id, _)| id).chain([id]) {
                    by_node.entry(id).or_insert_with(|| vol.layout.language());
                }
            }
        }
        by_node
            .into_iter()
            .filter_map(|(id, lang)| Some((id, lang?)))
            .collect()
    }

    /// [`ChapterNumbers`] when `printed` holds the leaves that some volume prints. A chapter that
    /// holds other nodes prints when one of its leaves does.
    pub(crate) fn chapter_numbers(&self, printed: &HashSet<NodeId>) -> ChapterNumbers {
        fn mark(node: &LiteraryNode, printed: &HashSet<NodeId>, out: &mut HashSet<NodeId>) -> bool {
            let is_leaf = !node.blocks.is_empty() || node.children.is_empty();
            let mut prints = is_leaf && printed.contains(&node.id);
            for child in &node.children {
                prints |= mark(child, printed, out);
            }
            if prints {
                out.insert(node.id);
            }
            prints
        }
        #[derive(Default)]
        struct Counters {
            chapter: usize,
            part: usize,
            volume: usize,
            book: usize,
            matter: usize,
        }
        fn number(
            nodes: &[LiteraryNode],
            prints: &HashSet<NodeId>,
            counters: &mut Counters,
            out: &mut ChapterNumbers,
        ) {
            for node in nodes {
                let counter = match node.kind {
                    NodeKind::Chapter => Some(&mut counters.chapter),
                    NodeKind::Part => Some(&mut counters.part),
                    NodeKind::Volume => Some(&mut counters.volume),
                    NodeKind::Book => Some(&mut counters.book),
                    NodeKind::FrontMatter | NodeKind::BackMatter => {
                        node.title.trim().is_empty().then_some(&mut counters.matter)
                    }
                };
                if let Some(counter) = counter.filter(|_| prints.contains(&node.id)) {
                    *counter += 1;
                    match node.kind {
                        NodeKind::Chapter => &mut out.chapters,
                        _ => &mut out.others,
                    }
                    .insert(node.id, *counter);
                }
                number(&node.children, prints, counters, out);
            }
        }
        let mut prints = HashSet::new();
        for node in &self.tree {
            mark(node, printed, &mut prints);
        }
        let mut out = ChapterNumbers::default();
        number(&self.tree, &prints, &mut Counters::default(), &mut out);
        out
    }

    /// [`ChapterNumbers`] when every chapter of the manuscript prints: a work read on its own,
    /// outside any project's volumes.
    pub fn whole_work_chapter_numbers(&self) -> ChapterNumbers {
        let leaves = self
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .collect();
        self.chapter_numbers(&leaves)
    }

    /// [`ChapterNumbers`] for the chapters these volumes print. A chapter belongs to no volume
    /// exactly when it is left out, whether by the binder or by default on import, so the volumes
    /// are the one record of what prints. Before any volume exists the whole work counts.
    pub(crate) fn chapter_numbers_in(&self, volumes: &[PhysicalBook]) -> ChapterNumbers {
        if volumes.is_empty() {
            return self.whole_work_chapter_numbers();
        }
        let node_map = self.node_map();
        let printed = volumes
            .iter()
            .flat_map(|v| {
                Self::expand_node_ids_with_map(&v.node_ids, &node_map)
                    .unwrap_or_else(|_| v.node_ids.clone())
            })
            .collect();
        self.chapter_numbers(&printed)
    }

    /// Maps every node these volumes print to the index of the first volume that names it, with
    /// containers expanded to the nodes they print. A node missing from the map is left out.
    /// Archived IDs are unique but need not follow book order, so the first volume wins.
    pub(crate) fn owner_volume_indices(&self, volumes: &[PhysicalBook]) -> HashMap<NodeId, usize> {
        let node_map = self.node_map();
        let mut owners = HashMap::new();
        for (index, v) in volumes.iter().enumerate() {
            let expanded = Self::expand_node_ids_with_map(&v.node_ids, &node_map)
                .unwrap_or_else(|_| v.node_ids.clone());
            for id in expanded {
                owners.entry(id).or_insert(index);
            }
        }
        owners
    }

    /// Resolves display/typeset titles for every node in `self.tree` in a single `O(N)` pass.
    /// Titled nodes keep their exact `node.title`; untitled nodes (`node.title.trim().is_empty()`)
    /// receive sequential language-localized fallback labels (`"Chapter 1"`, `"Part 1"`, etc.),
    /// numbered as if every chapter of the manuscript prints.
    pub fn resolved_titles(&self) -> HashMap<NodeId, String> {
        let numbers = self.whole_work_chapter_numbers();
        self.titles_in(self.effective_language(), &HashMap::new(), &numbers)
    }

    /// [`Self::resolved_titles`] as one volume prints them, in that volume's language, numbered
    /// as `numbers` says.
    pub(crate) fn resolved_titles_for(
        &self,
        layout: &LayoutSpec,
        numbers: &ChapterNumbers,
    ) -> HashMap<NodeId, String> {
        self.titles_in(self.language_for(layout), &HashMap::new(), numbers)
    }

    /// [`Self::resolved_titles`] for the whole work as `volumes` print it, each node in the
    /// language of its volume.
    pub(crate) fn resolved_titles_across(
        &self,
        volumes: &[PhysicalBook],
    ) -> HashMap<NodeId, String> {
        self.titles_in(
            self.effective_language(),
            &self.language_overrides(volumes),
            &self.chapter_numbers_in(volumes),
        )
    }

    fn titles_in(
        &self,
        base: Option<&str>,
        overrides: &HashMap<NodeId, &str>,
        numbers: &ChapterNumbers,
    ) -> HashMap<NodeId, String> {
        fn walk(
            nodes: &[LiteraryNode],
            base: Option<&str>,
            overrides: &HashMap<NodeId, &str>,
            numbers: &ChapterNumbers,
            out: &mut HashMap<NodeId, String>,
        ) {
            for node in nodes {
                let resolved = if node.title.trim().is_empty() {
                    let lang = overrides.get(&node.id).copied().or(base);
                    match numbers.of_any_kind(node.id) {
                        Some(ordinal) => localized_untitled_label(lang, node.kind, ordinal),
                        None => unnumbered_untitled_label(lang, node.kind),
                    }
                } else {
                    node.title.clone()
                };
                out.insert(node.id, resolved);
                walk(&node.children, base, overrides, numbers, out);
            }
        }
        let mut out = HashMap::new();
        walk(&self.tree, base, overrides, numbers, &mut out);
        out
    }

    /// Resolves the display/typeset title for a single node (empty string if not found), with the
    /// fallback label of an untitled node in `lang`.
    pub(crate) fn resolved_node_title(
        &self,
        node_id: NodeId,
        lang: Option<&str>,
        numbers: &ChapterNumbers,
    ) -> String {
        if let Some(node) = self.find_node(node_id)
            && !node.title.trim().is_empty()
        {
            return node.title.clone();
        }
        self.titles_in(lang, &HashMap::new(), numbers)
            .remove(&node_id)
            .unwrap_or_default()
    }
}

/// Single-pass index mapping each node to its ancestor containers (with resolved titles)
/// alongside the set of container node IDs that own child nodes.
pub(crate) struct ResolvedContainerIndex<'a> {
    pub(crate) ancestors: HashMap<NodeId, Vec<(NodeId, &'a str)>>,
    pub(crate) containers: std::collections::HashSet<NodeId>,
}

impl Work {
    /// Builds a single-pass `O(N)` index mapping every `NodeId` to its ancestor container trail
    /// (with pre-resolved display/typeset titles, `DA-12`) and the set of container nodes.
    pub(crate) fn resolved_container_index<'a>(
        &self,
        resolved: &'a HashMap<NodeId, String>,
    ) -> ResolvedContainerIndex<'a> {
        fn walk<'a>(
            nodes: &[LiteraryNode],
            resolved: &'a HashMap<NodeId, String>,
            path: &mut Vec<(NodeId, &'a str)>,
            ancestors: &mut HashMap<NodeId, Vec<(NodeId, &'a str)>>,
            containers: &mut std::collections::HashSet<NodeId>,
        ) {
            for node in nodes {
                ancestors.entry(node.id).or_insert_with(|| path.clone());
                if !node.children.is_empty() {
                    containers.insert(node.id);
                    let title = resolved.get(&node.id).map(String::as_str).unwrap_or("");
                    path.push((node.id, title));
                    walk(&node.children, resolved, path, ancestors, containers);
                    path.pop();
                }
            }
        }
        let mut ancestors = HashMap::new();
        let mut containers = std::collections::HashSet::new();
        walk(
            &self.tree,
            resolved,
            &mut Vec::new(),
            &mut ancestors,
            &mut containers,
        );
        ResolvedContainerIndex {
            ancestors,
            containers,
        }
    }

    /// Builds a single-pass `O(N)` map from every `NodeId` to its ancestor container trail
    /// using pre-resolved display/typeset titles (`DA-12`).
    pub fn resolved_ancestor_containers_map<'a>(
        &self,
        resolved: &'a HashMap<NodeId, String>,
    ) -> HashMap<NodeId, Vec<(NodeId, &'a str)>> {
        self.resolved_container_index(resolved).ancestors
    }
    /// Flattens all content-bearing nodes in reading order.
    pub fn reading_order_nodes(&self) -> Vec<&LiteraryNode> {
        fn walk<'a>(nodes: &'a [LiteraryNode], out: &mut Vec<&'a LiteraryNode>) {
            for node in nodes {
                if !node.blocks.is_empty() || node.children.is_empty() {
                    out.push(node);
                }
                walk(&node.children, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.tree, &mut out);
        out
    }

    /// Whether any part, volume, or book groups the chapters.
    pub fn has_containers(&self) -> bool {
        fn any(nodes: &[LiteraryNode]) -> bool {
            nodes
                .iter()
                .any(|n| n.kind.is_container() || any(&n.children))
        }
        any(&self.tree)
    }

    pub fn chapter_nodes(&self) -> Vec<&LiteraryNode> {
        self.reading_order_nodes()
            .into_iter()
            .filter(|n| n.kind == NodeKind::Chapter)
            .collect()
    }

    /// Builds a flat `NodeId -> &LiteraryNode` lookup index in a single `O(N)` pass.
    pub fn node_map(&self) -> HashMap<NodeId, &LiteraryNode> {
        fn walk<'a>(nodes: &'a [LiteraryNode], out: &mut HashMap<NodeId, &'a LiteraryNode>) {
            for node in nodes {
                out.entry(node.id).or_insert(node);
                if !node.children.is_empty() {
                    walk(&node.children, out);
                }
            }
        }
        let mut out = HashMap::new();
        walk(&self.tree, &mut out);
        out
    }

    /// Resolves a canonical `occurrence_caption_overrides` key (`"{node_id}:{idx}"` or
    /// `"{node_id}:{outer}.{inner}"`) to the [`AssetId`] of the `Block::Image` at that path,
    /// returning `None` if the key is malformed or does not point to an image block.
    pub fn image_asset_at_occurrence_key_with_map<'a>(
        node_map: &HashMap<NodeId, &'a LiteraryNode>,
        key: &str,
    ) -> Option<&'a AssetId> {
        let (node_id, path) = super::layout::ImageSpec::parse_occurrence_key(key)?;
        let node = node_map.get(&node_id)?;
        let mut blocks: &[Block] = &node.blocks;
        for (depth, &idx) in path.iter().enumerate() {
            let block = blocks.get(idx)?;
            if depth + 1 == path.len() {
                return match block {
                    Block::Image { asset_id, .. } => Some(asset_id),
                    _ => None,
                };
            }
            match block {
                Block::BlockQuote(inner) => blocks = inner,
                _ => return None,
            }
        }
        None
    }

    /// Expands a list of `NodeId`s using a prebuilt `node_map` in `O(|expanded|)` time.
    ///
    /// Only pure empty containers (`blocks.is_empty() && !children.is_empty()`) expand into their
    /// constituent content-bearing descendants. Content-bearing nodes (`!blocks.is_empty() ||
    /// children.is_empty()`, including containers with direct intro prose) always resolve to
    /// themselves only so stored `PhysicalBook.node_ids` is never ambiguous or re-expanded when
    /// children are excluded or split into another volume.
    pub fn expand_node_ids_with_map(
        ids: &[NodeId],
        node_map: &HashMap<NodeId, &LiteraryNode>,
    ) -> Result<Vec<NodeId>, String> {
        fn collect_leaves(node: &LiteraryNode, out: &mut Vec<NodeId>) {
            if !node.blocks.is_empty() || node.children.is_empty() {
                out.push(node.id);
            }
            for child in &node.children {
                collect_leaves(child, out);
            }
        }
        let mut expanded = Vec::with_capacity(ids.len());
        for &id in ids {
            let node = node_map
                .get(&id)
                .copied()
                .ok_or_else(|| format!("unknown node_id {}", id.0))?;
            if node.blocks.is_empty() && !node.children.is_empty() {
                collect_leaves(node, &mut expanded);
            } else {
                expanded.push(node.id);
            }
        }
        Ok(expanded)
    }

    /// Expands a list of `NodeId`s (where pure empty `Volume`/`Part`/`Book` containers expand into
    /// their constituent content-bearing reading-order nodes and content-bearing nodes always
    /// resolve to themselves only), rejecting unknown IDs.
    pub fn expand_node_ids(&self, ids: &[NodeId]) -> Result<Vec<NodeId>, String> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if ids.len() == 1 {
            fn collect_leaves(node: &LiteraryNode, out: &mut Vec<NodeId>) {
                if !node.blocks.is_empty() || node.children.is_empty() {
                    out.push(node.id);
                }
                for child in &node.children {
                    collect_leaves(child, out);
                }
            }
            let node = self
                .find_node(ids[0])
                .ok_or_else(|| format!("unknown node_id {}", ids[0].0))?;
            let mut expanded = Vec::new();
            if node.blocks.is_empty() && !node.children.is_empty() {
                collect_leaves(node, &mut expanded);
            } else {
                expanded.push(node.id);
            }
            return Ok(expanded);
        }
        let node_map = self.node_map();
        Self::expand_node_ids_with_map(ids, &node_map)
    }

    /// Returns the default reading-order node IDs for a newly imported work:
    /// preserves real FrontMatter (Preface, Author's Note) and BackMatter (Glossary, Afterword, Index)
    /// while skipping only unmistakable non-content boilerplate wrappers (cover-only wrappers,
    /// source HTML TOC pages, scraper colophons, and pure Gutenberg license pages).
    pub fn default_book_node_ids(&self) -> Vec<NodeId> {
        let kept: Vec<NodeId> = self
            .reading_order_nodes()
            .into_iter()
            .filter(|n| !is_auto_excluded_boilerplate(n))
            .map(|n| n.id)
            .collect();
        if kept.is_empty() {
            self.reading_order_nodes()
                .into_iter()
                .map(|n| n.id)
                .collect()
        } else {
            kept
        }
    }

    pub fn find_node(&self, id: NodeId) -> Option<&LiteraryNode> {
        fn walk(nodes: &[LiteraryNode], id: NodeId) -> Option<&LiteraryNode> {
            for node in nodes {
                if node.id == id {
                    return Some(node);
                }
                if let Some(found) = walk(&node.children, id) {
                    return Some(found);
                }
            }
            None
        }
        walk(&self.tree, id)
    }

    pub fn find_node_mut(&mut self, id: NodeId) -> Option<&mut LiteraryNode> {
        fn walk(nodes: &mut [LiteraryNode], id: NodeId) -> Option<&mut LiteraryNode> {
            for node in nodes {
                if node.id == id {
                    return Some(node);
                }
                if let Some(found) = walk(&mut node.children, id) {
                    return Some(found);
                }
            }
            None
        }
        walk(&mut self.tree, id)
    }

    /// Returns the literary ancestor trail as `(NodeId, title)` pairs (e.g. `[(NodeId(42), "Book 1")]`).
    pub fn ancestor_containers(&self, target: NodeId) -> Vec<(NodeId, String)> {
        fn walk(nodes: &[LiteraryNode], target: NodeId, path: &mut Vec<(NodeId, String)>) -> bool {
            for node in nodes {
                if node.id == target {
                    return true;
                }
                if !node.children.is_empty() {
                    path.push((node.id, node.title.clone()));
                    if walk(&node.children, target, path) {
                        return true;
                    }
                    path.pop();
                }
            }
            false
        }
        let mut path = Vec::new();
        walk(&self.tree, target, &mut path);
        path
    }

    /// Builds a single-pass `O(N)` map from every `NodeId` to its ancestor container trail
    /// `(NodeId, &str)` (outermost first) without cloning titles.
    pub fn ancestor_containers_map(&self) -> HashMap<NodeId, Vec<(NodeId, &str)>> {
        fn walk<'a>(
            nodes: &'a [LiteraryNode],
            path: &mut Vec<(NodeId, &'a str)>,
            out: &mut HashMap<NodeId, Vec<(NodeId, &'a str)>>,
        ) {
            for node in nodes {
                out.entry(node.id).or_insert_with(|| path.clone());
                if !node.children.is_empty() {
                    path.push((node.id, node.title.as_str()));
                    walk(&node.children, path, out);
                    path.pop();
                }
            }
        }
        let mut out = HashMap::new();
        walk(&self.tree, &mut Vec::new(), &mut out);
        out
    }

    pub fn total_words(&self) -> usize {
        self.tree.iter().map(LiteraryNode::word_count).sum()
    }

    /// Each node's own word count, without its children. A report that shows counts for chapters,
    /// books and the whole work takes them all from this one reading of the text.
    pub(crate) fn own_word_counts(&self) -> HashMap<NodeId, usize> {
        fn walk(nodes: &[LiteraryNode], out: &mut HashMap<NodeId, usize>) {
            for node in nodes {
                out.insert(node.id, node.own_word_count());
                walk(&node.children, out);
            }
        }
        let mut out = HashMap::new();
        walk(&self.tree, &mut out);
        out
    }

    pub fn total_nodes(&self) -> usize {
        fn count(nodes: &[LiteraryNode]) -> usize {
            nodes.iter().map(|n| 1 + count(&n.children)).sum()
        }
        count(&self.tree)
    }

    /// Validates that `self.tree` does not exceed [`MAX_TREE_DEPTH`] nesting levels.
    pub fn validate_tree_depth(&self) -> Result<(), String> {
        fn check(nodes: &[LiteraryNode], depth: usize) -> Result<(), String> {
            for node in nodes {
                if depth > MAX_TREE_DEPTH {
                    return Err(format!(
                        "literary tree nesting exceeds maximum depth of {MAX_TREE_DEPTH}"
                    ));
                }
                if !node.children.is_empty() {
                    check(&node.children, depth + 1)?;
                }
            }
            Ok(())
        }
        check(&self.tree, 1)
    }

    /// Validates structural invariants of a literary work (`next_node_id` bounds, unique node IDs,
    /// and maximum tree nesting depth [`MAX_TREE_DEPTH`]).
    pub fn validate(&self) -> Result<(), String> {
        if let Some(next_id) = self.next_node_id
            && (next_id == 0 || next_id > u32::MAX - 1024)
        {
            return Err(format!(
                "work.next_node_id ({next_id}) must be between 1 and {}",
                u32::MAX - 1024
            ));
        }
        fn check_nodes(
            nodes: &[LiteraryNode],
            depth: usize,
            seen: &mut std::collections::HashSet<NodeId>,
        ) -> Result<(), String> {
            for node in nodes {
                if depth > MAX_TREE_DEPTH {
                    return Err(format!(
                        "literary tree nesting exceeds maximum depth of {MAX_TREE_DEPTH}"
                    ));
                }
                if !seen.insert(node.id) {
                    return Err(format!("duplicate node_id {} in work tree", node.id.0));
                }
                if !node.children.is_empty() {
                    check_nodes(&node.children, depth + 1, seen)?;
                }
            }
            Ok(())
        }
        let mut seen = std::collections::HashSet::new();
        check_nodes(&self.tree, 1, &mut seen)
    }
}

fn is_cover_title(title_low: &str) -> bool {
    let trimmed = title_low.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
    trimmed == "cover"
        || trimmed == "cover page"
        || trimmed == "title page"
        || trimmed.ends_with("-cover")
        || trimmed.ends_with("_cover")
}

/// Whether `title` names a half title or title page. Quire can print its own title page.
pub(crate) fn is_title_page_title(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "half title" | "title page"
    )
}

fn is_sparse_front_boilerplate(title_low: &str, sample: &str) -> bool {
    let trimmed = title_low.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
    is_cover_title(title_low)
        || trimmed.contains("copyright")
        || trimmed.contains("imprint")
        || trimmed.contains("isbn")
        || trimmed.contains("navigation")
        || trimmed == "nav"
        || trimmed == "landmarks"
        || trimmed.contains("wrapper")
        || trimmed.starts_with("untitled")
        || trimmed == "blank"
        || sample.contains("copyright")
        || sample.contains('©')
        || sample.contains("all rights reserved")
        || sample.contains("isbn")
        || sample.contains("published by")
}

/// Returns `true` ONLY for unmistakable non-story wrapper / colophon / license nodes
/// that should be omitted from default volumes (preserving real Preface, Dedication, Epigraph,
/// Author's Note, About This Book, Glossary, Index, Epilogue, Afterword, and illustrated
/// Frontispiece plates).
pub fn is_auto_excluded_boilerplate(node: &LiteraryNode) -> bool {
    auto_exclusion_reason(node).is_some()
}

/// Why a node is left out of default volumes, or `None` when it stays. The structure report
/// lists every node this names, so an exclusion never goes unexplained.
pub fn auto_exclusion_reason(node: &LiteraryNode) -> Option<&'static str> {
    let title_low = node.title.trim().to_ascii_lowercase();
    let mut sample = String::new();
    boilerplate_sample_into(node, &mut sample);
    auto_exclusion_reason_with_sample(node, &title_low, &sample)
}

pub(crate) fn auto_exclusion_reason_with_sample(
    node: &LiteraryNode,
    title_low: &str,
    sample: &str,
) -> Option<&'static str> {
    let has_images = node.blocks.iter().any(Block::contains_image);

    // Dedicated Project Gutenberg full license / header block (never exclude real image plates)
    if !has_images
        && (title_low.contains("gutenberg")
            || sample.contains("full project gutenberg")
            || sample.contains("project gutenberg license")
            || sample.contains("this ebook is for the use of anyone"))
    {
        return Some("Project Gutenberg boilerplate / license");
    }
    // Auxiliary click-to-zoom lightbox image wrapper pages (e.g. Gutenberg *.wrap-*.xhtml)
    if node.kind == NodeKind::BackMatter
        && node.has_fewer_words_than(4)
        && (title_low.starts_with("image wrapper:") || title_low.contains("gutenberg"))
    {
        return Some("Auxiliary lightbox image wrapper page (excluded from default volume)");
    }
    // Scraper colophon / information page
    if (title_low == "information" || title_low == "notes" || node.has_fewer_words_than(120))
        && (sample.contains("9kafe.com") || sample.contains("ebook from "))
    {
        return Some("E-book scraper colophon / notes");
    }
    // Source HTML table of contents (Quire generates a print TOC with exact page numbers)
    if matches!(
        title_low,
        "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
    ) {
        return Some(
            "Source HTML Table of Contents (Quire can generate a print TOC with exact page numbers)",
        );
    }
    // Pure cover wrapper, empty front-matter shell, or tiny non-illustrated navigation/copyright
    // shell (intentional short front matter like Dedication, Epigraph, or About This Book stays).
    if node.kind == NodeKind::FrontMatter
        && node.has_fewer_words_than(15)
        && (is_cover_title(title_low)
            || (!has_images
                && (node.has_fewer_words_than(1)
                    || is_sparse_front_boilerplate(title_low, sample))))
    {
        if is_title_page_title(title_low) {
            return Some(
                "Title page or half title from the source (Quire can print its own title page)",
            );
        }
        return Some("Sparse front-matter wrapper (e.g. cover image wrapper)");
    }
    if title_low.contains("transcriber") {
        return Some("Transcriber or scraper notes");
    }
    None
}

/// Writes the lowercased plain text of a node's first five blocks into `buf` (clearing it first),
/// avoiding intermediate `Vec<String>` and `.join()` allocations during whole-book scans.
pub(crate) fn boilerplate_sample_into(node: &LiteraryNode, buf: &mut String) {
    buf.clear();
    for (idx, block) in node.blocks.iter().take(5).enumerate() {
        if idx > 0 {
            buf.push(' ');
        }
        match block {
            Block::Paragraph { content, .. }
            | Block::Heading { content, .. }
            | Block::Preformatted { content, .. } => {
                for inline in content {
                    inline.plain_text(buf);
                }
            }
            _ => buf.push_str(&block.plain_text()),
        }
    }
    buf.make_ascii_lowercase();
}

pub(crate) fn format_image_plain_text(
    asset_id: &AssetId,
    caption: Option<&str>,
    alt: &str,
) -> String {
    let mut buf = format!("[Image: {}]", asset_id.0);
    if let Some(c) = caption {
        buf.push_str(": ");
        buf.push_str(c);
    } else if !alt.is_empty() {
        buf.push_str(" (alt: ");
        buf.push_str(alt);
        buf.push(')');
    }
    buf
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Caption<'a> {
    Text(&'a str),
    /// Short figure-caption paragraph directly following the image ("Fig. 3. …").
    Paired(&'a [Inline]),
}

impl Caption<'_> {
    pub fn plain_text(&self) -> String {
        match self {
            Caption::Text(s) => s.trim().to_string(),
            Caption::Paired(inlines) => {
                let mut buf = String::new();
                for i in *inlines {
                    i.plain_text(&mut buf);
                }
                buf.trim().to_string()
            }
        }
    }
}

/// Whether `s` contains at least one visible glyph (ignoring whitespace and zero-width /
/// invisible formatting controls such as soft hyphen `U+00AD`, CGJ `U+034F`, Arabic letter mark
/// `U+061C`, ZWSP/ZWJ/bidi marks `U+200B..=U+200F`, bidi embeddings/isolates, word joiner
/// `U+2060`, and BOM `U+FEFF`). Shared across the EPUB importer and Typst markup emitter.
pub fn has_visible_text(s: &str) -> bool {
    s.chars().any(|c| {
        !c.is_whitespace()
            && !matches!(
                c,
                '\u{00AD}'
                    | '\u{034F}'
                    | '\u{061C}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
    })
}

/// Whether `inlines` emits visible paragraph content. Shared between pagination estimation and
/// Typst paragraph emission so empty/whitespace-only paragraphs are skipped identically in both.
pub fn inlines_have_visible_content(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inl| match inl {
        Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => has_visible_text(t),
        Inline::LineBreak => false,
        Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
            inlines_have_visible_content(ch)
        }
        Inline::Ruby { base, annotation } => has_visible_text(base) || has_visible_text(annotation),
    })
}

/// Returns the source caption of the image block at `blocks[idx]`: its own non-blank `caption`,
/// else a following paragraph that `is_short_figure_caption` accepts. `None` for any other block.
pub fn image_source_caption(blocks: &[Block], idx: usize) -> Option<Caption<'_>> {
    blocks.get(idx)?.source_caption_with(blocks.get(idx + 1))
}

impl Block {
    pub(crate) fn source_caption_with<'a>(
        &'a self,
        next: Option<&'a Block>,
    ) -> Option<Caption<'a>> {
        let Block::Image { caption, .. } = self else {
            return None;
        };
        if let Some(c) = caption.as_deref().filter(|c| !c.trim().is_empty()) {
            return Some(Caption::Text(c));
        }
        match next {
            Some(
                next @ Block::Paragraph {
                    content: inlines, ..
                },
            ) if is_short_figure_caption(&next.plain_text()) => Some(Caption::Paired(inlines)),
            _ => None,
        }
    }
}

/// Whether lowercase ASCII `s` is a well-formed Roman numeral (`iv`, `xlii`), at most 15 letters.
pub(crate) fn is_roman_numeral(s: &str) -> bool {
    if s.is_empty() || s.len() > 15 {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    for &(prefix, max_rep) in &[
        (b"m".as_slice(), 3usize),
        (b"cm", 1),
        (b"d", 1),
        (b"cd", 1),
        (b"c", 3),
        (b"xc", 1),
        (b"l", 1),
        (b"xl", 1),
        (b"x", 3),
        (b"ix", 1),
        (b"v", 1),
        (b"iv", 1),
        (b"i", 3),
    ] {
        let mut count = 0;
        while count < max_rep && bytes[i..].starts_with(prefix) {
            i += prefix.len();
            count += 1;
        }
    }
    i == bytes.len()
}

fn is_letter_digit_label(core_low: &str) -> bool {
    let bytes = core_low.as_bytes();
    let letters = bytes.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if !(1..=2).contains(&letters) {
        return false;
    }
    let rest = &bytes[letters..];
    let after_sep = match rest.first() {
        Some(b'-' | b'.') => &rest[1..],
        _ => rest,
    };
    after_sep.first().is_some_and(u8::is_ascii_digit)
        && after_sep
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-')
}

fn is_roman_numeral_label(s: &str) -> bool {
    if is_roman_numeral(s) {
        return true;
    }
    // Allow a single-letter sub-plate suffix (`iia`, `ivb`) on a valid Roman numeral.
    s.len() >= 2
        && s.as_bytes().last().is_some_and(u8::is_ascii_alphabetic)
        && is_roman_numeral(&s[..s.len() - 1])
}

/// ASCII digit for an Arabic-Indic, Eastern Arabic-Indic, or fullwidth digit, and normalized
/// Arabic bare alef for hamza/madda forms so `الفصل ١`, `الفصل الأول`, `الفصل الاول`, and `第１章`
/// all match cleanly.
pub(crate) fn normalize_chapter_char(c: char) -> char {
    match c {
        '\u{0660}'..='\u{0669}' => char::from(b'0' + (u32::from(c) - 0x0660) as u8),
        '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (u32::from(c) - 0x06F0) as u8),
        '\u{FF10}'..='\u{FF19}' => char::from(b'0' + (u32::from(c) - 0xFF10) as u8),
        'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
        _ => c,
    }
}

fn normalize_fullwidth_digits(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ('\u{FF10}'..='\u{FF19}').contains(&ch) {
            let d = char::from_u32('0' as u32 + (ch as u32 - '\u{FF10}' as u32)).unwrap_or(ch);
            out.push(d);
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_ascii_or_fullwidth_digit(ch: char) -> bool {
    ch.is_ascii_digit() || ('\u{FF10}'..='\u{FF19}').contains(&ch)
}

fn closing_bracket(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '\u{FF08}' => Some('\u{FF09}'),
        '\u{FF3B}' => Some('\u{FF3D}'),
        '\u{3010}' => Some('\u{3011}'),
        _ => None,
    }
}

/// Whether `s` is one to eight CJK numeral characters (`十二`, `三百`).
pub(crate) fn is_cjk_numeral(s: &str) -> bool {
    let count = s.chars().count();
    (1..=8).contains(&count)
        && s.chars().all(|c| {
            matches!(
                c,
                '〇' | '零'
                    | '一'
                    | '二'
                    | '三'
                    | '四'
                    | '五'
                    | '六'
                    | '七'
                    | '八'
                    | '九'
                    | '十'
                    | '百'
                    | '千'
                    | '壱'
                    | '弐'
                    | '参'
            )
        })
}

fn is_english_unit_word(s: &str) -> bool {
    matches!(
        s,
        "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine"
    )
}

fn is_english_tens_word(s: &str) -> bool {
    matches!(
        s,
        "twenty" | "thirty" | "forty" | "fifty" | "sixty" | "seventy" | "eighty" | "ninety"
    )
}

/// Whether lowercase `low` spells a small number in English, German, French, Spanish, or
/// Portuguese (`twenty-one`, `zwölf`, `onze`).
pub(crate) fn is_word_numeral(low: &str) -> bool {
    if is_english_unit_word(low)
        || is_english_tens_word(low)
        || matches!(
            low,
            "ten"
                | "eleven"
                | "twelve"
                | "thirteen"
                | "fourteen"
                | "fifteen"
                | "sixteen"
                | "seventeen"
                | "eighteen"
                | "nineteen"
                | "eins"
                | "zwei"
                | "drei"
                | "vier"
                | "fünf"
                | "fuenf"
                | "sechs"
                | "sieben"
                | "acht"
                | "neun"
                | "zehn"
                | "elf"
                | "zwölf"
                | "zwoelf"
                | "un"
                | "une"
                | "deux"
                | "trois"
                | "quatre"
                | "cinq"
                | "sept"
                | "huit"
                | "neuf"
                | "dix"
                | "onze"
                | "douze"
                | "uno"
                | "una"
                | "dos"
                | "tres"
                | "cuatro"
                | "cinco"
                | "seis"
                | "siete"
                | "ocho"
                | "nueve"
                | "diez"
                | "once"
                | "doce"
                | "um"
                | "uma"
                | "dois"
                | "duas"
                | "três"
                | "quatro"
                | "sete"
                | "oito"
                | "nove"
                | "dez"
                | "doze"
        )
    {
        return true;
    }
    if let Some((tens, unit)) = low.split_once('-') {
        return is_english_tens_word(tens) && is_english_unit_word(unit);
    }
    false
}

fn split_label_token(stripped: &str) -> (&str, Option<char>, usize) {
    let mut core_end = stripped.len();
    let mut split_ch: Option<char> = None;
    for (idx, ch) in stripped.char_indices() {
        if matches!(
            ch,
            ':' | ';'
                | ','
                | '('
                | ')'
                | '['
                | ']'
                | '\u{2014}'
                | '\u{2015}'
                | '\u{FF1A}'
                | '\u{FF1B}'
                | '\u{FF0C}'
                | '\u{3001}'
                | '\u{3002}'
                | '\u{FF08}'
                | '\u{FF09}'
                | '\u{FF3B}'
                | '\u{FF3D}'
                | '\u{3010}'
                | '\u{3011}'
        ) {
            core_end = idx;
            split_ch = Some(ch);
            break;
        }
        if matches!(ch, '.' | '-' | '\u{FF0E}') {
            let after = &stripped[idx + ch.len_utf8()..];
            if !after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || is_ascii_or_fullwidth_digit(c))
            {
                core_end = idx;
                split_ch = Some(ch);
                break;
            }
        }
        if ch == '\u{2013}' {
            let after = &stripped[idx + ch.len_utf8()..];
            if !after
                .chars()
                .next()
                .is_some_and(is_ascii_or_fullwidth_digit)
            {
                core_end = idx;
                split_ch = Some(ch);
                break;
            }
        }
    }
    let core = stripped[..core_end].trim_end_matches(['.', '-', '\u{FF0E}', '\u{2013}']);
    (core, split_ch, core_end)
}

fn is_valid_numeral_core(
    core: &str,
    has_label_delim: bool,
    has_after_word: bool,
    allow_unlabeled_title: bool,
) -> bool {
    if core.is_empty() {
        return false;
    }
    let norm = normalize_fullwidth_digits(core);
    let core_low = norm.to_lowercase();
    if norm.as_bytes()[0].is_ascii_digit() {
        // A figure number has at most four digits before any sub-number. A longer run is a
        // postal code or a serial (`Ill. 60601`).
        core_low.bytes().take_while(u8::is_ascii_digit).count() <= 4
            && core_low.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '\u{2013}' | '\u{FF0E}')
            })
    } else if is_letter_digit_label(&core_low) || is_cjk_numeral(core) {
        true
    } else if norm.is_ascii() && is_roman_numeral_label(&core_low) {
        // ASCII only: `core_low` then has the byte length of `norm`, so the suffix slice below
        // is on a char boundary (the Kelvin sign lowercases to an ASCII `k`).
        let roman_part = if is_roman_numeral(&core_low) {
            norm.as_str()
        } else {
            &norm[..norm.len() - 1]
        };
        roman_part.bytes().all(|b| b.is_ascii_uppercase()) || has_label_delim || !has_after_word
    } else if is_word_numeral(&core_low) {
        core.chars().next().is_some_and(char::is_uppercase) || has_label_delim || !has_after_word
    } else if norm.len() == 1 && norm.as_bytes()[0].is_ascii_alphabetic() {
        norm.as_bytes()[0].is_ascii_uppercase() || has_label_delim || !has_after_word
    } else if allow_unlabeled_title {
        // `Fig.` / `Illus.` without a numeral still accept title-cased captions (`Illus. Frontispiece`)
        // while rejecting prose sentences (`Fig. shows the layout`).
        core.chars().next().is_some_and(char::is_uppercase)
    } else {
        false
    }
}

fn is_caption_delim_char(c: char) -> bool {
    matches!(
        c,
        ':' | '.'
            | '-'
            | '\u{2013}'
            | '\u{2014}'
            | '\u{2015}'
            | '\u{FF1A}'
            | '\u{FF0E}'
            | '\u{3002}'
            | '#'
    )
}

/// How strictly the text after a figure-label word must look like a figure number.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelRule {
    /// `Fig.` and `Illus.`: a numeral, a title-cased word in its place (`Illus. Frontispiece`),
    /// or nothing but a delimiter.
    NumeralOrTitle,
    /// Full label words and CJK prefixes: a numeral, or nothing but a delimiter.
    Numeral,
    /// Abbreviations that double as ordinary words (`Ill.`, `Pl.`): a numeral must follow, and
    /// a comma after it reads as an address or a citation (`Pl. 12, Paris`), not as a caption.
    StrictNumeral,
}

/// Language scope of the figure-label word, used to avoid cross-language false rejections on
/// proper names and short caption words (for example Spanish `"Ella"` or Portuguese `"Mas"`
/// after English `"Plate"`, French `"Et"` after neutral `"Fig."`, or French `"Il"` after Italian
/// `"Fig."`/`"Figura"`/`"Tav."`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelLang {
    Neutral,
    English,
    EnFr,
    German,
    French,
    Spanish,
    Portuguese,
    Italian,
    RomanceShared,
}

/// Capitalized words that open a sentence, not a caption title, scoped to the label word's
/// language group so name-initial captions (`Plate 12 Ella Fitzgerald`, `Fig. 4 Et in Arcadia
/// Ego`, `Plate 4 Mas d'Azil cave`, `Fig. 2 Il Duomo`) stay captions while prose in the label's
/// own language (`Planche 4 Il montre la presse.`, `Abbildung 2 Wir sehen...`) is rejected.
fn is_prose_opener(word: &str, lang: LabelLang) -> bool {
    let is_english = matches!(
        word,
        "I" | "I'm"
            | "I've"
            | "I'd"
            | "I'll"
            | "I\u{2019}m"
            | "I\u{2019}ve"
            | "I\u{2019}d"
            | "I\u{2019}ll"
            | "We"
            | "He"
            | "She"
            | "They"
            | "You"
            | "It"
            | "And"
            | "But"
            | "Or"
            | "Nor"
            | "Yet"
            | "So"
            | "However"
            | "Therefore"
            | "Thus"
            | "Then"
            | "While"
            | "When"
            | "Where"
            | "Because"
            | "Although"
            | "Though"
            | "Since"
            | "Unless"
            | "Until"
            | "If"
    );
    let is_german = matches!(
        word,
        "Ich"
            | "Wir"
            | "Er"
            | "Sie"
            | "Es"
            | "Aber"
            | "Und"
            | "Oder"
            | "Denn"
            | "Doch"
            | "Jedoch"
            | "Wenn"
            | "Weil"
            | "Obwohl"
            | "Dann"
    );
    let is_french = matches!(
        word,
        "Je" | "Nous"
            | "Vous"
            | "Il"
            | "Elle"
            | "Ils"
            | "Elles"
            | "Et"
            | "Ou"
            | "Donc"
            | "Si"
            | "Quand"
            | "Cependant"
    );
    let is_spanish = matches!(
        word,
        "Yo" | "Nosotros"
            | "\u{00C9}l"
            | "Ella"
            | "Ellos"
            | "Ellas"
            | "Pero"
            | "Aunque"
            | "Porque"
            | "Cuando"
            | "Se"
    );
    let is_portuguese = matches!(
        word,
        "Eu" | "N\u{00F3}s"
            | "Ele"
            | "Ela"
            | "Eles"
            | "Elas"
            | "Mas"
            | "Por\u{00E9}m"
            | "Quando"
            | "Embora"
            | "Se"
    );
    let is_italian = matches!(
        word,
        "Noi" | "Lui" | "Per\u{00F2}" | "Perch\u{00E9}" | "Mentre"
    );
    match lang {
        LabelLang::Neutral | LabelLang::English => is_english,
        LabelLang::EnFr => is_english || is_french,
        LabelLang::German => is_german,
        LabelLang::French => is_french,
        LabelLang::Spanish => is_spanish,
        LabelLang::Portuguese => is_portuguese,
        LabelLang::Italian => is_italian,
        LabelLang::RomanceShared => is_spanish || is_portuguese || is_italian,
    }
}

fn looks_like_figure_label(rest: &str, rule: LabelRule, lang: LabelLang) -> bool {
    let trimmed = rest.trim_start();
    let Some(first_ch) = trimmed.chars().next() else {
        return rule != LabelRule::StrictNumeral;
    };
    // Ellipsis (`..`, `...`, `. .`, `…`) after a label word is dialogue prose (`Fig. ... he muttered`),
    // never a structural caption delimiter.
    if trimmed.starts_with("..") || trimmed.starts_with(". .") || first_ch == '\u{2026}' {
        return false;
    }
    if is_caption_delim_char(first_ch) {
        return rule != LabelRule::StrictNumeral;
    }
    let mut parts = trimmed.split_whitespace();
    let Some(mut tok) = parts.next() else {
        return false;
    };
    let tok_low = tok.to_lowercase();
    if matches!(
        tok_low.as_str(),
        "no." | "no" | "nr." | "nr" | "n°" | "nº" | "n.°" | "n.º" | "núm." | "num." | "núm" | "num"
    ) {
        let Some(next) = parts.next() else {
            return false;
        };
        // Without its period the prefix is also a plain word (`Figure No One Knows`), so only
        // digits may follow it.
        if !tok_low.ends_with(['.', '°', 'º'])
            && !next.chars().next().is_some_and(is_ascii_or_fullwidth_digit)
        {
            return false;
        }
        tok = next;
    }
    let next_word = parts.next();

    let stripped = tok.trim_start_matches(['(', '[', '\u{FF08}', '\u{FF3B}', '\u{3010}']);
    if stripped.is_empty() {
        return false;
    }
    // Split at separator punctuation so glued forms like `IV.\u{2014}The`, `3(a):`, and `3（a）：`
    // yield the leading numeral/label (`IV`, `3`), while glued parentheticals are inspected below.
    let (core, split_ch, core_end) = split_label_token(stripped);
    if core.is_empty() {
        return false;
    }
    match split_ch {
        // Under strict abbreviations (`Est.`, `Lam.`, `Pl.`), a colon glued between two numbers is
        // a verse, time, or ratio (`Pl. 3:16`), whereas full/standard labels (`Fig. 3:2`,
        // `Plate 12:4`) can use `chapter:figure` numbering.
        Some(colon @ (':' | '\u{FF1A}'))
            if rule == LabelRule::StrictNumeral
                && stripped[core_end + colon.len_utf8()..]
                    .chars()
                    .next()
                    .is_some_and(is_ascii_or_fullwidth_digit) =>
        {
            return false;
        }
        Some(',' | ';' | '\u{FF0C}' | '\u{FF1B}' | '\u{3001}')
            if rule == LabelRule::StrictNumeral =>
        {
            return false;
        }
        _ => {}
    }
    // Commas and semicolons introduce parenthetical prose clauses ("Figure 7, however, shows..."),
    // not caption delimiters; parentheticals like "(above)" or glued "(a):" / "（a）：" are
    // inspected by what follows them so "Figure 3 (above) shows..." and "Figure 3(above) shows..."
    // are rejected while "Figure 3 (above)", "Figure 3 (above): ...", and "Figure 3(a): ..." pass.
    let mut after_label_word = next_word;
    let mut paren_had_delim = false;
    let glued_paren = split_ch
        .and_then(closing_bracket)
        .map(|_| &stripped[core_end..]);
    let paren_start = glued_paren.or_else(|| {
        after_label_word.filter(|w| w.chars().next().and_then(closing_bracket).is_some())
    });
    if let Some(w) = paren_start
        && let Some(close) = w.chars().next().and_then(closing_bracket)
    {
        let mut cur = w;
        let mut pending_next = if glued_paren.is_some() {
            after_label_word.take()
        } else {
            None
        };
        loop {
            if let Some(pos) = cur.find(close) {
                let tail = &cur[pos + close.len_utf8()..];
                if tail.chars().next().is_some_and(is_caption_delim_char) {
                    paren_had_delim = true;
                }
                after_label_word = pending_next.or_else(|| parts.next());
                break;
            }
            match pending_next.take().or_else(|| parts.next()) {
                Some(n) => cur = n,
                None => {
                    after_label_word = None;
                    break;
                }
            }
        }
    }
    let mut has_label_delim = split_ch.is_some_and(|c| {
        !matches!(
            c,
            ',' | ';'
                | '\u{FF0C}'
                | '\u{FF1B}'
                | '\u{3001}'
                | '('
                | '['
                | '\u{FF08}'
                | '\u{FF3B}'
                | '\u{3010}'
        )
    }) || paren_had_delim
        || tok.len() > stripped.len()
        || after_label_word.is_some_and(|w| w.chars().next().is_some_and(is_caption_delim_char));

    // Support paired plural labels such as "Plates I and II." or "Figs. 1 & 2: Press" while
    // still inspecting whatever follows the second label so "Figures 1 and 2 show..." rejects.
    if !has_label_delim
        && let Some(conj) = after_label_word
        && matches!(
            conj.to_ascii_lowercase().as_str(),
            "and" | "&" | "et" | "und" | "y" | "e"
        )
    {
        let mut lookahead = parts.clone();
        if let Some(second_tok) = lookahead.next() {
            let second_stripped =
                second_tok.trim_start_matches(['(', '[', '\u{FF08}', '\u{FF3B}', '\u{3010}']);
            let (second_core, second_split, _) = split_label_token(second_stripped);
            let after_second = lookahead.next();
            let second_delim = second_split.is_some_and(|c| {
                !matches!(
                    c,
                    ',' | ';'
                        | '\u{FF0C}'
                        | '\u{FF1B}'
                        | '\u{3001}'
                        | '('
                        | '['
                        | '\u{FF08}'
                        | '\u{FF3B}'
                        | '\u{3010}'
                )
            }) || second_tok.len() > second_stripped.len()
                || after_second
                    .is_some_and(|w| w.chars().next().is_some_and(is_caption_delim_char));
            if is_valid_numeral_core(second_core, second_delim, after_second.is_some(), false) {
                has_label_delim = second_delim;
                after_label_word = after_second;
            }
        }
    }

    if !is_valid_numeral_core(
        core,
        has_label_delim,
        after_label_word.is_some(),
        rule == LabelRule::NumeralOrTitle,
    ) {
        return false;
    }
    // Reject flowing prose like "Figure 8 knots are tied by sailors.",
    // "Fig. 3 shows the apparatus...", "Figure 7, however, shows...",
    // "Figure 3 (above) shows...", and "Figure 2 I have already described in the last chapter."
    // where no structural caption delimiter separates the label from a prose clause.
    if !has_label_delim && let Some(word) = after_label_word {
        if word.chars().next().is_some_and(char::is_lowercase) {
            return false;
        }
        if is_prose_opener(word.trim_end_matches([',', ';', ':', '.', '!', '?']), lang) {
            return false;
        }
    }
    true
}

/// Full figure-label words (singular and plural) in English, German, French, Spanish,
/// Portuguese, and Italian, mapped to their language group. Whitespace followed by a numeral
/// (or a standalone caption delimiter such as `Figure - The press`) must follow one to open a
/// caption.
fn figure_label_word_lang(word_low: &str) -> Option<LabelLang> {
    match word_low {
        "fig" | "figs" | "figure" | "figures" | "diagram" | "diagrams" | "illustration"
        | "illustrations" => Some(LabelLang::Neutral),
        "plate" | "plates" => Some(LabelLang::English),
        "abbildung" | "abbildungen" | "tafel" | "tafeln" | "figur" | "figuren" | "diagramm"
        | "diagramme" => Some(LabelLang::German),
        "planche" | "planches" | "schéma" | "schémas" | "schema" | "schemas" | "diagrammes" => {
            Some(LabelLang::French)
        }
        "lámina" | "láminas" | "lamina" | "laminas" | "ilustración" | "ilustraciones"
        | "ilustracion" => Some(LabelLang::Spanish),
        "ilustração" | "ilustrações" | "ilustracao" | "ilustracoes" | "prancha" | "pranchas" => {
            Some(LabelLang::Portuguese)
        }
        "tavola" | "tavole" | "illustrazione" | "illustrazioni" => Some(LabelLang::Italian),
        "figura" | "figuras" | "estampa" | "estampas" | "diagrama" | "diagramas" | "gráfico"
        | "gráficos" | "grafico" | "graficos" => Some(LabelLang::RomanceShared),
        _ => None,
    }
}

pub fn is_short_figure_caption(plain: &str) -> bool {
    let trimmed = plain.trim();
    if trimmed.is_empty() || count_script_words(trimmed) > 35 {
        return false;
    }
    // CJK figure prefixes do not require whitespace before the numeral or full-width parenthesis
    // (e.g. `図1. 活版印刷機`, `図（一）：製本`, `挿絵 2`).
    for cjk_prefix in ["図版", "挿絵", "插图", "插圖", "図", "图", "圖"] {
        if let Some(rest) = trimmed.strip_prefix(cjk_prefix) {
            return looks_like_figure_label(rest, LabelRule::Numeral, LabelLang::Neutral);
        }
    }

    let word_end = trimmed
        .char_indices()
        .find(|&(_, c)| !c.is_alphabetic())
        .map_or(trimmed.len(), |(idx, _)| idx);
    if word_end == 0 || word_end >= trimmed.len() {
        return false;
    }
    let word_low = trimmed[..word_end].to_lowercase();
    let rest = &trimmed[word_end..];
    let Some(delim) = rest.chars().next() else {
        return false;
    };
    if delim == '.' {
        // Reject ellipsis directly attached to a word (`Fig... he muttered`).
        if rest.starts_with("..") {
            return false;
        }
        // `Fig.` and `Illus.` also open captions with no numeral (`Illus. Frontispiece`). The
        // other abbreviations double as ordinary words (`Ill.`, `Pl.`), so a numeral must
        // follow them. `Est.`, `Lam.`, and `Il.` are not label abbreviations at all: before a
        // number they are far more often "established", Lamentations, or a pronoun.
        let (rule, lang) = match word_low.as_str() {
            "fig" | "figs" | "illus" => (LabelRule::NumeralOrTitle, LabelLang::Neutral),
            "ill" => (LabelRule::StrictNumeral, LabelLang::Neutral),
            "pl" | "pls" => (LabelRule::StrictNumeral, LabelLang::EnFr),
            "abb" | "taf" => (LabelRule::StrictNumeral, LabelLang::German),
            "lám" => (LabelRule::StrictNumeral, LabelLang::Spanish),
            "tav" => (LabelRule::StrictNumeral, LabelLang::Italian),
            "ilust" => (LabelRule::StrictNumeral, LabelLang::RomanceShared),
            _ => return false,
        };
        return looks_like_figure_label(&rest[1..], rule, lang);
    }
    if delim.is_whitespace()
        && let Some(lang) = figure_label_word_lang(&word_low)
    {
        return looks_like_figure_label(&rest[delim.len_utf8()..], LabelRule::Numeral, lang);
    }
    false
}
