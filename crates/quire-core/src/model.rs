use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::impose::ImpositionSpec;

/// CalVer display version (`YYYY.MM.DD`).
pub const QUIRE_VERSION: &str = "2026.11.24";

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Inline {
    Text(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Superscript(String),
    LineBreak,
}

impl Inline {
    pub fn plain_text(&self, out: &mut String) {
        match self {
            Inline::Text(s) | Inline::Superscript(s) => out.push_str(s),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                for c in children {
                    c.plain_text(out);
                }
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
    Image {
        asset_id: AssetId,
        alt: String,
        caption: Option<String>,
    },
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
            Block::Image {
                asset_id,
                alt,
                caption,
            } => {
                buf.push_str(&format!("[Image: {}]", asset_id.0));
                if !alt.is_empty() {
                    buf.push(' ');
                    buf.push_str(alt);
                }
                if let Some(c) = caption {
                    buf.push_str(" — ");
                    buf.push_str(c);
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
                buf.split_whitespace().count()
            }
            Block::SceneBreak => 0,
            Block::BlockQuote(blocks) => blocks.iter().map(Block::word_count).sum(),
            Block::Image { caption, .. } => caption
                .as_deref()
                .map(|c| c.split_whitespace().count())
                .unwrap_or(0),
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
}

impl Work {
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

    /// Returns the literary ancestor trail (e.g. `["Volume 1: Clown"]`) for a node.
    pub fn ancestor_titles(&self, target: NodeId) -> Vec<String> {
        fn walk(nodes: &[LiteraryNode], target: NodeId, path: &mut Vec<String>) -> bool {
            for node in nodes {
                if node.id == target {
                    return true;
                }
                path.push(node.title.clone());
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// User-supplied chapter-initial / drop-cap mechanism (no bundled ornament bloat).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DropCapStyle {
    #[default]
    None,
    /// Typographic drop-cap rendered with either the body font or a user-supplied display font.
    Typographic {
        font_family: Option<String>,
        lines: u8,
        gap_mm: f64,
    },
    /// User-supplied woodcut/historiated initial images mapped by uppercase letter (`A`..`Z`).
    WoodcutImages {
        assets_by_letter: BTreeMap<char, AssetId>,
        lines: u8,
        gap_mm: f64,
    },
}

/// Reversible per-chapter typography nudges (e.g. pulling back a 2-line trailing page).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpec {
    #[serde(default)]
    pub placement: ImagePlacement,
    /// Convert to 8-bit grayscale for crisp B&W laser printing.
    #[serde(default)]
    pub grayscale: bool,
    /// Linear contrast multiplier (`1.0` = unchanged, `> 1.0` = punchier black/white).
    #[serde(default = "default_one_f32")]
    pub contrast: f32,
    /// Brightness offset in `[-1.0, 1.0]` (`0.0` = unchanged).
    #[serde(default)]
    pub brightness: f32,
    /// Width percentage of body column for `Inline` placement (default `85.0`).
    #[serde(default = "default_width_percent")]
    pub width_percent: f64,
    #[serde(default)]
    pub caption_override: Option<String>,
}

fn default_one_f32() -> f32 {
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

impl Default for ImageSpec {
    fn default() -> Self {
        Self {
            placement: ImagePlacement::Inline,
            grayscale: false,
            contrast: 1.0,
            brightness: 0.0,
            width_percent: 85.0,
            caption_override: None,
        }
    }
}

/// Craft-first physical typography specification (defaults to A5 trim for A4 folio binding).
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub drop_cap: DropCapStyle,
    pub chapter_overrides: BTreeMap<NodeId, ChapterOverride>,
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
            drop_cap: DropCapStyle::None,
            chapter_overrides: BTreeMap::new(),
        }
    }
}

/// One physical bindable volume — strictly decoupled from the literary hierarchy.
/// Can span any chosen subset of literary nodes (including splitting inside a literary volume).
#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// Complete portable Quire project (source literary tree + physical volumes + craft overrides).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: String,
    pub work: Work,
    pub volumes: Vec<PhysicalBook>,
    pub custom_assets: AssetStore,
    #[serde(default)]
    pub image_overrides: BTreeMap<AssetId, ImageSpec>,
}

impl Project {
    /// Initializes a single-volume default project containing all `Chapter` nodes.
    pub fn from_work(work: Work) -> Self {
        let chapter_ids: Vec<NodeId> = work.chapter_nodes().into_iter().map(|n| n.id).collect();
        let node_ids = if chapter_ids.is_empty() {
            work.reading_order_nodes()
                .into_iter()
                .map(|n| n.id)
                .collect()
        } else {
            chapter_ids
        };
        let default_book = PhysicalBook {
            id: 1,
            title: work.metadata.title.clone(),
            subtitle: None,
            author_line: work.metadata.authors.first().cloned(),
            node_ids,
            toc: TocConfig::default(),
            layout: LayoutSpec::default(),
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        Self {
            version: QUIRE_VERSION.to_string(),
            work,
            volumes: vec![default_book],
            custom_assets: AssetStore::default(),
            image_overrides: BTreeMap::new(),
        }
    }

    pub fn volume(&self, id: u32) -> Option<&PhysicalBook> {
        self.volumes.iter().find(|v| v.id == id)
    }

    pub fn volume_mut(&mut self, id: u32) -> Option<&mut PhysicalBook> {
        self.volumes.iter_mut().find(|v| v.id == id)
    }
}
