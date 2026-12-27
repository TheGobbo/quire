use std::cell::LazyCell;
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::SpecError;
use crate::model::bounds::{IntBound, MAX_PAGE_TITLE_CHARS};
use crate::model::{
    AssetId, Block, ImageSpec, Inline, LiteraryNode, MAX_IMAGE_CAPTION_CHARS, NodeId, Work,
    validate_text_field,
};
use crate::policy::MAX_COUNTED_TITLE_BYTES;

use super::EditError;
use super::capacity::{EditBudget, EditGrowth};
use super::finder::Finder;
use super::markup::{check_markup_growth, markup_bytes};
use super::run_plan::{RunMatches, RunPlan};
use super::samples::{CaptionTrim, SampleCursor, SampleText, counted_title, room_for_samples};
use super::scoped_captions::CaptionScope;
use super::smarten::SmartRule;
use super::{
    ActiveImageCaption, EditableImageCaption, ImageCaptionState, active_image_caption,
    image_caption_state, masked_paired_image_at, resolve_editable_image_caption,
};
use crate::archive::json_bytes;

/// Stable identifier of one change occurrence inside a node's title or block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ChangeOccurrence {
    pub node_id: NodeId,
    /// `None` means the node's title; `Some(idx)` means block index `idx`.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(description = "null = title"))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    /// 0-based index of this change among all matches in the item (`DiffSegment.ordinal`). A match
    /// that is left out or stays as it is has its number too.
    #[cfg_attr(feature = "schemars", schemars(description = ""))]
    pub ordinal: usize,
}

/// Exact position of a change inside an inline AST leaf or plain string.
///
/// Offsets are UTF-16 code-unit indices (matching JavaScript `String.slice`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DiffMark {
    /// Path from the sampled block to this text. Quotes and lists prefix the child index,
    /// tables prefix row (0 for headers, 1-based body) and column. Remaining indices follow
    /// inline children. Titles and captions add no inline indices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaf: Vec<usize>,
    pub start: usize,
    pub end: usize,
}

/// One stretch of what a change leaves, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DiffRun {
    /// Path from the sampled block, as in [`DiffMark::leaf`]. At a leaf the text has the leaf's
    /// formatting and ruby reading, and two runs of one ruby in a row are two rubies. At an
    /// emphasis, a note or the whole run of inlines it is plain text there.
    pub path: Vec<usize>,
    pub text: String,
    /// A line break, which reads as a space.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub line_break: bool,
}

/// Kind of item a `TypographyDiffSample` describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SampleLocationKind {
    Title,
    Paragraph,
    Heading,
    Blockquote,
    List,
    Table,
    Preformatted,
    Caption,
    CaptionOverride,
}

pub(super) fn sample_location_kind_for_block(
    node_id: NodeId,
    bidx: usize,
    block: &Block,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
) -> SampleLocationKind {
    match block {
        Block::Paragraph { .. } => SampleLocationKind::Paragraph,
        Block::Heading { .. } => SampleLocationKind::Heading,
        Block::BlockQuote(_) => SampleLocationKind::Blockquote,
        Block::List { .. } => SampleLocationKind::List,
        Block::Table { .. } => SampleLocationKind::Table,
        Block::Preformatted { .. } => SampleLocationKind::Preformatted,
        Block::Image { asset_id, .. } => {
            let occ_key = ImageSpec::occurrence_key(node_id, bidx);
            match image_caption_state(image_overrides, asset_id, &occ_key) {
                ImageCaptionState::OccurrenceOverride(_) | ImageCaptionState::Override(_) => {
                    SampleLocationKind::CaptionOverride
                }
                _ => SampleLocationKind::Caption,
            }
        }
        Block::SceneBreak => SampleLocationKind::Paragraph,
    }
}

/// The nodes whose title and blocks a text edit reads, or `None` for the whole manuscript: what the
/// nodes of `scope` hold, or with `own_only` these nodes themselves.
pub(crate) fn nodes_in_scope(
    work: &Work,
    scope: Option<&[NodeId]>,
    own_only: bool,
) -> Result<Option<Vec<NodeId>>, String> {
    let Some(ids) = scope else {
        return if own_only {
            Err("own_only needs the nodes to read in scope_node_ids".into())
        } else {
            Ok(None)
        };
    };
    if !own_only {
        return work.expand_node_ids(ids).map(Some);
    }
    let nodes = work.node_map();
    match ids.iter().find(|id| !nodes.contains_key(id)) {
        Some(id) => Err(format!("unknown node_id {}", id.0)),
        None => Ok(Some(ids.to_vec())),
    }
}

/// Per-change selection filter built from `skip` or `only`.
pub(super) struct SelectionFilter {
    mode: SelectionMode,
}

enum SelectionMode {
    All,
    Skip(HashSet<ChangeOccurrence>),
    Only {
        entries: HashSet<ChangeOccurrence>,
        nodes: HashSet<NodeId>,
    },
}

impl SelectionFilter {
    pub(super) fn new(
        skip: Option<&[ChangeOccurrence]>,
        only: Option<&[ChangeOccurrence]>,
    ) -> Result<Self, String> {
        if skip.is_some() && only.is_some() {
            return Err("cannot specify both 'skip' and 'only' in the same edit operation".into());
        }
        if let Some(list) = skip {
            if list.is_empty() {
                return Ok(Self {
                    mode: SelectionMode::All,
                });
            }
            return Ok(Self {
                mode: SelectionMode::Skip(list.iter().copied().collect()),
            });
        }
        if let Some(list) = only {
            let entries: HashSet<ChangeOccurrence> = list.iter().copied().collect();
            let nodes: HashSet<NodeId> = entries.iter().map(|e| e.node_id).collect();
            return Ok(Self {
                mode: SelectionMode::Only { entries, nodes },
            });
        }
        Ok(Self {
            mode: SelectionMode::All,
        })
    }

    pub(super) fn is_only(&self) -> bool {
        matches!(self.mode, SelectionMode::Only { .. })
    }

    pub(super) fn allows_node(&self, node_id: NodeId) -> bool {
        match &self.mode {
            SelectionMode::All | SelectionMode::Skip(_) => true,
            SelectionMode::Only { nodes, .. } => nodes.contains(&node_id),
        }
    }

    pub(super) fn allows(
        &self,
        node_id: NodeId,
        block_index: Option<usize>,
        ordinal: usize,
    ) -> bool {
        let key = ChangeOccurrence {
            node_id,
            block_index,
            ordinal,
        };
        match &self.mode {
            SelectionMode::All => true,
            SelectionMode::Skip(set) => !set.contains(&key),
            SelectionMode::Only { entries, .. } => entries.contains(&key),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReplaceReport {
    pub dry_run: bool,
    /// Every selected match in scope (titles included when asked), not only the sampled ones.
    #[serde(default)]
    pub matches: usize,
    /// The matches among them that the replacement changes. The others stay as they are, down to
    /// formatting and line breaks. A search changes none, and the counts and samples below take
    /// every match instead.
    pub replacements: usize,
    pub affected_nodes: Vec<NodeId>,
    /// Changes per node (including container subtree sums when `is_container == true`), in reading order.
    #[serde(default)]
    pub by_node: Vec<NodeMatchCount>,
    /// The nodes whose title this run would leave blank, in reading order. A preview lists them, so
    /// a reader can leave those changes out. The edit itself is refused while there is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub emptied_titles: Vec<NodeId>,
    /// Changed items (titles and blocks) the sample window selects from.
    #[serde(default)]
    pub samples_total: usize,
    /// The changed items of the window. A report that grows too large ends before `limit`, and the
    /// next window starts right after its last sample.
    pub samples: Vec<TypographyDiffSample>,
    /// Monotonic session state version at the time this report was produced.
    #[serde(default)]
    pub state_version: u64,
    // Number of matching nodes before the requested sample node, even if it has no hits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub preceding_match_nodes: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NodeMatchCount {
    pub node_id: NodeId,
    /// The title as it reads before this run. One that is long for the report ends in `…`.
    pub title: String,
    pub count: usize,
    /// `true` when this entry aggregates a literary container's subtree.
    /// In that case, `own_count` excludes descendants and counts only this node's title and blocks.
    #[serde(default)]
    pub is_container: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub own_count: Option<usize>,
}

/// Which changed items a report carries as samples: optionally one node's only, optional block
/// index range `[block_start, block_end)`, skipping `offset` and keeping at most `limit`, which may
/// be up to [`MAX_SAMPLE_LIMIT`]. `occurrence_offset` goes on inside an item that has more changes
/// than one report lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct SampleWindow {
    /// Only this node's items.
    #[serde(default)]
    pub node_id: Option<NodeId>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub offset: usize,
    #[serde(default = "default_sample_limit")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub limit: usize,
    /// Optional inclusive starting block index filter.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_start: Option<usize>,
    /// Optional exclusive ending block index filter.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_end: Option<usize>,
    /// Changes of the window's first item to leave out before the first one it lists.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub occurrence_offset: usize,
}

pub const MAX_SAMPLE_LIMIT: usize = 200;

fn default_sample_limit() -> usize {
    20
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Default for SampleWindow {
    fn default() -> Self {
        Self {
            node_id: None,
            offset: 0,
            limit: default_sample_limit(),
            block_start: None,
            block_end: None,
            occurrence_offset: 0,
        }
    }
}

impl SampleWindow {
    /// Refuses a window larger than any report lists. Every edit and search asks this first, so all
    /// adapters give one answer and nothing is written before it.
    pub(super) fn check(&self) -> Result<(), SpecError> {
        let limit = IntBound {
            min: 0,
            max: MAX_SAMPLE_LIMIT,
            default: default_sample_limit(),
        };
        limit.check("samples.limit", self.limit, None)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct ReplaceOptions {
    pub case_sensitive: bool,
    pub include_titles: bool,
    /// Match only where the find text is not glued to a letter or digit on a word edge.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub whole_word: bool,
    /// Read the find text as a regular expression, and `$1`, `$name` and `$$` in the replacement
    /// as its groups and a dollar sign.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub regex: bool,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub samples: SampleWindow,
    /// Match each placement of a shared image caption independently.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub caption_placements: bool,
    /// Read the title and blocks of the nodes in scope and nothing below them. A container without
    /// blocks of its own otherwise stands for everything below it.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub own_only: bool,
    /// Specific change occurrences to exclude from this run.
    #[serde(default)]
    pub skip: Option<Vec<ChangeOccurrence>>,
    /// Apply ONLY these specific change occurrences (mutually exclusive with `skip`).
    #[serde(default)]
    pub only: Option<Vec<ChangeOccurrence>>,
}

/// A run of a sample's text, which becomes `after` or stays as it is. One with an `ordinal` is a
/// change, or a match of a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct DiffSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub after: Option<String>,
    /// Where `after` goes, in order, when it is not all text of the first leaf in `marks`. A result
    /// of plain text also takes the place of a line break there without being listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub runs: Vec<DiffRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub rule: Option<SmartRule>,
    /// 0-based occurrence index among all matches in the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub ordinal: Option<usize>,
    /// Inclusive UTF-16 start offset in the item's full plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub plain_start: Option<usize>,
    /// Exclusive UTF-16 end offset in the item's full plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub plain_end: Option<usize>,
    /// Exact inline AST leaf positions touched by this change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<DiffMark>,
    /// The change is too large to list whole. Its text, result, runs and marks stop after the first
    /// characters, and `plain_end` is still where all of it ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub clipped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TypographyDiffSample {
    pub node_id: NodeId,
    /// `None` means the node's title; `Some(idx)` means block index `idx`.
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub block_index: Option<usize>,
    /// Semantic location kind of the changed item.
    pub location_kind: SampleLocationKind,
    pub before: String,
    pub after: String,
    /// Changes in the whole item, or matches of a search. `segments` can list fewer of them when a
    /// report would grow too large, always the next ones after `occurrence_offset`.
    #[serde(default)]
    pub count: usize,
    /// Changes of the item before the first one listed, which the window asked to leave out.
    #[serde(default, skip_serializing_if = "is_zero")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub occurrence_offset: usize,
    /// Smart-typography rules that change this block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<SmartRule>,
    /// The changes with word-aligned context; `before`/`after` are this flattened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<DiffSegment>,
}

/// What an edit looks for, where, and which of the matches it takes.
struct Request<'a> {
    finder: Finder<'a>,
    opts: &'a ReplaceOptions,
    filter: SelectionFilter,
    /// The nodes it reads, or `None` for the whole manuscript.
    scope: Option<HashSet<NodeId>>,
}

/// Numbers the matches of one title or block in reading order. Every match has a number, also one
/// that is left out or stays as it is, so the numbers do not depend on what is selected.
struct Ordinals<'a> {
    filter: &'a SelectionFilter,
    node_id: NodeId,
    block_index: Option<usize>,
    next: usize,
    /// Runs read in this block, including empty cells and hidden captions.
    runs: usize,
    /// The matches the edit takes.
    selected: usize,
}

impl Ordinals<'_> {
    /// The ordinal of the next match, or `None` when the edit leaves it out.
    fn next(&mut self) -> Option<usize> {
        let ordinal = self.next;
        self.next += 1;
        let selected = (self.filter).allows(self.node_id, self.block_index, ordinal);
        self.selected += usize::from(selected);
        selected.then_some(ordinal)
    }
}

impl<'a> Request<'a> {
    fn new(
        work: &Work,
        scope: Option<&[NodeId]>,
        find: &'a str,
        replace: Option<&'a str>,
        opts: &'a ReplaceOptions,
    ) -> Result<Self, EditError> {
        opts.samples.check()?;
        Ok(Self {
            finder: Finder::new(find, replace, opts)?,
            opts,
            filter: SelectionFilter::new(opts.skip.as_deref(), opts.only.as_deref())?,
            scope: nodes_in_scope(work, scope, opts.own_only)?.map(|ids| ids.into_iter().collect()),
        })
    }

    fn captions(&self, work: &Work, overrides: &BTreeMap<AssetId, ImageSpec>) -> CaptionScope {
        let by_placement = self.opts.caption_placements;
        CaptionScope::new(
            work,
            overrides,
            self.scope.as_ref(),
            &self.filter,
            by_placement,
        )
    }

    fn reads(&self, node_id: NodeId) -> bool {
        let in_scope = |ids: &HashSet<NodeId>| ids.contains(&node_id);
        self.scope.as_ref().is_none_or(in_scope) && self.filter.allows_node(node_id)
    }

    fn ordinals(&self, node_id: NodeId, block_index: Option<usize>) -> Ordinals<'_> {
        Ordinals {
            filter: &self.filter,
            node_id,
            block_index,
            next: 0,
            runs: 0,
            selected: 0,
        }
    }

    /// What the edit does to a run of inlines, or `None` when the run stays as it is.
    fn in_run<'r>(
        &self,
        run: &'r [Inline],
        preformatted: bool,
        ordinals: &mut Ordinals,
    ) -> Option<RunPlan<'r>> {
        RunMatches::find(run, &self.finder, || ordinals.next())?.plan(&self.finder, preformatted)
    }

    /// What the edit does to a title or caption.
    fn in_text<'r>(&self, text: &'r Inline, ordinals: &mut Ordinals) -> Option<RunPlan<'r>> {
        RunMatches::find_in_text(text, &self.finder, || ordinals.next())?.plan(&self.finder, false)
    }

    fn edit_run(&self, run: &mut Vec<Inline>, preformatted: bool, ordinals: &mut Ordinals) {
        let plan = self.in_run(run, preformatted, ordinals);
        if let Some(edited) = plan.map(|plan| plan.result()) {
            *run = edited;
        }
    }

    fn edit_text(&self, text: &mut String, ordinals: &mut Ordinals) {
        let source = Inline::Text(text.clone());
        if let Some(plan) = self.in_text(&source, ordinals) {
            *text = plan.result_text();
        }
    }
}

/// Deterministic find-and-replace across text blocks, titles, active `caption_override` entries,
/// and source image captions for visible images appearing in scope. Enforces replacement caps,
/// per-occurrence selection, exact inline/plain marks, semantic sample locations, container match
/// sums, and bounded dry-runs.
pub fn replace_text(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
) -> Result<ReplaceReport, String> {
    replace_text_with_budget(
        work,
        image_overrides,
        scope,
        find,
        replace,
        opts,
        dry_run,
        EditBudget::manuscript(work, image_overrides),
    )
    .map_err(EditError::into_message)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn replace_text_with_budget(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    replace: &str,
    opts: &ReplaceOptions,
    dry_run: bool,
    budget: EditBudget<'_>,
) -> Result<ReplaceReport, EditError> {
    let request = Request::new(work, scope, find, Some(replace), opts)?;
    let mut captions = request.captions(work, image_overrides);
    let handled_overrides = captions.seen.clone();
    let (mut report, mut growth) = survey(work, image_overrides, &request, &mut captions, None)?;
    if !dry_run && let Some(node) = report.emptied_titles.first() {
        return Err(format!("replacement would leave title on node {} empty", node.0).into());
    }
    growth.bytes += captions.placement_bytes(image_overrides)?;
    budget.check(work, growth)?;
    if !dry_run && report.replacements > 0 {
        Rewrite {
            request: &request,
            image_overrides,
            handled_overrides,
        }
        .nodes(&mut work.tree);
        captions.commit(image_overrides);
    }
    report.dry_run = dry_run;
    Ok(report)
}

/// Every match of `find` in scope, in the shape of a [`replace_text`] preview. There is nothing to
/// put in their place, so the report counts and lists matches and no change.
pub(crate) fn search_text(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    opts: &ReplaceOptions,
) -> Result<ReplaceReport, EditError> {
    search_with_locations(work, image_overrides, scope, find, opts, None)
}

/// A range in the source, independent of which word or search produced it. A block's runs
/// are its paragraphs, list items, cells and captions in reading order. Scope 0 is the run
/// itself, then its notes in depth-first order. Byte offsets are relative to that scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SourceSpan {
    pub node_id: NodeId,
    pub block_index: Option<usize>,
    pub run: usize,
    pub scope: usize,
    pub start: usize,
    pub end: usize,
}

type MatchVisitor<'a> = &'a mut dyn FnMut(SourceSpan, ChangeOccurrence);

/// Reports every match to the caller before sample pagination or snippet clipping.
pub(crate) fn search_with_locations(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    find: &str,
    opts: &ReplaceOptions,
    visit: Option<MatchVisitor<'_>>,
) -> Result<ReplaceReport, EditError> {
    let request = Request::new(work, scope, find, None, opts)?;
    let mut captions = request.captions(work, image_overrides);
    let (report, _) = survey(work, image_overrides, &request, &mut captions, visit)?;
    Ok(report)
}

/// Reads everything in scope and writes nothing: reports what the edit does, how much the
/// manuscript grows by it, and refuses it where a result does not fit.
fn survey(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    request: &Request,
    captions: &mut CaptionScope,
    visit: Option<MatchVisitor<'_>>,
) -> Result<(ReplaceReport, EditGrowth), EditError> {
    let window = request.opts.samples;
    let mut handled_overrides = captions.seen.clone();
    let mut survey = Survey {
        request,
        visit,
        image_overrides,
        captions,
        handled: Vec::new(),
        growth: EditGrowth::default(),
        cursor: SampleCursor::new(window, 0),
        picked: Vec::new(),
        report: ReplaceReport {
            dry_run: true,
            matches: 0,
            replacements: 0,
            affected_nodes: Vec::new(),
            by_node: Vec::new(),
            emptied_titles: Vec::new(),
            samples_total: 0,
            samples: Vec::new(),
            state_version: 0,
            preceding_match_nodes: None,
        },
    };
    survey.nodes(&work.tree)?;
    let Survey {
        mut report,
        growth,
        cursor,
        picked,
        handled,
        ..
    } = survey;
    report.samples_total = cursor.seen;
    let counts = json_bytes(&report);
    let titles = report.by_node.iter_mut().map(|node| &mut node.title);
    let room = room_for_samples(counts, titles, !picked.is_empty())?;
    let mut page = SampleCursor::new(window, room);
    // The survey has passed over the items before the window.
    page.seen = window.offset;
    let (mut handled, mut taken) = (handled.into_iter(), 0);
    for picked in picked {
        let (node_id, block_index) = (picked.node_id, picked.item.block_index());
        let Some(sample) = page.open(node_id, block_index) else {
            break;
        };
        handled_overrides.extend(handled.by_ref().take(picked.handled - taken));
        taken = picked.handled;
        let sample = picked.read(request, image_overrides, &mut handled_overrides, sample);
        page.add(&mut report.samples, sample);
        page.count(node_id, block_index);
    }
    Ok((report, growth))
}

struct Survey<'a, 'v> {
    request: &'a Request<'a>,
    visit: Option<MatchVisitor<'v>>,
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    captions: &'a mut CaptionScope,
    /// The shared captions it has read. Each belongs to the item that shows it first.
    handled: Vec<AssetId>,
    growth: EditGrowth,
    cursor: SampleCursor,
    picked: Vec<Picked<'a>>,
    report: ReplaceReport,
}

/// A title or block that an edit reads as one item, with ordinals of its own.
enum Item<'a> {
    Title(&'a str),
    Block(usize, &'a Block),
}

impl Item<'_> {
    fn block_index(&self) -> Option<usize> {
        match *self {
            Self::Title(_) => None,
            Self::Block(index, _) => Some(index),
        }
    }
}

/// A changed item that the window asks for. It is read into a sample when every chapter is counted,
/// since the counts decide how much room there is.
struct Picked<'a> {
    node_id: NodeId,
    item: Item<'a>,
    changes: usize,
    /// How many of [`Survey::handled`] belong to items before this one.
    handled: usize,
}

impl<'a> Survey<'a, '_> {
    fn locations(&mut self, item: &Ordinals, matches: &RunMatches) {
        let Some(visit) = &mut self.visit else { return };
        let (node_id, block_index) = (item.node_id, item.block_index);
        for (ordinal, scope, bytes) in matches.locations() {
            visit(
                SourceSpan {
                    node_id,
                    block_index,
                    run: item.runs,
                    scope,
                    start: bytes.start,
                    end: bytes.end,
                },
                ChangeOccurrence {
                    node_id,
                    block_index,
                    ordinal,
                },
            );
        }
    }

    /// Goes through `nodes` and everything below them, and gives the number of changes there.
    fn nodes(&mut self, nodes: &'a [LiteraryNode]) -> Result<usize, EditError> {
        let mut total = 0;
        for node in nodes {
            if self.request.opts.samples.node_id == Some(node.id) {
                self.report.preceding_match_nodes = Some(self.report.affected_nodes.len());
            }
            let own = if self.request.reads(node.id) {
                self.node(node)?
            } else {
                0
            };
            if own > 0 {
                self.report.affected_nodes.push(node.id);
            }
            // The node keeps its place in reading order while the nodes below it are counted.
            let slot = self.report.by_node.len();
            let is_container = !node.children.is_empty();
            self.report.by_node.push(NodeMatchCount {
                node_id: node.id,
                title: String::new(),
                count: own,
                is_container,
                own_count: is_container.then_some(own),
            });
            let count = own + self.nodes(&node.children)?;
            if count == 0 {
                self.report.by_node.pop();
                continue;
            }
            let counted = &mut self.report.by_node[slot];
            counted.title = counted_title(&node.title, MAX_COUNTED_TITLE_BYTES);
            counted.count = count;
            total += count;
        }
        Ok(total)
    }

    fn node(&mut self, node: &'a LiteraryNode) -> Result<usize, EditError> {
        let mut total = 0;
        if self.request.opts.include_titles {
            let handled = self.handled.len();
            let mut ordinals = self.request.ordinals(node.id, None);
            let changes = self.title(node, &mut ordinals)?;
            self.file(Item::Title(&node.title), &ordinals, changes, handled);
            total += changes;
        }
        for (index, block) in node.blocks.iter().enumerate() {
            if masked_paired_image_at(node.id, &[], &node.blocks, index, self.image_overrides)
                .is_some()
            {
                continue;
            }
            let handled = self.handled.len();
            let mut ordinals = self.request.ordinals(node.id, Some(index));
            let changes = self.block(block, &mut vec![index], &mut ordinals)?;
            self.file(Item::Block(index, block), &ordinals, changes, handled);
            total += changes;
        }
        Ok(total)
    }

    /// Takes an item with its `changes` into the counts, and picks it where the window asks for it.
    /// The first `handled` shared captions belong to items before it.
    fn file(&mut self, item: Item<'a>, read: &Ordinals, changes: usize, handled: usize) {
        self.report.matches += read.selected;
        if changes == 0 {
            return;
        }
        if !self.request.finder.is_search() {
            self.report.replacements += changes;
        }
        if self.cursor.takes(read.node_id, read.block_index) {
            self.picked.push(Picked {
                node_id: read.node_id,
                item,
                changes,
                handled,
            });
        }
        self.cursor.count(read.node_id, read.block_index);
    }

    fn title(&mut self, node: &LiteraryNode, ordinals: &mut Ordinals) -> Result<usize, EditError> {
        let (changes, edited) = self.text(&node.title, ordinals)?;
        let Some(edited) = edited else {
            return Ok(changes);
        };
        if edited.trim().is_empty() {
            self.report.emptied_titles.push(node.id);
        }
        let (before, after) = (node.title.chars().count(), edited.chars().count());
        if edited.contains('\0') || (after > MAX_PAGE_TITLE_CHARS && after > before) {
            let field = format!("title on node {}", node.id.0);
            validate_text_field(&edited, &field, MAX_PAGE_TITLE_CHARS)?;
        }
        self.growth.text(&node.title, &edited);
        if !node.children.is_empty() {
            self.growth.titles.insert(node.id, edited);
        }
        Ok(changes)
    }

    /// Counts the changes in `block`, which `path` leads to from its chapter.
    fn block(
        &mut self,
        block: &Block,
        path: &mut Vec<usize>,
        ordinals: &mut Ordinals,
    ) -> Result<usize, EditError> {
        match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                self.runs(std::iter::once(content), false, ordinals)
            }
            Block::Preformatted { content, .. } => {
                self.runs(std::iter::once(content), true, ordinals)
            }
            Block::List { items, .. } => self.runs(items.iter(), false, ordinals),
            Block::Table { headers, rows } => {
                let cells = headers.iter().chain(rows.iter().flatten());
                self.runs(cells, false, ordinals)
            }
            Block::BlockQuote(children) => {
                let (node_id, overrides) = (ordinals.node_id, self.image_overrides);
                let mut changes = 0;
                for (index, child) in children.iter().enumerate() {
                    if masked_paired_image_at(node_id, path, children, index, overrides).is_none() {
                        path.push(index);
                        changes += self.block(child, path, ordinals)?;
                        path.pop();
                    }
                }
                Ok(changes)
            }
            Block::Image {
                asset_id, caption, ..
            } => {
                let count = self.caption(asset_id, caption.as_deref(), path, ordinals)?;
                ordinals.runs += 1;
                Ok(count)
            }
            Block::SceneBreak => Ok(0),
        }
    }

    /// Counts the changes in the runs of one block and measures what they leave: removed markup,
    /// line breaks that become text and the normalized lines of a preformatted block. Only one
    /// changed run needs scratch space at a time.
    fn runs<'r>(
        &mut self,
        runs: impl Iterator<Item = &'r Vec<Inline>> + Clone,
        preformatted: bool,
        ordinals: &mut Ordinals,
    ) -> Result<usize, EditError> {
        let finder = &self.request.finder;
        let present = LazyCell::new(|| runs.clone().map(|run| markup_bytes(run)).sum());
        let mut changes = 0;
        let (mut settled, mut delta) = (0i64, 0i64);
        for run in runs.clone() {
            let matches = RunMatches::find(run, finder, || ordinals.next());
            if let Some(matches) = &matches {
                self.locations(ordinals, matches);
            }
            ordinals.runs += 1;
            let Some(matches) = matches else {
                continue;
            };
            if !finder.is_search() {
                matches.check_size(finder, preformatted, settled, *present)?;
            }
            let Some(plan) = matches.plan(finder, preformatted) else {
                continue;
            };
            changes += plan.len();
            if !finder.is_search() {
                let edited = plan.result();
                let size = markup_bytes(&edited);
                settled += size;
                delta += size - markup_bytes(run);
                self.growth.bytes += json_bytes(&edited) - json_bytes(run);
            }
        }
        check_markup_growth(runs, delta)?;
        Ok(changes)
    }

    fn caption(
        &mut self,
        asset_id: &AssetId,
        source: Option<&str>,
        path: &[usize],
        ordinals: &mut Ordinals,
    ) -> Result<usize, EditError> {
        let key = ImageSpec::occurrence_key_path(ordinals.node_id, path);
        let overrides = self.image_overrides;
        let active = active_image_caption(asset_id, &key, source, overrides, &self.captions.seen);
        let (ActiveImageCaption::OccurrenceOverride(text)
        | ActiveImageCaption::Override(text)
        | ActiveImageCaption::Source(text)) = active
        else {
            return Ok(0);
        };
        let shared = matches!(active, ActiveImageCaption::Override(_));
        let by_placement = shared && self.request.opts.caption_placements;
        if shared && !by_placement {
            self.captions.seen.insert(asset_id.clone());
            self.handled.push(asset_id.clone());
        }
        let (changes, edited) = self.text(text, ordinals)?;
        let Some(edited) = edited else {
            if by_placement {
                (self.captions).record(asset_id, key, text, text.to_string());
            }
            return Ok(changes);
        };
        // An imported caption can be longer than the editor allows. It stays editable while it does
        // not grow.
        let imported = matches!(active, ActiveImageCaption::Source(_));
        if !imported || edited.contains('\0') || edited.chars().count() > text.chars().count() {
            let what = if imported {
                "image caption"
            } else {
                "caption_override"
            };
            let field = format!("{what} on image '{}'", asset_id.0);
            validate_text_field(&edited, &field, MAX_IMAGE_CAPTION_CHARS)?;
        }
        if by_placement {
            self.captions.record(asset_id, key, text, edited);
        } else if shared && self.captions.split(asset_id) {
            let spec = &overrides[asset_id];
            self.growth.bytes += self.captions.copy_bytes(asset_id, spec, &edited)?;
        } else {
            self.growth.text(text, &edited);
        }
        Ok(changes)
    }

    /// Counts the changes in a title or caption and gives the text they leave, or `None` when it
    /// stays as it is.
    fn text(
        &mut self,
        text: &str,
        ordinals: &mut Ordinals,
    ) -> Result<(usize, Option<String>), EditError> {
        let finder = &self.request.finder;
        let source = Inline::Text(text.to_string());
        let Some(matches) = RunMatches::find_in_text(&source, finder, || ordinals.next()) else {
            return Ok((0, None));
        };
        self.locations(ordinals, &matches);
        // Longer markup than this is more characters than the text has, five bytes being the most
        // that one takes, and more than any title or caption may have.
        matches.check_size(finder, false, 0, 5 * text.chars().count() as i64)?;
        let Some(plan) = matches.plan(finder, false) else {
            return Ok((0, None));
        };
        let edited = (!finder.is_search()).then(|| plan.result_text());
        Ok((plan.len(), edited))
    }
}

impl Picked<'_> {
    /// Reads the item again, now into `sample`. `handled_overrides` holds the shared captions that
    /// belong to items before it.
    fn read(
        self,
        request: &Request,
        image_overrides: &BTreeMap<AssetId, ImageSpec>,
        handled_overrides: &mut HashSet<AssetId>,
        sample: SampleText,
    ) -> TypographyDiffSample {
        let (node_id, block_index) = (self.node_id, self.item.block_index());
        let mut preview = Preview {
            request,
            image_overrides,
            handled_overrides,
            ordinals: request.ordinals(node_id, block_index),
            sample,
            position: 0,
            path: block_index.into_iter().collect(),
        };
        let kind = match self.item {
            Item::Title(title) => {
                preview.text(title);
                SampleLocationKind::Title
            }
            Item::Block(index, block) => {
                preview.block(block);
                sample_location_kind_for_block(node_id, index, block, image_overrides)
            }
        };
        (preview.sample).into_sample(node_id, block_index, kind, self.changes, Vec::new())
    }
}

/// Reads one title or block into a sample.
struct Preview<'a> {
    request: &'a Request<'a>,
    image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
    handled_overrides: &'a mut HashSet<AssetId>,
    ordinals: Ordinals<'a>,
    sample: SampleText,
    /// UTF-16 units of the plain text of the item before this point.
    position: usize,
    /// The index of the block, then of each quoted block, list item or table cell down to here.
    path: Vec<usize>,
}

impl Preview<'_> {
    fn block(&mut self, block: &Block) {
        if self.sample.is_full() {
            return;
        }
        match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                self.run(content, false);
            }
            Block::Preformatted { content, .. } => self.run(content, true),
            Block::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.label("\n");
                    }
                    self.label(&Block::list_item_prefix(
                        *ordered,
                        *start,
                        *list_style,
                        index,
                    ));
                    self.path.push(index);
                    self.run(item, false);
                    self.path.pop();
                }
            }
            Block::Table { headers, rows } => {
                let header = (!headers.is_empty()).then_some((0, headers));
                let body = (rows.iter().enumerate()).map(|(index, row)| (index + 1, row));
                for (index, (row, cells)) in header.into_iter().chain(body).enumerate() {
                    if index > 0 {
                        self.label("\n");
                    }
                    for (column, cell) in cells.iter().enumerate() {
                        if column > 0 {
                            self.label(" | ");
                        }
                        self.path.extend([row, column]);
                        self.run(cell, false);
                        self.path.truncate(self.path.len() - 2);
                    }
                }
            }
            Block::BlockQuote(children) => self.quote(children),
            Block::Image {
                asset_id,
                alt,
                caption,
            } => self.image(asset_id, alt, caption.as_deref()),
            Block::SceneBreak => self.label("* * *"),
        }
    }

    /// Keeps to the positions of [`super::quote_text`], which also count a paragraph that an image
    /// caption takes the place of.
    fn quote(&mut self, children: &[Block]) {
        let (node_id, overrides) = (self.ordinals.node_id, self.image_overrides);
        let mut is_first = true;
        for (index, child) in children.iter().enumerate() {
            self.position += usize::from(index > 0);
            let is_masked =
                masked_paired_image_at(node_id, &self.path, children, index, overrides).is_some();
            self.path.push(index);
            let text = super::quote_text(node_id, &mut self.path, child, overrides);
            let end = self.position + text.encode_utf16().count();
            if !is_masked {
                if !is_first {
                    self.sample.same("\n");
                }
                is_first = false;
                self.block(child);
            }
            self.path.pop();
            self.position = end;
        }
    }

    fn image(&mut self, asset_id: &AssetId, alt: &str, source: Option<&str>) {
        let key = ImageSpec::occurrence_key_path(self.ordinals.node_id, &self.path);
        let overrides = self.image_overrides;
        let handled = &*self.handled_overrides;
        match active_image_caption(asset_id, &key, source, overrides, handled) {
            active @ (ActiveImageCaption::OccurrenceOverride(text)
            | ActiveImageCaption::Override(text)
            | ActiveImageCaption::Source(text)) => {
                let shared = matches!(active, ActiveImageCaption::Override(_));
                if shared && !self.request.opts.caption_placements {
                    self.handled_overrides.insert(asset_id.clone());
                }
                self.label(&format!("[Image: {}]: ", asset_id.0));
                if self.path.len() == 1 {
                    (self.sample).trim_caption(CaptionTrim::for_text(text, self.position));
                }
                self.text(text);
            }
            ActiveImageCaption::Hidden | ActiveImageCaption::None => {
                self.label(&super::image_review_text(
                    overrides, asset_id, &key, source, alt,
                ));
            }
        }
    }

    fn text(&mut self, text: &str) {
        let source = Inline::Text(text.to_string());
        let plan = self.request.in_text(&source, &mut self.ordinals);
        self.show(plan, text);
    }

    fn run(&mut self, run: &[Inline], preformatted: bool) {
        if self.sample.is_full() {
            return;
        }
        let plan = (self.request).in_run(run, preformatted, &mut self.ordinals);
        self.show(plan, &super::plain_text_of_inlines(run));
    }

    /// Adds text that no edit reaches.
    fn label(&mut self, text: &str) {
        self.show(None, text);
    }

    fn show(&mut self, plan: Option<RunPlan>, text: &str) {
        match plan {
            Some(plan) => {
                let path = self.path.get(1..).unwrap_or_default();
                plan.show(text, self.position, path, &mut self.sample);
            }
            None => self.sample.same(text),
        }
        self.position += text.encode_utf16().count();
    }
}

/// Makes the edit in everything it reads, in the order of the survey.
struct Rewrite<'a> {
    request: &'a Request<'a>,
    image_overrides: &'a mut BTreeMap<AssetId, ImageSpec>,
    handled_overrides: HashSet<AssetId>,
}

impl Rewrite<'_> {
    fn nodes(&mut self, nodes: &mut [LiteraryNode]) {
        for node in nodes {
            if self.request.reads(node.id) {
                if self.request.opts.include_titles {
                    let mut ordinals = self.request.ordinals(node.id, None);
                    self.request.edit_text(&mut node.title, &mut ordinals);
                }
                for index in 0..node.blocks.len() {
                    let blocks = &node.blocks;
                    if masked_paired_image_at(node.id, &[], blocks, index, self.image_overrides)
                        .is_none()
                    {
                        let mut ordinals = self.request.ordinals(node.id, Some(index));
                        self.block(&mut node.blocks[index], &mut vec![index], &mut ordinals);
                    }
                }
            }
            self.nodes(&mut node.children);
        }
    }

    fn block(&mut self, block: &mut Block, path: &mut Vec<usize>, ordinals: &mut Ordinals) {
        match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                self.request.edit_run(content, false, ordinals);
            }
            Block::Preformatted { content, .. } => self.request.edit_run(content, true, ordinals),
            Block::List { items, .. } => {
                for item in items {
                    self.request.edit_run(item, false, ordinals);
                }
            }
            Block::Table { headers, rows } => {
                for cell in headers.iter_mut().chain(rows.iter_mut().flatten()) {
                    self.request.edit_run(cell, false, ordinals);
                }
            }
            Block::BlockQuote(children) => {
                let node_id = ordinals.node_id;
                for index in 0..children.len() {
                    if masked_paired_image_at(node_id, path, children, index, self.image_overrides)
                        .is_none()
                    {
                        path.push(index);
                        self.block(&mut children[index], path, ordinals);
                        path.pop();
                    }
                }
            }
            Block::Image {
                asset_id, caption, ..
            } => self.caption(asset_id, caption, path, ordinals),
            Block::SceneBreak => {}
        }
    }

    fn caption(
        &mut self,
        asset_id: &AssetId,
        caption: &mut Option<String>,
        path: &[usize],
        ordinals: &mut Ordinals,
    ) {
        let key = ImageSpec::occurrence_key_path(ordinals.node_id, path);
        let state = image_caption_state(self.image_overrides, asset_id, &key);
        if self.request.opts.caption_placements
            && let ImageCaptionState::Override(shared) = state
        {
            // The survey staged the edit of every placement. The shared caption stays as it is, and
            // here a placement only takes its ordinals.
            if !shared.trim().is_empty() {
                (self.request).edit_text(&mut shared.to_string(), ordinals);
            }
            return;
        }
        let editable = resolve_editable_image_caption(
            asset_id,
            &key,
            caption,
            self.image_overrides,
            &mut self.handled_overrides,
        );
        if let EditableImageCaption::Override(text) | EditableImageCaption::Source(text) = editable
        {
            self.request.edit_text(text, ordinals);
        }
    }
}
