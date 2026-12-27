use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::diagnostics::StructuredWarning;
use crate::edit::BoilerplateCandidate;
use crate::images::ImageDiagnostic;
use crate::importer::StructureDecision;
use crate::impose::{
    BlankPlacement, CreepMode, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec,
    ImpositionSummary, MarkLineStyle, MarkTone, PageFitFixes, PagePositioning, ScalingMode,
    SewingMarkStyle, SewingMarksMode, SignaturePlan, SourceRotation,
};
pub use crate::model::layout::TocPatch;
use crate::model::{
    AccentTargetsPatch, AddedPage, AssetId, BookLanguage, ChapterHeadingOrnamentPosition,
    ChapterHeadingStyle, ChapterLabelMode, ChapterLabelWord, ChapterStart, ContractBounds,
    DropCapStyle, LayoutSpec, NodeId, NodeKind, OpeningLeadIn, OpeningLeadInStyle,
    PageArtworkFramingPatch, PageDirection, PageNumberPosition, PageNumberStart, PageOrnamentPatch,
    PageSizeMode, PdfSourceInfo, ProjectCapabilities, RunningHeadRecto, SourceFormat, SourceKind,
    SourceWritingMode, TextCase, TextDirection, TocConfig, TrimPreset,
};
use crate::structure::{BookPageEntry, TocPreviewEntry, VolumeEstimate};
use crate::typeset::{EndPageLines, TitlePageLines};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NodeSummary {
    pub id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    /// Derived display/typeset title when `title` is empty (`DA-12`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub display_title: Option<String>,
    pub word_count: usize,
    pub block_count: usize,
    /// Uppercased opening drop-cap letter of this node's first eligible paragraph.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub opening_letter: Option<String>,
    /// Whether this leaf chapter can merge into its immediately preceding leaf sibling (`DA-09`).
    #[serde(default)]
    pub can_merge_with_previous: bool,
    pub children: Vec<NodeSummary>,
}

/// Result returned when merging a leaf chapter into its preceding sibling (`DA-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct LiteraryMergeReport {
    pub merged_node_id: NodeId,
    pub target_node_id: NodeId,
    /// Original 1-based physical book number removed if merging emptied a volume (subsequent books renumber down by 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub removed_volume_id: Option<u32>,
}

/// One chapter a split cut out or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SplitChapterFact {
    pub node_id: NodeId,
    /// Stored title, empty for an untitled chapter.
    pub title: String,
    pub words: usize,
    pub blocks: usize,
    /// `true` for a chapter the split created, `false` for a source chapter.
    pub created: bool,
}

/// Result of splitting chapters at chosen blocks (`DA-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SplitLiteraryResult {
    pub state_version: u64,
    pub nodes_created: usize,
    pub nodes_retitled: usize,
    /// New chapters in reading order.
    pub created_node_ids: Vec<NodeId>,
    /// Chapters renamed from their own first block.
    pub retitled_node_ids: Vec<NodeId>,
    /// The first chapter the split changed, in reading order.
    pub first_affected_node_id: NodeId,
    /// Every chapter the split changed, in reading order: each source chapter, then the
    /// chapters cut from it.
    pub chapters: Vec<SplitChapterFact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct StructureReport {
    pub quire_version: &'static str,
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_format: Option<SourceFormat>,
    pub capabilities: ProjectCapabilities,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub pdf_source: Option<PdfSourceInfo>,
    pub title: String,
    pub authors: Vec<String>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub detected_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_page_direction: Option<PageDirection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_writing_mode: Option<SourceWritingMode>,
    pub total_nodes: usize,
    pub chapter_count: usize,
    /// The book is one long body chapter, or one that holds chapter labels, so splitting it at
    /// chosen blocks is worth offering (`DA-09`).
    #[serde(default)]
    pub single_chapter_split_hint: bool,
    /// Content nodes omitted from every book, independent of the requested tree window.
    #[serde(default)]
    pub excluded_node_count: usize,
    pub total_words: usize,
    pub asset_count: usize,
    pub asset_bytes: usize,
    pub loaded_font_families: Vec<String>,
    pub undo_depth: usize,
    pub redo_depth: usize,
    /// What the next undo would change; absent when there is nothing to undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub undo_scope: Option<HistoryScope>,
    /// What the next redo would change; absent when there is nothing to redo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub redo_scope: Option<HistoryScope>,
    pub volumes: Vec<VolumeEstimate>,
    /// First excluded chapter to restore before each book's printed opener, keyed by volume ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub excluded_openers: BTreeMap<u32, NodeId>,
    pub boilerplate_candidates: Vec<BoilerplateCandidate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_import_warnings: Vec<StructuredWarning>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
    pub tree_truncated: bool,
    pub tree: Vec<NodeSummary>,
    /// Observable import structure normalization decision (`DA-12`), present for Markdown/DOCX/TXT imports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub structure_decision: Option<StructureDecision>,
    /// Monotonic session state version at the time this structure report was built.
    #[serde(default)]
    pub state_version: u64,
    /// Last revision that could have changed text review targets.
    /// Only `state_version` is valid for guarding a write.
    #[serde(default)]
    pub review_version: u64,
    /// Authoritative numeric validation ranges and defaults (`ContractBounds`).
    #[serde(default)]
    pub bounds: ContractBounds,
}

/// How a named page size lands on the volume's sheet and fold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TrimPresetFit {
    pub preset: TrimPreset,
    pub width_mm: f64,
    pub height_mm: f64,
    /// `ImpositionSummary::page_scale` for this volume with this page size.
    pub page_scale: f64,
}

/// The pairs of a Fit page's margins held below their share for the text block.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct MarginsHeld {
    /// Inner and outer.
    pub horizontal: bool,
    /// Top and bottom.
    pub vertical: bool,
    /// The text block size the held margins leave.
    pub text_mm: f64,
}

/// One printable content node in a volume eligible as a `page_number_start` chapter anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct VolumeChapterRef {
    pub id: NodeId,
    pub kind: NodeKind,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct VolumeSettingsView {
    pub volume_id: u32,
    pub title: String,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub subtitle: Option<String>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub author_line: Option<String>,
    pub chapter_count: usize,
    pub node_count: usize,
    pub toc: TocConfig,
    pub layout: LayoutSpec,
    pub imposition: ImpositionSpec,
    pub paper_caliper_mm: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
    /// Precomputed imposition geometry summary so UI controls read engine truth directly.
    pub imposition_summary: ImpositionSummary,
    /// Every `TrimPreset` with the scale it would print at on this sheet and fold. Empty for PDF
    /// projects, whose page size is the source's.
    #[serde(default)]
    pub trim_presets: Vec<TrimPresetFit>,
    /// For a manuscript whose page this sheet and fold shrink: the smaller fold and the listed
    /// paper that would print it at its own size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page_fit_fixes: Option<PageFitFixes>,
    /// Signature plan of the compiled book under the current imposition, from the compiled page
    /// count. A PDF project always has one (its source page count is exact); an EPUB volume has
    /// `None` until it is compiled, and callers then fall back to the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub compiled_signature_plan: Option<SignaturePlan>,
    /// Spine thickness for `compiled_signature_plan` at the current paper caliper.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub compiled_spine_mm: Option<f64>,
    /// The compiled book's diagnostics warnings with the imposition-dependent ones (page range,
    /// custom signatures, spine, oversize) refreshed for the current imposition. Same presence rule
    /// as `compiled_signature_plan`; callers replace their compiled warnings with this list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub compiled_warnings: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub compiled_structured_warnings: Option<Vec<StructuredWarning>>,
    /// DPI inspection of the volume's layout artwork (title, divider and end pages, scene-break
    /// ornament, drop-cap initials), available before a compile. Empty for PDF projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artwork_diagnostics: Vec<ImageDiagnostic>,
    /// Viewport units for assigned SVG pages without a printed occurrence in this volume.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub unprinted_page_svg_viewports: BTreeMap<AssetId, (f64, f64)>,
    /// Entries the volume's TOC lists at its depth, with each divider's and chapter's start page:
    /// exact once the volume is compiled, estimated before. Listed whether or not the TOC is
    /// enabled. Empty for PDF projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toc_preview: Vec<TocPreviewEntry>,
    /// Every printable content node in this volume in reading order, with its resolved display
    /// label, so chapter-anchor pickers never depend on paginated sidebar trees or duplicate core
    /// eligibility rules. Empty for PDF projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub page_number_chapters: Vec<VolumeChapterRef>,
    /// Authoritative numeric validation ranges and defaults (`ContractBounds`).
    #[serde(default)]
    pub bounds: ContractBounds,
    /// The settings that differ from this book's defaults, by `set_typography` and
    /// `set_imposition` patch field. `reset_settings` puts them back.
    #[serde(default)]
    pub non_default: SettingFields,
    /// The smallest page width the current margins allow: inner + outer + the 20 mm text block.
    #[serde(default)]
    pub page_floor_width_mm: f64,
    /// The smallest page height the current margins allow: top + bottom + the 20 mm text block.
    #[serde(default)]
    pub page_floor_height_mm: f64,
    /// For a Fit page whose margins sit below their share to leave the 20 mm text block: the
    /// pairs held. Absent while every margin keeps its share or the page is fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub margins_held: Option<MarginsHeld>,
    /// Effective vertical gap (mm) emitted between same-page chapters after applying the core floor.
    #[serde(default)]
    pub effective_chapter_break_space_mm: f64,
    /// Resolved title, subtitle, and author lines printed on the generated title page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub title_page_lines: Option<TitlePageLines>,
    /// Resolved end-page heading/subtitle lines and localized core defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub end_page_lines: Option<EndPageLines>,
    /// What sets this volume's language. Absent for PDF projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub language: Option<BookLanguage>,
    /// The words the chapter label line prints around its numeral when no label text is set,
    /// in the book's language.
    #[serde(default = "default_chapter_label_word")]
    pub default_chapter_label: ChapterLabelWord,
    /// Contents heading printed while `toc.title` is the default, in the book's language.
    #[serde(default)]
    pub default_toc_title: String,
    /// Ordered sequence of book pages (front blanks, title, contents, dividers, added pages, end,
    /// trailing blanks) in physical book order. Empty for PDF projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub book_pages: Vec<BookPageEntry>,
    /// Monotonic session state version at the time this settings view was built.
    #[serde(default)]
    pub state_version: u64,
}

/// Settings named by their `TypographyPatch` and `ImpositionPatch` field. A nested patch such as
/// `toc` counts as one setting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SettingFields {
    #[cfg_attr(feature = "ts-rs", ts(type = "Array<keyof TypographyPatch>"))]
    pub typography: Vec<String>,
    #[cfg_attr(feature = "ts-rs", ts(type = "Array<keyof ImpositionPatch>"))]
    pub imposition: Vec<String>,
}

fn default_chapter_label_word() -> ChapterLabelWord {
    ChapterLabelWord::for_language(None)
}

/// Dry-run impact preview returned by `set_typography(..., dry_run = true)`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TypographyPreviewReport {
    pub volume_id: u32,
    pub state_version: u64,
    pub before_pages: usize,
    pub after_pages: usize,
    pub delta_pages: isize,
    pub before_sheets: usize,
    pub after_sheets: usize,
    pub delta_sheets: isize,
    pub before_blanks: usize,
    pub after_blanks: usize,
    pub estimated_spine_mm: f64,
    pub estimated_signature_plan: SignaturePlan,
    pub book_pages: Vec<BookPageEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Literary content one undo history step changes, in both directions, so a client knows which
/// open text drafts the step invalidates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct HistoryScope {
    /// `false` when the step creates, removes, or changes no literary node.
    pub affects_text: bool,
    /// Nodes the step creates, removes, or changes. Absent while `affects_text`: the whole book.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub node_ids: Option<Vec<NodeId>>,
    /// Present when `node_ids` holds one node whose blocks keep their indices: the only block
    /// indices whose content changes. Absent: any block of `node_ids` may change or shift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub blocks: Option<Vec<usize>>,
}

impl HistoryScope {
    pub(super) fn whole_book() -> Self {
        Self {
            affects_text: true,
            node_ids: None,
            blocks: None,
        }
    }

    pub(super) fn nodes(node_ids: Vec<NodeId>) -> Self {
        if node_ids.len() > crate::policy::MAX_HISTORY_SCOPE_NODES {
            return Self::whole_book();
        }
        Self {
            affects_text: !node_ids.is_empty(),
            node_ids: Some(node_ids),
            blocks: None,
        }
    }

    /// Narrows a one-node scope to the listed block indices, rewritten without shifting others.
    pub(super) fn in_place(mut self, blocks: Vec<usize>) -> Self {
        self.blocks = Some(blocks);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct UndoReport {
    pub reverted_action: String,
    pub scope: HistoryScope,
    pub remaining_undo_depth: usize,
    pub redo_depth: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RedoReport {
    pub reapplied_action: String,
    pub scope: HistoryScope,
    pub undo_depth: usize,
    pub remaining_redo_depth: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

// Whole-number bounds are integer literals: JSON Schema reads 5 and 5.0 alike, and
// `tools/list` has a byte budget.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct TypographyPatch {
    /// Page trim width in mm.
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 50, max = 500), description = "")
    )]
    pub trim_width_mm: Option<f64>,
    /// Page trim height in mm.
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 50, max = 600), description = "")
    )]
    pub trim_height_mm: Option<f64>,
    /// Spine gutter margin in mm (default: 18).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 480), description = "")
    )]
    pub margin_inner_mm: Option<f64>,
    /// Fore-edge margin in mm (default: 14).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 480), description = "")
    )]
    pub margin_outer_mm: Option<f64>,
    /// Top margin in mm (default: 16).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 580), description = "")
    )]
    pub margin_top_mm: Option<f64>,
    /// Bottom margin in mm (default: 18).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 580), description = "")
    )]
    pub margin_bottom_mm: Option<f64>,
    /// `fit_sheet` sizes the page to the sheet and fold, keeping the margins' proportions.
    /// A typed trim sets `fixed`.
    #[cfg_attr(feature = "schemars", schemars(description = "fit_sheet or fixed."))]
    pub page_size: Option<PageSizeMode>,
    pub font_family: Option<String>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 4, max = 72)))]
    pub font_size_pt: Option<f64>,
    /// Exact baseline-to-baseline leading in pt (default: 13.5).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 4, max = 288), description = "")
    )]
    pub leading_pt: Option<f64>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 10)))]
    pub indent_em: Option<f64>,
    /// Book language as a BCP-47 tag (`null` uses the manuscript's own language).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<String>", description = "BCP-47 (null = source).")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub language: Option<Option<String>>,
    /// Base horizontal text direction (`"ltr"` or `"rtl"`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub text_direction: Option<TextDirection>,
    /// Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
    /// Kept synchronized with `imposition.page_direction`.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub page_direction: Option<PageDirection>,
    /// Controls how chapters start: `"recto"` (odd page), `"next_page"`, or `"same_page"`.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub chapter_start: Option<ChapterStart>,
    /// Vertical padding in mm before chapters when `chapter_start='same_page'` (default: 12).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 100), description = "")
    )]
    pub chapter_break_space_mm: Option<f64>,
    /// Top sink above chapter heading on fresh pages in mm (default: 14).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 120), description = "")
    )]
    pub chapter_top_space_mm: Option<f64>,
    pub chapter_heading_style: Option<ChapterHeadingStyle>,
    /// Optional display font family for chapter headings, dividers, and Contents title (`null` matches body font).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<String>", description = "null = body.")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub chapter_heading_font: Option<Option<String>>,
    /// Optional monospace font family for preformatted text (`null` matches body font).
    #[serde(
        default,
        alias = "code_font_family",
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<String>", description = "null = body.")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub monospace_font: Option<Option<String>>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 10, max = 36)))]
    pub chapter_title_size_pt: Option<f64>,
    pub chapter_title_case: Option<TextCase>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 0.4)))]
    pub chapter_title_tracking_em: Option<f64>,
    /// Second ink `#RRGGBB` (`null` prints black).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<String>", description = "#RRGGBB ink (null = black).")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub accent_color: Option<Option<String>>,
    pub accent_targets: Option<AccentTargetsPatch>,
    pub chapter_label_mode: Option<ChapterLabelMode>,
    /// Word before the chapter number (`null` uses the book language's word).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<String>", description = "null = by language.")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub chapter_label_text: Option<Option<String>>,
    pub opening_lead_in: Option<OpeningLeadIn>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 12)))]
    pub opening_lead_in_words: Option<u8>,
    pub opening_lead_in_style: Option<OpeningLeadInStyle>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 24)))]
    pub chapter_ornament_gap_mm: Option<f64>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 2, max = 36)))]
    pub chapter_after_space_mm: Option<f64>,
    /// Optional custom ornament image asset printed above, below, or behind chapter headings
    /// (`null` clears).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<AssetId>", description = "")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub chapter_heading_ornament_asset: Option<Option<AssetId>>,
    /// Placement of `chapter_heading_ornament_asset` relative to chapter headings.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub chapter_heading_ornament_position: Option<ChapterHeadingOrnamentPosition>,
    /// Height in mm for custom chapter-heading ornament image (default `8`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 3, max = 60), description = "")
    )]
    pub chapter_heading_ornament_height_mm: Option<f64>,
    /// Ornament opacity when its position is `behind`.
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0.1, max = 1), description = "")
    )]
    pub chapter_heading_ornament_opacity: Option<f64>,
    pub include_title_page: Option<bool>,
    pub justify: Option<bool>,
    pub hyphenate: Option<bool>,
    pub widow_orphan_control: Option<bool>,
    pub running_headers: Option<bool>,
    pub page_number_position: Option<PageNumberPosition>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 6.5, max = 12)))]
    pub page_number_size_pt: Option<f64>,
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "`chapter` requires `node_id`.")
    )]
    pub page_number_start: Option<PageNumberStart>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 1, max = 9999)))]
    pub page_number_first: Option<u16>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 6.5, max = 12)))]
    pub running_head_size_pt: Option<f64>,
    pub running_head_case: Option<TextCase>,
    pub running_head_italic: Option<bool>,
    #[cfg_attr(feature = "schemars", schemars(range(min = 0, max = 0.3)))]
    pub running_head_tracking_em: Option<f64>,
    pub running_head_recto: Option<RunningHeadRecto>,
    /// Shorthand for `toc.enabled`. Both values must agree.
    #[cfg_attr(feature = "schemars", schemars(description = "= toc.enabled"))]
    pub include_toc: Option<bool>,
    /// Partial TOC update. Omitted fields keep their current values.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub toc: Option<TocPatch>,
    pub scene_break_glyph: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<AssetId>", description = "")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub scene_break_asset: Option<Option<AssetId>>,
    /// Height in mm for custom scene-break ornament image (`4..=35`; default `10`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 4, max = 35), description = "")
    )]
    pub scene_break_height_mm: Option<f64>,
    /// Optional volume metadata updates (applied to the PhysicalBook's title page & headers).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub title: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<String>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<String>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub author_line: Option<Option<String>>,
    /// Full-page custom artwork replacing the auto-generated Title page (`null` clears).
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(with = "Option<AssetId>", description = "")
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub title_page_asset: Option<Option<AssetId>>,
    /// Partial framing patch (`fit`, `rotation`, `zoom`, `offset_x`, `offset_y`) for `title_page_asset`.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub title_page_framing: Option<PageArtworkFramingPatch>,
    /// Ornament and rule printed with the words of the Title page.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub title_page_ornament: Option<PageOrnamentPatch>,
    /// Map of container `NodeId` -> full-page custom divider artwork (`null` clears that divider).
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "NodeId -> asset."))]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional, type = "Record<string, AssetId | null>")
    )]
    pub divider_page_assets: BTreeMap<NodeId, Option<AssetId>>,
    /// Map of container `NodeId` -> partial framing patch (`null` resets that divider's framing).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "NodeId -> patch (null resets).")
    )]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional, type = "Record<string, PageArtworkFramingPatch | null>")
    )]
    pub divider_page_framings: BTreeMap<NodeId, Option<PageArtworkFramingPatch>>,
    /// Ornament and rule printed with every divider title that has no full-page artwork.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub divider_ornament: Option<PageOrnamentPatch>,
    /// Toggle optional End-of-Volume / Colophon closing page.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub include_end_page: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<String>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub end_page_title: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<String>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub end_page_subtitle: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<AssetId>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub end_page_asset: Option<Option<AssetId>>,
    /// Partial framing patch (`fit`, `rotation`, `zoom`, `offset_x`, `offset_y`) for `end_page_asset`.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub end_page_framing: Option<PageArtworkFramingPatch>,
    /// Ornament and rule printed with the words of the End-of-Volume page.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub end_page_ornament: Option<PageOrnamentPatch>,
    /// Replaces the volume's ordered list of user-added single-page binder inserts.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub added_pages: Option<Vec<AddedPage>>,
    pub drop_cap: Option<DropCapStyle>,
    /// Clears all existing `chapter_overrides` before applying any new entries below.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub clear_chapter_overrides: Option<bool>,
    /// Per-chapter nudges merged into `layout.chapter_overrides` (`null` removes an entry; omitted fields keep prior values).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "NodeId -> patch (null removes).")
    )]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional, type = "Record<string, ChapterOverridePatch | null>")
    )]
    pub chapter_overrides: BTreeMap<NodeId, Option<ChapterOverridePatch>>,
    /// Per-chapter block indices kept attached to the following block (`null` or `[]` clears that node).
    #[serde(default)]
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "NodeId -> block indices (null/[] clears).")
    )]
    #[cfg_attr(
        feature = "ts-rs",
        ts(optional, type = "Record<string, Array<number> | null>")
    )]
    pub keep_with_next_blocks: BTreeMap<NodeId, Option<Vec<usize>>>,
}

/// Partial patch merged onto an existing `ChapterOverride` entry (omitted fields stay unchanged).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ChapterOverridePatch {
    #[cfg_attr(feature = "schemars", schemars(range(min = -4, max = 4)))]
    pub leading_delta_pt: Option<f64>,
    #[cfg_attr(feature = "schemars", schemars(range(min = -0.1, max = 0.2)))]
    pub tracking_em: Option<f64>,
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(with = "Option<AssetId>"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "AssetId | null"))]
    pub drop_cap_asset: Option<Option<AssetId>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct SewingMarksPatch {
    pub mode: Option<SewingMarksMode>,
    /// Total sewing stations along the spine (`2..=12`; outer 2 are kettle stitches).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 2, max = 12), description = "Incl. 2 kettle stitches.")
    )]
    pub stations: Option<usize>,
    /// Head and tail inset (mm) from the trimmed page edges to the outer kettle-stitch marks (`2..=60`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 2, max = 60), description = "Kettle-stitch inset.")
    )]
    pub margin_mm: Option<f64>,
    /// Linen sewing tape width (mm); `0` prints single holes, `>0` prints paired holes straddling each tape (`0..=25`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 25), description = "0 = single holes.")
    )]
    pub tape_width_mm: Option<f64>,
    pub style: Option<SewingMarkStyle>,
}

// Whole-number bounds here and in `SewingMarksPatch` are integer literals:
// JSON Schema reads 5 and 5.0 alike, and `tools/list` has a byte budget.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ImpositionPatch {
    /// Print sheet width in mm (A4 landscape default: 297).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 100, max = 1000), description = "")
    )]
    pub sheet_width_mm: Option<f64>,
    /// Print sheet height in mm (A4 landscape default: 210).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 100, max = 1000), description = "")
    )]
    pub sheet_height_mm: Option<f64>,
    /// Folding layout: folio (2-up, 4 pp/sheet), quarto (4-up, 8 pp/sheet), octavo (8-up, 16 pp/sheet), or sextodecimo (16-up, 32 pp/sheet).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub format: Option<ImpositionFormat>,
    /// Folded sheets per signature (default: 4).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 1, max = 64), description = "")
    )]
    pub sheets_per_signature: Option<usize>,
    pub balance_signatures: Option<bool>,
    /// Use the same sheet count for every signature. Added pages follow `blank_placement`.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub uniform_signatures: Option<bool>,
    /// Explicit non-empty sheets-per-signature list (e.g. `[4, 4, 3]`); pass `null` to return to automatic signatures.
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            schema_with = "crate::model::imposition::custom_signatures_schema",
            description = "Sheets per signature (null = auto)."
        )
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "Array<number> | null"))]
    pub custom_signatures: Option<Option<Vec<usize>>>,
    pub flip_edge: Option<FlipEdge>,
    /// Duplex interleaving or single-sided manual duplex output order.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub duplex_mode: Option<DuplexMode>,
    /// Reverse back-side order for `manual_duplex` / `backs_only` paper re-feeding.
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "For manual_duplex/backs_only.")
    )]
    pub reverse_manual_backs: Option<bool>,
    /// Total inward creep compensation (mm) from outermost to innermost bifolium (`0..=15`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 15), description = "Total inward creep.")
    )]
    pub creep_mm: Option<f64>,
    /// `manual` applies `creep_mm`; `auto` derives the total creep from `paper_caliper_mm` and the largest signature.
    #[cfg_attr(
        feature = "schemars",
        schemars(description = "auto uses paper_caliper_mm.")
    )]
    pub creep_mode: Option<CreepMode>,
    /// Duplex back-side horizontal registration offset (mm) measured upright on BACK (`-25..=25`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -25, max = 25), description = "")
    )]
    pub back_offset_x_mm: Option<f64>,
    /// Duplex back-side vertical registration offset (mm) measured upright on BACK (`-25..=25`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -25, max = 25), description = "")
    )]
    pub back_offset_y_mm: Option<f64>,
    /// Whole-print horizontal correction (mm), `+` moves right on the front (`-5..=5`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -5, max = 5), description = "")
    )]
    pub print_offset_x_mm: Option<f64>,
    /// Whole-print vertical correction (mm), `+` moves up (`-5..=5`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = -5, max = 5), description = "")
    )]
    pub print_offset_y_mm: Option<f64>,
    /// Marks the printer position checked. Setting offsets alone never does.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub printer_checked: Option<bool>,
    /// Page inset from the sheet edge (mm), applied before the print correction moves
    /// either side. Marks can print in it.
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 40), description = "Page inset mm.")
    )]
    pub sheet_margin_mm: Option<f64>,
    /// `'original'` prints 1:1 (shrinking only if oversized); `'fit'` scales proportionally to fill each cell.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub scaling_mode: Option<ScalingMode>,
    /// Hug spine/head folds or center each page in its cell.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub page_positioning: Option<PagePositioning>,
    pub fold_marks: Option<bool>,
    pub trim_marks: Option<bool>,
    pub collation_marks: Option<bool>,
    /// Print subtle head/tail boundary ticks on the outer spine fold.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub spine_bounds_marks: Option<bool>,
    /// Ink tone for bindery marks (`black`, `dark_gray`, `light_gray`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub mark_tone: Option<MarkTone>,
    /// Stroke pattern for fold, trim, and spine-bound lines (`solid`, `dashed`, `dotted`).
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub mark_line_style: Option<MarkLineStyle>,
    /// Kettle-stitch and needle-station piercing guides along the signature fold.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub sewing_marks: Option<SewingMarksPatch>,
    /// Physical page/binding progression (`"ltr"` = left-bound or `"rtl"` = right-bound).
    /// Kept synchronized with `layout.page_direction`.
    #[cfg_attr(feature = "schemars", schemars(description = "Also sets layout."))]
    pub page_direction: Option<PageDirection>,
    /// Where printer padding blank pages are placed relative to text.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub blank_placement: Option<BlankPlacement>,
    /// Extra blank endleaves (1 leaf = 2 pages) before the first page (`0..=8`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 8), description = "Blank leaves before.")
    )]
    pub front_flyleaves: Option<usize>,
    /// Extra blank endleaves (1 leaf = 2 pages) after the last page (`0..=8`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0, max = 8), description = "Blank leaves after.")
    )]
    pub back_flyleaves: Option<usize>,
    /// Rebuild signatures from a 1-based page selection; `!N` entries drop pages. Pass `null`
    /// for all pages.
    #[serde(
        default,
        deserialize_with = "crate::model::deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(
            with = "Option<String>",
            description = "1-based: '1-16,25-32'; !N skips; null=all"
        )
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable, type = "string | null"))]
    pub page_range: Option<Option<String>>,
    /// Quarter turn for imported PDF source pages (ignored for EPUB projects).
    #[cfg_attr(feature = "schemars", schemars(description = "PDF only."))]
    pub source_rotation: Option<SourceRotation>,
    /// Single leaf thickness in mm (80gsm default: `0.105`; `0.04..=0.4`).
    #[cfg_attr(
        feature = "schemars",
        schemars(range(min = 0.04, max = 0.4), description = "Leaf thickness.")
    )]
    pub paper_caliper_mm: Option<f64>,
}

impl ImpositionPatch {
    /// Whether the patch enters printer corrections, so the sheet counts as calibrated anew.
    pub(crate) fn sets_calibration(&self) -> bool {
        self.print_offset_x_mm.is_some()
            || self.print_offset_y_mm.is_some()
            || self.back_offset_x_mm.is_some()
            || self.back_offset_y_mm.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NudgeAction {
    pub node_id: NodeId,
    pub title: String,
    pub before_trailing_lines: usize,
    pub leading_delta_pt: f64,
    pub tracking_em: f64,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NudgeReport {
    pub dry_run: bool,
    pub volume_id: u32,
    pub before_pages: usize,
    pub after_pages: usize,
    pub before_short_trailing: usize,
    pub after_short_trailing: usize,
    pub before_sheets: usize,
    pub after_sheets: usize,
    pub actions: Vec<NudgeAction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
    /// Monotonic session state version at the time this report was produced.
    #[serde(default)]
    pub state_version: u64,
}
