use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::warning_classify::{
    ImportSplitRule, StructuredWarning, TypstFontSkipReason, WarningCode, WarningDetail,
};

use super::layout::{PageDirection, SourceWritingMode};

/// Maximum literary tree nesting depth permitted across all importers and `.quire` archives
/// (`W4E-05`, keeping JSON depth well below `serde_json`'s 128 recursion limit).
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub mime: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
    #[serde(skip)]
    intrinsic_dims: OnceLock<Result<crate::images::ImageIntrinsicDims, String>>,
}

impl Asset {
    pub fn new(mime: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            mime: mime.into(),
            bytes,
            intrinsic_dims: OnceLock::new(),
        }
    }

    pub fn with_intrinsic_dims(
        mime: impl Into<String>,
        bytes: Vec<u8>,
        dims: Result<crate::images::ImageIntrinsicDims, String>,
    ) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(dims);
        Self {
            mime: mime.into(),
            bytes,
            intrinsic_dims: cell,
        }
    }

    /// Replaces the raw bytes and clears any cached intrinsic dimensions.
    pub fn set_bytes(&mut self, bytes: Vec<u8>) {
        self.bytes = bytes;
        self.intrinsic_dims = OnceLock::new();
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
    pub items: BTreeMap<AssetId, Asset>,
}

impl AssetStore {
    pub fn insert(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
    ) -> AssetId {
        let key = AssetId(id.into());
        let mime = crate::images::sanitize_mime_type(&mime.into(), &bytes);
        self.items.insert(key.clone(), Asset::new(mime, bytes));
        key
    }

    pub fn insert_with_dims(
        &mut self,
        id: impl Into<String>,
        mime: impl Into<String>,
        bytes: Vec<u8>,
        dims: Result<crate::images::ImageIntrinsicDims, String>,
    ) -> AssetId {
        let key = AssetId(id.into());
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

/// Returns `true` when a BCP-47 language tag's primary subtag is a right-to-left script language.
pub fn is_rtl_language(lang: &str) -> bool {
    let primary = primary_lang_subtag(lang);
    matches!(
        primary.as_str(),
        "ar" | "ara"
            | "he"
            | "heb"
            | "iw"
            | "fa"
            | "fas"
            | "per"
            | "ur"
            | "urd"
            | "yi"
            | "yid"
            | "ji"
            | "ps"
            | "pus"
            | "sd"
            | "snd"
            | "ug"
            | "uig"
            | "ckb"
            | "dv"
            | "div"
            | "syr"
    )
}

/// Returns `true` for Japanese and Chinese, where books are traditionally vertical/right-bound
/// or horizontal/left-bound depending on edition.
pub fn is_cjk_traditionally_vertical_language(lang: &str) -> bool {
    let primary = primary_lang_subtag(lang);
    matches!(primary.as_str(), "ja" | "jpn" | "zh" | "zho" | "chi")
}

/// Extracts the lowercased primary language subtag from a BCP-47 tag (e.g. `"zh-TW"` -> `"zh"`).
pub fn primary_lang_subtag(lang: &str) -> String {
    lang.trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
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

/// Kind of rich inline cue exposed on `ReadableBlock.plain_spans` (`ED-7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PlainSpanKind {
    Footnote,
    Ruby,
    LineBreak,
}

/// Exact span of a footnote, ruby annotation, or line break in `ReadableBlock.text` (`ED-7`).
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
/// spans for every `Footnote`, `Ruby`, and `LineBreak` (`ED-7`).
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
        match self {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => out.push_str(s),
            Inline::Ruby { base, .. } => out.push_str(base),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                for c in children {
                    c.plain_text(out);
                }
            }
            Inline::Footnote(children) => {
                out.push_str(" [");
                for c in children {
                    c.plain_text(out);
                }
                out.push(']');
            }
            Inline::LineBreak => out.push(' '),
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
}

/// Script-aware word count: counts whitespace-delimited tokens normally for spaced scripts,
/// and estimates word-equivalents for space-less scripts (~2 CJK ideographs/kana ≈ 1 word,
/// ~5 Thai/Lao/Khmer/Myanmar characters ≈ 1 word) so CJK/Thai counts and compile guardrails
/// stay proportional to real book length.
pub fn count_script_words(text: &str) -> usize {
    let mut words = 0usize;
    for tok in text.split_whitespace() {
        let mut cjk_chars = 0usize;
        let mut sea_chars = 0usize;
        let mut other_alnum = false;
        for ch in tok.chars() {
            let cp = ch as u32;
            if matches!(
                cp,
                0x3040..=0x30FF
                    | 0x3400..=0x4DBF
                    | 0x4E00..=0x9FFF
                    | 0xF900..=0xFAFF
                    | 0x20000..=0x2FA1F
            ) {
                cjk_chars += 1;
            } else if matches!(
                cp,
                0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF
            ) {
                sea_chars += 1;
            } else if ch.is_alphanumeric() {
                other_alnum = true;
            }
        }
        if cjk_chars > 0 || sea_chars > 0 {
            words += cjk_chars.div_ceil(2) + sea_chars.div_ceil(5) + usize::from(other_alnum);
        } else {
            words += 1;
        }
    }
    words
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
            Block::Paragraph {
                content: inlines, ..
            }
            | Block::Heading {
                content: inlines, ..
            } => {
                let mut buf = String::new();
                for i in inlines {
                    i.plain_text(&mut buf);
                }
                count_script_words(&buf)
            }
            Block::SceneBreak => 0,
            Block::BlockQuote(blocks) => blocks.iter().map(Block::word_count).sum(),
            Block::List { items, .. } => items
                .iter()
                .map(|item| {
                    let mut buf = String::new();
                    for i in item {
                        i.plain_text(&mut buf);
                    }
                    count_script_words(&buf)
                })
                .sum(),
            Block::Table { headers, rows } => {
                let count_cells = |cells: &[Vec<Inline>]| -> usize {
                    let mut buf = String::new();
                    for cell in cells {
                        for i in cell {
                            i.plain_text(&mut buf);
                        }
                        buf.push(' ');
                    }
                    count_script_words(&buf)
                };
                count_cells(headers) + rows.iter().map(|r| count_cells(r)).sum::<usize>()
            }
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
    pub fn word_count(&self) -> usize {
        let own: usize = self.blocks.iter().map(Block::word_count).sum();
        let nested: usize = self.children.iter().map(LiteraryNode::word_count).sum();
        own + nested
    }
}

/// Origin literary format of a [`Work`]. Stored inside `Work` (not on top-level `.quire`
/// `ImportManifest`) so `SourceKind` stays binary (`epub` | `pdf`) on the wire (`OD-7`).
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

fn skip_seq<'de, A: serde::de::SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
    Ok(())
}

fn skip_map<'de, A: serde::de::MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map
        .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
        .is_some()
    {}
    Ok(())
}

fn deserialize_lenient_structure_decision<'de, D>(
    deserializer: D,
) -> Result<Option<Box<crate::importer::StructureDecision>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use crate::importer::{PreambleDecision, StructureDecision, StructurePolicy};

    struct LenientOptU8(Option<u8>);
    impl<'de> Deserialize<'de> for LenientOptU8 {
        fn deserialize<D2: serde::Deserializer<'de>>(d: D2) -> Result<Self, D2::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = LenientOptU8;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("an optional u8")
                }
                fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(u8::try_from(v).ok()))
                }
                fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(u8::try_from(v).ok()))
                }
                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(None))
                }
                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(None))
                }
                fn visit_some<D3: serde::Deserializer<'de>>(
                    self,
                    d: D3,
                ) -> Result<Self::Value, D3::Error> {
                    d.deserialize_any(self)
                }
                fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(None))
                }
                fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(None))
                }
                fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                    Ok(LenientOptU8(None))
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    seq: A,
                ) -> Result<Self::Value, A::Error> {
                    skip_seq(seq)?;
                    Ok(LenientOptU8(None))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    map: A,
                ) -> Result<Self::Value, A::Error> {
                    skip_map(map)?;
                    Ok(LenientOptU8(None))
                }
            }
            d.deserialize_any(V)
        }
    }

    struct LenientHeadingCounts(Option<[usize; 6]>);
    impl<'de> Deserialize<'de> for LenientHeadingCounts {
        fn deserialize<D2: serde::Deserializer<'de>>(d: D2) -> Result<Self, D2::Error> {
            struct V;
            impl<'de> serde::de::Visitor<'de> for V {
                type Value = LenientHeadingCounts;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("6 heading counts")
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut out = [0usize; 6];
                    let mut idx = 0usize;
                    let mut ok = true;
                    while let Some(v) = seq.next_element::<LenientOptUsize>()? {
                        if idx < 6 {
                            match v.0 {
                                Some(n) => out[idx] = n,
                                None => ok = false,
                            }
                        }
                        idx += 1;
                    }
                    Ok(LenientHeadingCounts((ok && idx == 6).then_some(out)))
                }
                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_none<E>(self) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                    Ok(LenientHeadingCounts(None))
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    map: A,
                ) -> Result<Self::Value, A::Error> {
                    skip_map(map)?;
                    Ok(LenientHeadingCounts(None))
                }
            }
            d.deserialize_any(V)
        }
    }

    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Option<Box<StructureDecision>>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an optional StructureDecision")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut policy: Option<StructurePolicy> = None;
            let mut split_rule: Option<ImportSplitRule> = None;
            let mut part_level: Option<u8> = None;
            let mut chapter_level: Option<u8> = None;
            let mut heading_counts: Option<[usize; 6]> = None;
            let mut part_count: Option<usize> = None;
            let mut chapter_count: Option<usize> = None;
            let mut untitled_chapters: Option<usize> = None;
            let mut untitled_parts: Option<usize> = None;
            let mut dropped_empty_subheadings: Option<usize> = None;
            let mut dropped_empty_sections: usize = 0;
            let mut preamble: Option<PreambleDecision> = Some(PreambleDecision::None);

            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    "policy" => {
                        policy = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                            StructurePolicy::deserialize(serde::de::value::StrDeserializer::<
                                serde::de::value::Error,
                            >::new(&s))
                            .ok()
                        });
                    }
                    "split_rule" => {
                        split_rule = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                            ImportSplitRule::deserialize(serde::de::value::StrDeserializer::<
                                serde::de::value::Error,
                            >::new(&s))
                            .ok()
                        });
                    }
                    "part_level" => part_level = map.next_value::<LenientOptU8>()?.0,
                    "chapter_level" => chapter_level = map.next_value::<LenientOptU8>()?.0,
                    "heading_counts" => {
                        heading_counts = map.next_value::<LenientHeadingCounts>()?.0;
                    }
                    "part_count" => part_count = map.next_value::<LenientOptUsize>()?.0,
                    "chapter_count" => chapter_count = map.next_value::<LenientOptUsize>()?.0,
                    "untitled_chapters" => {
                        untitled_chapters = map.next_value::<LenientOptUsize>()?.0;
                    }
                    "untitled_parts" => untitled_parts = map.next_value::<LenientOptUsize>()?.0,
                    "dropped_empty_subheadings" => {
                        dropped_empty_subheadings = map.next_value::<LenientOptUsize>()?.0;
                    }
                    "dropped_empty_sections" => {
                        dropped_empty_sections =
                            map.next_value::<LenientOptUsize>()?.0.unwrap_or(0);
                    }
                    "preamble" => {
                        preamble = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                            PreambleDecision::deserialize(serde::de::value::StrDeserializer::<
                                serde::de::value::Error,
                            >::new(&s))
                            .ok()
                        });
                    }
                    _ => {
                        let _ = map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
            }

            let (
                Some(policy),
                Some(split_rule),
                Some(heading_counts),
                Some(part_count),
                Some(chapter_count),
                Some(untitled_chapters),
                Some(untitled_parts),
                Some(dropped_empty_subheadings),
                Some(preamble),
            ) = (
                policy,
                split_rule,
                heading_counts,
                part_count,
                chapter_count,
                untitled_chapters,
                untitled_parts,
                dropped_empty_subheadings,
                preamble,
            )
            else {
                return Ok(None);
            };
            Ok(Some(Box::new(StructureDecision {
                policy,
                split_rule,
                part_level,
                chapter_level,
                heading_counts,
                part_count,
                chapter_count,
                untitled_chapters,
                untitled_parts,
                dropped_empty_subheadings,
                dropped_empty_sections,
                preamble,
            })))
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: serde::Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            skip_seq(seq)?;
            Ok(None)
        }
    }
    deserializer.deserialize_any(V)
}

fn deserialize_lenient_source_format<'de, D>(
    deserializer: D,
) -> Result<Option<SourceFormat>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(LenientOptString::deserialize(deserializer)?
        .0
        .and_then(|s| {
            SourceFormat::deserialize(
                serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&s),
            )
            .ok()
        }))
}

struct LenientOptString(Option<String>);

impl<'de> Deserialize<'de> for LenientOptString {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = LenientOptString;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an optional string")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(LenientOptString(Some(v.to_string())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(LenientOptString(Some(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_some<D2: serde::Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_bool<E: serde::de::Error>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_i64<E: serde::de::Error>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(LenientOptString(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(LenientOptString(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(LenientOptString(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientOptUsize(Option<usize>);

impl<'de> Deserialize<'de> for LenientOptUsize {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = LenientOptUsize;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an optional non-negative integer")
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(usize::try_from(v).ok()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(usize::try_from(v).ok()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(None))
            }
            fn visit_some<D2: serde::Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_bool<E: serde::de::Error>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(None))
            }
            fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(LenientOptUsize(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(LenientOptUsize(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(LenientOptUsize(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientOptBool(Option<bool>);

impl<'de> Deserialize<'de> for LenientOptBool {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = LenientOptBool;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an optional boolean")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(LenientOptBool(Some(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_some<D2: serde::Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_i64<E: serde::de::Error>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(LenientOptBool(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(LenientOptBool(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                skip_map(map)?;
                Ok(LenientOptBool(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Zero-`serde_json::Value` and zero-`serde::Content` streaming deserializer for import
/// `WarningDetail` payloads stored inside `Work.structured_import_warnings`.
///
/// Unknown future variants or mismatched field types deserialize cleanly to `None` without
/// pulling the 60+-variant internally-tagged `WarningDetail::deserialize` into `quire-wasm` (`L8`).
// mirrors crates/quire-core/src/warning_classify.rs (import WarningDetail variants)
struct LenientImportWarningDetail(Option<WarningDetail>);

impl<'de> Deserialize<'de> for LenientImportWarningDetail {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Field {
            Kind,
            Entry,
            Path,
            Idref,
            OpfLang,
            XhtmlLang,
            OriginalLen,
            MaxLen,
            Value,
            Url,
            ImagePath,
            Count,
            Label,
            OriginalColumns,
            MaxColumns,
            Insertions,
            Deletions,
            Formats,
            PrimaryLang,
            OtherLang,
            Format,
            SplitRule,
            PartCount,
            ChapterCount,
            UntitledChapters,
            UntitledParts,
            RightBound,
            Family,
            Reason,
            AssetId,
            Role,
            FontFamily,
            SchemaVersion,
            SupportedVersion,
            Other,
        }

        impl<'de> Deserialize<'de> for Field {
            fn deserialize<D2: serde::Deserializer<'de>>(d: D2) -> Result<Self, D2::Error> {
                struct Fv;
                impl serde::de::Visitor<'_> for Fv {
                    type Value = Field;
                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str("a warning detail field name")
                    }
                    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            "kind" => Field::Kind,
                            "entry" => Field::Entry,
                            "path" => Field::Path,
                            "idref" => Field::Idref,
                            "opf_lang" => Field::OpfLang,
                            "xhtml_lang" => Field::XhtmlLang,
                            "original_len" => Field::OriginalLen,
                            "max_len" => Field::MaxLen,
                            "value" => Field::Value,
                            "url" => Field::Url,
                            "image_path" => Field::ImagePath,
                            "count" => Field::Count,
                            "label" => Field::Label,
                            "original_columns" => Field::OriginalColumns,
                            "max_columns" => Field::MaxColumns,
                            "insertions" => Field::Insertions,
                            "deletions" => Field::Deletions,
                            "formats" => Field::Formats,
                            "primary_lang" => Field::PrimaryLang,
                            "other_lang" => Field::OtherLang,
                            "format" => Field::Format,
                            "split_rule" => Field::SplitRule,
                            "part_count" => Field::PartCount,
                            "chapter_count" => Field::ChapterCount,
                            "untitled_chapters" => Field::UntitledChapters,
                            "untitled_parts" => Field::UntitledParts,
                            "right_bound" => Field::RightBound,
                            "family" => Field::Family,
                            "reason" => Field::Reason,
                            "asset_id" => Field::AssetId,
                            "role" => Field::Role,
                            "font_family" => Field::FontFamily,
                            "schema_version" => Field::SchemaVersion,
                            "supported_version" => Field::SupportedVersion,
                            _ => Field::Other,
                        })
                    }
                }
                d.deserialize_identifier(Fv)
            }
        }

        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = LenientImportWarningDetail;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an optional warning detail object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut kind: Option<String> = None;
                let mut entry: Option<String> = None;
                let mut path: Option<String> = None;
                let mut idref: Option<String> = None;
                let mut opf_lang: Option<String> = None;
                let mut xhtml_lang: Option<String> = None;
                let mut original_len: Option<usize> = None;
                let mut max_len: Option<usize> = None;
                let mut value: Option<String> = None;
                let mut url: Option<String> = None;
                let mut image_path: Option<String> = None;
                let mut count: Option<usize> = None;
                let mut label: Option<String> = None;
                let mut original_columns: Option<usize> = None;
                let mut max_columns: Option<usize> = None;
                let mut insertions: Option<usize> = None;
                let mut deletions: Option<usize> = None;
                let mut formats: Option<String> = None;
                let mut primary_lang: Option<String> = None;
                let mut other_lang: Option<String> = None;
                let mut format: Option<SourceFormat> = None;
                let mut split_rule: Option<ImportSplitRule> = None;
                let mut part_count: Option<usize> = None;
                let mut chapter_count: Option<usize> = None;
                let mut untitled_chapters: Option<usize> = None;
                let mut untitled_parts: Option<usize> = None;
                let mut right_bound: Option<bool> = None;
                let mut family: Option<String> = None;
                let mut reason: Option<TypstFontSkipReason> = None;
                let mut asset_id: Option<String> = None;
                let mut role: Option<String> = None;
                let mut font_family: Option<String> = None;
                let mut schema_version: Option<u32> = None;
                let mut supported_version: Option<u32> = None;

                while let Some(field) = map.next_key::<Field>()? {
                    match field {
                        Field::Kind => kind = map.next_value::<LenientOptString>()?.0,
                        Field::Entry => entry = map.next_value::<LenientOptString>()?.0,
                        Field::Path => path = map.next_value::<LenientOptString>()?.0,
                        Field::Idref => idref = map.next_value::<LenientOptString>()?.0,
                        Field::OpfLang => opf_lang = map.next_value::<LenientOptString>()?.0,
                        Field::XhtmlLang => xhtml_lang = map.next_value::<LenientOptString>()?.0,
                        Field::OriginalLen => {
                            original_len = map.next_value::<LenientOptUsize>()?.0;
                        }
                        Field::MaxLen => max_len = map.next_value::<LenientOptUsize>()?.0,
                        Field::Value => value = map.next_value::<LenientOptString>()?.0,
                        Field::Url => url = map.next_value::<LenientOptString>()?.0,
                        Field::ImagePath => image_path = map.next_value::<LenientOptString>()?.0,
                        Field::Count => count = map.next_value::<LenientOptUsize>()?.0,
                        Field::Label => label = map.next_value::<LenientOptString>()?.0,
                        Field::OriginalColumns => {
                            original_columns = map.next_value::<LenientOptUsize>()?.0;
                        }
                        Field::MaxColumns => max_columns = map.next_value::<LenientOptUsize>()?.0,
                        Field::Insertions => insertions = map.next_value::<LenientOptUsize>()?.0,
                        Field::Deletions => deletions = map.next_value::<LenientOptUsize>()?.0,
                        Field::Formats => formats = map.next_value::<LenientOptString>()?.0,
                        Field::PrimaryLang => {
                            primary_lang = map.next_value::<LenientOptString>()?.0;
                        }
                        Field::OtherLang => other_lang = map.next_value::<LenientOptString>()?.0,
                        Field::Format => {
                            format = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                                SourceFormat::deserialize(serde::de::value::StrDeserializer::<
                                    serde::de::value::Error,
                                >::new(&s))
                                .ok()
                            });
                        }
                        Field::SplitRule => {
                            split_rule = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                                ImportSplitRule::deserialize(serde::de::value::StrDeserializer::<
                                    serde::de::value::Error,
                                >::new(
                                    &s
                                ))
                                .ok()
                            });
                        }
                        Field::PartCount => part_count = map.next_value::<LenientOptUsize>()?.0,
                        Field::ChapterCount => {
                            chapter_count = map.next_value::<LenientOptUsize>()?.0;
                        }
                        Field::UntitledChapters => {
                            untitled_chapters = map.next_value::<LenientOptUsize>()?.0;
                        }
                        Field::UntitledParts => {
                            untitled_parts = map.next_value::<LenientOptUsize>()?.0;
                        }
                        Field::RightBound => right_bound = map.next_value::<LenientOptBool>()?.0,
                        Field::Family => family = map.next_value::<LenientOptString>()?.0,
                        Field::Reason => {
                            reason = map.next_value::<LenientOptString>()?.0.and_then(|s| {
                                TypstFontSkipReason::deserialize(serde::de::value::StrDeserializer::<
                                    serde::de::value::Error,
                                >::new(
                                    &s
                                ))
                                .ok()
                            });
                        }
                        Field::AssetId => asset_id = map.next_value::<LenientOptString>()?.0,
                        Field::Role => role = map.next_value::<LenientOptString>()?.0,
                        Field::FontFamily => font_family = map.next_value::<LenientOptString>()?.0,
                        Field::SchemaVersion => {
                            schema_version = map
                                .next_value::<LenientOptUsize>()?
                                .0
                                .and_then(|v| u32::try_from(v).ok());
                        }
                        Field::SupportedVersion => {
                            supported_version = map
                                .next_value::<LenientOptUsize>()?
                                .0
                                .and_then(|v| u32::try_from(v).ok());
                        }
                        Field::Other => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }

                let detail = match kind.as_deref() {
                    Some("epub_drm_detected") => Some(WarningDetail::EpubDrmDetected),
                    Some("archive_duplicate_entry" | "epub_duplicate_archive_entry") => {
                        entry.map(|entry| WarningDetail::ArchiveDuplicateEntry { entry })
                    }
                    Some("epub_legacy_encoding") => {
                        path.map(|path| WarningDetail::EpubLegacyEncoding { path })
                    }
                    Some("epub_duplicate_spine_item") => {
                        idref.map(|idref| WarningDetail::EpubDuplicateSpineItem { idref })
                    }
                    Some("epub_missing_spine_file") => {
                        path.map(|path| WarningDetail::EpubMissingSpineFile { path })
                    }
                    Some("epub_language_mismatch") => {
                        opf_lang.zip(xhtml_lang).map(|(opf_lang, xhtml_lang)| {
                            WarningDetail::EpubLanguageMismatch {
                                opf_lang,
                                xhtml_lang,
                            }
                        })
                    }
                    Some("epub_rtl_direction_conflict") => {
                        Some(WarningDetail::EpubRtlDirectionConflict)
                    }
                    Some("epub_title_truncated") => {
                        original_len.zip(max_len).map(|(original_len, max_len)| {
                            WarningDetail::EpubTitleTruncated {
                                original_len,
                                max_len,
                            }
                        })
                    }
                    Some("epub_unrecognized_direction") => {
                        value.map(|value| WarningDetail::EpubUnrecognizedDirection { value })
                    }
                    Some("epub_unrecognized_writing_mode") => {
                        value.map(|value| WarningDetail::EpubUnrecognizedWritingMode { value })
                    }
                    Some("epub_malformed_data_image") => {
                        path.map(|path| WarningDetail::EpubMalformedDataImage { path })
                    }
                    Some("import_remote_image_omitted" | "epub_remote_image_omitted") => path
                        .zip(url)
                        .map(|(path, url)| WarningDetail::ImportRemoteImageOmitted { path, url }),
                    Some("import_missing_image" | "epub_missing_image") => {
                        path.zip(image_path).map(|(path, image_path)| {
                            WarningDetail::ImportMissingImage { path, image_path }
                        })
                    }
                    Some("markdown_local_image_omitted") => {
                        path.map(|path| WarningDetail::MarkdownLocalImageOmitted { path })
                    }
                    Some("markdown_links_stripped") => {
                        count.map(|count| WarningDetail::MarkdownLinksStripped { count })
                    }
                    Some("markdown_nested_lists_flattened") => {
                        count.map(|count| WarningDetail::MarkdownNestedListsFlattened { count })
                    }
                    Some("markdown_code_blocks_flattened") => {
                        count.map(|count| WarningDetail::MarkdownCodeBlocksFlattened { count })
                    }
                    Some("markdown_strikethrough_flattened") => {
                        count.map(|count| WarningDetail::MarkdownStrikethroughFlattened { count })
                    }
                    Some("markdown_unresolved_footnote") => {
                        label.map(|label| WarningDetail::MarkdownUnresolvedFootnote { label })
                    }
                    Some("markdown_malformed_frontmatter") => {
                        Some(WarningDetail::MarkdownMalformedFrontmatter)
                    }
                    Some("markdown_complex_table_truncated") => original_columns
                        .zip(max_columns)
                        .map(|(original_columns, max_columns)| {
                            WarningDetail::MarkdownComplexTableTruncated {
                                original_columns,
                                max_columns,
                            }
                        }),
                    Some("docx_track_changes_resolved") => {
                        insertions.zip(deletions).map(|(insertions, deletions)| {
                            WarningDetail::DocxTrackChangesResolved {
                                insertions,
                                deletions,
                            }
                        })
                    }
                    Some("docx_comments_omitted") => {
                        count.map(|count| WarningDetail::DocxCommentsOmitted { count })
                    }
                    Some("docx_headers_footers_omitted") => {
                        count.map(|count| WarningDetail::DocxHeadersFootersOmitted { count })
                    }
                    Some("docx_fields_omitted") => {
                        count.map(|count| WarningDetail::DocxFieldsOmitted { count })
                    }
                    Some("docx_fields_flattened") => {
                        count.map(|count| WarningDetail::DocxFieldsFlattened { count })
                    }
                    Some("docx_links_stripped") => {
                        count.map(|count| WarningDetail::DocxLinksStripped { count })
                    }
                    Some("docx_hidden_text_omitted") => {
                        count.map(|count| WarningDetail::DocxHiddenTextOmitted { count })
                    }
                    Some("docx_drop_caps_flattened") => {
                        count.map(|count| WarningDetail::DocxDropCapsFlattened { count })
                    }
                    Some("docx_bidi_overrides_flattened") => {
                        count.map(|count| WarningDetail::DocxBidiOverridesFlattened { count })
                    }
                    Some("docx_text_casing_flattened") => {
                        count.map(|count| WarningDetail::DocxTextCasingFlattened { count })
                    }
                    Some("docx_symbols_omitted") => {
                        count.map(|count| WarningDetail::DocxSymbolsOmitted { count })
                    }
                    Some("docx_text_boxes_dropped") => {
                        count.map(|count| WarningDetail::DocxTextBoxesDropped { count })
                    }
                    Some("docx_shapes_omitted") => {
                        count.map(|count| WarningDetail::DocxShapesOmitted { count })
                    }
                    Some("docx_equations_flattened") => {
                        count.map(|count| WarningDetail::DocxEquationsFlattened { count })
                    }
                    Some("docx_floating_images_inlined") => {
                        count.map(|count| WarningDetail::DocxFloatingImagesInlined { count })
                    }
                    Some("docx_unsupported_media") => formats.zip(count).map(|(formats, count)| {
                        WarningDetail::DocxUnsupportedMedia { formats, count }
                    }),
                    Some("docx_complex_tables_simplified") => {
                        count.map(|count| WarningDetail::DocxComplexTablesSimplified { count })
                    }
                    Some("docx_nested_lists_flattened") => {
                        count.map(|count| WarningDetail::DocxNestedListsFlattened { count })
                    }
                    Some("docx_strikethrough_flattened") => {
                        count.map(|count| WarningDetail::DocxStrikethroughFlattened { count })
                    }
                    Some("docx_macros_ignored") => Some(WarningDetail::DocxMacrosIgnored),
                    Some("docx_export_svg_compatibility") => {
                        count.map(|count| WarningDetail::DocxExportSvgCompatibility { count })
                    }
                    Some("export_hidden_images_omitted") => {
                        count.map(|count| WarningDetail::ExportHiddenImagesOmitted { count })
                    }
                    Some("export_webp_transcoded_to_png") => {
                        count.map(|count| WarningDetail::ExportWebpTranscodedToPng { count })
                    }
                    Some("export_markdown_containers_flattened") => count
                        .map(|count| WarningDetail::ExportMarkdownContainersFlattened { count }),
                    Some("export_markdown_images_omitted") => {
                        count.map(|count| WarningDetail::ExportMarkdownImagesOmitted { count })
                    }
                    Some("export_image_omitted") => {
                        asset_id.map(|asset_id| WarningDetail::ExportImageOmitted { asset_id })
                    }
                    Some("typst_bundle_font_skipped") => {
                        family.zip(reason).map(|(family, reason)| {
                            WarningDetail::TypstBundleFontSkipped { family, reason }
                        })
                    }
                    Some("preset_asset_not_loaded") => {
                        asset_id.zip(role).map(|(asset_id, role)| {
                            WarningDetail::PresetAssetNotLoaded { asset_id, role }
                        })
                    }
                    Some("preset_asset_hash_mismatch") => {
                        asset_id.zip(role).map(|(asset_id, role)| {
                            WarningDetail::PresetAssetHashMismatch { asset_id, role }
                        })
                    }
                    Some("preset_asset_shadowed_by_book") => {
                        asset_id.zip(role).map(|(asset_id, role)| {
                            WarningDetail::PresetAssetShadowedByBook { asset_id, role }
                        })
                    }
                    Some("preset_font_not_loaded") => font_family
                        .map(|font_family| WarningDetail::PresetFontNotLoaded { font_family }),
                    Some("preset_newer_version") => schema_version.zip(supported_version).map(
                        |(schema_version, supported_version)| WarningDetail::PresetNewerVersion {
                            schema_version,
                            supported_version,
                        },
                    ),
                    Some("preset_pdf_typography_skipped") => {
                        Some(WarningDetail::PresetPdfTypographySkipped)
                    }
                    Some("preset_warnings_omitted") => {
                        count.map(|count| WarningDetail::PresetWarningsOmitted { count })
                    }
                    Some("combine_language_mismatch") => {
                        primary_lang
                            .zip(other_lang)
                            .map(|(primary_lang, other_lang)| {
                                WarningDetail::CombineLanguageMismatch {
                                    primary_lang,
                                    other_lang,
                                }
                            })
                    }
                    Some("combine_direction_mismatch") => {
                        Some(WarningDetail::CombineDirectionMismatch)
                    }
                    Some("undo_budget_exceeded") => Some(WarningDetail::UndoBudgetExceeded),
                    Some("import_no_headings_single_chapter") => {
                        format.map(|format| WarningDetail::ImportNoHeadingsSingleChapter { format })
                    }
                    Some("import_structure_summary") => {
                        match (format, split_rule, part_count, chapter_count) {
                            (
                                Some(format),
                                Some(split_rule),
                                Some(part_count),
                                Some(chapter_count),
                            ) => Some(WarningDetail::ImportStructureSummary {
                                format,
                                split_rule,
                                part_count,
                                chapter_count,
                            }),
                            _ => None,
                        }
                    }
                    Some("import_untitled_headings") => match (untitled_chapters, untitled_parts) {
                        (Some(untitled_chapters), Some(untitled_parts)) => {
                            Some(WarningDetail::ImportUntitledHeadings {
                                untitled_chapters,
                                untitled_parts,
                            })
                        }
                        _ => None,
                    },
                    Some("epub_remote_spine_item_omitted") => idref.zip(url).map(|(idref, url)| {
                        WarningDetail::EpubRemoteSpineItemOmitted { idref, url }
                    }),
                    Some("epub_complex_css_budget_reached") => {
                        path.map(|path| WarningDetail::EpubComplexCssBudgetReached { path })
                    }
                    Some("epub_css_rule_limit_reached") => {
                        path.map(|path| WarningDetail::EpubCssRuleLimitReached { path })
                    }
                    Some("epub_warnings_omitted") => {
                        count.map(|count| WarningDetail::EpubWarningsOmitted { count })
                    }
                    Some("vertical_writing_fallback") => right_bound
                        .map(|right_bound| WarningDetail::VerticalWritingFallback { right_bound }),
                    _ => None,
                };
                Ok(LenientImportWarningDetail(detail))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_some<D2: serde::Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_bool<E: serde::de::Error>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_i64<E: serde::de::Error>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(LenientImportWarningDetail(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(LenientImportWarningDetail(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

enum WarningField {
    Code,
    Message,
    Detail,
    SourceFile,
    Other,
}

impl<'de> Deserialize<'de> for WarningField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl serde::de::Visitor<'_> for V {
            type Value = WarningField;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a StructuredWarning field name")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "code" => WarningField::Code,
                    "message" => WarningField::Message,
                    "detail" => WarningField::Detail,
                    "source_file" => WarningField::SourceFile,
                    _ => WarningField::Other,
                })
            }
        }
        deserializer.deserialize_identifier(V)
    }
}

struct LenientStructuredWarning(Option<StructuredWarning>);

impl<'de> Deserialize<'de> for LenientStructuredWarning {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = LenientStructuredWarning;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a structured warning object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut code: Option<WarningCode> = None;
                let mut message: Option<String> = None;
                let mut detail: Option<WarningDetail> = None;
                let mut source_file: Option<String> = None;
                while let Some(field) = map.next_key::<WarningField>()? {
                    match field {
                        WarningField::Code => {
                            code = Some(
                                map.next_value::<LenientOptString>()?
                                    .0
                                    .and_then(|s| {
                                        WarningCode::deserialize(
                                            serde::de::value::StrDeserializer::<
                                                serde::de::value::Error,
                                            >::new(&s),
                                        )
                                        .ok()
                                    })
                                    .unwrap_or(WarningCode::General),
                            );
                        }
                        WarningField::Message => {
                            message = map.next_value::<LenientOptString>()?.0;
                        }
                        WarningField::Detail => {
                            detail = map.next_value::<LenientImportWarningDetail>()?.0;
                        }
                        WarningField::SourceFile => {
                            source_file = map.next_value::<LenientOptString>()?.0;
                        }
                        WarningField::Other => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(LenientStructuredWarning(message.map(|msg| {
                    StructuredWarning {
                        code: code.unwrap_or(WarningCode::General),
                        message: msg,
                        detail,
                        source_file,
                    }
                })))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_some<D2: serde::Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                d.deserialize_any(self)
            }
            fn visit_bool<E: serde::de::Error>(self, _v: bool) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_i64<E: serde::de::Error>(self, _v: i64) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_u64<E: serde::de::Error>(self, _v: u64) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
                Ok(LenientStructuredWarning(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                seq: A,
            ) -> Result<Self::Value, A::Error> {
                skip_seq(seq)?;
                Ok(LenientStructuredWarning(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

fn deserialize_lenient_warnings<'de, D>(deserializer: D) -> Result<Vec<StructuredWarning>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct WarningsVisitor;

    impl<'de> serde::de::Visitor<'de> for WarningsVisitor {
        type Value = Vec<StructuredWarning>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a sequence of structured warnings")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(entry) = seq.next_element::<LenientStructuredWarning>()? {
                if let Some(warn) = entry.0 {
                    out.push(warn);
                }
            }
            Ok(out)
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_some<D2: serde::Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(self)
        }

        fn visit_bool<E: serde::de::Error>(self, _v: bool) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_i64<E: serde::de::Error>(self, _v: i64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_u64<E: serde::de::Error>(self, _v: u64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_f64<E: serde::de::Error>(self, _v: f64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_str<E: serde::de::Error>(self, _v: &str) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            skip_map(map)?;
            Ok(Vec::new())
        }
    }

    deserializer.deserialize_any(WarningsVisitor)
}

/// Canonical, format-agnostic literary work produced by any `Importer`.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Work {
    pub metadata: WorkMetadata,
    pub tree: Vec<LiteraryNode>,
    pub assets: AssetStore,
    /// Origin literary format (`epub`, `docx`, `markdown`, `plain_text`, `html`, `combined`).
    /// Unknown future variants deserialize leniently as `None` for forward `.quire` compatibility.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_source_format"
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
    /// Typed non-fatal warnings recorded during source ingestion (`OD-9`).
    /// Unknown future `WarningDetail` or `WarningCode` variants deserialize leniently.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_lenient_warnings"
    )]
    pub structured_import_warnings: Vec<StructuredWarning>,
    /// Monotonic high-water mark for newly allocated container/node IDs so ungrouped IDs are
    /// never reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_node_id: Option<u32>,
    /// Book illustration `AssetId`s explicitly replaced in Quire (single or batch Replace All),
    /// persisted in `.quire` archives so staged Replace Manuscript Source protects upgraded print
    /// artwork by default (`OD-11`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub replaced_asset_ids: BTreeSet<AssetId>,
    /// Original pre-replacement manuscript SHA-256 (lowercase hex) for book illustrations upgraded
    /// in Quire, enabling shift-proof Tier 1 content matching during Replace Manuscript Source
    /// even when Word/EPUB renumbers media filenames (`W4F-04`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced_asset_source_hashes: BTreeMap<AssetId, String>,
    /// Observable record of how the importer normalized headings into `self.tree` (`DA-12`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_structure_decision"
    )]
    pub structure_decision: Option<Box<crate::importer::StructureDecision>>,
}

/// Derives a language-localized fallback display/typeset label for an untitled literary node
/// (`node.title.trim().is_empty()`) without mutating the canonical AST (`DA-12`).
pub fn localized_untitled_label(lang: Option<&str>, kind: NodeKind, ordinal: usize) -> String {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match kind {
        NodeKind::Part => match primary.as_str() {
            "pt" | "por" | "es" | "spa" | "it" | "ita" => format!("Parte {ordinal}"),
            "fr" | "fra" | "fre" => format!("Partie {ordinal}"),
            "de" | "deu" | "ger" => format!("Teil {ordinal}"),
            "nl" | "nld" | "dut" => format!("Deel {ordinal}"),
            "ja" | "jpn" | "zh" | "zho" | "chi" => format!("第{ordinal}部"),
            "ko" | "kor" => format!("제{ordinal}부"),
            "" | "en" | "eng" => format!("Part {ordinal}"),
            _ => ordinal.to_string(),
        },
        NodeKind::Volume => match primary.as_str() {
            "es" | "spa" => format!("Volumen {ordinal}"),
            "de" | "deu" | "ger" => format!("Band {ordinal}"),
            "nl" | "nld" | "dut" => format!("Deel {ordinal}"),
            "ja" | "jpn" | "zh" | "zho" | "chi" => format!("第{ordinal}巻"),
            "ko" | "kor" => format!("제{ordinal}권"),
            "" | "en" | "eng" | "pt" | "por" | "fr" | "fra" | "fre" | "it" | "ita" => {
                format!("Volume {ordinal}")
            }
            _ => ordinal.to_string(),
        },
        NodeKind::Book => match primary.as_str() {
            "pt" | "por" => format!("Livro {ordinal}"),
            "es" | "spa" | "it" | "ita" => format!("Libro {ordinal}"),
            "fr" | "fra" | "fre" => format!("Livre {ordinal}"),
            "de" | "deu" | "ger" => format!("Buch {ordinal}"),
            "nl" | "nld" | "dut" => format!("Boek {ordinal}"),
            "ja" | "jpn" | "zh" | "zho" | "chi" => format!("第{ordinal}書"),
            "ko" | "kor" => format!("제{ordinal}권"),
            "" | "en" | "eng" => format!("Book {ordinal}"),
            _ => ordinal.to_string(),
        },
        NodeKind::Chapter => match primary.as_str() {
            "pt" | "por" | "es" | "spa" => format!("Capítulo {ordinal}"),
            "fr" | "fra" | "fre" => format!("Chapitre {ordinal}"),
            "de" | "deu" | "ger" => format!("Kapitel {ordinal}"),
            "it" | "ita" => format!("Capitolo {ordinal}"),
            "nl" | "nld" | "dut" => format!("Hoofdstuk {ordinal}"),
            "ja" | "jpn" | "zh" | "zho" | "chi" => format!("第{ordinal}章"),
            "ko" | "kor" => format!("제{ordinal}장"),
            "" | "en" | "eng" => format!("Chapter {ordinal}"),
            _ => ordinal.to_string(),
        },
        NodeKind::FrontMatter | NodeKind::BackMatter => match primary.as_str() {
            "pt" | "por" => format!("Seção {ordinal}"),
            "es" | "spa" => format!("Sección {ordinal}"),
            "fr" | "fra" | "fre" => format!("Section {ordinal}"),
            "de" | "deu" | "ger" => format!("Abschnitt {ordinal}"),
            "it" | "ita" => format!("Sezione {ordinal}"),
            "nl" | "nld" | "dut" => format!("Sectie {ordinal}"),
            "ja" | "jpn" | "zh" | "zho" | "chi" => format!("第{ordinal}節"),
            "ko" | "kor" => format!("제{ordinal}절"),
            "" | "en" | "eng" => format!("Section {ordinal}"),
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
    /// missing or misdeclared package metadata.
    pub fn effective_language(&self) -> Option<&str> {
        self.detected_language
            .as_deref()
            .or(self.metadata.language.as_deref())
    }

    /// Resolves display/typeset titles for every node in `self.tree` in a single `O(N)` pass.
    /// Titled nodes keep their exact `node.title`; untitled nodes (`node.title.trim().is_empty()`)
    /// receive sequential language-localized fallback labels (`"Chapter 1"`, `"Part 1"`, etc.).
    pub fn resolved_titles(&self) -> HashMap<NodeId, String> {
        #[derive(Default)]
        struct Counters {
            part: usize,
            volume: usize,
            book: usize,
            chapter: usize,
            matter: usize,
        }
        fn walk(
            nodes: &[LiteraryNode],
            lang: Option<&str>,
            counters: &mut Counters,
            out: &mut HashMap<NodeId, String>,
        ) {
            for node in nodes {
                let is_untitled = node.title.trim().is_empty();
                let ord = match node.kind {
                    NodeKind::Part => {
                        counters.part += 1;
                        counters.part
                    }
                    NodeKind::Volume => {
                        counters.volume += 1;
                        counters.volume
                    }
                    NodeKind::Book => {
                        counters.book += 1;
                        counters.book
                    }
                    NodeKind::Chapter => {
                        counters.chapter += 1;
                        counters.chapter
                    }
                    NodeKind::FrontMatter | NodeKind::BackMatter => {
                        if is_untitled {
                            counters.matter += 1;
                            counters.matter
                        } else {
                            0
                        }
                    }
                };
                let resolved = if is_untitled {
                    localized_untitled_label(lang, node.kind, ord)
                } else {
                    node.title.clone()
                };
                out.insert(node.id, resolved);
                if !node.children.is_empty() {
                    walk(&node.children, lang, counters, out);
                }
            }
        }
        let mut out = HashMap::new();
        walk(
            &self.tree,
            self.effective_language(),
            &mut Counters::default(),
            &mut out,
        );
        out
    }

    /// Resolves the display/typeset title for a single node (empty string if not found).
    pub fn resolved_node_title(&self, node_id: NodeId) -> String {
        if let Some(node) = self.find_node(node_id)
            && !node.title.trim().is_empty()
        {
            return node.title.clone();
        }
        self.resolved_titles().remove(&node_id).unwrap_or_default()
    }

    /// Builds a single-pass `O(N)` map from every `NodeId` to its ancestor container trail
    /// using pre-resolved display/typeset titles (`DA-12`).
    pub fn resolved_ancestor_containers_map<'a>(
        &self,
        resolved: &'a HashMap<NodeId, String>,
    ) -> HashMap<NodeId, Vec<(NodeId, &'a str)>> {
        fn walk<'a>(
            nodes: &[LiteraryNode],
            resolved: &'a HashMap<NodeId, String>,
            path: &mut Vec<(NodeId, &'a str)>,
            out: &mut HashMap<NodeId, Vec<(NodeId, &'a str)>>,
        ) {
            for node in nodes {
                out.entry(node.id).or_insert_with(|| path.clone());
                if !node.children.is_empty() {
                    let title = resolved.get(&node.id).map(String::as_str).unwrap_or("");
                    path.push((node.id, title));
                    walk(&node.children, resolved, path, out);
                    path.pop();
                }
            }
        }
        let mut out = HashMap::new();
        walk(&self.tree, resolved, &mut Vec::new(), &mut out);
        out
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

pub(crate) fn is_cover_title(title_low: &str) -> bool {
    let trimmed = title_low.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
    trimmed == "cover"
        || trimmed == "cover page"
        || trimmed == "title page"
        || trimmed.ends_with("-cover")
        || trimmed.ends_with("_cover")
}

pub(crate) fn is_sparse_front_boilerplate(title_low: &str, sample: &str) -> bool {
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
    let title_low = node.title.trim().to_ascii_lowercase();
    let has_images = node.blocks.iter().any(Block::contains_image);
    let sample: String = node
        .blocks
        .iter()
        .take(5)
        .map(Block::plain_text)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();

    // Pure cover wrapper, empty front-matter shell, or tiny non-illustrated navigation/copyright
    // shell (intentional short front matter like Dedication, Epigraph, or About This Book stays).
    if node.kind == NodeKind::FrontMatter
        && node.word_count() < 15
        && (is_cover_title(&title_low)
            || (!has_images
                && (node.word_count() == 0 || is_sparse_front_boilerplate(&title_low, &sample))))
    {
        return true;
    }
    // Auxiliary click-to-zoom lightbox image wrapper pages (e.g. Gutenberg *.wrap-*.xhtml)
    if node.kind == NodeKind::BackMatter
        && node.word_count() <= 3
        && (title_low.starts_with("image wrapper:") || title_low.contains("gutenberg"))
    {
        return true;
    }
    // Source HTML table of contents (Quire generates a print TOC with exact page numbers)
    if matches!(
        title_low.as_str(),
        "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
    ) {
        return true;
    }
    // Transcriber's note (flagged in detect_boilerplate too)
    if title_low.contains("transcriber") {
        return true;
    }
    // Scraper colophon / information page
    if (title_low == "information" || title_low == "notes" || node.word_count() < 120)
        && (sample.contains("9kafe.com") || sample.contains("ebook from "))
    {
        return true;
    }
    // Dedicated Project Gutenberg full license / header block (never exclude real image plates)
    if !has_images
        && (title_low.contains("gutenberg")
            || sample.contains("full project gutenberg")
            || sample.contains("project gutenberg license")
            || sample.contains("this ebook is for the use of anyone"))
    {
        return true;
    }
    false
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

/// Returns the source caption of the image block at `blocks[idx]`: its own non-blank `caption`,
/// else a following paragraph that `is_short_figure_caption` accepts. `None` for any other block.
pub fn image_source_caption(blocks: &[Block], idx: usize) -> Option<Caption<'_>> {
    let Some(Block::Image { caption, .. }) = blocks.get(idx) else {
        return None;
    };
    if let Some(c) = caption.as_deref().filter(|c| !c.trim().is_empty()) {
        return Some(Caption::Text(c));
    }
    match blocks.get(idx + 1) {
        Some(
            next @ Block::Paragraph {
                content: inlines, ..
            },
        ) if is_short_figure_caption(&next.plain_text()) => Some(Caption::Paired(inlines)),
        _ => None,
    }
}

fn is_roman_numeral(s: &str) -> bool {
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

fn is_cjk_numeral(s: &str) -> bool {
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

fn is_word_numeral(low: &str) -> bool {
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
                | "sete"
                | "oito"
                | "nove"
                | "dez"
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
