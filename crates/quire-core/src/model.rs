use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::impose::ImpositionSpec;

/// CalVer display version (`YYYY.MM.DD`), derived from workspace `Cargo.toml`.
pub const QUIRE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default uncoated 80gsm book paper leaf caliper in millimeters (~0.105 mm per leaf).
pub const DEFAULT_PAPER_CALIPER_MM: f64 = 0.105;

/// Stable identifier for a node in the literary hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// Stable identifier for a binary asset (image, woodcut initial, ornament).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub mime: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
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
        self.items.insert(
            key.clone(),
            Asset {
                mime: mime.into(),
                bytes,
            },
        );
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
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    FrontMatter,
    Part,
    Volume,
    Book,
    Chapter,
    BackMatter,
}

/// Reading / binding progression of physical pages across spreads and signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageDirection {
    /// Left-bound book (spine on the left; odd pages on the right; pages turn right-to-left).
    #[default]
    Ltr,
    /// Right-bound book (spine on the right; odd pages on the left; pages turn left-to-right).
    Rtl,
}

/// Base horizontal writing direction for inline text shaping and paragraph layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    #[default]
    Ltr,
    Rtl,
}

/// Writing mode declared or detected in the source document (OPF/XHTML/CSS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceWritingMode {
    #[default]
    HorizontalLtr,
    HorizontalRtl,
    /// Vertical right-to-left (`tategaki`, CSS `writing-mode: vertical-rl` / `tb-rl`).
    /// Detected and surfaced with an explicit warning until upstream Typst supports vertical layout.
    VerticalRl,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    SceneBreak,
    BlockQuote(Vec<Block>),
    List {
        ordered: bool,
        items: Vec<Vec<Inline>>,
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
    pub fn plain_text(&self) -> String {
        let mut buf = String::new();
        match self {
            Block::Paragraph(inlines)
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
            Block::List { ordered, items } => {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        buf.push('\n');
                    }
                    if *ordered {
                        buf.push_str(&format!("{}. ", idx + 1));
                    } else {
                        buf.push_str("• ");
                    }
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
                buf.push_str(&format!("[Image: {}]", asset_id.0));
                if let Some(c) = caption {
                    buf.push_str(" — ");
                    buf.push_str(c);
                } else if !alt.is_empty() {
                    buf.push_str(" (alt: ");
                    buf.push_str(alt);
                    buf.push(')');
                }
            }
        }
        buf
    }

    pub fn word_count(&self) -> usize {
        match self {
            Block::Paragraph(inlines)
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

/// Canonical, format-agnostic literary work produced by any `Importer`.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Work {
    pub metadata: WorkMetadata,
    pub tree: Vec<LiteraryNode>,
    pub assets: AssetStore,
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
}

impl Work {
    /// Returns the effective language tag, preferring content-detected language when it overrides
    /// missing or misdeclared package metadata.
    pub fn effective_language(&self) -> Option<&str> {
        self.detected_language
            .as_deref()
            .or(self.metadata.language.as_deref())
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

    /// Expands a list of `NodeId`s (which may include `Volume`/`Part`/`Book` containers)
    /// into their constituent leaf reading-order nodes, rejecting unknown IDs.
    pub fn expand_node_ids(&self, ids: &[NodeId]) -> Result<Vec<NodeId>, String> {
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
            let node = self
                .find_node(id)
                .ok_or_else(|| format!("unknown node_id {}", id.0))?;
            collect_leaves(node, &mut expanded);
        }
        Ok(expanded)
    }

    /// Returns the default reading-order node IDs for a newly imported work:
    /// preserves real FrontMatter (Preface, Author's Note) and BackMatter (Glossary, Afterword, Index)
    /// while skipping only unmistakable non-content boilerplate wrappers (cover-only wrappers,
    /// source HTML TOC pages, scraper colophons, and pure Gutenberg license pages).
    pub fn default_book_node_ids(&self) -> Vec<NodeId> {
        let kept: Vec<NodeId> = self
            .reading_order_nodes()
            .into_iter()
            .filter(|n| !crate::edit::is_auto_excluded_boilerplate(n))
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
                path.push((node.id, node.title.clone()));
                if walk(&node.children, target, path) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        walk(&self.tree, target, &mut path);
        path
    }

    /// Returns the literary ancestor trail (e.g. `["Volume 1: Clown"]`) for a node.
    pub fn ancestor_titles(&self, target: NodeId) -> Vec<String> {
        self.ancestor_containers(target)
            .into_iter()
            .map(|(_, title)| title)
            .collect()
    }

    pub fn max_node_id(&self) -> u32 {
        fn walk(nodes: &[LiteraryNode]) -> u32 {
            nodes
                .iter()
                .map(|n| n.id.0.max(walk(&n.children)))
                .max()
                .unwrap_or(0)
        }
        walk(&self.tree)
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
}

/// How each chapter begins relative to the preceding page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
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
#[serde(rename_all = "snake_case")]
pub enum ChapterHeadingStyle {
    #[default]
    Centered,
    Left,
    /// Centered chapter title accented with a crisp horizontal rule underneath.
    Ornamental,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolioPosition {
    #[default]
    BottomCenter,
    BottomOuter,
    /// Classic trade-book folio placed on the outer edge of the running header.
    TopOuter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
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
#[serde(deny_unknown_fields)]
pub struct TocConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_toc_title")]
    pub title: String,
    #[serde(default)]
    pub style: TocStyle,
    #[serde(default = "default_toc_depth")]
    pub depth: u8,
}

fn default_toc_title() -> String {
    "Contents".to_string()
}

fn default_toc_depth() -> u8 {
    1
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
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=3).contains(&self.depth) {
            return Err(format!("toc.depth must be 1, 2, or 3 (got {})", self.depth));
        }
        validate_text_field(&self.title, "toc.title", 200)?;
        Ok(())
    }
}

/// Validates a short metadata/typography string: rejects NUL bytes and unbounded lengths
/// that would break PDF page layout or title-page rendering.
pub fn validate_text_field(value: &str, field: &str, max_chars: usize) -> Result<(), String> {
    if value.contains('\0') {
        return Err(format!("{field} must not contain NUL bytes"));
    }
    let count = value.chars().count();
    if count > max_chars {
        return Err(format!(
            "{field} exceeds maximum length of {max_chars} characters (got {count})"
        ));
    }
    Ok(())
}

/// User-supplied chapter-initial / drop-cap mechanism (no bundled ornament bloat).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum DropCapStyle {
    #[default]
    None,
    /// Typographic drop-cap rendered with either the body font or a user-supplied display font.
    Typographic {
        #[serde(default)]
        font_family: Option<String>,
        #[serde(default = "default_drop_cap_lines")]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        gap_mm: f64,
    },
    /// User-supplied woodcut/historiated initial images mapped by uppercase letter (`A`..`Z`).
    WoodcutImages {
        assets_by_letter: BTreeMap<char, AssetId>,
        #[serde(default = "default_drop_cap_lines")]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        gap_mm: f64,
    },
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
                let upper = ch.to_uppercase().next().unwrap_or(ch);
                if ch == upper || !normalized.contains_key(&upper) {
                    normalized.insert(upper, aid);
                }
            }
            *assets_by_letter = normalized;
        }
    }
}

fn default_drop_cap_lines() -> u8 {
    3
}

fn default_drop_cap_gap() -> f64 {
    2.0
}

/// Reversible per-chapter typography nudges (e.g. pulling back a 2-line trailing page).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChapterOverride {
    #[serde(default)]
    pub leading_delta_pt: f64,
    #[serde(default)]
    pub tracking_em: f64,
    #[serde(default)]
    pub drop_cap_asset: Option<AssetId>,
}

/// Print-oriented image placement & B&W laser prep specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImagePlacement {
    #[default]
    Inline,
    FullPagePlate,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpec {
    #[serde(default)]
    pub placement: ImagePlacement,
    /// Convert to 8-bit grayscale for crisp B&W laser printing.
    #[serde(default)]
    pub grayscale: bool,
    /// Linear contrast multiplier (`1.0` = unchanged, `> 1.0` = punchier black/white).
    #[serde(default = "default_one_f64")]
    pub contrast: f64,
    /// Brightness offset in `[-1.0, 1.0]` (`0.0` = unchanged).
    #[serde(default)]
    pub brightness: f64,
    /// Width percentage of body column for `Inline` placement (default `85.0`).
    #[serde(default = "default_width_percent")]
    pub width_percent: f64,
    /// When true (default), inline images are never upscaled below 150 DPI (prevents tiny logos
    /// or icons from blowing up to 85% column width). Automatically disabled when `width_percent`
    /// is explicitly set via `configure_image` unless specified.
    #[serde(default = "default_true")]
    pub cap_to_natural_size: bool,
    #[serde(default)]
    pub caption_override: Option<String>,
}

fn default_one_f64() -> f64 {
    1.0
}

fn default_width_percent() -> f64 {
    85.0
}

fn default_true() -> bool {
    true
}

fn default_chapter_top_space() -> f64 {
    14.0
}

fn default_chapter_break_space() -> f64 {
    12.0
}

fn default_scene_break_height_mm() -> f64 {
    10.0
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
#[serde(deny_unknown_fields)]
pub struct ImageSpecPatch {
    pub placement: Option<ImagePlacement>,
    pub grayscale: Option<bool>,
    pub contrast: Option<f64>,
    pub brightness: Option<f64>,
    pub width_percent: Option<f64>,
    pub cap_to_natural_size: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub caption_override: Option<Option<String>>,
}

impl ImageSpec {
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
            if patch.cap_to_natural_size.is_none() {
                self.cap_to_natural_size = false;
            }
        }
        if let Some(v) = patch.cap_to_natural_size {
            self.cap_to_natural_size = v;
        }
        if let Some(v) = patch.caption_override {
            self.caption_override = v;
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.width_percent.is_finite() || !(5.0..=100.0).contains(&self.width_percent) {
            return Err(format!(
                "image width_percent must be between 5 and 100 (got {})",
                self.width_percent
            ));
        }
        if !self.contrast.is_finite() || !(0.1..=5.0).contains(&self.contrast) {
            return Err(format!(
                "image contrast must be between 0.1 and 5.0 (got {})",
                self.contrast
            ));
        }
        if !self.brightness.is_finite() || !(-1.0..=1.0).contains(&self.brightness) {
            return Err(format!(
                "image brightness must be between -1.0 and 1.0 (got {})",
                self.brightness
            ));
        }
        if let Some(ref cap) = self.caption_override {
            validate_text_field(cap, "caption_override", 500)?;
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
        }
    }
}

/// Craft-first physical typography specification (defaults to A5 trim for A4 folio binding).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSpec {
    pub trim_width_mm: f64,
    pub trim_height_mm: f64,
    pub margin_inner_mm: f64,
    pub margin_outer_mm: f64,
    pub margin_top_mm: f64,
    pub margin_bottom_mm: f64,
    pub font_family: String,
    pub font_size_pt: f64,
    pub leading_pt: f64,
    pub indent_em: f64,
    #[serde(default)]
    pub text_direction: TextDirection,
    #[serde(default)]
    pub page_direction: PageDirection,
    #[serde(default)]
    pub chapter_start: ChapterStart,
    #[serde(default = "default_chapter_break_space")]
    pub chapter_break_space_mm: f64,
    #[serde(default = "default_chapter_top_space")]
    pub chapter_top_space_mm: f64,
    #[serde(default)]
    pub chapter_heading_style: ChapterHeadingStyle,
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
    #[serde(default)]
    pub folio_position: FolioPosition,
    pub scene_break_glyph: String,
    /// Optional custom fleuron / ornament image asset for scene breaks.
    #[serde(default)]
    pub scene_break_asset: Option<AssetId>,
    /// Target height in mm for custom scene-break ornament images (default `10.0`, range `4.0..=35.0`).
    #[serde(default = "default_scene_break_height_mm")]
    pub scene_break_height_mm: f64,
    /// Optional external full-page artwork replacing the auto-generated typographic Title page.
    #[serde(default)]
    pub title_page_asset: Option<AssetId>,
    /// Optional external full-page artwork replacing specific Book/Part/Volume half-title divider pages.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub divider_page_assets: BTreeMap<NodeId, AssetId>,
    /// Append a closing / End-of-Volume page after the final chapter (default `false`).
    #[serde(default)]
    pub include_end_page: bool,
    /// Optional heading for the End-of-Volume page (defaults to `End of <subtitle>` or `End of <title>`).
    #[serde(default)]
    pub end_page_title: Option<String>,
    /// Optional secondary line / colophon note for the End-of-Volume page.
    #[serde(default)]
    pub end_page_subtitle: Option<String>,
    /// Optional external full-page artwork replacing the typographic End-of-Volume page.
    #[serde(default)]
    pub end_page_asset: Option<AssetId>,
    pub drop_cap: DropCapStyle,
    pub chapter_overrides: BTreeMap<NodeId, ChapterOverride>,
    /// Per-block indices wrapped in Typst `block(sticky: true)` to keep a paragraph, heading,
    /// or scene break attached to the following block (manual widow/orphan fine-tuning).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keep_with_next_blocks: BTreeMap<NodeId, BTreeSet<usize>>,
}

impl LayoutSpec {
    pub fn validate(
        &self,
        work_assets: Option<&AssetStore>,
        custom_assets: Option<&AssetStore>,
    ) -> Result<(), String> {
        if !self.trim_width_mm.is_finite() || !(50.0..=500.0).contains(&self.trim_width_mm) {
            return Err(format!(
                "trim_width_mm must be between 50 and 500 mm (got {})",
                self.trim_width_mm
            ));
        }
        if !self.trim_height_mm.is_finite() || !(50.0..=600.0).contains(&self.trim_height_mm) {
            return Err(format!(
                "trim_height_mm must be between 50 and 600 mm (got {})",
                self.trim_height_mm
            ));
        }
        for (name, val) in [
            ("margin_inner_mm", self.margin_inner_mm),
            ("margin_outer_mm", self.margin_outer_mm),
            ("margin_top_mm", self.margin_top_mm),
            ("margin_bottom_mm", self.margin_bottom_mm),
        ] {
            if !val.is_finite() || val < 0.0 {
                return Err(format!("{name} must be finite and >= 0 (got {val})"));
            }
        }
        if self.margin_inner_mm + self.margin_outer_mm > self.trim_width_mm - 20.0 {
            return Err(format!(
                "horizontal margins ({} + {} mm) leave less than 20 mm text width on {} mm trim",
                self.margin_inner_mm, self.margin_outer_mm, self.trim_width_mm
            ));
        }
        if self.margin_top_mm + self.margin_bottom_mm > self.trim_height_mm - 20.0 {
            return Err(format!(
                "vertical margins ({} + {} mm) leave less than 20 mm text height on {} mm trim",
                self.margin_top_mm, self.margin_bottom_mm, self.trim_height_mm
            ));
        }
        if !self.font_size_pt.is_finite() || !(4.0..=72.0).contains(&self.font_size_pt) {
            return Err(format!(
                "font_size_pt must be between 4 and 72 pt (got {})",
                self.font_size_pt
            ));
        }
        if !self.leading_pt.is_finite()
            || self.leading_pt < self.font_size_pt
            || self.leading_pt > self.font_size_pt * 4.0
        {
            return Err(format!(
                "leading_pt ({}) must be between font_size_pt ({}) and 4x font_size_pt",
                self.leading_pt, self.font_size_pt
            ));
        }
        if !self.indent_em.is_finite() || !(0.0..=10.0).contains(&self.indent_em) {
            return Err(format!(
                "indent_em must be between 0 and 10 em (got {})",
                self.indent_em
            ));
        }
        if !self.chapter_break_space_mm.is_finite()
            || !(0.0..=100.0).contains(&self.chapter_break_space_mm)
        {
            return Err(format!(
                "chapter_break_space_mm must be between 0 and 100 mm (got {})",
                self.chapter_break_space_mm
            ));
        }
        if !self.chapter_top_space_mm.is_finite()
            || !(0.0..=120.0).contains(&self.chapter_top_space_mm)
        {
            return Err(format!(
                "chapter_top_space_mm must be between 0 and 120 mm (got {})",
                self.chapter_top_space_mm
            ));
        }
        validate_text_field(&self.font_family, "font_family", 160)?;
        validate_text_field(&self.scene_break_glyph, "scene_break_glyph", 64)?;
        if !self.scene_break_height_mm.is_finite()
            || !(4.0..=35.0).contains(&self.scene_break_height_mm)
        {
            return Err(format!(
                "scene_break_height_mm must be between 4 and 35 mm (got {})",
                self.scene_break_height_mm
            ));
        }
        if let Some(ref end_t) = self.end_page_title {
            validate_text_field(end_t, "end_page_title", 300)?;
        }
        if let Some(ref end_sub) = self.end_page_subtitle {
            validate_text_field(end_sub, "end_page_subtitle", 500)?;
        }
        let asset_exists = |aid: &AssetId| -> bool {
            work_assets.is_some_and(|s| s.get(aid).is_some())
                || custom_assets.is_some_and(|s| s.get(aid).is_some())
        };
        if let Some(ref aid) = self.scene_break_asset
            && (work_assets.is_some() || custom_assets.is_some())
            && !asset_exists(aid)
        {
            return Err(format!(
                "scene_break_asset '{}' not found in project",
                aid.0
            ));
        }
        if let Some(ref aid) = self.title_page_asset
            && (work_assets.is_some() || custom_assets.is_some())
            && !asset_exists(aid)
        {
            return Err(format!("title_page_asset '{}' not found in project", aid.0));
        }
        if let Some(ref aid) = self.end_page_asset
            && (work_assets.is_some() || custom_assets.is_some())
            && !asset_exists(aid)
        {
            return Err(format!("end_page_asset '{}' not found in project", aid.0));
        }
        if work_assets.is_some() || custom_assets.is_some() {
            for (nid, aid) in &self.divider_page_assets {
                if !asset_exists(aid) {
                    return Err(format!(
                        "divider_page_assets[{}] asset '{}' not found in project",
                        nid.0, aid.0
                    ));
                }
            }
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
                if !(2..=5).contains(lines) {
                    return Err(format!(
                        "drop_cap.lines must be between 2 and 5 (got {lines})"
                    ));
                }
                if !gap_mm.is_finite() || !(0.0..=20.0).contains(gap_mm) {
                    return Err(format!(
                        "drop_cap.gap_mm must be between 0 and 20 mm (got {gap_mm})"
                    ));
                }
            }
            DropCapStyle::WoodcutImages {
                assets_by_letter,
                lines,
                gap_mm,
            } => {
                if !(2..=5).contains(lines) {
                    return Err(format!(
                        "drop_cap.lines must be between 2 and 5 (got {lines})"
                    ));
                }
                if !gap_mm.is_finite() || !(0.0..=20.0).contains(gap_mm) {
                    return Err(format!(
                        "drop_cap.gap_mm must be between 0 and 20 mm (got {gap_mm})"
                    ));
                }
                if work_assets.is_some() || custom_assets.is_some() {
                    for (ch, aid) in assets_by_letter {
                        if !asset_exists(aid) {
                            return Err(format!(
                                "drop_cap woodcut asset '{}' for letter '{ch}' not found in project",
                                aid.0
                            ));
                        }
                    }
                }
            }
        }
        for (nid, ov) in &self.chapter_overrides {
            if !ov.leading_delta_pt.is_finite() || !(-4.0..=4.0).contains(&ov.leading_delta_pt) {
                return Err(format!(
                    "chapter_overrides[{}].leading_delta_pt must be between -4 and 4 pt (got {})",
                    nid.0, ov.leading_delta_pt
                ));
            }
            if !ov.tracking_em.is_finite() || !(-0.1..=0.2).contains(&ov.tracking_em) {
                return Err(format!(
                    "chapter_overrides[{}].tracking_em must be between -0.1 and 0.2 em (got {})",
                    nid.0, ov.tracking_em
                ));
            }
            if let Some(ref aid) = ov.drop_cap_asset
                && (work_assets.is_some() || custom_assets.is_some())
                && !asset_exists(aid)
            {
                return Err(format!(
                    "chapter_overrides[{}].drop_cap_asset '{}' not found in project",
                    nid.0, aid.0
                ));
            }
        }
        Ok(())
    }
}

impl Default for LayoutSpec {
    fn default() -> Self {
        Self {
            trim_width_mm: 148.0,
            trim_height_mm: 210.0,
            margin_inner_mm: 18.0,
            margin_outer_mm: 14.0,
            margin_top_mm: 16.0,
            margin_bottom_mm: 18.0,
            font_family: "Liberation Serif".to_string(),
            font_size_pt: 10.0,
            leading_pt: 13.5,
            indent_em: 1.2,
            text_direction: TextDirection::Ltr,
            page_direction: PageDirection::Ltr,
            chapter_start: ChapterStart::Recto,
            chapter_break_space_mm: default_chapter_break_space(),
            chapter_top_space_mm: default_chapter_top_space(),
            chapter_heading_style: ChapterHeadingStyle::Centered,
            include_title_page: true,
            justify: true,
            hyphenate: true,
            widow_orphan_control: true,
            running_headers: true,
            folio_position: FolioPosition::BottomCenter,
            scene_break_glyph: "* * *".to_string(),
            scene_break_asset: None,
            scene_break_height_mm: default_scene_break_height_mm(),
            title_page_asset: None,
            divider_page_assets: BTreeMap::new(),
            include_end_page: false,
            end_page_title: None,
            end_page_subtitle: None,
            end_page_asset: None,
            drop_cap: DropCapStyle::None,
            chapter_overrides: BTreeMap::new(),
            keep_with_next_blocks: BTreeMap::new(),
        }
    }
}

/// One physical bindable volume — strictly decoupled from the literary hierarchy.
/// Can span any chosen subset of literary nodes (including splitting inside a literary volume).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicalBook {
    pub id: u32,
    pub title: String,
    pub subtitle: Option<String>,
    pub author_line: Option<String>,
    pub node_ids: Vec<NodeId>,
    #[serde(default)]
    pub toc: TocConfig,
    pub layout: LayoutSpec,
    #[serde(default)]
    pub imposition: ImpositionSpec,
    #[serde(default = "default_caliper")]
    pub paper_caliper_mm: f64,
}

fn default_caliper() -> f64 {
    DEFAULT_PAPER_CALIPER_MM
}

/// Origin format of the loaded project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Reflowable literary source (e.g. EPUB) supporting full structure, text editing,
    /// typesetting, and signature imposition.
    #[default]
    Epub,
    /// Pre-typeset PDF imported directly for signature imposition and print preparation.
    Pdf,
}

/// Inspected page geometry of an imported pre-typeset PDF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PdfSourceInfo {
    pub page_count: usize,
    pub page_width_mm: f64,
    pub page_height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_page_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_page_height_mm: Option<f64>,
    #[serde(default)]
    pub mixed_page_sizes: bool,
}

impl PdfSourceInfo {
    /// Maximum effective page width across all pages in the source PDF.
    pub fn effective_max_width_mm(&self) -> f64 {
        self.max_page_width_mm
            .unwrap_or(self.page_width_mm)
            .max(self.page_width_mm)
    }

    /// Maximum effective page height across all pages in the source PDF.
    pub fn effective_max_height_mm(&self) -> f64 {
        self.max_page_height_mm
            .unwrap_or(self.page_height_mm)
            .max(self.page_height_mm)
    }
}

/// Complete portable Quire project (source literary tree or pre-typeset PDF + physical volumes + craft overrides).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: String,
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf_source: Option<PdfSourceInfo>,
    /// Raw bytes of an imported pre-typeset PDF (stored as `source.pdf` in `.quire` archives).
    #[serde(skip)]
    pub source_pdf: Option<Vec<u8>>,
    pub work: Work,
    pub volumes: Vec<PhysicalBook>,
    pub custom_assets: AssetStore,
    /// User-registered font files referenced by this project's typography (populated on `.quire`
    /// archive export so archives remain portable across Native and Browser WASM without bundling
    /// system/default fonts).
    #[serde(default, skip_serializing_if = "AssetStore::is_empty")]
    pub custom_fonts: AssetStore,
    #[serde(default)]
    pub image_overrides: BTreeMap<AssetId, ImageSpec>,
}

fn is_supported_archive_version(version: &str) -> bool {
    let mut parts = version.split('.');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let hotfix_ok = match parts.next() {
        None => true,
        Some(h) => !h.is_empty() && h.chars().all(|c| c.is_ascii_digit()) && parts.next().is_none(),
    };
    if !hotfix_ok {
        return false;
    }
    let Ok(year) = y.parse::<u32>() else {
        return false;
    };
    let Ok(month) = m.parse::<u32>() else {
        return false;
    };
    let Ok(day) = d.parse::<u32>() else {
        return false;
    };
    (2024..=2040).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

impl Project {
    /// Initializes a single-volume default project containing all non-boilerplate reading-order
    /// nodes (preserving real Preface, Author's Note, Glossary, Afterword, and Chapters).
    pub fn from_work(work: Work) -> Self {
        let node_ids = work.default_book_node_ids();
        let eff_lang = work.effective_language().unwrap_or("");
        let (text_direction, page_direction) = if work.source_writing_mode
            == Some(SourceWritingMode::HorizontalRtl)
            || is_rtl_language(eff_lang)
        {
            (TextDirection::Rtl, PageDirection::Rtl)
        } else if work.source_page_direction == Some(PageDirection::Rtl) {
            (TextDirection::Ltr, PageDirection::Rtl)
        } else {
            (TextDirection::Ltr, PageDirection::Ltr)
        };
        let layout = LayoutSpec {
            text_direction,
            page_direction,
            ..LayoutSpec::default()
        };
        let imposition = ImpositionSpec {
            page_direction,
            ..ImpositionSpec::default()
        };
        let default_book = PhysicalBook {
            id: 1,
            title: work.metadata.title.clone(),
            subtitle: None,
            author_line: work.metadata.authors.first().cloned(),
            node_ids,
            toc: TocConfig::default(),
            layout,
            imposition,
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        Self {
            version: QUIRE_VERSION.to_string(),
            source_kind: SourceKind::Epub,
            pdf_source: None,
            source_pdf: None,
            work,
            volumes: vec![default_book],
            custom_assets: AssetStore::default(),
            custom_fonts: AssetStore::default(),
            image_overrides: BTreeMap::new(),
        }
    }

    /// Initializes a single-volume imposition project from an imported pre-typeset PDF.
    pub fn from_pdf(
        title: String,
        authors: Vec<String>,
        page_direction: Option<PageDirection>,
        import_warnings: Vec<String>,
        pdf_info: PdfSourceInfo,
        pdf_bytes: Vec<u8>,
    ) -> Self {
        let eff_dir = page_direction.unwrap_or(PageDirection::Ltr);
        let work = Work {
            metadata: WorkMetadata {
                title: title.clone(),
                authors: authors.clone(),
                language: None,
                identifier: None,
            },
            tree: Vec::new(),
            assets: AssetStore::default(),
            source_page_direction: page_direction,
            source_writing_mode: None,
            detected_language: None,
            import_warnings,
        };
        let layout = LayoutSpec {
            page_direction: eff_dir,
            ..LayoutSpec::default()
        };
        let imposition = ImpositionSpec {
            page_direction: eff_dir,
            ..ImpositionSpec::default()
        };
        let default_book = PhysicalBook {
            id: 1,
            title,
            subtitle: None,
            author_line: authors.into_iter().next(),
            node_ids: Vec::new(),
            toc: TocConfig::default(),
            layout,
            imposition,
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        Self {
            version: QUIRE_VERSION.to_string(),
            source_kind: SourceKind::Pdf,
            pdf_source: Some(pdf_info),
            source_pdf: Some(pdf_bytes),
            work,
            volumes: vec![default_book],
            custom_assets: AssetStore::default(),
            custom_fonts: AssetStore::default(),
            image_overrides: BTreeMap::new(),
        }
    }

    pub fn is_pdf(&self) -> bool {
        self.source_kind == SourceKind::Pdf
    }

    /// Returns the set of `AssetId`s actually referenced by this project's volumes, blocks,
    /// or `image_overrides` so `.quire` archive export omits unused local library assets.
    pub fn referenced_custom_asset_ids(&self) -> HashSet<AssetId> {
        fn collect_block_images(blocks: &[Block], out: &mut HashSet<AssetId>) {
            for b in blocks {
                match b {
                    Block::Image { asset_id, .. } => {
                        out.insert(asset_id.clone());
                    }
                    Block::BlockQuote(inner) => collect_block_images(inner, out),
                    _ => {}
                }
            }
        }
        fn walk_tree(nodes: &[LiteraryNode], out: &mut HashSet<AssetId>) {
            for n in nodes {
                collect_block_images(&n.blocks, out);
                walk_tree(&n.children, out);
            }
        }

        let mut refs = HashSet::new();
        walk_tree(&self.work.tree, &mut refs);
        for aid in self.image_overrides.keys() {
            if self.custom_assets.get(aid).is_some() {
                refs.insert(aid.clone());
            }
        }
        for vol in &self.volumes {
            if let Some(ref aid) = vol.layout.scene_break_asset {
                refs.insert(aid.clone());
            }
            if let Some(ref aid) = vol.layout.title_page_asset {
                refs.insert(aid.clone());
            }
            if let Some(ref aid) = vol.layout.end_page_asset {
                refs.insert(aid.clone());
            }
            for aid in vol.layout.divider_page_assets.values() {
                refs.insert(aid.clone());
            }
            if let DropCapStyle::WoodcutImages {
                assets_by_letter, ..
            } = &vol.layout.drop_cap
            {
                for aid in assets_by_letter.values() {
                    refs.insert(aid.clone());
                }
            }
            for ov in vol.layout.chapter_overrides.values() {
                if let Some(ref aid) = ov.drop_cap_asset {
                    refs.insert(aid.clone());
                }
            }
        }
        refs
    }

    /// Returns the lowercased set of font families referenced by any volume's body typography
    /// or typographic drop cap.
    pub fn referenced_font_families(&self) -> HashSet<String> {
        let mut fams = HashSet::new();
        for vol in &self.volumes {
            let body = vol.layout.font_family.trim();
            if !body.is_empty() {
                fams.insert(body.to_ascii_lowercase());
            }
            if let DropCapStyle::Typographic {
                font_family: Some(ref dc_font),
                ..
            } = vol.layout.drop_cap
            {
                let trimmed = dc_font.trim();
                if !trimmed.is_empty() {
                    fams.insert(trimmed.to_ascii_lowercase());
                }
            }
        }
        fams
    }

    pub fn validate(&self) -> Result<(), String> {
        if !is_supported_archive_version(&self.version) {
            return Err(format!(
                "unsupported or invalid project archive version '{}' (expected CalVer YYYY.MM.DD)",
                self.version
            ));
        }
        if self.volumes.is_empty() {
            return Err("project must contain at least one physical volume".into());
        }
        if self.source_kind == SourceKind::Pdf {
            if self.volumes.len() != 1 {
                return Err(format!(
                    "PDF project must contain exactly one physical volume (got {})",
                    self.volumes.len()
                ));
            }
            let Some(ref info) = self.pdf_source else {
                return Err("PDF project is missing pdf_source metadata".into());
            };
            if info.page_count == 0 || info.page_count > crate::impose::MAX_PAGE_RANGE_PAGES {
                return Err(format!(
                    "PDF project page_count must be between 1 and {} (got {})",
                    crate::impose::MAX_PAGE_RANGE_PAGES,
                    info.page_count
                ));
            }
            if !info.page_width_mm.is_finite()
                || info.page_width_mm <= 0.0
                || !info.page_height_mm.is_finite()
                || info.page_height_mm <= 0.0
                || info
                    .max_page_width_mm
                    .is_some_and(|v| !v.is_finite() || v <= 0.0)
                || info
                    .max_page_height_mm
                    .is_some_and(|v| !v.is_finite() || v <= 0.0)
            {
                return Err("PDF project page dimensions must be finite and positive".into());
            }
            if self.source_pdf.as_ref().is_none_or(Vec::is_empty) {
                return Err("PDF project is missing source PDF bytes".into());
            }
        }
        fn check_unique_node_ids(
            nodes: &[LiteraryNode],
            seen: &mut HashSet<NodeId>,
        ) -> Result<(), String> {
            for node in nodes {
                if !seen.insert(node.id) {
                    return Err(format!("duplicate node_id {} in work tree", node.id.0));
                }
                check_unique_node_ids(&node.children, seen)?;
            }
            Ok(())
        }
        let mut seen_tree_ids = HashSet::new();
        check_unique_node_ids(&self.work.tree, &mut seen_tree_ids)?;
        for (aid, spec) in &self.image_overrides {
            if self.work.assets.get(aid).is_none() && self.custom_assets.get(aid).is_none() {
                return Err(format!(
                    "image_overrides references unknown asset '{}'",
                    aid.0
                ));
            }
            spec.validate()?;
        }
        let mut seen_vol_ids = std::collections::HashSet::with_capacity(self.volumes.len());
        let mut seen_across_books = std::collections::HashSet::new();
        for vol in &self.volumes {
            if !seen_vol_ids.insert(vol.id) {
                return Err(format!("duplicate physical volume id {}", vol.id));
            }
            if !vol.paper_caliper_mm.is_finite() || !(0.04..=0.4).contains(&vol.paper_caliper_mm) {
                return Err(format!(
                    "volume {} paper_caliper_mm must be between 0.04 and 0.4 mm (got {})",
                    vol.id, vol.paper_caliper_mm
                ));
            }
            vol.toc.validate()?;
            vol.layout
                .validate(Some(&self.work.assets), Some(&self.custom_assets))?;
            vol.imposition.validate()?;
            for &nid in vol.layout.chapter_overrides.keys() {
                if self.work.find_node(nid).is_none() {
                    return Err(format!(
                        "volume {} chapter_overrides references unknown node_id {}",
                        vol.id, nid.0
                    ));
                }
            }
            for &nid in vol.layout.divider_page_assets.keys() {
                if self.work.find_node(nid).is_none() {
                    return Err(format!(
                        "volume {} divider_page_assets references unknown node_id {}",
                        vol.id, nid.0
                    ));
                }
            }
            for (&nid, indices) in &vol.layout.keep_with_next_blocks {
                let Some(node) = self.work.find_node(nid) else {
                    return Err(format!(
                        "volume {} keep_with_next_blocks references unknown node_id {}",
                        vol.id, nid.0
                    ));
                };
                for &idx in indices {
                    if idx >= node.blocks.len() {
                        return Err(format!(
                            "volume {} keep_with_next_blocks node {} block index {} out of bounds (len {})",
                            vol.id,
                            nid.0,
                            idx,
                            node.blocks.len()
                        ));
                    }
                }
            }
            if self.source_kind == SourceKind::Pdf {
                if !vol.node_ids.is_empty() {
                    return Err(format!(
                        "PDF volume {} must not reference literary node_ids",
                        vol.id
                    ));
                }
                continue;
            }
            if vol.node_ids.is_empty() {
                return Err(format!("volume {} has empty node_ids", vol.id));
            }
            let expanded = self.work.expand_node_ids(&vol.node_ids)?;
            if expanded.is_empty() {
                return Err(format!("volume {} resolved to zero content nodes", vol.id));
            }
            let mut seen_in_vol = std::collections::HashSet::with_capacity(expanded.len());
            for nid in expanded {
                if !seen_in_vol.insert(nid) {
                    return Err(format!(
                        "volume {} contains duplicate node_id {}",
                        vol.id, nid.0
                    ));
                }
                if !seen_across_books.insert(nid) {
                    return Err(format!(
                        "node_id {} appears in more than one physical volume (overlapping splits)",
                        nid.0
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn volume(&self, id: u32) -> Option<&PhysicalBook> {
        self.volumes.iter().find(|v| v.id == id)
    }

    /// Leaf nodes printed in any physical volume, in reading order.
    pub fn included_leaf_ids(&self) -> Vec<NodeId> {
        let included = self.included_leaf_set();
        self.work
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .filter(|id| included.contains(id))
            .collect()
    }

    fn included_leaf_set(&self) -> HashSet<NodeId> {
        self.volumes
            .iter()
            .flat_map(|v| self.volume_leaf_ids(v))
            .collect()
    }

    fn volume_leaf_ids(&self, book: &PhysicalBook) -> Vec<NodeId> {
        self.work
            .expand_node_ids(&book.node_ids)
            .unwrap_or_else(|_| book.node_ids.clone())
    }

    /// Literary containers (Volume / Part / Book) that `volume_id` continues instead of opening.
    /// A container opens in the volume that holds its first included leaf in reading order. Any
    /// other volume that holds part of it is a continuation and must not repeat its half-title
    /// divider page. Leaves excluded from every volume are ignored.
    pub fn containers_continued_in(&self, volume_id: u32) -> BTreeSet<NodeId> {
        fn walk(
            nodes: &[LiteraryNode],
            included: &HashSet<NodeId>,
            in_book: &HashSet<NodeId>,
            path: &mut Vec<NodeId>,
            first_leaf: &mut BTreeMap<NodeId, NodeId>,
            touched: &mut BTreeSet<NodeId>,
        ) {
            for node in nodes {
                let is_leaf = !node.blocks.is_empty() || node.children.is_empty();
                if is_leaf && included.contains(&node.id) {
                    // A container with its own text is a leaf of itself.
                    let owner = (!node.children.is_empty()).then_some(node.id);
                    for &container in path.iter().chain(owner.iter()) {
                        first_leaf.entry(container).or_insert(node.id);
                        if in_book.contains(&node.id) {
                            touched.insert(container);
                        }
                    }
                }
                path.push(node.id);
                walk(&node.children, included, in_book, path, first_leaf, touched);
                path.pop();
            }
        }

        let Some(book) = self.volume(volume_id) else {
            return BTreeSet::new();
        };
        let in_book: HashSet<NodeId> = self.volume_leaf_ids(book).into_iter().collect();
        let included = self.included_leaf_set();
        let mut first_leaf = BTreeMap::new();
        let mut touched = BTreeSet::new();
        walk(
            &self.work.tree,
            &included,
            &in_book,
            &mut Vec::new(),
            &mut first_leaf,
            &mut touched,
        );
        touched
            .into_iter()
            .filter(|c| {
                first_leaf
                    .get(c)
                    .is_some_and(|leaf| !in_book.contains(leaf))
            })
            .collect()
    }

    pub fn volume_mut(&mut self, id: u32) -> Option<&mut PhysicalBook> {
        self.volumes.iter_mut().find(|v| v.id == id)
    }
}
