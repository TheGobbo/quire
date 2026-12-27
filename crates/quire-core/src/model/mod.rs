mod binding;
pub mod bounds;
pub mod imposition;
mod language;
pub(crate) use language::{is_unspaced_char, is_unspaced_cjk};
pub mod layout;
mod lenient;
pub mod lines;
mod page_range;
pub mod work;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::{RangeUnit, SpecError};
use bounds::BOUNDS;

pub use bounds::{
    ChapterOverrideBounds, ChapterSplitBounds, CompileBounds, CompileLimits, ContractBounds,
    EditBounds, ImageBounds, ImportBounds, ImpositionBounds, IntBound, LayoutBounds,
    MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES, NudgeBounds, NumericBound, PageArtworkBounds,
    PageDesignBounds, PageOrnamentBounds,
};

pub(crate) use imposition::parse_page_range_segments;
pub use imposition::{
    BlankPlacement, CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec,
    MAX_CREEP_MM, MAX_CUSTOM_SIGNATURES, MAX_FLYLEAVES, MAX_PAGE_RANGE_PAGES,
    MAX_PREVIEW_LOGICAL_PAGES, MAX_SEWING_STATIONS, MAX_SHEETS_PER_SIGNATURE, MAX_SOURCE_PDF_BYTES,
    MarkLineStyle, MarkTone, PagePositioning, ScalingMode, SewingMarkStyle, SewingMarksMode,
    SewingMarksSpec, SignaturePlan, SourceRotation, TRIM_MIN_MARGIN_MM, validate_page_range_syntax,
};
pub(crate) use language::typst_lang;
pub use language::{
    BookLanguage, is_cjk_traditionally_vertical_language, is_rtl_language, names_no_language,
    normalize_language_tag, primary_lang_subtag,
};
pub use layout::{
    AccentTargets, AccentTargetsPatch, AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart,
    ChapterHeadingOrnamentPosition, ChapterHeadingStyle, ChapterLabelMode, ChapterOverride,
    ChapterStart, DropCapStyle, ImageAlignment, ImagePlacement, ImageRotation, ImageSpec,
    ImageSpecPatch, LayoutSpec, MAX_IMAGE_CAPTION_CHARS, MAX_OCCURRENCE_CAPTION_OVERRIDES,
    MarginAnchor, OpeningLeadIn, OpeningLeadInStyle, PageArtworkFit, PageArtworkFraming,
    PageArtworkFramingPatch, PageDirection, PageNumberPosition, PageNumberStart, PageOrnamentPatch,
    PageOrnamentSpec, PageSizeMode, RunningHeadRecto, SourceWritingMode, TextCase, TextDirection,
    TocConfig, TocStyle, TrimPreset, format_f64_compact, initial_asset_letter, normalize_hex_color,
    validate_text_field,
};
pub(crate) use layout::{
    TitleOrnament, checked_language_tag, deserialize_double_option, ornament_id,
};
pub use lines::{
    LastLineMeasure, TAB_STOP_COLUMNS, code_language_hint, display_columns, expand_tabs,
    expanded_tabs_len, is_verse_paragraph, last_line_columns, next_tab_stop, normalize_inlines,
    normalize_preformatted, plain_lines, preformatted_inlines, preformatted_plain_text,
    split_inline_lines, trim_blank_edge_lines,
};
pub(crate) use lines::{expand_tabs_from, has_non_blank_line_content, split_newlines};
pub(crate) use page_range::{ParsedPageRange, RangeLimit, select_page_range};
pub use work::{
    Asset, AssetId, AssetStore, Block, Caption, ChapterLabelWord, ChapterNumbers, Inline,
    LiteraryNode, MAX_TREE_DEPTH, NodeId, NodeKind, OrderedListStyle, PlainInlineSpan,
    PlainSpanKind, ScriptWordCounter, SharedBytes, SourceFormat, TextAlign, Work, WorkMetadata,
    auto_exclusion_reason, collect_plain_inline_spans, count_inline_words, count_script_words,
    has_visible_text, image_source_caption, inlines_have_visible_content,
    is_auto_excluded_boilerplate, is_short_figure_caption,
};
pub(crate) use work::{format_image_plain_text, is_title_page_title};

/// ISO CalVer display version (`YYYY.MM.DD` or `YYYY.MM.DD.N`), derived by `build.rs` from the
/// workspace `Cargo.toml` version (`YYYY.M.D` or `YYYY.M.D+N`).
pub const QUIRE_VERSION: &str = env!("QUIRE_CALVER");

/// Default uncoated 80gsm book paper leaf caliper in millimeters (~0.105 mm per leaf).
pub const DEFAULT_PAPER_CALIPER_MM: f64 = 0.105;

/// PostScript points per millimeter (72 pt / 25.4 mm).
pub const MM_TO_PT: f64 = 72.0 / 25.4;

/// One physical bindable volume, decoupled from the literary hierarchy.
/// Can span any chosen subset of literary nodes (including splitting inside a literary volume).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicalBook {
    pub id: u32,
    pub title: String,
    pub subtitle: Option<String>,
    /// Only generated lines carry their source. A subtitle without a pattern is literal,
    /// including in older archives that only stored the printed line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_pattern: Option<String>,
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
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Reflowable literary source (e.g. EPUB) supporting full structure, text editing,
    /// typesetting, and signature imposition.
    #[default]
    Epub,
    /// Pre-typeset PDF imported directly for signature imposition and print preparation.
    Pdf,
}

/// Declarative capability flags for the active project source.
///
/// Returned inside `StructureReport` so Studio UI and MCP clients can gate actions
/// cleanly without branching on `source_kind === 'pdf'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ProjectCapabilities {
    pub can_edit_structure: bool,
    pub can_edit_text: bool,
    pub can_typeset: bool,
    pub can_impose: bool,
    pub can_configure_images: bool,
    pub can_split_volumes: bool,
    pub can_preview_chapter: bool,
    pub can_nudge_trailing_pages: bool,
}

impl ProjectCapabilities {
    pub const fn for_literary() -> Self {
        Self {
            can_edit_structure: true,
            can_edit_text: true,
            can_typeset: true,
            can_impose: true,
            can_configure_images: true,
            can_split_volumes: true,
            can_preview_chapter: true,
            can_nudge_trailing_pages: true,
        }
    }

    pub const fn for_pdf() -> Self {
        Self {
            can_edit_structure: false,
            can_edit_text: false,
            can_typeset: false,
            can_impose: true,
            can_configure_images: false,
            can_split_volumes: false,
            can_preview_chapter: false,
            can_nudge_trailing_pages: false,
        }
    }
}

/// Inspected page geometry of an imported pre-typeset PDF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PdfSourceInfo {
    pub page_count: usize,
    pub page_width_mm: f64,
    pub page_height_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub max_page_width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub max_page_height_mm: Option<f64>,
    #[serde(default)]
    pub mixed_page_sizes: bool,
    /// Rebuilt from the source PDF on open. Uniform books need no table.
    #[serde(skip)]
    #[cfg_attr(feature = "ts-rs", ts(skip))]
    pub(crate) page_sizes_mm: std::sync::Arc<[(f64, f64)]>,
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

/// Pre-typeset PDF source held by `ProjectSource::PreTypesetPdf`.
#[derive(Debug, Clone)]
pub struct PdfProject {
    pub title: String,
    pub authors: Vec<String>,
    pub info: PdfSourceInfo,
    pub source_page_direction: Option<PageDirection>,
    pub import_warnings: Vec<crate::diagnostics::StructuredWarning>,
    pub bytes: SharedBytes,
}

/// Discriminated project source: literary reflowable document vs. pre-typeset PDF.
#[derive(Debug, Clone)]
pub enum ProjectSource {
    Literary(Work),
    PreTypesetPdf(PdfProject),
}

impl ProjectSource {
    pub fn kind(&self) -> SourceKind {
        match self {
            Self::Literary(_) => SourceKind::Epub,
            Self::PreTypesetPdf(_) => SourceKind::Pdf,
        }
    }

    pub const fn capabilities(&self) -> ProjectCapabilities {
        match self {
            Self::Literary(_) => ProjectCapabilities::for_literary(),
            Self::PreTypesetPdf(_) => ProjectCapabilities::for_pdf(),
        }
    }

    pub fn is_pdf(&self) -> bool {
        matches!(self, Self::PreTypesetPdf(_))
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Literary(w) => &w.metadata.title,
            Self::PreTypesetPdf(p) => &p.title,
        }
    }

    pub fn authors(&self) -> &[String] {
        match self {
            Self::Literary(w) => &w.metadata.authors,
            Self::PreTypesetPdf(p) => &p.authors,
        }
    }

    pub fn source_page_direction(&self) -> Option<PageDirection> {
        match self {
            Self::Literary(w) => w.source_page_direction,
            Self::PreTypesetPdf(p) => p.source_page_direction,
        }
    }

    /// The settings a new book of this source starts with. A new project and a reset to defaults
    /// both read them, so the two cannot drift.
    pub fn book_defaults(&self) -> BookDefaults {
        let (text_direction, page_direction, toc_depth) = match self {
            Self::Literary(work) => {
                let rtl_text = work.starts_right_to_left();
                let page_direction = if rtl_text {
                    PageDirection::Rtl
                } else {
                    work.source_page_direction.unwrap_or(PageDirection::Ltr)
                };
                let text_direction = if rtl_text {
                    TextDirection::Rtl
                } else {
                    TextDirection::Ltr
                };
                // With parts, a contents page one level deep lists only the parts.
                let toc_depth = if work.has_containers() {
                    2
                } else {
                    TocConfig::default().depth
                };
                (text_direction, page_direction, toc_depth)
            }
            Self::PreTypesetPdf(pdf) => (
                TextDirection::Ltr,
                pdf.source_page_direction.unwrap_or(PageDirection::Ltr),
                TocConfig::default().depth,
            ),
        };
        let layout = match self {
            Self::Literary(_) => LayoutSpec {
                text_direction,
                page_direction,
                ..LayoutSpec::default()
            },
            // The source sets the page size, and a fixed page keeps no margin anchor.
            Self::PreTypesetPdf(_) => LayoutSpec {
                page_direction,
                page_size: PageSizeMode::Fixed,
                margin_anchor: None,
                ..LayoutSpec::default()
            },
        };
        BookDefaults {
            toc: TocConfig {
                depth: toc_depth,
                ..TocConfig::default()
            },
            layout,
            imposition: ImpositionSpec {
                page_direction,
                ..ImpositionSpec::default()
            },
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        }
    }
}

/// The settings a new book starts with, from [`ProjectSource::book_defaults`].
#[derive(Debug, Clone, PartialEq)]
pub struct BookDefaults {
    pub toc: TocConfig,
    pub layout: LayoutSpec,
    pub imposition: ImpositionSpec,
    pub paper_caliper_mm: f64,
}

/// A deliberate exclusion remains distinct from a gap in a split plan. A surviving
/// chapter identifies its book even if removing an earlier book renumbers the volumes.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct ChapterExclusions {
    pub(crate) ids: BTreeSet<NodeId>,
    pub(crate) anchors: BTreeMap<NodeId, NodeId>,
}

impl ChapterExclusions {
    pub(crate) fn exclude(&mut self, id: NodeId, anchor: Option<NodeId>) {
        self.ids.insert(id);
        self.redirect_anchor(id, anchor);
        if let Some(anchor) = anchor {
            self.anchors.insert(id, anchor);
        }
    }

    pub(crate) fn remove(&mut self, id: &NodeId) {
        self.ids.remove(id);
        self.anchors.remove(id);
    }

    pub(crate) fn redirect_anchor(&mut self, old: NodeId, replacement: Option<NodeId>) {
        self.anchors.retain(|_, anchor| {
            if *anchor == old {
                let Some(new) = replacement else {
                    return false;
                };
                *anchor = new;
            }
            true
        });
    }

    pub(crate) fn prune(&mut self, project: &Project, nodes: &HashMap<NodeId, &LiteraryNode>) {
        self.ids.retain(|id| {
            nodes
                .get(id)
                .is_some_and(|n| n.children.is_empty() || !n.blocks.is_empty())
        });
        if self.ids.is_empty() {
            self.anchors.clear();
            return;
        }
        self.retain_unassigned(&project.included_leaf_set_with_map(nodes));
    }

    pub(crate) fn retain_unassigned(&mut self, assigned: &HashSet<NodeId>) {
        self.ids.retain(|id| !assigned.contains(id));
        self.anchors
            .retain(|id, anchor| self.ids.contains(id) && assigned.contains(anchor));
    }
}

/// Complete portable Quire project (literary tree or pre-typeset PDF + physical volumes + craft overrides).
#[derive(Debug, Clone)]
pub struct Project {
    pub version: String,
    pub source: ProjectSource,
    pub volumes: Vec<PhysicalBook>,
    pub custom_assets: AssetStore,
    /// User-registered font files referenced by this project's typography (populated on `.quire`
    /// archive export so archives remain portable across Native and Browser WASM without bundling
    /// system/default fonts).
    pub custom_fonts: AssetStore,
    pub image_overrides: BTreeMap<AssetId, ImageSpec>,
    /// Book-specific accepted spellings dismissed during Review Words (persisted in `.quire`).
    pub accepted_words: BTreeSet<String>,
}

/// Parses an archive's CalVer version (`YYYY.MM.DD` or `YYYY.MM.DD.N`) into comparable parts,
/// with a missing hotfix read as 0.
fn parse_archive_version(version: &str) -> Option<(u32, u32, u32, u32)> {
    if version.len() > 32 {
        return None;
    }
    let mut parts = version.split('.');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let hotfix = match parts.next() {
        None => 0,
        Some(h) if !h.is_empty() && h.chars().all(|c| c.is_ascii_digit()) => h.parse().ok()?,
        Some(_) => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    let year = y.parse::<u32>().ok()?;
    let month = m.parse::<u32>().ok()?;
    let day = d.parse::<u32>().ok()?;
    ((2024..=2040).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day))
        .then_some((year, month, day, hotfix))
}

fn is_supported_archive_version(version: &str) -> bool {
    parse_archive_version(version).is_some()
}

/// Whether `version` parses as a valid Quire CalVer strictly newer than this release.
/// Non-CalVer or malformed strings return `false` so corrupt manifests stay `BadManifest`.
pub(crate) fn is_future_archive_version(version: &str) -> bool {
    matches!(
        (parse_archive_version(version), parse_archive_version(QUIRE_VERSION)),
        (Some(found), Some(current)) if found > current
    )
}

impl Project {
    /// Initializes a single-volume default project containing all non-boilerplate reading-order
    /// nodes (preserving real Preface, Author's Note, Glossary, Afterword, and Chapters).
    pub fn from_work(work: Work) -> Self {
        Self::with_default_book(ProjectSource::Literary(work))
    }

    /// Initializes a single-volume imposition project from an imported pre-typeset PDF.
    pub fn from_pdf(
        title: String,
        authors: Vec<String>,
        page_direction: Option<PageDirection>,
        import_warnings: Vec<crate::diagnostics::StructuredWarning>,
        pdf_info: PdfSourceInfo,
        pdf_bytes: impl Into<SharedBytes>,
    ) -> Self {
        Self::with_default_book(ProjectSource::PreTypesetPdf(PdfProject {
            title,
            authors,
            info: pdf_info,
            source_page_direction: page_direction,
            import_warnings,
            bytes: pdf_bytes.into(),
        }))
    }

    fn with_default_book(source: ProjectSource) -> Self {
        let node_ids = match &source {
            ProjectSource::Literary(work) => work.default_book_node_ids(),
            ProjectSource::PreTypesetPdf(_) => Vec::new(),
        };
        let BookDefaults {
            toc,
            layout,
            imposition,
            paper_caliper_mm,
        } = source.book_defaults();
        let default_book = PhysicalBook {
            id: 1,
            title: source.title().to_string(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: source.authors().first().cloned(),
            node_ids,
            toc,
            layout,
            imposition,
            paper_caliper_mm,
        };
        Self {
            version: QUIRE_VERSION.to_string(),
            source,
            volumes: vec![default_book],
            custom_assets: AssetStore::default(),
            custom_fonts: AssetStore::default(),
            image_overrides: BTreeMap::new(),
            accepted_words: BTreeSet::new(),
        }
    }

    pub fn source_kind(&self) -> SourceKind {
        self.source.kind()
    }

    pub const fn capabilities(&self) -> ProjectCapabilities {
        self.source.capabilities()
    }

    pub fn is_pdf(&self) -> bool {
        self.source.is_pdf()
    }

    pub fn title(&self) -> &str {
        self.source.title()
    }

    pub fn authors(&self) -> &[String] {
        self.source.authors()
    }

    pub fn work(&self) -> Option<&Work> {
        match &self.source {
            ProjectSource::Literary(w) => Some(w),
            ProjectSource::PreTypesetPdf(_) => None,
        }
    }

    pub fn work_mut(&mut self) -> Option<&mut Work> {
        match &mut self.source {
            ProjectSource::Literary(w) => Some(w),
            ProjectSource::PreTypesetPdf(_) => None,
        }
    }

    pub fn pdf_project(&self) -> Option<&PdfProject> {
        match &self.source {
            ProjectSource::PreTypesetPdf(p) => Some(p),
            ProjectSource::Literary(_) => None,
        }
    }

    pub fn pdf_source(&self) -> Option<&PdfSourceInfo> {
        self.pdf_project().map(|p| &p.info)
    }

    pub fn source_pdf_bytes(&self) -> Option<&[u8]> {
        self.pdf_project().map(|p| p.bytes.as_slice())
    }

    /// Returns the set of `AssetId`s actually referenced by this project's volumes, blocks,
    /// or `image_overrides` so `.quire` archive export omits unused local library assets.
    pub fn referenced_custom_asset_ids(&self) -> HashSet<AssetId> {
        self.referenced_custom_asset_ids_for(&self.volumes)
    }

    pub(crate) fn referenced_custom_asset_ids_for(
        &self,
        volumes: &[PhysicalBook],
    ) -> HashSet<AssetId> {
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
        if let Some(work) = self.work() {
            walk_tree(&work.tree, &mut refs);
        }
        for aid in self.image_overrides.keys() {
            if self.custom_assets.get(aid).is_some() {
                refs.insert(aid.clone());
            }
        }
        for vol in volumes {
            for aid in vol.layout.layout_artwork_assets() {
                refs.insert(aid.clone());
            }
        }
        refs
    }

    /// Returns the lowercased set of font families referenced by any volume's body typography,
    /// chapter heading font, or typographic drop cap.
    pub fn referenced_font_families(&self) -> HashSet<String> {
        self.referenced_font_families_for(&self.volumes)
    }

    pub(crate) fn referenced_font_families_for(&self, volumes: &[PhysicalBook]) -> HashSet<String> {
        let mut fams = HashSet::new();
        if self.is_pdf() {
            return fams;
        }
        for vol in volumes {
            fams.extend(vol.layout.selected_fonts().map(str::to_lowercase));
        }
        fams
    }

    fn validate_volume_common(
        vol: &PhysicalBook,
        seen_vol_ids: &mut HashSet<u32>,
    ) -> Result<(), SpecError> {
        if vol.id == 0 {
            return Err(SpecError::Structure("volume id must be >= 1".into()));
        }
        if !seen_vol_ids.insert(vol.id) {
            return Err(SpecError::Structure(format!(
                "duplicate physical volume id {}",
                vol.id
            )));
        }
        BOUNDS.imposition.paper_caliper_mm.check(
            "paper_caliper_mm",
            vol.paper_caliper_mm,
            Some(RangeUnit::Mm),
        )?;
        vol.toc.validate()?;
        Ok(())
    }

    /// Validates every literary [`Project::validate`] invariant against a candidate staged plan
    /// without cloning any `work.assets` or `custom_assets` byte buffers.
    pub(crate) fn validate_literary_plan(
        version: &str,
        work: &Work,
        volumes: &[PhysicalBook],
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        asset_exists: impl Fn(&AssetId) -> bool,
    ) -> Result<(), SpecError> {
        if !is_supported_archive_version(version) {
            return Err(SpecError::UnsupportedVersion(format!(
                "unsupported or invalid project archive version '{version}' (expected CalVer YYYY.MM.DD)"
            )));
        }
        if volumes.is_empty() {
            return Err(SpecError::Structure(
                "project must contain at least one physical volume".into(),
            ));
        }
        work.validate()?;
        let node_map = work.node_map();

        for (aid, spec) in image_overrides {
            if !asset_exists(aid) {
                return Err(SpecError::MissingAsset(format!(
                    "image_overrides references unknown asset '{}'",
                    aid.0
                )));
            }
            spec.validate()?;
        }

        let mut seen_vol_ids = HashSet::with_capacity(volumes.len());
        let mut seen_across_books = HashSet::new();
        for vol in volumes {
            Self::validate_volume_common(vol, &mut seen_vol_ids)?;
            vol.layout.validate_with_asset_lookup(true, &asset_exists)?;
            vol.imposition.validate()?;
            for &nid in vol.layout.chapter_overrides.keys() {
                if !node_map.contains_key(&nid) {
                    return Err(SpecError::Structure(format!(
                        "volume {} chapter_overrides references unknown node_id {}",
                        vol.id, nid.0
                    )));
                }
            }
            for &nid in vol.layout.divider_page_assets.keys() {
                if !node_map.contains_key(&nid) {
                    return Err(SpecError::Structure(format!(
                        "volume {} divider_page_assets references unknown node_id {}",
                        vol.id, nid.0
                    )));
                }
            }
            for &nid in vol.layout.divider_page_framings.keys() {
                if !node_map.contains_key(&nid) {
                    return Err(SpecError::Structure(format!(
                        "volume {} divider_page_framings references unknown node_id {}",
                        vol.id, nid.0
                    )));
                }
            }
            for page in &vol.layout.added_pages {
                if let AddedPagePosition::AfterDivider { node_id } = page.position {
                    let Some(&node) = node_map.get(&node_id) else {
                        return Err(SpecError::Structure(format!(
                            "volume {} added_pages '{}' references unknown divider node_id {}",
                            vol.id, page.id, node_id.0
                        )));
                    };
                    if node.children.is_empty() {
                        return Err(SpecError::Structure(format!(
                            "volume {} added_pages '{}' references non-container node_id {}",
                            vol.id, page.id, node_id.0
                        )));
                    }
                }
            }
            if let PageNumberStart::Chapter { node_id } = vol.layout.page_number_start
                && !node_map.contains_key(&node_id)
            {
                return Err(SpecError::Structure(format!(
                    "volume {} page_number_start references unknown node_id {}",
                    vol.id, node_id.0
                )));
            }
            for (&nid, indices) in &vol.layout.keep_with_next_blocks {
                let Some(&node) = node_map.get(&nid) else {
                    return Err(SpecError::Structure(format!(
                        "volume {} keep_with_next_blocks references unknown node_id {}",
                        vol.id, nid.0
                    )));
                };
                for &idx in indices {
                    if idx >= node.blocks.len() {
                        return Err(SpecError::Structure(format!(
                            "volume {} keep_with_next_blocks node {} block index {} out of bounds (len {})",
                            vol.id,
                            nid.0,
                            idx,
                            node.blocks.len()
                        )));
                    }
                }
            }
            if vol.node_ids.is_empty() {
                return Err(SpecError::Structure(format!(
                    "volume {} has empty node_ids",
                    vol.id
                )));
            }
            let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)?;
            if expanded.is_empty() {
                return Err(SpecError::Structure(format!(
                    "volume {} resolved to zero content nodes",
                    vol.id
                )));
            }
            let mut seen_in_vol = HashSet::with_capacity(expanded.len());
            for nid in expanded {
                if !seen_in_vol.insert(nid) {
                    return Err(SpecError::Structure(format!(
                        "volume {} contains duplicate node_id {}",
                        vol.id, nid.0
                    )));
                }
                if !seen_across_books.insert(nid) {
                    return Err(SpecError::Structure(format!(
                        "node_id {} appears in more than one physical volume (overlapping splits)",
                        nid.0
                    )));
                }
            }
        }
        Ok(())
    }

    /// Prunes valid-syntax `occurrence_caption_overrides` entries that no longer point to a live
    /// `Block::Image` of that `AssetId` (e.g. after loading an older archive or removing a node).
    /// Malformed keys are left intact so [`Self::validate`] still rejects corrupt manifests.
    pub fn prune_orphaned_occurrence_caption_overrides(&mut self) {
        if !self
            .image_overrides
            .values()
            .any(|spec| !spec.occurrence_caption_overrides.is_empty())
        {
            return;
        }
        match &self.source {
            ProjectSource::Literary(work) => {
                let node_map = work.node_map();
                for (asset_id, spec) in &mut self.image_overrides {
                    if spec.occurrence_caption_overrides.is_empty() {
                        continue;
                    }
                    spec.occurrence_caption_overrides.retain(|key, _| {
                        ImageSpec::parse_occurrence_key(key).is_none()
                            || Work::image_asset_at_occurrence_key_with_map(&node_map, key)
                                == Some(asset_id)
                    });
                }
            }
            ProjectSource::PreTypesetPdf(_) => {
                for spec in self.image_overrides.values_mut() {
                    spec.occurrence_caption_overrides
                        .retain(|key, _| ImageSpec::parse_occurrence_key(key).is_none());
                }
            }
        }
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        if let ProjectSource::Literary(work) = &self.source {
            return Self::validate_literary_plan(
                &self.version,
                work,
                &self.volumes,
                &self.image_overrides,
                |aid| work.assets.get(aid).is_some() || self.custom_assets.get(aid).is_some(),
            );
        }

        if !is_supported_archive_version(&self.version) {
            return Err(SpecError::UnsupportedVersion(format!(
                "unsupported or invalid project archive version '{}' (expected CalVer YYYY.MM.DD)",
                self.version
            )));
        }
        if self.volumes.is_empty() {
            return Err(SpecError::Structure(
                "project must contain at least one physical volume".into(),
            ));
        }

        let ProjectSource::PreTypesetPdf(pdf) = &self.source else {
            unreachable!("literary handled above");
        };
        if self.volumes.len() != 1 {
            return Err(SpecError::Structure(format!(
                "PDF project must contain exactly one physical volume (got {})",
                self.volumes.len()
            )));
        }
        let info = &pdf.info;
        if info.page_count == 0 || info.page_count > MAX_PAGE_RANGE_PAGES {
            return Err(SpecError::Settings(format!(
                "PDF project page_count must be between 1 and {MAX_PAGE_RANGE_PAGES} (got {})",
                info.page_count
            )));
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
            return Err(SpecError::Settings(
                "PDF project page dimensions must be finite and positive".into(),
            ));
        }
        if pdf.bytes.is_empty() {
            return Err(SpecError::MissingAsset(
                "PDF project is missing source PDF bytes".into(),
            ));
        }

        for (aid, spec) in &self.image_overrides {
            if self.custom_assets.get(aid).is_none() {
                return Err(SpecError::MissingAsset(format!(
                    "image_overrides references unknown asset '{}'",
                    aid.0
                )));
            }
            spec.validate()?;
        }

        let mut seen_vol_ids = HashSet::with_capacity(self.volumes.len());
        for vol in &self.volumes {
            Self::validate_volume_common(vol, &mut seen_vol_ids)?;
            vol.layout.validate(None, Some(&self.custom_assets))?;
            vol.imposition.validate()?;
            if let Some(&nid) = vol.layout.chapter_overrides.keys().next() {
                return Err(SpecError::Structure(format!(
                    "volume {} chapter_overrides references unknown node_id {}",
                    vol.id, nid.0
                )));
            }
            if let Some(&nid) = vol.layout.divider_page_assets.keys().next() {
                return Err(SpecError::Structure(format!(
                    "volume {} divider_page_assets references unknown node_id {}",
                    vol.id, nid.0
                )));
            }
            if let Some(&nid) = vol.layout.divider_page_framings.keys().next() {
                return Err(SpecError::Structure(format!(
                    "volume {} divider_page_framings references unknown node_id {}",
                    vol.id, nid.0
                )));
            }
            if let Some(&nid) = vol.layout.keep_with_next_blocks.keys().next() {
                return Err(SpecError::Structure(format!(
                    "volume {} keep_with_next_blocks references unknown node_id {}",
                    vol.id, nid.0
                )));
            }
            if !vol.layout.added_pages.is_empty() {
                return Err(SpecError::Structure(format!(
                    "PDF volume {} must not contain added_pages",
                    vol.id
                )));
            }
            if let PageNumberStart::Chapter { node_id } = vol.layout.page_number_start {
                return Err(SpecError::Structure(format!(
                    "PDF volume {} page_number_start must not reference literary node_id {}",
                    vol.id, node_id.0
                )));
            }
            if !vol.node_ids.is_empty() {
                return Err(SpecError::Structure(format!(
                    "PDF volume {} must not reference literary node_ids",
                    vol.id
                )));
            }
        }
        Ok(())
    }

    pub fn volume(&self, id: u32) -> Option<&PhysicalBook> {
        self.volumes.iter().find(|v| v.id == id)
    }

    /// Leaf nodes printed in any physical volume, in reading order.
    pub fn included_leaf_ids(&self) -> Vec<NodeId> {
        let Some(work) = self.work() else {
            return Vec::new();
        };
        let included = self.included_leaf_set(work);
        work.reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .filter(|id| included.contains(id))
            .collect()
    }

    pub(crate) fn included_leaf_set_with_map(
        &self,
        node_map: &HashMap<NodeId, &LiteraryNode>,
    ) -> HashSet<NodeId> {
        self.volumes
            .iter()
            .flat_map(|v| {
                Work::expand_node_ids_with_map(&v.node_ids, node_map)
                    .unwrap_or_else(|_| v.node_ids.clone())
            })
            .collect()
    }

    pub(crate) fn included_leaf_set(&self, work: &Work) -> HashSet<NodeId> {
        let node_map = work.node_map();
        self.included_leaf_set_with_map(&node_map)
    }

    /// The number each chapter prints with across this project's volumes
    /// ([`Work::chapter_numbers_in`]).
    pub fn chapter_numbers(&self) -> ChapterNumbers {
        self.work()
            .map(|work| work.chapter_numbers_in(&self.volumes))
            .unwrap_or_default()
    }

    /// Computes [`Self::containers_continued_in`] for every physical volume in one `O(N)` tree
    /// pass, keyed by `PhysicalBook.id`.
    pub fn containers_continued_all(&self) -> HashMap<u32, BTreeSet<NodeId>> {
        let Some(work) = self.work() else {
            return HashMap::new();
        };
        let node_map = work.node_map();
        self.containers_continued_all_with_map(work, &node_map)
    }

    pub(crate) fn containers_continued_all_with_map(
        &self,
        work: &Work,
        node_map: &HashMap<NodeId, &LiteraryNode>,
    ) -> HashMap<u32, BTreeSet<NodeId>> {
        Self::containers_continued_for(work, &self.volumes, node_map)
    }

    /// Resolve divider ownership from the first included leaf in either draft or applied books.
    pub(crate) fn containers_continued_for(
        work: &Work,
        volumes: &[PhysicalBook],
        node_map: &HashMap<NodeId, &LiteraryNode>,
    ) -> HashMap<u32, BTreeSet<NodeId>> {
        if work.tree.iter().all(|node| node.children.is_empty()) {
            return volumes
                .iter()
                .map(|vol| (vol.id, BTreeSet::new()))
                .collect();
        }
        let mut in_books: Vec<HashSet<NodeId>> = Vec::with_capacity(volumes.len());
        let mut leaf_to_volumes: HashMap<NodeId, Vec<usize>> = HashMap::new();
        for (vol_idx, vol) in volumes.iter().enumerate() {
            let expanded = Work::expand_node_ids_with_map(&vol.node_ids, node_map)
                .unwrap_or_else(|_| vol.node_ids.clone());
            let mut set = HashSet::with_capacity(expanded.len());
            for id in expanded {
                if set.insert(id) {
                    leaf_to_volumes.entry(id).or_default().push(vol_idx);
                }
            }
            in_books.push(set);
        }

        let mut continued_by_idx: Vec<BTreeSet<NodeId>> = vec![BTreeSet::new(); volumes.len()];
        let mut first_leaf: HashMap<NodeId, NodeId> = HashMap::new();

        fn walk(
            nodes: &[LiteraryNode],
            leaf_to_volumes: &HashMap<NodeId, Vec<usize>>,
            in_books: &[HashSet<NodeId>],
            path: &mut Vec<NodeId>,
            first_leaf: &mut HashMap<NodeId, NodeId>,
            continued_by_idx: &mut [BTreeSet<NodeId>],
        ) {
            for node in nodes {
                let is_leaf = !node.blocks.is_empty() || node.children.is_empty();
                if is_leaf && let Some(vol_indices) = leaf_to_volumes.get(&node.id) {
                    let owner = (!node.children.is_empty()).then_some(node.id);
                    for &container in path.iter().chain(owner.iter()) {
                        let first = *first_leaf.entry(container).or_insert(node.id);
                        for &vol_idx in vol_indices {
                            if !in_books[vol_idx].contains(&first) {
                                continued_by_idx[vol_idx].insert(container);
                            }
                        }
                    }
                }
                if !node.children.is_empty() {
                    path.push(node.id);
                    walk(
                        &node.children,
                        leaf_to_volumes,
                        in_books,
                        path,
                        first_leaf,
                        continued_by_idx,
                    );
                    path.pop();
                }
            }
        }

        walk(
            &work.tree,
            &leaf_to_volumes,
            &in_books,
            &mut Vec::new(),
            &mut first_leaf,
            &mut continued_by_idx,
        );

        volumes
            .iter()
            .zip(continued_by_idx)
            .map(|(vol, set)| (vol.id, set))
            .collect()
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
                if !node.children.is_empty() {
                    path.push(node.id);
                    walk(&node.children, included, in_book, path, first_leaf, touched);
                    path.pop();
                }
            }
        }

        let Some(work) = self.work() else {
            return BTreeSet::new();
        };
        let Some(book) = self.volume(volume_id) else {
            return BTreeSet::new();
        };
        let node_map = work.node_map();
        let in_book: HashSet<NodeId> = Work::expand_node_ids_with_map(&book.node_ids, &node_map)
            .unwrap_or_else(|_| book.node_ids.clone())
            .into_iter()
            .collect();
        let included = self.included_leaf_set_with_map(&node_map);
        let mut first_leaf = BTreeMap::new();
        let mut touched = BTreeSet::new();
        walk(
            &work.tree,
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

#[cfg(test)]
mod tests {
    use super::QUIRE_VERSION;

    /// The counter reads inlines in place, so a word split across inlines must still count once and
    /// every script must count as it does in the joined text.
    #[test]
    fn inline_words_match_the_words_of_the_joined_text() {
        use super::{Inline, count_inline_words, count_script_words};

        let text = |s: &str| Inline::Text(s.into());
        let cases: [(Vec<Inline>, usize); 9] = [
            (vec![], 0),
            (vec![text("  \u{3000}\n ")], 0),
            (
                vec![
                    text("un"),
                    Inline::Emphasis(vec![text("believ")]),
                    text("able"),
                ],
                1,
            ),
            (vec![text("one"), Inline::LineBreak, text("two")], 2),
            (
                vec![text("note"), Inline::Footnote(vec![text("see above")])],
                3,
            ),
            (
                vec![text("H"), Inline::Subscript("2".into()), text("O ...")],
                2,
            ),
            // Three ideographs across two inlines are one run of three, not a pair and a single.
            (vec![text("漢字"), Inline::Strong(vec![text("文")])], 2),
            (vec![text("漢字"), text("PDF"), text("สวัสดี")], 4),
            (
                vec![Inline::Ruby {
                    base: "漢字".into(),
                    annotation: "かんじ".into(),
                }],
                1,
            ),
        ];
        for (inlines, expected) in &cases {
            let mut joined = String::new();
            for inline in inlines {
                inline.plain_text(&mut joined);
            }
            assert_eq!(count_inline_words(inlines), *expected, "{joined:?}");
            assert_eq!(count_script_words(&joined), *expected, "{joined:?}");
        }
    }

    #[test]
    fn a_word_limit_check_agrees_with_the_full_count() {
        use super::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

        let node = |id: u32, texts: &[&str], children: Vec<LiteraryNode>| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: String::new(),
            blocks: texts
                .iter()
                .map(|t| Block::paragraph(vec![Inline::Text((*t).into())]))
                .collect(),
            children,
        };
        let tree = node(
            1,
            &["one two", "three"],
            vec![
                node(2, &[], vec![node(3, &["four five six"], Vec::new())]),
                node(4, &["seven"], Vec::new()),
            ],
        );
        let empty = node(5, &[], Vec::new());
        assert_eq!(tree.word_count(), 7);
        for limit in 0..10 {
            assert_eq!(tree.has_fewer_words_than(limit), 7 < limit, "limit {limit}");
            assert_eq!(
                empty.has_fewer_words_than(limit),
                0 < limit,
                "limit {limit}"
            );
        }

        let cell = |s: &str| vec![Inline::Text(s.into())];
        let structured = Block::BlockQuote(vec![
            Block::List {
                ordered: false,
                start: None,
                list_style: None,
                items: vec![cell("one two"), cell("three")],
            },
            Block::SceneBreak,
            // Neighbouring cells hold separate words, even with no space between them.
            Block::Table {
                headers: vec![cell("four"), cell("five")],
                rows: vec![
                    vec![cell("six"), cell("漢字文")],
                    vec![cell(""), cell("nine")],
                ],
            },
            Block::Image {
                asset_id: super::AssetId("plate".into()),
                alt: "not counted".into(),
                caption: Some("ten eleven".into()),
            },
        ]);
        assert_eq!(structured.word_count(), 3 + 2 + 3 + 1 + 2);

        let work = Work {
            tree: vec![tree, empty],
            ..Default::default()
        };
        let mut own: Vec<_> = work
            .own_word_counts()
            .into_iter()
            .map(|(id, words)| (id.0, words))
            .collect();
        own.sort_unstable();
        assert_eq!(own, [(1, 3), (2, 0), (3, 3), (4, 1), (5, 0)]);
    }

    #[test]
    fn quire_version_is_iso_calver() {
        let parts: Vec<&str> = QUIRE_VERSION.split('.').collect();
        assert!(matches!(parts.len(), 3 | 4), "got {QUIRE_VERSION}");
        assert_eq!(parts[0].len(), 4);
        assert_eq!(parts[1].len(), 2);
        assert_eq!(parts[2].len(), 2);
        assert!(parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())));
        assert!(!super::is_future_archive_version(QUIRE_VERSION));
    }

    /// Archive versions order as dates with the hotfix last, and only valid CalVer strings
    /// strictly newer than this release count as future archive versions.
    #[test]
    fn future_archive_versions_require_valid_calver_newer_than_current() {
        use super::{is_future_archive_version, parse_archive_version};

        let current = parse_archive_version(QUIRE_VERSION).expect("current version parses");
        let (y, m, d, h) = current;
        for older_or_current in [
            "2026.11.24",
            "2026.11.25",
            "2026.11.29",
            QUIRE_VERSION,
            "2026.1.5",
            "2024.01.01",
        ] {
            assert!(
                !is_future_archive_version(older_or_current),
                "{older_or_current}"
            );
        }
        assert!(parse_archive_version("2026.11.29") < parse_archive_version("2026.11.29.2"));
        assert!(parse_archive_version("2026.11.29.9") < parse_archive_version("2026.12.01"));
        assert!(parse_archive_version("2026.12.1") == parse_archive_version("2026.12.01"));
        for newer in [
            format!("{y}.{m:02}.{d:02}.{}", h + 2),
            format!("{}.01.01", y + 1),
            "2040.12.31".to_string(),
        ] {
            assert!(is_future_archive_version(&newer), "{newer}");
        }
        for not_calver in [
            "",
            "2.0",
            "1.99",
            "abc",
            "2026.11",
            "2026.11.29.x",
            "2099.01.01",
            "2027.01.01.000000000000000000000000000000000",
        ] {
            assert!(!is_future_archive_version(not_calver), "{not_calver}");
        }
    }

    #[test]
    fn project_validate_rejects_invalid_next_node_id() {
        use super::{Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata};

        let make_project = |next_node_id: Option<u32>| {
            let work = Work {
                metadata: WorkMetadata {
                    title: "Test".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Hello.".into())])],
                    children: Vec::new(),
                }],
                next_node_id,
                ..Default::default()
            };
            Project::from_work(work)
        };

        assert!(make_project(None).validate().is_ok());
        assert!(make_project(Some(2)).validate().is_ok());
        assert!(make_project(Some(u32::MAX - 1024)).validate().is_ok());
        assert!(make_project(Some(0)).validate().is_err());
        assert!(make_project(Some(u32::MAX - 1023)).validate().is_err());
        assert!(make_project(Some(u32::MAX)).validate().is_err());
    }

    #[test]
    fn project_validate_rejects_volume_id_zero() {
        use super::{
            Block, Inline, LiteraryNode, NodeId, NodeKind, PdfSourceInfo, Project, Work,
            WorkMetadata,
        };

        let work = Work {
            metadata: WorkMetadata {
                title: "Vol Zero".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut proj = Project::from_work(work);
        assert!(proj.validate().is_ok());
        proj.volumes[0].id = 0;
        let err = proj
            .validate()
            .expect_err("volume id 0 must be rejected by Project::validate");
        assert!(
            err.to_string().contains(">= 1"),
            "unexpected validation message for volume id 0: {err}"
        );

        // Pre-Typeset PDF projects must also reject volume id 0 via the shared validator.
        let mut pdf_proj = Project::from_pdf(
            "PDF Vol Zero".into(),
            Vec::new(),
            None,
            Vec::new(),
            PdfSourceInfo {
                page_count: 2,
                page_width_mm: 148.0,
                page_height_mm: 210.0,
                mixed_page_sizes: false,
                page_sizes_mm: Default::default(),
                max_page_width_mm: None,
                max_page_height_mm: None,
            },
            b"%PDF-1.4\n%%EOF\n".to_vec(),
        );
        assert!(pdf_proj.validate().is_ok());
        pdf_proj.volumes[0].id = 0;
        let pdf_err = pdf_proj
            .validate()
            .expect_err("Pre-Typeset PDF volume id 0 must be rejected by Project::validate");
        assert!(
            pdf_err.to_string().contains(">= 1"),
            "unexpected validation message for PDF volume id 0: {pdf_err}"
        );
    }
}
