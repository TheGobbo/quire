mod capacity;
mod finder;
pub mod markup;
mod neighbors;
pub(crate) mod repair;
pub mod replace;
mod run_plan;
mod samples;
pub(crate) use samples::counted_title;
mod scoped_captions;
pub mod smarten;
mod splice;

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

pub use crate::model::is_auto_excluded_boilerplate;
use crate::model::{
    AssetId, Block, Caption, ImagePlacement, ImageSpec, Inline, LiteraryNode,
    MAX_IMAGE_CAPTION_CHARS, NodeId, NodeKind, PlainInlineSpan, PlainSpanKind, TextAlign, Work,
    collect_plain_inline_spans, format_image_plain_text, image_source_caption, is_title_page_title,
    normalize_preformatted, preformatted_plain_text, validate_text_field,
};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::SpecError;
use crate::pattern::PatternError;

const PLAIN_NEWLINE_ERR: &str = "plain text edits cannot contain line breaks; use format 'markup' with '<br/>' for an explicit line break";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EditError {
    PlainNewlineUnsupported,
    Markup(MarkupParseError),
    InvalidInput(String),
    Spec(SpecError),
    Pattern(PatternError),
    ArchiveFull(usize),
}

impl EditError {
    pub(crate) fn into_message(self) -> String {
        match self {
            Self::PlainNewlineUnsupported => PLAIN_NEWLINE_ERR.to_string(),
            Self::Markup(err) => err.to_string(),
            Self::InvalidInput(msg) => msg,
            Self::Spec(err) => err.to_string(),
            Self::Pattern(err) => err.into_message(),
            Self::ArchiveFull(bytes) => format!(
                "edit would grow the project past the {} MiB project archive limit",
                bytes / (1024 * 1024)
            ),
        }
    }
}

impl From<MarkupParseError> for EditError {
    fn from(err: MarkupParseError) -> Self {
        Self::Markup(err)
    }
}

impl From<String> for EditError {
    fn from(msg: String) -> Self {
        Self::InvalidInput(msg)
    }
}

impl From<SpecError> for EditError {
    fn from(err: SpecError) -> Self {
        Self::Spec(err)
    }
}

impl From<PatternError> for EditError {
    fn from(err: PatternError) -> Self {
        Self::Pattern(err)
    }
}

pub use crate::model::normalize_inlines;
pub use crate::structure::SplitChapterUnavailableReason;
pub(crate) use capacity::EditBudget;
pub(crate) use finder::NOTE_MARK;
pub use markup::{
    MAX_MARKUP_BYTES, MAX_MARKUP_DEPTH, MarkupParseError, format_inlines_markup,
    parse_inlines_markup,
};
pub(crate) use neighbors::chapter_neighbors;
pub use replace::{
    ChangeOccurrence, DiffMark, DiffRun, DiffSegment, MAX_SAMPLE_LIMIT, NodeMatchCount,
    ReplaceOptions, ReplaceReport, SampleLocationKind, SampleWindow, TypographyDiffSample,
    replace_text,
};
pub(crate) use replace::{nodes_in_scope, replace_text_with_budget, search_text};
pub use smarten::{
    NodeTypographyCount, RuleSamplePair, SmartRule, SmartTypographyOptions, TypographyCleanReport,
    apply_smart_typography, smarten_text, smarten_text_for_lang,
};
use splice::{plain_text_of_inlines, splice_inlines_preserving_structure};

/// Representation format for reading or editing block text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[serde(rename_all = "snake_case")]
pub enum TextFormat {
    #[default]
    Plain,
    Markup,
}

/// Alignment update for a single paragraph or heading block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[serde(rename_all = "snake_case")]
pub enum BlockAlignPatch {
    Inherit,
    Left,
    Center,
    Right,
}

impl BlockAlignPatch {
    pub fn into_option(self) -> Option<TextAlign> {
        match self {
            Self::Inherit => None,
            Self::Left => Some(TextAlign::Left),
            Self::Center => Some(TextAlign::Center),
            Self::Right => Some(TextAlign::Right),
        }
    }
}

/// Options controlling how `read_chapter_with` formats returned blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReadChapterOptions {
    pub format: TextFormat,
    pub include_inlines: bool,
    pub include_neighbors: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EditBlockResult {
    pub changed: bool,
    // The refresh after an acknowledged save may already contain another writer's changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub state_version: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<StructuredWarning>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReadableBlock {
    pub index: usize,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub markup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub align: Option<TextAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub heading_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub inlines: Option<Vec<Inline>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub children: Option<Vec<ReadableBlock>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub list_items: Option<Vec<Vec<Inline>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub list_items_markup: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub table_headers: Option<Vec<Vec<Inline>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub table_headers_markup: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub table_rows: Option<Vec<Vec<Vec<Inline>>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub table_rows_markup: Option<Vec<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub asset_id: Option<AssetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub alt: Option<String>,
    /// UTF-16 cue spans for footnotes, ruby annotations, and line breaks in `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_spans: Vec<PlainInlineSpan>,
    /// Whether this top-level heading, paragraph, or scene break can start a new chapter as a
    /// title point of `split_at`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_split_chapter: bool,
    /// Why this heading, paragraph, or scene break cannot start a new chapter when
    /// `can_split_chapter` is `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub split_chapter_unavailable_reason: Option<SplitChapterUnavailableReason>,
    /// The block opens its chapter, so splitting here renames the chapter from the block
    /// instead of adding one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub split_retitles_chapter: bool,
    /// Whether this top-level block can stay as the first block of an untitled chapter, a
    /// `split_at` point with `keep_block: true`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub split_can_keep_block: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_move_figure_down: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_move_figure_up: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_join_previous_paragraph: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterView {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    /// Derived display/typeset title when `title` is empty (`DA-12`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub display_title: Option<String>,
    pub word_count: usize,
    pub total_blocks: usize,
    pub blocks: Vec<ReadableBlock>,
    // Session version when these blocks were read. Standalone work reads omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub state_version: Option<u64>,
    /// The chapter before this one in manuscript order, when neighbors are requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub prev_neighbor: Option<ChapterNeighbor>,
    /// The chapter after this one in manuscript order, under the same rules as `prev_neighbor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub next_neighbor: Option<ChapterNeighbor>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub is_container: bool,
    // One-based position among content nodes, including chapters left out of print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_position: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub total_chapters: Option<usize>,
}

/// What separates two chapters that follow each other in manuscript order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChapterSeamKind {
    /// Two chapters under the same parent, printed in the same book.
    Chapter,
    /// A part, volume, or book container starts or ends between them.
    Part,
    /// Both print, in different physical books.
    Book,
}

/// A leaf chapter next to the one a `ChapterView` shows, with the seam between them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterNeighbor {
    pub node_id: NodeId,
    pub title: String,
    /// Derived display/typeset title when `title` is empty (`DA-12`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub display_title: Option<String>,
    /// Whitespace-collapsed text nearest the seam: the tail of the last text block of a previous
    /// chapter, the head of the first text block of a next one. `None` when it has no text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub excerpt: Option<String>,
    pub seam_kind: ChapterSeamKind,
    /// The shown chapter can merge onto this one. Only a previous neighbor sets it, under the
    /// rule `NodeSummary.can_merge_with_previous` reports.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_merge_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BoilerplateCandidate {
    pub node_id: NodeId,
    pub title: String,
    pub kind: NodeKind,
    pub word_count: usize,
    pub reason: String,
    /// True for a title page or half title from the source. Leaving out every listed node in one
    /// go must leave this one alone: Quire leaves it out of a new book only because Quire can print
    /// its own title page, and a user who puts it back wants it printed. The structure report
    /// lists it only while it is out of every book.
    #[serde(default)]
    pub skip_in_bulk_exclusion: bool,
}

/// Returns a numbered slice of blocks in a node, with `image_overrides` applied to image captions.
pub fn read_chapter(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    node_id: NodeId,
    offset: usize,
    limit: usize,
) -> Option<ChapterView> {
    read_chapter_with(
        work,
        image_overrides,
        node_id,
        offset,
        limit,
        ReadChapterOptions::default(),
    )
}

/// Returns a numbered slice of blocks in a node with optional canonical markup and inline AST data.
pub fn read_chapter_with(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    node_id: NodeId,
    offset: usize,
    limit: usize,
    options: ReadChapterOptions,
) -> Option<ChapterView> {
    let node = work.find_node(node_id)?;
    let end = offset.saturating_add(limit).min(node.blocks.len());
    let slice = if offset >= node.blocks.len() {
        &[][..]
    } else {
        &node.blocks[offset..end]
    };

    let blocks = slice
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let index = offset + i;
            let mut block = build_readable_block(
                node.id,
                &[],
                b,
                index,
                &node.blocks,
                image_overrides,
                options,
            );
            let split = crate::structure::split_point_availability(node, index);
            block.can_split_chapter = split.can_split;
            block.split_chapter_unavailable_reason = split.reason;
            block.split_retitles_chapter = split.retitles;
            block.can_join_previous_paragraph = repair::can_join(&node.blocks, index);
            block.can_move_figure_up =
                repair::figure_move(&node.blocks, index, crate::command::MoveDirection::Up)
                    .is_some();
            block.can_move_figure_down =
                repair::figure_move(&node.blocks, index, crate::command::MoveDirection::Down)
                    .is_some();
            block.split_can_keep_block = split.keeps;
            block
        })
        .collect();

    let display_title = node.title.trim().is_empty().then(|| {
        work.resolved_node_title(
            node.id,
            work.effective_language(),
            &work.whole_work_chapter_numbers(),
        )
    });
    Some(ChapterView {
        state_version: None,
        node_id: node.id,
        kind: node.kind,
        title: node.title.clone(),
        display_title,
        word_count: node.own_word_count(),
        total_blocks: node.blocks.len(),
        blocks,
        is_container: !node.children.is_empty(),
        chapter_position: None,
        total_chapters: None,
        prev_neighbor: None,
        next_neighbor: None,
    })
}

/// A quote's flattened text is the coordinate system for match offsets. Keep
/// source padding as in Block::plain_text, but resolve each nested image at its
/// full path so a caption override displaces the source text and alt.
fn quote_text(
    node_id: NodeId,
    path: &mut Vec<usize>,
    block: &Block,
    overrides: &BTreeMap<AssetId, ImageSpec>,
) -> String {
    match block {
        Block::BlockQuote(children) => {
            let mut text = String::new();
            for (index, child) in children.iter().enumerate() {
                if index > 0 {
                    text.push('\n');
                }
                path.push(index);
                text.push_str(&quote_text(node_id, path, child, overrides));
                path.pop();
            }
            text
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let key = ImageSpec::occurrence_key_path(node_id, path);
            image_review_text(overrides, asset_id, &key, caption.as_deref(), alt)
        }
        _ => block.plain_text(),
    }
}

fn image_review_text(
    overrides: &BTreeMap<AssetId, ImageSpec>,
    asset: &AssetId,
    key: &str,
    source: Option<&str>,
    alt: &str,
) -> String {
    let spec = overrides.get(asset).unwrap_or(ImageSpec::default_ref());
    let caption = match spec.resolve_caption_for_key(key, source.map(Caption::Text)) {
        Some(Caption::Text(text)) => Some(text),
        _ => None,
    };
    format_image_plain_text(asset, caption, alt)
}

fn build_readable_block(
    node_id: NodeId,
    path_prefix: &[usize],
    b: &Block,
    index: usize,
    siblings: &[Block],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    options: ReadChapterOptions,
) -> ReadableBlock {
    let kind = match b {
        Block::Paragraph { .. } => "paragraph",
        Block::Heading { .. } => "heading",
        Block::SceneBreak => "scene_break",
        Block::BlockQuote(_) => "blockquote",
        Block::List { ordered: true, .. } => "ordered_list",
        Block::List { ordered: false, .. } => "unordered_list",
        Block::Table { .. } => "table",
        Block::Image { .. } => "image",
        Block::Preformatted { .. } => "preformatted",
    }
    .to_string();

    let want_markup = options.format == TextFormat::Markup;
    let mut markup = None;
    let mut align = None;
    let mut heading_level = None;
    let mut inlines = None;
    let mut children = None;
    let mut list_items = None;
    let mut list_items_markup = None;
    let mut table_headers = None;
    let mut table_headers_markup = None;
    let mut table_rows = None;
    let mut table_rows_markup = None;

    match b {
        Block::Paragraph {
            content,
            align: blk_align,
        } => {
            markup = want_markup.then(|| format_inlines_markup(content));
            align = *blk_align;
            inlines = options.include_inlines.then(|| content.clone());
        }
        Block::Heading {
            level,
            content,
            align: blk_align,
        } => {
            markup = want_markup.then(|| format_inlines_markup(content));
            align = *blk_align;
            heading_level = Some(*level);
            inlines = options.include_inlines.then(|| content.clone());
        }
        Block::Preformatted { content, .. } => {
            markup = want_markup.then(|| format_inlines_markup(content));
            inlines = options.include_inlines.then(|| content.clone());
        }
        Block::BlockQuote(inner) => {
            let mut next_path = Vec::with_capacity(path_prefix.len() + 1);
            next_path.extend_from_slice(path_prefix);
            next_path.push(index);
            children = (options.include_inlines || want_markup).then(|| {
                inner
                    .iter()
                    .enumerate()
                    .map(|(ci, child)| {
                        build_readable_block(
                            node_id,
                            &next_path,
                            child,
                            ci,
                            inner,
                            image_overrides,
                            options,
                        )
                    })
                    .collect()
            });
        }
        Block::List { items, .. } => {
            list_items = options.include_inlines.then(|| items.clone());
            list_items_markup =
                want_markup.then(|| items.iter().map(|it| format_inlines_markup(it)).collect());
        }
        Block::Table { headers, rows } => {
            table_headers = options.include_inlines.then(|| headers.clone());
            table_headers_markup =
                want_markup.then(|| headers.iter().map(|c| format_inlines_markup(c)).collect());
            table_rows = options.include_inlines.then(|| rows.clone());
            table_rows_markup = want_markup.then(|| {
                rows.iter()
                    .map(|row| row.iter().map(|c| format_inlines_markup(c)).collect())
                    .collect()
            });
        }
        Block::SceneBreak | Block::Image { .. } => {}
    }

    let (asset_id, caption, alt, text, plain_spans) = match b {
        Block::Image { asset_id, alt, .. } => {
            let spec = image_overrides
                .get(asset_id)
                .unwrap_or(ImageSpec::default_ref());
            let mut path = Vec::with_capacity(path_prefix.len() + 1);
            path.extend_from_slice(path_prefix);
            path.push(index);
            let occ_key = ImageSpec::occurrence_key_path(node_id, &path);
            let caption = spec
                .resolve_caption_for_key(&occ_key, image_source_caption(siblings, index))
                .and_then(|c| match c {
                    Caption::Text(text) => Some(text.trim().to_string()),
                    Caption::Paired(_) => None,
                });
            let text = format_image_plain_text(asset_id, caption.as_deref(), alt);
            (
                Some(asset_id.clone()),
                caption,
                (!alt.is_empty()).then(|| alt.clone()),
                text,
                Vec::new(),
            )
        }
        Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
            let (text, spans) = collect_plain_inline_spans(content);
            (None, None, None, text, spans)
        }
        Block::Preformatted { content, .. } => {
            // Lines join with `\n`, which a plain edit takes back as line breaks, so only the
            // breaks inside a footnote (still spaces there) stay cues.
            let (_, spans) = collect_plain_inline_spans(content);
            let notes: Vec<(usize, usize)> = spans
                .iter()
                .filter(|s| s.kind == PlainSpanKind::Footnote)
                .map(|s| (s.start, s.end))
                .collect();
            let spans = spans
                .into_iter()
                .filter(|s| {
                    s.kind != PlainSpanKind::LineBreak
                        || notes.iter().any(|&(a, b)| a <= s.start && s.end <= b)
                })
                .collect();
            (None, None, None, preformatted_plain_text(content), spans)
        }
        Block::BlockQuote(_) if !image_overrides.is_empty() && b.contains_image() => {
            let mut path = path_prefix.to_vec();
            path.push(index);
            (
                None,
                None,
                None,
                quote_text(node_id, &mut path, b, image_overrides),
                Vec::new(),
            )
        }
        _ => (None, None, None, b.plain_text(), Vec::new()),
    };

    ReadableBlock {
        index,
        kind,
        text,
        markup,
        align,
        heading_level,
        inlines,
        children,
        list_items,
        list_items_markup,
        table_headers,
        table_headers_markup,
        table_rows,
        table_rows_markup,
        asset_id,
        caption,
        alt,
        plain_spans,
        can_split_chapter: false,
        split_chapter_unavailable_reason: None,
        split_retitles_chapter: false,
        can_join_previous_paragraph: false,
        can_move_figure_up: false,
        can_move_figure_down: false,
        split_can_keep_block: false,
    }
}

/// Updates the plain text of a single block cleanly.
pub fn edit_block_text(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: String,
) -> Result<EditBlockResult, String> {
    edit_block_text_with(
        work,
        node_id,
        block_index,
        Some(new_text),
        TextFormat::Plain,
        None,
    )
}

/// Updates the text (plain or canonical inline markup) and/or semantic alignment of a single block.
///
/// - In `TextFormat::Plain`, computes a bounded multi-hunk diff so targeted edits on opposite
///   sides of untouched `Emphasis`/`Strong`/`Ruby`/`Footnote` spans keep them intact, and warns
///   explicitly if an edit overlaps and flattens formatting, ruby, or footnote nodes.
/// - In `TextFormat::Markup`, parses canonical inline markup strictly (`<b>`, `<i>`, `<sup>`,
///   `<sub>`, `<br/>`, `<fn>`, `<ruby>BASE<rt>RT</rt></ruby>`) with zero silent loss and rejects
///   invalid markup without mutating the document.
/// - Returns `changed: false` on a no-op edit so callers avoid pushing spurious undo snapshots.
pub fn edit_block_text_with(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: Option<String>,
    format: TextFormat,
    align_patch: Option<BlockAlignPatch>,
) -> Result<EditBlockResult, String> {
    let empty = BTreeMap::new();
    let mut capacity = EditBudget::manuscript(work, &empty).capacity;
    edit_block_text_with_detail(
        work,
        &empty,
        node_id,
        block_index,
        new_text,
        format,
        align_patch,
        &mut capacity,
    )
    .map(|(res, _, _)| res)
    .map_err(EditError::into_message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptionMaskReason {
    Override,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageCaptionState<'a> {
    Hidden,
    OccurrenceOverride(&'a str),
    Override(&'a str),
    Source,
}

/// Active caption target for an image block during bulk read/validate passes (`replace_text`
/// validation and diff-segment preview).
pub(crate) enum ActiveImageCaption<'a> {
    Hidden,
    OccurrenceOverride(&'a str),
    Override(&'a str),
    Source(&'a str),
    None,
}

/// Mutable caption target for an image block during bulk text passes (`replace_text` and
/// `apply_smart_typography`).
pub(super) enum EditableImageCaption<'a> {
    Skip,
    Override(&'a mut String),
    Source(&'a mut String),
}

pub(super) fn image_caption_state<'a>(
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    asset_id: &AssetId,
    occ_key: &str,
) -> ImageCaptionState<'a> {
    match image_overrides.get(asset_id) {
        Some(spec) if spec.placement == ImagePlacement::Hidden => ImageCaptionState::Hidden,
        Some(spec) => {
            if let Some(ov) = spec.occurrence_caption_overrides.get(occ_key) {
                ImageCaptionState::OccurrenceOverride(ov.as_str())
            } else if let Some(ov) = spec.caption_override.as_deref() {
                ImageCaptionState::Override(ov)
            } else {
                ImageCaptionState::Source
            }
        }
        None => ImageCaptionState::Source,
    }
}

/// Resolves the active readable caption for a `Block::Image`, applying the shared `Hidden` skip,
/// blank-override skip, and single-visit `handled_overrides` deduplication for shared overrides.
pub(crate) fn active_image_caption<'a>(
    asset_id: &AssetId,
    occ_key: &str,
    caption: Option<&'a str>,
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &HashSet<AssetId>,
) -> ActiveImageCaption<'a> {
    match image_caption_state(image_overrides, asset_id, occ_key) {
        ImageCaptionState::Hidden => ActiveImageCaption::Hidden,
        ImageCaptionState::OccurrenceOverride(ov) => {
            if !ov.trim().is_empty() {
                ActiveImageCaption::OccurrenceOverride(ov)
            } else {
                ActiveImageCaption::None
            }
        }
        ImageCaptionState::Override(ov) => {
            if !ov.trim().is_empty() && !handled_overrides.contains(asset_id) {
                ActiveImageCaption::Override(ov)
            } else {
                ActiveImageCaption::None
            }
        }
        ImageCaptionState::Source => match caption {
            Some(c) => ActiveImageCaption::Source(c),
            None => ActiveImageCaption::None,
        },
    }
}

/// Resolves the mutable caption string for a `Block::Image` during bulk edit passes, marking
/// visited asset-level `caption_override` entries in `handled_overrides` so shared overrides run once.
pub(super) fn resolve_editable_image_caption<'a>(
    asset_id: &AssetId,
    occ_key: &str,
    caption: &'a mut Option<String>,
    image_overrides: &'a mut BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &mut HashSet<AssetId>,
) -> EditableImageCaption<'a> {
    match image_caption_state(image_overrides, asset_id, occ_key) {
        ImageCaptionState::Hidden => EditableImageCaption::Skip,
        ImageCaptionState::OccurrenceOverride(ov) => {
            if ov.trim().is_empty() {
                return EditableImageCaption::Skip;
            }
            let ov_mut = image_overrides
                .get_mut(asset_id)
                .and_then(|s| s.occurrence_caption_overrides.get_mut(occ_key))
                .expect("occurrence override present");
            EditableImageCaption::Override(ov_mut)
        }
        ImageCaptionState::Override(ov) => {
            if !handled_overrides.insert(asset_id.clone()) || ov.trim().is_empty() {
                return EditableImageCaption::Skip;
            }
            let ov_mut = image_overrides
                .get_mut(asset_id)
                .and_then(|s| s.caption_override.as_mut())
                .expect("override present");
            EditableImageCaption::Override(ov_mut)
        }
        ImageCaptionState::Source => match caption.as_mut() {
            Some(c) => EditableImageCaption::Source(c),
            None => EditableImageCaption::Skip,
        },
    }
}

pub(super) fn image_caption_mask(
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    asset_id: &AssetId,
    occ_key: &str,
) -> Option<CaptionMaskReason> {
    match image_caption_state(image_overrides, asset_id, occ_key) {
        ImageCaptionState::Hidden => Some(CaptionMaskReason::Hidden),
        ImageCaptionState::OccurrenceOverride(_) | ImageCaptionState::Override(_) => {
            Some(CaptionMaskReason::Override)
        }
        ImageCaptionState::Source => None,
    }
}

/// Returns the preceding image's `AssetId` and mask reason when `blocks[idx]` is a paired
/// `"Fig. N"` caption paragraph suppressed by an active caption override on a visible image.
/// Hiding an image leaves a heuristically paired prose paragraph untouched.
pub(crate) fn masked_paired_image_at<'a>(
    node_id: NodeId,
    path_prefix: &[usize],
    blocks: &'a [Block],
    idx: usize,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> Option<(&'a AssetId, CaptionMaskReason)> {
    if idx == 0 {
        return None;
    }
    if let Some(Block::Image { asset_id, .. }) = blocks.get(idx - 1)
        && matches!(
            image_source_caption(blocks, idx - 1),
            Some(Caption::Paired(_))
        )
    {
        let mut path = Vec::with_capacity(path_prefix.len() + 1);
        path.extend_from_slice(path_prefix);
        path.push(idx - 1);
        let occ_key = ImageSpec::occurrence_key_path(node_id, &path);
        if matches!(
            image_caption_mask(image_overrides, asset_id, &occ_key),
            Some(CaptionMaskReason::Override)
        ) {
            return Some((asset_id, CaptionMaskReason::Override));
        }
    }
    None
}

fn masked_caption_warning(asset_id: &AssetId, reason: CaptionMaskReason) -> StructuredWarning {
    match reason {
        CaptionMaskReason::Override => StructuredWarning::from(WarningDetail::EditCaptionMasked {
            asset_id: asset_id.0.clone(),
        }),
        CaptionMaskReason::Hidden => StructuredWarning::from(WarningDetail::EditCaptionHidden {
            asset_id: asset_id.0.clone(),
        }),
    }
}

/// Internal variant returning `(result, text_changed, block_json_delta)` so session undo history
/// can label alignment-only edits `"edit_block_align"` and update `WorkMetricsCache` without
/// re-serializing the old and new blocks a second time.
#[allow(clippy::too_many_arguments)]
pub(crate) fn edit_block_text_with_detail(
    work: &mut Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    node_id: NodeId,
    block_index: usize,
    new_text: Option<String>,
    format: TextFormat,
    align_patch: Option<BlockAlignPatch>,
    capacity: &mut crate::archive::EditCapacity,
) -> Result<(EditBlockResult, bool, i64), EditError> {
    if new_text.is_none() && align_patch.is_none() {
        return Err(EditError::InvalidInput(
            "edit_block requires at least one of 'new_text' or 'align'".into(),
        ));
    }
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| EditError::InvalidInput(format!("node {} not found", node_id.0)))?;
    if node.blocks.is_empty() && !node.children.is_empty() {
        return Err(EditError::InvalidInput(format!(
            "node {} is a container with no direct text blocks; target a child chapter node instead",
            node_id.0
        )));
    }
    if block_index >= node.blocks.len() {
        return Err(EditError::InvalidInput(format!(
            "block index {block_index} out of bounds"
        )));
    }

    let block = &mut node.blocks[block_index];
    let mut candidate = block.clone();
    let (text_changed, align_changed, mut warnings) = match &mut candidate {
        Block::Paragraph {
            content: inlines,
            align,
        }
        | Block::Heading {
            content: inlines,
            align,
            ..
        } => apply_inline_edit(inlines, Some(align), new_text, format, align_patch)?,
        Block::Preformatted { content, .. } => {
            if align_patch.is_some() {
                return Err(EditError::InvalidInput(
                    "cannot set text alignment on a preformatted block".into(),
                ));
            }
            apply_preformatted_edit(content, new_text, format)?
        }
        Block::Image {
            asset_id, caption, ..
        } => {
            if align_patch.is_some() {
                return Err(EditError::InvalidInput(
                    "cannot set text alignment on an image block; adjust image alignment instead"
                        .into(),
                ));
            }
            if format == TextFormat::Markup {
                return Err(EditError::InvalidInput(
                    "image captions are plain text and do not accept format 'markup'".into(),
                ));
            }
            let next_text = new_text.ok_or_else(|| {
                EditError::InvalidInput(
                    "missing required string field 'new_text' for image caption edit".to_string(),
                )
            })?;
            if next_text.len() > MAX_MARKUP_BYTES {
                return Err(EditError::InvalidInput(format!(
                    "image caption exceeds maximum size of {MAX_MARKUP_BYTES} bytes"
                )));
            }
            validate_text_field(&next_text, "image caption", MAX_IMAGE_CAPTION_CHARS)?;
            let next = if next_text.trim().is_empty() {
                None
            } else {
                Some(next_text)
            };
            if *caption == next {
                (false, false, Vec::new())
            } else {
                *caption = next;
                let occ_key = ImageSpec::occurrence_key(node_id, block_index);
                let warnings = image_caption_mask(image_overrides, asset_id, &occ_key)
                    .map(|reason| masked_caption_warning(asset_id, reason))
                    .into_iter()
                    .collect();
                (true, false, warnings)
            }
        }
        Block::SceneBreak | Block::BlockQuote(_) | Block::List { .. } | Block::Table { .. } => {
            return Err(EditError::InvalidInput(
                "cannot edit text or alignment on a scene_break, list, table, or nested blockquote directly"
                    .into(),
            ));
        }
    };
    let mut growth = 0i64;
    if text_changed || align_changed {
        growth = crate::archive::json_bytes(&candidate) - crate::archive::json_bytes(block);
        *capacity = capacity.after(growth).map_err(EditError::ArchiveFull)?;
        *block = candidate;
    }
    // Decide pairing on the post-edit paragraph so un-pairing never emits a false
    // warning and editing a paragraph into a masked "Fig. N" caption warns accurately.
    if text_changed
        && !matches!(block, Block::Image { .. })
        && let Some((asset_id, reason)) =
            masked_paired_image_at(node_id, &[], &node.blocks, block_index, image_overrides)
    {
        warnings.push(masked_caption_warning(asset_id, reason));
    }
    Ok((
        EditBlockResult {
            changed: text_changed || align_changed,
            state_version: None,
            warnings,
        },
        text_changed,
        growth,
    ))
}

/// Applies a text and/or alignment edit to one inline run. `align` is `None` for block kinds
/// that carry no alignment. Returns `(text_changed, align_changed, warnings)`.
fn apply_inline_edit(
    inlines: &mut Vec<Inline>,
    align: Option<&mut Option<TextAlign>>,
    new_text: Option<String>,
    format: TextFormat,
    align_patch: Option<BlockAlignPatch>,
) -> Result<(bool, bool, Vec<StructuredWarning>), EditError> {
    let mut text_changed = false;
    let mut align_changed = false;
    let mut warnings = Vec::new();

    if let Some(next_text) = new_text {
        match format {
            TextFormat::Markup => {
                let parsed = parse_inlines_markup(&next_text)?;
                let current_norm = normalize_inlines(inlines.clone());
                if parsed != current_norm {
                    *inlines = parsed;
                    text_changed = true;
                }
            }
            TextFormat::Plain => {
                if next_text.len() > MAX_MARKUP_BYTES {
                    return Err(EditError::InvalidInput(format!(
                        "block text exceeds maximum size of {MAX_MARKUP_BYTES} bytes"
                    )));
                }
                if next_text.contains('\0') {
                    return Err(EditError::InvalidInput(
                        "block text must not contain NUL bytes".into(),
                    ));
                }
                if next_text.contains(['\n', '\r']) {
                    return Err(EditError::PlainNewlineUnsupported);
                }
                let old_plain = plain_text_of_inlines(inlines);
                if next_text != old_plain {
                    warnings = splice_inlines_preserving_structure(inlines, &old_plain, &next_text);
                    text_changed = true;
                }
            }
        }
    }

    if let (Some(patch), Some(align)) = (align_patch, align) {
        let next_align = patch.into_option();
        if *align != next_align {
            *align = next_align;
            align_changed = true;
        }
    }
    Ok((text_changed, align_changed, warnings))
}

/// Applies a text edit to a preformatted block. Both formats take its lines as newlines (markup
/// also as `<br/>`), and the result always goes through `model::normalize_preformatted`, so the
/// block keeps its stored shape whatever the text holds. In plain format the plain text is the
/// block's lines joined with `\n`, which an unstyled block round-trips exactly; styled runs and
/// footnotes keep the structure-preserving splice that paragraphs use.
fn apply_preformatted_edit(
    content: &mut Vec<Inline>,
    new_text: Option<String>,
    format: TextFormat,
) -> Result<(bool, bool, Vec<StructuredWarning>), EditError> {
    let Some(next_text) = new_text else {
        return Ok((false, false, Vec::new()));
    };
    let mut warnings = Vec::new();
    let next = match format {
        TextFormat::Markup => normalize_preformatted(parse_inlines_markup(&next_text)?),
        TextFormat::Plain => {
            if next_text.len() > MAX_MARKUP_BYTES {
                return Err(EditError::InvalidInput(format!(
                    "block text exceeds maximum size of {MAX_MARKUP_BYTES} bytes"
                )));
            }
            if next_text.contains('\0') {
                return Err(EditError::InvalidInput(
                    "block text must not contain NUL bytes".into(),
                ));
            }
            let next_plain = next_text.replace("\r\n", "\n").replace('\r', "\n");
            if next_plain == preformatted_plain_text(content) {
                return Ok((false, false, Vec::new()));
            }
            // Line breaks become newline text first, so an edit across them is a text edit.
            let mut as_text = normalize_inlines(breaks_as_newline_text(content.clone()));
            let old_plain = plain_text_of_inlines(&as_text);
            warnings = splice_inlines_preserving_structure(&mut as_text, &old_plain, &next_plain);
            normalize_preformatted(as_text)
        }
    };
    if next == *content {
        return Ok((false, false, Vec::new()));
    }
    *content = next;
    Ok((true, false, warnings))
}

/// Every line break outside footnotes as newline text, the inverse of what
/// `model::normalize_preformatted` reads.
fn breaks_as_newline_text(content: Vec<Inline>) -> Vec<Inline> {
    content
        .into_iter()
        .map(|inline| match inline {
            Inline::LineBreak => Inline::Text("\n".into()),
            Inline::Emphasis(children) => Inline::Emphasis(breaks_as_newline_text(children)),
            Inline::Strong(children) => Inline::Strong(breaks_as_newline_text(children)),
            other => other,
        })
        .collect()
}

/// Deletes multiple blocks in a node atomically (validates every index before mutating).
pub fn delete_blocks(
    work: &mut Work,
    node_id: NodeId,
    block_indices: &[usize],
) -> Result<usize, String> {
    if block_indices.is_empty() {
        return Err("block_indices must not be empty".into());
    }
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if node.blocks.is_empty() && !node.children.is_empty() {
        return Err(format!(
            "node {} is a container with no direct text blocks; target a child chapter node instead",
            node_id.0
        ));
    }
    let len = node.blocks.len();
    let mut to_remove = std::collections::HashSet::with_capacity(block_indices.len());
    for &idx in block_indices {
        if idx >= len {
            return Err(format!(
                "block index {idx} out of bounds (total blocks: {len})"
            ));
        }
        if !to_remove.insert(idx) {
            return Err(format!("duplicate block index {idx} in block_indices"));
        }
    }
    let mut current = 0usize;
    node.blocks.retain(|_| {
        let keep = !to_remove.contains(&current);
        current += 1;
        keep
    });
    Ok(to_remove.len())
}

/// Inspects nodes and surfaces suspected boilerplate (Project Gutenberg legal text,
/// webnovel scraper colophons, generated HTML TOCs) without falsely flagging real story
/// chapters, Glossaries, Indexes, or illustrated plate pages. Every node left out of default
/// volumes is listed, and a few more that only look like boilerplate are flagged but kept. A half
/// title or title page is listed with `skip_in_bulk_exclusion`, so leaving out the listed
/// boilerplate in one go keeps a title page the user put back.
pub fn detect_boilerplate(work: &Work) -> Vec<BoilerplateCandidate> {
    let mut out = Vec::new();
    let mut sample = String::new();
    for node in work.reading_order_nodes() {
        let (auto_reason, suspected) = classify_node_boilerplate(node, &mut sample);
        if let Some(r) = auto_reason.or(suspected) {
            out.push(BoilerplateCandidate {
                node_id: node.id,
                title: node.title.clone(),
                kind: node.kind,
                word_count: node.word_count(),
                reason: r.to_string(),
                skip_in_bulk_exclusion: is_title_page_title(&node.title),
            });
        }
    }
    out
}

/// Evaluates both auto-exclusion and suspected-boilerplate rules in a single pass over the
/// node's opening sample, reusing `sample_buf` across nodes.
pub(crate) fn classify_node_boilerplate(
    node: &LiteraryNode,
    sample_buf: &mut String,
) -> (Option<&'static str>, Option<&'static str>) {
    let title_low = node.title.trim().to_ascii_lowercase();
    crate::model::work::boilerplate_sample_into(node, sample_buf);
    let auto = crate::model::work::auto_exclusion_reason_with_sample(node, &title_low, sample_buf);
    let suspected = if auto.is_some() {
        None
    } else {
        suspected_boilerplate_reason_with_sample(node, &title_low, sample_buf)
    };
    (auto, suspected)
}

/// Boilerplate a node only looks like: flagged in the structure report, kept in default volumes.
fn suspected_boilerplate_reason_with_sample(
    node: &LiteraryNode,
    title_low: &str,
    sample: &str,
) -> Option<&'static str> {
    if (title_low == "information" || title_low == "notes" || node.has_fewer_words_than(200))
        && (sample.contains("9kafe.com")
            || sample.contains("ebook from ")
            || sample.contains("previous index next"))
    {
        return Some("E-book scraper colophon / notes");
    }
    if title_low == "notes"
        && node.has_fewer_words_than(120)
        && (sample.contains("transcrib")
            || sample.contains("gutenberg")
            || sample.contains("ebook")
            || sample.contains("http"))
    {
        return Some("Transcriber or scraper notes");
    }
    None
}

#[cfg(test)]
mod pattern_tests;
#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod tests;
